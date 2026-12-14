/*
 * parsing/rule/impls/block/blocks/list.rs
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

struct WikidotExplicitListScoredGuard;

impl WikidotExplicitListScoredGuard {
    fn push(scored: bool) -> Self {
        crate::parsing::rule::impls::table::push_wikidot_explicit_list_scored(scored);
        Self
    }
}

impl Drop for WikidotExplicitListScoredGuard {
    fn drop(&mut self) {
        crate::parsing::rule::impls::table::pop_wikidot_explicit_list_scored();
    }
}

fn wikidot_current_explicit_list_is_scored() -> bool {
    crate::parsing::rule::impls::table::wikidot_current_explicit_list_is_scored()
}

thread_local! {
    static WIKIDOT_EXPLICIT_LIST_UPPER_STACK: std::cell::RefCell<Vec<bool>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static WIKIDOT_UPPER_LAST_ABSORBED_SCORED: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
    static WIKIDOT_FLATTENED_UPPER_META: std::cell::Cell<(bool, bool, bool)> =
        const { std::cell::Cell::new((false, false, false)) };
}

struct WikidotExplicitListUpperGuard;

impl WikidotExplicitListUpperGuard {
    fn push(upper: bool) -> Self {
        WIKIDOT_EXPLICIT_LIST_UPPER_STACK.with(|stack| stack.borrow_mut().push(upper));
        Self
    }
}

impl Drop for WikidotExplicitListUpperGuard {
    fn drop(&mut self) {
        WIKIDOT_EXPLICIT_LIST_UPPER_STACK.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

fn wikidot_current_explicit_list_is_upper() -> bool {
    WIKIDOT_EXPLICIT_LIST_UPPER_STACK
        .with(|stack| stack.borrow().last().copied().unwrap_or(false))
}

fn wikidot_any_enclosing_explicit_list_is_upper() -> bool {
    WIKIDOT_EXPLICIT_LIST_UPPER_STACK
        .with(|stack| stack.borrow().iter().any(|&upper| upper))
}

fn wikidot_enclosing_explicit_list_is_upper() -> bool {
    WIKIDOT_EXPLICIT_LIST_UPPER_STACK.with(|stack| {
        let stack = stack.borrow();
        stack.len() > 1 && stack[..stack.len() - 1].iter().any(|&upper| upper)
    })
}

fn wikidot_rest_starts_with_container_close(parser: &Parser<'_, '_>, pos: usize) -> bool {
    let Some(rest) = parser.full_text().inner().get(pos..) else {
        return false;
    };
    let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    (parser.body_end_boundary_accepts("div")
        && trimmed
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/div]]")))
        || (parser.body_end_boundary_accepts("note")
            && trimmed
                .get(..9)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/note]]")))
        || (parser.body_end_boundary_accepts("collapsible")
            && trimmed
                .get(..16)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/collapsible]]")))
}

fn wikidot_rest_starts_with_immediate_bare_close(
    parser: &Parser<'_, '_>,
    pos: usize,
) -> bool {
    let Some(rest) = parser.full_text().inner().get(pos..) else {
        return false;
    };
    let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    wikidot_rest_starts_with_container_close(parser, pos)
        || (parser.body_end_boundary_accepts("tab")
            && trimmed
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/tab]]")))
}

fn wikidot_after_scored_close_has_single_nl_prose(after_list: &str) -> bool {
    let rest = after_list.trim_start_matches([' ', '\t']);
    let Some(after_nl) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    let line = after_nl.trim_start_matches([' ', '\t']);
    matches!(line.bytes().next(), Some(b) if !matches!(b, b'\n' | b'\r' | b'[' | b'<'))
}

fn collapse_wikidot_scored_div_li_blank_breaks<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
    wrap_last_blank_run: bool,
) {
    let lowered = source.to_ascii_lowercase();
    let body_before_close = lowered
        .rfind("[[/li")
        .map(|index| &source[..index])
        .unwrap_or(source);
    let trimmed_start = body_before_close.trim_start_matches(['\r', '\n']);
    let has_trailing_nl = trimmed_start.ends_with('\n');
    let inner = trimmed_start.trim_end_matches([' ', '\t', '\r', '\n']);
    let bytes = inner.as_bytes();
    let mut break_kinds: Vec<bool> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            i += 1;
            let mut is_blank = false;
            loop {
                let mut j = i;
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\r') {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'\n' {
                    is_blank = true;
                    i = j + 1;
                } else {
                    break;
                }
            }
            break_kinds.push(is_blank);
        } else {
            i += 1;
        }
    }
    if !break_kinds.iter().any(|&is_blank| is_blank) {
        return;
    }
    let trailing_lb_index =
        if has_trailing_nl && matches!(elements.last(), Some(Element::LineBreak)) {
            Some(elements.len() - 1)
        } else {
            None
        };
    let interior_lbs = elements
        .iter()
        .enumerate()
        .filter(|&(idx, el)| {
            Some(idx) != trailing_lb_index && matches!(el, Element::LineBreak)
        })
        .count();
    if interior_lbs != break_kinds.len() {
        let has_simple_table = elements.iter().any(
            |el| matches!(el, Element::Table(t) if t.table_type == TableType::Simple),
        );
        if !has_simple_table {
            return;
        }
        let mut out = Vec::with_capacity(elements.len());
        let mut iter = std::mem::take(elements).into_iter().peekable();
        let mut prev_was_simple_table = false;
        while let Some(el) = iter.next() {
            if matches!(el, Element::LineBreak)
                && matches!(iter.peek(), Some(Element::Table(t)) if t.table_type == TableType::Simple)
            {
                continue;
            }
            match el {
                Element::Container(container)
                    if prev_was_simple_table
                        && container.ctype() == ContainerType::Paragraph =>
                {
                    out.extend(Vec::from(container));
                    prev_was_simple_table = false;
                }
                other => {
                    prev_was_simple_table = matches!(&other, Element::Table(t) if t.table_type == TableType::Simple);
                    out.push(other);
                }
            }
        }
        *elements = out;
        return;
    }
    let last_blank_lb_ordinal = if wrap_last_blank_run {
        break_kinds.iter().rposition(|&is_blank| is_blank)
    } else {
        None
    };
    let mut lb_idx = 0usize;
    let mut out = Vec::with_capacity(elements.len());
    let mut split_pos = None;
    for (idx, el) in elements.drain(..).enumerate() {
        if Some(idx) != trailing_lb_index && matches!(el, Element::LineBreak) {
            let cur = lb_idx;
            let is_blank = break_kinds[cur];
            lb_idx += 1;
            if is_blank {
                if Some(cur) == last_blank_lb_ordinal {
                    split_pos = Some(out.len());
                }
                continue;
            }
        }
        out.push(el);
    }
    if let Some(pos) = split_pos
        && pos < out.len()
        && out[pos..].iter().all(Element::paragraph_safe)
        && out[pos..].iter().any(|el| !el.is_whitespace())
    {
        let tail = out.split_off(pos);
        out.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            tail,
            AttributeMap::new(),
        )));
    }
    *elements = out;
}

fn wikidot_remainder_starts_with_loose_li_tail(remainder: &str) -> bool {
    let trimmed = remainder.trim_start_matches([' ', '\t', '\r', '\n']);
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !(lower.starts_with("[[/ul")
        || lower.starts_with("[[/ol")
        || lower.starts_with("[[li]]")
        || lower.starts_with("[[li ")
        || lower.starts_with("[[li\t")
        || lower.starts_with("[[li\n")
        || lower.starts_with("[[li\r"))
}

#[inline(never)]
fn restore_wikidot_li_underscore_break_before_heading(
    elements: &mut Vec<Element<'_>>,
    source: &str,
) {
    if !elements
        .iter()
        .any(|el| matches!(el, Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_))))
    {
        return;
    }
    let lines: Vec<&str> = source.split('\n').collect();
    let has_underscore_before_heading = lines.windows(2).any(|pair| {
        let prev = pair[0].trim_end_matches('\r');
        let next = pair[1].trim_start_matches([' ', '\t']);
        (prev.ends_with(" _") || prev.ends_with("\t_") || prev == "_")
            && next.starts_with('+')
    });
    if !has_underscore_before_heading {
        return;
    }
    let mut i = 1usize;
    while i < elements.len() {
        if matches!(&elements[i], Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_)))
            && matches!(elements[i - 1], Element::LineBreak)
            && (i < 2 || !matches!(elements[i - 2], Element::LineBreak))
        {
            elements.insert(i, Element::LineBreak);
            i += 2;
        } else {
            i += 1;
        }
    }
}

fn wikidot_li_source_has_blank_after_deflist(source: &str) -> bool {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut last_dl = None;
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if trimmed.starts_with(':') && trimmed[1..].contains(':') {
            last_dl = Some(idx);
        }
    }
    let Some(dl_idx) = last_dl else {
        return false;
    };
    lines
        .get(dl_idx + 1)
        .is_some_and(|next| next.trim_matches([' ', '\t', '\r']).is_empty())
}

fn wikidot_explicit_list_ends_with_same_line_heading(
    element: &Element<'_>,
    list_source: &str,
) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    let Some(ListItem::Elements { elements, .. }) = items.last() else {
        return false;
    };
    if !matches!(elements.last(), Some(Element::Container(c)) if matches!(c.ctype(), ContainerType::Header(_)))
    {
        return false;
    }
    let last_line = list_source
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .trim_start_matches([' ', '\t']);
    last_line.starts_with('+')
}

thread_local! {
    static WIKIDOT_BORROWED_LIST_CLOSERS: std::cell::RefCell<Vec<(usize, bool)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

struct WikidotBorrowedListCloserGuard;

impl WikidotBorrowedListCloserGuard {
    fn push() -> Self {
        WIKIDOT_BORROWED_LIST_CLOSERS.with(|stack| stack.borrow_mut().push((0, false)));
        Self
    }
}

impl Drop for WikidotBorrowedListCloserGuard {
    fn drop(&mut self) {
        WIKIDOT_BORROWED_LIST_CLOSERS.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

fn wikidot_record_parent_borrowed_list_closer() {
    WIKIDOT_BORROWED_LIST_CLOSERS.with(|stack| {
        let mut stack = stack.borrow_mut();
        let len = stack.len();
        if len >= 2 {
            stack[len - 2].0 += 1;
        }
    });
}

fn wikidot_take_borrowed_list_closer() -> bool {
    WIKIDOT_BORROWED_LIST_CLOSERS.with(|stack| {
        let mut stack = stack.borrow_mut();
        if let Some((count, in_continuation)) = stack.last_mut()
            && *count > 0
        {
            *count -= 1;
            *in_continuation = true;
            return true;
        }
        false
    })
}

fn wikidot_in_borrowed_continuation() -> bool {
    WIKIDOT_BORROWED_LIST_CLOSERS.with(|stack| {
        stack
            .borrow()
            .iter()
            .any(|&(_, in_continuation)| in_continuation)
    })
}

fn wikidot_remaining_list_closers_ahead<'r, 't>(parser: &Parser<'r, 't>) -> usize
where
    'r: 't,
{
    let mut scan = parser.clone();
    let mut closers = 0usize;
    loop {
        if scan.current().token == Token::InputEnd || scan.at_hard_body_end_boundary() {
            break;
        }
        let before = scan.current().span.start;
        if scan.current().token == Token::LeftBlockEnd {
            let mut probe = scan.clone();
            if let Ok(name) = probe.get_end_block() {
                if !name.ends_with('_')
                    && (name.eq_ignore_ascii_case("ul")
                        || name.eq_ignore_ascii_case("ol"))
                {
                    closers += 1;
                }
                scan.update(&probe);
                if scan.current().span.start != before {
                    continue;
                }
            }
        }
        if scan.step().is_err() || scan.current().span.start == before {
            break;
        }
    }
    closers
}

fn wikidot_stopped_at_enclosing_collapsible_close<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if parser.current().token != Token::LeftBlockEnd
        || !parser.body_end_boundary_accepts("collapsible")
    {
        return false;
    }
    let mut probe = parser.clone();
    probe.get_end_block().is_ok_and(|name| {
        !name.ends_with('_') && name.eq_ignore_ascii_case("collapsible")
    })
}

fn parse_list_block_impl<'r, 't>(
    (block_rule, list_type): (&BlockRule, ListType),
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let rule_name = block_rule.name;
    debug!(
        "{name}/{rule_name}/{} head={in_head} score={flag_score}",
        list_type.name(),
    );

    let nested = parser.accepts_partial() == AcceptsPartial::ListItem;
    let wikidot = parser.settings().layout.legacy();
    let parser = &mut ParserWrap::new(parser, AcceptsPartial::ListItem);

    assert!(!flag_star, "List block doesn't allow star flag");
    assert_block_name(block_rule, name);

    if wikidot {
        parser.drop_wikidot_list_anchor_chromes_at(parser.wikidot_li_pairing_depth());
        parser.drop_wikidot_run_formations_at(parser.wikidot_li_pairing_depth());
    }

    let arguments = parser.get_head_map_wikidot(block_rule, in_head)?;
    let mut attributes = arguments.to_attribute_map(parser.settings());
    if wikidot {
        super::super::arguments::retain_wikidot_html_attributes(&mut attributes);
        normalize_wikidot_explist_id(&mut attributes);
        if name != block_rule.accepts_names[0] {
            attributes = AttributeMap::new();
        }
        if !nested
            && let Some(demoted) =
                try_consume_wikidot_post_table_unclosed_list_tail(parser, opener_start)
        {
            return ok!(false; demoted);
        }
    }
    // lihoist p6 (discriminated per LT46 and MF65b probes): a list head on
    // an item line stays literal in live only when the enclosing explicit
    // list is UNORDERED, the head is not an `ol`, and the body has no deep
    // marker line; otherwise the head opens a lost-owner formation.
    let head_name = block_rule.accepts_names[0];
    let li_head_for_gate = parser.wikidot_li_collect_head();
    let gate_body_end = li_head_for_gate.and_then(|head| {
        crate::parsing::rule::impls::line_owner::own_line_li_close_after(
            parser.full_text().inner(),
            head,
        )
        .or_else(|| parser.wikidot_li_body_end_by_head(head))
    });
    let gate_has_deep = gate_body_end.is_some_and(|end| {
        crate::parsing::rule::impls::line_owner::body_has_deep_marker(
            parser.full_text().inner(),
            opener_start,
            end,
        )
    });
    if wikidot
        && !parser.wikidot_enclosing_list_numbered()
        && !head_name.eq_ignore_ascii_case("ol")
        && crate::parsing::rule::impls::line_owner::head_on_list_item_line(
            parser.full_text().inner(),
            opener_start,
        )
        && li_head_for_gate.is_some()
        && !gate_has_deep
        && !crate::parsing::rule::impls::line_owner::list_closer_in_range(
            parser,
            opener_start,
            gate_body_end.unwrap_or(parser.full_text().inner().len()),
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if wikidot && parser.wikidot_li_pairing_depth() == 1 {
        parser.compute_wikidot_li_pairing();
        parser.compute_wikidot_li_cross_scan();
    }
    let raw_case_unclosed_list = false;
    if parser.settings().layout.legacy() && !parser.has_body_end_block(block_rule) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    // Live leaves the opener literal when a bare-scheme [[iframe]] head on the
    // line before the closer absorbed every closer for the block. Item 88: an
    // unowned-dissolve candidate accepts either list close, so both names
    // count against the greedy-tail veto.
    let nested_is_lowercase = name == block_rule.accepts_names[0];
    let nested_enclosing_depth = parser.wikidot_li_pairing_depth().saturating_sub(1);
    let nested_has_surplus_closers = wikidot
        && block_rule.is_list_container()
        && nested_enclosing_depth > 0
        && nested_is_lowercase
        && parser.body_end_boundary_accepts("collapsible")
        && wikidot_remaining_list_closers_ahead(parser) > nested_enclosing_depth;
    if wikidot
        && block_rule.is_list_container()
        && nested_enclosing_depth > 0
        && nested_is_lowercase
        && (parser.body_end_boundary_accepts("collapsible")
            || wikidot_in_borrowed_continuation()
            || wikidot_any_enclosing_explicit_list_is_upper())
        && wikidot_remaining_list_closers_ahead(parser) <= nested_enclosing_depth
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let greedy_names: &[&str] = if parser.wikidot_li_cross_list_close()
        || (block_rule.is_list_container()
            && (parser.wikidot_li_pairing_depth() <= 1 || nested_has_surplus_closers))
    {
        &["ul", "ol"]
    } else {
        &[block_rule.accepts_names[0]]
    };
    if wikidot
        && !raw_case_unclosed_list
        && parser.wikidot_greedy_tail_eats_closers(opener_start, greedy_names)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if wikidot
        && note_list_would_take_enclosing_closer(
            parser,
            opener_start,
            block_rule.accepts_names[0],
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if wikidot
        && parser.wikidot_li_pairing_depth() > 1
        && (!parser.wikidot_li_collect_inside_item()
            || !enclosing_same_kind_list_inside_li(
                parser.full_text().inner(),
                opener_start,
                block_rule.accepts_names[0],
            ))
        && same_kind_closers_ahead(parser, block_rule.accepts_names[0]) < 2
        && enclosing_same_kind_list_open(
            parser.full_text().inner(),
            opener_start,
            block_rule.accepts_names[0],
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let this_list_ordinal = if wikidot
        && parser.wikidot_li_pairing_depth() == 1
        && parser.in_wikidot_advanced_table_cell_body()
    {
        Some(parser.wikidot_cell_list_ordinal())
    } else {
        None
    };

    // BRIEF-CB91 (item 91(c) residual): a blank deeper quote row between the
    // list head and the degraded head triggers `display: inline` on live but
    // leaves no element, so the sighting is scanned here (head position, like
    // the shallower-text gate) and carried to the item pushes below as a
    // plain bool — no new parser state.
    let deeper_blank_before_content = wikidot
        && parser.has_deeper_blank_row_before_content(
            block_rule,
            parser.native_blockquote_depth().unwrap_or(0),
        );

    let is_list_container = block_rule.is_list_container();
    let never_close = wikidot && name != block_rule.accepts_names[0];
    let never_close_inline_opener = never_close
        && !parser.full_text().inner()[opener_start..parser.current().span.start]
            .contains('\n')
        && !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        );
    let inline_quote_unquoted_list = wikidot
        && is_list_container
        && parser.native_blockquote_depth().is_some()
        && !parser.full_text().inner()[opener_start..parser.current().span.start]
            .contains('\n')
        && !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        )
        && parser.has_inline_quoted_unquoted_list_close();
    let quote_context_body = inline_quote_unquoted_list
        || (wikidot
            && parser.native_blockquote_depth().is_some_and(|depth| {
                parser.has_native_blockquote_body_end(block_rule, depth)
                    || parser.has_surplus_quote_list_close(block_rule, depth)
                    || parser.has_shallower_quote_list_close(block_rule, depth)
                    || (is_list_container && parser.has_shallower_quote_li_close(depth))
                    || (is_list_container
                        && parser.has_shallower_quote_text_line(block_rule, depth))
                    || (is_list_container
                        && parser.has_shallower_quote_evaporation(block_rule, depth))
                    || (is_list_container
                        && parser.has_li_close_before_list_close(depth).is_some())
            }));
    let _scored_list_guard =
        wikidot.then(|| WikidotExplicitListScoredGuard::push(flag_score));
    let _upper_list_guard =
        wikidot.then(|| WikidotExplicitListUpperGuard::push(never_close));
    let _borrowed_closer_guard = wikidot.then(WikidotBorrowedListCloserGuard::push);
    let prev_never_close_cross =
        never_close.then(|| parser.set_wikidot_li_cross_list_close(true));
    let body = if quote_context_body {
        let body_start = if inline_quote_unquoted_list {
            BlockBodyStart::Inline
        } else {
            BlockBodyStart::NextPhysicalLine
        };
        parser.get_body_elements_with_literal_quote_context(
            block_rule, false, body_start, None,
        )
    } else {
        parser.get_body_elements(block_rule, false)
    };
    if let Some(prev) = prev_never_close_cross {
        parser.set_wikidot_li_cross_list_close(prev);
    }
    let body = body?;
    let fused_close = parser.wikidot_body_closed_with_fused_close(block_rule);
    let list_end = parser.current().span.start;
    let closer_has_same_line_residual =
        !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) && !wikidot_list_closer_residual_is_blank(parser);
    // A closer on a list-item line (`* [[/ul]]`, `# [[/ul]]`) leaves no
    // post-list break in live: with a bullet marker the break is dropped,
    // with a numbered marker an empty unclosed anchor list takes its
    // place (LT46 s-family probes).
    let closer_line_marker = if wikidot && !fused_close {
        crate::parsing::rule::impls::line_owner::consumed_closer_line_marker(
            parser,
            list_end,
            block_rule.accepts_names[0],
        )
    } else {
        None
    };
    let (mut elements, mut errors, _) = body.into();
    if wikidot
        && parser.wikidot_li_pairing_depth() > 1
        && wikidot_stopped_at_enclosing_collapsible_close(parser)
    {
        wikidot_record_parent_borrowed_list_closer();
    }
    let mut borrowed_closer_splits: Vec<usize> = Vec::new();
    if wikidot && !never_close {
        while wikidot_take_borrowed_list_closer() {
            let before = parser.current().span.start;
            let segment_result = if quote_context_body {
                parser.get_body_elements_with_literal_quote_context(
                    block_rule,
                    false,
                    BlockBodyStart::NextPhysicalLine,
                    None,
                )
            } else {
                parser.get_body_elements(block_rule, false)
            };
            let Ok(segment) = segment_result else {
                break;
            };
            let (segment_elements, segment_errors, _) = segment.into();
            let moved = parser.current().span.start != before;
            borrowed_closer_splits.push(elements.len());
            elements.extend(segment_elements);
            errors.extend(segment_errors);
            if !moved {
                break;
            }
        }
    }
    // BRIEF-UE57b: pre-li soft-end left the body empty. Live dissolves
    // the list entirely — emit nothing instead of the
    // dissolve-to-break the ordinary empty body uses.
    if parser.take_wikidot_evaporated_list() {
        return ok!(false; Elements::None, errors);
    }

    let mut never_close_unclosed = false;
    let mut never_close_swallowed_break = false;
    let mut never_close_had_tail = false;
    let mut never_close_had_post_close_tail = false;
    let mut never_close_absorbed_scored = false;
    let mut close_upper_in_cell_blank = false;
    let mut list_end = if !borrowed_closer_splits.is_empty() {
        parser.current().span.start
    } else {
        list_end
    };
    let mut fused_close = fused_close;
    let mut closer_line_marker = closer_line_marker;
    if never_close {
        if parser.wikidot_li_collect_inside_item()
            || (nested && wikidot_enclosing_explicit_list_is_upper())
        {
            if parser.wikidot_li_collect_inside_item() {
                let full = parser.full_text().inner();
                let body_slice = full
                    .get(opener_start..list_end)
                    .unwrap_or("")
                    .trim_end_matches([' ', '\t', '\r']);
                let had_blank_before_close = body_slice
                    .len()
                    .checked_sub(7)
                    .filter(|&idx| body_slice.is_char_boundary(idx))
                    .and_then(|idx| {
                        let tail = &body_slice[idx..];
                        (tail.eq_ignore_ascii_case("[[/ul]]")
                            || tail.eq_ignore_ascii_case("[[/ol]]"))
                        .then(|| &body_slice[..idx])
                    })
                    .is_some_and(|before_close| {
                        before_close.ends_with("\n\n")
                            || before_close.ends_with("\r\n\r\n")
                    });
                let had_blank_after_close =
                    wikidot_blank_after_position(full, parser.current().span.start);
                WIKIDOT_FLATTENED_UPPER_META.set((
                    flag_score,
                    had_blank_before_close,
                    had_blank_after_close,
                ));
            } else {
                WIKIDOT_UPPER_LAST_ABSORBED_SCORED.set(flag_score);
            }
            strip_newlines(&mut elements);
            if fused_close {
                elements.push(text!("]"));
            }
            return ok!(false; elements, errors);
        }
        let has_items = elements.iter().any(|element| {
            matches!(element, Element::Partial(PartialElement::ListItem(_)))
        });
        if has_items {
            let close_upper_before_container = !nested
                && wikidot_rest_starts_with_container_close(
                    parser,
                    parser.current().span.start,
                );
            let close_upper_as_sibling = !nested
                && flag_score
                && !parser.in_footnote()
                && !parser.in_wikidot_advanced_table_cell_body()
                && parser.body_end_boundaries_is_empty()
                && wikidot_rest_starts_with_blank_explicit_list(
                    parser.full_text().inner(),
                    parser.current().span.start,
                );
            close_upper_in_cell_blank = !nested
                && flag_score
                && parser.in_wikidot_advanced_table_cell_body()
                && elements.iter().any(|element| {
                    matches!(
                        element,
                        Element::Partial(PartialElement::ListItem(ListItem::Elements {
                            elements,
                            ..
                        })) if elements.iter().any(|child| {
                            matches!(
                                child,
                                Element::Container(container)
                                    if container.ctype() == ContainerType::Paragraph
                            )
                        })
                    )
                });
            let footnote_upper = !close_upper_as_sibling
                && !close_upper_in_cell_blank
                && !close_upper_before_container
                && parser.in_footnote()
                && wikidot_source_ends_with_list_close(
                    parser.full_text().inner(),
                    parser.current().span.start,
                    block_rule,
                );
            let align_upper_stop = ["<", "=", ">", "=="]
                .into_iter()
                .find(|&sym| parser.body_end_boundary_accepts(sym));
            let div_upper = !close_upper_as_sibling
                && !close_upper_in_cell_blank
                && !close_upper_before_container
                && !footnote_upper
                && !nested
                && ((flag_score && parser.body_end_boundary_accepts("div"))
                    || align_upper_stop.is_some())
                && wikidot_rest_starts_with_blank_explicit_list(
                    parser.full_text().inner(),
                    parser.current().span.start,
                );
            if footnote_upper || div_upper {
                let stop_block = if footnote_upper {
                    "footnote"
                } else {
                    align_upper_stop.unwrap_or("div")
                };
                let stop_close_marker = format!("[[/{stop_block}]]");
                let saved_depth = parser.wikidot_li_pairing_depth();
                parser.set_wikidot_li_pairing_depth(0);
                let mut saw_blank_before_align_tail = false;
                while parser.current().token != Token::InputEnd {
                    if parser.current().token == Token::LeftBlockEnd {
                        let tail =
                            &parser.full_text().inner()[parser.current().span.start..];
                        if tail.get(..stop_close_marker.len()).is_some_and(|prefix| {
                            prefix.eq_ignore_ascii_case(&stop_close_marker)
                        }) {
                            break;
                        }
                    }
                    if matches!(
                        parser.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
                    ) {
                        if !flag_score
                            && align_upper_stop.is_some()
                            && parser.current().token == Token::ParagraphBreak
                            && !never_close_had_post_close_tail
                        {
                            saw_blank_before_align_tail = true;
                        }
                        if parser.step().is_err() {
                            break;
                        }
                        continue;
                    }
                    if saw_blank_before_align_tail {
                        saw_blank_before_align_tail = false;
                        if let Some(Element::Partial(PartialElement::ListItem(
                            ListItem::Elements {
                                elements: item_els, ..
                            },
                        ))) = elements.iter_mut().rfind(|el| {
                            matches!(
                                el,
                                Element::Partial(PartialElement::ListItem(
                                    ListItem::Elements { .. }
                                ))
                            )
                        }) {
                            item_els.push(Element::LineBreak);
                        }
                    }
                    let step_before = parser.current().span.start;
                    let Ok(segment) = crate::parsing::consume::consume(parser) else {
                        break;
                    };
                    let (el, errs, _) = segment.into();
                    match el {
                        Elements::None => {}
                        Elements::Single(e) => {
                            if !e.is_whitespace() {
                                never_close_had_tail = true;
                                never_close_had_post_close_tail = true;
                            }
                            elements.push(e);
                        }
                        Elements::Multiple(es) => {
                            if es.iter().any(|e| !e.is_whitespace()) {
                                never_close_had_tail = true;
                                never_close_had_post_close_tail = true;
                            }
                            elements.extend(es);
                        }
                    }
                    errors.extend(errs);
                    if parser.current().span.start == step_before {
                        break;
                    }
                }
                parser.set_wikidot_li_pairing_depth(saved_depth);
            }
            WIKIDOT_UPPER_LAST_ABSORBED_SCORED.set(false);
            while !close_upper_as_sibling
                && !close_upper_in_cell_blank
                && !close_upper_before_container
                && !footnote_upper
                && !div_upper
                && wikidot_source_ends_with_list_close(
                    parser.full_text().inner(),
                    parser.current().span.start,
                    block_rule,
                )
            {
                let close_byte = wikidot_next_list_close(
                    parser.full_text().inner(),
                    parser.current().span.start,
                    block_rule,
                );
                if let Some(close_byte) = close_byte {
                    parser.set_wikidot_literal_list_close_at(close_byte);
                }
                let before = parser.current().span.start;
                let blank_after_swallowed_close =
                    wikidot_blank_after_position(parser.full_text().inner(), before);
                let prev_cross = parser.set_wikidot_li_cross_list_close(true);
                let segment_result = if quote_context_body {
                    parser.get_body_elements_with_literal_quote_context(
                        block_rule,
                        false,
                        BlockBodyStart::NextPhysicalLine,
                        None,
                    )
                } else {
                    parser.get_body_elements(block_rule, false)
                };
                parser.set_wikidot_li_cross_list_close(prev_cross);
                if let Some(close_byte) = close_byte {
                    parser.clear_wikidot_literal_list_close_at(close_byte);
                }
                let segment = segment_result?;
                let (segment_elements, segment_errors, _) = segment.into();
                let had_loose_after_last_item = elements
                    .iter()
                    .rposition(|element| {
                        matches!(element, Element::Partial(PartialElement::ListItem(_)))
                    })
                    .is_some_and(|last_item_idx| {
                        elements[last_item_idx + 1..]
                            .iter()
                            .any(|element| !element.is_whitespace())
                    });
                if segment_elements
                    .iter()
                    .any(|element| !element.is_whitespace())
                {
                    never_close_had_tail = true;
                    never_close_had_post_close_tail = true;
                    if blank_after_swallowed_close && !flag_score {
                        if had_loose_after_last_item {
                            if !matches!(
                                elements.last(),
                                Some(Element::LineBreak | Element::LineBreaks(_))
                            ) && !matches!(
                                segment_elements.first(),
                                Some(Element::LineBreak | Element::LineBreaks(_))
                            ) {
                                elements.push(Element::LineBreak);
                            }
                        } else {
                            never_close_swallowed_break = true;
                        }
                    }
                }
                let moved = parser.current().span.start != before;
                elements.extend(segment_elements);
                errors.extend(segment_errors);
                if !moved {
                    break;
                }
            }
            never_close_absorbed_scored =
                WIKIDOT_UPPER_LAST_ABSORBED_SCORED.replace(false);
            if !never_close_had_tail
                && let Some(last_item_idx) = elements.iter().rposition(|element| {
                    matches!(element, Element::Partial(PartialElement::ListItem(_)))
                })
            {
                never_close_had_tail = elements[last_item_idx + 1..]
                    .iter()
                    .any(|element| !element.is_whitespace());
            }
            if !close_upper_as_sibling
                && !close_upper_in_cell_blank
                && !close_upper_before_container
                && !div_upper
            {
                never_close_unclosed = true;
                list_end = parser.current().span.start;
                fused_close = false;
                closer_line_marker = None;
            }
        } else {
            strip_newlines(&mut elements);
            if fused_close {
                elements.push(text!("]"));
            }
            if flag_score {
                let mut marker_attrs = AttributeMap::new();
                marker_attrs.insert(
                    crate::parsing::inline_format::WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER,
                    Cow::Borrowed(""),
                );
                let container = Element::Container(Container::new(
                    ContainerType::Span,
                    elements,
                    marker_attrs,
                ));
                return ok!(closer_has_same_line_residual; container, errors);
            }
            if !closer_has_same_line_residual {
                elements.push(Element::LineBreak);
            }
            return ok!(closer_has_same_line_residual; elements, errors);
        }
    }

    // BRIEF-MF65b: anchor chromes stamped at this list's depth by numbered
    // lost-owner formations closing in its body; counted before the take,
    // because the escaped case moves them to the pending slot.
    let hoist_count = if wikidot {
        parser.wikidot_list_anchor_chromes_len_at(parser.wikidot_li_pairing_depth())
    } else {
        0
    };
    // Anchor lists for decomposed numbered lost-owner formations inside
    // this list's body (LT46 p23-ord): re-emitted after this list's
    // close when it is numbered (the L85 slot below), dropped otherwise.
    let anchor_chromes = if wikidot {
        parser.take_wikidot_list_anchor_chromes_at(parser.wikidot_li_pairing_depth())
    } else {
        Vec::new()
    };
    let anchor_unstarred = if wikidot {
        parser.take_wikidot_anchor_unstarred_at(parser.wikidot_li_pairing_depth())
    } else {
        false
    };

    let mut items = Vec::new();
    let mut literal_elements = Vec::new();
    let mut partial_item_indices: Vec<usize> = Vec::new();
    let mut partial_count = 0usize;
    let mut skipped_empty_partial = false;

    // BRIEF-F7R83 (b/c): degraded (none-styled) items form in the element
    // loop below, never through parse_list_item's segment assembly, so the
    // post-heading wrap gate arrives as a plain bool (frame || follower).
    // BRIEF-RM83 shape 4: the follower can also VETO the frame wrap (a
    // formed flat-pair head / heading / `----` right after the closer).
    let wrap_gates = if wikidot {
        wikidot_list_wrap_gates(parser, opener_start)
    } else {
        WikidotListWrapGates {
            wrap_enclosing: false,
            frame_wraps: false,
            mid_join_enclosed: false,
            head_is_own_line: false,
        }
    };
    let li_wrap_enclosing = wrap_gates.wrap_enclosing;
    let mid_join_enclosed = wrap_gates.mid_join_enclosed;
    let head_is_own_line = wrap_gates.head_is_own_line;

    if flag_score {
        strip_newlines(&mut elements);
    }

    if elements.is_empty() {
        if parser.settings().layout.legacy() {
            return if nested {
                if fused_close {
                    ok!(false; text!("]"), errors)
                } else {
                    ok!(false; Elements::None, errors)
                }
            } else {
                record_wikidot_explicit_list_end(parser);
                if parser.wikidot_preserve_empty_lists()
                    && parser.body_end_boundaries_is_empty()
                {
                    let empty_list = Element::List {
                        ltype: list_type,
                        items: Vec::new(),
                        attributes: attributes.clone(),
                        wikidot_explicit_block: true,
                        wikidot_marker_head_spawn: false,
                        wikidot_unclosed: false,
                    };
                    if fused_close {
                        ok!(false; vec![empty_list, text!("]")], errors)
                    } else {
                        ok!(false; empty_list, errors)
                    }
                } else if fused_close {
                    parser.mark_wikidot_math_image_occupied();
                    ok!(false; text!("]"), errors)
                } else if flag_score {
                    let mut marker_attrs = AttributeMap::new();
                    marker_attrs.insert(
                        crate::parsing::inline_format::WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER,
                        Cow::Borrowed(""),
                    );
                    let bridge = Element::Container(Container::new(
                        ContainerType::Span,
                        Vec::new(),
                        marker_attrs,
                    ));
                    ok!(false; bridge, errors)
                } else {
                    ok!(false; Element::LineBreak, errors)
                }
            };
        }
        return Err(parser.make_err(ParseErrorKind::ListEmpty));
    }

    let content_follows = wikidot_content_follows(parser.remaining());

    let cross_keep_empty = wikidot
        && parser.wikidot_explicit_list_yield_tail_peek()
        && parser.has_wikidot_li_tail_transfer()
        && parser.wikidot_cell_div_li_opener().is_some()
        && parser.wikidot_table_wrapped_by_flat_block();
    let opener_line_trailing_space = wikidot
        && !flag_score
        && wikidot_list_opener_has_trailing_space(
            parser.full_text().inner(),
            opener_start,
        );
    let (nested_explicit_scored_flags, has_crossed_collapsible, top_li_leading_nl_flags) =
        if wikidot {
            let body_slice = &parser.full_text().inner()[opener_start..list_end];
            let inner_body = body_slice
                .find("]]")
                .map(|offset| &body_slice[offset + 2..])
                .unwrap_or("");
            (
                wikidot_top_level_nested_list_scored_flags(inner_body),
                wikidot_list_body_has_unclosed_collapsible(inner_body),
                wikidot_top_level_li_leading_nl_flags(inner_body),
            )
        } else {
            (Vec::new(), false, Vec::new())
        };
    let literal_item_options = LiteralListItemOptions {
        append_to_last: wikidot,
        outer_list_is_scored: flag_score,
        content_follows,
        f7_enclosing: li_wrap_enclosing,
        deeper_blank_before_content,
        has_crossed_collapsible,
    };
    let mut nested_explicit_list_idx = 0usize;
    let mut borrowed_split_no_append = false;
    let mut never_close_loose_prefix: Vec<Element<'t>> = Vec::new();

    for (element_idx, element) in elements.into_iter().enumerate() {
        if borrowed_closer_splits.contains(&element_idx) {
            push_literal_list_item(
                &mut items,
                &mut literal_elements,
                LiteralListItemOptions {
                    append_to_last: literal_item_options.append_to_last
                        && !borrowed_split_no_append,
                    ..literal_item_options
                },
            );
            borrowed_split_no_append = true;
        }
        match element {
            Element::Partial(PartialElement::ListItem(list_item)) => {
                if wikidot
                    && !flag_score
                    && items.is_empty()
                    && segment_starts_with_literal_li(&literal_elements)
                {
                    strip_wikidot_blank_breaks_in_literal_li_prefix(
                        parser.full_text().inner(),
                        &mut literal_elements,
                    );
                }
                if wikidot && flag_score {
                    restore_wikidot_scored_list_literal_pipe_breaks(
                        parser.full_text().inner(),
                        &mut literal_elements,
                    );
                }
                if opener_line_trailing_space
                    && items.is_empty()
                    && literal_elements
                        .iter()
                        .any(|element| !element.is_whitespace())
                    && !matches!(literal_elements.first(), Some(Element::LineBreak))
                {
                    literal_elements.insert(0, Element::LineBreak);
                }
                let pre_li_after_native_list =
                    wikidot
                        && partial_count == 0
                        && literal_elements.iter().any(|el| !el.is_whitespace())
                        && match items.last() {
                            Some(ListItem::SubList { element }) => matches!(
                                element.as_ref(),
                                Element::List {
                                    wikidot_explicit_block: false,
                                    ..
                                }
                            ),
                            Some(ListItem::Elements {
                                elements,
                                attributes,
                            }) => {
                                attributes.get().get("style").is_some_and(|s| {
                                    s == "list-style: none; display: inline"
                                }) && matches!(
                                    elements.first(),
                                    Some(Element::List {
                                        wikidot_explicit_block: false,
                                        ..
                                    })
                                )
                            }
                            _ => false,
                        };
                if pre_li_after_native_list {
                    inline_wikidot_sublist_item(&mut items);
                    let list_body_source = parser
                        .full_text()
                        .inner()
                        .get(opener_start..list_end)
                        .unwrap_or("");
                    let split_lead =
                        wikidot_li_has_split_literal_lead(&list_item, list_body_source);
                    if let Some(ListItem::Elements {
                        elements: item_elements,
                        ..
                    }) = items.last_mut()
                    {
                        if split_lead {
                            join_wikidot_mid_list_literals(
                                parser.full_text().inner(),
                                item_elements,
                                &mut literal_elements,
                            );
                        } else {
                            while literal_elements.first().is_some_and(|el| {
                                matches!(el, Element::LineBreak | Element::LineBreaks(_))
                            }) {
                                literal_elements.remove(0);
                            }
                            while literal_elements.last().is_some_and(|el| {
                                matches!(el, Element::LineBreak | Element::LineBreaks(_))
                            }) {
                                literal_elements.pop();
                            }
                            item_elements.append(&mut literal_elements);
                        }
                    }
                } else if never_close_unclosed
                    && !nested
                    && !parser.in_footnote()
                    && !parser.in_wikidot_advanced_table_cell_body()
                    && items.is_empty()
                    && partial_count == 0
                    && literal_elements.iter().any(|el| !el.is_whitespace())
                {
                    while literal_elements.first().is_some_and(Element::is_whitespace) {
                        literal_elements.remove(0);
                    }
                    while literal_elements.last().is_some_and(Element::is_whitespace) {
                        literal_elements.pop();
                    }
                    never_close_loose_prefix.append(&mut literal_elements);
                } else {
                    let after_list =
                        parser.full_text().inner().get(list_end..).unwrap_or("");
                    let scored_native_list_post_prose = wikidot
                        && flag_score
                        && !nested
                        && literal_item_options.append_to_last
                        && !borrowed_split_no_append
                        && wikidot_after_scored_close_has_single_nl_prose(after_list)
                        && matches!(
                            items.last(),
                            Some(ListItem::Elements { elements: prev_els, .. })
                                if matches!(
                                    prev_els.last(),
                                    Some(Element::List { wikidot_explicit_block: false, .. })
                                )
                        )
                        && literal_elements.iter().all(|el| {
                            el.paragraph_safe()
                                || matches!(
                                    el,
                                    Element::LineBreak | Element::LineBreaks(_)
                                )
                        })
                        && literal_elements.iter().any(|el| {
                            !el.is_whitespace()
                                && !matches!(
                                    el,
                                    Element::LineBreak | Element::LineBreaks(_)
                                )
                        });
                    if scored_native_list_post_prose
                        && let Some(ListItem::Elements {
                            elements: prev_els, ..
                        }) = items.last_mut()
                    {
                        let mut tail = std::mem::take(&mut literal_elements);
                        while tail.first().is_some_and(|el| {
                            el.is_whitespace()
                                || matches!(
                                    el,
                                    Element::LineBreak | Element::LineBreaks(_)
                                )
                        }) {
                            tail.remove(0);
                        }
                        while tail.last().is_some_and(|el| {
                            el.is_whitespace()
                                || matches!(
                                    el,
                                    Element::LineBreak | Element::LineBreaks(_)
                                )
                        }) {
                            tail.pop();
                        }
                        prev_els.push(Element::Container(Container::new(
                            ContainerType::Paragraph,
                            tail,
                            AttributeMap::new(),
                        )));
                    } else {
                        push_literal_list_item(
                            &mut items,
                            &mut literal_elements,
                            LiteralListItemOptions {
                                append_to_last: literal_item_options.append_to_last
                                    && !borrowed_split_no_append,
                                ..literal_item_options
                            },
                        );
                    }
                }
                borrowed_split_no_append = false;
                partial_count += 1;
                let empty_partial = matches!(
                    &list_item,
                    ListItem::Elements { elements, .. } if elements.is_empty()
                );
                if empty_partial {
                    skipped_empty_partial = true;
                }
                if !empty_partial || cross_keep_empty || wikidot {
                    // NLFG (G): in the Wikidot layout an empty explicit item
                    // is kept as a plain-item boundary: following literal
                    // content starts (or joins) a plain item, never a
                    // none-styled degraded item (saved-page probes
                    // muse-probe-nlfg-g*). Still-empty items are removed
                    // after the loop.
                    partial_item_indices.push(items.len());
                    items.push(list_item);
                }
            }

            element @ Element::List { .. } => {
                let is_explicit_nested_list = matches!(
                    element,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    }
                );
                let (child_explicit_scored, child_has_blank_li) =
                    if is_explicit_nested_list {
                        let info = nested_explicit_scored_flags
                            .get(nested_explicit_list_idx)
                            .copied()
                            .unwrap_or((false, false));
                        nested_explicit_list_idx += 1;
                        info
                    } else {
                        (false, false)
                    };
                let preserve_break_before_unscored_nested = wikidot
                    && is_explicit_nested_list
                    && !child_explicit_scored
                    && literal_elements.iter().any(|el| !el.is_whitespace())
                    && matches!(literal_elements.last(), Some(Element::LineBreak));
                // PU81 (plainul-text-mid): literal content between two
                // native lists joins the open list-derived item instead of
                // starting a degraded none-styled item (saved-page probes
                // muse-probe-pu81-*): each blank-separated run wraps as one
                // paragraph (MIDBLANK probes muse-probe-midblank-*), formed
                // blocks join as-is. DIVMID: the same join runs inside an
                // enclosing flat frame or table cell (saved-page probes
                // muse-probe-divmid-*); F7PROBE: it also runs at page root
                // under any follower (saved-page probes
                // muse-probe-f7probe-root-mid-*). The arriving list then
                // joins the same item through the ordinary push below.
                // Whitespace-only gaps keep the old merge path. Explicit
                // [[li]] partials, scored/nested lists, and hoisted heads
                // keep the old behavior (unprobed or live-split there).
                if wikidot
                    && !nested
                    && (!li_wrap_enclosing || head_is_own_line)
                    && partial_count == 0
                    && literal_elements
                        .iter()
                        .any(|element| !element.is_whitespace())
                    && matches!(
                        items.last(),
                        Some(ListItem::SubList { .. } | ListItem::Elements { .. }),
                    )
                {
                    inline_wikidot_sublist_item(&mut items);
                    if let Some(ListItem::Elements {
                        elements: item_elements,
                        ..
                    }) = items.last_mut()
                    {
                        join_wikidot_mid_list_literals(
                            parser.full_text().inner(),
                            item_elements,
                            &mut literal_elements,
                        );
                    }
                } else {
                    // MIDBLANK (before-first): text before the first native
                    // list splits at blank gaps like live (the body-leading
                    // run stays bare, the rest wrap as paragraphs;
                    // muse-probe-midblank-before-*). Only the plain
                    // before-first creation qualifies: anywhere else with
                    // content here is scored/nested/enclosed/partial shaped.
                    if wikidot && !nested && partial_count == 0 && items.is_empty() {
                        if flag_score && child_explicit_scored {
                            let edge = if child_has_blank_li {
                                BareRunEdge::First
                            } else {
                                BareRunEdge::Both
                            };
                            wikidot_assemble_blank_runs(
                                parser.full_text().inner(),
                                &mut literal_elements,
                                edge,
                            );
                        } else if !li_wrap_enclosing {
                            wikidot_assemble_blank_runs(
                                parser.full_text().inner(),
                                &mut literal_elements,
                                BareRunEdge::First,
                            );
                        }
                    }
                    push_literal_list_item(
                        &mut items,
                        &mut literal_elements,
                        literal_item_options,
                    );
                }
                if wikidot && matches!(items.last(), Some(ListItem::SubList { .. })) {
                    // Live puts sibling native lists under one outer item:
                    // each interior list joins the open inline-styled item
                    // instead of opening one of its own.
                    if let Some(ListItem::SubList { element: sub }) = items.pop() {
                        let mut attributes = AttributeMap::new();
                        assert!(
                            attributes.insert(
                                "style",
                                cow!("list-style: none; display: inline")
                            )
                        );
                        items.push(ListItem::Elements {
                            elements: vec![*sub],
                            attributes,
                        });
                    }
                }
                if parser.settings().layout.legacy()
                    && let Some(ListItem::Elements { elements, .. }) = items.last_mut()
                {
                    if preserve_break_before_unscored_nested
                        && !matches!(elements.last(), Some(Element::LineBreak))
                    {
                        elements.push(Element::LineBreak);
                    }
                    elements.push(element);
                    continue;
                }
                let element = Box::new(element);
                items.push(ListItem::SubList { element });
            }

            element
                if element.is_whitespace()
                    && literal_elements.is_empty()
                    && !(wikidot
                        && matches!(
                            &element,
                            Element::Text(text)
                                if !text.is_empty()
                                    && text.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
                        )
                        && matches!(
                            items.last(),
                            Some(ListItem::Elements { elements, .. })
                                if !elements.is_empty()
                                    && !matches!(elements.last(), Some(Element::List { .. }))
                        )) =>
            {
                continue;
            }

            element => literal_elements.push(element),
        }
    }
    // PU81 (plainul-text-mid): trailing literal content after a lone native
    // list joins it as one inline-styled item with the text bare
    // (saved-page probes muse-probe-pu81-after-*). The ordinary append
    // path below then glues the text exactly like the multi-list case.
    // DIVMID: inside an enclosing flat frame the frame's paragraph flow owns
    // the tail, so the same text joins as a paragraph instead
    // (saved-page probes muse-probe-divmid-div-after-ul/-div-mid-tail).
    // MIDBLANK: blank-separated trailing runs split like live (every run
    // but the body-final one wraps as a paragraph;
    // muse-probe-midblank-after-*).
    let mut trailing_joined = false;
    if wikidot
        && !nested
        && partial_count == 0
        && literal_elements
            .iter()
            .any(|element| !element.is_whitespace())
    {
        let joined_frame_tail = mid_join_enclosed
            && join_wikidot_frame_tail_literals(
                parser.full_text().inner(),
                &mut items,
                &mut literal_elements,
            );
        if !joined_frame_tail
            && !li_wrap_enclosing
            && matches!(items.last(), Some(ListItem::SubList { .. }))
        {
            inline_wikidot_sublist_item(&mut items);
            wikidot_assemble_blank_runs(
                parser.full_text().inner(),
                &mut literal_elements,
                BareRunEdge::Last,
            );
            trailing_joined = true;
        }
    }
    // MIDBLANK (text-only and degraded appends): a list-free body splits
    // like live (the body-leading and body-final runs stay bare, interior
    // runs wrap; muse-probe-midblank-textonly-*), and text appended to a
    // degraded item after its lists splits like the trailing path above
    // (muse-probe-midblank-before-after-blank).
    if !trailing_joined && wikidot && partial_count == 0 {
        if items.is_empty() {
            let after_list = parser.full_text().inner().get(list_end..).unwrap_or("");
            let list_body_source = parser
                .full_text()
                .inner()
                .get(opener_start..list_end)
                .unwrap_or("");
            let nested_scored_li_close_trailing_prose = (nested
                || parser.wikidot_li_pairing_depth() > 1)
                && flag_score
                && !parser.in_wikidot_span_body()
                && !parser.in_wikidot_size_body()
                && (has_literal_li_close_text(&literal_elements)
                    || list_body_source.to_ascii_lowercase().contains("[[/li]]")
                    || after_list
                        .trim_start_matches([' ', '\t', '\r', '\n'])
                        .get(..7)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/li]]")))
                && wikidot_after_scored_close_has_trailing_prose(after_list);
            if nested_scored_li_close_trailing_prose {
                wikidot_wrap_scored_blank_runs(
                    parser.full_text().inner(),
                    &mut literal_elements,
                );
            } else {
                let bare_edge = if wrap_gates.frame_wraps {
                    let has_three_plus_runs = flag_score
                        && literal_elements.iter().all(Element::paragraph_safe)
                        && wikidot_split_blank_runs(
                            parser.full_text().inner(),
                            literal_elements.clone(),
                        )
                        .len()
                            >= 3;
                    if flag_score
                        && has_literal_li_close_text(&literal_elements)
                        && (has_three_plus_runs
                            || wikidot_rest_starts_with_container_close(parser, list_end))
                    {
                        BareRunEdge::Both
                    } else {
                        BareRunEdge::First
                    }
                } else if !nested
                    && flag_score
                    && !parser.in_wikidot_span_body()
                    && !parser.in_wikidot_size_body()
                    && has_literal_li_close_text(&literal_elements)
                    && (wikidot_after_scored_close_has_trailing_prose(after_list)
                        || wikidot_after_scored_close_has_blank_line_prose(after_list)
                        || parser.in_wikidot_advanced_table_cell_body())
                {
                    BareRunEdge::First
                } else {
                    BareRunEdge::Both
                };
                wikidot_assemble_blank_runs(
                    parser.full_text().inner(),
                    &mut literal_elements,
                    bare_edge,
                );
            }
        } else if !li_wrap_enclosing
            && !nested
            && matches!(items.last(), Some(ListItem::Elements { .. }))
        {
            wikidot_assemble_blank_runs(
                parser.full_text().inner(),
                &mut literal_elements,
                BareRunEdge::Last,
            );
        }
    }
    if never_close_swallowed_break
        && literal_elements
            .iter()
            .any(|element| !element.is_whitespace())
        && let Some(ListItem::Elements {
            elements: item_elements,
            ..
        }) = items.last_mut()
    {
        item_elements.push(Element::LineBreak);
    }
    if wikidot && flag_score {
        restore_wikidot_scored_list_literal_pipe_breaks(
            parser.full_text().inner(),
            &mut literal_elements,
        );
    }
    if wikidot && matches!(items.last(), Some(ListItem::Elements { .. })) {
        strip_wikidot_blank_after_literal_li_close(
            &mut literal_elements,
            &parser.full_text().inner()[opener_start..list_end],
        );
    }
    if opener_line_trailing_space
        && items.is_empty()
        && literal_elements
            .iter()
            .any(|element| !element.is_whitespace())
        && !matches!(literal_elements.first(), Some(Element::LineBreak))
    {
        literal_elements.insert(0, Element::LineBreak);
    }
    let mut preserved_math_tail_paragraph = false;
    let mut loose_tail_merged = false;
    let scored_trailing_space_blank = wikidot
        && flag_score
        && !nested
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_space_blank_content(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
        );
    let scored_span_tail_merge = wikidot
        && flag_score
        && !nested
        && (parser.in_wikidot_span_body() || parser.in_wikidot_scored_span_body());
    let scored_container_loose_tail = wikidot
        && flag_score
        && !nested
        && !parser.body_end_boundaries_is_empty()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body();
    let scored_root_two_run_tail = wikidot
        && flag_score
        && !nested
        && parser.body_end_boundaries_is_empty()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body();
    let nested_scored_two_run_tail = wikidot && flag_score && nested;
    if wikidot
        && (((!flag_score
            || scored_trailing_space_blank
            || scored_span_tail_merge
            || scored_container_loose_tail
            || scored_root_two_run_tail)
            && !nested)
            || nested_scored_two_run_tail)
        && partial_count > 0
        && literal_elements.iter().any(|el| !el.is_whitespace())
        && let Some(ListItem::Elements {
            elements: item_elements,
            ..
        }) = items.last_mut()
        && matches!(
            item_elements.last(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph
        )
    {
        if scored_trailing_space_blank || scored_span_tail_merge {
            let blank_segments = wikidot_split_blank_runs(
                parser.full_text().inner(),
                literal_elements.clone(),
            );
            if matches!(
                blank_segments.first(),
                Some(WikidotBlankSegment::Run { .. })
            ) {
                let mut seg_iter = blank_segments.into_iter();
                if let Some(WikidotBlankSegment::Run {
                    elements: first_run,
                    ..
                }) = seg_iter.next()
                    && let Some(Element::Container(container)) = item_elements.last_mut()
                {
                    container.elements_mut().extend(first_run);
                    let mut rebuilt = Vec::new();
                    for seg in seg_iter {
                        match seg {
                            WikidotBlankSegment::Run { elements: run, .. } => {
                                rebuilt.extend(run);
                            }
                            WikidotBlankSegment::Other(other) => rebuilt.push(*other),
                        }
                    }
                    literal_elements = rebuilt;
                }
            }
        } else {
            let blank_segments = wikidot_split_blank_runs(
                parser.full_text().inner(),
                literal_elements.clone(),
            );
            if blank_segments.len() >= 2
                && matches!(
                    (&blank_segments[0], &blank_segments[1]),
                    (
                        WikidotBlankSegment::Run { .. },
                        WikidotBlankSegment::Run {
                            blank_before: true,
                            ..
                        }
                    )
                )
            {
                let mut seg_iter = blank_segments.into_iter();
                if let Some(WikidotBlankSegment::Run {
                    elements: first_run,
                    ..
                }) = seg_iter.next()
                    && let Some(Element::Container(container)) = item_elements.last_mut()
                {
                    container.elements_mut().extend(first_run);
                    let remaining: Vec<_> = seg_iter.collect();
                    let last_run_idx = remaining
                        .iter()
                        .rposition(|seg| matches!(seg, WikidotBlankSegment::Run { .. }));
                    let wrap_final_run = if !flag_score {
                        !parser.body_end_boundaries_is_empty() || parser.in_wikidot_span_body()
                    } else if scored_container_loose_tail {
                        parser.in_wikidot_advanced_table_cell_body()
                            || !wikidot_rest_starts_with_immediate_bare_close(
                                parser, list_end,
                            )
                    } else if scored_root_two_run_tail {
                        wikidot_has_blank_line_then_content(
                            parser.full_text().inner().get(list_end..).unwrap_or(""),
                        )
                    } else {
                        false
                    };
                    let mut rebuilt = Vec::new();
                    for (idx, seg) in remaining.into_iter().enumerate() {
                        match seg {
                            WikidotBlankSegment::Run { mut elements, .. } => {
                                if Some(idx) != last_run_idx || wrap_final_run {
                                    push_wikidot_mid_list_paragraph(
                                        &mut rebuilt,
                                        &mut elements,
                                    );
                                } else {
                                    rebuilt.extend(elements);
                                }
                            }
                            WikidotBlankSegment::Other(other) => rebuilt.push(*other),
                        }
                    }
                    literal_elements = rebuilt;
                    loose_tail_merged = true;
                }
            } else if !flag_score
                && parser.in_wikidot_span_body()
                && blank_segments.len() == 1
                && matches!(blank_segments[0], WikidotBlankSegment::Run { .. })
                && let Some(WikidotBlankSegment::Run {
                    elements: first_run,
                    ..
                }) = blank_segments.into_iter().next()
                && let Some(Element::Container(container)) = item_elements.last_mut()
            {
                container.elements_mut().extend(first_run);
                literal_elements.clear();
                loose_tail_merged = true;
            }
        }
    } else if wikidot
        && !nested
        && partial_count > 0
        && literal_elements.iter().any(|el| !el.is_whitespace())
        && let Some(ListItem::Elements {
            elements: item_elements,
            ..
        }) = items.last_mut()
        && ((!flag_score
            && matches!(
                item_elements.last(),
                Some(Element::List {
                    wikidot_explicit_block: false,
                    ..
                })
            ))
            || matches!(item_elements.last(), Some(Element::Math { .. })))
    {
        let blank_segments = wikidot_split_blank_runs(
            parser.full_text().inner(),
            literal_elements.clone(),
        );
        if blank_segments.len() >= 2
            && matches!(
                (&blank_segments[0], &blank_segments[1]),
                (
                    WikidotBlankSegment::Run { .. },
                    WikidotBlankSegment::Other(_)
                        | WikidotBlankSegment::Run {
                            blank_before: true,
                            ..
                        }
                )
            )
        {
            let mut seg_iter = blank_segments.into_iter();
            let mut rebuilt = Vec::new();
            if let Some(WikidotBlankSegment::Run {
                elements: mut first_run,
                ..
            }) = seg_iter.next()
            {
                if matches!(item_elements.last(), Some(Element::Math { .. })) {
                    preserved_math_tail_paragraph = true;
                }
                push_wikidot_mid_list_paragraph(&mut rebuilt, &mut first_run);
                let mut prev_was_other = false;
                for seg in seg_iter {
                    match seg {
                        WikidotBlankSegment::Run {
                            elements: mut run,
                            blank_before,
                            ..
                        } => {
                            if !flag_score
                                && content_follows
                                && (blank_before || prev_was_other)
                            {
                                push_wikidot_mid_list_paragraph(&mut rebuilt, &mut run);
                            } else {
                                rebuilt.extend(run);
                            }
                            prev_was_other = false;
                        }
                        WikidotBlankSegment::Other(other) => {
                            rebuilt.push(*other);
                            prev_was_other = true;
                        }
                    }
                }
                literal_elements = rebuilt;
            }
        }
    } else if wikidot
        && !nested
        && partial_count > 0
        && matches!(items.last(), Some(ListItem::Elements { .. }))
        && segment_starts_with_literal_li(&literal_elements)
        && literal_elements.iter().all(|el| {
            el.paragraph_safe()
                || matches!(el, Element::LineBreak | Element::LineBreaks(_))
        })
    {
        if !flag_score && content_follows {
            let blank_segments = wikidot_split_blank_runs(
                parser.full_text().inner(),
                literal_elements.clone(),
            );
            if blank_segments.len() >= 2
                && matches!(
                    (&blank_segments[0], &blank_segments[1]),
                    (
                        WikidotBlankSegment::Run { .. },
                        WikidotBlankSegment::Run {
                            blank_before: true,
                            ..
                        }
                    )
                )
            {
                let mut seg_iter = blank_segments.into_iter();
                let mut rebuilt = Vec::new();
                if let Some(WikidotBlankSegment::Run {
                    elements: mut first_run,
                    ..
                }) = seg_iter.next()
                {
                    trim_trailing_horizontal_ws(&mut first_run);
                    rebuilt.extend(first_run);
                    for seg in seg_iter {
                        match seg {
                            WikidotBlankSegment::Run {
                                elements: mut run,
                                blank_before,
                                ..
                            } => {
                                if blank_before {
                                    push_wikidot_mid_list_paragraph(
                                        &mut rebuilt,
                                        &mut run,
                                    );
                                } else {
                                    rebuilt.extend(run);
                                }
                            }
                            WikidotBlankSegment::Other(other) => {
                                rebuilt.push(*other);
                            }
                        }
                    }
                    literal_elements = rebuilt;
                }
            }
        } else {
            strip_wikidot_blank_breaks_in_literal_li_prefix(
                parser.full_text().inner(),
                &mut literal_elements,
            );
        }
    } else if wikidot
        && !nested
        && partial_count > 0
        && content_follows
        && matches!(items.last(), Some(ListItem::Elements { .. }))
        && segment_starts_with_literal_li(&literal_elements)
        && let Some(table_idx) = literal_elements.iter().rposition(|el| {
            matches!(el, Element::Table(table) if table.table_type == TableType::Simple)
        })
        && table_idx + 1 < literal_elements.len()
        && literal_elements[table_idx + 1..].iter().all(|el| {
            el.paragraph_safe()
                || matches!(el, Element::LineBreak | Element::LineBreaks(_))
        })
        && literal_elements[table_idx + 1..].iter().any(|el| {
            !el.is_whitespace()
                && !matches!(el, Element::LineBreak | Element::LineBreaks(_))
        })
    {
        let mut tail = literal_elements.split_off(table_idx + 1);
        while tail
            .first()
            .is_some_and(|el| matches!(el, Element::LineBreak | Element::LineBreaks(_)))
        {
            tail.remove(0);
        }
        push_wikidot_mid_list_paragraph(&mut literal_elements, &mut tail);
        preserved_math_tail_paragraph = true;
    } else if wikidot
        && !nested
        && partial_count > 0
        && matches!(items.last(), Some(ListItem::Elements { .. }))
        && segment_starts_with_literal_li(&literal_elements)
        && wikidot_after_list_is_adjacent_split_lead_explicit_list(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
        )
        && let Some(dl_idx) = literal_elements
            .iter()
            .rposition(|el| matches!(el, Element::DefinitionList(_)))
        && dl_idx + 1 < literal_elements.len()
        && literal_elements[dl_idx + 1..].iter().all(|el| {
            el.paragraph_safe()
                || matches!(el, Element::LineBreak | Element::LineBreaks(_))
        })
        && literal_elements[dl_idx + 1..].iter().any(|el| {
            !el.is_whitespace()
                && !matches!(el, Element::LineBreak | Element::LineBreaks(_))
        })
    {
        let mut tail = literal_elements.split_off(dl_idx + 1);
        while tail
            .first()
            .is_some_and(|el| matches!(el, Element::LineBreak | Element::LineBreaks(_)))
        {
            tail.remove(0);
        }
        trim_trailing_horizontal_ws(&mut tail);
        push_wikidot_mid_list_paragraph(&mut literal_elements, &mut tail);
        preserved_math_tail_paragraph = true;
    }
    if wikidot {
        strip_wikidot_clearfloat_line_breaks(&mut literal_elements);
        let after_list = parser.full_text().inner().get(list_end..).unwrap_or("");
        if !nested && !wikidot_after_list_is_eof_or_break_block(after_list) {
            // REFCORR193 (#434): trailing loose prose after a Horiz/Clearfloat-terminated
            // `[[/li]]` + blank line, or after Horiz/Clearfloat in a no-`[[li]]` root list,
            // wraps in `<p>...</p>` before non-EOF/non-Heading/Horiz closers.
            if !flag_score
                && partial_count > 0
                && !literal_elements.is_empty()
                && literal_elements.iter().all(|el| {
                    el.paragraph_safe()
                        || matches!(el, Element::LineBreak | Element::LineBreaks(_))
                })
                && literal_elements.iter().any(|el| {
                    !el.is_whitespace()
                        && !matches!(el, Element::LineBreak | Element::LineBreaks(_))
                })
                && matches!(
                    items.last(),
                    Some(ListItem::Elements { elements, .. })
                        if matches!(
                            elements.last(),
                            Some(Element::HorizontalRule | Element::ClearFloat(_))
                        )
                )
            {
                let mut tail = std::mem::take(&mut literal_elements);
                while tail.first().is_some_and(|el| {
                    el.is_whitespace()
                        || matches!(el, Element::LineBreak | Element::LineBreaks(_))
                }) {
                    tail.remove(0);
                }
                trim_trailing_horizontal_ws(&mut tail);
                push_wikidot_mid_list_paragraph(&mut literal_elements, &mut tail);
            } else if items.is_empty()
                && partial_count == 0
                && let Some(block_idx) = literal_elements.iter().rposition(|el| {
                    matches!(el, Element::HorizontalRule | Element::ClearFloat(_))
                })
                && block_idx + 1 < literal_elements.len()
                && literal_elements[block_idx + 1..].iter().all(|el| {
                    el.paragraph_safe()
                        || matches!(el, Element::LineBreak | Element::LineBreaks(_))
                })
                && literal_elements[block_idx + 1..].iter().any(|el| {
                    !el.is_whitespace()
                        && !matches!(el, Element::LineBreak | Element::LineBreaks(_))
                })
            {
                let mut tail = literal_elements.split_off(block_idx + 1);
                while tail.first().is_some_and(|el| {
                    matches!(el, Element::LineBreak | Element::LineBreaks(_))
                }) {
                    tail.remove(0);
                }
                trim_trailing_horizontal_ws(&mut tail);
                push_wikidot_mid_list_paragraph(&mut literal_elements, &mut tail);
            }
        }
    }
    push_literal_list_item(&mut items, &mut literal_elements, literal_item_options);
    if wikidot
        && flag_score
        && !nested
        && partial_item_indices.is_empty()
        && parser.body_end_boundaries_is_empty()
        && !parser.in_footnote()
        && !parser.in_wikidot_advanced_table_cell_body()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body()
    {
        let list_slice = parser
            .full_text()
            .inner()
            .get(opener_start..list_end)
            .unwrap_or("");
        neutralize_wikidot_scored_block_boundary_deflist(&mut items, list_slice);
    }

    if wikidot && !flag_score && !cross_keep_empty {
        items.retain(|item| {
            !matches!(
                item,
                ListItem::Elements { elements, .. } if elements.is_empty()
            )
        });
    }

    let mut b5_escaped: Option<Vec<Element<'t>>> = None;
    if wikidot
        && !flag_score
        && !skipped_empty_partial
        && items
            .iter()
            .all(|item| matches!(item, ListItem::Elements { .. }))
    {
        let pairing_depth = parser.wikidot_li_pairing_depth();
        let (heads, closes) = parser.wikidot_li_items_at_depth(pairing_depth);
        if partial_count > 0
            && heads.len() == partial_count
            && closes.len() == partial_count
            && partial_item_indices.len() == partial_count
            && partial_item_indices
                .windows(2)
                .all(|pair| pair[1] == pair[0] + 1)
        {
            b5_escaped = wikidot_li_apply_b5(
                parser,
                list_type,
                &mut items,
                &partial_item_indices,
                &heads,
                &closes,
            );
        }
    }

    // Scored-list items keep the item-final break live renders when
    // the closer sits on its own line (probes muse-probe-colmod-*:
    // after a div, after text, after a literal line alike), so the
    // assembled elements are left as they are. A trailing break after
    // a trailing nested list is already suppressed during assembly.
    // The one exception is an item whose last line is an unformed
    // scored block head rendered as literal text: live treats that
    // line as a block line and ends the item without the break,
    // unlike an unformed non-scored head or plain text.
    if wikidot && flag_score {
        for item in &mut items {
            if let ListItem::Elements { elements, .. } = item
                && matches!(elements.last(), Some(Element::LineBreak))
                && wikidot_li_trailing_text_is_unformed_scored_head(elements)
            {
                elements.pop();
            }
        }
    }

    if wikidot
        && this_list_ordinal.is_some()
        && let Some(div_opener) = parser.wikidot_cell_div_li_opener()
    {
        let (all_heads, _) = parser.wikidot_li_items_at_depth(0);
        if all_heads
            .iter()
            .any(|head| *head > opener_start && *head < list_end && *head == div_opener)
        {
            parser.record_wikidot_div_list_ordinal(this_list_ordinal.unwrap());
        }
    }

    if wikidot
        && parser.wikidot_explicit_list_yield_tail_peek()
        && parser.has_wikidot_li_tail_transfer()
        && parser.wikidot_table_wrapped_by_flat_block()
        && let Some(div_opener) = parser.wikidot_cell_div_li_opener()
    {
        let (all_heads, _) = parser.wikidot_li_items_at_depth(0);
        let heads: Vec<usize> = all_heads
            .iter()
            .copied()
            .filter(|head| *head > opener_start && *head < list_end)
            .collect();
        if heads.len() == items.len() {
            if let Some(ordinal) = this_list_ordinal
                && heads.contains(&div_opener)
            {
                parser.record_wikidot_div_list_ordinal(ordinal);
            }
            match heads.iter().position(|head| *head == div_opener) {
                Some(div_index) if div_index + 1 < items.len() => {
                    let ejected = items.split_off(div_index + 1);
                    let mut eject_vec: Vec<Element<'t>> = Vec::new();
                    for item in ejected {
                        match item {
                            ListItem::Elements { elements, .. } => {
                                eject_vec.extend(elements);
                            }
                            ListItem::SubList { element } => {
                                eject_vec.push(*element);
                            }
                        }
                    }
                    parser.extend_wikidot_cross_li_eject(eject_vec);
                    parser.set_wikidot_cross_li_fired();
                }
                Some(_) => {}
                None => {
                    let outer = Element::List {
                        ltype: list_type,
                        items: std::mem::take(&mut items),
                        attributes: attributes.clone(),
                        wikidot_explicit_block: true,
                        wikidot_marker_head_spawn: false,
                        wikidot_unclosed: false,
                    };
                    parser.set_wikidot_cross_li_outer(outer);
                    parser.set_wikidot_cross_li_fired();
                    return ok!(false; Elements::None, errors);
                }
            }
        } else if matches!(
            items.last(),
            Some(ListItem::Elements { elements, .. }) if elements.is_empty()
        ) {
            items.pop();
        }
    }

    // BRIEF-MF65b: the multi-formation escape — live closes the outer
    // numbered list at the first numbered lost-owner formation's consumed
    // starred close; the remaining items and elements render at top level.
    let mut escape_tail: Option<Vec<Element<'t>>> = None;
    if wikidot && !flag_score && list_type == ListType::Numbered && b5_escaped.is_none() {
        escape_tail = multi_formation_escape(parser, &mut items, hoist_count);
        if escape_tail.is_some() {
            parser.set_wikidot_tail_mode(0);
        }
    }

    if items.is_empty() {
        if let Some(escaped) = b5_escaped {
            let count = escaped.len();
            let mut success =
                crate::parsing::ParseSuccess::new(escaped.into(), errors, false);
            success.paragraph_split =
                Some(vec![(count, false, ParagraphSplitKind::Paragraph)]);
            return Ok(success);
        }
        if parser.settings().layout.legacy() {
            return if nested {
                if fused_close {
                    ok!(false; text!("]"), errors)
                } else {
                    ok!(false; Elements::None, errors)
                }
            } else {
                record_wikidot_explicit_list_end(parser);
                if parser.wikidot_preserve_empty_lists()
                    && parser.body_end_boundaries_is_empty()
                {
                    let empty_list = Element::List {
                        ltype: list_type,
                        items: Vec::new(),
                        attributes: attributes.clone(),
                        wikidot_explicit_block: true,
                        wikidot_marker_head_spawn: false,
                        wikidot_unclosed: false,
                    };
                    if fused_close {
                        ok!(false; vec![empty_list, text!("]")], errors)
                    } else {
                        ok!(false; empty_list, errors)
                    }
                } else if fused_close {
                    parser.mark_wikidot_math_image_occupied();
                    ok!(false; text!("]"), errors)
                } else if !closer_has_same_line_residual
                    && (wikidot_has_midline_prose_lead(
                        parser.full_text().inner(),
                        opener_start,
                    ) || (flag_score
                        && wikidot_has_inline_prefix_on_line(
                            parser.full_text().inner(),
                            opener_start,
                        )))
                    && !parser.wikidot_next_line_has_content()
                {
                    ok!(true; Elements::None, errors)
                } else if !closer_has_same_line_residual
                    && !flag_score
                    && wikidot_has_inline_prefix_on_line(
                        parser.full_text().inner(),
                        opener_start,
                    )
                    && !parser.wikidot_next_line_has_content()
                {
                    let mut success = crate::parsing::ParseSuccess::new(
                        vec![Element::Text(Cow::Borrowed("")), Element::LineBreak].into(),
                        errors,
                        false,
                    );
                    success.paragraph_split = Some(vec![
                        (1, true, ParagraphSplitKind::Paragraph),
                        (1, false, ParagraphSplitKind::Paragraph),
                    ]);
                    Ok(success)
                } else {
                    ok!(false; Element::LineBreak, errors)
                }
            };
        }
        return Err(parser.make_err(ParseErrorKind::ListEmpty));
    }

    let scored_trailing_prose = wikidot
        && flag_score
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_trailing_prose(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
        );
    let scored_trailing_pipe_blank = wikidot
        && flag_score
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_blank_pipe(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
        );
    let scored_trailing_footnote_blank = wikidot
        && flag_score
        && parser.in_footnote()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_footnote_blank_content(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
        );
    let scored_trailing_blank_prose = wikidot
        && flag_score
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_blank_line_prose(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
        );
    let in_note_or_collapsible = parser.body_end_boundary_accepts("note")
        || parser.body_end_boundary_accepts("collapsible");
    if wikidot
        && flag_score
        && !scored_trailing_space_blank
        && !scored_trailing_prose
        && !scored_trailing_pipe_blank
        && !scored_trailing_footnote_blank
        && !preserved_math_tail_paragraph
        && !loose_tail_merged
        && !parser.in_wikidot_advanced_table_cell_body()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body()
        && !(never_close_unclosed && items.len() > 1)
        && !(nested && {
            let after_list = parser.full_text().inner().get(list_end..).unwrap_or("");
            wikidot_after_list_is_adjacent_split_lead_explicit_list(after_list)
                || wikidot_after_list_is_adjacent_blank_li_explicit_list(after_list)
        })
    {
        let after_list = parser.full_text().inner().get(list_end..).unwrap_or("");
        let root_pipe_tail_keep_para = !nested
            && parser.body_end_boundaries_is_empty()
            && (scored_trailing_blank_prose
                || wikidot_after_scored_close_is_divalign_or_blank_list(after_list));
        let item_count = items.len();
        for (pos, &idx) in partial_item_indices.iter().enumerate() {
            if in_note_or_collapsible
                && top_li_leading_nl_flags.get(pos).copied().unwrap_or(false)
            {
                continue;
            }
            if scored_trailing_blank_prose && idx + 1 < item_count {
                continue;
            }
            if let Some(ListItem::Elements { elements, .. }) = items.get_mut(idx) {
                if root_pipe_tail_keep_para
                    && wikidot_li_has_simple_table_before_last_para(elements)
                {
                    continue;
                }
                unwrap_wikidot_scored_li_paragraphs(elements);
            }
        }
    }
    if wikidot
        && !flag_score
        && !nested
        && !never_close
        && partial_item_indices.len() >= 2
        && parser.body_end_boundaries_is_empty()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body()
        && !parser.in_footnote()
    {
        let after_list = parser.full_text().inner().get(list_end..).unwrap_or("");
        let allow_unwrap = after_list.trim().is_empty()
            || (wikidot_has_blank_line_then_content(after_list)
                && after_list
                    .trim_start_matches([' ', '\t'])
                    .strip_prefix("\r\n")
                    .or_else(|| {
                        after_list
                            .trim_start_matches([' ', '\t'])
                            .strip_prefix('\n')
                    })
                    .and_then(|rest| {
                        rest.split('\n')
                            .map(|l| l.trim_matches([' ', '\t', '\r']))
                            .find(|l| !l.is_empty())
                    })
                    .is_some_and(|line| line.starts_with("||")));
        if allow_unwrap {
            for pos in 0..partial_item_indices.len() {
                let later_has_para = partial_item_indices[pos + 1..].iter().any(|&later_idx| {
                    matches!(
                        items.get(later_idx),
                        Some(ListItem::Elements { elements, .. })
                            if elements.iter().any(|el| matches!(
                                el,
                                Element::Container(c) if c.ctype() == ContainerType::Paragraph
                            ))
                    )
                });
                if later_has_para {
                    continue;
                }
                let idx = partial_item_indices[pos];
                if let Some(ListItem::Elements { elements, .. }) = items.get_mut(idx)
                    && elements.len() >= 2
                    && matches!(
                        elements.last(),
                        Some(Element::Container(c))
                            if c.ctype() == ContainerType::Paragraph
                                && c.elements().iter().all(Element::paragraph_safe)
                                && !matches!(c.elements().last(), Some(Element::LineBreak))
                    )
                    && elements[..elements.len() - 1]
                        .iter()
                        .all(Element::paragraph_safe)
                {
                    unwrap_wikidot_scored_li_paragraphs(elements);
                }
            }
        }
    }

    // REFCORR244 (#650): [[table]]...[[/table]] inside a root explicit list
    // injects a paragraph break after the table when non-whitespace content
    // follows the list closer; keep the tail bare at EOF.
    if wikidot
        && !nested
        && !never_close
        && (parser.body_end_boundaries_is_empty()
            || (!flag_score
                && (parser.body_end_boundary_accepts("div")
                    || parser.body_end_boundary_accepts("tab"))))
        && parser
            .full_text()
            .inner()
            .get(list_end..)
            .is_some_and(|rest| rest.bytes().any(|b| !b.is_ascii_whitespace()))
    {
        for item in &mut items {
            let ListItem::Elements { elements, .. } = item else {
                continue;
            };
            let Some(table_idx) = elements.iter().rposition(|el| {
                matches!(
                    el,
                    Element::Table(table) if table.table_type == TableType::Advanced
                )
            }) else {
                continue;
            };
            let tail_slice = &elements[table_idx + 1..];
            if !tail_slice.is_empty()
                && tail_slice.iter().all(|el| {
                    el.paragraph_safe()
                        || matches!(el, Element::LineBreak | Element::LineBreaks(_))
                })
                && tail_slice.iter().any(|el| {
                    !el.is_whitespace()
                        && !matches!(el, Element::LineBreak | Element::LineBreaks(_))
                })
            {
                let tail = elements.split_off(table_idx + 1);
                elements.push(Element::Container(Container::new(
                    ContainerType::Paragraph,
                    tail,
                    AttributeMap::new(),
                )));
            }
        }
    }

    let restored_literal_li_tail = if wikidot && flag_score {
        restore_wikidot_pipe_table_swallowed_literal_li_tail(
            &mut items,
            &parser.full_text().inner()[opener_start..list_end],
            content_follows,
        )
    } else {
        false
    };
    let mid_list_table_unclosed = if wikidot {
        crate::parsing::rule::impls::table::wikidot_mid_list_swallow_on_list_close(
            parser, list_end,
        )? && !restored_literal_li_tail
    } else {
        false
    };
    let crossed_explicit_table_unclosed = wikidot
        && !nested
        && !flag_score
        && wikidot_explicit_list_crossed_explicit_table(
            parser.full_text().inner(),
            opener_start,
            list_end,
            list_type,
            &items,
        );
    let crossed_blockquote_ul_unclosed = wikidot
        && !nested
        && !flag_score
        && parser.native_blockquote_depth().is_none()
        && wikidot_explicit_ul_closed_inside_blockquote(
            parser.full_text().inner(),
            opener_start,
            list_end,
            list_type,
            &mut items,
        );

    let opener_on_list_item_line = wikidot
        && crate::parsing::rule::impls::line_owner::list_item_line_marker(
            parser.full_text().inner(),
            opener_start,
        )
        .is_some();

    let mut element = Element::List {
        ltype: list_type,
        items,
        attributes,
        wikidot_explicit_block: parser.settings().layout.legacy()
            && !(flag_score
                && !nested
                && parser.in_footnote()
                && wikidot_rest_starts_with_footnote_close(
                    parser.full_text().inner(),
                    list_end,
                )),
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: mid_list_table_unclosed
            || crossed_explicit_table_unclosed
            || crossed_blockquote_ul_unclosed,
    };
    let never_close_prefix_output: Vec<Element<'t>> =
        if !never_close_loose_prefix.is_empty() {
            if never_close_had_post_close_tail {
                vec![Element::Container(Container::new(
                    ContainerType::Paragraph,
                    never_close_loose_prefix,
                    AttributeMap::new(),
                ))]
            } else {
                if flag_score {
                    never_close_loose_prefix.push(Element::LineBreak);
                }
                never_close_loose_prefix
            }
        } else {
            Vec::new()
        };
    if never_close_unclosed
        && let Element::List {
            items,
            wikidot_unclosed,
            ..
        } = &mut element
    {
        if !parser.in_footnote()
            && !parser.in_wikidot_advanced_table_cell_body()
            && !(never_close_had_post_close_tail
                && (!never_close_prefix_output.is_empty()
                    || (never_close_inline_opener && !never_close_absorbed_scored)))
        {
            *wikidot_unclosed = true;
        }
        if !never_close_had_post_close_tail
            && !flag_score
            && !never_close_absorbed_scored
            && !parser.in_wikidot_advanced_table_cell_body()
            && let Some(ListItem::Elements { elements, .. }) = items
                .iter_mut()
                .rfind(|item| matches!(item, ListItem::Elements { .. }))
        {
            elements.push(Element::LineBreak);
        }
    }
    let never_close_split_tail = if never_close_unclosed
        && !nested
        && !parser.in_footnote()
        && !parser.in_wikidot_advanced_table_cell_body()
    {
        split_wikidot_never_close_nested_list(&mut element).or_else(|| {
            split_wikidot_never_close_paragraph(&mut element, never_close_had_tail)
        })
    } else {
        None
    };
    // Live's inline pairing sees the source whitespace before the first tail
    // content: a marker that opens the post-list tail is padded, which the
    // segment join must know (paragraph gathering trims the space first).
    if parser.settings().layout.legacy()
        && wikidot_tail_lead_space(parser)
        && let Element::List { attributes, .. } = &mut element
    {
        attributes.insert(WIKIDOT_LIST_TAIL_LEAD_SPACE_MARKER, Cow::Borrowed(""));
    }
    if wikidot
        && !nested
        && !flag_score
        && !parser.in_footnote()
        && !parser.in_wikidot_advanced_table_cell_body()
        && parser.body_end_boundaries_is_empty()
        && wikidot_has_midline_color_lead_at_eof(
            parser.full_text().inner(),
            opener_start,
            list_end,
        )
        && let Element::List { attributes, .. } = &mut element
    {
        attributes.insert(
            crate::parsing::inline_format::WIKIDOT_LIST_BARE_COLOR_LEAD_EOF_MARKER,
            Cow::Borrowed(""),
        );
    }
    if wikidot
        && flag_score
        && let Element::List {
            items, attributes, ..
        } = &mut element
        && !wikidot_list_items_have_blank_line(items)
    {
        attributes.insert(
            crate::parsing::inline_format::WIKIDOT_LIST_SCORED_NO_BLANK_MARKER,
            Cow::Borrowed(""),
        );
        if !nested {
            let source = parser.full_text().inner();
            if let Some(bib_values) =
                find_adjacent_preceding_bibliography_values(source, opener_start)
            {
                let mut bib_segs: Vec<Vec<Element<'t>>> = bib_values
                    .into_iter()
                    .map(crate::parsing::inline_format::split_wikidot_inline_marker_text)
                    .collect();
                let mut segments: Vec<&mut Vec<Element<'t>>> = Vec::new();
                for seg in &mut bib_segs {
                    segments.push(seg);
                }
                for item in items.iter_mut() {
                    if let ListItem::Elements { elements, .. } = item {
                        segments.push(elements);
                    }
                }
                crate::parsing::inline_format::normalize_wikidot_cross_segments(
                    &mut segments,
                );
            }
            if let Some(bib_values) =
                find_adjacent_following_bibliography_values(source, list_end)
            {
                let mut bib_segs: Vec<Vec<Element<'t>>> = bib_values
                    .into_iter()
                    .map(crate::parsing::inline_format::split_wikidot_inline_marker_text)
                    .collect();
                let mut segments: Vec<&mut Vec<Element<'t>>> = Vec::new();
                for item in items.iter_mut() {
                    if let ListItem::Elements { elements, .. } = item {
                        segments.push(elements);
                    }
                }
                for seg in &mut bib_segs {
                    segments.push(seg);
                }
                crate::parsing::inline_format::normalize_wikidot_cross_segments(
                    &mut segments,
                );
            }
        }
    }
    // s7 (65d): run items after a matching closer rejoin the list item
    // set. A `* [[/ul]]` closer on a Bullet list absorbs following `*`
    // run items; a `# [[/ol]]` closer on a Numbered list absorbs `#`
    // items. No blank line may separate them (the blank-line follower
    // case stays split). Absorption uses the native list rule so each
    // item's content is parsed identically to a normal run item.
    // The opener must not be on a list-item line: when `* [[ul]]`
    // appears inside a native bullet run (pool idx 3732), the following
    // `*` lines belong to the outer run, not to this block's rejoin.
    let rejoin_marker =
        if wikidot && !nested && !flag_score && !fused_close && !opener_on_list_item_line
        {
            match (closer_line_marker, &element) {
                (
                    Some('*'),
                    Element::List {
                        ltype: ListType::Bullet,
                        ..
                    },
                ) => Some(ListType::Bullet),
                (
                    Some('#'),
                    Element::List {
                        ltype: ListType::Numbered,
                        ..
                    },
                ) => Some(ListType::Numbered),
                _ => None,
            }
        } else {
            None
        };
    if let Some(rejoin_ltype) = rejoin_marker
        && !closer_has_same_line_residual
        && !parser.body_end_boundary_accepts("iftags")
        && !parser.has_pending_iftags_end_ahead()
    {
        let mut absorb = (**parser).clone();
        if absorb.current().token == Token::LineBreak {
            let _ = absorb.step();
        }
        if absorb.start_of_line()
            && matches!(
                absorb.current().token,
                Token::BulletItem | Token::NumberedItem
            )
        {
            let next_ltype = match absorb.current().token {
                Token::BulletItem => ListType::Bullet,
                Token::NumberedItem => ListType::Numbered,
                _ => ListType::Generic,
            };
            if next_ltype == rejoin_ltype
                && let Ok(success) =
                    crate::parsing::rule::impls::list::RULE_LIST.try_consume(&mut absorb)
            {
                let (extra_elements, extra_errors, _): (
                    Elements<'t>,
                    Vec<ParseError>,
                    bool,
                ) = success.into();
                let extra_elements: Vec<Element<'t>> =
                    extra_elements.into_iter().collect();
                if let Element::List {
                    items: ref mut base_items,
                    ..
                } = element
                {
                    for extra in extra_elements {
                        match extra {
                            Element::List {
                                items: extra_items,
                                ltype: extra_lt,
                                ..
                            } if extra_lt == rejoin_ltype => {
                                base_items.extend(extra_items);
                            }
                            _ => {}
                        }
                    }
                    if !extra_errors.is_empty() {
                        errors.extend(extra_errors);
                    }
                    let _ = &mut *parser;
                    parser.update(&absorb);
                }
            }
        }
    }
    if let Some(escaped) = b5_escaped {
        let mut output = vec![element];
        if fused_close {
            output.push(text!("]"));
        }
        let list_count = output.len();
        let escaped_count = escaped.len();
        output.extend(escaped);
        let mut success = crate::parsing::ParseSuccess::new(output.into(), errors, false);
        success.paragraph_split = Some(vec![
            (list_count, false, ParagraphSplitKind::Paragraph),
            (escaped_count, false, ParagraphSplitKind::Paragraph),
        ]);
        return Ok(success);
    }
    // L85: live drops the post-list break element before same-para content
    // (ul-post-e, closeout, cross `G`); the break token itself is dropped
    // top-level by gather. Blank lines and input end keep the break, as
    // does content inside a kept iftags gate body (kept-gate pin: boundary
    // or still-pending designated end).
    record_wikidot_explicit_list_end(parser);
    if let Some(escape_tail) = escape_tail {
        // BRIEF-MF65b: the closing list's anchor chrome — the first
        // formation's — renders after the escaped region in live (input
        // end). Anchors of escaped formations render nothing in live.
        // Item 86(a): with a post-list follower at absolute end, live
        // suppresses the chrome and paragraph-wraps the follower (the
        // pw65a follower-wrap family reaches the escaped path here).
        let stash_formed = list_type == ListType::Numbered && !anchor_chromes.is_empty();
        let follower_wrap = closer_line_marker.is_some() || stash_formed;
        let content_after_list = (parser.wikidot_next_line_has_content()
            || (follower_wrap && parser.wikidot_next_line_has_content_skipping_blanks()))
            && !parser.body_end_boundary_accepts("iftags")
            && !parser.has_pending_iftags_end_ahead();
        if wikidot && !nested && follower_wrap {
            parser.record_wikidot_post_list_follower_wrap(stash_formed);
        }
        if stash_formed && !content_after_list {
            let mut chromes = anchor_chromes;
            let first = chromes.remove(0);
            parser.stash_pending_tail_chromes(vec![first]);
        }
        let mut output = vec![element];
        if fused_close {
            output.push(text!("]"));
        }
        output.extend(escape_tail);
        return ok!(false; output, errors);
    }
    // pw65a: a marker-line closer or a stashed numbered lost-owner anchor
    // chrome marks this list as re-attaching to its follower as a paragraph
    // in live — even across blank lines (probe rounds pw65a-1/2/3, o5/r3c/
    // r3e with blank-separated prose). The blank-tolerant peek applies only
    // to those shapes; plain/degraded lists keep the untolerant check.
    let stash_formed = !anchor_chromes.is_empty();
    let stash_o4 = wikidot && !nested && stash_formed && anchor_unstarred;
    let follower_wrap = closer_line_marker.is_some() || (stash_formed && !stash_o4);
    let content_after_list = (parser.wikidot_next_line_has_content()
        || (follower_wrap && parser.wikidot_next_line_has_content_skipping_blanks())
        || crate::parsing::rule::impls::wikidot_spill_closer_drops_post_list_break(
            parser,
        ))
        && !parser.body_end_boundary_accepts("iftags")
        && !parser.has_pending_iftags_end_ahead();
    // BF79 (e-residual): the stash anchor chrome varies by follower type on
    // live (probes muse-probe-bf79-*): kept CLOSED before an immediate
    // structural block (heading/hr/quote/multiline div/note/collapsible),
    // dropped before code/math/raw blocks, single-line containers, prose,
    // tables, and across a blank line; kept unclosed at end of input.
    // End-of-input preserves the historic emission for non-stash shapes.
    let stash_chrome = if stash_formed {
        parser.wikidot_stash_follower_chrome()
    } else {
        WikidotStashFollowerChrome::EndOfInput
    };
    if stash_o4 {
        use crate::parsing::rule::impls::line_owner::WikidotAnchorFollower as F;
        let class =
            crate::parsing::rule::impls::line_owner::wikidot_anchor_follower_after_close(
                parser.full_text().inner(),
                list_end,
                parser.current().token == Token::ParagraphBreak,
                parser.current().token == Token::LineBreak,
            );
        match class {
            F::InlineRun { blank } if list_type == ListType::Numbered && !fused_close => {
                let mut chromes = anchor_chromes;
                let mut chrome = chromes.first_mut().cloned();
                if let Some(Element::List {
                    wikidot_unclosed, ..
                }) = chrome.as_mut()
                {
                    *wikidot_unclosed = false;
                }
                parser.arm_wikidot_anchor_capture(chrome, blank, false);
                let mut output = vec![element];
                if fused_close {
                    output.push(text!("]"));
                }
                return ok!(false; output, errors);
            }
            F::MathBlock { blank } if list_type == ListType::Numbered && !fused_close => {
                let _ = anchor_chromes;
                parser.arm_wikidot_anchor_capture(None, blank, true);
                let mut output = vec![element];
                if fused_close {
                    output.push(text!("]"));
                }
                return ok!(false; output, errors);
            }
            F::TableBlank if list_type == ListType::Numbered => {
                let mut chromes = anchor_chromes;
                for chrome in &mut chromes {
                    if let Element::List {
                        wikidot_unclosed, ..
                    } = chrome
                    {
                        *wikidot_unclosed = false;
                    }
                }
                let mut output = vec![element];
                if fused_close {
                    output.push(text!("]"));
                }
                output.extend(chromes);
                return success_elements_with_paragraph_safety(false, output, errors);
            }
            _ => {}
        }
    }
    if wikidot && !nested && (follower_wrap || scored_trailing_space_blank) {
        parser.record_wikidot_post_list_follower_wrap(stash_formed);
    }
    if parser.settings().layout.legacy()
        && !nested
        && !flag_score
        && !closer_has_same_line_residual
        && !content_after_list
        && !parser.pending_note_list_closer()
        && !parser.wikidot_cross_list_terminated_body()
    {
        maybe_stamp_post_list_blank_gap(parser, &mut element, list_end);
        let mut output = never_close_prefix_output;
        output.push(element);
        if let Some(split_tail) = never_close_split_tail {
            output.extend(split_tail);
        }
        if fused_close {
            // A fused closer's residual `]` occupies the line-end slot: live
            // renders `[[/ul]]]` at EOF as `</ul>]` and a following blank
            // line ends the run without a break, but a single source line
            // break still shows as `<br />` (captured 2026-11-05).
            output.push(text!("]"));
            if parser.current().token == Token::LineBreak {
                output.push(Element::LineBreak);
            }
        } else {
            // s7 (65d): a type-matching closer (`*` on ul, `#` on ol) drops
            // the break and enables rejoin; a `#` closer on a ul keeps the
            // anchor (s6). An unmatched `*` on ol drops the break without
            // rejoin/anchor. BL79 (e): live drops the closer-line anchor
            // before a following block (code, div, table, …); keep it only
            // when no block follows (EOF / heading takes the content path).
            let closer_anchor = matches!(
                (closer_line_marker, list_type),
                (Some('#'), ListType::Bullet)
            ) && !parser.wikidot_next_skipping_blanks_is_block();
            let closer_drops_break = closer_line_marker.is_some() && !closer_anchor;
            if closer_anchor {
                output.push(Element::List {
                    ltype: ListType::Bullet,
                    items: Vec::new(),
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: true,
                    wikidot_marker_head_spawn: false,
                    wikidot_unclosed: true,
                });
            }
            // A numbered list re-emits the anchor lists stashed by
            // decomposed numbered lost-owner formations in the break's
            // place (LT46 p23-ord). With neither suppressed nor stashed
            // material, the ordinary post-list break remains. BF79
            // (e-residual): before a keep-class block follower live closes
            // the chrome; before a drop-class follower (code/math/raw,
            // single-line container, prose, table, or across a blank) the
            // chrome vanishes; at end of input it stays unclosed.
            if list_type == ListType::Numbered && !anchor_chromes.is_empty() {
                let mut anchor_chromes = anchor_chromes;
                match stash_chrome {
                    WikidotStashFollowerChrome::Drop => {}
                    WikidotStashFollowerChrome::KeepClosed => {
                        for chrome in &mut anchor_chromes {
                            if let Element::List {
                                wikidot_unclosed, ..
                            } = chrome
                            {
                                *wikidot_unclosed = false;
                            }
                        }
                        output.extend(anchor_chromes);
                    }
                    WikidotStashFollowerChrome::EndOfInput => {
                        output.extend(anchor_chromes);
                    }
                }
            } else if !closer_drops_break
                && !closer_anchor
                && !never_close
                && !crossed_explicit_table_unclosed
                && !crossed_blockquote_ul_unclosed
                && !wikidot_explicit_list_ends_with_simple_table(&output[0])
                && !wikidot_explicit_list_ends_with_same_line_heading(
                    &output[0],
                    parser
                        .full_text()
                        .inner()
                        .get(opener_start..list_end)
                        .unwrap_or(""),
                )
                && !wikidot_closer_on_native_list_item_line(
                    parser.full_text().inner(),
                    list_end,
                    &output[0],
                )
                && !parser.wikidot_next_skipping_blanks_is_center_line()
                && !wikidot_blank_separated_from_explicit_table_or_div(parser)
                && !wikidot_single_nl_followed_by_tabview(parser)
                && !(parser.current().token == Token::ParagraphBreak
                    && parser
                        .current()
                        .slice
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count()
                        >= 3)
                && !(list_type == ListType::Bullet
                    && wikidot_has_midline_prose_lead(
                        parser.full_text().inner(),
                        opener_start,
                    )
                    && !wikidot_source_has_blank_line(
                        &parser.full_text().inner()[opener_start..list_end],
                    )
                    && parser.remaining().iter().all(|tok| {
                        matches!(
                            tok.token,
                            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                        )
                    }))
            {
                output.push(Element::LineBreak);
            }
        }
        ok!(false; output, errors)
    } else if fused_close {
        ok!(false; vec![element, text!("]")], errors)
    } else if list_type == ListType::Numbered
        && !anchor_chromes.is_empty()
        && stash_chrome == WikidotStashFollowerChrome::KeepClosed
    {
        let mut anchor_chromes = anchor_chromes;
        for chrome in &mut anchor_chromes {
            if let Element::List {
                wikidot_unclosed, ..
            } = chrome
            {
                *wikidot_unclosed = false;
            }
        }
        let mut output = vec![element];
        output.extend(anchor_chromes);
        success_elements_with_paragraph_safety(false, output, errors)
    } else {
        // HMFOL: live keeps the attached post-list break before a keep-class
        // block head (heading, leaf quote, `----`; saved-page probes
        // `muse-probe-hmfol-ul/ol-adj-h1/h2/h6/hr/quote`). Emit it here with
        // the break token consumed, so the downstream own-line skip never
        // sees it; the stack routes the pending break past the follower's
        // prose absorb (see `wikidot_post_list_keep_block`). Scoped to plain
        // root lists: stash-formed and marker-closer lists keep their
        // established routing (bf79 pins), and blank separation or EOF never
        // reaches the helper (it requires a current line break).
        if wikidot
            && !nested
            && !follower_wrap
            && parser.current().token == Token::LineBreak
            && parser.wikidot_next_line_is_post_list_keep_head()
        {
            parser.step()?;
            return ok!(false; vec![element, Element::LineBreak], errors);
        }
        if scored_trailing_space_blank {
            while parser.current().token == Token::Whitespace {
                parser.step()?;
            }
        }
        if wikidot
            && flag_score
            && !nested
            && !parser.in_wikidot_span_body()
            && !parser.in_wikidot_size_body()
            && wikidot_after_scored_close_has_space_single_nl_content(
                parser.full_text().inner().get(list_end..).unwrap_or(""),
            )
        {
            while parser.current().token == Token::Whitespace {
                parser.step()?;
            }
            if parser.current().token == Token::LineBreak {
                parser.step()?;
            }
            return ok!(
                false;
                vec![element, Element::Text(Cow::Borrowed("\n")), Element::LineBreak],
                errors
            );
        }
        if wikidot
            && flag_score
            && !nested
            && !parser.in_wikidot_simple_table_cell()
            && parser.current().token == Token::ParagraphBreak
            && let Some(next_tok) = parser.look_ahead(0)
            && matches!(
                next_tok.token,
                Token::TableColumn
                    | Token::TableColumnTitle
                    | Token::TableColumnCenter
                    | Token::TableColumnRight
            )
        {
            let next_pipe_byte = next_tok.span.start;
            crate::parsing::rule::impls::table::set_wikidot_scored_list_literal_pipe_byte(
                parser.full_text().inner().len(),
                next_pipe_byte,
            );
            parser.step()?;
            return ok!(false; element, errors);
        }
        if wikidot
            && flag_score
            && !nested
            && !parser.in_wikidot_simple_table_cell()
            && parser.current().token == Token::ParagraphBreak
            && let Some(next_tok) = parser.look_ahead(0)
            && next_tok.token == Token::Colon
            && let Some(after_break) =
                parser.full_text().inner().get(next_tok.span.start..)
            && {
                let first_line = after_break.split('\n').next().unwrap_or("");
                first_line.starts_with(':') && first_line.contains(" : ")
            }
        {
            parser.step()?;
            let mut output = vec![element, Element::Text(Cow::Borrowed("\n"))];
            // Emit the leading `:` literally so `definition_list` does not
            // form `<dl>` after a scored explicit list, then consume the rest
            // of the line as inline text.
            output.push(text!(":"));
            parser.step()?;
            while !matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                let before = parser.current().span.start;
                let consumed = crate::parsing::consume::consume(parser)?;
                errors.extend(consumed.errors);
                output.extend(consumed.item);
                if parser.current().span.start <= before {
                    break;
                }
            }
            return ok!(false; output, errors);
        }
        maybe_stamp_post_list_blank_gap(parser, &mut element, list_end);
        if close_upper_in_cell_blank
            && let Some(trailing) = split_wikidot_upper_cell_blank_paragraph(&mut element)
        {
            let mut output = vec![element];
            output.extend(trailing);
            return success_elements_with_paragraph_safety(false, output, errors);
        }
        if !never_close_prefix_output.is_empty() || never_close_split_tail.is_some() {
            let mut output = never_close_prefix_output;
            output.push(element);
            if let Some(split_tail) = never_close_split_tail {
                output.extend(split_tail);
            }
            return success_elements_with_paragraph_safety(false, output, errors);
        }
        success_elements_with_paragraph_safety(false, element, errors)
    }
}

fn wikidot_has_midline_color_lead_at_eof(
    source: &str,
    opener_start: usize,
    list_end: usize,
) -> bool {
    let Some(before) = source.get(..opener_start) else {
        return false;
    };
    let Some(&prev_byte) = before.as_bytes().last() else {
        return false;
    };
    if matches!(prev_byte, b'\n' | b' ' | b'\t') {
        return false;
    }
    let line_start = before.rfind('\n').map_or(0, |pos| pos + 1);
    let line_lead = &before[line_start..];
    let trimmed_lead = line_lead.trim_start();
    if trimmed_lead.is_empty() {
        return false;
    }
    let has_inline_opener_lead = line_lead.contains("##")
        || ["**", "//", "__", "--", "{{", "^^", ",,"]
            .iter()
            .any(|tok| trimmed_lead.starts_with(tok));
    if !has_inline_opener_lead {
        return false;
    }
    let rest = source.get(list_end..).unwrap_or("");
    rest.bytes().all(|b| matches!(b, b'\n' | b'\r'))
}

fn split_wikidot_never_close_nested_list<'t>(
    element: &mut Element<'t>,
) -> Option<Vec<Element<'t>>> {
    let Element::List {
        ltype,
        items,
        wikidot_unclosed,
        ..
    } = element
    else {
        return None;
    };
    let (item_idx, list_pos) = items.iter().enumerate().find_map(|(idx, item)| {
        let ListItem::Elements { elements, .. } = item else {
            return None;
        };
        let pos = elements
            .iter()
            .position(|child| matches!(child, Element::List { .. }))?;
        Some((idx, pos))
    })?;
    let remaining_items = if item_idx + 1 < items.len() {
        Some(items.split_off(item_idx + 1))
    } else {
        None
    };
    let ListItem::Elements { elements, .. } = &mut items[item_idx] else {
        return None;
    };
    let mut tail = elements.split_off(list_pos);
    let mut trailing_breaks = 0u32;
    while let Some(last) = tail.last() {
        match last {
            Element::LineBreak => {
                trailing_breaks = trailing_breaks.saturating_add(1);
                tail.pop();
            }
            Element::LineBreaks(count) => {
                trailing_breaks = trailing_breaks.saturating_add(count.get());
                tail.pop();
            }
            _ => break,
        }
    }
    if trailing_breaks == 1 {
        tail.push(Element::LineBreak);
    } else if let Some(count) = std::num::NonZeroU32::new(trailing_breaks) {
        tail.push(Element::LineBreaks(count));
    }
    if let Some(remaining_items) = remaining_items {
        tail.push(Element::List {
            ltype: *ltype,
            items: remaining_items,
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        });
    }
    *wikidot_unclosed = false;
    Some(tail)
}

fn split_wikidot_never_close_paragraph<'t>(
    element: &mut Element<'t>,
    had_tail: bool,
) -> Option<Vec<Element<'t>>> {
    let Element::List {
        ltype,
        items,
        wikidot_unclosed,
        ..
    } = element
    else {
        return None;
    };
    if items.len() <= 1 {
        return None;
    }
    let (item_idx, para_pos) = items.iter().enumerate().find_map(|(idx, item)| {
        if idx + 1 >= items.len() {
            return None;
        }
        let ListItem::Elements { elements, .. } = item else {
            return None;
        };
        let pos = elements.iter().position(|child| {
            matches!(
                child,
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
            )
        })?;
        Some((idx, pos))
    })?;
    let remaining_items = items.split_off(item_idx + 1);
    let ListItem::Elements { elements, .. } = &mut items[item_idx] else {
        return None;
    };
    let split = elements.split_off(para_pos);
    let mut tail = Vec::new();
    for mut child in split {
        if !had_tail
            && let Element::Container(ref mut container) = child
            && container.ctype() == ContainerType::Paragraph
        {
            tail.append(container.elements_mut());
        } else {
            tail.push(child);
        }
    }
    tail.push(Element::List {
        ltype: *ltype,
        items: remaining_items,
        attributes: AttributeMap::new(),
        wikidot_explicit_block: true,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: !had_tail,
    });
    *wikidot_unclosed = false;
    Some(tail)
}

fn wikidot_rest_starts_with_blank_explicit_list(source: &str, pos: usize) -> bool {
    let Some(rest) = source.get(pos..) else {
        return false;
    };
    let Some(after_first_nl) = rest.strip_prefix('\n') else {
        return false;
    };
    let after_spaces = after_first_nl.trim_start_matches([' ', '\t']);
    let Some(after_second_nl) = after_spaces.strip_prefix('\n') else {
        return false;
    };
    let Some(after_open) = after_second_nl.strip_prefix("[[") else {
        return false;
    };
    let Some(close) = after_open.find("]]") else {
        return false;
    };
    let tag = after_open[..close].split_whitespace().next().unwrap_or("");
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "ul" | "ul_" | "ol" | "ol_"
    )
}

fn split_wikidot_upper_cell_blank_paragraph<'t>(
    element: &mut Element<'t>,
) -> Option<Vec<Element<'t>>> {
    let Element::List {
        items,
        wikidot_explicit_block,
        ..
    } = element
    else {
        return None;
    };
    let split_pos = items.iter().enumerate().find_map(|(item_idx, item)| {
        let ListItem::Elements { elements, .. } = item else {
            return None;
        };
        let para_idx = elements.iter().position(|child| {
            matches!(
                child,
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
            )
        })?;
        Some((item_idx, para_idx))
    })?;
    let ListItem::Elements { elements, .. } = &mut items[split_pos.0] else {
        return None;
    };
    let trailing = elements.split_off(split_pos.1);
    while matches!(
        elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        elements.pop();
    }
    *wikidot_explicit_block = false;
    Some(trailing)
}

fn wikidot_list_closer_residual_is_blank(parser: &Parser<'_, '_>) -> bool {
    let inner = parser.full_text().inner();
    let rest = inner.get(parser.current().span.start..).unwrap_or("");
    let line = rest.split('\n').next().unwrap_or("");
    !line.is_empty() && line.chars().all(|c| c == ' ' || c == '\t')
}

fn wikidot_list_items_have_blank_line(items: &[ListItem<'_>]) -> bool {
    items.iter().any(|item| match item {
        ListItem::Elements {
            elements,
            attributes,
        } => {
            attributes
                .get()
                .contains_key(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER)
                || elements.iter().any(|el| {
                    matches!(
                        el,
                        Element::Container(container)
                            if container.ctype() == ContainerType::Paragraph
                    )
                })
        }
        ListItem::SubList { element } => match &**element {
            Element::List { items, .. } => wikidot_list_items_have_blank_line(items),
            _ => false,
        },
    })
}

fn extract_bibliography_entry_values(body: &str) -> Vec<&str> {
    let mut values = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let Some(after_colon) = trimmed.strip_prefix(':') else {
            continue;
        };
        let rest = after_colon.trim_start_matches([' ', '\t']);
        let label_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
            .count();
        if label_len == 0 {
            continue;
        }
        let after_label = rest[label_len..].trim_start_matches([' ', '\t']);
        let Some(after_second_colon) = after_label.strip_prefix(':') else {
            continue;
        };
        values.push(after_second_colon.trim_start_matches([' ', '\t']));
    }
    values
}

fn find_adjacent_preceding_bibliography_values(
    source: &str,
    before: usize,
) -> Option<Vec<&str>> {
    let prefix = source.get(..before)?;
    let trimmed = prefix.trim_end_matches([' ', '\t', '\r', '\n']);
    const CLOSE: &str = "[[/bibliography]]";
    let close_start = trimmed.len().checked_sub(CLOSE.len())?;
    if !trimmed
        .get(close_start..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case(CLOSE))
    {
        return None;
    }
    let before_close = &trimmed[..close_start];
    let lower = before_close.to_ascii_lowercase();
    let open_start = lower.rfind("[[bibliography")?;
    let after_name = lower
        .as_bytes()
        .get(open_start + "[[bibliography".len())
        .copied();
    if !matches!(after_name, Some(b']' | b' ' | b'\t')) {
        return None;
    }
    let head_end_rel = before_close[open_start..].find("]]")?;
    let body = &before_close[open_start + head_end_rel + 2..];
    let values = extract_bibliography_entry_values(body);
    (!values.is_empty()).then_some(values)
}

fn find_adjacent_following_bibliography_values(
    source: &str,
    after: usize,
) -> Option<Vec<&str>> {
    let rest = source.get(after..)?;
    let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("[[bibliography") {
        return None;
    }
    let after_name = lower.as_bytes().get("[[bibliography".len()).copied();
    if !matches!(after_name, Some(b']' | b' ' | b'\t')) {
        return None;
    }
    let head_end = trimmed.find("]]")?;
    let body_rest = &trimmed[head_end + 2..];
    let body_rest_lower = body_rest.to_ascii_lowercase();
    let close_pos = body_rest_lower.find("[[/bibliography]]")?;
    let values = extract_bibliography_entry_values(&body_rest[..close_pos]);
    (!values.is_empty()).then_some(values)
}

/// Whether a list's items paragraph-wrap their post-heading trailing chunk
/// (BRIEF-F7R83 (c), BRIEF-RM83 shape 4). The gate is:
///   * the follower line right after the enclosing list's own-line closer
///     wraps (plain text, inline content, blank line, ...), OR
///   * a flat-pair frame spans the item AND the follower does not veto the
///     frame wrap (only a formed flat-pair head, a heading line, or `----`
///     veto; a list head vetoes only the follower wrap, and EOF vetoes
///     nothing).
///
/// Probes: muse-probe-f7r-* (follower classes without a frame) and
/// muse-probe-rm83-fda1..fda17 (frame open, one probe per follower class).
fn wikidot_li_wrap_enclosing(parser: &Parser<'_, '_>, from_byte: usize) -> bool {
    wikidot_list_wrap_gates(parser, from_byte).wrap_enclosing
}

struct WikidotListWrapGates {
    wrap_enclosing: bool,
    frame_wraps: bool,
    /// Whether the PU81 mid join also runs inside an enclosing flat frame or
    /// advanced table cell (BRIEF-DIVMID). Live keeps text between two
    /// native lists joined into one inline-styled item inside
    /// div/note/collapsible/align bodies and table cells exactly as at page
    /// root; the frame-veto followers still opt the frame tail back out
    /// (BRIEF-RM83 shape 4).
    mid_join_enclosed: bool,
    /// Whether the list head starts its own line (only indentation before
    /// it). A head hoisted off a list or quote item line is a lost-owner
    /// formation whose items are emitted at the owner level, where live
    /// keeps the inter-list text unjoined (frozen pin
    /// list/hoisted-between-lazy-line).
    head_is_own_line: bool,
}

fn wikidot_list_wrap_gates(
    parser: &Parser<'_, '_>,
    from_byte: usize,
) -> WikidotListWrapGates {
    use crate::parsing::rule::impls::line_owner::{
        WikidotListFollower, wikidot_list_follower_kind,
    };
    let follower = wikidot_list_follower_kind(parser.full_text().inner(), from_byte);
    let follower_wraps = follower.is_some_and(WikidotListFollower::wraps);
    let follower_vetoes_frame =
        follower.is_some_and(WikidotListFollower::suppresses_frame);
    let frame_open = parser.wikidot_flat_pair_open_at(from_byte);
    let head_is_own_line =
        wikidot_list_head_is_own_line(parser.full_text().inner(), from_byte);
    let mid_join_enclosed = head_is_own_line
        && (frame_open || parser.in_wikidot_advanced_table_cell_body())
        && !follower_vetoes_frame;
    let frame_wraps = frame_open && !follower_vetoes_frame;
    WikidotListWrapGates {
        wrap_enclosing: follower_wraps || frame_wraps,
        frame_wraps,
        mid_join_enclosed,
        head_is_own_line,
    }
}

/// Whether the first content of the list's post-list tail is preceded by
/// source whitespace on its own line. Live's inline pairing sees that pad (the
/// marker cannot close a symmetric format pair), while paragraph gathering
/// trims it before FTML's inline pairing runs. A line break reset matters:
/// `[[/ul]] \n__ d` keeps the pad on the close line but the closer sits on the
/// next line, so live pairs it.
fn wikidot_tail_lead_space(parser: &Parser) -> bool {
    let mut padding = false;
    for token in std::iter::once(parser.current()).chain(parser.remaining()) {
        match token.token {
            Token::Whitespace => padding = true,
            Token::LineBreak | Token::ParagraphBreak => padding = false,
            Token::InputEnd => return false,
            _ => return padding,
        }
    }
    false
}

fn wikidot_source_ends_with_list_close(
    source: &str,
    pos: usize,
    block_rule: &BlockRule,
) -> bool {
    let mut tail = &source[..pos];
    if let Some(stripped) = tail.strip_suffix("]]]") {
        tail = stripped;
    } else if let Some(stripped) = tail.strip_suffix("]]") {
        tail = stripped;
    } else {
        return false;
    }
    tail = tail.trim_end_matches([' ', '\t']);
    if let Some(stripped) = tail.strip_suffix('_') {
        tail = stripped;
    }
    let names: &[&str] = if block_rule.is_list_container() {
        &["ul", "ol"]
    } else {
        block_rule.accepts_names
    };
    names.iter().any(|name| {
        let Some(written) = tail.get(tail.len().saturating_sub(name.len())..) else {
            return false;
        };
        let Some(before_name) = tail.strip_suffix(written) else {
            return false;
        };
        written.eq_ignore_ascii_case(name)
            && before_name.trim_end_matches([' ', '\t']).ends_with("[[/")
    })
}

fn wikidot_blank_after_position(source: &str, from: usize) -> bool {
    let rest = source.get(from..).unwrap_or("");
    let Some(after_first_nl) = rest
        .trim_start_matches([' ', '\t'])
        .strip_prefix("\r\n")
        .or_else(|| rest.trim_start_matches([' ', '\t']).strip_prefix('\n'))
    else {
        return false;
    };
    after_first_nl
        .trim_start_matches([' ', '\t'])
        .starts_with(['\n', '\r'])
}

fn record_wikidot_explicit_list_end(parser: &Parser) {
    if parser.settings().layout.legacy() {
        parser.record_wikidot_explicit_list_end(parser.current().span.start);
    }
}

fn post_list_blank_gap(parser: &Parser<'_, '_>, list_end: usize) -> bool {
    let source = parser.full_text().inner();
    let between = source.get(list_end..parser.current().span.start);
    let Some(between) = between else {
        return false;
    };
    if !between
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
    {
        return false;
    }
    let mut cur = parser.current().token;
    let mut rest = parser.remaining();
    while cur == Token::Whitespace {
        let Some((first, tail)) = rest.split_first() else {
            return false;
        };
        cur = first.token;
        rest = tail;
    }
    if cur == Token::LineBreak {
        while matches!(
            rest.first().map(|token| token.token),
            Some(Token::Whitespace)
        ) {
            rest = &rest[1..];
        }
        if !matches!(
            rest.first().map(|token| token.token),
            Some(Token::ParagraphBreak)
        ) {
            return false;
        }
        rest = &rest[1..];
    } else if cur != Token::ParagraphBreak {
        return false;
    }
    while matches!(
        rest.first().map(|token| token.token),
        Some(Token::Whitespace)
    ) {
        rest = &rest[1..];
    }
    !matches!(
        rest.first().map(|token| token.token),
        None | Some(
            Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockStar
                | Token::LeftBlockEnd
                | Token::RightBlock
                | Token::Heading
                | Token::Equals
                | Token::Quote
                | Token::TableColumn
                | Token::TableColumnTitle
                | Token::TableColumnCenter
                | Token::TableColumnRight
        )
    )
}

fn maybe_stamp_post_list_blank_gap(
    parser: &Parser<'_, '_>,
    element: &mut Element<'_>,
    list_end: usize,
) {
    if !parser.settings().layout.legacy() {
        return;
    }
    let Element::List {
        wikidot_explicit_block: true,
        attributes,
        ..
    } = element
    else {
        return;
    };
    if post_list_blank_gap(parser, list_end) {
        attributes.insert(WIKIDOT_POST_LIST_BLANK_GAP_MARKER, Cow::Borrowed(""));
    }
}

/// PU81 (plainul-text-mid): turns a trailing lone native sub-list into the
/// open inline-styled item the sibling-list merge below produces, so
/// pending literal content (or the arriving list) can join it.
fn inline_wikidot_sublist_item<'t>(items: &mut Vec<ListItem<'t>>) {
    if matches!(items.last(), Some(ListItem::SubList { .. }))
        && let Some(ListItem::SubList { element: sub }) = items.pop()
    {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("style", cow!("list-style: none; display: inline")));
        items.push(ListItem::Elements {
            elements: vec![*sub],
            attributes,
        });
    }
}

/// REFCORR182 (#406): whether an explicit `[[li]]` item contains an internal
/// blank-line or block split (horizontal rule, heading, blockquote, paragraph,
/// or authored blank line) after a non-empty literal lead segment.
fn wikidot_li_has_split_literal_lead(
    list_item: &ListItem<'_>,
    list_body_source: &str,
) -> bool {
    if let ListItem::Elements { elements, .. } = list_item {
        let mut seen_lead = false;
        for element in elements {
            let is_split_block = matches!(element, Element::HorizontalRule)
                || matches!(
                    element,
                    Element::Container(container)
                        if matches!(
                            container.ctype(),
                            ContainerType::Blockquote
                                | ContainerType::Paragraph
                                | ContainerType::Header(_)
                        )
                );
            if is_split_block {
                return seen_lead;
            }
            if !element.is_whitespace() {
                seen_lead = true;
            }
        }
    }

    // Check raw source of the first `[[li...]]...[[/li]]` for an authored
    // blank-line split after a non-empty literal lead segment (which
    // `parse_list_item` collapses into adjacent text runs).
    let lower = list_body_source.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(rel) = lower[search_from..].find("[[li") {
        let idx = search_from + rel;
        let after = lower.as_bytes().get(idx + 4).copied();
        if matches!(after, Some(b']' | b' ' | b'\t' | b'\r' | b'\n')) {
            let Some(head_end_rel) = lower[idx + 4..].find("]]") else {
                return false;
            };
            let body_start = idx + 4 + head_end_rel + 2;
            let body_end = lower[body_start..]
                .find("[[/li")
                .map_or(list_body_source.len(), |end_rel| body_start + end_rel);
            let body = &list_body_source[body_start..body_end];
            let lines: Vec<&str> = body.split('\n').collect();
            let mut end = lines.len();
            while end > 0
                && lines[end - 1]
                    .bytes()
                    .all(|b| matches!(b, b' ' | b'\t' | b'\r'))
            {
                end -= 1;
            }
            let mut seen_lead = false;
            for line in &lines[..end] {
                let blank = line.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r'));
                if blank {
                    if seen_lead {
                        return true;
                    }
                } else {
                    seen_lead = true;
                }
            }
            return false;
        }
        search_from = idx + 4;
    }
    false
}

fn wikidot_list_head_is_own_line(source: &str, head_byte: usize) -> bool {
    let line_start = source[..head_byte]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    source[line_start..head_byte]
        .trim_matches([' ', '\t'])
        .is_empty()
}

/// DIVMID: inside an enclosing flat frame, item-trailing literal content
/// after a native list joins the open item as paragraphs (the frame's
/// paragraph flow owns the tail; live renders `<p>text</p>`, saved-page
/// probes muse-probe-divmid-div-after-ul and -div-mid-tail). Returns
/// whether the content joined an item that ends with a native list.
/// Blank-separated runs split like the page-root mid join (MIDBLANK).
fn join_wikidot_frame_tail_literals<'t>(
    source: &str,
    items: &mut Vec<ListItem<'t>>,
    pending: &mut Vec<Element<'t>>,
) -> bool {
    if matches!(items.last(), Some(ListItem::SubList { .. })) {
        inline_wikidot_sublist_item(items);
    }
    let Some(ListItem::Elements { elements, .. }) = items.last_mut() else {
        return false;
    };
    if !matches!(elements.last(), Some(Element::List { .. })) {
        return false;
    }
    join_wikidot_mid_list_literals(source, elements, pending);
    true
}

/// MIDBLANK: whether the source line directly above `content_start` is
/// blank (empty or whitespace-only). Only that one line is inspected, so
/// block markup between two runs can never fake a blank.
fn wikidot_blank_line_before(source: &str, content_start: usize) -> bool {
    let bytes = source.as_bytes();
    if content_start == 0 || content_start > bytes.len() {
        return false;
    }
    let mut index = content_start;
    while index > 0 && (bytes[index - 1] == b' ' || bytes[index - 1] == b'\t') {
        index -= 1;
    }
    if index == 0 || bytes[index - 1] != b'\n' {
        return false;
    }
    index -= 1;
    if index > 0 && bytes[index - 1] == b'\r' {
        index -= 1;
    }
    while index > 0 && (bytes[index - 1] == b' ' || bytes[index - 1] == b'\t') {
        index -= 1;
    }
    index == 0 || bytes[index - 1] == b'\n' || bytes[index - 1] == b'\r'
}

/// MIDBLANK: one blank-delimited piece of pending mid literals. A run
/// records whether a blank gap precedes it; anything not paragraph-safe
/// (e.g. a formed div) is its own segment.
enum WikidotBlankSegment<'t> {
    Run {
        elements: Vec<Element<'t>>,
        blank_before: bool,
    },
    Other(Box<Element<'t>>),
}

/// MIDBLANK: splits pending mid literals at source-anchored blank lines
/// (saved-page probes muse-probe-midblank-*: each blank-separated run is
/// its own paragraph). The blank-line distinction is lost during body
/// gathering (a blank collapses to one `LineBreak`, byte-identical to a
/// plain line break), so the split is re-anchored here: a break cluster is
/// a blank boundary exactly when the next content element starts its line
/// after a blank line. Elements store no spans, so the next content
/// element's start comes from its borrowed text address, like the other
/// source-anchored list scans.
fn wikidot_split_blank_runs<'t>(
    source: &str,
    pending: Vec<Element<'t>>,
) -> Vec<WikidotBlankSegment<'t>> {
    let mut pending = pending;
    while pending.first().is_some_and(|element| {
        element.is_whitespace() || matches!(element, Element::LineBreaks(_))
    }) {
        pending.remove(0);
    }
    while pending.last().is_some_and(|element| {
        element.is_whitespace() || matches!(element, Element::LineBreaks(_))
    }) {
        pending.pop();
    }
    let mut segments = Vec::new();
    let mut run: Vec<Element<'t>> = Vec::new();
    let mut run_blank_before = false;
    let mut cluster: Vec<Element<'t>> = Vec::new();
    let flush_run = |segments: &mut Vec<WikidotBlankSegment<'t>>,
                     run: &mut Vec<Element<'t>>,
                     run_blank_before: &mut bool| {
        if !run.is_empty() {
            segments.push(WikidotBlankSegment::Run {
                elements: std::mem::take(run),
                blank_before: *run_blank_before,
            });
        }
        *run_blank_before = false;
    };
    for element in pending {
        if element.is_whitespace() || matches!(element, Element::LineBreaks(_)) {
            cluster.push(element);
            continue;
        }
        if !element.paragraph_safe() {
            flush_run(&mut segments, &mut run, &mut run_blank_before);
            cluster.clear();
            segments.push(WikidotBlankSegment::Other(Box::new(element)));
            continue;
        }
        if !cluster.is_empty() {
            let blank = element_source_offset(source, &element)
                .is_some_and(|start| wikidot_blank_line_before(source, start));
            if blank {
                flush_run(&mut segments, &mut run, &mut run_blank_before);
                cluster.clear();
                run_blank_before = true;
            } else {
                run.append(&mut cluster);
            }
        }
        run.push(element);
    }
    flush_run(&mut segments, &mut run, &mut run_blank_before);
    segments
}

/// MIDBLANK: appends one run bare (no paragraph wrap), dropping its
/// trailing breaks (they are separators, not run content). Leading breaks
/// stay: they glue the run to a preceding formed block on live
/// (muse-probe-midblank-mid-div-textlast-noblank renders `<br>t1` bare).
fn wikidot_push_bare_mid_run<'t>(
    item_elements: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
) {
    while run.last().is_some_and(|element| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
    }) {
        run.pop();
    }
    if run.is_empty() {
        return;
    }
    item_elements.append(run);
}

/// MIDBLANK: reassembles blank-delimited runs for a degraded or trailing
/// flush. `first_bare` keeps the opening run bare (before-first and
/// text-only live keep the body-leading run bare); `last_bare` keeps the
/// closing run bare (after-last and text-only live keep the body-final run
/// bare). Interior runs always wrap as one paragraph each. Anything but a
/// clean split (formed blocks present, a single blank-free run, only
/// whitespace) restores the legacy pending untouched.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum BareRunEdge {
    First,
    Last,
    Both,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct LiteralListItemOptions {
    append_to_last: bool,
    outer_list_is_scored: bool,
    content_follows: bool,
    f7_enclosing: bool,
    deeper_blank_before_content: bool,
    has_crossed_collapsible: bool,
}

fn wikidot_list_body_has_unclosed_collapsible(inner_body: &str) -> bool {
    let lower = inner_body.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut depth = 0usize;
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("[[") {
        let start = pos + rel;
        let rest = &lower[start + 2..];
        if let Some(after) = rest.strip_prefix("collapsible")
            && after
                .as_bytes()
                .first()
                .is_none_or(|b| *b == b']' || b.is_ascii_whitespace())
        {
            depth += 1;
            pos = start + 2 + "collapsible".len();
        } else if let Some(after) = rest.strip_prefix("/collapsible")
            && after
                .as_bytes()
                .first()
                .is_none_or(|b| *b == b']' || b.is_ascii_whitespace())
        {
            depth = depth.saturating_sub(1);
            pos = start + 2 + "/collapsible".len();
        } else {
            pos = (start + 2).min(bytes.len());
        }
    }
    depth > 0
}

fn wikidot_assemble_blank_runs(
    source: &str,
    pending: &mut Vec<Element<'_>>,
    edge: BareRunEdge,
) {
    let first_bare = matches!(edge, BareRunEdge::First | BareRunEdge::Both);
    let last_bare = matches!(edge, BareRunEdge::Last | BareRunEdge::Both);
    let all_paragraph_safe = pending.iter().all(Element::paragraph_safe);
    let only_safe_or_table = !all_paragraph_safe
        && pending
            .iter()
            .all(|el| el.paragraph_safe() || matches!(el, Element::Table(_)));
    if !all_paragraph_safe && !only_safe_or_table {
        return;
    }
    if only_safe_or_table {
        let mut probe_segments = wikidot_split_blank_runs(source, pending.clone());
        let saw_blank_run_after_table = {
            let mut saw_table = false;
            probe_segments.iter().any(|seg| match seg {
                WikidotBlankSegment::Other(el)
                    if matches!(el.as_ref(), Element::Table(_)) =>
                {
                    saw_table = true;
                    false
                }
                WikidotBlankSegment::Run {
                    blank_before: true, ..
                } if saw_table => true,
                _ => false,
            })
        };
        if !saw_blank_run_after_table {
            probe_segments.clear();
            return;
        }
    }
    let segments = wikidot_split_blank_runs(source, std::mem::take(pending));
    if segments.len() <= 1 {
        *pending = segments
            .into_iter()
            .flat_map(|seg| match seg {
                WikidotBlankSegment::Run { elements, .. } => elements,
                WikidotBlankSegment::Other(element) => vec![*element],
            })
            .collect();
        return;
    }
    let last = segments.len() - 1;
    let mut combined = Vec::new();
    for (index, segment) in segments.into_iter().enumerate() {
        match segment {
            WikidotBlankSegment::Run { mut elements, .. } => {
                if (index == 0 && first_bare) || (index == last && last_bare) {
                    neutralize_wikidot_unmatched_double_dash(&mut elements);
                    wikidot_push_bare_mid_run(&mut combined, &mut elements);
                } else {
                    push_wikidot_mid_list_paragraph(&mut combined, &mut elements);
                }
            }
            WikidotBlankSegment::Other(element) => {
                if all_paragraph_safe {
                    let mut run = vec![*element];
                    if (index == 0 && first_bare) || (index == last && last_bare) {
                        neutralize_wikidot_unmatched_double_dash(&mut run);
                        wikidot_push_bare_mid_run(&mut combined, &mut run);
                    } else {
                        push_wikidot_mid_list_paragraph(&mut combined, &mut run);
                    }
                } else {
                    combined.push(*element);
                }
            }
        }
    }
    *pending = combined;
}

/// PU81 (plainul-text-mid): appends pending literal content between two
/// native lists to the open item. Each blank-separated run wraps as one
/// paragraph (saved-page probes muse-probe-midblank-*: a blank-free run is
/// one `<p>`, inner line breaks stay inside it); anything else (e.g. a
/// formed div, probe muse-probe-pu81b-mid-div) joins as-is, and a run
/// glued to a preceding formed block stays bare like live
/// (muse-probe-midblank-mid-div-textlast-noblank).
fn join_wikidot_mid_list_literals<'t>(
    source: &str,
    item_elements: &mut Vec<Element<'t>>,
    pending: &mut Vec<Element<'t>>,
) {
    let segments = wikidot_split_blank_runs(source, std::mem::take(pending));
    let mut bare_after_other = false;
    for segment in segments {
        match segment {
            WikidotBlankSegment::Other(element) => {
                item_elements.push(*element);
                bare_after_other = true;
            }
            WikidotBlankSegment::Run {
                mut elements,
                blank_before,
            } => {
                if bare_after_other && !blank_before {
                    wikidot_push_bare_mid_run(item_elements, &mut elements);
                } else {
                    push_wikidot_mid_list_paragraph(item_elements, &mut elements);
                }
                bare_after_other = false;
            }
        }
    }
}

fn push_wikidot_mid_list_paragraph<'t>(
    item_elements: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
) {
    while run.last().is_some_and(|element| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
    }) {
        run.pop();
    }
    if run.is_empty() {
        return;
    }
    item_elements.push(Element::Container(Container::new(
        ContainerType::Paragraph,
        std::mem::take(run),
        AttributeMap::new(),
    )));
}

fn push_literal_list_item<'t>(
    items: &mut Vec<ListItem<'t>>,
    elements: &mut Vec<Element<'t>>,
    options: LiteralListItemOptions,
) {
    let LiteralListItemOptions {
        append_to_last,
        outer_list_is_scored,
        content_follows,
        f7_enclosing,
        deeper_blank_before_content,
        has_crossed_collapsible,
    } = options;
    while elements.last().is_some_and(Element::is_whitespace) {
        elements.pop();
    }
    if elements.iter().all(|element| {
        element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
    }) {
        elements.clear();
        return;
    }

    if append_to_last
        && let Some(ListItem::Elements {
            elements: item_elements,
            ..
        }) = items.last_mut()
    {
        if !item_elements.is_empty()
            && elements.first().is_some_and(|element| {
                matches!(
                    element,
                    Element::Text(text)
                        if !text.is_empty()
                            && text.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
                )
            })
        {
            elements[0] = Element::Text(Cow::Borrowed(" "));
        }
        // Live joins an un-item'd line after a list with a break: the
        // newline after the list's last line shows as `<br>` before the
        // text, while a following list stays glued to it. NLFG: inside an
        // explicit [[li]] item or at page root live glues the text directly
        // (saved-page probes muse-probe-nlfg7-*); the break holds when the
        // list sits inside an enclosing flat block (the hoisted-between
        // lazy-line pin), which is the `f7_enclosing` flag.
        if f7_enclosing
            && matches!(
                item_elements.last(),
                Some(Element::List {
                    wikidot_explicit_block: false,
                    ..
                })
            )
            && elements.first().is_some_and(|element| {
                !element.is_whitespace() && element.paragraph_safe()
            })
        {
            item_elements.push(Element::LineBreak);
        }
        item_elements.append(elements);
    } else {
        if f7_enclosing {
            wrap_post_heading_segments(elements, true, false, true);
        }
        if append_to_last && !outer_list_is_scored {
            wrap_wikidot_malformed_scored_items(elements, content_follows);
        }
        // Item 91(c), Wikidot layout only (`append_to_last` carries the
        // legacy-layout flag at every call site): a degraded literal item
        // whose first element is a blockquote — i.e. a quote row deeper
        // than the list's own quote level preceded the degraded head in
        // source — renders with `display: inline` on live (saved-page
        // probes muse-probe-di91-*: content-agnostic across blockquote
        // paragraphs, native/explicit lists, tables, headings; order
        // sensitive — a deeper row after the head, or any same-depth row
        // before it, keeps the plain none style). Same-depth block
        // children (e.g. a formed table first) do not trigger it. The
        // gate keeps the Wikijump-layout degraded trees (which form such
        // items for shapes Wikidot pairs cleanly) byte-identical to base.
        // BRIEF-CB91: a BLANK deeper quote row also triggers inline on
        // live but leaves no element, so the first-element test cannot see
        // it; the head-time region scan (`deeper_blank_before_content`,
        // saved-page probes muse-probe-cb91-*) carries that sighting here.
        let starts_with_crossed_collapsible = has_crossed_collapsible
            && matches!(elements.first(), Some(Element::Collapsible { .. }));
        let style = if append_to_last
            && (elements.first().is_some_and(|element| {
                matches!(
                    element,
                    Element::Container(container)
                        if matches!(
                            container.ctype(),
                            ContainerType::Blockquote
                                | ContainerType::Div
                                | ContainerType::Header(_)
                        )
                ) || matches!(
                    element,
                    Element::HorizontalRule
                        | Element::WikidotBlockFrame { .. }
                        | Element::Partial(PartialElement::WikidotBlockOpen(
                            crate::tree::WikidotBlockShell::Div { .. }
                                | crate::tree::WikidotBlockShell::Align { .. }
                        ))
                )
            }) || starts_with_crossed_collapsible
                || deeper_blank_before_content)
        {
            "list-style: none; display: inline"
        } else {
            "list-style: none"
        };
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("style", cow!(style)));
        items.push(ListItem::Elements {
            elements: std::mem::take(elements),
            attributes,
        });
    }
}

fn wikidot_li_flat_spans(
    parser: &Parser<'_, '_>,
    items: &[ListItem],
) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for item in items {
        let ListItem::Elements { elements, .. } = item else {
            continue;
        };
        for element in elements {
            let Element::Partial(partial) = element else {
                continue;
            };
            let head = match partial {
                PartialElement::WikidotBlockOpen(shell) => shell.head_byte(),
                PartialElement::WikidotBlockClose(kind) => kind.head_byte(),
                _ => continue,
            };
            if let Some(pair) = parser.wikidot_block_pair_at_head_byte(head) {
                let span = (pair.head_byte, pair.closer_byte);
                if !spans.contains(&span) {
                    spans.push(span);
                }
            }
        }
    }
    spans
}

fn wikidot_li_span_covers(spans: &[(usize, usize)], pos: usize) -> bool {
    spans
        .iter()
        .any(|(head, closer)| *head < pos && pos < *closer)
}

fn wikidot_li_open_heads(elements: &[Element]) -> Vec<usize> {
    elements
        .iter()
        .filter_map(|element| match element {
            Element::Partial(PartialElement::WikidotBlockOpen(shell)) => {
                Some(shell.head_byte())
            }
            _ => None,
        })
        .collect()
}

fn wikidot_li_apply_b5<'t>(
    parser: &Parser<'_, '_>,
    list_type: ListType,
    items: &mut Vec<ListItem<'t>>,
    partial_item_indices: &[usize],
    heads: &[usize],
    closes: &[usize],
) -> Option<Vec<Element<'t>>> {
    let spans = wikidot_li_flat_spans(parser, items);
    if spans.is_empty() {
        return None;
    }
    let base = partial_item_indices.first().copied().unwrap_or(0);
    let mut merged: Vec<ListItem<'t>> = Vec::with_capacity(items.len());
    merged.extend(items.drain(..base));
    let mut partials: std::collections::VecDeque<ListItem<'t>> =
        items.drain(..).collect();
    let mut hi = 0usize;
    while let Some(outer) = partials.pop_front() {
        let Some(&close_pos) = closes.get(hi) else {
            merged.push(outer);
            continue;
        };
        let dropped = wikidot_li_span_covers(&spans, close_pos);
        let mut inner_count = 0usize;
        while hi + inner_count + 1 < heads.len()
            && wikidot_li_span_covers(&spans, heads[hi + inner_count + 1])
        {
            inner_count += 1;
        }
        if !dropped || inner_count == 0 {
            merged.push(outer);
            hi += 1;
            continue;
        }
        let (mut outer_elements, outer_attributes) = match outer {
            ListItem::Elements {
                elements,
                attributes,
            } => (elements, attributes),
            other => {
                merged.push(other);
                hi += 1;
                continue;
            }
        };
        let outer_heads = wikidot_li_open_heads(&outer_elements);
        let mut inner_items: Vec<(Vec<Element<'t>>, crate::tree::AttributeMap<'t>)> =
            Vec::new();
        for _ in 0..inner_count {
            let Some(inner) = partials.pop_front() else {
                break;
            };
            let ListItem::Elements {
                elements,
                attributes,
            } = inner
            else {
                continue;
            };
            inner_items.push((elements, attributes));
        }
        let mut post = Vec::new();
        let mut close_element = None;
        if let Some((elements, attributes)) = inner_items.pop() {
            let split_at = elements.iter().position(|element| {
                let Element::Partial(PartialElement::WikidotBlockClose(kind)) = element
                else {
                    return false;
                };
                outer_heads.contains(&kind.head_byte())
            });
            match split_at {
                Some(at) => {
                    let mut elements = elements;
                    post = elements.split_off(at + 1);
                    close_element = elements.pop();
                    let pre = elements;
                    if !pre.is_empty() {
                        inner_items.push((pre, attributes));
                    }
                }
                None => inner_items.push((elements, attributes)),
            }
        }
        if !inner_items.is_empty() {
            let inner_list_items: Vec<ListItem> = inner_items
                .into_iter()
                .map(|(elements, attributes)| ListItem::Elements {
                    elements,
                    attributes,
                })
                .collect();
            outer_elements.push(Element::List {
                ltype: list_type,
                items: inner_list_items,
                attributes: crate::tree::AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            });
        }
        if let Some(close) = close_element {
            outer_elements.push(close);
        }
        outer_elements.extend(post);
        merged.push(ListItem::Elements {
            elements: outer_elements,
            attributes: outer_attributes,
        });
        hi += 1 + inner_count;
    }
    *items = merged;
    wikidot_li_split_external_close(items, heads, closes)
}

fn wikidot_li_split_external_close<'t>(
    items: &mut Vec<ListItem<'t>>,
    heads: &[usize],
    closes: &[usize],
) -> Option<Vec<Element<'t>>> {
    let ranges: Vec<(usize, usize)> = heads
        .iter()
        .zip(closes.iter())
        .map(|(head, close)| (*head, *close))
        .collect();
    let head_inside = |head: usize| {
        ranges
            .iter()
            .any(|(start, end)| *start < head && head < *end)
    };
    let found = items.iter().enumerate().find_map(|(item_index, item)| {
        let ListItem::Elements { elements, .. } = item else {
            return None;
        };
        elements
            .iter()
            .position(|element| {
                let Element::Partial(PartialElement::WikidotBlockClose(kind)) = element
                else {
                    return false;
                };
                !head_inside(kind.head_byte())
            })
            .map(|at| (item_index, at))
    });
    let (item_index, at) = found?;
    let mut escaped = match &mut items[item_index] {
        ListItem::Elements { elements, .. } => elements.split_off(at),
        _ => return None,
    };
    let mut drained: Vec<Element<'t>> = Vec::new();
    for later in items.drain(item_index + 1..) {
        let ListItem::Elements { elements, .. } = later else {
            continue;
        };
        drained.extend(elements);
    }
    escaped.extend(drained);
    if matches!(
        &items[item_index],
        ListItem::Elements { elements, .. } if elements.is_empty()
    ) {
        items.remove(item_index);
    }
    Some(escaped)
}

fn strip_wikidot_clearfloat_line_breaks(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index + 1 < elements.len() {
        if matches!(elements[index], Element::ClearFloat(_))
            && elements[index + 1] == Element::LineBreak
        {
            elements.remove(index + 1);
        } else {
            index += 1;
        }
    }
}

fn wikidot_after_list_is_adjacent_split_lead_explicit_list(rest: &str) -> bool {
    let s = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    if s.starts_with('\n') || s.starts_with("\r\n") {
        return false;
    }
    let s = s.trim_start_matches([' ', '\t']);
    let Some(after_open) = s.strip_prefix("[[") else {
        return false;
    };
    let Some(close_idx) = after_open.find("]]") else {
        return false;
    };
    let tag_inner = &after_open[..close_idx];
    if tag_inner.contains('\n') {
        return false;
    }
    let list_tag = tag_inner
        .trim()
        .to_ascii_lowercase()
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if !matches!(list_tag.as_str(), "ul" | "ol" | "ul_" | "ol_") {
        return false;
    }
    let mut body = &after_open[close_idx + 2..];
    body = body
        .strip_prefix("\r\n")
        .or_else(|| body.strip_prefix('\n'))
        .unwrap_or(body);
    let body = body.trim_start_matches([' ', '\t']);
    let Some(after_li_open) = body.strip_prefix("[[") else {
        return false;
    };
    let Some(li_close_idx) = after_li_open.find("]]") else {
        return false;
    };
    let li_tag_inner = &after_li_open[..li_close_idx];
    if li_tag_inner.contains('\n') {
        return false;
    }
    let li_tag = li_tag_inner
        .trim()
        .to_ascii_lowercase()
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if li_tag != "li" {
        return false;
    }
    let li_body = &after_li_open[li_close_idx + 2..];
    let li_body = li_body
        .strip_prefix("\r\n")
        .or_else(|| li_body.strip_prefix('\n'))
        .unwrap_or(li_body);
    let mut seen_lead = false;
    for raw_line in li_body.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("[[/li")
            || lower.starts_with("[[/ul")
            || lower.starts_with("[[/ol")
        {
            break;
        }
        if lower.contains("[[code") {
            return false;
        }
        if trimmed.is_empty() {
            continue;
        }
        let plus_count = line.bytes().take_while(|&b| b == b'+').count();
        let is_heading = (1..=6).contains(&plus_count)
            && line
                .as_bytes()
                .get(plus_count)
                .is_some_and(|&b| b == b' ' || b == b'\t');
        let hr_trimmed = line.trim_end_matches([' ', '\t']);
        let is_hr = hr_trimmed.len() >= 4 && hr_trimmed.bytes().all(|b| b == b'-');
        if is_heading || is_hr {
            return seen_lead;
        }
        seen_lead = true;
    }
    false
}

fn wikidot_after_list_is_adjacent_blank_li_explicit_list(rest: &str) -> bool {
    let s = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    if s.starts_with('\n') || s.starts_with("\r\n") {
        return false;
    }
    let s = s.trim_start_matches([' ', '\t']);
    let Some(after_open) = s.strip_prefix("[[") else {
        return false;
    };
    let Some(close_idx) = after_open.find("]]") else {
        return false;
    };
    let tag_inner = &after_open[..close_idx];
    if tag_inner.contains('\n') {
        return false;
    }
    let list_tag = tag_inner
        .trim()
        .to_ascii_lowercase()
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if !matches!(list_tag.as_str(), "ul" | "ol" | "ul_" | "ol_") {
        return false;
    }
    let body = &after_open[close_idx + 2..];
    let body = body
        .strip_prefix("\r\n")
        .or_else(|| body.strip_prefix('\n'))
        .unwrap_or(body);
    let body = body.trim_start_matches([' ', '\t']);
    let Some(after_li_open) = body.strip_prefix("[[") else {
        return false;
    };
    let Some(li_close_idx) = after_li_open.find("]]") else {
        return false;
    };
    let li_tag_inner = &after_li_open[..li_close_idx];
    if li_tag_inner.contains('\n') {
        return false;
    }
    let li_tag = li_tag_inner
        .trim()
        .to_ascii_lowercase()
        .split_ascii_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if li_tag != "li" {
        return false;
    }
    let li_body = &after_li_open[li_close_idx + 2..];
    let li_body = li_body
        .strip_prefix("\r\n")
        .or_else(|| li_body.strip_prefix('\n'))
        .unwrap_or(li_body);
    let mut seen_lead = false;
    let mut seen_blank = false;
    for raw_line in li_body.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("[[/li")
            || lower.starts_with("[[/ul")
            || lower.starts_with("[[/ol")
        {
            break;
        }
        if trimmed.is_empty() {
            if seen_lead {
                seen_blank = true;
            }
            continue;
        }
        if seen_blank {
            return true;
        }
        seen_lead = true;
    }
    false
}

fn wikidot_after_list_is_eof_or_break_block(rest: &str) -> bool {
    if rest.trim().is_empty() {
        return true;
    }
    let mut s = rest;
    let mut newlines = 0;
    while newlines < 2 {
        if let Some(next) = s.strip_prefix("\r\n").or_else(|| s.strip_prefix('\n')) {
            s = next;
            newlines += 1;
        } else {
            break;
        }
    }
    if newlines == 0 {
        return false;
    }
    let line = s.split('\n').next().unwrap_or("").trim_end_matches('\r');
    let plus_count = line.bytes().take_while(|&b| b == b'+').count();
    if (1..=6).contains(&plus_count)
        && line
            .as_bytes()
            .get(plus_count)
            .is_some_and(|&b| b == b' ' || b == b'\t')
    {
        return true;
    }
    let trimmed = line.trim_end_matches([' ', '\t']);
    trimmed.len() >= 4 && trimmed.bytes().all(|b| b == b'-')
}

fn wikidot_content_follows(tokens: &[ExtractedToken<'_>]) -> bool {
    let mut in_comment = false;
    let mut in_block_end = false;
    let mut comment_tail_dashes = false;
    for extracted in tokens {
        if in_block_end {
            if extracted.token == Token::RightBlock {
                in_block_end = false;
            }
            continue;
        }
        if in_comment {
            if comment_tail_dashes && extracted.token == Token::RightBracket {
                in_comment = false;
                comment_tail_dashes = false;
            } else {
                comment_tail_dashes = extracted.slice.ends_with("--");
            }
            continue;
        }
        match extracted.token {
            Token::InputEnd => return false,
            Token::LineBreak | Token::ParagraphBreak | Token::Whitespace => {}
            Token::LeftComment => in_comment = true,
            Token::LeftBlockEnd => in_block_end = true,
            Token::Other if extracted.slice.trim().is_empty() => {}
            _ => return true,
        }
    }
    false
}

fn wrap_wikidot_malformed_scored_items(
    elements: &mut Vec<Element<'_>>,
    content_follows: bool,
) {
    let mut lines = vec![Vec::new()];
    for element in std::mem::take(elements) {
        if element == Element::LineBreak {
            lines.push(Vec::new());
        } else {
            lines.last_mut().unwrap().push(element);
        }
    }
    let line_text = |line: &[Element]| {
        line.iter()
            .filter_map(|element| match element {
                Element::Text(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect::<String>()
    };
    if line_text(&lines[0]) != "[[li_]]" {
        *elements = join_lines(lines);
        return;
    }
    let Some(paragraph_start) = lines
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(index, line)| (line_text(line) == "[[li_]]").then_some(index))
    else {
        *elements = join_lines(lines);
        return;
    };

    let paragraph_lines = lines.split_off(paragraph_start);
    *elements = join_lines(lines);
    for line in paragraph_lines {
        if line.is_empty() {
            continue;
        }
        if line
            .iter()
            .all(|element| matches!(element, Element::Text(_)))
            && line_text(&line) == "[[/li]]"
            && !content_follows
        {
            elements.extend(line);
            continue;
        }
        let paragraph =
            Container::new(ContainerType::Paragraph, line, AttributeMap::new());
        elements.push(Element::Container(paragraph));
    }
}

fn join_lines<'t>(lines: Vec<Vec<Element<'t>>>) -> Vec<Element<'t>> {
    let mut elements = Vec::new();
    for (index, line) in lines.into_iter().enumerate() {
        if index > 0 {
            elements.push(Element::LineBreak);
        }
        elements.extend(line);
    }
    elements
}

/// Live's Bibliography rule ends its replacement with a newline of its own, so a
/// source line break after the bibliography block is a blank line: no `<br>`
/// is produced for it. The list item raw-body heuristic must not add one.
/// Whether an explicit `[[li]]` body's last non-blank line is a block closer
/// for a NON-list block (e.g. `* [[/div]]` whose formation dissolved into a
/// native run). In that case the dissolved formation's trailing break is
/// kept after the resulting list, unlike after a `* [[/ul]]`/`[[li]]` close.
/// Item 65(c): unwrap a dissolved unowned-formation run list in an
/// explicit li body. Returns per-li element vecs (first = this li's
/// new content, rest = sibling split items), or None if not applicable.
fn unowned_dissolve_unwrap<'t>(
    elements: &mut Vec<Element<'t>>,
    _li_attributes: &AttributeMap<'t>,
) -> Option<Vec<Vec<Element<'t>>>> {
    if elements.len() == 1
        && let Some(Element::List {
            items,
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: _,
            wikidot_unclosed: false,
            ..
        }) = elements.first()
    {
        let items = items.clone();
        let out: Vec<Vec<Element<'t>>> = items
            .into_iter()
            .map(|item| match item {
                ListItem::Elements { elements, .. } => elements,
                ListItem::SubList { element } => vec![*element],
            })
            .collect();
        return if out.is_empty() { None } else { Some(out) };
    }
    // Mixed: find a dissolved run list element and split around it. The
    // dissolve marker was taken for this body range, so the FIRST
    // non-explicit run-formed list here is the dissolution product; a
    // later run list is ordinary body content that must not be mistaken
    // for it (muse-probe-x88f-g1-hash-after-item).
    let pos = elements.iter().position(|e| {
        matches!(
            e,
            Element::List {
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: _,
                wikidot_unclosed: false,
                ..
            }
        )
    })?;
    let Element::List { items, .. } = elements.remove(pos) else {
        return None;
    };
    let mut dissolved: Vec<Vec<Element<'t>>> = items
        .into_iter()
        .map(|item| match item {
            ListItem::Elements { elements, .. } => elements,
            ListItem::SubList { element } => vec![*element],
        })
        .collect();
    if dissolved.is_empty() {
        return None;
    }
    // Content BEFORE the dissolved formation stays in this li: live keeps
    // it as the leading item and the dissolved items follow as siblings
    // (harvest-c1live probes after-text/after-item).
    // Content AFTER the dissolved formation continues the LAST dissolved
    // item in place instead of opening a new sibling (item 88 follow-up,
    // saved-page probes muse-probe-x88f-g1-*): uafter<br> for plain text,
    // u<ul>...</ul> for a following run, etc.
    let trailing: Vec<Element<'t>> = elements.split_off(pos);
    let before = std::mem::take(elements);
    if !trailing.is_empty()
        && let Some(last) = dissolved.last_mut()
    {
        // Live separates a following formed block from the dissolved
        // item's text with one break (probes muse-probe-x88f-g1-hash-
        // after-heading/-div/-quote); a following run, code block, or
        // inline content joins with no break (after-item/-itemtext/
        // -after-code/-after-inline).
        let block_follower = matches!(
            trailing.first(),
            Some(Element::Container(container))
                if matches!(
                    container.ctype(),
                    ContainerType::Div
                        | ContainerType::Header(_)
                        | ContainerType::Blockquote
                        | ContainerType::Note
                        | ContainerType::Align(_)
                )
        );
        if block_follower && !matches!(last.last(), Some(Element::LineBreak)) {
            last.push(Element::LineBreak);
        }
        last.extend(trailing);
    }
    let mut result = Vec::with_capacity(1 + dissolved.len());
    if !before.is_empty() {
        result.push(before);
    }
    result.extend(dissolved);
    Some(result)
}

/// NLFG (F): does the li body end with a bare flat pair (div, note, or
/// collapsible) whose close is the body's last line and whose bare open
/// appears earlier? Live keeps the item trailing break after a trailing
/// nested list for a dissolved bare div pair (lihoist p5) or a formed
/// note/collapsible pair; pairs with text in their lines, inline pairs,
/// and code/html pairs do not count (saved-page probes muse-probe-nlfg*).
fn wikidot_li_body_ends_with_dissolved_bare_div(source: &str) -> bool {
    fn bare_marker_line(line: &str) -> Option<&str> {
        let mut text = line.trim();
        loop {
            let trimmed = text.trim_start_matches([' ', '\t', '>']);
            if trimmed == text {
                break;
            }
            text = trimmed;
        }
        loop {
            let mut stripped = false;
            for marker in ["* ", "# "] {
                if let Some(rest) = text.strip_prefix(marker) {
                    text = rest.trim();
                    stripped = true;
                    break;
                }
            }
            if !stripped {
                break;
            }
        }
        if text == "*" || text == "#" {
            return None;
        }
        if !text.starts_with("[[") || !text.ends_with("]]") {
            return None;
        }
        let inner = text
            .strip_prefix("[[")
            .and_then(|inner| inner.strip_suffix("]]"));
        if inner.is_none_or(|inner| {
            inner.is_empty() || inner.chars().any(|c| c.is_whitespace())
        }) {
            return None;
        }
        inner
    }

    let lowered = source.to_ascii_lowercase();
    let body = lowered
        .rfind("[[/li")
        .map(|index| &source[..index])
        .unwrap_or(source);
    let Some(close_line) = body.lines().rev().find(|line| !line.trim().is_empty()) else {
        return false;
    };
    let Some(close_inner) = bare_marker_line(close_line) else {
        return false;
    };
    let Some(name) = close_inner.strip_prefix('/') else {
        return false;
    };
    if !matches!(name, "div" | "note" | "collapsible") {
        return false;
    }
    body.lines()
        .any(|line| bare_marker_line(line).is_some_and(|inner| inner == name))
}

/// NLFG (F): does this element tree hold a formed flat block (div, note,
/// or collapsible)? Live keeps the item trailing break after a trailing
/// nested list when a flat-block formation actually formed in the item
/// body (saved-page probes muse-probe-nlfg*).
fn wikidot_li_element_has_formed_flat_container(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            matches!(container.ctype(), ContainerType::Div | ContainerType::Note)
                || container
                    .elements()
                    .iter()
                    .any(wikidot_li_element_has_formed_flat_container)
        }
        Element::Collapsible { elements, .. } => elements
            .iter()
            .any(wikidot_li_element_has_formed_flat_container),
        // Note/collapsible formations land as wikidot block frames at this
        // stage (note-x-between, coll-x-between probes).
        Element::WikidotBlockFrame { .. } => true,
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => elements
                .iter()
                .any(wikidot_li_element_has_formed_flat_container),
            ListItem::SubList { element } => {
                wikidot_li_element_has_formed_flat_container(element)
            }
        }),
        _ => false,
    }
}

/// NL81 (D): an empty native marker line (`* ` / `# ` with no content)
/// takes the item body's closing break with it on live.
fn wikidot_li_body_ends_with_empty_native_marker(source: &str) -> bool {
    let lowered = source.to_ascii_lowercase();
    let body = lowered
        .rfind("[[/li")
        .map(|index| &source[..index])
        .unwrap_or(source);
    let Some(line) = body.lines().rev().find(|line| !line.trim().is_empty()) else {
        return false;
    };
    let line = line.trim_end_matches('\r');
    let trimmed_start = line.trim_start_matches([' ', '\t']);
    let rest = if let Some(r) = trimmed_start.strip_prefix("* ") {
        r
    } else if let Some(r) = trimmed_start.strip_prefix("# ") {
        r
    } else {
        return false;
    };
    rest.trim().is_empty()
}

fn wikidot_li_text_is_bare_block_marker(text: &str) -> bool {
    let text = text.trim();
    if !text.starts_with("[[") || !text.ends_with("]]") {
        return false;
    }
    let Some(inner) = text
        .strip_prefix("[[")
        .and_then(|inner| inner.strip_suffix("]]"))
    else {
        return false;
    };
    let inner = inner.strip_prefix('/').unwrap_or(inner);
    let name = inner.split_whitespace().next().unwrap_or(inner);
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn wikidot_li_is_inline_marker_partial(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Partial(
            PartialElement::InlineSizeOpen(..)
                | PartialElement::InlineSizeClose(_)
                | PartialElement::InlineSpanOpen(..)
                | PartialElement::InlineSpanClose(_)
                | PartialElement::InlineFormatOpen(_)
                | PartialElement::InlineFormatClose(_)
                | PartialElement::InlineColorOpen(..)
                | PartialElement::InlineColorClose
                | PartialElement::InlineAnchorOpen(..)
                | PartialElement::InlineAnchorClose(_)
        )
    )
}

/// NL81 (C): marker-only nested native list at item end — every direct
/// item is only a bare block marker (possibly split across text nodes or
/// inline marker partials). Live drops the trailing break.
fn wikidot_li_marker_only_nested_list(element: &Element<'_>) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    !items.is_empty()
        && items.iter().all(|item| match item {
            ListItem::Elements { elements, .. } => {
                let mut joined = String::new();
                let mut saw_marker_partial = false;
                for e in elements {
                    match e {
                        Element::Text(t) => joined.push_str(t),
                        Element::LineBreak => {}
                        _ if wikidot_li_is_inline_marker_partial(e) => {
                            saw_marker_partial = true;
                        }
                        _ => return false,
                    }
                }
                let joined = joined.trim();
                if joined.is_empty() {
                    saw_marker_partial
                } else {
                    wikidot_li_text_is_bare_block_marker(joined)
                }
            }
            ListItem::SubList { .. } => false,
        })
}

fn trailing_wikidot_bibliography(elements: &[Element<'_>]) -> bool {
    matches!(
        elements.last(),
        Some(Element::BibliographyBlock { .. })
            | Some(Element::Partial(PartialElement::WikidotBlockClose(
                WikidotBlockCloseKind::BibliographyCrossed { .. }
            )))
    )
}

fn note_list_would_take_enclosing_closer<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
    kind: &str,
) -> bool
where
    'r: 't,
{
    let Some(depth_at_footnote) = parser.list_depth_at_footnote() else {
        return false;
    };
    if !parser.in_note() || parser.wikidot_li_pairing_depth() <= depth_at_footnote + 1 {
        return false;
    }
    if same_kind_list_depth_before(parser.full_text().inner(), opener_start, kind) <= 0 {
        return false;
    }
    same_kind_closers_ahead(parser, kind) < 2
}

fn enclosing_same_kind_list_open(source: &str, opener_start: usize, kind: &str) -> bool {
    let end = opener_start.min(source.len());
    let before = &source[..end];
    let mut depth = 0i32;
    let mut index = 0usize;
    while let Some(found) = before[index..].find("[[") {
        let start = index + found;
        match list_marker_at(before, start, kind) {
            Some(true) => {
                depth += 1;
            }
            Some(false) => {
                depth = (depth - 1).max(0);
            }
            None => {}
        }
        index = start + 2;
    }
    depth > 0
}

fn enclosing_same_kind_list_inside_li(
    source: &str,
    opener_start: usize,
    kind: &str,
) -> bool {
    let end = opener_start.min(source.len());
    let before = &source[..end];
    let mut stack: Vec<i32> = Vec::new();
    let mut index = 0usize;
    while let Some(found) = before[index..].find("[[") {
        let start = index + found;
        if let Some(is_open) = list_marker_at(before, start, kind) {
            if is_open {
                stack.push(0);
            } else {
                stack.pop();
            }
        } else if let Some(li_depth) = stack.last_mut() {
            let tail_bytes = &before.as_bytes()[start + 2..];
            if tail_bytes
                .get(..2)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"li"))
                && matches!(tail_bytes.get(2), Some(b']' | b' ' | b'\t' | b'\n' | b'\r'))
            {
                *li_depth += 1;
            } else if tail_bytes
                .get(..3)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"/li"))
                && matches!(tail_bytes.get(3), Some(b']' | b' ' | b'\t'))
            {
                *li_depth = (*li_depth - 1).max(0);
            }
        }
        index = start + 2;
    }
    stack.last().copied().unwrap_or(0) > 0
}

fn same_kind_list_depth_before(source: &str, opener_start: usize, kind: &str) -> i32 {
    let end = opener_start.min(source.len());
    let mut depth = 0i32;
    let mut index = 0usize;
    let text = &source[..end];
    while let Some(found) = text[index..].find("[[") {
        let start = index + found;
        match list_marker_at(text, start, kind) {
            Some(true) => depth += 1,
            Some(false) => depth -= 1,
            None => {}
        }
        index = start + 2;
    }
    depth
}

fn same_kind_closers_ahead<'r, 't>(parser: &Parser<'r, 't>, kind: &str) -> usize
where
    'r: 't,
{
    let mut scan = parser.clone();
    let mut nested = 0i32;
    let mut closers = 0usize;
    loop {
        if scan.current().token == Token::InputEnd || scan.at_hard_body_end_boundary() {
            break;
        }
        let before = scan.current().span.start;
        match scan.current().token {
            Token::LeftBlock => {
                let mut probe = scan.clone();
                if let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                    name,
                    ..
                }) = probe.get_block_name(false)
                {
                    let name = name.strip_suffix('_').unwrap_or(&name);
                    if name.eq_ignore_ascii_case(kind) {
                        nested += 1;
                    }
                }
            }
            Token::LeftBlockEnd => {
                let mut probe = scan.clone();
                if let Ok(name) = probe.get_end_block() {
                    if !name.ends_with('_') && name.eq_ignore_ascii_case(kind) {
                        if nested == 0 {
                            closers += 1;
                        } else {
                            nested -= 1;
                        }
                    }
                    scan.update(&probe);
                    if scan.current().span.start != before {
                        continue;
                    }
                }
            }
            _ => {}
        }
        if scan.step().is_err() || scan.current().span.start == before {
            break;
        }
    }
    closers
}

fn list_marker_at(text: &str, start: usize, kind: &str) -> Option<bool> {
    let rest = text.get(start..)?;
    let (closer, name_at) = if let Some(rest) = rest.strip_prefix("[[/") {
        (true, rest)
    } else {
        (false, rest.strip_prefix("[[")?)
    };
    let name = name_at.get(..kind.len())?;
    if !name.eq_ignore_ascii_case(kind) {
        return None;
    }
    let after = name_at.get(kind.len()..)?;
    if closer {
        after.starts_with("]]").then_some(false)
    } else if after.starts_with("]]") || after.starts_with([' ', '\t']) {
        Some(true)
    } else {
        None
    }
}

fn wikidot_explicit_list_ends_with_simple_table(element: &Element<'_>) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    let Some(ListItem::Elements {
        elements,
        attributes,
    }) = items.last()
    else {
        return false;
    };
    let is_none_item = attributes
        .get()
        .get("style")
        .is_some_and(|style| style.starts_with("list-style: none"));
    if is_none_item {
        return matches!(
            elements.last(),
            Some(Element::Table(table)) if table.table_type == TableType::Simple
        ) || matches!(elements.last(), Some(Element::DefinitionList(_)));
    }
    if items.len() == 1
        && elements.len() == 1
        && matches!(elements.first(), Some(Element::List { .. }))
    {
        return wikidot_explicit_list_ends_with_simple_table(&elements[0]);
    }
    false
}

#[inline(never)]
fn neutralize_wikidot_scored_block_boundary_deflist<'t>(
    items: &mut [ListItem<'t>],
    list_source: &str,
) {
    let has_blank_before_deflist = {
        let mut prev_blank = false;
        let mut found_blank_before_dl = false;
        for line in list_source.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with(':') && trimmed.contains(" : ") && prev_blank {
                found_blank_before_dl = true;
                break;
            }
            prev_blank = trimmed.is_empty();
        }
        found_blank_before_dl
    };
    if has_blank_before_deflist {
        return;
    }
    for item in items.iter_mut() {
        let ListItem::Elements {
            elements,
            attributes,
        } = item
        else {
            continue;
        };
        if !attributes
            .get()
            .get("style")
            .is_some_and(|style| style == "list-style: none")
        {
            continue;
        }
        let has_target = elements.windows(2).any(|w| {
            matches!(
                (&w[0], &w[1]),
                (
                    Element::Container(c),
                    Element::DefinitionList(_)
                ) if c.ctype() == ContainerType::Blockquote
            ) || matches!(
                (&w[0], &w[1]),
                (Element::List { .. }, Element::DefinitionList(_))
            )
        });
        if !has_target {
            continue;
        }
        let mut out = Vec::with_capacity(elements.len() + 4);
        let mut prev_was_block = false;
        for el in elements.drain(..) {
            if prev_was_block && let Element::DefinitionList(dl_items) = el {
                for (i, dl_item) in dl_items.into_iter().enumerate() {
                    if i > 0 {
                        out.push(Element::LineBreak);
                    }
                    out.push(text!(": "));
                    out.extend(dl_item.key_elements);
                    out.push(text!(" : "));
                    out.extend(dl_item.value_elements);
                }
                prev_was_block = false;
                continue;
            }
            prev_was_block = matches!(&el, Element::List { .. })
                || matches!(
                    &el,
                    Element::Container(c) if c.ctype() == ContainerType::Blockquote
                );
            out.push(el);
        }
        *elements = out;
    }
}

fn neutralize_wikidot_unmatched_double_dash(elements: &mut [Element<'_>]) {
    let has_nested_dash = elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(_)
                | Element::Color { .. }
                | Element::Anchor { .. }
                | Element::Style { .. }
        )
    });
    if has_nested_dash {
        return;
    }
    let bare_count = elements
        .iter()
        .filter(|element| matches!(element, Element::Text(t) if t.as_ref() == "--"))
        .count();
    if bare_count == 1 {
        for element in elements.iter_mut() {
            if matches!(element, Element::Text(t) if t.as_ref() == "--") {
                *element = Element::Text(Cow::Borrowed("\u{2014}"));
            }
        }
    }
}

fn unwrap_wikidot_scored_li_paragraphs<'t>(elements: &mut Vec<Element<'t>>) {
    let Some(Element::Container(container)) = elements.last() else {
        return;
    };
    if container.ctype() != ContainerType::Paragraph {
        return;
    }
    let Some(Element::Container(container)) = elements.pop() else {
        return;
    };
    let mut tail = Vec::from(container);
    neutralize_wikidot_unmatched_double_dash(elements);
    neutralize_wikidot_unmatched_double_dash(&mut tail);
    elements.extend(tail);
}

fn wikidot_remainder_after_list_close(remainder: &str) -> Option<&str> {
    let mut probe = remainder.trim_start_matches([' ', '\t']);
    if probe
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/li]]"))
    {
        probe = probe[7..].trim_start_matches([' ', '\t']);
    }
    if let Some(after_nl) = probe
        .strip_prefix("\r\n")
        .or_else(|| probe.strip_prefix('\n'))
    {
        probe = after_nl.trim_start_matches([' ', '\t']);
    }
    if probe.get(..7).is_some_and(|prefix| {
        prefix.eq_ignore_ascii_case("[[/ul]]") || prefix.eq_ignore_ascii_case("[[/ol]]")
    }) {
        Some(&probe[7..])
    } else {
        None
    }
}

fn wikidot_after_scored_close_has_blank_pipe(after: &str) -> bool {
    let trimmed = after.trim_start_matches([' ', '\t']);
    let Some(rest) = trimmed
        .strip_prefix("\r\n")
        .or_else(|| trimmed.strip_prefix('\n'))
    else {
        return false;
    };
    let mut saw_blank = false;
    for line in rest.split('\n') {
        let trimmed_line = line.trim_matches([' ', '\t', '\r']);
        if trimmed_line.is_empty() {
            saw_blank = true;
        } else {
            return saw_blank && trimmed_line.starts_with("||");
        }
    }
    false
}

fn strip_wikidot_break_before_scored_nested_list(
    elements: &mut Vec<Element<'_>>,
    source: &str,
) {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    }) {
        return;
    }
    let scored_flags = wikidot_top_level_nested_list_scored_flags(source);
    if !scored_flags.iter().any(|&(scored, _)| scored) {
        return;
    }
    let mut list_index = 0usize;
    let mut index = 0usize;
    while index < elements.len() {
        if matches!(
            elements[index],
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            let is_scored = scored_flags
                .get(list_index)
                .map(|&(scored, _)| scored)
                .unwrap_or(false);
            list_index += 1;
            if is_scored && index > 0 && elements[index - 1] == Element::LineBreak {
                elements.remove(index - 1);
                continue;
            }
        }
        index += 1;
    }
}

fn has_literal_li_close_text(elements: &[Element<'_>]) -> bool {
    let mut run_start = 0usize;
    while run_start < elements.len() {
        if !matches!(elements[run_start], Element::Text(_)) {
            run_start += 1;
            continue;
        }
        let mut combined = String::new();
        while run_start < elements.len() {
            if let Element::Text(text) = &elements[run_start] {
                combined.push_str(text);
                run_start += 1;
            } else {
                break;
            }
        }
        if combined.to_ascii_lowercase().contains("[[/li]]") {
            return true;
        }
    }
    false
}

fn strip_first_literal_li_close<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let mut run_start = 0usize;
    while run_start < elements.len() {
        if !matches!(elements[run_start], Element::Text(_)) {
            run_start += 1;
            continue;
        }
        let mut run_end = run_start;
        let mut combined = String::new();
        while run_end < elements.len() {
            if let Element::Text(text) = &elements[run_end] {
                combined.push_str(text);
                run_end += 1;
            } else {
                break;
            }
        }
        let lower = combined.to_ascii_lowercase();
        if let Some(pos) = lower.find("[[/li]]") {
            let after_pos = pos + "[[/li]]".len();
            let at_run_end = after_pos == combined.len();
            let mut replaced = String::with_capacity(combined.len() - "[[/li]]".len());
            replaced.push_str(&combined[..pos]);
            replaced.push_str(&combined[after_pos..]);
            if replaced.is_empty() {
                elements.drain(run_start..run_end);
                if at_run_end
                    && matches!(elements.get(run_start), Some(Element::LineBreak))
                {
                    elements.remove(run_start);
                }
            } else {
                elements.splice(
                    run_start..run_end,
                    std::iter::once(Element::Text(Cow::Owned(replaced))),
                );
                if at_run_end
                    && matches!(elements.get(run_start + 1), Some(Element::LineBreak))
                {
                    elements.remove(run_start + 1);
                }
            }
            return true;
        }
        run_start = run_end;
    }
    false
}

fn strip_wikidot_blank_after_literal_li_close(
    elements: &mut Vec<Element<'_>>,
    list_source: &str,
) {
    let lower = list_source.to_ascii_lowercase();
    let has_blank_after_li_close = lower.match_indices("[[/li]]").any(|(pos, _)| {
        let rest = &list_source[pos + "[[/li]]".len()..];
        let Some(after_nl) = rest.strip_prefix('\n') else {
            return false;
        };
        after_nl
            .trim_start_matches([' ', '\t', '\r'])
            .starts_with('\n')
    });
    if !has_blank_after_li_close {
        return;
    }
    let mut index = 0usize;
    while index < elements.len() {
        if !matches!(elements[index], Element::Text(_)) {
            index += 1;
            continue;
        }
        let mut run_end = index;
        let mut combined = String::new();
        while run_end < elements.len() {
            if let Element::Text(text) = &elements[run_end] {
                combined.push_str(text);
                run_end += 1;
            } else {
                break;
            }
        }
        if combined.to_ascii_lowercase().ends_with("[[/li]]")
            && run_end < elements.len()
            && matches!(
                elements[run_end],
                Element::LineBreak | Element::LineBreaks(_)
            )
            && elements[run_end + 1..]
                .iter()
                .any(|element| !element.is_whitespace())
        {
            elements.remove(run_end);
        }
        index = run_end;
    }
}

fn restore_wikidot_pipe_table_swallowed_literal_li_tail<'t>(
    items: &mut [ListItem<'t>],
    list_source: &str,
    content_follows: bool,
) -> bool {
    let Some(ListItem::Elements {
        elements: item_elements,
        ..
    }) = items.last_mut()
    else {
        return false;
    };
    if !matches!(
        item_elements.last(),
        Some(Element::Table(table)) if table.table_type == TableType::Simple
    ) {
        return false;
    }
    let lower = list_source.to_ascii_lowercase();
    let Some(close_pos) = lower.rfind("[[/li]]") else {
        return false;
    };
    let before_close = list_source[..close_pos].trim_end_matches([' ', '\t', '\r', '\n']);
    let last_line_before = before_close.rsplit('\n').next().unwrap_or("").trim();
    if !(last_line_before.len() >= 4
        && last_line_before.starts_with("||")
        && last_line_before.ends_with("||"))
    {
        return false;
    }
    let mut tail =
        list_source[close_pos + "[[/li]]".len()..].trim_matches([' ', '\t', '\r', '\n']);
    let tail_lower_trim = tail.to_ascii_lowercase();
    if tail_lower_trim.ends_with("[[/ol]]") || tail_lower_trim.ends_with("[[/ul]]") {
        tail = tail[..tail.len() - 7].trim_end_matches([' ', '\t', '\r', '\n']);
    }
    if tail.is_empty() {
        return false;
    }
    let tail_lower = tail.to_ascii_lowercase();
    let Some(after_li) = tail_lower.strip_prefix("[[li") else {
        return false;
    };
    let Some(&next_byte) = after_li.as_bytes().first() else {
        return false;
    };
    if !matches!(next_byte, b']' | b'_' | b' ' | b'\t') {
        return false;
    }
    let is_scored_li = next_byte == b'_';
    if !is_scored_li && tail_lower.contains("[[/li]]") {
        return false;
    }
    let mut tail_elements = Vec::new();
    for (line_idx, line) in tail.split('\n').enumerate() {
        if line_idx > 0 {
            tail_elements.push(Element::LineBreak);
        }
        let cleaned = line.trim_end_matches([' ', '\t', '\r']);
        if !cleaned.is_empty() {
            tail_elements.push(Element::Text(Cow::Owned(cleaned.to_owned())));
        }
    }
    if tail_elements.is_empty() {
        return false;
    }
    if content_follows {
        item_elements.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            tail_elements,
            AttributeMap::new(),
        )));
    } else {
        item_elements.extend(tail_elements);
    }
    true
}

fn trim_wikidot_trailing_spaces_before_nested_explicit_list(
    elements: &mut Vec<Element<'_>>,
) {
    let mut index = 0usize;
    while index < elements.len() {
        if matches!(
            elements[index],
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            let mut probe = index;
            let mut precedes_quote_marker = false;
            while probe > 0 {
                let Some(Element::Text(text)) = elements.get(probe - 1) else {
                    break;
                };
                let trimmed = text.trim_end_matches([' ', '\t']);
                if trimmed.is_empty() {
                    probe -= 1;
                } else {
                    precedes_quote_marker = trimmed.ends_with('>');
                    break;
                }
            }
            if !precedes_quote_marker {
                while index > 0 {
                    let Some(Element::Text(text)) = elements.get_mut(index - 1) else {
                        break;
                    };
                    let trimmed = text.trim_end_matches([' ', '\t']);
                    if trimmed.is_empty() {
                        elements.remove(index - 1);
                        index -= 1;
                    } else {
                        if trimmed.len() != text.len() {
                            *text = Cow::Owned(trimmed.to_string());
                        }
                        break;
                    }
                }
            }
        }
        index += 1;
    }
}

fn wikidot_nested_list_has_surplus_li_close(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    let mut list_depth = 0usize;
    let mut inner_li_opens = 0usize;
    let mut inner_li_closes = 0usize;
    while pos + 4 < bytes.len() {
        if bytes[pos] == b'['
            && bytes[pos + 1] == b'['
            && let Some(rel_end) = source[pos + 2..].find("]]")
        {
            let inner = &source[pos + 2..pos + 2 + rel_end];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let raw = word.trim_start_matches('/');
            let base = raw.strip_suffix('_').unwrap_or(raw);
            let is_scored = raw.ends_with('_');
            if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
                if closing {
                    if list_depth == 1 {
                        if inner_li_closes > inner_li_opens {
                            return true;
                        }
                        inner_li_opens = 0;
                        inner_li_closes = 0;
                    }
                    list_depth = list_depth.saturating_sub(1);
                } else {
                    list_depth += 1;
                }
            } else if list_depth == 1 && base.eq_ignore_ascii_case("li") {
                if closing && !is_scored {
                    inner_li_closes += 1;
                } else if !closing && !is_scored {
                    inner_li_opens += 1;
                }
            }
            pos += 2 + rel_end + 2;
            continue;
        }
        pos += 1;
    }
    inner_li_closes > inner_li_opens
}

fn reconcile_wikidot_nested_scored_literal_li_close<'t>(
    elements: &mut Vec<Element<'t>>,
    closed_by_li: bool,
    source: &str,
    enclosing_scored: bool,
) {
    let surplus_close = wikidot_nested_list_has_surplus_li_close(source);
    let mut stripped_surplus = false;
    for element in elements.iter_mut() {
        if let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        {
            for item in items.iter_mut() {
                if let ListItem::Elements {
                    elements: item_elements,
                    ..
                } = item
                {
                    if has_literal_li_close_text(item_elements) {
                        if enclosing_scored && surplus_close {
                            strip_wikidot_blank_breaks_in_literal_li_prefix(
                                source,
                                item_elements,
                            );
                        }
                        if strip_first_literal_li_close(item_elements) {
                            if surplus_close {
                                stripped_surplus = true;
                            }
                            break;
                        }
                    } else if !surplus_close {
                        let mut stripped_in_para = false;
                        for child in item_elements.iter_mut() {
                            if let Element::Container(container) = child
                                && container.ctype() == ContainerType::Paragraph
                                && has_literal_li_close_text(container.elements())
                                && strip_first_literal_li_close(container.elements_mut())
                            {
                                stripped_in_para = true;
                                break;
                            }
                        }
                        if stripped_in_para {
                            break;
                        }
                    }
                }
            }
        }
    }
    if stripped_surplus && closed_by_li {
        if let Some(Element::Container(container)) = elements.last_mut()
            && container.ctype() == ContainerType::Blockquote
        {
            container
                .elements_mut()
                .push(Element::Text(Cow::Borrowed("[[/li]]")));
        } else {
            elements.push(Element::Text(Cow::Borrowed("[[/li]]")));
        }
    }
}

fn wikidot_nested_list_body_has_blank_li(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("[[li") {
        let open = pos + rel + 4;
        let next = lower.as_bytes().get(open).copied();
        if !matches!(next, Some(b']' | b' ' | b'\t' | b'\n' | b'\r')) {
            pos = open;
            continue;
        }
        let Some(head_end_rel) = lower[open..].find("]]") else {
            break;
        };
        let content_start = open + head_end_rel + 2;
        let Some(close_rel) = lower[content_start..].find("[[/li]]") else {
            break;
        };
        let li_body = &body[content_start..content_start + close_rel];
        let mut prev_blank = false;
        let mut seen_non_blank = false;
        for line in li_body.split('\n') {
            if line.trim_matches([' ', '\t', '\r']).is_empty() {
                if seen_non_blank {
                    prev_blank = true;
                }
            } else {
                if prev_blank {
                    return true;
                }
                seen_non_blank = true;
            }
        }
        pos = content_start + close_rel + 7;
    }
    false
}

#[inline(never)]
fn wikidot_top_level_li_leading_nl_flags(source: &str) -> Vec<bool> {
    let bytes = source.as_bytes();
    let mut flags = Vec::new();
    let mut list_depth = 0usize;
    let mut pos = 0usize;
    while let Some(rel) = source[pos..].find("[[") {
        let open = pos + rel;
        if open + 4 >= bytes.len() {
            break;
        }
        let mut cursor = open + 2;
        let is_close = bytes.get(cursor) == Some(&b'/');
        if is_close {
            cursor += 1;
        }
        let name_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        {
            cursor += 1;
        }
        let raw_name = &source[name_start..cursor];
        let base = raw_name.strip_suffix('_').unwrap_or(raw_name);
        let Some(close_rel) = source[cursor..].find("]]") else {
            break;
        };
        let tag_end = cursor + close_rel + 2;
        if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
            if is_close {
                list_depth = list_depth.saturating_sub(1);
            } else {
                list_depth += 1;
            }
        } else if !is_close && list_depth == 0 && base.eq_ignore_ascii_case("li") {
            let after_tag = source[tag_end..].trim_start_matches([' ', '\t']);
            flags.push(after_tag.starts_with('\n') || after_tag.starts_with("\r\n"));
        }
        pos = tag_end;
    }
    flags
}

#[inline(never)]
fn wikidot_after_scored_close_is_divalign_or_blank_list(after: &str) -> bool {
    let trimmed = after.trim_start_matches([' ', '\t']);
    let Some(after_first_nl) = trimmed
        .strip_prefix("\r\n")
        .or_else(|| trimmed.strip_prefix('\n'))
    else {
        return false;
    };
    let line = after_first_nl.trim_start_matches([' ', '\t']);
    if line.starts_with("[[=]]")
        || line.starts_with("[[>]]")
        || line.starts_with("[[<]]")
        || line.starts_with("[[==]]")
    {
        return true;
    }
    let Some(after_blank) = line
        .strip_prefix("\r\n")
        .or_else(|| line.strip_prefix('\n'))
    else {
        return false;
    };
    let next = after_blank.trim_start_matches([' ', '\t', '\r', '\n']);
    let prefix = next.get(..4).unwrap_or("");
    prefix.eq_ignore_ascii_case("[[ul") || prefix.eq_ignore_ascii_case("[[ol")
}

#[inline(never)]
fn wikidot_li_has_simple_table_before_last_para(elements: &[Element<'_>]) -> bool {
    let Some(Element::Container(last)) = elements.last() else {
        return false;
    };
    if last.ctype() != ContainerType::Paragraph {
        return false;
    }
    elements[..elements.len() - 1].iter().any(|el| {
        matches!(
            el,
            Element::Table(table) if table.table_type == TableType::Simple
        )
    })
}

fn wikidot_top_level_nested_list_scored_flags(source: &str) -> Vec<(bool, bool)> {
    let bytes = source.as_bytes();
    let mut flags: Vec<(bool, bool)> = Vec::new();
    let mut depth = 0usize;
    let mut top_open_start: Option<usize> = None;
    let mut pos = 0usize;
    while let Some(rel) = source[pos..].find("[[") {
        let open = pos + rel;
        if open + 4 >= bytes.len() {
            break;
        }
        let mut cursor = open + 2;
        let is_close = bytes.get(cursor) == Some(&b'/');
        if is_close {
            cursor += 1;
        }
        let name_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        {
            cursor += 1;
        }
        let raw_name = &source[name_start..cursor];
        let (base, scored) = match raw_name.strip_suffix('_') {
            Some(stripped) => (stripped, true),
            None => (raw_name, false),
        };
        let boundary_ok = bytes
            .get(cursor)
            .is_some_and(|byte| matches!(byte, b']' | b' ' | b'\t' | b'\n' | b'\r'));
        if boundary_ok
            && (base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol"))
        {
            if is_close {
                if depth == 1
                    && let Some(start) = top_open_start.take()
                    && let Some(last) = flags.last_mut()
                {
                    last.1 = wikidot_nested_list_body_has_blank_li(&source[start..open]);
                }
                depth = depth.saturating_sub(1);
            } else {
                if depth == 0 {
                    flags.push((scored, false));
                    top_open_start = Some(cursor);
                }
                depth += 1;
            }
            pos = cursor;
        } else {
            pos = open + 1;
        }
    }
    flags
}

fn wikidot_closer_on_native_list_item_line(
    source: &str,
    list_end: usize,
    element: &Element<'_>,
) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    let ends_with_native_sublist = match items.last() {
        Some(ListItem::Elements { elements, .. }) => matches!(
            elements.last(),
            Some(Element::List {
                wikidot_explicit_block: false,
                ..
            })
        ),
        _ => false,
    };
    if !ends_with_native_sublist {
        return false;
    }
    let to = list_end.min(source.len());
    let line_start = source[..to].rfind('\n').map_or(0, |index| index + 1);
    let trimmed = source[line_start..to].trim_start_matches([' ', '\t', '>', '\r']);
    matches!(trimmed.as_bytes().first(), Some(b'*' | b'#'))
        && matches!(trimmed.as_bytes().get(1), Some(b' ' | b'\t'))
}

fn trim_trailing_horizontal_ws(elements: &mut Vec<Element<'_>>) {
    while let Some(last) = elements.last_mut() {
        match last {
            Element::Text(text) => {
                let trimmed = text.trim_end_matches([' ', '\t']);
                if trimmed.is_empty() {
                    elements.pop();
                } else {
                    if trimmed.len() != text.len() {
                        *text = Cow::Owned(trimmed.to_owned());
                    }
                    break;
                }
            }
            _ => break,
        }
    }
}

fn wikidot_wrap_scored_blank_runs<'t>(source: &str, pending: &mut Vec<Element<'t>>) {
    if !pending.iter().all(Element::paragraph_safe) {
        return;
    }
    let mut runs: Vec<Vec<Element<'t>>> = Vec::new();
    let mut current: Vec<Element<'t>> = Vec::new();
    for element in std::mem::take(pending) {
        if !current.is_empty()
            && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            && element_source_offset(source, &element)
                .is_some_and(|start| wikidot_blank_line_before(source, start))
        {
            while current.last().is_some_and(|el| {
                matches!(el, Element::LineBreak | Element::LineBreaks(_))
            }) {
                current.pop();
            }
            if !current.is_empty() {
                runs.push(std::mem::take(&mut current));
            }
        }
        current.push(element);
    }
    if !current.is_empty() {
        runs.push(current);
    }
    if runs.len() <= 1 {
        *pending = runs.into_iter().flatten().collect();
        return;
    }
    let mut combined = Vec::new();
    for (index, mut run) in runs.into_iter().enumerate() {
        if index == 0 {
            trim_trailing_horizontal_ws(&mut run);
            wikidot_push_bare_mid_run(&mut combined, &mut run);
        } else {
            push_wikidot_mid_list_paragraph(&mut combined, &mut run);
        }
    }
    *pending = combined;
}

fn wikidot_after_scored_close_has_trailing_prose(after: &str) -> bool {
    wikidot_after_scored_close_has_trailing_prose_inner(after)
}

fn wikidot_after_scored_close_has_blank_line_prose(after: &str) -> bool {
    if !wikidot_has_blank_line_then_content(after) {
        return false;
    }
    let rest = after.trim_start_matches([' ', '\t']);
    let Some(rest) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    let mut offset = 0usize;
    for line in rest.split('\n') {
        let line_end = offset + line.len();
        let after_line = rest.get(line_end..).unwrap_or("");
        offset = line_end + 1;
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if !trimmed.is_empty() {
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("[[table]")
                || lower.starts_with("[[table ")
                || lower.starts_with("[[blockquote]")
                || lower.starts_with("[[blockquote ")
            {
                return true;
            }
            if (lower.starts_with("[[ul]")
                || lower.starts_with("[[ul_")
                || lower.starts_with("[[ol]")
                || lower.starts_with("[[ol_"))
                && (after_line.contains("\n\n") || after_line.contains("\r\n\r\n"))
            {
                return true;
            }
            return !trimmed.starts_with('>')
                && !trimmed.starts_with('*')
                && !trimmed.starts_with('#')
                && !trimmed.starts_with("||")
                && !trimmed.starts_with("[[")
                && !trimmed.starts_with('+')
                && !trimmed.starts_with("----")
                && (!trimmed.starts_with(':') || trimmed.contains(" : "));
        }
    }
    false
}

fn wikidot_after_scored_close_has_trailing_prose_inner(after: &str) -> bool {
    let mut rest = after;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let (had_nl, candidate) = if let Some(after_nl) = trimmed
            .strip_prefix("\r\n")
            .or_else(|| trimmed.strip_prefix('\n'))
        {
            (true, after_nl.trim_start_matches([' ', '\t']))
        } else {
            (false, trimmed)
        };
        if candidate.is_empty() || candidate.starts_with(['\r', '\n']) {
            return false;
        }
        let lower = candidate.get(..7).unwrap_or(candidate).to_ascii_lowercase();
        if lower.starts_with("[[/li]]")
            || lower.starts_with("[[/ul]]")
            || lower.starts_with("[[/ol]]")
        {
            rest = &candidate[7..];
            continue;
        }
        return had_nl && !candidate.starts_with(['[', '<']);
    }
}

fn wikidot_single_nl_followed_by_tabview<'r: 't, 't>(parser: &Parser<'r, 't>) -> bool {
    if parser.current().token != Token::LineBreak {
        return false;
    }
    let mut probe = parser.clone();
    if probe.step().is_err() {
        return false;
    }
    while probe.current().token == Token::Whitespace {
        if probe.step().is_err() {
            return false;
        }
    }
    if probe.current().token != Token::LeftBlock {
        return false;
    }
    let Ok(crate::parsing::rule::impls::block::BlockHeadName { name, in_head, .. }) =
        probe.get_block_name(false)
    else {
        return false;
    };
    let bare = name.strip_suffix('_').unwrap_or(&name);
    if !(bare.eq_ignore_ascii_case("tabview") || bare.eq_ignore_ascii_case("tabs")) {
        return false;
    }
    if in_head {
        while probe.current().token == Token::Whitespace {
            if probe.step().is_err() {
                return false;
            }
        }
        if probe.current().token != Token::RightBlock {
            return false;
        }
    }
    true
}

fn wikidot_blank_separated_from_explicit_table_or_div<'r: 't, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    let mut saw_blank = false;
    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            Token::Whitespace | Token::LineBreak => {
                if probe.step().is_err() {
                    return false;
                }
            }
            Token::ParagraphBreak => {
                saw_blank = true;
                if probe.step().is_err() {
                    return false;
                }
            }
            _ => break,
        }
    }
    if !saw_blank || probe.current().token != Token::LeftBlock {
        return false;
    }
    let Ok(crate::parsing::rule::impls::block::BlockHeadName { name, in_head, .. }) =
        probe.get_block_name(false)
    else {
        return false;
    };
    if in_head {
        while probe.current().token != Token::RightBlock {
            if probe.current().token == Token::InputEnd || probe.step().is_err() {
                return false;
            }
        }
        if probe.step().is_err() {
            return false;
        }
    }
    while probe.current().token == Token::Whitespace {
        if probe.step().is_err() {
            return false;
        }
    }
    if !matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        return false;
    }
    let head_start = probe.current().span.start;
    let lowered = probe.full_text_lowered();
    let rest = lowered.get(head_start..).unwrap_or("");
    if name.eq_ignore_ascii_case("table") {
        rest.contains("[[/table]]")
    } else if name.eq_ignore_ascii_case("div") {
        rest.contains("[[/div]]")
    } else {
        false
    }
}

fn wikidot_next_list_close(
    source: &str,
    start: usize,
    block_rule: &BlockRule,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let names: &[&str] = if block_rule.is_list_container() {
        &["ul", "ol"]
    } else {
        block_rule.accepts_names
    };
    let mut nested_depth = 0usize;
    let mut pos = start;
    while pos + 2 < bytes.len() {
        if bytes[pos] == b'[' && bytes[pos + 1] == b'[' {
            let closing = bytes.get(pos + 2) == Some(&b'/');
            let mut cursor = pos + if closing { 3 } else { 2 };
            while matches!(bytes.get(cursor), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                cursor += 1;
            }
            if closing && matches!(bytes.get(cursor), Some(b'_')) {
                cursor += 1;
            }
            let name_start = cursor;
            while matches!(bytes.get(cursor), Some(byte) if byte.is_ascii_alphanumeric())
            {
                cursor += 1;
            }
            if cursor > name_start {
                let name = &source[name_start..cursor];
                if names
                    .iter()
                    .any(|accepted| accepted.eq_ignore_ascii_case(name))
                {
                    if closing {
                        while matches!(
                            bytes.get(cursor),
                            Some(b' ' | b'\t' | b'\n' | b'\r' | b'_')
                        ) {
                            cursor += 1;
                        }
                        if source[cursor..].starts_with("]]") {
                            if nested_depth == 0 {
                                return Some(pos);
                            }
                            nested_depth -= 1;
                            pos = cursor + 2;
                            continue;
                        }
                    } else {
                        let after = &source[cursor..];
                        let after = after.strip_prefix('_').unwrap_or(after);
                        if after.starts_with("]]")
                            || after
                                .as_bytes()
                                .first()
                                .is_some_and(u8::is_ascii_whitespace)
                        {
                            nested_depth += 1;
                        }
                    }
                }
            }
        }
        pos += 1;
    }
    None
}

fn parse_list_item<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("List item block: name={name}, in_head={in_head}, score={flag_score}");
    let wikidot = parser.settings().layout.legacy();
    assert!(!flag_star, "List item block doesn't allow star flag");
    assert_block_name(&BLOCK_LI, name);
    if flag_score && wikidot {
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }

    let arguments = parser.get_head_map_wikidot(&BLOCK_LI, in_head)?;
    let mut attributes = arguments.to_attribute_map(parser.settings());
    if wikidot {
        super::super::arguments::retain_wikidot_html_attributes(&mut attributes);
        normalize_wikidot_explist_id(&mut attributes);
    }
    let body_start = parser.current().span.start;
    if wikidot && parser.wikidot_li_inside_item_body() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if wikidot && parser.wikidot_greedy_tail_eats_closers(opener_start, &["li"]) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let pending_list_scope = wikidot && parser.wikidot_pending_paired_list_close();
    if wikidot && (parser.wikidot_li_pairing_depth() > 0 || pending_list_scope) {
        if !parser.wikidot_li_head_paired(opener_start)
            && !wikidot_li_head_paired_ignoring_scored(parser, opener_start)
            && !(wikidot_enclosing_explicit_list_is_upper()
                && parser.has_body_end_block(&BLOCK_LI))
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        if wikidot_current_explicit_list_is_scored()
            && parser
                .wikidot_li_body_end_by_head(opener_start)
                .is_some_and(|li_close| {
                    wikidot_scored_li_crosses_list_close(
                        parser.full_text().inner(),
                        body_start,
                        li_close,
                    )
                })
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    } else if wikidot && !parser.has_body_end_block(&BLOCK_LI) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    // Post-yield row-tail items: once an explicit list yields at the splice,
    // the row-tail [[li]] heads after it are live-structural items whose
    // content ejects to the foster as lists (wrapper- and div-independent;
    // probes l1-plain/l2-nowrap/l4-li3 and the frozen laterli shape). They
    // assemble like list items (li segment assembly, so trailing-break
    // handling matches list membership) but return as foster content
    // instead of a ListItem, which row extract does not accept.
    let post_yield_scope = wikidot
        && parser.wikidot_li_pairing_depth() == 0
        && parser.wikidot_explicit_list_yield_tail_peek();

    if wikidot
        && (parser.wikidot_li_pairing_depth() > 0
            || post_yield_scope
            || pending_list_scope)
        && !parser.discarding_hidden_body()
    {
        parser.push_wikidot_li_collect(Some(opener_start));
        let previous_cursor = parser.quote_body_cursor();
        let installed = if previous_cursor.is_none()
            && let Some(depth) = parser.native_blockquote_depth()
        {
            parser
                .install_quote_body_cursor_at_current_line_with_literal_residuals(depth);
            true
        } else {
            false
        };
        let body = parser.get_wikidot_li_body_segments(&BLOCK_LI);
        if installed {
            parser.set_quote_body_cursor(previous_cursor);
        }
        parser.pop_wikidot_li_collect();
        let body = body?;
        let source_end = parser.current().span.start;
        let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_LI);
        let (segments, errors, _) = body.into();
        if wikidot
            && parser.in_wikidot_advanced_table_cell_body()
            && parser.wikidot_cell_div_li_opener().is_none()
            && segments.iter().any(|segment| {
                segment.iter().any(|element| {
                    matches!(
                        element,
                        Element::Partial(PartialElement::WikidotBlockClose(
                            WikidotBlockCloseKind::Div { .. }
                        ))
                    )
                })
            })
        {
            parser.record_wikidot_cell_div_li_opener(opener_start);
        }
        let source = &parser.full_text().inner()[body_start..source_end];
        let leading_space_break = parser.full_text().inner()[opener_start..source_end]
            .find("]]")
            .is_some_and(|close_offset| {
                wikidot_li_source_has_leading_space_break(
                    &parser.full_text().inner()
                        [opener_start + close_offset + 2..source_end],
                )
            });
        if wikidot && wikidot_li_body_has_inner_blank_line(source) {
            attributes.insert(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER, cow!(""));
        }
        let consumed = parser.wikidot_consumed_li_close();
        let terminated_at_cross_close = (parser.current().token == Token::LeftBlockEnd
            && parser
                .wikidot_li_cross_pair_at(parser.current().span.start)
                .is_some_and(|(_, crossed)| crossed))
            || consumed.is_some();
        // BRIEF-F7R83 (c) + BRIEF-RM83 shape 4: the post-heading wrap is
        // gated by what follows the enclosing list — see
        // `wikidot_li_wrap_enclosing` (probes muse-probe-f7r-* and
        // muse-probe-rm83-fda*).
        let enclosing_block = wikidot_li_wrap_enclosing(parser, body_start);
        // NL81 (E): take shadowed-div-region signal before assembly so the
        // region-end break can be positioned. Clear swallowed-block's
        // all-linebreaks flag state separately.
        let shadowed_div_region = !post_yield_scope
            && parser.take_wikidot_li_shadowed_div_region_at(body_start, source_end);
        // BRIEF-TB74 (ledger item 74(e)): the trailing plain run after a
        // blank line merges bare into the item flow when it sits in the
        let remainder = &parser.full_text().inner()[source_end..];
        let in_scored_list = wikidot_current_explicit_list_is_scored();
        let flat_pair_open = parser.wikidot_flat_pair_open_at(body_start);
        let doc_final_follower =
            crate::parsing::rule::impls::line_owner::wikidot_list_follower_kind(
                parser.full_text().inner(),
                body_start,
            )
            .is_some_and(|follower| {
                matches!(
                    follower,
                    crate::parsing::rule::impls::line_owner::WikidotListFollower::Quote
                )
            }) || (!in_scored_list
                && !flat_pair_open
                && wikidot_remainder_after_list_close(remainder)
                    .is_some_and(wikidot_after_scored_close_has_blank_pipe))
                || (parser.in_footnote()
                    && !flat_pair_open
                    && (wikidot_current_explicit_list_is_upper()
                        || wikidot_remainder_after_list_close(remainder)
                            .is_some_and(wikidot_after_list_close_is_footnote_end)));
        let need_chunk_doc_final = (!enclosing_block || doc_final_follower)
            || (!flat_pair_open && !parser.wikidot_li_collect_inside_item());
        let chunk_is_doc_final = need_chunk_doc_final
            && (wikidot_li_last_run_is_doc_final(remainder, in_scored_list)
                || (parser.in_footnote() && wikidot_current_explicit_list_is_upper()));
        let last_run_is_doc_final =
            (!enclosing_block || doc_final_follower) && chunk_is_doc_final;
        // A nested item's chunk ends at its own enclosing list close:
        // content the outer item carries afterwards does not flip the run
        // (probes muse-probe-plainrun-2-a/c and -27). A flat block spanning
        // the item still forces the paragraph (probe -2-b).
        let plain_run_is_doc_final = !flat_pair_open
            && (chunk_is_doc_final || parser.wikidot_li_collect_inside_item());
        let mut elements = assemble_wikidot_li_segments(
            segments,
            source,
            LiSegmentFlags {
                in_bibliography_body: parser.in_wikidot_bibliography_body(),
                note_yielded_list_closer: parser.pending_note_list_closer()
                    || parser.wikidot_cross_list_terminated_body(),
                terminated_at_cross_close,
                in_cell: parser.in_wikidot_advanced_table_cell_body(),
                enclosing_block,
                shadowed_div_region,
                suppress_trail: parser.in_footnote()
                    || crate::parsing::rule::impls::line_owner::wikidot_list_contains_footnote_open(
                        parser.full_text().inner(),
                        body_start,
                    ),
                quoted_li_close_hoisted: parser
                    .peek_wikidot_quote_boundary_quoted_li_close(),
                leading_space_break,
                in_scored_list,
                in_footnote: parser.in_footnote(),
                in_span: parser.in_wikidot_span_body(),
                in_size: parser.in_wikidot_size_body(),
                wrap_last_inline_segment: parser.full_text().inner()
                    [opener_start..source_end]
                    .find("]]")
                    .is_some_and(|close_offset| {
                        wikidot_li_source_has_leading_newline(
                            &parser.full_text().inner()
                                [opener_start + close_offset + 2..source_end],
                        )
                    })
                    || parser.body_end_boundary_accepts("div")
                    || parser.wikidot_flat_pair_open_at(body_start)
                    || parser.body_end_boundary_accepts("note")
                    || parser.body_end_boundary_accepts("collapsible")
                    || parser.in_wikidot_advanced_table_cell_body()
                    || parser.in_wikidot_span_body()
                    || parser.in_wikidot_scored_span_body()
                    || parser.in_wikidot_size_body()
                    || (!wikidot_current_explicit_list_is_upper()
                        && wikidot_li_has_trailing_blank_line_content(
                            remainder,
                            in_scored_list,
                        ))
                    || (in_scored_list
                        && !parser.in_wikidot_span_body()
                        && (wikidot_scored_li_has_trailing_space_blank_after_list_close(
                            remainder,
                        ) || wikidot_remainder_after_list_close(remainder)
                            .is_some_and(|after_list| {
                                wikidot_after_list_is_adjacent_split_lead_explicit_list(
                                    after_list,
                                ) || wikidot_after_list_is_adjacent_blank_li_explicit_list(
                                    after_list,
                                )
                            }))),
                wrap_last_strict: parser.body_end_boundary_accepts("div")
                    || parser.wikidot_flat_pair_open_at(body_start)
                    || parser.body_end_boundary_accepts("note")
                    || parser.body_end_boundary_accepts("collapsible")
                    || parser.in_wikidot_advanced_table_cell_body()
                    || parser.in_wikidot_span_body()
                    || parser.in_wikidot_scored_span_body()
                    || parser.in_wikidot_size_body()
                    || (!wikidot_current_explicit_list_is_upper()
                        && wikidot_li_has_trailing_blank_line_content(
                            remainder,
                            in_scored_list,
                        )),
                preserve_trailing_space_before_loose_line: !terminated_at_cross_close
                    && !fused_close
                    && parser.native_blockquote_depth().is_none()
                    && wikidot_li_followed_by_inline_loose_line(remainder),
                has_preceding_content: wikidot_list_has_preceding_content(
                    parser.full_text().inner(),
                    opener_start,
                ),
            },
            DocFinalSignals {
                literal: last_run_is_doc_final,
                plain: plain_run_is_doc_final,
            },
        );
        strip_wikidot_break_before_scored_nested_list(&mut elements, source);
        trim_wikidot_trailing_spaces_before_nested_explicit_list(&mut elements);
        if wikidot
            && parser.in_wikidot_literal_alias_body()
            && !parser.in_wikidot_scored_span_body()
        {
            let wrap_last_blank_run = in_scored_list
                && !terminated_at_cross_close
                && wikidot_has_blank_line_then_content(remainder)
                && wikidot_remainder_starts_with_loose_li_tail(remainder);
            collapse_wikidot_scored_div_li_blank_breaks(
                &mut elements,
                source,
                wrap_last_blank_run,
            );
        }
        if wikidot {
            restore_wikidot_li_underscore_break_before_heading(&mut elements, source);
        }
        reconcile_wikidot_nested_scored_literal_li_close(
            &mut elements,
            !terminated_at_cross_close,
            source,
            wikidot_current_explicit_list_is_scored(),
        );
        // NL81 (E, all-linebreaks-body): no content survived inside the
        // shadowed region — the region-end break goes before any content
        // that followed the region (or keeps the item alive when empty).
        // Only prepend when the li does not already start with a formed
        // block (a swallowed div nested inside other structures must not
        // inject a break at the outer li's start).
        if !post_yield_scope
            && parser.take_wikidot_li_swallowed_block_at(body_start, source_end)
        {
            let starts_with_formed_block = elements.first().is_some_and(|element| {
                matches!(
                    element,
                    Element::Container(_)
                        | Element::Collapsible { .. }
                        | Element::Code { .. }
                        | Element::Table(_)
                        | Element::Module(_)
                        | Element::HorizontalRule
                        | Element::ContentSeparator
                        | Element::Math { .. }
                        | Element::TabView(_)
                        | Element::List { .. }
                        | Element::Html { .. }
                        | Element::Iframe { .. }
                        | Element::Include { .. }
                        | Element::BibliographyBlock { .. }
                        | Element::Partial(PartialElement::WikidotBlockOpen(_))
                        | Element::Partial(PartialElement::WikidotFoster(_))
                )
            });
            if elements.is_empty() {
                elements.push(Element::LineBreak);
            } else if !starts_with_formed_block {
                elements.insert(0, Element::LineBreak);
            }
        }
        if consumed.is_some() {
            parser.clear_wikidot_consumed_li_close();
        }
        if parser.wikidot_li_closed_at_shallower_quote_line()
            && matches!(elements.last(), Some(Element::LineBreak))
        {
            elements.pop();
        }
        if fused_close {
            elements.push(text!("]"));
        }
        if post_yield_scope {
            let element = Element::Partial(PartialElement::WikidotFoster(elements));
            return success_elements_with_paragraph_safety(false, element, errors);
        }
        if elements.iter().any(|element| {
            matches!(element, Element::Partial(PartialElement::ListItem(_)))
        }) {
            let (flattened_scored, _flattened_blank_before, flattened_blank_after) =
                WIKIDOT_FLATTENED_UPPER_META.replace((false, false, false));
            let drop_lead_break = in_scored_list || flattened_scored;
            let mut result = Vec::new();
            let mut current = Vec::new();
            let mut first_attrs = Some(attributes);
            for element in elements {
                if matches!(element, Element::Partial(PartialElement::ListItem(_))) {
                    if drop_lead_break
                        && matches!(current.last(), Some(Element::LineBreak))
                    {
                        current.pop();
                    }
                    if !current.is_empty() || first_attrs.is_some() {
                        result.push(Element::Partial(PartialElement::ListItem(
                            ListItem::Elements {
                                elements: std::mem::take(&mut current),
                                attributes: first_attrs.take().unwrap_or_default(),
                            },
                        )));
                    }
                    result.push(element);
                } else {
                    current.push(element);
                }
            }
            if !current.is_empty()
                && !(in_scored_list
                    && current.iter().all(|el| {
                        matches!(el, Element::LineBreak | Element::LineBreaks(_))
                            || el.is_whitespace()
                    }))
            {
                if let Some(Element::Partial(PartialElement::ListItem(
                    ListItem::Elements {
                        elements: last_item_elements,
                        ..
                    },
                ))) = result.last_mut()
                {
                    while matches!(
                        current.first(),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    ) {
                        current.remove(0);
                    }
                    if !flattened_scored && flattened_blank_after {
                        last_item_elements.push(Element::LineBreak);
                    }
                    last_item_elements.append(&mut current);
                } else {
                    result.push(Element::Partial(PartialElement::ListItem(
                        ListItem::Elements {
                            elements: current,
                            attributes: first_attrs.take().unwrap_or_default(),
                        },
                    )));
                }
            }
            return success_elements_with_paragraph_safety(
                false,
                Elements::Multiple(result),
                errors,
            );
        }
        // Item 65(c): an unowned lost-owner list formation dissolved its
        // content into this explicit li. Unwrap the dissolved run list so
        // its items become this li's content / split into sibling items.
        if parser.take_wikidot_li_unowned_dissolve_at(body_start, source_end)
            && let Some(mut output) = unowned_dissolve_unwrap(&mut elements, &attributes)
        {
            if output.len() == 1 {
                elements = output.pop().unwrap();
            } else {
                let first = output.remove(0);
                let element =
                    Element::Partial(PartialElement::ListItem(ListItem::Elements {
                        elements: first,
                        attributes: attributes.clone(),
                    }));
                let mut result = vec![element];
                for elems in output {
                    result.push(Element::Partial(PartialElement::ListItem(
                        ListItem::Elements {
                            elements: elems,
                            attributes: AttributeMap::new(),
                        },
                    )));
                }
                return success_elements_with_paragraph_safety(
                    false,
                    Elements::Multiple(result),
                    errors,
                );
            }
        }
        if wikidot && !post_yield_scope {
            let full = parser.full_text().inner();
            let splice_from = splice_dissolved_formation_run(&mut elements, source);
            wrap_dissolved_formation_tail(
                &mut elements,
                source,
                full,
                body_start,
                splice_from,
            );
        }
        // lihoist p23: a body folding to a single native run list whose only
        // items are depth-2+ marker lines is no formation in live — the
        // lines dissolve to a paragraph when a starred list pair formation
        // closes inside the body, and to bare text otherwise.
        if elements.len() == 1
            && let Some(Element::List { items, .. }) = elements.first()
            && !items.is_empty()
            && items.iter().all(|item| {
                matches!(
                    item,
                    ListItem::Elements { elements: inner, .. }
                        if !inner.is_empty()
                            && deep_marker_head(&inner[0])
                            && inner.iter().all(|element| matches!(element, Element::Text(_) | Element::LineBreak))
                )
            })
        {
            let deep_formation =
                crate::parsing::rule::impls::line_owner::starred_list_closer_in_source(
                    source,
                );
            let [Element::List { items, .. }] = elements.as_slice() else {
                unreachable!()
            };
            let inner: Vec<Element<'t>> = items
                .iter()
                .flat_map(|item| match item {
                    ListItem::Elements { elements: inner, .. } => inner.clone(),
                    ListItem::SubList { .. } => Vec::new(),
                })
                .collect();
            if deep_formation {
                elements = vec![Element::Container(Container::new(
                    ContainerType::Paragraph,
                    inner,
                    AttributeMap::new(),
                ))];
            } else {
                elements = inner;
            }
        }
        // lihoist p23-early (LT46): an explicit-list body item that is a
        // depth-2+ marker line (a `(none)`-styled literal item starting at
        // the deep line) escapes the single-list body into paragraph
        // segments in live: the deep line becomes its own paragraph, the
        // remaining item lines reassemble into native lists, dissolving
        // single-list wrappers (the run's fuse/promote semantics).
        // Starred or unstarred closers behave the same (p23-early/e3/e4
        // probes); the rule keys on the literal item, not the closer.
        let mixed_deep = elements.len() == 1
            && matches!(elements.first(), Some(Element::List { ltype: ListType::Bullet, items, .. })
            if items.iter().any(|item| {
                matches!(item, ListItem::Elements { attributes, elements }
                    if attributes.get().get("style").is_some_and(|style| style == "list-style: none")
                        && elements.first().is_some_and(deep_marker_head))
            }));
        if mixed_deep {
            let single = elements
                .first()
                .cloned()
                .expect("checked single element above");
            if let Some(segments) = split_mixed_deep_marker_list(single) {
                elements = segments;
            }
        }
        // Live ends a run formation inside an explicit [[li]] body at the
        // completing pair's closer: run items after the closer escape to
        // the enclosing list as its items instead of re-forming a second
        // list inside this item (lihoist p12/p15/d6-24.3). When the
        // assembled body is exactly [formation list, native tail list],
        // split the tail list's items out as sibling items. The escape
        // requires a recorded explicit-list end inside this body (the
        // completing pair's closer); without one the tail list is a
        // re-typed continuation of the run (e.g. `* a` then `# b`) and live
        // keeps both lists nested inside the item.
        let core_end = elements
            .iter()
            .rposition(|element| !element.is_whitespace())
            .map_or(0, |index| index + 1);
        let plain_native = |items: &Vec<ListItem<'t>>| {
            !items.is_empty()
                && items.iter().all(|item| {
                    matches!(
                        item,
                        ListItem::Elements { elements, .. }
                            if elements
                                .iter()
                                .all(|element| matches!(element, Element::Text(_)))
                    )
                })
        };
        let escaped_items: Option<Vec<ListItem<'t>>> = match &elements[..core_end] {
            [
                Element::List {
                    items: head_items,
                    wikidot_explicit_block: false,
                    ..
                },
                Element::List {
                    items: tail_items,
                    wikidot_explicit_block: false,
                    ..
                },
            ] if plain_native(head_items) && plain_native(tail_items) => {
                Some(tail_items.clone())
            }
            _ => None,
        };
        let completing_pair_in_body = !parser
            .wikidot_explicit_list_ends_between(body_start, source_end)
            .is_empty();
        let escaped_items = escaped_items.filter(|_| completing_pair_in_body);
        if let Some(tail_items) = escaped_items {
            elements.truncate(core_end - 1);
            let element =
                Element::Partial(PartialElement::ListItem(ListItem::Elements {
                    elements,
                    attributes,
                }));
            let mut output = vec![element];
            output.extend(
                tail_items
                    .into_iter()
                    .map(|item| Element::Partial(PartialElement::ListItem(item))),
            );
            return success_elements_with_paragraph_safety(
                false,
                Elements::Multiple(output),
                errors,
            );
        }
        let partial_escape: Option<(usize, Vec<ListItem<'t>>)> =
            match &elements[..core_end] {
                [
                    Element::List {
                        wikidot_explicit_block: false,
                        ..
                    },
                    Element::List {
                        items: tail_items,
                        wikidot_explicit_block: false,
                        ..
                    },
                    rest @ ..,
                ] if plain_native(tail_items)
                    && rest.iter().all(|element| {
                        element.is_whitespace()
                            || matches!(
                                element,
                                Element::Partial(PartialElement::WikidotBlockClose(_))
                            )
                    }) =>
                {
                    super::wikidot_straddle_split_at_explicit_list_end(
                        parser, tail_items, body_start, source_end,
                    )
                    .map(|split| (split, tail_items[split..].to_vec()))
                }
                _ => None,
            };
        if let Some((split, escaped_items)) = partial_escape {
            if let Some(Element::List { items, .. }) = elements.get_mut(1) {
                items.truncate(split);
            }
            let element =
                Element::Partial(PartialElement::ListItem(ListItem::Elements {
                    elements,
                    attributes,
                }));
            let mut output = vec![element];
            output.extend(
                escaped_items
                    .into_iter()
                    .map(|item| Element::Partial(PartialElement::ListItem(item))),
            );
            return success_elements_with_paragraph_safety(
                false,
                Elements::Multiple(output),
                errors,
            );
        }
        // A run formation that never fused (no complete explicit list pair)
        // leaves its lone list-closer line escaped after the run list; live
        // keeps the closer as an item of the run list instead (lihoist
        // p19). Reattach it when the escaped tail right after a plain native
        // list holds exactly one literal list closer — whether the tail was
        // paragraph-wrapped or stayed bare (item 88 G3 keeps the bare run:
        // probes muse-probe-x88f-g3-*).
        if let [
            Element::List {
                items,
                wikidot_explicit_block: false,
                ..
            },
            rest @ ..,
        ] = &elements[..]
            && !rest.is_empty()
            && rest.iter().all(|element| match element {
                Element::Text(_) | Element::LineBreak => true,
                Element::Container(container) => {
                    container.ctype() == ContainerType::Paragraph
                }
                other => other.is_whitespace(),
            })
            && items.iter().all(|item| {
                matches!(
                    item,
                    ListItem::Elements { elements, .. }
                        if !elements.is_empty()
                            && elements
                                .iter()
                                .all(|element| matches!(element, Element::Text(_)))
                )
            })
        {
            let closer_text: String = rest
                .iter()
                .flat_map(|element| match element {
                    Element::Text(text) => vec![text.as_ref()],
                    Element::Container(container) => container
                        .elements()
                        .iter()
                        .filter_map(|element| match element {
                            Element::Text(text) => Some(text.as_ref()),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                })
                .collect();
            if matches!(closer_text.as_str(), "[[/li]]" | "[[/ul]]" | "[[/ol]]") {
                elements.truncate(1);
                if let Some(Element::List { items: target, .. }) = elements.last_mut() {
                    target.push(ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: vec![Element::Text(Cow::Owned(closer_text))],
                    });
                }
            }
        }
        let list_item = ListItem::Elements {
            elements,
            attributes,
        };
        let element = if parser.accepts_partial() == AcceptsPartial::ListItem {
            Element::Partial(PartialElement::ListItem(list_item))
        } else {
            Element::List {
                ltype: ListType::Bullet,
                items: vec![list_item],
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }
        };
        return success_elements_with_paragraph_safety(false, element, errors);
    }

    let body = parser.get_body_elements(&BLOCK_LI, false)?;
    let source_end = parser.current().span.start;
    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_LI);
    let (mut elements, errors, _) = body.into();

    if flag_score {
        strip_newlines(&mut elements);
    }
    if wikidot {
        let source = &parser.full_text().inner()[body_start..source_end];
        let body = source
            .to_ascii_lowercase()
            .rfind("[[/li")
            .map(|index| &source[..index])
            .unwrap_or(source);
        if body.starts_with("\n\n") || body.ends_with("\n\n") {
            strip_newlines(&mut elements);
        } else if body.ends_with('\n')
            && !matches!(elements.last(), Some(Element::LineBreak))
            && !parser.in_wikidot_bibliography_body()
            && !trailing_wikidot_bibliography(&elements)
        {
            elements.push(Element::LineBreak);
        }
        while matches!(elements.last(), Some(Element::Text(text)) if text == " ") {
            elements.pop();
        }
        trim_wikidot_block_gaps(&mut elements);
    }

    if fused_close {
        elements.push(text!("]"));
    }

    let element = Element::Partial(PartialElement::ListItem(ListItem::Elements {
        elements,
        attributes,
    }));

    success_elements_with_paragraph_safety(false, element, errors)
}

/// Whether an explicit list item's authored body carries a blank line that
/// live's stage-1 inline pairing treats as a real paragraph break: any
/// whitespace-only line after the item's leading blanks (the list rule
/// absorbs those) and outside nested explicit lists (a blank between two
/// nested items behaves like one between top-level items: the pair forms).
/// A blank before a nested list opener, after item text, at the item end, or
/// inside a literal block body all reject the crossed pair.
fn wikidot_li_body_has_inner_blank_line(source: &str) -> bool {
    let body = source.strip_suffix('\n').unwrap_or(source);
    let lines: Vec<&str> = body.split('\n').collect();
    let mut nested_lists = 0i32;
    let mut seen_content = false;
    for (idx, line) in lines.iter().enumerate() {
        let blank = line
            .bytes()
            .all(|byte| byte == b' ' || byte == b'\t' || byte == b'\r');
        if blank {
            if seen_content && nested_lists == 0 {
                let next_non_blank = lines[idx + 1..].iter().find(|next| {
                    !next
                        .bytes()
                        .all(|byte| byte == b' ' || byte == b'\t' || byte == b'\r')
                });
                let before_math_or_code = next_non_blank.is_some_and(|next| {
                    let trimmed = next.trim_start_matches([' ', '\t']);
                    let lower = trimmed.to_ascii_lowercase();
                    lower.starts_with("[[math") || lower.starts_with("[[code")
                });
                if !before_math_or_code {
                    return true;
                }
            }
        } else {
            seen_content = true;
            nested_lists += explicit_list_depth_delta(line);
            if nested_lists < 0 {
                nested_lists = 0;
            }
        }
    }
    false
}

fn normalize_wikidot_explist_id(attributes: &mut AttributeMap<'_>) {
    if let Some(id) = attributes
        .get()
        .get("id")
        .map(|value| value.as_ref().to_owned())
        && let Some(rest) = id.strip_prefix("u-")
    {
        let trimmed = rest.trim_start();
        if trimmed.is_empty() {
            attributes.insert("id", Cow::Borrowed("u-"));
        } else if trimmed.starts_with("u-") {
            attributes.insert("id", Cow::Owned(trimmed.to_owned()));
        }
    }
}

fn wikidot_explicit_list_crossed_explicit_table(
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
    items: &[ListItem<'_>],
) -> bool {
    wikidot_explicit_list_crossed_explicit_table_impl(
        source,
        opener_start,
        list_end,
        list_type,
        items,
    )
}

fn wikidot_rest_starts_with_footnote_close(source: &str, list_end: usize) -> bool {
    let rest = source
        .get(list_end..)
        .unwrap_or("")
        .trim_start_matches([' ', '\t', '\r', '\n']);
    rest.get(..13)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/footnote]]"))
}

fn try_consume_wikidot_post_table_unclosed_list_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
) -> Option<Elements<'t>> {
    let source = parser.full_text().inner();
    let before = source
        .get(..opener_start)?
        .trim_end_matches([' ', '\t', '\r', '\n']);
    let close_table_start = before.len().checked_sub("[[/table]]".len())?;
    if !before
        .get(close_table_start..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/table]]"))
    {
        return None;
    }
    let before_lower = before.to_ascii_lowercase();
    let table_start = before_lower.rfind("[[table")?;
    let table_slice = &before_lower[table_start..];
    let mut open_list_stack: Vec<bool> = Vec::new();
    let mut open_lis = 0usize;
    let mut pos = 0usize;
    let tbytes = table_slice.as_bytes();
    while pos + 2 < tbytes.len() {
        if tbytes[pos] == b'['
            && tbytes[pos + 1] == b'['
            && let Some(rel) = table_slice[pos + 2..].find("]]")
        {
            let inner = &table_slice[pos + 2..pos + 2 + rel];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base == "ul" || base == "ol" {
                if closing {
                    open_list_stack.pop();
                } else {
                    open_list_stack.push(base == "ol");
                }
            } else if base == "li" {
                if closing {
                    open_lis = open_lis.saturating_sub(1);
                } else {
                    open_lis += 1;
                }
            }
            pos += 2 + rel + 2;
            continue;
        }
        pos += 1;
    }
    if open_list_stack.is_empty() || open_lis == 0 {
        return None;
    }
    let unclosed_is_ol = open_list_stack.last().copied().unwrap_or(false);

    let after = source.get(opener_start..)?;
    let after_lower = after.to_ascii_lowercase();
    let mut openers_after = 0usize;
    let mut closers_after = 0usize;
    let mut last_close_end = 0usize;
    let mut apos = 0usize;
    let abytes = after_lower.as_bytes();
    while apos + 2 < abytes.len() {
        if abytes[apos] == b'['
            && abytes[apos + 1] == b'['
            && let Some(rel) = after_lower[apos + 2..].find("]]")
        {
            let inner = &after_lower[apos + 2..apos + 2 + rel];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base == "ul" || base == "ol" {
                if closing {
                    closers_after += 1;
                    last_close_end = apos + 2 + rel + 2;
                } else {
                    openers_after += 1;
                }
            }
            apos += 2 + rel + 2;
            continue;
        }
        apos += 1;
    }
    if openers_after != 1 || closers_after != 1 || last_close_end == 0 {
        return None;
    }
    if !after[last_close_end..].trim().is_empty() {
        return None;
    }

    let block_text = &after[..last_close_end];
    let mut out: Vec<Element<'t>> = Vec::new();
    let mut emitted_crossed_ol_repair = false;
    for raw_line in block_text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.eq_ignore_ascii_case("[[/ol]]")
            || trimmed.eq_ignore_ascii_case("[[/ul]]")
        {
            continue;
        }
        let mut line = raw_line.trim_end_matches('\r');
        let had_li_close = line
            .len()
            .checked_sub(7)
            .and_then(|start| line.get(start..))
            .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/li]]"));
        if had_li_close {
            line = &line[..line.len() - 7];
        }
        if !line.is_empty() {
            out.push(Element::Text(Cow::Owned(line.to_owned())));
            if had_li_close && unclosed_is_ol && !emitted_crossed_ol_repair {
                emitted_crossed_ol_repair = true;
                let mut item_attrs = AttributeMap::new();
                item_attrs.insert("style", Cow::Borrowed("list-style: none"));
                out.push(Element::List {
                    ltype: ListType::Bullet,
                    items: vec![ListItem::Elements {
                        elements: vec![Element::LineBreak],
                        attributes: item_attrs,
                    }],
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: false,
                    wikidot_marker_head_spawn: false,
                    wikidot_unclosed: true,
                });
            } else {
                out.push(Element::LineBreak);
            }
        }
    }
    let target_end = opener_start + last_close_end;
    while parser.current().token != Token::InputEnd
        && parser.current().span.start < target_end
    {
        if parser.step().is_err() {
            break;
        }
    }
    Some(Elements::Multiple(out))
}

fn wikidot_explicit_list_crossed_explicit_table_impl(
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
    items: &[ListItem<'_>],
) -> bool {
    if !matches!(
        items.last(),
        Some(ListItem::Elements { elements, .. })
            if matches!(elements.last(), Some(Element::Table { .. }))
    ) {
        return false;
    }
    let Some(body) = source.get(opener_start..list_end) else {
        return false;
    };
    let body_lower = body.to_ascii_lowercase();
    let Some(table_open) = body_lower.rfind("[[table") else {
        return false;
    };
    let Some(tail_from_table) = source.get(opener_start + table_open..) else {
        return false;
    };
    let tail_lower = tail_from_table.to_ascii_lowercase();
    let Some(table_close) = tail_lower.find("[[/table]]") else {
        return false;
    };
    let close_tag = match list_type {
        ListType::Bullet => "[[/ul]]",
        ListType::Numbered => "[[/ol]]",
        ListType::Generic => return false,
    };
    let inside_table = &tail_lower[..table_close];
    if !inside_table.contains(close_tag) {
        return false;
    }
    let after_table_end =
        (opener_start + table_open + table_close + "[[/table]]".len()).min(list_end);
    let after_table = source
        .get(after_table_end..list_end)
        .unwrap_or("")
        .to_ascii_lowercase();
    !after_table.contains(close_tag)
}

fn wikidot_explicit_ul_closed_inside_blockquote(
    source: &str,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
    items: &mut [ListItem<'_>],
) -> bool {
    if list_type != ListType::Bullet {
        return false;
    }
    let Some(body) = source.get(opener_start..list_end) else {
        return false;
    };
    let Some(last_line) = body.rsplit('\n').next() else {
        return false;
    };
    let trimmed_line = last_line.trim_start();
    if !trimmed_line.starts_with('>') {
        return false;
    }
    let closer_text = trimmed_line.trim_start_matches('>').trim();
    if !closer_text.eq_ignore_ascii_case("[[/ul]]") {
        return false;
    }
    let Some(ListItem::Elements { elements, .. }) = items.last_mut() else {
        return false;
    };
    let Some(Element::Container(container)) = elements.last_mut() else {
        return false;
    };
    if container.ctype() != ContainerType::Blockquote {
        return false;
    }
    if !matches!(
        container.elements().last(),
        Some(Element::List {
            ltype: ListType::Bullet,
            ..
        })
    ) {
        return false;
    }
    container.elements_mut().push(Element::LineBreak);
    true
}

fn explicit_list_depth_delta(line: &str) -> i32 {
    let lowered = line.to_ascii_lowercase();
    let mut delta = 0i32;
    let mut index = 0usize;
    while let Some(offset) = lowered[index..].find("[[") {
        let start = index + offset;
        let rest = &lowered[start..];
        let closer = rest.starts_with("[[/");
        if closer {
            if rest.starts_with("[[/ul]]") || rest.starts_with("[[/ol]]") {
                delta -= 1;
                index = start + 7;
                continue;
            }
        } else if rest.starts_with("[[ul]]") || rest.starts_with("[[ol]]") {
            delta += 1;
            index = start + 6;
            continue;
        }
        index = start + 2;
    }
    delta
}

fn wikidot_li_closer_line_is_quote_prefix(body: &str) -> bool {
    let tail = body.trim_end_matches([' ', '\t']);
    if tail.ends_with('\n') {
        return false;
    }
    let Some(newline) = tail.rfind('\n') else {
        return false;
    };
    let after = &tail[newline + 1..];
    !after.is_empty() && after.bytes().all(|byte| byte == b'>')
}

fn wikidot_li_break_saves_vanishing_item(elements: &[Element<'_>]) -> bool {
    !elements.is_empty()
        && elements.iter().all(|element| match element {
            Element::Container(container) => {
                container.ctype() == ContainerType::Div
                    && container.attributes().get().is_empty()
                    && container.elements().is_empty()
            }
            other => other.is_whitespace(),
        })
}

fn wikidot_li_segment_is_blank(segment: &[Element]) -> bool {
    segment.iter().all(Element::is_whitespace)
}

fn segment_is_inline_content(segment: &[Element]) -> bool {
    !segment.is_empty() && segment.iter().all(Element::paragraph_safe)
}

fn segment_has_block_marker(segment: &[Element]) -> bool {
    segment
        .iter()
        .any(|element| matches!(element, Element::Text(text) if text.contains("[[")))
}

/// Whether an explicit `[[li]]` body segment opens with a literal inner
/// `[[li...]]` marker. In PHP `ExplicitListParser`, an inner `[[li]]` while
/// already inside an open item strips one trailing newline from the preceding
/// chunk and stays literal, turning a blank-line gap into `<br />\n` rather
/// than a new `<p>` paragraph.
fn wikidot_source_has_blank_line(slice: &str) -> bool {
    let mut saw_nl = false;
    for line in slice.split('\n') {
        if saw_nl && line.trim_matches([' ', '\t', '\r']).is_empty() {
            return true;
        }
        saw_nl = true;
    }
    false
}

fn wikidot_has_midline_prose_lead(source: &str, opener_start: usize) -> bool {
    if opener_start == 0 || opener_start > source.len() {
        return false;
    }
    if !matches!(source.as_bytes()[opener_start - 1], b' ' | b'\t') {
        return false;
    }
    wikidot_has_inline_prefix_on_line(source, opener_start)
}

fn wikidot_has_inline_prefix_on_line(source: &str, opener_start: usize) -> bool {
    if opener_start == 0 || opener_start > source.len() {
        return false;
    }
    let line_start = source[..opener_start]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let lead = source[line_start..opener_start].trim();
    if lead.is_empty() {
        return false;
    }
    !matches!(
        lead.as_bytes()[0],
        b'>' | b'*' | b'#' | b'+' | b'|' | b':' | b'='
    )
}

fn wikidot_list_opener_has_trailing_space(source: &str, opener_start: usize) -> bool {
    let Some(rest) = source.get(opener_start..) else {
        return false;
    };
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let line = rest[..line_end]
        .strip_suffix('\r')
        .unwrap_or(&rest[..line_end]);
    let Some(close_idx) = line.find("]]") else {
        return false;
    };
    let after = &line[close_idx + 2..];
    !after.is_empty() && after.bytes().all(|b| b == b' ' || b == b'\t')
}

fn restore_wikidot_scored_list_literal_pipe_breaks(
    source: &str,
    elements: &mut Vec<Element<'_>>,
) {
    let original = std::mem::take(elements);
    for element in original {
        if matches!(element, Element::LineBreak)
            && matches!(elements.last(), Some(Element::Table(_)))
        {
            continue;
        }
        let needs_break = !elements.is_empty()
            && !matches!(
                elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
            && matches!(&element, Element::Text(text) if text.starts_with("||"))
            && element_source_offset(source, &element).is_some_and(|offset| {
                offset > 0
                    && source.as_bytes()[offset - 1] == b'\n'
                    && !wikidot_blank_line_before(source, offset)
            });
        if needs_break {
            elements.push(Element::LineBreak);
        }
        elements.push(element);
    }
}

fn strip_wikidot_blank_breaks_in_literal_li_prefix(
    source: &str,
    elements: &mut Vec<Element<'_>>,
) {
    // Preserve blank-line breaks for multi-`[[li_]]` prefixes handled by
    // `wrap_wikidot_malformed_scored_items`.
    let mut standalone_li_score_lines = 0usize;
    let mut current_line = String::new();
    for element in elements.iter() {
        match element {
            Element::LineBreak | Element::LineBreaks(_) => {
                if current_line == "[[li_]]" {
                    standalone_li_score_lines += 1;
                }
                current_line.clear();
            }
            Element::Text(text) => current_line.push_str(text),
            _ => current_line.push('x'),
        }
    }
    if current_line == "[[li_]]" {
        standalone_li_score_lines += 1;
    }
    if standalone_li_score_lines >= 2 {
        return;
    }
    let original = std::mem::take(elements);
    let mut cluster: Vec<Element<'_>> = Vec::new();
    for element in original {
        if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
            cluster.push(element);
            continue;
        }
        if !cluster.is_empty() {
            let blank = element_source_offset(source, &element)
                .is_some_and(|start| wikidot_blank_line_before(source, start));
            if !blank {
                elements.append(&mut cluster);
            } else {
                cluster.clear();
            }
        }
        elements.push(element);
    }
    elements.append(&mut cluster);
}

fn wikidot_li_head_paired_ignoring_scored<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool
where
    'r: 't,
{
    if !parser.has_body_end_block(&BLOCK_LI) {
        return false;
    }
    let source = parser.full_text().inner();
    let bytes = source.as_bytes();
    // Locate the enclosing explicit list opener (`[[ul...]]` / `[[ol...]]`).
    let mut scan = 0usize;
    let mut list_stack: Vec<usize> = Vec::new();
    let mut saw_scored_li = false;
    while scan < opener_start {
        if bytes.get(scan..scan + 2) == Some(b"[[".as_slice())
            && let Some(rel_end) = source[scan + 2..].find("]]")
        {
            let inner = &source[scan + 2..scan + 2 + rel_end];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let raw_name = word.trim_start_matches('/');
            let base = raw_name.trim_end_matches('_');
            let is_scored = raw_name.ends_with('_');
            if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
                if closing {
                    list_stack.pop();
                } else {
                    list_stack.push(scan + 2 + rel_end + 2);
                }
            } else if !closing
                && is_scored
                && base.eq_ignore_ascii_case("li")
                && !list_stack.is_empty()
            {
                saw_scored_li = true;
            }
            scan += 2 + rel_end + 2;
            continue;
        }
        scan += 1;
    }
    let Some(body_start) = list_stack.pop() else {
        return false;
    };
    let mut depth = 0usize;
    let mut queue = std::collections::VecDeque::new();
    let mut pos = body_start;
    while pos < bytes.len() {
        if bytes.get(pos..pos + 2) == Some(b"[[".as_slice())
            && let Some(rel_end) = source[pos + 2..].find("]]")
        {
            let inner = &source[pos + 2..pos + 2 + rel_end];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let raw_name = word.trim_start_matches('/');
            let base = raw_name.trim_end_matches('_');
            let is_scored = raw_name.ends_with('_');
            if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
                if closing {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                } else {
                    depth += 1;
                }
            } else if depth == 0 && base.eq_ignore_ascii_case("li") {
                if closing {
                    if let Some(head) = queue.pop_front()
                        && head == opener_start
                    {
                        return saw_scored_li;
                    }
                } else if is_scored {
                    saw_scored_li = true;
                } else {
                    queue.push_back(pos);
                }
            }
            pos += 2 + rel_end + 2;
            continue;
        }
        pos += 1;
    }
    false
}

fn segment_starts_with_literal_li(segment: &[Element]) -> bool {
    let mut prefix = String::new();
    for element in segment {
        match element {
            Element::Text(text) => {
                prefix.push_str(text);
                if prefix.len() >= 5 {
                    break;
                }
            }
            _ => break,
        }
    }
    let lowered = prefix.to_ascii_lowercase();
    let Some(rest) = lowered.strip_prefix("[[li") else {
        return false;
    };
    rest.as_bytes()
        .first()
        .is_some_and(|byte| matches!(byte, b']' | b' ' | b'\t' | b'_'))
}

fn post_list_run_has_content(run: &[Element]) -> bool {
    run.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Delayed(delayed) if delayed.is_suppression_seam() => false,
        Element::Text(text) => !text.trim().is_empty(),
        Element::Partial(_) => false,
        _ => true,
    })
}

#[derive(Clone, Copy)]
struct DocFinalSignals {
    literal: bool,
    plain: bool,
}

fn deep_marker_head(element: &Element) -> bool {
    matches!(element, Element::Text(text) if text.starts_with("**") || text.starts_with("##"))
}

fn splice_dissolved_formation_run<'t>(
    elements: &mut Vec<Element<'t>>,
    body_source: &str,
) -> Option<usize> {
    use crate::parsing::rule::impls::line_owner::{
        deep_formation_in_source, starred_list_closer_in_source, strict_item_marker_line,
    };
    if starred_list_closer_in_source(body_source)
        || !deep_formation_in_source(body_source)
        || strict_item_marker_line(body_source)
    {
        return None;
    }
    let mut splice_from = None;
    loop {
        let Some(Element::List {
            items,
            wikidot_explicit_block: false,
            ..
        }) = elements.last()
        else {
            return splice_from;
        };
        if items.is_empty() {
            return splice_from;
        }
        let spliceable = items.iter().all(|item| {
            matches!(item, ListItem::Elements { elements: inner, .. }
            if !inner.is_empty()
                && inner.iter().all(|element| matches!(
                    element,
                    Element::Text(_) | Element::LineBreak
                )))
        });
        if !spliceable {
            return splice_from;
        }
        if splice_from.is_none() {
            splice_from = Some(elements.len() - 1);
        }
        let Some(Element::List { items, .. }) = elements.pop() else {
            return splice_from;
        };
        for item in items {
            if let ListItem::Elements {
                elements: inner, ..
            } = item
            {
                elements.extend(inner);
            }
        }
    }
}

fn wrap_dissolved_formation_tail<'t>(
    elements: &mut Vec<Element<'t>>,
    body_source: &str,
    full_source: &str,
    body_start: usize,
    splice_from: Option<usize>,
) {
    use crate::parsing::rule::impls::line_owner::{
        deep_formation_in_source, wikidot_anchor_follower_kind,
    };
    if !deep_formation_in_source(body_source) {
        return;
    }
    let safe_from = elements
        .iter()
        .rposition(|element| !element.paragraph_safe())
        .map_or(0, |index| index + 1);
    let wrap_from = splice_from.map_or(safe_from, |index| index.max(safe_from));
    let run = &elements[wrap_from..];
    if run.is_empty() || run.iter().all(Element::is_whitespace) {
        return;
    }
    if !run.iter().all(Element::paragraph_safe) {
        return;
    }
    let follower_wraps = wikidot_anchor_follower_kind(full_source, body_start)
        .is_some_and(|follower| follower.wraps());
    if !follower_wraps {
        return;
    }
    let tail: Vec<Element<'t>> = elements.split_off(wrap_from);
    elements.push(Element::Container(Container::new(
        ContainerType::Paragraph,
        tail,
        AttributeMap::new(),
    )));
}

/// lihoist p23-early (LT46): splits one list whose items mix deep-marker
/// literal lines with other item lines into li-body segments: each deep
/// line becomes its own paragraph, the remaining items regroup into
/// native lists (run fuse/promote semantics, so single-list wrappers
/// dissolve). Returns None (keep the body as-is) for line interiors the
/// saved-page probes did not cover, e.g. text after a nested list or a
/// non-inline block inside a deep line's item.
fn split_mixed_deep_marker_list<'t>(list: Element<'t>) -> Option<Vec<Element<'t>>> {
    let Element::List {
        ltype,
        items,
        attributes,
        ..
    } = list
    else {
        unreachable!("checked bullet list above")
    };
    let mut segments: Vec<Element<'t>> = Vec::new();
    let mut group: Vec<ListItem<'t>> = Vec::new();
    let flush_group = |group: &mut Vec<ListItem<'t>>, segments: &mut Vec<Element<'t>>| {
        if !group.is_empty() {
            segments.push(Element::List {
                ltype,
                items: std::mem::take(group),
                attributes: attributes.clone(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            });
        }
    };
    for item in items {
        let is_deep = matches!(&item, ListItem::Elements { attributes, elements }
            if attributes.get().get("style").is_some_and(|style| style == "list-style: none")
                && elements.first().is_some_and(deep_marker_head));
        if !is_deep {
            group.extend(crate::parsing::rule::impls::list::fuse_wikidot_run_item(
                item,
            ));
            continue;
        }
        let ListItem::Elements { elements, .. } = item else {
            unreachable!("checked deep item above")
        };
        let mut paragraph: Vec<Element<'t>> = Vec::new();
        let mut seen_nested_list = false;
        let mut valid = true;
        for element in elements {
            match element {
                Element::List {
                    items: inner_items, ..
                } => {
                    if !paragraph.is_empty() {
                        let mut para = std::mem::take(&mut paragraph);
                        while matches!(para.last(), Some(Element::LineBreak)) {
                            para.pop();
                        }
                        if !para.is_empty() {
                            flush_group(&mut group, &mut segments);
                            segments.push(Element::Container(Container::new(
                                ContainerType::Paragraph,
                                para,
                                AttributeMap::new(),
                            )));
                        }
                    }
                    for inner in inner_items {
                        group.extend(
                            crate::parsing::rule::impls::list::fuse_wikidot_run_item(
                                inner,
                            ),
                        );
                    }
                    seen_nested_list = true;
                }
                element if element.paragraph_safe() => {
                    if seen_nested_list {
                        valid = false;
                        break;
                    }
                    paragraph.push(element);
                }
                _ => {
                    valid = false;
                    break;
                }
            }
        }
        if !valid {
            return None;
        }
        if !paragraph.is_empty() {
            let mut para = paragraph;
            while matches!(para.last(), Some(Element::LineBreak)) {
                para.pop();
            }
            if !para.is_empty() {
                flush_group(&mut group, &mut segments);
                segments.push(Element::Container(Container::new(
                    ContainerType::Paragraph,
                    para,
                    AttributeMap::new(),
                )));
            }
        }
    }
    flush_group(&mut group, &mut segments);
    (!segments.is_empty()).then_some(segments)
}

/// BLFOL: a post-list run made solely of single-line literal `[[div]]` /
/// `[[note]]` pair lines stays bare beside a native nested list on live
/// (probes muse-probe-blfol-bl-ref/-note/-div-attr/-hash/-quote-native/-two),
/// while other marker runs (e.g. a lone `[[/hidden]]` closer) still wrap.
/// Collapsible pairs form (bl-coll-lit matches), multiline pairs form, plain
/// text was already bare, and page-root runs wrap under a different path —
/// so this gate is narrow to failed-to-form div/note single-line pairs.
/// Inside advanced table cells every run still wraps (LP42).
fn line_is_single_literal_div_note_pair(line: &str) -> bool {
    let line = line.trim();
    if line.is_empty() {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    let rest = match lower.strip_prefix("[[") {
        Some(rest) => rest,
        None => return false,
    };
    let opener_end = match rest.find("]]") {
        Some(index) => index,
        None => return false,
    };
    let opener_inner = match rest.get(..opener_end) {
        Some(inner) => inner,
        None => return false,
    };
    let tag = opener_inner.split_whitespace().next().unwrap_or("");
    if tag != "div" && tag != "note" {
        return false;
    }
    if opener_inner.contains('[') || opener_inner.contains(']') {
        return false;
    }
    let after_opener = match rest.get(opener_end + 2..) {
        Some(after) => after,
        None => return false,
    };
    let closer = format!("[[/{tag}]]");
    let closer_rel = match after_opener.find(&closer) {
        Some(index) => index,
        None => return false,
    };
    let between = match after_opener.get(..closer_rel) {
        Some(between) => between,
        None => return false,
    };
    if between.contains("[[") || between.contains("]]") {
        return false;
    }
    let after = match after_opener.get(closer_rel + closer.len()..) {
        Some(after) => after,
        None => return false,
    };
    after.trim().is_empty()
}

fn collect_pair_span_text(element: &Element, out: &mut String) -> bool {
    match element {
        Element::Text(content) | Element::Raw(content) => {
            out.push_str(content);
            true
        }
        Element::LineBreak | Element::LineBreaks(_) => {
            out.push('\n');
            true
        }
        Element::Container(container) if element.paragraph_safe() => container
            .elements()
            .iter()
            .all(|inner| collect_pair_span_text(inner, out)),
        _ => false,
    }
}

fn post_table_run_is_pair_span(segment: &[Element], from: usize) -> bool {
    let mut text = String::new();
    let mut index = from;
    while index < segment.len() && segment[index].paragraph_safe() {
        if !collect_pair_span_text(&segment[index], &mut text) {
            return false;
        }
        index += 1;
    }
    let trimmed = text.trim();
    if trimmed.len() >= 4 && trimmed.starts_with("**") && trimmed.ends_with("**") {
        return true;
    }
    contains_same_name_block_pair(&text)
}

fn contains_same_name_block_pair(text: &str) -> bool {
    let mut index = 0;
    while let Some(found) = text[index..].find("[[") {
        let open = index + found;
        let after = open + 2;
        if text[after..].starts_with('/') {
            index = after;
            continue;
        }
        let Some(end) = text[after..].find("]]") else {
            break;
        };
        let name = &text[after..after + end];
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        {
            let mut closer = String::from("[[/");
            closer.push_str(name);
            closer.push_str("]]");
            if text[after + end + 2..].contains(&closer) {
                return true;
            }
        }
        index = after + end + 2;
    }
    false
}

fn post_list_run_is_bare_literal_pair(run: &[Element]) -> bool {
    let mut text = String::new();
    for element in run {
        match element {
            Element::Text(content) | Element::Raw(content) => {
                text.push_str(content);
            }
            Element::LineBreak | Element::LineBreaks(_) => text.push('\n'),
            Element::Delayed(delayed) if delayed.is_suppression_seam() => {}
            _ => return false,
        }
    }
    let mut saw_pair = false;
    for line in text.split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        if !line_is_single_literal_div_note_pair(line) {
            return false;
        }
        saw_pair = true;
    }
    saw_pair
}

#[derive(Copy, Clone)]
struct PostListInlineWrapContext {
    formation_present: bool,
    in_cell: bool,
    doc_final: DocFinalSignals,
    segment_is_last: bool,
    terminated_at_cross_close: bool,
    run_followed_by_blank: bool,
    followed_by_loose_tail: bool,
}

fn wrap_inline_line_after_list(
    segment: &mut Vec<Element>,
    ctx: PostListInlineWrapContext,
) {
    let PostListInlineWrapContext {
        formation_present,
        in_cell,
        doc_final,
        segment_is_last,
        terminated_at_cross_close,
        run_followed_by_blank,
        followed_by_loose_tail,
    } = ctx;
    let mut index = 0;
    while index < segment.len() {
        let after_table = matches!(
            segment[index],
            Element::Table(ref table) if table.table_type == TableType::Simple
        );
        let after_deflist = !followed_by_loose_tail
            && !in_cell
            && segment_is_last
            && !terminated_at_cross_close
            && matches!(segment[index], Element::DefinitionList(_));
        if !after_table
            && !after_deflist
            && !matches!(
                segment[index],
                Element::List {
                    wikidot_explicit_block: false,
                    ..
                }
            )
        {
            index += 1;
            continue;
        }
        if after_table || after_deflist {
            let mut run_end = index + 1;
            while run_end < segment.len() && segment[run_end].paragraph_safe() {
                run_end += 1;
            }
            if run_end != segment.len()
                || (after_table && post_table_run_is_pair_span(segment, index + 1))
            {
                index += 1;
                continue;
            }
        }
        let start = index + 1;
        if start >= segment.len() || !segment[start].paragraph_safe() {
            index += 1;
            continue;
        }
        let mut end = start;
        while end < segment.len() && segment[end].paragraph_safe() {
            end += 1;
        }
        // A post-list run is live-bare only when nothing else follows it
        // in the item (the run reaches the end of the final segment) and
        // the item's trailing chunk is the document-final chunk (probes
        // muse-probe-g3x*: trailing text after the enclosing close, or a
        // further list line in the body, flips the same cell to a
        // paragraph).
        let run_is_item_final = segment_is_last && end == segment.len();
        // A plain run in a cross-terminated item is not the item's real
        // final run: live keeps it bare (probe
        // muse-probe-x88f-g1-hash-after-text). A blank line between the
        // run and the item closer flips it to a paragraph even when the
        // chunk is document-final (probes muse-probe-plainrun-*).
        let plain_run_gate = doc_final.plain
            && run_is_item_final
            && !terminated_at_cross_close
            && !run_followed_by_blank;
        let mut run: Vec<Element> = segment.drain(start..end).collect();
        let deep_paragraph = !run.is_empty()
            && deep_marker_head(&run[0])
            && !segment_has_block_marker(&run)
            && (formation_present
                || matches!(
                    segment.get(start),
                    Some(Element::List {
                        wikidot_explicit_block: false,
                        ..
                    })
                ));
        if !deep_paragraph && !in_cell && post_list_run_is_bare_literal_pair(&run) {
            // Live glues consecutive literal lines (bl-two has no inner
            // break), keeping only the trailing break.
            let mut trailing = 0;
            for element in run.iter().rev() {
                if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
                    trailing += 1;
                } else {
                    break;
                }
            }
            let keep_from = run.len().saturating_sub(trailing);
            let mut bare: Vec<Element> = Vec::with_capacity(run.len());
            for (offset, element) in run.into_iter().enumerate() {
                if offset < keep_from
                    && matches!(element, Element::LineBreak | Element::LineBreaks(_))
                {
                    continue;
                }
                bare.push(element);
            }
            while matches!(
                bare.first(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                bare.remove(0);
            }
            segment.splice(start..start, bare);
            index = start + 1;
            continue;
        }
        let bare_run = if after_deflist {
            false
        } else if segment_has_block_marker(&run) {
            doc_final.literal && run_is_item_final
        } else {
            plain_run_gate
        };
        if !deep_paragraph && ((!in_cell && bare_run) || !post_list_run_has_content(&run))
        {
            segment.splice(start..start, run);
            index = start + 1;
            continue;
        }
        if deep_paragraph {
            while matches!(run.last(), Some(Element::LineBreak)) {
                run.pop();
            }
        }
        // Outside a table cell, a post-list run that is not the item's
        // final run in the document-final chunk is paragraph-wrapped,
        // whether or not it carries a literal block marker (e.g. a lone
        // `[[/hidden]]` line, or a plain continuation line after a list).
        // Inside an advanced table cell, live paragraph-wraps every
        // post-list text run (LP42: tail/zzz/pre**/midlexer shapes).
        segment.insert(
            start,
            Element::Container(Container::new(
                ContainerType::Paragraph,
                run,
                AttributeMap::new(),
            )),
        );
        index = start + 1;
    }
}

/// L85 scope-5: live keeps a single break after these formed blocks in
/// item bodies (li-div/align/code/coll/note-contained; li-tabview per
/// probes muse-probe-f8g3793-span-min2/table-min3/table-min4/span-min1 and
/// muse-probe-f8g3793-div-nested-tabview); every other paragraph-unsafe
/// element (tables, rules, lists) still drops it.
fn tabview_break_stays_in_open_span(segment: &[Element<'_>], index: usize) -> bool {
    if !matches!(
        segment.get(index.wrapping_sub(1)),
        Some(Element::TabView(_))
    ) {
        return false;
    }
    let mut depth = 0i32;
    for element in &segment[..index] {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => depth += 1,
            Element::Partial(PartialElement::InlineSpanClose(_)) => depth -= 1,
            _ => {}
        }
    }
    depth > 0
}

fn wikidot_li_frame_depth_delta(element: &Element) -> i32 {
    match element {
        Element::Partial(PartialElement::WikidotBlockOpen(_)) => 1,
        Element::Partial(PartialElement::WikidotBlockClose(_)) => -1,
        _ => 0,
    }
}

/// Whether the trailing text run of an assembled item (the text
/// elements after the last non-text element, ignoring a final line
/// break) is an unformed scored block head line: literal text
/// starting with `[[<name>_`, as a single-line `[[div_ ...]]` inside
/// an item renders on live.
fn wikidot_li_trailing_text_is_unformed_scored_head(elements: &[Element]) -> bool {
    let mut run = String::new();
    for element in elements.iter().rev() {
        match element {
            Element::LineBreak | Element::LineBreaks(_) if run.is_empty() => {}
            Element::Partial(crate::tree::PartialElement::WikidotBlockClose(
                crate::tree::WikidotBlockCloseKind::Div { scored: true, .. },
            )) if run.is_empty() => {}
            Element::Text(text) => run.insert_str(0, text),
            _ => break,
        }
    }
    let Some(rest) = run.strip_prefix("[[") else {
        return false;
    };
    let name_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        .count();
    name_len > 0 && rest.as_bytes().get(name_len) == Some(&b'_')
}

fn wikidot_li_break_kept_before_block(element: &Element) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div | ContainerType::Note | ContainerType::Header(_)
        ),
        Element::Collapsible { .. } | Element::HorizontalRule => true,
        _ => false,
    }
}

fn wikidot_li_break_kept_after_block(element: &Element) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div | ContainerType::Align(_) | ContainerType::Note
        ),
        Element::Collapsible { .. } | Element::Code { .. } | Element::TabView(_) => true,
        _ => false,
    }
}

fn wikidot_li_trailing_break_dropped_after_block_blank(element: &Element) -> bool {
    match element {
        Element::Math { .. } => true,
        Element::Collapsible { .. } | Element::Code { .. } => true,
        Element::TableOfContents { .. } => true,
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div | ContainerType::Align(_) | ContainerType::Note
        ),
        _ => false,
    }
}

fn wikidot_li_trailing_break_dropped_after_block_always(element: &Element) -> bool {
    matches!(
        element,
        Element::Math { .. } | Element::TableOfContents { .. }
    )
}

fn wikidot_li_doc_final_block_follower_cut(
    stream: &str,
    in_scored_list: bool,
) -> Option<usize> {
    let mut pos = 0;
    for line in stream.split_inclusive('\n') {
        let stripped = line.trim_start_matches([' ', '\t']);
        let is_quote = stripped.starts_with('>');
        let is_unscored_pipe = !in_scored_list && stripped.starts_with("||");
        let pluses = stripped.bytes().take_while(|byte| *byte == b'+').count();
        let is_heading =
            (1..=6).contains(&pluses) && stripped[pluses..].starts_with([' ', '\t']);
        if is_quote || is_heading || is_unscored_pipe {
            return Some(pos);
        }
        pos += line.len();
    }
    None
}

/// BRIEF-TB74 (ledger item 74(e)): does the item's trailing plain run sit
/// in the document-final paragraph chunk? Live merges a blank-separated
/// trailing run bare (`text1text2<br>`) when no later chunk carries content,
/// and paragraph-wraps it otherwise (probes muse-probe-tb74-*). `remainder`
/// is the raw source after this item's `[[li]]` close. Item/list tags are
/// transparent (a following item's text joins the current chunk, with its
/// leading blank trimmed); a blank line or a `[[/ul]]`/`[[/ol]]` close ends
/// the current chunk; formed blocks after the list close are not paragraph
/// content. The caller gates this on `!enclosing_block` (items inside a
/// div always wrap).
fn wikidot_li_last_run_is_doc_final(remainder: &str, in_scored_list: bool) -> bool {
    let mut stream = remainder.to_string();
    if let Some(cut) = wikidot_li_doc_final_block_follower_cut(&stream, in_scored_list) {
        stream.truncate(cut);
    }
    stream.make_ascii_lowercase();
    for (open_pat, close_pat) in [
        ("[[div", "[[/div]]"),
        ("[[note", "[[/note]]"),
        ("[[code", "[[/code]]"),
        ("[[math", "[[/math]]"),
        ("[[collapsible", "[[/collapsible]]"),
    ] {
        while let Some(open_rel) = stream.find(open_pat) {
            let after_name = open_rel + open_pat.len();
            if !matches!(
                stream.as_bytes().get(after_name),
                Some(b']') | Some(b' ') | Some(b'\t')
            ) {
                break;
            }
            let Some(close_rel) = stream[after_name..].find(close_pat) else {
                break;
            };
            let end = after_name + close_rel + close_pat.len();
            stream.replace_range(open_rel..end, "");
        }
    }
    while let Some(open_rel) = stream.find("[[li") {
        let after_name = open_rel + 4;
        if !matches!(
            stream.as_bytes().get(after_name),
            Some(b']') | Some(b' ') | Some(b'\t')
        ) {
            break;
        }
        let Some(tag_end_rel) = stream[after_name..].find("]]") else {
            break;
        };
        let mut end = after_name + tag_end_rel + 2;
        let mut rest = &stream[end..];
        loop {
            if let Some(stripped) = rest.strip_prefix('\n') {
                rest = stripped;
                continue;
            }
            let trimmed = rest.trim_start_matches([' ', '\t']);
            if rest.len() > trimmed.len()
                && let Some(after_blank) = trimmed.strip_prefix('\n')
            {
                rest = after_blank;
                continue;
            }
            break;
        }
        end = stream.len() - rest.len();
        stream.replace_range(open_rel..end, "");
    }
    while let Some(close_rel) = stream.find("[[/li") {
        let Some(tag_end_rel) = stream[close_rel..].find("]]") else {
            break;
        };
        let mut end = close_rel + tag_end_rel + 2;
        if stream.as_bytes().get(end) == Some(&b'\n') {
            end += 1;
        }
        stream.replace_range(close_rel..end, "");
    }
    let mut separators = Vec::new();
    for pat in ["[[/ul]]", "[[/ol]]"] {
        let mut from = 0;
        while let Some(rel) = stream[from..].find(pat) {
            separators.push(from + rel);
            from += rel + pat.len();
        }
    }
    let mut pos = 0;
    while pos < stream.len() {
        if stream.as_bytes()[pos] == b'\n' {
            let mut probe = pos + 1;
            while probe < stream.len() && matches!(stream.as_bytes()[probe], b' ' | b'\t')
            {
                probe += 1;
            }
            if probe < stream.len() && stream.as_bytes()[probe] == b'\n' {
                separators.push(probe);
            }
        }
        pos += 1;
    }
    separators.sort_unstable();
    separators.dedup();
    let Some(&first) = separators.first() else {
        return true;
    };
    let rest = &stream[first..];
    let sep_end = if rest.starts_with("[[/ul]]") || rest.starts_with("[[/ol]]") {
        7
    } else {
        1
    };
    let mut chunk_start = first + sep_end.min(rest.len());
    while chunk_start < stream.len() {
        let next_sep = separators
            .iter()
            .copied()
            .find(|&sep| sep > first && sep >= chunk_start);
        let chunk_end = next_sep.unwrap_or(stream.len());
        let chunk = &stream[chunk_start..chunk_end];
        let mut content = chunk.to_string();
        while let Some(tag_rel) = content.find("[[") {
            let Some(tag_end_rel) = content[tag_rel..].find("]]") else {
                break;
            };
            content.replace_range(tag_rel..tag_rel + tag_end_rel + 2, "");
        }
        if content.chars().any(|c| !c.is_whitespace()) {
            return false;
        }
        let Some(sep) = next_sep else { break };
        let sep_rest = &stream[sep..];
        let step = if sep_rest.starts_with("[[/ul]]") || sep_rest.starts_with("[[/ol]]") {
            7
        } else {
            1
        };
        chunk_start = sep + step;
    }
    true
}

struct LiSegmentFlags {
    in_bibliography_body: bool,
    note_yielded_list_closer: bool,
    terminated_at_cross_close: bool,
    in_cell: bool,
    enclosing_block: bool,
    shadowed_div_region: bool,
    suppress_trail: bool,
    quoted_li_close_hoisted: bool,
    leading_space_break: bool,
    in_scored_list: bool,
    in_footnote: bool,
    in_span: bool,
    in_size: bool,
    wrap_last_inline_segment: bool,
    wrap_last_strict: bool,
    preserve_trailing_space_before_loose_line: bool,
    has_preceding_content: bool,
}

fn wikidot_list_has_preceding_content(source: &str, li_opener_start: usize) -> bool {
    let Some(before) = source.get(..li_opener_start) else {
        return false;
    };
    let lower = before.to_ascii_lowercase();
    let list_pos = lower
        .rfind("[[ul")
        .into_iter()
        .chain(lower.rfind("[[ol"))
        .max();
    let Some(list_pos) = list_pos else {
        return false;
    };
    !before[..list_pos].trim().is_empty()
}

/// REFCORR196 (#454): when `[[/li]]` is immediately followed on the next line by
/// a literal loose text line (not a blank line, list structural tag, or stage-1
/// block opener), live Wikidot preserves a single trailing space from the item
/// body so the joined loose text stays space-separated.
fn wikidot_li_followed_by_inline_loose_line(remainder: &str) -> bool {
    let Some(after_nl) = remainder
        .strip_prefix("\r\n")
        .or_else(|| remainder.strip_prefix('\n'))
    else {
        return false;
    };
    let line = after_nl
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_end_matches('\r')
        .trim_start_matches([' ', '\t']);
    if line.is_empty() {
        return false;
    }
    if line.starts_with("[[") {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("[[/ul")
            || lower.starts_with("[[/ol")
            || lower.starts_with("[[ul")
            || lower.starts_with("[[ol")
            || lower.starts_with("[[div")
            || lower.starts_with("[[code")
            || lower.starts_with("[[math")
            || lower.starts_with("[[table")
            || lower.starts_with("[[blockquote")
            || lower.starts_with("[[collapsible")
            || lower.starts_with("[[tabview")
            || lower.starts_with("[[note")
            || lower.starts_with("[[embed")
            || lower.starts_with("[[iframe")
            || lower.starts_with("[[html")
            || lower.starts_with("[[bibliography")
        {
            return false;
        }
        if let Some(after_li) = lower.strip_prefix("[[li")
            && after_li
                .chars()
                .next()
                .is_some_and(|c| c == ']' || c.is_ascii_whitespace())
            && after_nl.to_ascii_lowercase().contains("[[/li")
        {
            return false;
        }
    }
    !(line.starts_with("----")
        || line.starts_with("~~~~")
        || line.starts_with('+')
        || line.starts_with('>')
        || line.starts_with("||")
        || line.starts_with("* ")
        || line.starts_with("# "))
}

fn wikidot_li_source_has_leading_newline(source: &str) -> bool {
    source.starts_with('\n') || source.starts_with("\r\n")
}

fn wikidot_has_blank_line_then_content(s: &str) -> bool {
    let rest = s.trim_start_matches([' ', '\t']);
    let Some(mut rest) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    let mut saw_blank = false;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if let Some(after) = trimmed
            .strip_prefix("\r\n")
            .or_else(|| trimmed.strip_prefix('\n'))
        {
            saw_blank = true;
            rest = after;
        } else {
            return saw_blank && !trimmed.is_empty();
        }
    }
}

fn wikidot_li_has_trailing_blank_line_content(
    remainder: &str,
    in_scored_list: bool,
) -> bool {
    if wikidot_has_blank_line_then_content(remainder) {
        return true;
    }
    let mut probe = remainder.trim_start_matches([' ', '\t']);
    if let Some(after_nl) = probe
        .strip_prefix("\r\n")
        .or_else(|| probe.strip_prefix('\n'))
    {
        probe = after_nl;
    }
    if probe.get(..7).is_some_and(|prefix| {
        prefix.eq_ignore_ascii_case("[[/ul]]") || prefix.eq_ignore_ascii_case("[[/ol]]")
    }) {
        let after_close = &probe[7..];
        if !wikidot_has_blank_line_then_content(after_close) {
            return false;
        }
        let rest = after_close.trim_start_matches([' ', '\t']);
        if let Some(rest) = rest
            .strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix('\n'))
        {
            for line in rest.split('\n') {
                let trimmed = line.trim_matches([' ', '\t', '\r']);
                if !trimmed.is_empty() {
                    if trimmed
                        .get(..13)
                        .is_some_and(|p| p.eq_ignore_ascii_case("[[/footnote]]"))
                    {
                        return false;
                    }
                    if !in_scored_list && trimmed.starts_with("||") {
                        return false;
                    }
                    return true;
                }
            }
        }
        return true;
    }
    false
}

fn wikidot_after_list_close_is_footnote_end(after_close: &str) -> bool {
    after_close
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .get(..13)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/footnote]]"))
}

fn wikidot_after_scored_close_has_footnote_blank_content(after_close: &str) -> bool {
    if !wikidot_has_blank_line_then_content(after_close) {
        return false;
    }
    let rest = after_close.trim_start_matches([' ', '\t']);
    let Some(rest) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    for line in rest.split('\n') {
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if !trimmed.is_empty() {
            return !trimmed
                .get(..13)
                .is_some_and(|p| p.eq_ignore_ascii_case("[[/footnote]]"));
        }
    }
    false
}

fn wikidot_after_scored_close_has_space_blank_content(after_close: &str) -> bool {
    let trimmed_ws = after_close.trim_start_matches([' ', '\t']);
    if trimmed_ws.len() == after_close.len() {
        return false;
    }
    let Some(rest) = trimmed_ws
        .strip_prefix("\r\n")
        .or_else(|| trimmed_ws.strip_prefix('\n'))
    else {
        return false;
    };
    let mut saw_blank = false;
    for line in rest.split('\n') {
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if trimmed.is_empty() {
            saw_blank = true;
        } else {
            return saw_blank;
        }
    }
    false
}

fn wikidot_after_scored_close_has_space_single_nl_content(after_close: &str) -> bool {
    let trimmed_ws = after_close.trim_start_matches([' ', '\t']);
    if trimmed_ws.len() == after_close.len() {
        return false;
    }
    let Some(rest) = trimmed_ws
        .strip_prefix("\r\n")
        .or_else(|| trimmed_ws.strip_prefix('\n'))
    else {
        return false;
    };
    let next_line = rest.split('\n').next().unwrap_or("");
    !next_line.trim_matches([' ', '\t', '\r']).is_empty()
}

fn wikidot_scored_li_has_trailing_space_blank_after_list_close(remainder: &str) -> bool {
    let lower = remainder.to_ascii_lowercase();
    let ul_close = lower.find("[[/ul]]");
    let ol_close = lower.find("[[/ol]]");
    let close_pos = match (ul_close, ol_close) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => return false,
    };
    let before_close = &lower[..close_pos];
    if before_close.contains("[[ul") || before_close.contains("[[ol") {
        return false;
    }
    for (pos, _) in before_close.match_indices("[[li") {
        let next = before_close.as_bytes().get(pos + 4).copied();
        if !matches!(next, Some(b'_') | Some(b'a'..=b'z') | Some(b'0'..=b'9')) {
            return false;
        }
    }
    let after_close = &remainder[close_pos + 7..];
    wikidot_after_scored_close_has_space_blank_content(after_close)
}

fn wikidot_li_source_has_leading_space_break(source: &str) -> bool {
    let trimmed = source.trim_start_matches([' ', '\t']);
    trimmed.len() < source.len()
        && (trimmed.starts_with('\n') || trimmed.starts_with("\r\n"))
}

fn wikidot_scored_li_crosses_list_close(
    source: &str,
    body_start: usize,
    li_close: usize,
) -> bool {
    let Some(slice) = source.get(body_start..li_close) else {
        return false;
    };
    let bytes = slice.as_bytes();
    let mut scan = 0usize;
    let mut depth = 0usize;
    while scan + 2 <= bytes.len() {
        if bytes[scan] == b'['
            && bytes[scan + 1] == b'['
            && let Some(rel_end) = slice[scan + 2..].find("]]")
        {
            let inner = &slice[scan + 2..scan + 2 + rel_end];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
                if closing {
                    if depth == 0 {
                        return true;
                    }
                    depth -= 1;
                } else {
                    depth += 1;
                }
            }
            scan += 2 + rel_end + 2;
            continue;
        }
        scan += 1;
    }
    false
}

fn wikidot_li_ends_with_line_anchored_literal_pipe_row(elements: &[Element<'_>]) -> bool {
    let Some(break_idx) = elements.iter().rposition(|element| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
    }) else {
        return false;
    };
    let line_start = break_idx + 1;
    if line_start >= 2
        && matches!(
            elements.get(line_start - 2),
            Some(
                Element::Partial(PartialElement::InlineAnchorClose(_))
                    | Element::Anchor { .. }
            )
        )
    {
        return false;
    }
    let tail = &elements[line_start..];
    if tail.is_empty() {
        return false;
    }
    let mut text = String::new();
    for element in tail {
        let Element::Text(chunk) = element else {
            return false;
        };
        text.push_str(chunk);
    }
    let trimmed = text.trim_end_matches([' ', '\t']);
    trimmed.len() >= 4 && trimmed.starts_with("||") && trimmed.ends_with("||")
}

fn assemble_wikidot_li_segments<'t>(
    mut segments: Vec<Vec<Element<'t>>>,
    source: &str,
    flags: LiSegmentFlags,
    doc_final: DocFinalSignals,
) -> Vec<Element<'t>> {
    let mut had_trailing_empty = false;
    while segments
        .last()
        .is_some_and(|segment| wikidot_li_segment_is_blank(segment))
    {
        segments.pop();
        had_trailing_empty = true;
    }
    let mut had_leading_empty = false;
    while segments
        .first()
        .is_some_and(|segment| wikidot_li_segment_is_blank(segment))
    {
        segments.remove(0);
        had_leading_empty = true;
    }
    let segment_count = segments.len();
    for (segment_index, segment) in segments.iter_mut().enumerate() {
        let mut index = 1;
        let mut frame_depth = segment.first().map_or(0, wikidot_li_frame_depth_delta);
        while index < segment.len() {
            let break_after_outermost_close = frame_depth == 0
                && matches!(
                    segment[index - 1],
                    Element::Partial(PartialElement::WikidotBlockClose(_))
                )
                && segment
                    .get(index + 1)
                    .is_some_and(|element| element.paragraph_safe());
            // NL81 (E): a shadowed div region's end break (live puts <br>
            // where the region ended, before text after the region).
            let shadowed_region_end_break = flags.shadowed_div_region
                && matches!(segment[index - 1], Element::List { .. })
                && segment
                    .get(index + 1)
                    .is_some_and(|element| element.paragraph_safe());
            let shadowed_insert_break = flags.shadowed_div_region
                && matches!(segment[index - 1], Element::List { .. })
                && segment[index] != Element::LineBreak
                && segment[index].paragraph_safe();
            // A single break between a nested list and a following formed
            // block stays (probes muse-probe-colmod-t4/t5/v-*): live keeps
            // it before div/note containers, collapsibles, headings, and
            // rules, and drops it before code/align/tabview/lists/inline
            // content.
            let list_to_block_break = matches!(segment[index - 1], Element::List { .. })
                && segment
                    .get(index + 1)
                    .is_some_and(wikidot_li_break_kept_before_block);
            if shadowed_insert_break {
                segment.insert(index, Element::LineBreak);
                frame_depth += wikidot_li_frame_depth_delta(&segment[index]);
                index += 1;
            } else if segment[index] == Element::LineBreak
                && !segment[index - 1].paragraph_safe()
                && !wikidot_li_break_kept_after_block(&segment[index - 1])
                && !break_after_outermost_close
                && !tabview_break_stays_in_open_span(segment, index)
                && !shadowed_region_end_break
                && !list_to_block_break
            {
                segment.remove(index);
            } else {
                frame_depth += wikidot_li_frame_depth_delta(&segment[index]);
                index += 1;
            }
        }
        wrap_inline_line_after_list(
            segment,
            PostListInlineWrapContext {
                formation_present:
                    crate::parsing::rule::impls::line_owner::starred_list_closer_in_source(
                        source,
                    ),
                in_cell: flags.in_cell,
                doc_final,
                segment_is_last: segment_index + 1 == segment_count,
                terminated_at_cross_close: flags.terminated_at_cross_close,
                run_followed_by_blank: had_trailing_empty,
                followed_by_loose_tail: flags.preserve_trailing_space_before_loose_line
                    || wikidot_li_source_has_blank_after_deflist(source),
            },
        );
    }
    if let Some(first) = segments.first_mut() {
        let keep_leading_space_break = !had_leading_empty && flags.leading_space_break;
        while matches!(first.first(), Some(Element::LineBreak)) {
            first.remove(0);
        }
        if keep_leading_space_break
            && first.first().is_some_and(|element| {
                element.paragraph_safe() || matches!(element, Element::Table(_))
            })
        {
            first.insert(0, Element::LineBreak);
        }
    }
    let mut kept: Vec<Vec<Element<'t>>> = Vec::with_capacity(segments.len());
    // A segment boundary in this path is always a swallowed blank line (the
    // li body consumer splits segments only at ParagraphBreak). Live emits no
    // break across the boundary for paragraph-unsafe formed blocks (probes
    // muse-probe-mi6x4/5-*: div/note/code/coll/align/math, blank, then text),
    // but keeps one after an inner list (test/list/item-blank-after-block-break).
    let last_index = segments.len().saturating_sub(1);
    for (index, segment) in segments.into_iter().enumerate() {
        if index > 0 && index < last_index && wikidot_li_segment_is_blank(&segment) {
            continue;
        }
        if !flags.in_span
            && !flags.in_size
            && !flags.in_scored_list
            && segment_is_inline_content(&segment)
            && segment_starts_with_literal_li(&segment)
            && let Some(prev) = kept.last_mut()
            && segment_is_inline_content(prev)
        {
            prev.push(Element::LineBreak);
            prev.extend(segment);
            continue;
        }
        kept.push(segment);
    }
    let mut joins: Vec<bool> = Vec::new();
    for pair in kept.windows(2) {
        // Only an inner list keeps the break across a swallowed blank line
        // (test/list/item-blank-after-block-break); formed blocks and math
        // join with nothing (probes muse-probe-mi6x4/5-*).
        let boundary = matches!(pair[0].last(), Some(Element::List { .. }))
            && pair[1].first().is_some_and(Element::paragraph_safe);
        joins.push(boundary);
    }
    let lowered = source.to_ascii_lowercase();
    let body_before_close = lowered
        .rfind("[[/li")
        .map(|index| &source[..index])
        .unwrap_or(source);
    // A blank line between a post-list run and the item closer flips the
    // run to a paragraph even when nothing follows the enclosing list
    // (probes muse-probe-plainrun-29/36/41-44/46).
    let trailing_blank_post_list_run = had_trailing_empty
        && kept.len() >= 2
        && kept.last().is_some_and(|last| {
            segment_is_inline_content(last) && !segment_has_block_marker(last)
        })
        && kept.iter().rev().nth(1).is_some_and(|penultimate| {
            penultimate
                .iter()
                .rev()
                .find(|element| {
                    !matches!(element, Element::LineBreak | Element::LineBreaks(_))
                })
                .is_some_and(|element| matches!(element, Element::List { .. }))
        });
    // REFCORR165 (#338): collapse the final blank-separated inline segment
    // inside a same-line root `[[li]]` when no enclosing container or
    // following content/blank-line block terminates it. Preserve literal
    // block-marker tails and legacy no-trailing-newline plain-text pins.
    let first_has_inline_formatting = kept.first().is_some_and(|first| {
        first.iter().any(|element| {
            matches!(
                element,
                Element::Text(t) if t.as_ref() == "--" || t.as_ref() == "\u{2014}"
            ) || !matches!(
                element,
                Element::Text(_) | Element::LineBreak | Element::LineBreaks(_)
            )
        })
    });
    let collapse_root_last_inline = !flags.wrap_last_inline_segment
        && doc_final.literal
        && (body_before_close.ends_with('\n')
            || first_has_inline_formatting
            || flags.in_footnote
            || flags.has_preceding_content);
    let last_plain_run_is_paragraph = matches!(
        kept.as_slice(),
        [.., penultimate, last]
            if segment_is_inline_content(last)
                && segment_is_inline_content(penultimate)
                && (!collapse_root_last_inline || segment_has_block_marker(last))
    );
    let mut elements: Vec<Element<'t>> = Vec::new();
    let kept_last = kept.len().saturating_sub(1);
    for (index, mut segment) in kept.into_iter().enumerate() {
        // Live wraps every blank-separated inline segment after the first in a
        // paragraph in the document-final chunk too.
        let middle_inline =
            index > 0 && index < kept_last && segment_is_inline_content(&segment);
        let closing_paragraph = index == kept_last
            && (last_plain_run_is_paragraph || trailing_blank_post_list_run);
        let wrapped = middle_inline || closing_paragraph;
        if index > 0 && joins[index - 1] {
            elements.push(Element::LineBreak);
        } else if index > 0 && !wrapped {
            // Blank-line segment boundaries inside a flat-shell body are
            // paragraph boundaries for the post-heading wrap below; the
            // empty-text marker is consumed there and never renders.
            elements.push(Element::Text(std::borrow::Cow::Borrowed("")));
        }
        if kept_last > 0 && !wrapped {
            if index > 0 {
                neutralize_wikidot_unmatched_double_dash(&mut elements);
            }
            neutralize_wikidot_unmatched_double_dash(&mut segment);
        }
        if wrapped {
            if flags.in_size
                && !flags.in_span
                && !matches!(
                    elements.as_slice(),
                    [.., Element::LineBreak, Element::LineBreak]
                )
            {
                elements.push(Element::LineBreak);
                elements.push(Element::LineBreak);
            }
            elements.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                segment,
                AttributeMap::new(),
            )));
        } else {
            elements.extend(segment);
        }
    }
    if had_leading_empty || had_trailing_empty {
        strip_newlines(&mut elements);
    }
    // L85 scope-6: a trailing newline after a nested list stays raw on live
    // (no break element). A trailing blockquote does too. Other trailing
    // content keeps the break.
    // L85 scope-5: same for a trailing simple table (T5-item-table-end).
    // Exception: when the li body's last line closes a NON-list block (for
    // example a `* [[/div]]` line whose formation dissolved into the list),
    // live keeps the break after the list (lihoist p5).
    // NL81 (C): marker-only nested native list drops the trailing break.
    let marker_only_trailing_nested_list = {
        let effective = elements.iter().rev().find(|element| {
            !matches!(
                element,
                Element::Partial(PartialElement::WikidotBlockClose(_))
            )
        });
        effective.is_some_and(wikidot_li_marker_only_nested_list)
    };
    let trailing_nested_list = {
        let effective = elements.iter().rev().find(|element| {
            !matches!(
                element,
                Element::Partial(PartialElement::WikidotBlockClose(_))
            )
        });
        match effective {
            Some(Element::List { .. }) => {
                // NLFG (F): live keeps the item trailing break after a
                // trailing nested list only when a bare div pair dissolved
                // at the body tail (lihoist p5) or a flat block (div/note/
                // collapsible) formed anywhere in the item body;
                // span/size/anchor/code/html content and bare non-div pairs
                // drop it (saved-page probes muse-probe-nlfg*). The
                // marker-only pop below still drops the frozen dissolved
                // bare pair.
                !(wikidot_li_body_ends_with_dissolved_bare_div(source)
                    || elements
                        .iter()
                        .any(wikidot_li_element_has_formed_flat_container))
            }
            _ => false,
        }
    };
    let trailing_table = matches!(elements.last(), Some(Element::Table(_)));
    let trailing_blockquote = matches!(
        elements.last(),
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Blockquote
    );
    // Live drops the trailing break after trailing blocks in an item body
    let trailing_block_drops_break_blank = elements
        .last()
        .is_some_and(wikidot_li_trailing_break_dropped_after_block_blank);
    let trailing_block_drops_break_always = elements
        .last()
        .is_some_and(wikidot_li_trailing_break_dropped_after_block_always);
    // d446-neighbors: after a heading, rule, or separator at item top level
    // live puts the trailing break after the whole list, not inside the item
    // (a4/a16/a17, h3/h4/h10); [[...]]-formed blocks and quote/table keep it
    // inside (h1-h8).
    let trailing_line_block = matches!(
        elements.last(),
        Some(Element::Container(container))
            if matches!(container.ctype(), ContainerType::Header(_))
    ) || matches!(
        elements.last(),
        Some(
            Element::HorizontalRule
                | Element::ContentSeparator
                | Element::ClearFloat(_)
                | Element::DefinitionList(_)
        )
    );
    let empty_marker_takes_break = !flags.terminated_at_cross_close
        && wikidot_li_body_ends_with_empty_native_marker(source);
    if !flags.terminated_at_cross_close
        && had_trailing_empty
        && elements.last().is_some_and(|element| {
            !element.paragraph_safe()
                && !matches!(
                    element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                )
        })
        && !trailing_nested_list
        && !trailing_line_block
        && !trailing_table
        && !trailing_block_drops_break_blank
    {
        elements.push(Element::LineBreak);
    } else if !had_trailing_empty && !flags.terminated_at_cross_close {
        let body = source
            .to_ascii_lowercase()
            .rfind("[[/li")
            .map(|index| &source[..index])
            .unwrap_or(source);
        let quote_prefix_saves_item = wikidot_li_closer_line_is_quote_prefix(body)
            && wikidot_li_break_saves_vanishing_item(&elements);
        // Live keeps the trailing break after a formed block at the end of a
        // quoted item (probes muse-probe-f8g3793-span-min2/span-min1/qdiv-li);
        // a quote-prefixed closer line ends the body slice like a newline
        let quote_block_tail_saves_item = wikidot_li_closer_line_is_quote_prefix(body)
            && elements
                .last()
                .is_some_and(wikidot_li_break_kept_after_block);
        let deep_trailing_paragraph = elements.last().is_some_and(|element| {
            matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
                        && container
                            .elements()
                            .first()
                            .is_some_and(deep_marker_head)
            )
        });
        let trailing_line_anchored_literal_pipe_row = !flags.in_cell
            && wikidot_li_ends_with_line_anchored_literal_pipe_row(&elements);
        if (body.ends_with('\n')
            || quote_prefix_saves_item
            || quote_block_tail_saves_item)
            && !matches!(elements.last(), Some(Element::LineBreak))
            && !trailing_nested_list
            && !trailing_table
            && !trailing_blockquote
            && !trailing_line_block
            && !trailing_block_drops_break_always
            && !flags.note_yielded_list_closer
            && !flags.in_bibliography_body
            && !trailing_wikidot_bibliography(&elements)
            && !deep_trailing_paragraph
            && !empty_marker_takes_break
            && !trailing_line_anchored_literal_pipe_row
        {
            if let Some(Element::Container(container)) = elements.last_mut()
                && container.ctype() == ContainerType::Paragraph
            {
                if !matches!(container.elements().last(), Some(Element::LineBreak)) {
                    container.elements_mut().push(Element::LineBreak);
                }
            } else {
                elements.push(Element::LineBreak);
            }
        }
    }
    if empty_marker_takes_break && matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
    }
    if marker_only_trailing_nested_list
        && !flags.terminated_at_cross_close
        && matches!(elements.last(), Some(Element::LineBreak))
    {
        elements.pop();
    }
    let mut had_trailing_space = false;
    while matches!(elements.last(), Some(Element::Text(text)) if text == " ") {
        elements.pop();
        had_trailing_space = true;
    }
    if flags.preserve_trailing_space_before_loose_line
        && !elements.is_empty()
        && (had_trailing_space
            || body_before_close.ends_with(' ')
            || body_before_close.ends_with('\t'))
        && !matches!(
            elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        )
    {
        elements.push(Element::Text(Cow::Borrowed(" ")));
    }
    let trailing_quote_goes_bare = !body_before_close.ends_with('\n')
        && elements.last().is_some_and(|element| match element {
            Element::Container(container) => {
                container.ctype() == ContainerType::Blockquote
                    && match container.elements() {
                        [Element::Container(paragraph)]
                            if paragraph.ctype() == ContainerType::Paragraph
                                && paragraph.attributes().get().is_empty() =>
                        {
                            paragraph.elements().iter().all(Element::paragraph_safe)
                        }
                        _ => false,
                    }
            }
            _ => false,
        });
    if trailing_quote_goes_bare
        && let Some(Element::Container(container)) = elements.last_mut()
        && let [Element::Container(paragraph)] = container.elements_mut().as_mut_slice()
    {
        let mut bare = std::mem::take(paragraph.elements_mut());
        std::mem::swap(container.elements_mut(), &mut bare);
    }
    // BRIEF-QC89 quoted-closer pairing: shallow text hoisted out before
    // the quoted `[[/li]]` close takes the item's trailing break with
    // it on live (a directly closed quoted item keeps its `<br />`).
    if flags.quoted_li_close_hoisted {
        while matches!(
            elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            elements.pop();
        }
    }
    wrap_post_heading_segments(
        &mut elements,
        flags.enclosing_block,
        flags.suppress_trail,
        flags.enclosing_block || flags.wrap_last_strict,
    );
    elements
}

/// BRIEF-F7W63 (ledger item 63): live wraps the inline runs that follow a
/// heading inside a list item in `<p>`s when the item sits inside a block
/// body (note/div/collapsible/align; crossed or contained), matching the
/// top-level block-body rule (probe n4-n7/k1/u1). The gate, per live
/// saved-page evidence (probe-f7w63.json):
///
/// - `soft`: a chunk terminated by a block that can open a paragraph after
///   itself is wrapped even without an enclosing block frame (hr, separator,
///   math, quote, note/div formed in the item, or another heading).
/// - `enclosing_block`: without a following block, a trailing chunk is
///   wrapped only when an enclosing block frame is open across the item
///   (`wikidot_flat_pair_open_at`); a table line directly after a chunk
///   keeps it bare in both cases, and a code/align block suppresses the
///   wrap for the rest of the item.
///
/// Empty-text markers (`Text("")`) left by the segment merge are blank-line
/// paragraph boundaries consumed here; no marker survives this pass.
fn wrap_post_heading_segments<'t>(
    elements: &mut Vec<Element<'t>>,
    enclosing_block: bool,
    suppress_trail: bool,
    wrap_after_blockquote_end: bool,
) {
    fn has_content(chunk: &[Element<'_>]) -> bool {
        chunk.iter().any(|element| {
            !matches!(element, Element::LineBreak | Element::LineBreaks(_))
                && !matches!(element, Element::Text(text) if text.trim().is_empty())
        })
    }

    fn subtree_has_footnote(elements: &[Element<'_>]) -> bool {
        fn visit(element: &Element<'_>) -> bool {
            matches!(element, Element::Footnote(_)) || {
                let mut found = false;
                crate::parsing::inline_scope::visit_children(element, &mut |children| {
                    for child in children {
                        if !found && visit(child) {
                            found = true;
                        }
                    }
                });
                found
            }
        }
        elements.iter().any(visit)
    }
    let suppress_trail = suppress_trail || subtree_has_footnote(elements);

    enum Flush {
        Soft,
        BeforeTable,
        SegmentGap,
        CodeOrAlign,
        End,
        BeforeMath,
    }

    let mut out: Vec<Element<'t>> = Vec::with_capacity(elements.len() + 4);
    let mut chunk: Vec<Element<'t>> = Vec::new();
    let mut after_heading = false;
    let mut after_blank_boundary = false;
    let mut after_ref_block = false;
    let mut after_blockquote = false;
    let mut after_rule_or_inner_list = false;
    let mut latched = false;
    let flush = |chunk: &mut Vec<Element<'t>>,
                 out: &mut Vec<Element<'t>>,
                 after_heading: bool,
                 after_ref_block: bool,
                 after_blank_boundary: bool,
                 after_blockquote: bool,
                 after_rule_or_inner_list: bool,
                 latched: bool,
                 enclosing_block: bool,
                 kind: Flush| {
        if chunk.is_empty() {
            return;
        }
        let chunk_has_partial = chunk
            .iter()
            .any(|element| matches!(element, Element::Partial(_)));
        let tail_breaks_and_closes = chunk.iter().all(|element| {
            matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(
                        PartialElement::InlineSpanClose(_)
                            | PartialElement::InlineSizeClose(_)
                            | PartialElement::InlineAnchorClose(_)
                            | PartialElement::InlineFormatClose(_)
                            | PartialElement::InlineColorClose
                    )
            )
        }) && chunk.iter().any(|element| {
            matches!(element, Element::LineBreak | Element::LineBreaks(_))
        });
        // live p-wraps a break-only tail after a blockquote in a framed item
        // body (probes muse-probe-f8g3793-tail-note-span and
        // muse-probe-f8g3793-tail-span-only); unframed items keep the bare
        // break. Trailing scope closes stay bare out in front of the
        // paragraph
        let after_blockquote_tail = matches!(kind, Flush::End)
            && after_blockquote
            && !suppress_trail
            && !latched
            && enclosing_block
            && tail_breaks_and_closes;
        let wrap = !latched
            && ((has_content(chunk)
                && ((after_heading
                    && match kind {
                        Flush::BeforeTable => false,
                        Flush::SegmentGap | Flush::End => enclosing_block,
                        Flush::Soft | Flush::CodeOrAlign | Flush::BeforeMath => true,
                    })
                    || (after_blank_boundary && matches!(kind, Flush::Soft))
                    || (after_blockquote
                        && !suppress_trail
                        && !chunk_has_partial
                        && (!matches!(kind, Flush::End)
                            || wrap_after_blockquote_end
                            || matches!(chunk.last(), Some(Element::LineBreak))))
                    || (after_rule_or_inner_list
                        && !suppress_trail
                        && !chunk_has_partial
                        && !matches!(chunk.last(), Some(Element::LineBreak)))
                    || (after_ref_block
                        && !suppress_trail
                        && !chunk_has_partial
                        && (matches!(kind, Flush::BeforeMath)
                            || (matches!(kind, Flush::End) && enclosing_block)))))
                || after_blockquote_tail);
        if after_blockquote_tail {
            let mut breaks: Vec<Element<'t>> = Vec::new();
            let mut closes: Vec<Element<'t>> = Vec::new();
            for element in std::mem::take(chunk) {
                if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
                    breaks.push(element);
                } else {
                    closes.push(element);
                }
            }
            out.extend(closes);
            out.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                breaks,
                AttributeMap::new(),
            )));
        } else if wrap {
            out.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                std::mem::take(chunk),
                AttributeMap::new(),
            )));
        } else {
            out.append(chunk);
        }
    };
    for element in std::mem::take(elements) {
        let is_boundary_marker =
            matches!(&element, Element::Text(text) if text.is_empty());
        let is_heading = matches!(
            &element,
            Element::Container(container) if matches!(container.ctype(), ContainerType::Header(_))
        );
        let is_table = matches!(&element, Element::Table(_));
        let is_code_or_align = matches!(&element, Element::Code(_))
            || matches!(
                &element,
                Element::Container(container)
                    if matches!(container.ctype(), ContainerType::Align(_))
            );
        if is_boundary_marker {
            flush(
                &mut chunk,
                &mut out,
                after_heading,
                after_ref_block,
                after_blank_boundary,
                after_blockquote,
                after_rule_or_inner_list,
                latched,
                enclosing_block,
                Flush::SegmentGap,
            );
            after_blank_boundary = true;
            after_blockquote = false;
            continue;
        }
        if is_heading {
            flush(
                &mut chunk,
                &mut out,
                after_heading,
                after_ref_block,
                after_blank_boundary,
                after_blockquote,
                after_rule_or_inner_list,
                latched,
                enclosing_block,
                Flush::Soft,
            );
            out.push(element);
            after_heading = true;
            after_blockquote = false;
            continue;
        }
        if is_table {
            flush(
                &mut chunk,
                &mut out,
                after_heading,
                after_ref_block,
                after_blank_boundary,
                after_blockquote,
                after_rule_or_inner_list,
                latched,
                enclosing_block,
                Flush::BeforeTable,
            );
            out.push(element);
            after_ref_block = true;
            after_blockquote = false;
            continue;
        }
        if is_code_or_align {
            flush(
                &mut chunk,
                &mut out,
                after_heading,
                after_ref_block,
                after_blank_boundary,
                after_blockquote,
                after_rule_or_inner_list,
                latched,
                enclosing_block,
                Flush::CodeOrAlign,
            );
            out.push(element);
            latched = true;
            after_blockquote = false;
            after_rule_or_inner_list = false;
            continue;
        }
        if !element.paragraph_safe() {
            let is_math = matches!(element, Element::Math { .. });
            let is_blockquote = matches!(
                &element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Blockquote
            );
            let is_horizontal_rule = matches!(element, Element::HorizontalRule);
            let is_native_list = matches!(
                element,
                Element::List {
                    wikidot_explicit_block: false,
                    ..
                }
            );
            flush(
                &mut chunk,
                &mut out,
                after_heading,
                after_ref_block,
                after_blank_boundary,
                after_blockquote,
                after_rule_or_inner_list,
                latched,
                enclosing_block,
                if is_math {
                    Flush::BeforeMath
                } else {
                    Flush::Soft
                },
            );
            let had_prior_out = !out.is_empty();
            out.push(element);
            if is_math {
                after_ref_block = true;
            }
            after_blockquote = is_blockquote;
            after_rule_or_inner_list =
                is_horizontal_rule || (is_native_list && had_prior_out);
            continue;
        }
        chunk.push(element);
    }
    flush(
        &mut chunk,
        &mut out,
        after_heading,
        after_ref_block,
        after_blank_boundary,
        after_blockquote,
        after_rule_or_inner_list,
        latched,
        enclosing_block,
        Flush::End,
    );
    *elements = out;
}

fn trim_wikidot_block_gaps(elements: &mut Vec<Element<'_>>) {
    let mut index = 1;
    while index + 1 < elements.len() {
        if elements[index] == Element::LineBreak
            && !elements[index - 1].paragraph_safe()
            && !elements[index + 1].paragraph_safe()
        {
            elements.remove(index);
        } else {
            index += 1;
        }
    }
}

/// L85: parse an implicit nested list at a scan-marked `[[li]]` inside a
/// div/collapsible body (l-ul-li-cross). Items reuse the li segment
/// machinery; the list ends at a foreign scan-paired close (propagated),
/// an explicit list close (propagated), or non-`[[li]]` content.
pub(crate) fn parse_wikidot_implicit_list_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut items: Vec<ListItem<'t>> = Vec::new();
    let mut errors: Vec<ParseError> = Vec::new();
    loop {
        if parser.current().token == Token::InputEnd {
            break;
        }
        if parser.wikidot_li_cross_foreign_stop_here(&BLOCK_LI) {
            break;
        }
        if parser.current().token == Token::LeftBlockEnd {
            break;
        }
        if parser.current().token != Token::LeftBlock {
            break;
        }
        {
            let mut probe = parser.clone();
            let Ok(crate::parsing::rule::impls::block::BlockHeadName { name, .. }) =
                probe.get_block_name(false)
            else {
                break;
            };
            let name = name.strip_suffix('_').unwrap_or(&name);
            if !name.eq_ignore_ascii_case("li") {
                break;
            }
        }
        let head_pos = parser.current().span.start;
        let crate::parsing::rule::impls::block::BlockHeadName { in_head, .. } = parser
            .get_block_name(false)
            .map_err(|_| parser.make_err(ParseErrorKind::RuleFailed))?;
        let arguments = parser.get_head_map_wikidot(&BLOCK_LI, in_head)?;
        let mut attributes = arguments.to_attribute_map(parser.settings());
        if parser.settings().layout.legacy() {
            super::super::arguments::retain_wikidot_html_attributes(&mut attributes);
        }
        let body_start = parser.current().span.start;
        parser.push_wikidot_li_collect(Some(head_pos));
        let body = parser.get_wikidot_li_body_segments(&BLOCK_LI);
        parser.pop_wikidot_li_collect();
        let body = body?;
        let source_end = parser.current().span.start;
        let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_LI);
        let (segments, segment_errors, _) = body.into();
        errors.extend(segment_errors);
        let source = &parser.full_text().inner()[body_start..source_end];
        let consumed = parser.wikidot_consumed_li_close();
        let terminated_at_cross_close = (parser.current().token == Token::LeftBlockEnd
            && parser
                .wikidot_li_cross_pair_at(parser.current().span.start)
                .is_some_and(|(_, crossed)| crossed))
            || consumed.is_some();
        let enclosing_block = parser.wikidot_flat_pair_open_at(body_start);
        let shadowed_div_region =
            parser.take_wikidot_li_shadowed_div_region_at(body_start, source_end);
        // BRIEF-TB74 (ledger item 74(e)): see the explicit-item call site.
        let remainder = &parser.full_text().inner()[source_end..];
        let in_scored_list = wikidot_current_explicit_list_is_scored();
        let chunk_is_doc_final = !enclosing_block
            && wikidot_li_last_run_is_doc_final(remainder, in_scored_list);
        let last_run_is_doc_final = chunk_is_doc_final;
        // A nested item's chunk ends at its own enclosing list close:
        // content the outer item carries afterwards does not flip the run
        // (probes muse-probe-plainrun-2-a/c and -27). A flat block spanning
        // the item still forces the paragraph (probe -2-b).
        let plain_run_is_doc_final = !enclosing_block
            && (chunk_is_doc_final || parser.wikidot_li_collect_inside_item());

        let mut elements = assemble_wikidot_li_segments(
            segments,
            source,
            LiSegmentFlags {
                in_bibliography_body: parser.in_wikidot_bibliography_body(),
                note_yielded_list_closer: parser.pending_note_list_closer()
                    || parser.wikidot_cross_list_terminated_body(),
                terminated_at_cross_close,
                in_cell: parser.in_wikidot_advanced_table_cell_body(),
                enclosing_block,
                shadowed_div_region,
                suppress_trail: parser.in_footnote()
                    || crate::parsing::rule::impls::line_owner::wikidot_list_contains_footnote_open(
                        parser.full_text().inner(),
                        body_start,
                    ),
                quoted_li_close_hoisted: parser
                    .peek_wikidot_quote_boundary_quoted_li_close(),
                leading_space_break: false,
                in_scored_list,
                in_footnote: parser.in_footnote(),
                in_span: parser.in_wikidot_span_body(),
                in_size: parser.in_wikidot_size_body(),
                wrap_last_inline_segment: parser.full_text().inner()
                    [head_pos..source_end]
                    .find("]]")
                    .is_some_and(|close_offset| {
                        wikidot_li_source_has_leading_newline(
                            &parser.full_text().inner()
                                [head_pos + close_offset + 2..source_end],
                        )
                    })
                    || parser.body_end_boundary_accepts("div")
                    || parser.wikidot_flat_pair_open_at(body_start)
                    || parser.body_end_boundary_accepts("note")
                    || parser.body_end_boundary_accepts("collapsible")
                    || parser.in_wikidot_advanced_table_cell_body()
                    || parser.in_wikidot_span_body()
                    || parser.in_wikidot_size_body()
                    || wikidot_li_has_trailing_blank_line_content(
                        remainder,
                        in_scored_list,
                    )
                    || (in_scored_list
                        && !parser.in_wikidot_span_body()
                        && wikidot_scored_li_has_trailing_space_blank_after_list_close(
                            remainder,
                        )),
                wrap_last_strict: parser.body_end_boundary_accepts("div")
                    || parser.wikidot_flat_pair_open_at(body_start)
                    || parser.body_end_boundary_accepts("note")
                    || parser.body_end_boundary_accepts("collapsible")
                    || parser.in_wikidot_advanced_table_cell_body()
                    || parser.in_wikidot_span_body()
                    || parser.in_wikidot_size_body()
                    || wikidot_li_has_trailing_blank_line_content(
                        remainder,
                        in_scored_list,
                    ),
                preserve_trailing_space_before_loose_line: false,
                has_preceding_content: wikidot_list_has_preceding_content(
                    parser.full_text().inner(),
                    head_pos,
                ),
            },
            DocFinalSignals {
                literal: last_run_is_doc_final,
                plain: plain_run_is_doc_final,
            },
        );
        if parser.take_wikidot_li_swallowed_block_at(body_start, source_end) {
            if elements.is_empty() {
                elements.push(Element::LineBreak);
            } else {
                elements.insert(0, Element::LineBreak);
            }
        }
        if consumed.is_some() {
            parser.clear_wikidot_consumed_li_close();
        }
        if parser.wikidot_li_closed_at_shallower_quote_line()
            && matches!(elements.last(), Some(Element::LineBreak))
        {
            elements.pop();
        }
        if fused_close {
            elements.push(text!("]"));
        }
        items.push(ListItem::Elements {
            elements,
            attributes,
        });
    }
    if items.is_empty() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let element = Element::List {
        ltype: ListType::Bullet,
        items,
        attributes: AttributeMap::new(),
        wikidot_explicit_block: true,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    };
    success_elements_with_paragraph_safety(false, element, errors)
}
/// BRIEF-MF65b: performs the multi-formation escape restructure.
/// Returns the elements that render at top level after this list's close,
/// or `None` when the restructure does not apply (no numbered lost-owner
/// hoist, or nothing follows the first one).
fn multi_formation_escape<'t>(
    parser: &Parser<'_, 't>,
    items: &mut Vec<ListItem<'t>>,
    hoists: usize,
) -> Option<Vec<Element<'t>>> {
    if hoists == 0 {
        return None;
    }
    // The escape fires only when the FIRST list formation in this body is a
    // numbered lost-owner formation (live closes the enclosing numbered
    // list there). A leading bullet formation or explicit list keeps the
    // choreography nested.
    if parser.wikidot_first_formation_numbered_at(parser.wikidot_li_pairing_depth())
        != Some(true)
    {
        return None;
    }
    let first_list = match items.first() {
        Some(ListItem::Elements { elements, .. }) => {
            elements.iter().position(|element| {
                matches!(
                    element,
                    Element::List {
                        wikidot_explicit_block: false,
                        ..
                    }
                )
            })
        }
        _ => return None,
    };
    let first_list = first_list?;
    let split = first_list + 1;
    let kept_len = match &items[0] {
        ListItem::Elements { elements, .. } => elements.len(),
        _ => return None,
    };
    if kept_len == split && items.len() == 1 {
        return None;
    }
    let (elements, attributes) = match std::mem::replace(
        &mut items[0],
        ListItem::Elements {
            elements: Vec::new(),
            attributes: AttributeMap::new(),
        },
    ) {
        ListItem::Elements {
            elements,
            attributes,
        } => (elements, attributes),
        _ => unreachable!("the split requires elements items"),
    };
    let mut elements = elements;
    let rest_elements = elements.split_off(split);
    items[0] = ListItem::Elements {
        elements,
        attributes,
    };
    let rest_items = items.split_off(1);
    Some(multi_formation_escaped_tail(
        rest_elements,
        rest_items,
        hoists - 1,
    ))
}

/// BRIEF-MF65b: regroups the escaped tail into renderable elements.
/// Nested flipped formation lists render as numbered lists unless a plain
/// text-like element has already appeared in the tail (then the bullet run
/// wins, matching live) or every numbered hoist is consumed. Items fused
/// into the would-be outer list regroup into one escaped list per hoist.
fn multi_formation_escaped_tail<'t>(
    rest_elements: Vec<Element<'t>>,
    rest_items: Vec<ListItem<'t>>,
    mut hoists: usize,
) -> Vec<Element<'t>> {
    let mut out: Vec<Element<'t>> = Vec::new();
    let mut pending: Vec<ListItem<'t>> = Vec::new();
    let mut text_seen = false;

    fn flush<'t>(
        pending: &mut Vec<ListItem<'t>>,
        hoists: &mut usize,
        text_seen: bool,
        out: &mut Vec<Element<'t>>,
    ) {
        if pending.is_empty() {
            return;
        }
        let ltype = if *hoists > 0 && !text_seen {
            *hoists -= 1;
            ListType::Numbered
        } else {
            ListType::Bullet
        };
        out.push(Element::List {
            ltype,
            items: std::mem::take(pending),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        });
    }

    for element in rest_elements {
        match element {
            Element::List {
                ltype,
                items,
                attributes,
                wikidot_explicit_block,
                wikidot_marker_head_spawn,
                wikidot_unclosed,
            } => {
                flush(&mut pending, &mut hoists, text_seen, &mut out);
                let ltype = if hoists > 0 && !text_seen {
                    hoists -= 1;
                    ListType::Numbered
                } else {
                    ltype
                };
                out.push(Element::List {
                    ltype,
                    items,
                    attributes,
                    wikidot_explicit_block,
                    wikidot_marker_head_spawn,
                    wikidot_unclosed,
                });
            }
            other => {
                text_seen = true;
                out.push(other);
            }
        }
    }
    for item in rest_items {
        pending.push(item);
    }
    flush(&mut pending, &mut hoists, text_seen, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ParseError;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn with_parse<R>(
        source: &str,
        check: impl for<'t> FnOnce(Vec<Element<'t>>, Vec<ParseError>) -> R,
    ) -> R {
        with_parse_layout(source, Layout::Wikidot, check)
    }

    fn with_parse_layout<R>(
        source: &str,
        layout: Layout,
        check: impl for<'t> FnOnce(Vec<Element<'t>>, Vec<ParseError>) -> R,
    ) -> R {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        check(tree.elements, errors)
    }

    fn element_text(elements: &[Element]) -> String {
        elements
            .iter()
            .filter_map(|element| match element {
                Element::Text(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn wikidot_top_level_list_item_remains_literal_in_its_paragraph() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[li]]\nBaz\n[[/li]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::ListItemOutsideList),
            "{errors:?}",
        );
        assert_eq!(html, "<p>[[li]]<br />\nBaz<br />\n[[/li]]</p>");
    }

    #[test]
    fn unordered_block_list_preserves_attributes_and_items() {
        with_parse(
            r#"[[ul class="menu"]]
[[li class="first"]]Alpha[[/li]]
[[li]]Beta[[/li]]
[[/ul]]"#,
            |tree, errors| {
                assert!(errors.is_empty(), "{errors:?}");
                let [
                    Element::List {
                        ltype,
                        attributes,
                        items,
                        ..
                    },
                    Element::LineBreak,
                ] = tree.as_slice()
                else {
                    panic!("expected one unordered list, got {tree:?}");
                };

                assert_eq!(*ltype, ListType::Bullet);
                assert_eq!(
                    attributes.get().get("class").map(|value| value.as_ref()),
                    Some("menu")
                );
                assert_eq!(items.len(), 2);

                let ListItem::Elements {
                    attributes,
                    elements,
                } = &items[0]
                else {
                    panic!("expected first list item, got {:?}", items[0]);
                };
                assert_eq!(
                    attributes.get().get("class").map(|value| value.as_ref()),
                    Some("first")
                );
                assert_eq!(element_text(elements), "Alpha");

                let ListItem::Elements { elements, .. } = &items[1] else {
                    panic!("expected second list item, got {:?}", items[1]);
                };
                assert_eq!(element_text(elements), "Beta");
            },
        );
    }

    #[test]
    fn wikidot_list_item_drops_blank_line_between_adjacent_blocks() {
        let source = "[[ul]]\n[[li]]\n[[div class=\"a\"]]\nA\n[[/div]]\n\n[[div class=\"b\"]]\nB\n[[/div]]\n[[/li]]\n[[/ul]]";
        with_parse(source, |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice()
            else {
                panic!("expected Wikidot list and trailing break, got {tree:?}");
            };
            let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                panic!("expected one list item, got {items:?}");
            };
            let [
                Element::Container(first),
                Element::Container(second),
                Element::LineBreak,
            ] = elements.as_slice()
            else {
                panic!(
                    "expected adjacent block elements and a terminal break, got {elements:?}"
                );
            };
            assert_eq!(first.ctype(), ContainerType::Div);
            assert_eq!(second.ctype(), ContainerType::Div);
        });

        with_parse_layout(source, Layout::Wikijump, |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { items, .. }] = tree.as_slice() else {
                panic!("expected Wikijump list, got {tree:?}");
            };
            let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                panic!("expected one Wikijump list item, got {items:?}");
            };
            assert!(matches!(
                elements.as_slice(),
                [
                    Element::Container(_),
                    Element::LineBreak,
                    Element::Container(_),
                    ..
                ]
            ));
        });
    }

    #[test]
    fn ordered_block_list_accepts_nested_sublist() {
        with_parse(
            r#"[[ol]]
[[li]]Parent[[/li]]
[[ul]]
[[li]]Child[[/li]]
[[/ul]]
[[/ol]]"#,
            |tree, errors| {
                assert!(errors.is_empty(), "{errors:?}");
                let [Element::List { ltype, items, .. }, Element::LineBreak] =
                    tree.as_slice()
                else {
                    panic!("expected one ordered list, got {tree:?}");
                };

                assert_eq!(*ltype, ListType::Numbered);
                assert_eq!(items.len(), 1);
                let ListItem::Elements { elements, .. } = &items[0] else {
                    panic!("expected parent item, got {:?}", items[0]);
                };
                assert_eq!(element_text(elements), "Parent");

                let Some(element @ Element::List { .. }) = elements.last() else {
                    panic!("expected nested sublist in parent item, got {elements:?}");
                };
                let Element::List {
                    ltype,
                    attributes,
                    items,
                    ..
                } = element
                else {
                    panic!("expected nested list element, got {element:?}");
                };

                assert_eq!(*ltype, ListType::Bullet);
                assert!(attributes.get().is_empty());
                let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                    panic!("expected one nested list item, got {items:?}");
                };
                assert_eq!(element_text(elements), "Child");
            },
        );
    }

    #[test]
    fn scored_list_keeps_nested_list_attached_after_literal_recovery() {
        with_parse(
            concat!(
                "[[ul_]]\n",
                "[[li_]]\n",
                "Parent\n",
                "[[/li]]\n",
                "[[ul]]\n",
                "[[li]]Child[[/li]]\n",
                "[[/ul]]\n",
                "[[/ul_]]",
            ),
            |tree, errors| {
                assert!(!errors.is_empty());
                let [Element::List { items, .. }] = tree.as_slice() else {
                    panic!("expected one list, got {tree:?}");
                };
                let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                    panic!("expected one synthetic parent item, got {items:?}");
                };
                assert!(!elements.iter().any(|element| {
                    matches!(
                        element,
                        Element::Container(container)
                            if container.ctype() == ContainerType::Paragraph
                    )
                }));
                let Some(items) = elements.iter().find_map(|element| match element {
                    Element::List { items, .. } => Some(items),
                    _ => None,
                }) else {
                    panic!(
                        "expected nested list attached to parent item, got {elements:?}"
                    );
                };
                let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                    panic!("expected one nested list item, got {items:?}");
                };
                assert_eq!(element_text(elements), "Child");
            },
        );
    }

    #[test]
    fn scored_block_keeps_terminal_line_break() {
        with_parse(
            r#"[[ul_]]
[[li]]
Alpha
[[/li]]
[[/ul]]"#,
            |tree, errors| {
                assert!(errors.is_empty(), "{errors:?}");
                let [Element::List { items, .. }] = tree.as_slice() else {
                    panic!("expected one list, got {tree:?}");
                };
                let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                    panic!("expected one list item, got {items:?}");
                };

                assert_eq!(element_text(elements), "Alpha");
                assert_eq!(
                    elements
                        .iter()
                        .filter(|element| matches!(element, Element::LineBreak))
                        .count(),
                    1,
                );
                assert!(matches!(elements.last(), Some(Element::LineBreak)));
            },
        );
    }

    #[test]
    fn wikidot_scored_item_preserves_a_terminal_inline_raw_line_break() {
        let source = concat!(
            "[[ul_]]\n",
            "[[li]]\n",
            "Alpha\n",
            "@@ @@\n",
            "[[/li]]\n",
            "[[/ul]]",
        );
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            html,
            concat!(
                "<ul>\n",
                "<li>Alpha<br />\n",
                r#"<span style="white-space: pre-wrap;">&#32;</span><br />"#,
                "</li>\n",
                "</ul>",
            ),
        );
    }

    #[test]
    fn empty_block_list_becomes_a_trailing_line_break_like_wikidot() {
        for input in [
            "[[ul]][[/ul]]",
            "[[ul]]\n[[/ul]]",
            "[[ul]]   [[/ul]]",
            "[[ul]]\n \n[[/ul]]",
        ] {
            with_parse(input, |tree, errors| {
                assert!(errors.is_empty(), "{input:?}: {errors:?}");
                assert_eq!(tree, [Element::LineBreak], "{input:?}");
            });
        }
    }

    #[test]
    fn block_list_wraps_bare_body_like_wikidot() {
        with_parse("[[ul]]_[[/ul]]", |tree, errors| {
            assert!(errors.is_empty(), "{errors:#?}");
            let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice()
            else {
                panic!("expected one list, got {tree:?}");
            };
            let [
                ListItem::Elements {
                    elements,
                    attributes,
                },
            ] = items.as_slice()
            else {
                panic!("expected one synthetic item, got {items:?}");
            };
            assert_eq!(element_text(elements), "_");
            assert_eq!(
                attributes.get().get("style").map(|value| value.as_ref()),
                Some("list-style: none"),
            );
        });
    }

    #[test]
    fn wikidot_rejects_spaced_and_scored_list_closers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for input in [
            "[[ul]]\n[[li]]spaced[[/li ]]\n[[/ul ]]",
            "[[ul_]]\n[[li_]]\ntext\n[[/li_]]\n[[/ul_]]",
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(!html.contains("<ul>"), "{input:?}: {html}");
            assert!(html.contains("[[ul"), "{input:?}: {html}");
        }
    }

    fn render_wikidot(input: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut input = input.to_owned();
        crate::preprocess_for_layout(&mut input, settings.layout);
        let tokenization = crate::tokenize(&input);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn blank_separated_item_runs_are_paragraphs_at_document_end() {
        let html = render_wikidot("[[ul]]\n[[li]]\nfirst\n\nsecond\n[[/li]]\n[[/ul]]");
        assert!(html.contains("<li>first\n<p>second<br /></p>"), "{html}");
        assert!(!html.contains("firstsecond"), "{html}");
    }

    #[test]
    fn uppercase_ordered_list_renders_unordered_and_stays_unclosed() {
        let html = render_wikidot("[[OL]]\n[[li]]a[[/li]]\n[[/OL]]");
        assert!(html.starts_with("<ul>"), "{html}");
        assert!(!html.contains("</ul>"), "{html}");
        assert!(html.contains("<li>a"), "{html}");
    }

    #[test]
    fn uppercase_cross_type_closer_closes_lowercase_list() {
        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/OL]]");
        assert_eq!(html, "<ul>\n<li>a</li>\n</ul><br />\n");

        let html = render_wikidot("[[ol]]\n[[li]]a[[/li]]\n[[/UL]]");
        assert_eq!(html, "<ol>\n<li>a</li>\n</ol><br />\n");

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ol]]");
        assert_eq!(html, "<ul>\n<li>a</li>\n</ul><br />\n");

        let html = render_wikidot("[[ol]]\n[[li]]a[[/li]]\n[[/ul]]");
        assert_eq!(html, "<ol>\n<li>a</li>\n</ol><br />\n");
    }

    #[test]
    fn uppercase_list_opener_stays_unclosed_with_trailing_break() {
        let absorbed =
            render_wikidot("[[UL]]\n[[LI]]A[[/LI]]\n[[LI]]B[[/LI]]\n[[/UL]]\n\nAFTER");
        assert_eq!(absorbed, "<ul>\n<li>A</li>\n<li>B<br />\nAFTER\n");

        let ol_eof = render_wikidot("[[OL]]\n[[LI]]Case[[/LI]]\n[[/OL]]");
        assert_eq!(ol_eof, "<ul>\n<li>Case<br />\n");

        let ul_lower_close = render_wikidot("[[UL]]\n[[LI]]Case[[/LI]]\n[[/ul]]");
        assert_eq!(ul_lower_close, "<ul>\n<li>Case<br />\n");
    }

    #[test]
    fn wikidot_li_blank_line_before_crossed_anchor_heading_keeps_paragraph() {
        let html = render_wikidot(concat!(
            "[[div]]\n",
            "[[ul]]\n",
            "[[li]]\n",
            "x\n",
            "[[a href=\"http://example.org\"]]\n",
            "\n",
            "[[a href=\"http://example.org\"]]\n",
            "+ h[[/div]]\n",
            "[[/a]]\n",
            "[[/a]]\n",
            "[[/li]]\n",
            "[[/ul]]\n",
            "[[/div]]",
        ));
        assert!(
            html.contains(
                "<p><a href=\"http://example.org\"></a></p>\n\
                 <h1 id=\"toc0\"><a href=\"http://example.org\"><span>h</span></a></h1>"
            ),
            "{html}",
        );
    }

    #[test]
    fn wikidot_li_blank_line_before_literal_inner_li_joins_with_break() {
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a\n\n[[li]]b[[/li]]\n[[/ul]]"),
            "<ul>\n<li>a<br />\n[[li]]b</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a\n\n[[li]]b\n\nc[[/li]]\n[[/ul]]"),
            "<ul>\n<li>a<br />\n[[li]]b\n<p>c</p>\n</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a\n\n[[div]]b[[/li]]\n[[/ul]]"),
            "<ul>\n<li>a\n<p>[[div]]b</p>\n</li>\n</ul><br />\n",
        );
    }

    #[test]
    fn raw_case_list_without_closer_or_with_cross_type_closer_forms_unclosed_list() {
        assert_eq!(
            render_wikidot("[[UL]]\n[[li]]x[[/li]]"),
            "<p>[[UL]]<br />\n[[li]]x[[/li]]</p>"
        );
        assert_eq!(
            render_wikidot("[[OL]]\n[[li]]x[[/li]]"),
            "<p>[[OL]]<br />\n[[li]]x[[/li]]</p>"
        );
        assert_eq!(
            render_wikidot("[[Ul]]\n[[li]]x[[/li]]"),
            "<p>[[Ul]]<br />\n[[li]]x[[/li]]</p>"
        );
        assert_eq!(
            render_wikidot("[[UL]]\n[[li]]x[[/li]]\n[[/ol]]"),
            "<ul>\n<li>x<br />\n"
        );
        assert_eq!(
            render_wikidot("[[UL]]\n[[li]]x[[/li]]\n[[/ol]]\n\nAFTER"),
            "<ul>\n<li>x<br />\nAFTER\n"
        );
        assert_eq!(
            render_wikidot("[[UL]]\n[[li]]x[[/li]]\nAFTER"),
            "<p>[[UL]]<br />\n[[li]]x[[/li]]<br />\nAFTER</p>"
        );
    }

    #[test]
    fn raw_case_multi_item_list_matches_php_reference() {
        assert_eq!(
            render_wikidot("[[UL]]\n[[li]]a[[/li]]\n[[li]]b[[/li]]\n[[/UL]]"),
            "<ul>\n<li>a</li>\n<li>b<br />\n"
        );
        assert_eq!(
            render_wikidot("[[OL]]\n[[li]]a[[/li]]\n[[li]]b[[/li]]\n[[/OL]]"),
            "<ul>\n<li>a</li>\n<li>b<br />\n"
        );
        assert_eq!(
            render_wikidot("[[Ul]]\n[[li]]a[[/li]]\n[[li]]b[[/li]]\n[[/Ul]]"),
            "<ul>\n<li>a</li>\n<li>b<br />\n"
        );
        assert_eq!(
            render_wikidot("[[UL]]\n[[li]]a[[/li]]\n[[li]]b[[/li]]"),
            "<p>[[UL]]<br />\n[[li]]a[[/li]]<br />\n[[li]]b[[/li]]</p>"
        );
    }

    #[test]
    fn malformed_scored_items_are_literal_only_in_wikidot_layout() {
        let source = concat!(
            "[[ul]]\n\n",
            "[[li_]]\nALPHA\n[[/li]]\n\n",
            "[[li_]]\n\nBETA\n\n[[/li]]\n",
            "[[li]]GAMMA[[/li]]\n\n",
            "[[li_]] DELTA [[/li]]\n\n",
            "[[/ul]]",
        );

        with_parse_layout(source, Layout::Wikidot, |tree, errors| {
            assert!(!errors.is_empty());
            let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice()
            else {
                panic!("expected Wikidot list and trailing break, got {tree:?}");
            };
            let [
                ListItem::Elements {
                    elements: malformed,
                    attributes,
                },
                ListItem::Elements {
                    elements: gamma, ..
                },
            ] = items.as_slice()
            else {
                panic!("expected two Wikidot items, got {items:?}");
            };
            assert_eq!(
                attributes.get().get("style").map(|value| value.as_ref()),
                Some("list-style: none"),
            );
            assert_eq!(
                malformed
                    .iter()
                    .filter(|element| {
                        matches!(
                            element,
                            Element::Container(container)
                                if container.ctype() == ContainerType::Paragraph
                        )
                    })
                    .count(),
                2,
            );
            assert_eq!(element_text(gamma), "GAMMA[[li_]] DELTA [[/li]]");
        });

        with_parse_layout(source, Layout::Wikijump, |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { items, .. }] = tree.as_slice() else {
                panic!("expected one Wikijump list, got {tree:?}");
            };
            assert_eq!(items.len(), 4);
            let text: Vec<_> = items
                .iter()
                .map(|item| match item {
                    ListItem::Elements { elements, .. } => element_text(elements),
                    ListItem::SubList { .. } => panic!("unexpected sublist"),
                })
                .collect();
            assert_eq!(text, ["ALPHA", "BETA", "GAMMA", "DELTA "]);
        });
    }

    #[test]
    fn multiline_item_newline_policy_is_wikidot_only() {
        let source = concat!(
            "[[ol]]\n",
            "[[li]]\nALPHA\n[[/li]]\n",
            "[[li]]\n\nBETA\n\n[[/li]]\n",
            "[[/ol]]",
        );

        with_parse_layout(source, Layout::Wikidot, |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice()
            else {
                panic!("expected Wikidot list and trailing break, got {tree:?}");
            };
            let [
                ListItem::Elements {
                    elements: alpha, ..
                },
                ListItem::Elements { elements: beta, .. },
            ] = items.as_slice()
            else {
                panic!("expected two Wikidot items, got {items:?}");
            };
            assert_eq!(alpha, &[text!("ALPHA"), Element::LineBreak]);
            assert_eq!(beta, &[text!("BETA")]);
        });

        with_parse_layout(source, Layout::Wikijump, |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { items, .. }] = tree.as_slice() else {
                panic!("expected one Wikijump list, got {tree:?}");
            };
            let [
                ListItem::Elements {
                    elements: alpha, ..
                },
                ListItem::Elements { elements: beta, .. },
            ] = items.as_slice()
            else {
                panic!("expected two Wikijump items, got {items:?}");
            };
            assert_eq!(alpha, &[text!("ALPHA")]);
            assert_eq!(
                beta,
                &[Element::LineBreak, text!("BETA"), Element::LineBreak],
            );
        });
    }

    #[test]
    fn nested_list_attachment_is_wikidot_only() {
        let source = "[[ol]][[li]]Parent[[/li]][[ul]][[li]]Child[[/li]][[/ul]][[/ol]]";

        with_parse_layout(source, Layout::Wikidot, |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { items, .. }, Element::LineBreak] = tree.as_slice()
            else {
                panic!("expected Wikidot list and trailing break, got {tree:?}");
            };
            let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                panic!("expected one Wikidot parent item, got {items:?}");
            };
            assert!(matches!(elements.last(), Some(Element::List { .. })));
        });

        with_parse_layout(source, Layout::Wikijump, |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::List { items, .. }] = tree.as_slice() else {
                panic!("expected one Wikijump list, got {tree:?}");
            };
            assert!(matches!(
                items.as_slice(),
                [ListItem::Elements { .. }, ListItem::SubList { .. }]
            ));
        });
    }

    #[test]
    fn blank_run_edge_controls_which_mid_runs_stay_bare() {
        let source = "first\n\nmiddle\n\nlast";

        let run_edge = |edge| {
            let mut pending = vec![
                Element::Text(Cow::Borrowed(&source[..5])),
                Element::LineBreak,
                Element::Text(Cow::Borrowed(&source[7..13])),
                Element::LineBreak,
                Element::Text(Cow::Borrowed(&source[15..])),
            ];
            wikidot_assemble_blank_runs(source, &mut pending, edge);
            pending
        };

        let first_bare = run_edge(BareRunEdge::First);
        assert!(matches!(first_bare[0], Element::Text(_)));
        assert!(matches!(
            first_bare.last(),
            Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph
        ));

        let last_bare = run_edge(BareRunEdge::Last);
        assert!(matches!(
            &last_bare[0],
            Element::Container(c) if c.ctype() == ContainerType::Paragraph
        ));
        assert!(matches!(last_bare.last(), Some(Element::Text(_))));

        let both_bare = run_edge(BareRunEdge::Both);
        assert!(matches!(both_bare[0], Element::Text(_)));
        assert!(
            matches!(both_bare[1], Element::Container(ref c) if c.ctype() == ContainerType::Paragraph)
        );
        assert!(matches!(both_bare.last(), Some(Element::Text(_))));
    }

    #[test]
    fn iftags_wrapping_explicit_list_item_emits_no_phantom_li() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "[[ul]]\n[[iftags -foo]]\n[[li]]hi[[/li]]\n[[/iftags]]\n[[/ul]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<ul>\n<li>hi</li>\n</ul><br />\n");
    }

    #[test]
    fn wikidot_underclosed_nested_explicit_list_pairs_outer_and_keeps_inner_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let repro = concat!(
            "[[div_ class=\"a\"]]\n",
            "[[ul]][[li class=\"b\"]][[ul]]_[[/ul]][[div class=\"c\"]]\n",
            "x[[/div]][[/div]][[div class=\"d\"]]",
        );
        assert_eq!(
            render(repro),
            concat!(
                "<div class=\"a\"><ul>\n",
                "<li style=\"list-style: none\">[[li class=&quot;b&quot;]][[ul]]_</li>\n",
                "</ul>\n",
                "<div class=\"c\"><p>x</p></div></div>\n",
                "[[div class=&quot;d&quot;]]",
            ),
        );
        assert_eq!(
            render("[[ul]][[ul]]_[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">[[ul]]_</li>\n</ul><br />\n",
        );
        assert_eq!(
            render("[[ol]][[ol]]_[[/ol]]"),
            "<ol>\n<li style=\"list-style: none\">[[ol]]_</li>\n</ol><br />\n",
        );
        assert_eq!(
            render("[[ul]][[li]]a[[/li]][[ul]]_[[/ul]][[/ul]]"),
            "<ul>\n<li>a\n<ul>\n<li style=\"list-style: none\">_</li>\n</ul>\n</li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_simple_table_immediately_in_explicit_list_keeps_first_row_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[[ul]]\n|| a || b ||\n|| c || d ||\n[[/ul]]"),
            concat!(
                "<ul>\n",
                "<li style=\"list-style: none\">|| a || b ||<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n",
                "</table></li>\n",
                "</ul>",
            ),
        );
        assert_eq!(
            render("[[ol]]\n|| a || b ||\n|| c || d ||\n[[/ol]]"),
            concat!(
                "<ol>\n",
                "<li style=\"list-style: none\">|| a || b ||<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n",
                "</table></li>\n",
                "</ol>",
            ),
        );
        assert_eq!(
            render("[[ul]]\n|| a || b ||\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">|| a || b ||</li>\n</ul><br />\n",
        );
        assert_eq!(
            render("[[ul]]\n\n|| a || b ||\n|| c || d ||\n[[/ul]]"),
            concat!(
                "<ul>\n",
                "<li style=\"list-style: none\">|| a || b ||<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n",
                "</table></li>\n",
                "</ul>",
            ),
        );
        assert_eq!(
            render("[[ul]]\nfoo\n|| a || b ||\n|| c || d ||\n[[/ul]]"),
            concat!(
                "<ul>\n",
                "<li style=\"list-style: none\">foo<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n",
                "<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n",
                "</table></li>\n",
                "</ul>",
            ),
        );
    }

    #[test]
    fn wikidot_explicit_list_blank_line_followers_match_php_reference() {
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div]]\nx\n[[/div]]"),
            "<ul>\n<li>a</li>\n</ul><div><p>x</p></div>",
        );
        assert_eq!(
            render_wikidot("[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\n[[div]]\nx\n[[/div]]"),
            "<ol>\n<li>a</li>\n</ol><div><p>x</p></div>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n\n[[div]]\nx\n[[/div]]"),
            "<ul>\n<li>a</li>\n</ul><div><p>x</p></div>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div class=\"x\"]]\nx\n[[/div]]",
            ),
            "<ul>\n<li>a</li>\n</ul><div class=\"x\"><p>x</p></div>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div]]\n+ h\n[[/div]]"),
            "<ul>\n<li>a</li>\n</ul><div><h1 id=\"toc0\"><span>h</span></h1></div>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div]]\n[[/div]]"),
            "<ul>\n<li>a</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div_]]\nx\n[[/div]]"),
            "<ul>\n<li>a</li>\n</ul><div>x</div>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div_]]\n+ h\n[[/div]]"),
            "<ul>\n<li>a</li>\n</ul><div><h1 id=\"toc0\"><span>h</span></h1></div>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]",
            ),
            "<ul>\n<li>a</li>\n</ul><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]",
            ),
            "<ul>\n<li>a</li>\n</ul><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]",
            ),
            "<ul>\n<li>a</li>\n</ul><br />\n<ul>\n<li>b</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[div]]\nx\n[[/div]]"),
            "<ul>\n<li>a</li>\n</ul><br />\n<div><p>x</p></div>",
        );
    }

    #[test]
    fn wikidot_explicit_list_no_li_blank_runs_match_php_reference() {
        // Scored `[[ul_]]`/`[[ol_]]` and nested list-free `[[ul]]` follow the same
        // blank-run assembly as root `[[ul]]`/`[[ol]]` (matching PHP snapshot-133).
        assert_eq!(
            render_wikidot("[[ul]]\nfirst\n\nsecond\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">firstsecond</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\nfirst\n\nsecond\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">firstsecond</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ol_]]\nfirst\n\nsecond\n[[/ol]]"),
            "<ol>\n<li style=\"list-style: none\">firstsecond</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\na\n\nb\n\nc\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">a\n<p>b</p>\nc</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ol_]]\na\n\nb\n\nc\n[[/ol]]"),
            "<ol>\n<li style=\"list-style: none\">a\n<p>b</p>\nc</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\n* x\n\nfirst\n\nsecond\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ul>\n<li>x</li>\n</ul>\n\n<p>first</p>\nsecond</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\nfirst\n\nsecond\n\n* x\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">first\n<p>second</p>\n\n<ul>\n<li>x</li>\n</ul>\n</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ol]]\n[[ul]]\nfirst\n\nsecond\n[[/ul]]\n[[/ol]]"),
            "<ol>\n<li style=\"list-style: none; display: inline\">\n<ul>\n<li style=\"list-style: none\">firstsecond</li>\n</ul>\n</li>\n</ol><br />\n",
        );
    }

    #[test]
    fn wikidot_uppercase_explicit_list_trailing_whitespace_matches_php_reference() {
        assert_eq!(
            render_wikidot("[[UL]]\n[[LI]]x[[/LI]]\n[[/UL]]"),
            "<ul>\n<li>x<br />\n",
        );
        assert_eq!(
            render_wikidot("[[OL]]\n[[LI]]x[[/LI]]\n[[/OL]]"),
            "<ul>\n<li>x<br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[LI]]x[[/LI]]\n[[/ul]]"),
            "<ul>\n<li>x</li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_explicit_list_closer_on_native_item_line_omits_post_break() {
        assert_eq!(
            render_wikidot("[[ul]][[li]]//a\n* b//[[/li]][[/ul]]"),
            "<ul>\n<li>//a\n<ul>\n<li>b//</li>\n</ul>\n</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ul]][[li]]//a//[[/li]][[/ul]]"),
            "<ul>\n<li><em>a</em></li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_scored_explicit_list_li_blankline_and_nested_scored_list() {
        assert_eq!(
            render_wikidot("[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]"),
            "<ul>\n<li>ab</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]"),
            "<ul>\n<li>a\n<p>b</p>\n</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]\nouter\n[[ol_]]\n[[li]]inner[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]",
            ),
            "<ul>\n<li>outer\n<ol>\n<li>inner</li>\n</ol>\n</li>\n</ul>",
        );
        let unscored = render_wikidot(
            "[[ul]]\n[[li]]\nouter\n[[ol]]\n[[li]]inner[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]",
        );
        assert!(unscored.contains("outer<br />"), "{unscored}");
        assert!(
            unscored.contains("<ol>\n<li>inner</li>\n</ol>"),
            "{unscored}"
        );
    }

    #[test]
    fn wikidot_nested_scored_list_with_literal_li_closes_enclosing_li_before_blockquote()
    {
        assert_eq!(
            render_wikidot(
                "[[ul]][[li]]\n[[ul_]][[li_]]a[[/li]]\n[[li_]]b[[/li]][[/ul]]\n> q[[/li]][[/ul]]",
            ),
            "<ul>\n<li>\n<ul>\n<li style=\"list-style: none\">[[li_]]a[[li_]]b[[/li]]</li>\n</ul>\n<blockquote>q[[/li]]</blockquote></li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ol]][[li]]\n[[ol_]][[li_]]a[[/li]]\n[[li_]]b[[/li]][[/ol]]\n> q[[/li]][[/ol]]",
            ),
            "<ol>\n<li>\n<ol>\n<li style=\"list-style: none\">[[li_]]a[[li_]]b[[/li]]</li>\n</ol>\n<blockquote>q[[/li]]</blockquote></li>\n</ol><br />\n",
        );
    }

    #[test]
    fn wikidot_explicit_li_leading_space_break_and_pipe_row_parity() {
        // #292: `[[li]] \n` preserves leading `<br />` inside `<li>`; direct `\n` and
        // leading blank lines still strip it.
        assert_eq!(
            render_wikidot("[[ol_]]\n[[li]] \n//x//[[/li]]\n[[/ol]]"),
            "<ol>\n<li><br />\n<em>x</em></li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]] \n//x//[[/li]]\n[[/ul]]"),
            "<ul>\n<li><br />\n<em>x</em></li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ol_]]\n[[li]]\n//x//[[/li]]\n[[/ol]]"),
            "<ol>\n<li><em>x</em></li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[div]]\n[[ul]]\n[[li]]\n\nx[[/li]]\n[[/ul]]\n[[/div]]"),
            "<div><ul>\n<li>x</li>\n</ul></div>",
        );

        // #294: literal `||a||b||` glued after scored `[[a_]]` stays literal and keeps
        // its trailing `<br />`; line-anchored `||a||b||` in a root `[[li]]` drops it.
        assert_eq!(
            render_wikidot(
                "[[ol]]\n[[li]]\n[[a_ href=\"#x\"]]\t\ntheta[[/a]]\n||a||b||\n[[/li]][[/ol]]",
            ),
            "<ol>\n<li><a href=\"#x\">theta</a>||a||b||<br /></li>\n</ol><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n[[a_ href=\"#x\"]]\t\ntheta[[/a]]\n||a||b||\n[[/li]][[/ul]]",
            ),
            "<ul>\n<li><a href=\"#x\">theta</a>||a||b||<br /></li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ol]]\n[[li]]\n||a||b||\n[[/li]][[/ol]]"),
            "<ol>\n<li>||a||b||<br /></li>\n</ol><br />\n",
        );

        // #295 control + live-verified REFCORR256 #695: unscored `[[ul]]` keeps
        // `<p>` around rejected `[[table]]`; valid table cell with scored
        // `[[ul_]]` after plain prose omits `<br />`.
        assert_eq!(
            render_wikidot(
                "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]  \n\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]",
            ),
            "<p>[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]</p><ul>\n<li>x</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[table]]\n[[row]][[cell]]\nlead\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
            ),
            "<table>\n<tr>\n<td>lead<ul>\n<li>x</li>\n</ul></td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_refcorr157_pipe_table_literal_li_nested_close_and_blank_parity() {
        // #305: literal unclosed `[[li]]`/`[[li_]]` after pipe-table `[[/li]]`
        // inside scored `[[ol_]]`/`[[ul_]]` stays bare at EOF and wraps in `<p>`
        // when prose follows the list.
        assert_eq!(
            render_wikidot("[[ol_]]\n[[li]]a\n||b||c||\n[[/li]]\n\n[[li]] \nd\n[[/ol]]"),
            "<ol>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>[[li]]<br />\nd</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[ol_]]\n[[li]]a\n||b||c||\n[[/li]]\n[[li]] \nd\n[[/ol]]"),
            "<ol>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>[[li]]<br />\nd</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a\n||b||c||\n[[/li]]\n[[li_]] x\n[[/ul]]\ntail"
            ),
            "<ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>\n<p>[[li_]] x</p>\n</li>\n</ul>\ntail",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a\n||b||c||\n[[/li]]\n\n[[li_]] x\n[[/ul]]\ntail"
            ),
            "<ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>\n<p>[[li_]] x</p>\n</li>\n</ul>\ntail",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\n[[li]]a\n||b||c||\n[[/li]]\n[[li_]] x\n[[/ul]]"),
            "<ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>[[li_]] x</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a\n||b||c||\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>a<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table></li>\n</ul><br />\n",
        );

        // #310: nested unscored `[[ul]]` with literal `[[li_]]b[[/li]]` closes
        // the enclosing `[[li]]`, leaving the outer `[[/li]]` literal after `</ul>`.
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n[[ul]]\n[[li_]]b[[/li]]\n[[/ul]][[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>\n<ul>\n<li style=\"list-style: none\">[[li_]]b</li>\n</ul>\n[[/li]]</li>\n</ul><br />\n",
        );

        // #312: blank line after literal `[[/li]]` before unclosed `[[li]]` is consumed
        // without emitting a spurious `<br />`.
        assert_eq!(
            render_wikidot(
                "[[ol]]\n[[li]]a[[/li]]\n\n[[li_]]b[[/li]]\n\n[[li]] \nx\n[[/ol]]"
            ),
            "<ol>\n<li>a[[li_]]b[[/li]][[li]]<br />\nx</li>\n</ol><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ol]]\n[[li]]a[[/li]]\n\n[[li_]]b[[/li]]\n\n[[li]]c[[/li]]\n[[/ol]]"
            ),
            "<ol>\n<li>a[[li_]]b[[/li]]</li>\n<li>c</li>\n</ol><br />\n",
        );
    }

    #[test]
    fn wikidot_refcorr159_scored_inline_lead_and_size_span_nested_li_parity() {
        // #303: scored root `[[ol_]]` joins preceding inline Size/Span/Anchor bare.
        assert_eq!(
            render_wikidot(
                "@@ @<lead>@ @@  \n\n[[size 1.2em]]b[[/size]]  \n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]"
            ),
            "<span style=\"font-size:1.2em;\">b</span><ol>\n<li>a</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[span]]b[[/span]]\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]"),
            "<span>b</span><ol>\n<li>a</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"#x\"]]b[[/a]]\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]"
            ),
            "<a href=\"#x\">b</a><ol>\n<li>a</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[size 1.2em]]b[[/size]]\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]"),
            "<span style=\"font-size:1.2em;\">b</span><br />\n<ol>\n<li>a</li>\n</ol><br />\n",
        );

        // #311: `[[size]]`/`[[span]]` wrapping `[[ol]]` with `[[li]] \ny\n\n[[li]]a[[/li]]`
        // keeps `<br /><br />` before `<p>`, while plain scored `[[ol_]]` glues `y[[li]]a`.
        assert_eq!(
            render_wikidot(
                "[[size 120%]]\n\n[[ol]]\n[[li]] \ny\n\n[[li]]a[[/li]]\n[[/ol]] [[/size]]"
            ),
            "<ol>\n<li><span style=\"font-size:120%;\"><br />\ny<br />\n<br /></span>\n<p><span style=\"font-size:120%;\">[[li]]a</span></p>\n</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[span]]\n\n[[ol]]\n[[li]] \ny\n\n[[li]]a[[/li]]\n[[/ol]] [[/span]]"
            ),
            "<ol>\n<li><span><br />\ny<br />\n<br /></span>\n<p><span>[[li]]a</span></p>\n</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[size 120%]]\n\n[[ol]]\n[[li]] \ny\n\na[[/li]]\n[[/ol]] [[/size]]"
            ),
            "<ol>\n<li><span style=\"font-size:120%;\"><br />\ny<br />\n<br /></span>\n<p><span style=\"font-size:120%;\">a</span></p>\n</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("[[ol_]]\n[[li]] \ny\n\n[[li]]a[[/li]]\n[[/ol]]"),
            "<ol>\n<li><br />\ny[[li]]a</li>\n</ol>",
        );
    }

    #[test]
    fn wikidot_refcorr161_and_163_explicit_list_parity() {
        // refcorr161 #321: pre-first-[[li]] [[li_]] prefix wrapping and pipe-table truncation
        assert_eq!(
            render_wikidot("[[ul]]\n[[li_]]a\n\nb\n\n[[li]]c[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">[[li_]]ab</li>\n<li>c</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li_]]\n||a||b||\n[[li]]c[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n",
        );

        // refcorr161 #322: unscored `[[ul]] ` keeps leading `<br />` inside none-styled item,
        // while scored `[[ul_]] ` omits it.
        assert_eq!(
            render_wikidot("[[ul]] \n[[li_]]\nx\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\"><br />\n[[li_]]<br />\nx<br />\n[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul_]] \n[[li_]]\nx\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">[[li_]]<br />\nx<br />\n[[/li]]</li>\n</ul>",
        );

        // refcorr161 #324: scored `[[ul_]]` neutralizes mid-list `[[li_]]` pipe tables and
        // preserves `<br />` between neutralized lines; unscored `[[ul]]` truncates.
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c|| [[/li]]\n\n[[li]] d[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n||a||b||<br />\n||c|| [[/li]]</li>\n<li>d</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c||\n\n[[li]] d[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n||a||b||<br />\n||c||</li>\n<li>d</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\n[[li]]\na\n[[/li]]\n\n[[li_]]\n||a||b||\n[[/ul]]"),
            "<ul>\n<li>a<br />\n[[li_]]<br />\n||a||b||</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c|| [[/li]]\n\n[[li]] d[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n<tr>\n<td>c</td>\n</tr>\n</table>\n",
        );

        // refcorr161 #325: pipe table directly after `[[li]] \n` forms a table with leading `<br />`
        assert_eq!(
            render_wikidot("[[ol]]\n[[li]] \n||a||b||\ny\n[[/li]]\n[[/ol]]"),
            "<ol>\n<li><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>y<br /></li>\n</ol><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ol]]\n[[li]] \n||a||b @@ @<x\ny>@ @@|| [[/li]]\n[[/ol]]"),
            "<ol>\n<li><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>y&gt;@ @@||</li>\n</ol><br />\n",
        );

        // refcorr163 #318: unscored `[[ul]]`/`[[ol]]` before `[[/footnote]]` keeps trailing `<br />`,
        // while scored `[[ul_]]` omits it.
        assert!(
            render_wikidot(
                "a[[footnote]]\n[[ul]]\n[[li]]fi[[/li]]\n[[/ul]]\n[[/footnote]]"
            )
            .contains("<ul>\n<li>fi</li>\n</ul><br />\n</div>")
        );
        assert!(
            render_wikidot(
                "a[[footnote]]\n[[ol]]\n[[li]]fi[[/li]]\n[[/ol]]\n[[/footnote]]"
            )
            .contains("<ol>\n<li>fi</li>\n</ol><br />\n</div>")
        );
        assert!(
            render_wikidot(
                "a[[footnote]]\n[[ul_]]\n[[li]]fi[[/li]]\n[[/ul]]\n[[/footnote]]"
            )
            .contains("<ul>\n<li>fi</li>\n</ul></div>")
        );

        // refcorr163 #320: blank line after literal `[[/li]]` before `[[li_ ...]]` stays literal
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li_ class=\"i\"]]a\n[[/li]]\n\n[[li_ class=\"i\"]]b\n[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li style=\"list-style: none\">[[li_ class=&quot;i&quot;]]a<br />\n[[/li]][[li_ class=&quot;i&quot;]]b<br />\n[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ol]]\n[[li_ class=\"i\"]]a\n[[/li]]  \n\n[[li_ class=\"i\"]]b\n[[/li]]\n[[/ol]]"
            ),
            "<ol>\n<li style=\"list-style: none\">[[li_ class=&quot;i&quot;]]a<br />\n[[/li]][[li_ class=&quot;i&quot;]]b<br />\n[[/li]]</li>\n</ol><br />\n",
        );
    }

    #[test]
    fn wikidot_refcorr165_explicit_list_parity() {
        // refcorr165 #337: blank line after explicit `[[/ul]]`/`[[/ol]]` before
        // early-tokenized inline constructs (`@<raw>@`, `@@raw@@`, `[[span]]`, `[[a]]`)
        // emits `<br />` for unscored lists and stays bare for scored lists without `<p>`.
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n@<raw>@"),
            "<ul>\n<li>a</li>\n</ul><br />\n<span style=\"white-space: pre-wrap;\">raw</span>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n@@raw@@"),
            "<ul>\n<li>a</li>\n</ul><br />\n<span style=\"white-space: pre-wrap;\">raw</span>",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n@<raw>@"),
            "<ul>\n<li>a</li>\n</ul><span style=\"white-space: pre-wrap;\">raw</span>",
        );
        assert_eq!(
            render_wikidot("[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\n@<raw>@"),
            "<ol>\n<li>a</li>\n</ol><br />\n<span style=\"white-space: pre-wrap;\">raw</span>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[span]]s[[/span]]"),
            "<ul>\n<li>a</li>\n</ul><br />\n<span>s</span>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[a href=\"#x\"]]lnk[[/a]]"
            ),
            "<ul>\n<li>a</li>\n</ul><br />\n<a href=\"#x\">lnk</a>",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n@<raw>@"),
            "<ul>\n<li>a</li>\n</ul><span style=\"white-space: pre-wrap;\">raw</span>",
        );

        // refcorr165 #338: blank line inside same-line root `[[li]]` collapses the
        // final inline segment when no enclosing container or trailing blank line +
        // content follows, while keeping middle segments wrapped in `<p>...</p>`.
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li><strong>b</strong>beta<br /></li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a\n\nbeta\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>abeta<br /></li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a\n\nbeta\n\ngamma\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>a\n<p>beta</p>\ngamma<br /></li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]**b**\n\nbeta[[/li]]\n[[/ul]]"),
            "<ul>\n<li><strong>b</strong>beta</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[div]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/div]]"
            ),
            "<div><ul>\n<li><strong>b</strong>\n<p>beta<br /></p>\n</li>\n</ul></div>",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li><strong>b</strong>beta<br /></li>\n</ul>",
        );
        // Controls: enclosing containers (`[[note]]`, `[[collapsible]]`, `[[span]]`,
        // `[[size]]`), leading newline after `[[li]]`, and trailing blank line + content
        // keep the final segment wrapped in `<p>...</p>`.
        assert!(
            render_wikidot(
                "[[note]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/note]]"
            )
            .contains("<li><strong>b</strong>\n<p>beta<br /></p>\n</li>")
        );
        assert!(
            render_wikidot(
                "[[collapsible]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/collapsible]]"
            )
            .contains("<li><strong>b</strong>\n<p>beta<br /></p>\n</li>")
        );
        assert!(
            render_wikidot(
                "[[span]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/span]]"
            )
            .contains("<p><span>beta<br /></span></p>")
        );
        assert!(
            render_wikidot(
                "[[size 120%]]\n[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n[[/size]]"
            )
            .contains("<p><span style=\"font-size:120%;\">beta<br /></span></p>")
        );
        assert!(
            render_wikidot("[[ul]]\n[[li]]\n**b**\n\nbeta\n[[/li]]\n[[/ul]]")
                .contains("<li><strong>b</strong>\n<p>beta<br /></p>\n</li>")
        );
        assert!(
            render_wikidot("[[ul]]\n[[li]]**b**\n\nbeta\n[[/li]]\n[[/ul]]\n\nafter")
                .contains("<li><strong>b</strong>\n<p>beta<br /></p>\n</li>")
        );
    }

    #[test]
    fn wikidot_refcorr168_explicit_list_and_pipe_table_parity() {
        // refcorr168 #343: preserve <br /> after non-empty loose text before unscored nested list.
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a\n[[code]]\nx\n[[/code]]\n\nb[[/li]]\n[[li_]]c\n[[ol]]\n[[li]]d[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>a<div class=\"code\">\n<pre><code>x</code></pre></div>b[[li_]]c<br />\n\n<ol>\n<li>d</li>\n</ol>\n[[/li]]</li>\n</ul>",
        );

        // refcorr168 #345: terminated pipe tables inside scored [[ol_]]/[[ul_]] loose text parse
        // as <table> without injecting <br /> before trailing loose text.
        assert_eq!(
            render_wikidot(
                "[[ol_]]\n[[li]]a[[/li]]\n[[li_]]\n|| x || @<y\nz>@ ||\n[[/li]]\n[[/ol]]"
            ),
            "<ol>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n</tr>\n</table>z&gt;@ ||<br />\n[[/li]]</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a[[/li]]\n[[li_]]\n|| x || @<y\nz>@ ||\n[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n</tr>\n</table>z&gt;@ ||<br />\n[[/li]]</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "[[ol_]]\n[[li]]a[[/li]]\n[[li_]]\n|| x || y ||\n[[/li]]\n[[/ol]]"
            ),
            "<ol>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table>[[/li]]</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a[[/li]]\n[[li_]]\n|| x || y ||\nz\n[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table>z<br />\n[[/li]]</li>\n</ul>",
        );

        // refcorr168 #346: unscored [[/ul]] immediately before [[collapsible]] keeps <br />,
        // while blank-separated and scored [[ul_]] omit it.
        assert!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[collapsible show=\"+ M\"]]\nb\n[[/collapsible]]"
            )
            .starts_with("<ul>\n<li>a</li>\n</ul><br />\n<div class=\"collapsible-block\">")
        );
        assert!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[collapsible show=\"+ M\"]]\nb\n[[/collapsible]]"
            )
            .starts_with("<ul>\n<li>a</li>\n</ul><div class=\"collapsible-block\">")
        );
        assert!(
            render_wikidot(
                "[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n[[collapsible show=\"+ M\"]]\nb\n[[/collapsible]]"
            )
            .starts_with("<ul>\n<li>a</li>\n</ul><div class=\"collapsible-block\">")
        );

        // refcorr168 #349: blank-line paragraph crossing [[/li]] joins the first loose run
        // into <p>...</p> and leaves the trailing run after the blank line bare.
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]**bold**\n\n//italic//[[/li]]\n[[li_]]x\n\ny[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li><strong>bold</strong>\n<p><em>italic</em>[[li_]]x</p>\ny[[/li]]</li>\n</ul><br />\n",
        );

        // refcorr168 #354: mid-line `x [[ol]] y` before unmatched [[ol]] keeps bare lead + <br />,
        // while `before [[ul]]...[[/ul]]` at EOF suppresses trailing <br />.
        assert_eq!(
            render_wikidot("x [[ol]] y\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]"),
            "x<ol>\n<li style=\"list-style: none\">y<br />\n[[ol]]</li>\n<li>a</li>\n</ol><br />\n",
        );
        assert_eq!(
            render_wikidot("before [[ul]][[li]]a[[/li]][[/ul]]"),
            "<p>before</p><ul>\n<li>a</li>\n</ul>",
        );

        // refcorr168 #355: unmatched nested [[ol]] inside outer [[ul]][[li]] stays literal
        // instead of consuming the enclosing [[ol]] closer.
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\nx [[ol]] y\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>x\n<ol>\n<li style=\"list-style: none\">y<br />\n[[ol]]</li>\n<li>a</li>\n</ol>\n</li>\n</ul><br />\n",
        );

        // refcorr168 #356: trailing same-line text after blockquote inside [[li]] stays bare
        // without <p>, while leading-newline multi-paragraph [[li]] control keeps <p>b<br /></p>.
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n> a [[li]] b\n[[/li]]\n[[li]]c[[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li><blockquote><p>a [[li]] b</p></blockquote>[[/li]]<br />\n[[li]]c</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]\na\n\nb\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>a\n<p>b<br /></p>\n</li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_historical_explicit_list_and_crossed_collapsible_parity() {
        // refcorr123 #178: a crossed [[collapsible]] opening inside [[ul]]/[[ol]]
        // without closing before [[/ul]]/[[/ol]] uses `list-style: none; display: inline`,
        // while an uncrossed [[collapsible]] closed inside the list keeps `list-style: none`.
        let crossed_ul =
            render_wikidot("[[ul]][[collapsible]][[li]]a[[/ul]][[/li]][[/collapsible]]");
        assert!(
            crossed_ul.starts_with(
                "<ul>\n<li style=\"list-style: none; display: inline\"><div class=\"collapsible-block\">"
            ),
            "unexpected crossed ul+collapsible HTML: {crossed_ul:?}",
        );
        assert!(
            crossed_ul.contains("<p>[[li]]a</p>")
                && crossed_ul.ends_with("</ul>\n[[/li]]"),
            "unexpected crossed ul+collapsible tail: {crossed_ul:?}",
        );

        let crossed_ol =
            render_wikidot("[[ol]][[collapsible]][[li]]a[[/ol]][[/li]][[/collapsible]]");
        assert!(
            crossed_ol.starts_with(
                "<ol>\n<li style=\"list-style: none; display: inline\"><div class=\"collapsible-block\">"
            ),
            "unexpected crossed ol+collapsible HTML: {crossed_ol:?}",
        );

        let crossed_no_li =
            render_wikidot("[[ul]][[collapsible]]a[[/ul]][[/collapsible]]");
        assert!(
            crossed_no_li.starts_with(
                "<ul>\n<li style=\"list-style: none; display: inline\"><div class=\"collapsible-block\">"
            ),
            "unexpected crossed ul+collapsible without li HTML: {crossed_no_li:?}",
        );

        let uncrossed_ul =
            render_wikidot("[[ul]][[collapsible]]a[[/collapsible]][[/ul]]");
        assert!(
            uncrossed_ul.starts_with(
                "<ul>\n<li style=\"list-style: none\"><div class=\"collapsible-block\">"
            ),
            "unexpected uncrossed ul+collapsible HTML: {uncrossed_ul:?}",
        );

        // refcorr86 (superseded by refcorr87/refcorr100) live-verified controls:
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\ntail\n[[/ul]]"),
            "<ul>\n<li>atail</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\nfirst\n\nsecond\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">firstsecond</li>\n</ul><br />\n",
        );

        // refcorr94/refcorr95 live-verified controls:
        assert_eq!(
            render_wikidot("before [[ul]][[li]]a[[/li]][[/ul]]"),
            "<p>before</p><ul>\n<li>a</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "before [[ul]]\n[[li]]\n[[code]]\nx\n[[/code]]\n[[/li]]\n[[/ul]] after"
            ),
            "before<ul>\n<li><div class=\"code\">\n<pre><code>x</code></pre></div><br /></li>\n</ul>\nafter",
        );
    }

    #[test]
    fn wikidot_refcorr170_explicit_list_parity() {
        // refcorr170 #360: mid-line prose before scored [[ul_]] at EOF stays bare;
        // unscored [[ul]] control wraps in <p>.
        assert_eq!(
            render_wikidot("pre [[ul_]]\n[[li]]a[[/li]]\n[[/ul]]"),
            "pre<ul>\n<li>a</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("before [[ul]][[li]]a[[/li]][[/ul]]"),
            "<p>before</p><ul>\n<li>a</li>\n</ul>",
        );

        // refcorr170 #361: blockquote pipe table inside scored [[ul_]] omits spurious <br />.
        assert_eq!(
            render_wikidot("[[ul_]]\n[[li_]]a\n> || x || y ||\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">[[li_]]a<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table></blockquote>[[/li]]</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("> || x || y ||"),
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table></blockquote>",
        );

        // refcorr170 #362: [[/li]] inside a nested explicit list after a prior closed [[li]]
        // closes the enclosing [[li]], collapses blank breaks under scored outer [[ul_]],
        // trims trailing space before nested <ol>, and leaves the outer [[/li]] literal.
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a [[ol]][[li]]sub1[[/li]][[li_]]sub2\n\nafter[[/li]][[/ol]][[/li]]\n[[/ul]]"
            ),
            "<ul>\n<li>a\n<ol>\n<li>sub1[[li_]]sub2after</li>\n</ol>\n[[/li]]</li>\n</ul>",
        );

        // refcorr170 #366: valid [[table]]...[[/table]] before [[ul]] and [[span]] after [[/ul]],
        // plus rejected-table blank-line control before [[ul_]].
        assert_eq!(
            render_wikidot(
                "[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]\n[[ul]][[li]]b[[/li]][[/ul]]\n[[span]]c[[/span]]"
            ),
            "<table>\n<tr>\n<td>a</td>\n</tr>\n</table><ul>\n<li>b</li>\n</ul><span>c</span>",
        );
        assert_eq!(
            render_wikidot(
                "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]   \n\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]"
            ),
            "[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]<ul>\n<li>x</li>\n</ul>",
        );

        // refcorr170 #368: [[li]] ending in a native list followed by a loose tail before
        // [[collapsible]] wraps the loose lead in <p>.
        let i368 = render_wikidot(
            "[[ul]]\n[[li]]\n* a\n[[/li]]\n[[li_]]second\n[[collapsible show=\"x\" hide=\"y\"]]col[[/collapsible]]\n[[/li]]\n[[/ul]]",
        );
        assert!(
            i368.starts_with(
                "<ul>\n<li>\n<ul>\n<li>a</li>\n</ul>\n\n<p>[[li_]]second</p>\n<div class=\"collapsible-block\">"
            ),
            "unexpected #368 HTML head: {i368:?}",
        );
        assert!(
            i368.ends_with("</div><br />\n[[/li]]</li>\n</ul><br />\n"),
            "unexpected #368 HTML tail: {i368:?}",
        );

        // refcorr170 #371: scored [[ul_]] followed by trailing horizontal whitespace + blank line
        // preserves the final blank-separated paragraph inside [[li]] and wraps trailing prose in <p>.
        assert_eq!(
            render_wikidot(
                "[[ul_]][[li]]**b**\n\n//i//[[/li]][[li_]]l2[[/li]][[/ul]]\t\n\nx"
            ),
            "<ul>\n<li><strong>b</strong>\n<p><em>i</em>[[li_]]l2[[/li]]</p>\n</li>\n</ul><p>x</p>",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\n[[li]]\np1\n\np2\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>p1p2<br /></li>\n</ul>",
        );

        // refcorr170 #372: unmatched block closers after [[/ul]]/[[/ol]] join without spurious <br />,
        // while matched [[cell]]...[[/cell]] control stays intact.
        assert_eq!(
            render_wikidot("[[ul_]]\nitem\n[[/ul]]\n[[/cell]]"),
            "<ul>\n<li style=\"list-style: none\">item</li>\n</ul>\n[[/cell]]",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]item[[/li]]\n[[/ul]]\n[[/cell]]"),
            "<ul>\n<li>item</li>\n</ul>\n[[/cell]]",
        );
        assert_eq!(
            render_wikidot("[[ul_]]\nitem\n[[/ul]]\n[[/div]]"),
            "<ul>\n<li style=\"list-style: none\">item</li>\n</ul>\n[[/div]]",
        );
        assert_eq!(
            render_wikidot("[[ol_]]\nitem\n[[/ol]]\n[[/table]]"),
            "<ol>\n<li style=\"list-style: none\">item</li>\n</ol>\n[[/table]]",
        );
        assert_eq!(
            render_wikidot(
                "[[table]][[row]][[cell]]\n[[ul]][[li]]item[[/li]][[/ul]]\n[[/cell]][[/row]][[/table]]"
            ),
            "<table>\n<tr>\n<td>\n<ul>\n<li>item</li>\n</ul>\n</td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_refcorr175_explicit_list_and_paragraph_parity() {
        // refcorr175 #377: prose before scored [[ul_]]/[[ol_]] with an internal blank line
        // inside [[li]] or loose [[li_]] wraps in <p>, and blank lines inside loose [[li_]]
        // text collapse without emitting <br />.
        assert_eq!(
            render_wikidot(
                "After:\n[[ul_]]\n[[li]]a[[/li]]\n[[li_]]b\n\nc[[/li]]\n[[/ul]]\n"
            ),
            "<p>After:</p><ul>\n<li>a[[li_]]bc[[/li]]</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "After:\n[[ol_]]\n[[li]]a[[/li]]\n[[li_]]b\n\nc[[/li]]\n[[/ol]]\n"
            ),
            "<p>After:</p><ol>\n<li>a[[li_]]bc[[/li]]</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("After:\n[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n"),
            "<p>After:</p><ul>\n<li>ab</li>\n</ul>",
        );

        // refcorr175 #378: [[li]] ending in [[math]] followed by loose [[li_]] + [[code]]
        // wraps [[li_]] in <p> in both scored [[ul_]] and unscored [[ul]], while [[code]]-ended
        // [[li]] control stays unwrapped.
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]\n[[code]]\na = 1\n[[/code]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li><div class=\"code\">\n<pre><code>a = 1</code></pre></div><br />\n[[li_]]<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul>",
        );

        // refcorr175 #379: pipe table before scored [[ul_]] interacts with the glued list
        // line (swallowing math-prefixed list prefix or trailing line, or rejecting the
        // pipe table at EOF), while unscored [[ul]] keeps table and list separate.
        assert_eq!(
            render_wikidot(
                "|| c1 || c2 ||\n\n[[ul_]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            ),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table><p>[[li_]]</p><div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]",
        );
        assert_eq!(
            render_wikidot("|| c1 || c2 ||\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n"),
            "|| c1 || c2 ||<ul>\n<li>a</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "|| c1 || c2 ||\n\n[[ul]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            ),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table><ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "|| c1 || c2 ||\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter\n"
            ),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>",
        );

        // refcorr175 #380: mid-line prose before [[ul]] with an internal blank line inside
        // loose [[li_]] wraps the prefix in <p> and emits the EOF trailing <br />.
        assert_eq!(
            render_wikidot(
                "prefix [[ul]]\n[[li]]a[[/li]]\n[[li_]]\n> quote\n\nsecond para\n[[/li]]\n[[/ul]]\n",
            ),
            "<p>prefix</p><ul>\n<li>a[[li_]]<blockquote><p>quote</p></blockquote>second para<br />\n[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "prefix [[ul]]\n[[li]]a[[/li]]\n[[li_]]b\n\nc[[/li]]\n[[/ul]]\n"
            ),
            "<p>prefix</p><ul>\n<li>a[[li_]]bc[[/li]]</li>\n</ul><br />\n",
        );

        // refcorr175 #381: [[ul]] with native-list [[li]] + loose [[li_]] blockquote keeps
        // trailing loose text bare at EOF and wraps it in <p> (without spurious <br /> after
        // the inner native list) when content follows after a blank line.
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n* native 1\n[[/li]]\n[[li_]]\n> quote\n\nsecond para\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li>\n<ul>\n<li>native 1</li>\n</ul>\n\n<p>[[li_]]</p>\n<blockquote><p>quote</p></blockquote>second para<br />\n[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n* native 1\n[[/li]]\n[[li_]]\n> quote\n\nsecond para\n[[/li]]\n[[/ul]]\n\nafter\n",
            ),
            "<ul>\n<li>\n<ul>\n<li>native 1</li>\n</ul>\n\n<p>[[li_]]</p>\n<blockquote><p>quote</p></blockquote>\n<p>second para<br />\n[[/li]]</p>\n</li>\n</ul><br />\nafter",
        );
    }

    #[test]
    fn wikidot_refcorr177_explicit_list_table_and_tabview_parity() {
        // refcorr177 #385: trailing horizontal whitespace before blank lines in loose [[li_]]
        // text collapses bare at EOF, and wraps the post-blank tail in <p> when content follows.
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[li_]]b\t\n\nc[[/li]]\n[[/ol]]\n"),
            "<ul>\n<li>a[[li_]]bc[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[li_]]b  \n\nc[[/li]]\n[[/ul]]\n"),
            "<ul>\n<li>a[[li_]]bc[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[li_]]b\t\n\nc[[/li]]\n[[/ol]]\n[[ol]]\n[[li]]d[[/li]]\n[[/li]]\n[[/ul]]\nAfter\n",
            ),
            "<ul>\n<li>a[[li_]]b\n<p>c[[/li]]</p>\n</li>\n</ul><ol>\n<li>d[[/li]]</li>\n</ol>\nAfter",
        );

        // refcorr177 #386: nested scored [[ol_]] with [[li]] + [[li_]] + blank line pairs the
        // inner [[li]] cleanly, collapses at EOF, and wraps the final blank-line segment in <p>
        // when trailing prose follows the closing tags.
        assert_eq!(
            render_wikidot(
                "Lead\n[[ul_]]\n[[li]]outer1\n[[ol_]]\n[[li]]inner1\n[[li_]]inner2\n\ninner3[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]\n",
            ),
            "<p>Lead</p><ul>\n<li>outer1\n<ol>\n<li>inner1<br />\n[[li_]]inner2inner3</li>\n</ol>\n</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "Lead\n[[ul_]]\n[[li]]outer1\n[[ol_]]\n[[li]]inner1\n[[li_]]inner2\n\ninner3[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]\nTail\n",
            ),
            "<p>Lead</p><ul>\n<li>outer1\n<ol>\n<li>inner1<br />\n[[li_]]inner2\n<p>inner3</p>\n</li>\n</ol>\n</li>\n</ul>\nTail",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]outer1\n[[ol_]]\n[[li]]inner1\n[[li_]]inner2\n\ninner3[[/li]]\n[[/ol]]\n[[/li]]\n[[/ul]]\nTail\n",
            ),
            "<ul>\n<li>outer1\n<ol>\n<li>inner1<br />\n[[li_]]inner2\n<p>inner3</p>\n</li>\n</ol>\n</li>\n</ul>\nTail",
        );

        // refcorr177 #390: pipe table inside an explicit list consumes immediately following
        // blank-line newlines so no spurious <br /> is emitted after </table>.
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a[[/li]]\n[[li_]]\n|| p1 || p2 ||\n\nafter\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>p1</td>\n<td>p2</td>\n</tr>\n</table>after<br />\n[[/li]]</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[li_]]\n|| p1 || p2 ||\n\nafter\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>p1</td>\n<td>p2</td>\n</tr>\n</table>after<br />\n[[/li]]</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]a[[/li]]\n[[li_]]\n|| p1 || p2 ||\nafter\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li>a[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>p1</td>\n<td>p2</td>\n</tr>\n</table>after<br />\n[[/li]]</li>\n</ul>",
        );

        // refcorr177 #391: single newline between [[/ul]]/[[/ol]] and [[tabview]] omits
        // spurious <br />, while a blank line keeps <br />.
        for input in [
            "[[ul]]\n[[li]]item[[/li]]\n[[/ul]]\n[[tabview]]\n[[tab T]]\nbody\n[[/tab]]\n[[/tabview]]\n",
            "[[ul]]\n[[li]]item[[/li]]\n[[/ul]]\n[[tabview]][[tab T]]body[[/tab]][[/tabview]]\n",
            "[[ul]][[li]]item[[/li]][[/ul]]\n[[tabview]]\n[[tab T]]\nbody\n[[/tab]]\n[[/tabview]]\n",
            "[[ul_]]\n[[li]]item[[/li]]\n[[/ul]]\n[[tabview]]\n[[tab T]]\nbody\n[[/tab]]\n[[/tabview]]\n",
        ] {
            let html = render_wikidot(input);
            assert!(
                html.starts_with("<ul>\n<li>item</li>\n</ul><div id=\"wiki-tabview-"),
                "expected no <br /> before tabview for {input:?}, got {html:?}",
            );
        }
        let bq_html = render_wikidot(
            "> [[ul]]\n> [[li]]item[[/li]]\n> [[/ul]]\n> [[tabview]]\n> [[tab T]]\n> body\n> [[/tab]]\n> [[/tabview]]\n",
        );
        assert!(
            bq_html.starts_with(
                "<blockquote><ul>\n<li>item</li>\n</ul><div id=\"wiki-tabview-"
            ),
            "{bq_html}",
        );
        let single_line = render_wikidot(
            "[[ul]][[li]]x[[/li]][[/ul]]\n[[tabview]][[tab A]]hi[[/tab]][[/tabview]]",
        );
        assert!(
            single_line.starts_with("<ul>\n<li>x</li>\n</ul><div id=\"wiki-tabview-"),
            "{single_line}",
        );
        let blank_line = render_wikidot(
            "[[ul]][[li]]x[[/li]][[/ul]]\n\n[[tabview]][[tab A]]hi[[/tab]][[/tabview]]",
        );
        assert!(
            blank_line
                .starts_with("<ul>\n<li>x</li>\n</ul><br />\n<div id=\"wiki-tabview-"),
            "{blank_line}",
        );
    }

    #[test]
    fn wikidot_refcorr177_i393_collapsible_ol_underscore_in_li_parity() {
        // i393-min-collapsible-ol-underscore-in-li: [[/li_]] and [[/ol_]] are literal
        // text, not list/item closers, and nested [[ol_]] stays literal when the single
        // remaining [[/ul]] is already needed by the enclosing [[ul]].
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[ol_]]\n[[li_]]x[[/li_]]\n[[/ol_]]\n[[/collapsible]]\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p>[[ol_]]<br />\n[[li_]]x[[/li_]]<br />\n[[/ol_]]</p></div></div></div><br /></li>\n</ul><br />\n",
        );

        // i393-two-li-underscore-in-collapsible: multiple [[li_]]...[[/li_]] lines inside
        // [[collapsible]] stay inside the collapsible paragraph without closing it early.
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[ol_]]\n[[li_]]a[[/li_]]\n[[li_]]b[[/li_]]\n[[/ol_]]\n[[/collapsible]]\n[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p>[[ol_]]<br />\n[[li_]]a[[/li_]]<br />\n[[li_]]b[[/li_]]<br />\n[[/ol_]]</p></div></div></div><br /></li>\n</ul><br />\n",
        );

        // i393-var-collapsible-ol-underscore-with-second-ul: with a second [[/ul]] ahead,
        // [[ol_]] opens inside [[collapsible]], borrows the first [[/ul]], emits an explicit
        // </li> on the outer [[li]], and keeps the trailing [[ul]] literal inside the outer list.
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[ol_]]\n[[li_]]x[[/li_]]\n[[/ol_]]\n[[/collapsible]]\n[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]\n",
            ),
            "<ul>\n<li><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><ol>\n<li style=\"list-style: none\">[[li_]]x[[/li_]]<br />\n[[/ol_]]</li>\n</ol></div></div></div><br /></li>\n<li style=\"list-style: none\">[[ul]]</li>\n<li>y</li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_refcorr179_explicit_list_table_and_blockquote_parity() {
        // #397: pipe table inside an explicit list followed by literal [[/li]][[/ul]]
        // wraps the post-table tail in <p> when trailing content follows, while keeping
        // the EOF control bare.
        assert_eq!(
            render_wikidot(
                "[[ul_]][[li]]u1[[/li]][[li_]]u2\n\n|| a || b ||\n[[/li]][[/ul]]\ngamma",
            ),
            "<ul>\n<li>u1[[li_]]u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>[[/li]]</p>\n</li>\n</ul>\ngamma",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]][[li]]u1[[/li]][[li_]]u2\n\n|| a || b ||\n[[/li]][[/ul]]",
            ),
            "<ul>\n<li>u1[[li_]]u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>[[/li]]</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]][[li]]u1[[/li]][[li_]]u2\n\n|| a || b ||\n[[/li]][[/ul]]\ngamma",
            ),
            "<ul>\n<li>u1[[li_]]u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>[[/li]]</p>\n</li>\n</ul>\ngamma",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]][[li]]u1[[/li]][[li_]]u2\n\n|| a || b ||\n[[/li]][[/ul]]\n\ngamma",
            ),
            "<ul>\n<li>u1[[li_]]u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>[[/li]]</p>\n</li>\n</ul>\ngamma",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]][[li]]u1[[/li]][[li]]u2\n\n|| a || b ||\nafter\n[[/li]][[/ul]]\ngamma",
            ),
            "<ul>\n<li>u1</li>\n<li>u2<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>after<br /></p>\n</li>\n</ul>\ngamma",
        );

        // #398: outer [[li]] across crossed [[ul_]]/[[ol_]] with literal [[li_]] collapses
        // at EOF and wraps the blank-separated tail in <p> when trailing prose follows.
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]one\n[[ol_]]\n[[li_]]sub1\n\nsub2[[/li]]\n[[/ul]]\n[[/ol]]",
            ),
            "<ul>\n<li>one\n<ol>\n<li style=\"list-style: none\">[[li_]]sub1sub2</li>\n</ol>\n</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "Intro\n[[ul_]]\n[[li]]one\n[[ol_]]\n[[li_]]sub1\t\n\nsub2[[/li]]\n[[/ul]]\n[[/ol]]\nAfter",
            ),
            "<p>Intro</p><ul>\n<li>one\n<ol>\n<li style=\"list-style: none\">[[li_]]sub1\n<p>sub2</p>\n</li>\n</ol>\n</li>\n</ul>\nAfter",
        );
        assert_eq!(
            render_wikidot(
                "[[ol_]]\n[[li]]one\n[[ul_]]\n[[li_]]sub1\n\nsub2[[/li]]\n[[/ol]]\n[[/ul]]",
            ),
            "<ol>\n<li>one\n<ul>\n<li style=\"list-style: none\">[[li_]]sub1sub2</li>\n</ul>\n</li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "Intro\n[[ul_]]\n[[li]]one\n[[ol_]]\n[[li_]]sub1\n\nsub2[[/li]]\n[[/ul]]\n[[/ol]]\nAfter",
            ),
            "<p>Intro</p><ul>\n<li>one\n<ol>\n<li style=\"list-style: none\">[[li_]]sub1\n<p>sub2</p>\n</li>\n</ol>\n</li>\n</ul>\nAfter",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]]one\n[[ol_]]\n[[li]]sub1[[/li]]\n[[/ul]]\n[[/ol]]",
            ),
            "<ul>\n<li>one\n<ol>\n<li style=\"list-style: none\">[[li]]sub1</li>\n</ol>\n</li>\n</ul>",
        );

        // #399: unclosed > [[ol_]]/[[ol]] cross-paired with later [[/ul]] outside the
        // blockquote hoists shallow text out of the blockquote and merges trailing text
        // into <p>t5 t6</p>, while keeping the EOF control bare before unclosed <ul>.
        assert_eq!(
            render_wikidot("> [[ol_]]t3\n\nt5\n[[/ul]]t6"),
            "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote><p>t5 t6</p>",
        );
        assert_eq!(
            render_wikidot("> [[ol_]]t3\n\nt5\n[[/ul]]"),
            "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote>\nt5\n<ul>\n",
        );
        assert_eq!(
            render_wikidot("> [[ol_]]t3\n\nt5\n[[/ul]]\nt6"),
            "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote><p>t5 t6</p>",
        );
        assert_eq!(
            render_wikidot("> [[ol]]t3\n\nt5\n[[/ul]]t6"),
            "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote><p>t5 t6</p>",
        );
        assert_eq!(
            render_wikidot("> [[ol_]]t3\n\nt5[[/ul]]t6"),
            "<blockquote><ol>\n<li style=\"list-style: none\">t3</li>\n</ol></blockquote><p>t5 t6</p>",
        );
    }

    #[test]
    fn wikidot_refcorr100_to_110_explicit_list_parity() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // refcorr100::p04_sameline_space_tail
        assert_eq!(
            render("[[ul]]\n[[li]]a[[/li]] tail\n[[/ul]]"),
            "<ul>\n<li>a tail</li>\n</ul><br />\n"
        );
        // control: newline-separated tail still glues without leading space
        assert_eq!(
            render("[[ul]]\n[[li]]a[[/li]]\ntail\n[[/ul]]"),
            "<ul>\n<li>atail</li>\n</ul><br />\n"
        );
        // refcorr102::lead_then_code_block
        assert_eq!(
            render("**[[ul]]\n[[li]]\na\n\n[[code]]\nk\n[[/code]]\n[[/li]]\n[[/ul]]**"),
            "**<ul>\n<li>a<div class=\"code\">\n<pre><code>k</code></pre></div><br /></li>\n</ul>\n**"
        );
        // refcorr102::p04_explist_unified_normalizer_quirks
        assert_eq!(
            render(
                "[[ul id=\" u-list\" class=\"a\x1bb\x7fc\" data-Empty=\"\"]]\n[[li class=\"\" data-Item=\"x\x7fy\"]]A[[/li]]\n[[/ul]]"
            ),
            "<ul id=\"u-list\" class=\"abc\" data-empty=\"\">\n<li data-item=\"xy\">A</li>\n</ul><br />\n"
        );
        // refcorr106::c04_ul_li_table_crossed
        assert_eq!(
            render(
                "[[ul]][[li]][[table]][[row]][[cell]]x[[/li]][[/ul]][[/cell]][[/row]][[/table]]"
            ),
            "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\n"
        );
        // control: uncrossed table inside explicit list still closes cleanly
        assert_eq!(
            render(
                "[[ul]][[li]][[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/li]][[/ul]]"
            ),
            "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table></li>\n</ul><br />\n"
        );
        // refcorr108::ak-004 (div-wrapped live capture; standalone root retains `<br />` per pinned live fixtures)
        assert_eq!(
            render(
                "[[div class=\"case-ak-004\"]]\n* [[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/div]]"
            ),
            "<div class=\"case-ak-004\"><ul>\n<li>x</li>\n</ul></div>"
        );
        // refcorr108::ak-069 (REFCORR123 standalone root keeps EOF <br />; div-wrapped / space-led drop it)
        for (src, want) in [
            ("__[[ul]][[li]]////[[/li]][[/ul]]", "<p>__</p><br />\n"),
            ("a[[ul]][[li]]////[[/li]][[/ul]]", "<p>a</p><br />\n"),
            ("__ [[ul]][[li]]////[[/li]][[/ul]]", "<p>__</p>"),
            (
                "[[div class=\"case-ak-069\"]]\n__[[ul]][[li]]////[[/li]][[/ul]]\n[[/div]]",
                "<div class=\"case-ak-069\"><p>__</p></div>",
            ),
        ] {
            assert_eq!(render(src), want, "{src:?}");
        }
        // refcorr110::deg-cross-bq
        assert_eq!(
            render("> [[OL]]`c`[[/ul]]tail"),
            "<blockquote><p>`c`tail</p></blockquote>"
        );
    }

    #[test]
    fn wikidot_refcorr182_mdlist_prose_before_split_li() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // Corrections: prose after inner markdown list before split [[li]] wraps in <p>
        // inside the same `<li style="list-style: none; display: inline">`
        assert_eq!(
            render("[[ul_]]\n# b\nx\n[[li]]c\n----\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>c<hr>d<br /></li>\n</ul>"
        );
        assert_eq!(
            render("[[ul]]\n# b\nx\n[[li]]c\n----\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>c<hr>d<br /></li>\n</ul><br />\n"
        );
        // Variations: scored [[ol_]], blank-line split, blockquote split, hr-end
        assert_eq!(
            render("[[ol_]]\n* b\nx\n[[li]]c\n----\nd\n[[/li]]\n[[/ol]]"),
            "<ol>\n<li style=\"list-style: none; display: inline\">\n<ul>\n<li>b</li>\n</ul>\n\n<p>x</p>\n</li>\n<li>c<hr>d<br /></li>\n</ol>"
        );
        assert_eq!(
            render("[[ul_]]\n# b\nx\n[[li]]c\n\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>cd<br /></li>\n</ul>"
        );
        assert_eq!(
            render("[[ul]]\n# b\nx\n[[li]]c\n\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>cd<br /></li>\n</ul><br />\n"
        );
        assert_eq!(
            render("[[ul_]]\n# b\nx\n[[li]]c\n> q\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>c<blockquote><p>q</p></blockquote>d<br /></li>\n</ul>"
        );
        assert_eq!(
            render("[[ul_]]\n# b\nx\n[[li]]c\n----\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\n\n<p>x</p>\n</li>\n<li>c<hr></li>\n</ul>"
        );
        // Variations without split literal lead keep bare `x` inside the inline <li>
        assert_eq!(
            render("[[ul_]]\n# b\nx\n[[li]]c\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\nx</li>\n<li>c<br />\nd<br /></li>\n</ul>"
        );
        assert_eq!(
            render("[[ul_]]\n# b\nx\n[[li]]\n----\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li>b</li>\n</ol>\nx</li>\n<li><hr>d<br /></li>\n</ul>"
        );
        // Controls
        assert_eq!(
            render("[[ul_]]\nx\n[[li]]c\n----\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">x</li>\n<li>c<hr>d<br /></li>\n</ul>"
        );
        assert_eq!(
            render("[[ul_]]\n[[li_]]a\n# b\n# b2\n[[/li]]\n[[li]]c\nd\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li style=\"list-style: none\">[[li_]]a\n<ol>\n<li>b</li>\n<li>b2</li>\n</ol>\n[[/li]]</li>\n<li>c<br />\nd<br /></li>\n</ul>"
        );
    }

    #[test]
    fn wikidot_refcorr108_112_ak071_empty_list_fused_close() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "[[#ifexpr 1 == 1 | [[span]][[/span]] | [[ul]][[/ul]]]]",
                "<p>[[span[[/span]] |</p>\n]]",
            ),
            ("[[ul]][[/ul]]\nx", "x"),
            (
                "[[ul]]\n[[li]]fused[[/li]]]\n[[/ul]]]",
                "<ul>\n<li>fused]</li>\n</ul>\n]",
            ),
            ("[[ul]][[/ul]]]", "]"),
            ("foo [[ul]][[/ul]]]", "<p>foo</p>\n]"),
            ("foo [[ul]][[/ul]]]]", "<p>foo</p>\n]]"),
            ("foo [[ol]][[/ol]]]]", "<p>foo</p>\n]]"),
            ("foo [[ul]]\n[[/ul]]]]", "<p>foo</p>\n]]"),
            ("foo [[ul]][[li]][[/li]][[/ul]]]]", "<p>foo</p>\n]]"),
            (
                "[[ul]]\n[[li]]a [[ul]][[/ul]]][[/li]]\n[[/ul]]",
                "<ul>\n<li>a ]</li>\n</ul><br />\n",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(render(source), expected, "source: {source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr189_explist_para_and_math_between_li() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // All 15 live-verified cases from conformance/refcorr189 (#424 & #427).
        let math_eq = "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a=b \\end{equation}</div>";
        let ul_math_between =
            format!("<ul>\n<li>A{math_eq}</li>\n<li>B</li>\n</ul><br />\n");
        let ol_math_between =
            format!("<ol>\n<li>A{math_eq}</li>\n<li>B</li>\n</ol><br />\n");
        let ul_math_first = format!(
            "<ul>\n<li style=\"list-style: none\">{math_eq}</li>\n<li>A</li>\n</ul><br />\n"
        );

        let cases: [(&str, &str, &str); 15] = [
            (
                "i424-live-witness-root-two-lines",
                "line1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "line1<br />\nline2<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
            ),
            (
                "i424-live-witness-after-heading",
                "+ H\nline1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "<h1 id=\"toc0\"><span>H</span></h1>\nline1<br />\nline2<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
            ),
            (
                "i424-var-two-lines-ol",
                "line1\nline2\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]",
                "line1<br />\nline2<br />\n<ol>\n<li>a</li>\n</ol><br />\n",
            ),
            (
                "i424-var-three-lines-ul",
                "line1\nline2\nline3\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "line1<br />\nline2<br />\nline3<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
            ),
            (
                "i424-var-one-line-after-heading",
                "+ H\nlead\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "<h1 id=\"toc0\"><span>H</span></h1>\nlead<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
            ),
            (
                "i424-var-before-heading",
                "line1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n+ H2",
                "line1<br />\nline2<br />\n<ul>\n<li>a</li>\n</ul><br />\n<h1 id=\"toc0\"><span>H2</span></h1>",
            ),
            (
                "ctrl-i424-blank-line-before-ul",
                "line1\nline2\n\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "<p>line1<br />\nline2</p><ul>\n<li>a</li>\n</ul><br />\n",
            ),
            (
                "ctrl-i424-followed-by-blank-prose",
                "line1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter",
                "<p>line1<br />\nline2<br /></p><ul>\n<li>a</li>\n</ul><br />\nafter",
            ),
            (
                "ctrl-i424-followed-by-1nl-prose",
                "line1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\nafter",
                "<p>line1<br />\nline2<br /></p><ul>\n<li>a</li>\n</ul>\nafter",
            ),
            (
                "ctrl-i424-inside-div",
                "[[div]]\nline1\nline2\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/div]]",
                "<div><p>line1<br />\nline2<br /></p><ul>\n<li>a</li>\n</ul></div>",
            ),
            (
                "ctrl-i424-inside-blockquote",
                "> line1\n> line2\n> [[ul]]\n> [[li]]a[[/li]]\n> [[/ul]]",
                "<blockquote>line1<br />\nline2<br />\n<ul>\n<li>a</li>\n</ul><br /></blockquote>",
            ),
            (
                "i427-live-witness-ul-math-between-li",
                "[[ul]]\n[[li]]A[[/li]]\n[[math]]\na=b\n[[/math]]\n[[li]]B[[/li]]\n[[/ul]]",
                &ul_math_between,
            ),
            (
                "i427-var-ol-math-between-li",
                "[[ol]]\n[[li]]A[[/li]]\n[[math]]\na=b\n[[/math]]\n[[li]]B[[/li]]\n[[/ol]]",
                &ol_math_between,
            ),
            (
                "ctrl-i427-math-blank-before-next-li",
                "[[ul]]\n[[li]]A[[/li]]\n[[math]]\na=b\n[[/math]]\n\n[[li]]B[[/li]]\n[[/ul]]",
                &ul_math_between,
            ),
            (
                "ctrl-i427-math-before-first-li",
                "[[ul]]\n[[math]]\na=b\n[[/math]]\n[[li]]A[[/li]]\n[[/ul]]",
                &ul_math_first,
            ),
        ];

        for (id, source, expected) in cases {
            assert_eq!(render(source), expected, "refcorr189 case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr193_deflist_and_explist_parity() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let clear_both = "<div style=\"clear:both; height: 0px; font-size: 1px\"></div>";
        let clear_left = "<div style=\"clear:left; height: 0px; font-size: 1px\"></div>";
        let clear_right =
            "<div style=\"clear:right; height: 0px; font-size: 1px\"></div>";

        let i433_v1 = format!(
            "<ul>\n<li>{clear_right}<dl>\n<dt>T1</dt>\n<dd>D1</dd>\n<dt>T2</dt>\n<dd>D2</dd>\n</dl>\n</li>\n<li>b</li>\n</ul><br />\n"
        );
        let i434_w2 = format!(
            "<ul>\n<li style=\"list-style: none\">a{clear_both}\n<p>b</p>\n</li>\n</ul>{clear_left}"
        );
        let i434_v4 = format!(
            "<ul>\n<li style=\"list-style: none\">a<hr>\n<p>b</p>\n</li>\n</ul>{clear_both}"
        );
        let i434_v2 = format!("<ul>\n<li>a{clear_both}\n<p>b</p>\n</li>\n</ul>\nafter");
        let i434_c2 = format!(
            "<ul>\n<li style=\"list-style: none\">a{clear_both}b</li>\n</ul><br />\n"
        );

        // All 16 live-verified cases from conformance/refcorr193 (#432, #433, #434).
        let cases: [(&str, &str, &str); 16] = [
            (
                "i432-live-witness-ul",
                ": term : def\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n<ul>\n<li>a</li>\n</ul><br />\n",
            ),
            (
                "i432-live-witness-hr-singleline-ul",
                "----\n: term : def\n[[ul]][[li]]a[[/li]][[/ul]]",
                "<hr><dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n<ul>\n<li>a</li>\n</ul><br />\n",
            ),
            (
                "i432-var-multi-item-ol",
                ": t1 : d1\n: t2 : d2\n[[ol]][[li]]a[[/li]][[/ol]]",
                "<dl>\n<dt>t1</dt>\n<dd>d1</dd>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n<ol>\n<li>a</li>\n</ol><br />\n",
            ),
            (
                "i432-var-scored-ul",
                ": term : def\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
                ": term : def<ul>\n<li>a</li>\n</ul>",
            ),
            (
                "ctrl-i432-colon-prose-before-ul",
                "lead : text\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter",
                "<p>lead : text<br /></p><ul>\n<li>a</li>\n</ul><br />\nafter",
            ),
            (
                "i433-live-witness-li-hr-deflist",
                "[[ul]]\n[[li]]\n----\n: T : D\n[[/li]]\n----\n[[li]]b[[/li]]\n[[/ul]]",
                "<ul>\n<li><hr><dl>\n<dt>T</dt>\n<dd>D</dd>\n</dl>\n<hr></li>\n<li>b</li>\n</ul><br />\n",
            ),
            (
                "i433-var-li-clearfloat-multi-deflist",
                "[[ul]]\n[[li]]\n~~~~>\n: T1 : D1\n: T2 : D2\n[[/li]]\n[[li]]b[[/li]]\n[[/ul]]",
                &i433_v1,
            ),
            (
                "i433-var-scored-ul-li-hr-deflist",
                "[[ul_]]\n[[li]]\n----\n: T : D\n[[/li]]\n[[li]]b[[/li]]\n[[/ul]]",
                "<ul>\n<li><hr><dl>\n<dt>T</dt>\n<dd>D</dd>\n</dl>\n</li>\n<li>b</li>\n</ul>",
            ),
            (
                "ctrl-i433-li-prose-with-colon",
                "[[ul]]\n[[li]]a\n----\nT : D\n[[/li]]\n[[li]]b[[/li]]\n[[/ul]]",
                "<ul>\n<li>a<hr>T : D<br /></li>\n<li>b</li>\n</ul><br />\n",
            ),
            (
                "i434-live-witness-li-hr-blank-loose-after",
                "[[ul]]\n[[li]]a\n----\n[[/li]]\n\nb[[/li]] [[/ul]]\nafter",
                "<ul>\n<li>a<hr>\n<p>b[[/li]]</p>\n</li>\n</ul>\nafter",
            ),
            (
                "i434-live-witness-noli-clearfloat-mismatch",
                "[[ul]]a\n~~~~\nb[[/ol]]\n~~~~<",
                &i434_w2,
            ),
            (
                "i434-var-noli-hr-before-clearfloat",
                "[[ul]]a\n----\nb[[/ul]]\n~~~~",
                &i434_v4,
            ),
            (
                "i434-var-li-clearfloat-blank-loose-after",
                "[[ul]]\n[[li]]a\n~~~~\n[[/li]]\n\nb[[/ul]]\nafter",
                &i434_v2,
            ),
            (
                "ctrl-i434-li-hr-blank-loose-eof",
                "[[ul]]\n[[li]]a\n----\n[[/li]]\n\nb[[/li]] [[/ul]]",
                "<ul>\n<li>a<hr>b[[/li]]</li>\n</ul><br />\n",
            ),
            (
                "ctrl-i434-noli-clearfloat-eof",
                "[[ul]]a\n~~~~\nb[[/ol]]",
                &i434_c2,
            ),
            (
                "ctrl-i434-noli-hr-before-hr",
                "[[ul]]a\n----\nb[[/ul]]\n----",
                "<ul>\n<li style=\"list-style: none\">a<hr>b</li>\n</ul><br />\n<hr>",
            ),
        ];

        for (id, source, expected) in cases {
            assert_eq!(render(source), expected, "refcorr193 case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr196_explist_para_ifexpr_parity() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // All 16 live-verified cases from conformance/refcorr196 (#453-#456).
        // #453 (4/4), #454 (4/4), and #456 (4/4) plus i455-ctrl-no-ifexpr match live Wikidot.
        // Deferred (out-of-ownership):
        // - #455 (3 ifexpr cases): preproc/mod.rs runs parser_functions before
        //   whitespace collapse, erasing the post-ifexpr 3rd newline.
        let cases: [(&str, &str, &str); 16] = [
            (
                "i453-live-witness",
                "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li]]\n----\n: dt2 : dd2\ntrailing prose\n[[/li]]\n[[li_]]\n: dt3 : dd3\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\n: dt4 : dd4\n+ Heading in li\n: dt5 : dd5\n[[/li]]\n[[/ol]]",
                "<ul>\n<li>: dt1 : dd1<br /></li>\n<li><hr><dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\ntrailing prose<br />\n[[li_]]<br />\n<dl>\n<dt>dt3</dt>\n<dd>dd3</dd>\n</dl>\n\n<p>[[/li]]</p>\n</li>\n</ul><ol>\n<li>: dt4 : dd4<h1 id=\"toc0\"><span>Heading in li</span></h1><dl>\n<dt>dt5</dt>\n<dd>dd5</dd>\n</dl>\n</li>\n</ol><br />\n",
            ),
            (
                "i453-var-min-heading",
                "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li_]]\n: dt2 : dd2\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\nlead\n+ H\n[[/li]]\n[[/ol]]",
                "<ul>\n<li>: dt1 : dd1<br />\n[[li_]]<br />\n<dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\n\n<p>[[/li]]</p>\n</li>\n</ul><ol>\n<li>lead<h1 id=\"toc0\"><span>H</span></h1></li>\n</ol><br />\n",
            ),
            (
                "i453-var-horiz-in-ol",
                "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li_]]\n: dt2 : dd2\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\nlead\n----\nafter\n[[/li]]\n[[/ol]]",
                "<ul>\n<li>: dt1 : dd1<br />\n[[li_]]<br />\n<dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\n\n<p>[[/li]]</p>\n</li>\n</ul><ol>\n<li>lead<hr>after<br /></li>\n</ol><br />\n",
            ),
            (
                "i453-ctrl-no-split-ol",
                "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li_]]\n: dt2 : dd2\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\nplain item\n[[/li]]\n[[/ol]]",
                "<ul>\n<li>: dt1 : dd1<br />\n[[li_]]<br />\n<dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\n[[/li]]</li>\n</ul><ol>\n<li>plain item<br /></li>\n</ol><br />\n",
            ),
            (
                "i454-live-witness",
                "[[ul]]\n[[li]] four [[/li]]\n: midt : midd\n[[li]] five [[/li]]\n[[/ul]]",
                "<ul>\n<li>four : midt : midd</li>\n<li>five</li>\n</ul><br />\n",
            ),
            (
                "i454-var-plain-prose",
                "[[ul]]\n[[li]] four [[/li]]\nloose text\n[[li]] five [[/li]]\n[[/ul]]",
                "<ul>\n<li>four loose text</li>\n<li>five</li>\n</ul><br />\n",
            ),
            (
                "i454-var-no-trailing-space",
                "[[ul]]\n[[li]]four[[/li]]\n: midt : midd\n[[li]]five[[/li]]\n[[/ul]]",
                "<ul>\n<li>four: midt : midd</li>\n<li>five</li>\n</ul><br />\n",
            ),
            (
                "i454-ctrl-normal-li",
                "[[ul]]\n[[li]] four [[/li]]\n[[li]] five [[/li]]\n[[/ul]]",
                "<ul>\n<li>four</li>\n<li>five</li>\n</ul><br />\n",
            ),
            (
                "i455-live-witness",
                "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\n: t : d\n[[/ifexpr]]",
                "<ul>\n<li>a</li>\n</ul><dl>\n<dt>t</dt>\n<dd>d</dd>\n</dl>\n<p>[[/ifexpr]]</p>",
            ),
            (
                "i455-var-ifexpr-table",
                "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\n|| a || b ||\n[[/ifexpr]]",
                "<ul>\n<li>a</li>\n</ul><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>[[/ifexpr]]</p>",
            ),
            (
                "i455-var-ifexpr-prose",
                "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\nhello\n[[/ifexpr]]",
                "<ul>\n<li>a</li>\n</ul><p>hello<br />\n[[/ifexpr]]</p>",
            ),
            (
                "i455-ctrl-no-ifexpr",
                "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n: t : d",
                "<ul>\n<li>a</li>\n</ul><br />\n<dl>\n<dt>t</dt>\n<dd>d</dd>\n</dl>\n",
            ),
            (
                "i456-live-witness",
                "[[ol]]\n+ H\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none; display: inline\"><h1 id=\"toc0\"><span>H</span></h1></li>\n</ol><br />\n",
            ),
            (
                "i456-var-ul-heading",
                "[[ul]]\n+ H\n[[/ul]]",
                "<ul>\n<li style=\"list-style: none; display: inline\"><h1 id=\"toc0\"><span>H</span></h1></li>\n</ul><br />\n",
            ),
            (
                "i456-var-ol-div",
                "[[ol]]\n[[div]]\nhello\n[[/div]]\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none; display: inline\"><div><p>hello</p></div></li>\n</ol><br />\n",
            ),
            (
                "i456-ctrl-crossed-div",
                "[[div]]\n[[ol]]\n[[/div]]\n[[/ol]]",
                "<ul>\n<li style=\"list-style: none\"><br />\n\n",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render(source), expected, "refcorr196 case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr201_explist_deflist_clearfloat_ifexpr_parity() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokens = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases: [(&str, &str, &str); 28] = [
            (
                "rc201-463-witness",
                "[[ul]]\n[[li]]\n+ Heading in li\n: dt : dd in li\n> quote in li\n[[/li]]\n[[/ul]]",
                "<ul>\n<li><h1 id=\"toc0\"><span>Heading in li</span></h1><dl>\n<dt>dt</dt>\n<dd>dd in li</dd>\n</dl>\n<blockquote><p>quote in li</p></blockquote></li>\n</ul><br />\n",
            ),
            (
                "rc201-463-var-before-horiz",
                "[[ul]]\n[[li]]\n+ Heading in li\n: dt : dd in li\n----\n[[/li]]\n[[/ul]]",
                "<ul>\n<li><h1 id=\"toc0\"><span>Heading in li</span></h1><dl>\n<dt>dt</dt>\n<dd>dd in li</dd>\n</dl>\n<hr></li>\n</ul><br />\n",
            ),
            (
                "rc201-463-var-before-blank-prose",
                "[[ul]]\n[[li]]\n+ Heading in li\n: dt : dd in li\n\nafter text\n[[/li]]\n[[/ul]]",
                "<ul>\n<li><h1 id=\"toc0\"><span>Heading in li</span></h1><dl>\n<dt>dt</dt>\n<dd>dd in li</dd>\n</dl>\nafter text<br /></li>\n</ul><br />\n",
            ),
            (
                "rc201-463-ctrl-first-in-li",
                "[[ul]]\n[[li]]\n: dt : dd in li\n> quote in li\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>: dt : dd in li<blockquote><p>quote in li</p></blockquote></li>\n</ul><br />\n",
            ),
            (
                "rc201-464-witness",
                "[[ul]]\n[[li]]\n~~~~\n[[/li]]\nTrailing text\n[[/ul]]\n\nAfter",
                "<ul>\n<li><div style=\"clear:both; height: 0px; font-size: 1px\"></div>\n<p>Trailing text</p>\n</li>\n</ul><br />\nAfter",
            ),
            (
                "rc201-464-var-horiz",
                "[[ul]]\n[[li]]\n----\n[[/li]]\nTrailing text\n[[/ul]]\n\nAfter",
                "<ul>\n<li><hr>\n<p>Trailing text</p>\n</li>\n</ul><br />\nAfter",
            ),
            (
                "rc201-464-var-ol",
                "[[ol]]\n[[li]]\n~~~~\n[[/li]]\nTrailing text\n[[/ol]]\n\nAfter",
                "<ol>\n<li><div style=\"clear:both; height: 0px; font-size: 1px\"></div>\n<p>Trailing text</p>\n</li>\n</ol><br />\nAfter",
            ),
            (
                "rc201-464-var-single-nl-after",
                "[[ul]]\n[[li]]\n~~~~\n[[/li]]\nTrailing text\n[[/ul]]\nAfter",
                "<ul>\n<li><div style=\"clear:both; height: 0px; font-size: 1px\"></div>\n<p>Trailing text</p>\n</li>\n</ul>\nAfter",
            ),
            (
                "rc201-464-ctrl-eof",
                "[[ul]]\n[[li]]\n~~~~\n[[/li]]\nTrailing text\n[[/ul]]",
                "<ul>\n<li><div style=\"clear:both; height: 0px; font-size: 1px\"></div>Trailing text</li>\n</ul><br />\n",
            ),
            (
                "rc201-465-witness",
                "[[ul]]\n[[li]]A[[/li]]\nTail\n[[#ifexpr 0]]\n[[li]]B[[/li]]\n[[/ul]]",
                "<ul>\n<li>ATail</li>\n<li>B</li>\n</ul><br />\n",
            ),
            (
                "rc201-465-var-authored-blank",
                "[[ul]]\n[[li]]A[[/li]]\nTail\n\n[[li]]B[[/li]]\n[[/ul]]",
                "<ul>\n<li>ATail</li>\n<li>B</li>\n</ul><br />\n",
            ),
            (
                "rc201-465-var-if-empty",
                "[[ul]]\n[[li]]A[[/li]]\nTail\n[[#if 0 | yes | ]]\n[[li]]B[[/li]]\n[[/ul]]",
                "<ul>\n<li>ATail</li>\n<li>B</li>\n</ul><br />\n",
            ),
            (
                "rc201-465-var-ol-ifexpr",
                "[[ol]]\n[[li]]A[[/li]]\nTail\n[[#ifexpr 0]]\n[[li]]B[[/li]]\n[[/ol]]",
                "<ol>\n<li>ATail</li>\n<li>B</li>\n</ol><br />\n",
            ),
            (
                "rc201-465-ctrl-ifexpr-nonempty",
                "[[ul]]\n[[li]]A[[/li]]\nTail\n[[#ifexpr 1 | Mid]]\n[[li]]B[[/li]]\n[[/ul]]",
                "<ul>\n<li>ATail<br />\nMid</li>\n<li>B</li>\n</ul><br />\n",
            ),
            (
                "rc206-i481-witness",
                "|| a ||\n\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n\n|| c ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>\n<ol>\n<li>x</li>\n</ol>\n</td>\n<td>c</td>\n</tr>\n</table>",
            ),
            (
                "rc206-i481-var-ul-two-cols",
                "|| a || b ||\n\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n\n|| c || d ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n<td>\n<ul>\n<li>x</li>\n</ul>\n</td>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>",
            ),
            (
                "rc206-i481-var-ol-header-row",
                "||~ H ||\n\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n\n||~ H2 ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th>H</th>\n<td>\n<ol>\n<li>x</li>\n</ol>\n</td>\n<th>H2</th>\n</tr>\n</table>",
            ),
            (
                "rc206-i481-var-no-lead-pipe",
                "[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n\n|| c ||",
                "<ol>\n<li>x</li>\n</ol>\n|| c ||",
            ),
            (
                "rc206-i481-ctrl-unscored-ol-blank-pipe",
                "[[ol]]\n[[li]]x[[/li]]\n[[/ol]]\n\n|| c ||",
                "<ol>\n<li>x</li>\n</ol><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n</tr>\n</table>",
            ),
            (
                "rc206-i482-witness",
                "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]   \n\nAfter",
                "<p>Lead</p><ul>\n<li>a</li>\n</ul><p>After</p>",
            ),
            (
                "rc206-i482-var-ol-trail-tab",
                "Lead\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\t\n\nAfter",
                "<p>Lead</p><ol>\n<li>a</li>\n</ol><p>After</p>",
            ),
            (
                "rc206-i482-var-single-nl-after",
                "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]   \nAfter",
                "<p>Lead</p><ul>\n<li>a</li>\n</ul>\n<br />\nAfter",
            ),
            (
                "rc206-i482-ctrl-no-after-eof",
                "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
                "Lead<ul>\n<li>a</li>\n</ul>",
            ),
            (
                "rc206-i483-witness",
                "[[ul]]\n[[li]]\n* nat\n|| t1 || t2 ||\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>\n<ul>\n<li>nat</li>\n</ul>\n<table class=\"wiki-content-table\">\n<tr>\n<td>t1</td>\n<td>t2</td>\n</tr>\n</table></li>\n</ul><br />\n",
            ),
            (
                "rc206-i483-var-ol-numbered-table",
                "[[ol]]\n[[li]]\n# num\n||~ H1 ||~ H2 ||\n|| a || b ||\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>\n<ol>\n<li>num</li>\n</ol>\n<table class=\"wiki-content-table\">\n<tr>\n<th>H1</th>\n<th>H2</th>\n</tr>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></li>\n</ol><br />\n",
            ),
            (
                "rc206-i483-var-nested-ol-ul",
                "[[ol_]]\n[[li]]outer\n[[ul]]\n[[li]]\n* nat\n|| t1 || t2 ||\n[[/li]]\n[[/ul]]\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>outer<br />\n\n<ul>\n<li>\n<ul>\n<li>nat</li>\n</ul>\n<table class=\"wiki-content-table\">\n<tr>\n<td>t1</td>\n<td>t2</td>\n</tr>\n</table></li>\n</ul>\n</li>\n</ol>",
            ),
            (
                "rc206-i478-ctrl-blank-line",
                "[[size 120%]]\n\n[[ul_]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
                "<ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
            ),
            (
                "rc206-i478-ctrl-unscored-ul",
                "[[size 120%]]\n[[ul]]\n[[li]]one[[/li]]\n[[/ul]]\n[[/size]]",
                "<p><span style=\"font-size:120%;\"><br /></span></p><ul>\n<li><span style=\"font-size:120%;\">one</span></li>\n</ul>",
            ),
        ];

        let mut failures = Vec::new();
        for (id, source, expected) in cases {
            let actual = render(source);
            if actual != expected {
                failures.push(format!(
                    "CASE {id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }

    #[test]
    fn wikidot_refcorr208_and_210_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "i488-witness",
                "[[ul]]\n[[li]]\n* nat\nplain after nat\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>\n<ul>\n<li>nat</li>\n</ul>\nplain after nat<br /></li>\n</ul><br />\n",
            ),
            (
                "i488-var-hash-ol",
                "[[ol]]\n[[li]]\n# num\nplain after num\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>\n<ol>\n<li>num</li>\n</ol>\nplain after num<br /></li>\n</ol><br />\n",
            ),
            (
                "i488-var-blank-after-nat",
                "[[ul]]\n[[li]]\n* nat\n\nplain after blank\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>\n<ul>\n<li>nat</li>\n</ul>\nplain after blank<br /></li>\n</ul><br />\n",
            ),
            (
                "i489-witness",
                "[[ul]]\n[[li]]\n|| t1 || t2 ||\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>|| t1 || t2 ||<br /></li>\n</ul><br />\n",
            ),
            (
                "i489-var-ol-compact-close",
                "[[ol]]\n[[li]]\n||a||b||\n[[/li]][[/ol]]",
                "<ol>\n<li>||a||b||<br /></li>\n</ol><br />\n",
            ),
            (
                "i489-ctrl-second-line-table",
                "[[ul]]\n[[li]]\nx\n|| t1 || t2 ||\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>t1</td>\n<td>t2</td>\n</tr>\n</table></li>\n</ul><br />\n",
            ),
            (
                "i490-witness",
                "[[ul_]]\n[[li]]\nx\n|| v ||\n\nafter\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>v</td>\n</tr>\n</table>after<br /></li>\n</ul>",
            ),
            (
                "i490-var-unscored-ul",
                "[[ul]]\n[[li]]\nx\n|| v ||\n\nafter\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>v</td>\n</tr>\n</table>after<br /></li>\n</ul><br />\n",
            ),
            (
                "i490-var-multi-row-ol",
                "[[ol_]]\n[[li]]\nx\n|| a || b ||\n|| c || d ||\n\ntail line\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>tail line<br /></li>\n</ol>",
            ),
            (
                "i491-witness",
                "[[ul]]\n[[li]]\nx\n|| a ||\n* sub\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<ul>\n<li>sub</li>\n</ul>\n</li>\n</ul><br />\n",
            ),
            (
                "i491-var-scored-ol-hash",
                "[[ol_]]\n[[li]]\nx\n|| a ||\n# sub\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>\n<ol>\n<li>sub</li>\n</ol>\n</li>\n</ol>",
            ),
            (
                "i491-ctrl-table-end-li",
                "[[ul]]\n[[li]]\nx\n|| a ||\n[[/li]]\n[[li]]y[[/li]]\n[[/ul]]",
                "<ul>\n<li>x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table></li>\n<li>y</li>\n</ul><br />\n",
            ),
            (
                "i492-witness",
                ": a : b\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n: c : d",
                "<dl>\n<dt>a</dt>\n<dd>b<ul>\n<li>x</li>\n</ul>\n: c : d</dd>\n</dl>\n",
            ),
            (
                "i492-var-plain-tail",
                ": a : b\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\nplain tail",
                "<dl>\n<dt>a</dt>\n<dd>b<ol>\n<li>x</li>\n</ol>\nplain tail</dd>\n</dl>\n",
            ),
            (
                "i492-ctrl-eof-no-tail",
                ": a : b\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]",
                ": a : b<ul>\n<li>x</li>\n</ul>",
            ),
            (
                "i494-witness",
                "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]\n\nTail",
                "<p>Lead</p><ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol>\nTail",
            ),
            (
                "i494-var-three-scored-lists",
                "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]\n\n[[ul_]]\n[[li]]c[[/li]]\n[[/ul]]\n\nTail",
                "<p>Lead</p><ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol><ul>\n<li>c</li>\n</ul>\nTail",
            ),
            (
                "i494-ctrl-no-tail-eof",
                "Lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]",
                "Lead<ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol>",
            ),
            (
                "i495-witness-ul",
                "[[ul]]\n[[li]]--a\n\nb--[[/li]]\n[[/ul]]",
                "<ul>\n<li>&#8212;ab&#8212;</li>\n</ul><br />\n",
            ),
            (
                "i495-var-ol",
                "[[ol]]\n[[li]]--a\n\nb--[[/li]]\n[[/ol]]",
                "<ol>\n<li>&#8212;ab&#8212;</li>\n</ol><br />\n",
            ),
            (
                "i495-var-scored-ul",
                "[[ul_]]\n[[li]]--a\n\nb--[[/li]]\n[[/ul]]",
                "<ul>\n<li>&#8212;ab&#8212;</li>\n</ul>",
            ),
            (
                "i495-var-scored-ol-multi-blank",
                "[[ol_]]\n[[li]]--a\n\nb\n\nc--[[/li]]\n[[/ol]]",
                "<ol>\n<li>&#8212;a\n<p>b</p>\nc&#8212;</li>\n</ol>",
            ),
            (
                "i495-var-second-line-strike",
                "[[ul]]\n[[li]]--a\n\n--b--[[/li]]\n[[/ul]]",
                "<ul>\n<li>&#8212;a<span style=\"text-decoration: line-through;\">b</span></li>\n</ul><br />\n",
            ),
            (
                "i495-ctrl-first-line-strike-second-open",
                "[[ul]]\n[[li]]--a--\n\n--b[[/li]]\n[[/ul]]",
                "<ul>\n<li><span style=\"text-decoration: line-through;\">a</span>&#8212;b</li>\n</ul><br />\n",
            ),
            (
                "i495-var-trailing-table",
                "[[ul]]\n[[li]]--para1\n\npara2-- ^^up^^[[/li]]\n[[/ul]]\n\n|| a || b ||",
                "<ul>\n<li>&#8212;para1para2&#8212; <sup>up</sup></li>\n</ul><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "i495-var-scored-trailing-table",
                "[[ul_]]\n[[li]]--para1\n\npara2-- ^^up^^[[/li]]\n[[/ul]]\n\n|| a || b ||",
                "<ul>\n<li>&#8212;para1\n<p>para2&#8212; <sup>up</sup></p>\n</li>\n</ul>\n|| a || b ||",
            ),
            (
                "i495-ctrl-same-line-strike",
                "[[ul]]\n[[li]]--a b--[[/li]]\n[[/ul]]",
                "<ul>\n<li><span style=\"text-decoration: line-through;\">a b</span></li>\n</ul><br />\n",
            ),
            (
                "i495-ctrl-single-nl-strike",
                "[[ul]]\n[[li]]--a\nb--[[/li]]\n[[/ul]]",
                "<ul>\n<li><span style=\"text-decoration: line-through;\">a<br />\nb</span></li>\n</ul><br />\n",
            ),
        ];
        for &(id, source, expected) in cases {
            assert_eq!(render_wikidot(source), expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr211_parity() {
        const FN_REF: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
        const FN_HEAD: &str = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.";
        let fn_wrap =
            |body: &str| format!("<p>x{FN_REF}</p>{FN_HEAD}\n{body}</div></div>");
        let lead_fn = |mid: &str| format!("Lead{FN_REF}{mid}{FN_HEAD} f</div></div>");

        let cases: &[(&str, &str, String)] = &[
            (
                "i499-witness-ol-scored",
                "x[[footnote]]\n[[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n[[/footnote]]",
                fn_wrap("<ol>\n<li>ab</li>\n</ol>"),
            ),
            (
                "i499-var-ul-unscored",
                "x[[footnote]]\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[/footnote]]",
                fn_wrap("<ul>\n<li>ab</li>\n</ul><br />\n"),
            ),
            (
                "i499-var-ol-scored-multi-blank",
                "x[[footnote]]\n[[ol_]]\n[[li]]a\n\nb\n\nc[[/li]]\n[[/ol]]\n[[/footnote]]",
                fn_wrap("<ol>\n<li>a\n<p>b</p>\nc</li>\n</ol>"),
            ),
            (
                "i499-ctrl-footnote-para-after-list",
                "x[[footnote]]\n[[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\ntail\n[[/footnote]]",
                fn_wrap("<ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\ntail"),
            ),
            (
                "i500-witness-bof-spaces-ul",
                "[[footnoteblock]]   \n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "<br />\n<ul>\n<li>a</li>\n</ul><br />\n".to_string(),
            ),
            (
                "i500-var-bof-tab-ol",
                "[[footnoteblock]]\t\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]",
                "<br />\n<ol>\n<li>a</li>\n</ol><br />\n".to_string(),
            ),
            (
                "i500-var-bof-spaces-ul-scored",
                "[[footnoteblock]]   \n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
                "<ul>\n<li>a</li>\n</ul>".to_string(),
            ),
            (
                "i500-ctrl-bof-nospace-ul",
                "[[footnoteblock]]\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "<ul>\n<li>a</li>\n</ul><br />\n".to_string(),
            ),
            (
                "i500-ctrl-bof-spaces-para",
                "[[footnoteblock]]   \nhello",
                "<p><br />\nhello</p>".to_string(),
            ),
            (
                "i501-witness-footnote-ul-scored",
                "Lead[[footnote]]f[[/footnote]]\n[[ul_]]\n[[li]]item[[/li]]\n[[/ul]]",
                lead_fn("<ul>\n<li>item</li>\n</ul>"),
            ),
            (
                "i501-var-footnote-ol-scored",
                "Lead[[footnote]]f[[/footnote]]\n[[ol_]]\n[[li]]item[[/li]]\n[[/ol]]",
                lead_fn("<ol>\n<li>item</li>\n</ol>"),
            ),
            (
                "i501-ctrl-footnote-ul-unscored",
                "Lead[[footnote]]f[[/footnote]]\n[[ul]]\n[[li]]item[[/li]]\n[[/ul]]",
                lead_fn("<br />\n<ul>\n<li>item</li>\n</ul><br />\n"),
            ),
            (
                "i502-witness-ul-stray-li-strike",
                "[[ul]]\n[[li_]]--a[[/li]]\n\n[[li_]]b--[[/li]]\n[[/ul]]",
                "<ul>\n<li style=\"list-style: none\">[[li_]]&#8212;a[[/li]][[li_]]b&#8212;[[/li]]</li>\n</ul><br />\n".to_string(),
            ),
            (
                "i502-var-ol-scored-stray-li-strike",
                "[[ol_]]\n[[li_]]--a[[/li]]\n\n[[li_]]b--[[/li]]\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none\">[[li_]]&#8212;a[[/li]][[li_]]b&#8212;[[/li]]</li>\n</ol>".to_string(),
            ),
            (
                "i502-ctrl-same-line-stray-li-strike",
                "[[ul]]\n[[li_]]--a[[/li]] [[li_]]b--[[/li]]\n[[/ul]]",
                "<ul>\n<li style=\"list-style: none\">[[li_]]<span style=\"text-decoration: line-through;\">a[<a href=\"/li]]\">[[li_</a>]b</span>[[/li]]</li>\n</ul><br />\n".to_string(),
            ),
            (
                "i503-witness-table-cell-ul-scored",
                "[[table]]\n[[row]]\n[[cell]]\n[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>\n<ul>\n<li>a\n<p>b</p>\n</li>\n</ul>\n</td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i503-var-table-hcell-ol-unscored",
                "[[table]]\n[[row]]\n[[hcell]]\n[[ol]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<th>\n<ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\n</th>\n</tr>\n</table>".to_string(),
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
        let bib = render_wikidot(
            "Lead((bibcite k))\n[[ul_]]\n[[li]]item[[/li]]\n[[/ul]]\n[[bibliography]]\n: k : ref\n[[/bibliography]]",
        );
        assert!(
            bib.starts_with("Lead<a href=\"javascript:;\" class=\"bibcite\" id=\"bibcite-1-")
                && bib.ends_with("onclick=\"WIKIDOT.page.utils.scrollToReference('bibitem-1')\">1</a><ul>\n<li>item</li>\n</ul><div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. ref</div></div>"),
            "case i501-var-bibcite-ul-scored: {bib:?}",
        );
    }

    #[test]
    fn wikidot_refcorr214_parity() {
        const FN_REF: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
        const FN_HEAD: &str = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.";
        let fn_wrap =
            |body: &str| format!("<p>x{FN_REF}</p>{FN_HEAD}\n{body}</div></div>");
        let fn_wrap_inline =
            |body: &str| format!("<p>x{FN_REF}</p>{FN_HEAD} {body}</div></div>");
        let fnb_wrap =
            |tail: &str| format!("<p>Lead{FN_REF}</p>{FN_HEAD} f</div></div>{tail}");

        let cases: &[(&str, &str, String)] = &[
            (
                "i512-witness-ul-blank-tail",
                "x[[footnote]]\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\ntail\n[[/footnote]]",
                fn_wrap("<ul>\n<li>a</li>\n</ul><br />\ntail"),
            ),
            (
                "i512-var-ol-blank-tail",
                "x[[footnote]]\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\ntail\n[[/footnote]]",
                fn_wrap("<ol>\n<li>a</li>\n</ol><br />\ntail"),
            ),
            (
                "i512-var-ul-blank-two-paras",
                "x[[footnote]]\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\np1\n\np2\n[[/footnote]]",
                fn_wrap("<ul>\n<li>a</li>\n</ul><br />\np1\n<p>p2</p>"),
            ),
            (
                "i512-ctrl-ul-single-nl-tail",
                "x[[footnote]]\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\ntail\n[[/footnote]]",
                fn_wrap("<ul>\n<li>a</li>\n</ul>\ntail"),
            ),
            (
                "i513-witness-footnote-strike-ul-scored",
                "x[[footnote]]\n--open\n\n[[ul_]]\n[[li]]mid[[/li]]\n[[/ul]]\n\nclose--\n[[/footnote]]",
                fn_wrap_inline("<span style=\"text-decoration: line-through;\">open</span>\n<ul>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ul><span style=\"text-decoration: line-through;\">close</span>"),
            ),
            (
                "i513-var-footnote-strike-ol-scored",
                "x[[footnote]]\n--open\n\n[[ol_]]\n[[li]]mid[[/li]]\n[[/ol]]\n\nclose--\n[[/footnote]]",
                fn_wrap_inline("<span style=\"text-decoration: line-through;\">open</span>\n<ol>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ol><span style=\"text-decoration: line-through;\">close</span>"),
            ),
            (
                "i513-var-root-strike-ul-scored",
                "--open\n\n[[ul_]]\n[[li]]mid[[/li]]\n[[/ul]]\n\nclose--",
                "<p><span style=\"text-decoration: line-through;\">open</span></p><ul>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ul><span style=\"text-decoration: line-through;\">close</span>".to_string(),
            ),
            (
                "i513-ctrl-footnote-strike-ul-unscored",
                "x[[footnote]]\n--open\n\n[[ul]]\n[[li]]mid[[/li]]\n[[/ul]]\n\nclose--\n[[/footnote]]",
                fn_wrap_inline("&#8212;open\n<ul>\n<li>mid</li>\n</ul><br />\nclose&#8212;"),
            ),
            (
                "i514-witness-nonempty-fnb-spaces-ul-scored",
                "Lead[[footnote]]f[[/footnote]]\n[[footnoteblock]]   \n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
                fnb_wrap("<ul>\n<li>a</li>\n</ul>"),
            ),
            (
                "i514-var-nonempty-fnb-tab-ol-scored",
                "Lead[[footnote]]f[[/footnote]]\n[[footnoteblock]]\t\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
                fnb_wrap("<ol>\n<li>a</li>\n</ol>"),
            ),
            (
                "i514-ctrl-nonempty-fnb-spaces-ul-unscored",
                "Lead[[footnote]]f[[/footnote]]\n[[footnoteblock]]   \n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                fnb_wrap("<br />\n<br />\n<ul>\n<li>a</li>\n</ul><br />\n"),
            ),
            (
                "i515-witness-cell-lead-ul-scored",
                "[[table]]\n[[row]]\n[[cell]]lead\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>lead<ul>\n<li>a</li>\n</ul></td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i515-var-cell-lead-ul-scored-blank-li",
                "[[table]]\n[[row]]\n[[cell]]lead\n[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>a\n<p>b</p>\n</li>\n</ul></td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i515-var-hcell-lead-ol-scored",
                "[[table]]\n[[row]]\n[[hcell]]lead\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<th>lead<ol>\n<li>a</li>\n</ol></th>\n</tr>\n</table>".to_string(),
            ),
            (
                "i515-ctrl-cell-lead-ul-unscored",
                "[[table]]\n[[row]]\n[[cell]]lead\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>lead<br />\n<ul>\n<li>a</li>\n</ul></td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i516-witness-cell-ul-p-strike-next-cell",
                "[[table]]\n[[row]]\n[[cell]]\n[[ul_]]\n[[li]]a\n\nb--[[/li]]\n[[/ul]]\n[[/cell]]\n[[cell]]--c[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>\n<ul>\n<li>a\n<p>b&#8212;</p>\n</li>\n</ul>\n</td>\n<td>&#8212;c</td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i516-var-cell-ol-p-strike-next-cell-ol",
                "[[table]]\n[[row]]\n[[cell]]\n[[ol]]\n[[li]]a\n\nb--[[/li]]\n[[/ol]]\n[[/cell]]\n[[cell]]\n[[ul_]]\n[[li]]--c[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>\n<ol>\n<li>a\n<p>b&#8212;</p>\n</li>\n</ol>\n</td>\n<td>\n<ul>\n<li>&#8212;c</li>\n</ul>\n</td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i516-ctrl-cell-plain-strike-next-cell",
                "[[table]]\n[[row]]\n[[cell]]b--[[/cell]]\n[[cell]]--c[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td>b</td>\n<td>c</td>\n</tr>\n</table>".to_string(),
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr217_parity() {
        const FN_REF: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
        const FN_HEAD: &str = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.";
        const BIB: &str = "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. Entry A1</div></div>";
        let fn_wrap =
            |body: &str| format!("<p>x{FN_REF}</p>{FN_HEAD}\n{body}</div></div>");

        let cases: &[(&str, &str, String)] = &[
            (
                "i527-witness-bof-fnb-ul-table",
                "[[footnoteblock]]   \n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[table]][[row]][[cell]]g[[/cell]][[/row]][[/table]]",
                "<p><br /></p><ul>\n<li>a</li>\n</ul><table>\n<tr>\n<td>g</td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i527-var-bof-fnb-ol-table",
                "[[footnoteblock]]\t \n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]\n[[table]][[row]][[cell]]g[[/cell]][[/row]][[/table]]",
                "<p><br /></p><ol>\n<li>a</li>\n</ol><br />\n<ul>\n<li>b</li>\n</ul><table>\n<tr>\n<td>g</td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i527-ctrl-bof-fnb-ul-no-table",
                "[[footnoteblock]]   \n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]",
                "<br />\n<ul>\n<li>a</li>\n</ul><br />\n".to_string(),
            ),
            (
                "i528-witness-ul-bibliography",
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n[[bibliography]]\n: a1 : Entry A1\n[[/bibliography]]",
                format!("<ul>\n<li>x</li>\n</ul><br />\n{BIB}"),
            ),
            (
                "i528-var-ol-blank-bibliography",
                "[[ol]]\n[[li]]x[[/li]]\n[[/ol]]\n\n[[bibliography]]\n: a1 : Entry A1\n[[/bibliography]]",
                format!("<ol>\n<li>x</li>\n</ol>{BIB}"),
            ),
            (
                "i528-ctrl-ul-scored-bibliography",
                "[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[bibliography]]\n: a1 : Entry A1\n[[/bibliography]]",
                format!("<ul>\n<li>x</li>\n</ul>{BIB}"),
            ),
            (
                "i529-witness-footnote-strike-ul-ol-tail",
                "x[[footnote]]\n[[ul_]]\n[[li]]--next[[/li]]\n[[/ul]]\n\n[[ol]]\n[[li]]in-ol[[/li]]\n[[/ol]]\n\ntail--[[/footnote]]",
                fn_wrap("<ul>\n<li><span style=\"text-decoration: line-through;\">next</span></li>\n</ul>\n<ol>\n<li><span style=\"text-decoration: line-through;\">in-ol</span></li>\n</ol><span style=\"text-decoration: line-through;\"><br />\ntail</span>"),
            ),
            (
                "i529-var-root-strike-ul-blank-tail",
                "[[ul]]\n[[li]]--a[[/li]]\n[[/ul]]\n\nb--",
                "<ul>\n<li><span style=\"text-decoration: line-through;\">a</span></li>\n</ul><span style=\"text-decoration: line-through;\"><br />\nb</span>".to_string(),
            ),
            (
                "i529-ctrl-strike-across-li-blank-blocked",
                "[[ul_]]\n[[li]]--a\n\nb--[[/li]]\n[[/ul]]",
                "<ul>\n<li>&#8212;ab&#8212;</li>\n</ul>".to_string(),
            ),
            (
                "i530-witness-unclosed-ul-in-table-ol-eof",
                "[[table]][[row]][[cell]][[ul]][[li]]u[[/cell]][[/row]][[/table]]\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
                "<table>\n<tr>\n<td>\n<ul>\n<li>u</li>\n</ul>\n</td>\n</tr>\n</table>\n[[ol_]]<br />\n[[li]]a<br />\n".to_string(),
            ),
            (
                "i530-var-unclosed-ul-in-hcell-ul-eof",
                "[[table]][[row]][[hcell]][[ul]][[li]]h[[/hcell]][[/row]][[/table]]\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]",
                "<table>\n<tr>\n<th>\n<ul>\n<li>h</li>\n</ul>\n</th>\n</tr>\n</table>\n[[ul_]]<br />\n[[li]]b<br />\n".to_string(),
            ),
            (
                "i530-ctrl-closed-ul-in-table-ol-eof",
                "[[table]][[row]][[cell]][[ul]][[li]]u[[/li]][[/ul]][[/cell]][[/row]][[/table]]\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
                "<table>\n<tr>\n<td>\n<ul>\n<li>u</li>\n</ul>\n</td>\n</tr>\n</table><ol>\n<li>a</li>\n</ol>".to_string(),
            ),
            (
                "i531-witness-upper-ul-scored-ol-footnote",
                "x[[footnote]][[UL_]]\n[[LI]]a[[/LI]]\n[[/UL]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]][[/footnote]]",
                fn_wrap("<ul>\n<li>a\n<ol>\n<li>b</li>\n</ol>\n</li>\n</ul>"),
            ),
            (
                "i531-var-upper-ul-scored-blank-li-ol-footnote",
                "x[[footnote]][[UL_]]\n[[LI]]--up1\n\nup2--[[/LI]]\n[[/UL]]\n\n[[ol_]]\n[[li]]low[[/li]]\n[[/ol]][[/footnote]]",
                fn_wrap("<ul>\n<li>&#8212;up1up2&#8212;\n<ol>\n<li>low</li>\n</ol>\n</li>\n</ul>"),
            ),
            (
                "i531-ctrl-upper-ul-unscored-single-closer",
                "[[UL]]A[[ul]]B[[/ul]]",
                "A[[ul]]B<br />\n".to_string(),
            ),
            (
                "i532-witness-table-cell-strike-ul-scored",
                "[[table]][[row]][[cell]]--start\n[[ul_]]\n[[li]]mid[[/li]]\n[[/ul]]\nend--[[/cell]][[/row]][[/table]]",
                "<table>\n<tr>\n<td><span style=\"text-decoration: line-through;\">start</span><ul>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ul><span style=\"text-decoration: line-through;\">end</span></td>\n</tr>\n</table>".to_string(),
            ),
            (
                "i532-var-table-hcell-plain-ol-scored",
                "[[table]][[row]][[hcell]]lead\n[[ol_]]\n[[li]]item[[/li]]\n[[/ol]]\ntail[[/hcell]][[/row]][[/table]]",
                "<table>\n<tr>\n<th>lead<ol>\n<li>item</li>\n</ol>\ntail</th>\n</tr>\n</table>".to_string(),
            ),
            (
                "i532-ctrl-table-cell-strike-ul-unscored",
                "[[table]][[row]][[cell]]--start\n[[ul]]\n[[li]]mid[[/li]]\n[[/ul]]\nend--[[/cell]][[/row]][[/table]]",
                "<table>\n<tr>\n<td><span style=\"text-decoration: line-through;\">start<br /></span><ul>\n<li><span style=\"text-decoration: line-through;\">mid</span></li>\n</ul><span style=\"text-decoration: line-through;\">end</span></td>\n</tr>\n</table>".to_string(),
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr220_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "i542-witness-cell-lead-mixed-ul-scored-blank",
                "[[table]][[row]][[cell]]lead\n[[Ul_]]\n[[Li]]u1\n\nu2[[/Li]]\n[[/Ul]][[/cell]][[/row]][[/table]]",
                "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>u1</li>\n</ul><p>u2</p></td>\n</tr>\n</table>",
            ),
            (
                "i542-var-cell-lead-mixed-ul-scored-blank-ol",
                "[[Table]][[Row]][[Cell]]lead\n[[Ul_]]\n[[Li]]u1\n\nu2[[/Li]]\n[[/Ul]]\n[[Ol]]\n[[Li]]o1[[/Li]]\n[[/Ol]][[/Cell]][[/Row]][[/Table]]",
                "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>u1</li>\n</ul><p>u2</p><ul>\n<li>o1</li>\n</ul></td>\n</tr>\n</table>",
            ),
            (
                "i542-ctrl-cell-lead-lower-ul-scored-blank",
                "[[table]][[row]][[cell]]lead\n[[ul_]]\n[[li]]u1\n\nu2[[/li]]\n[[/ul]][[/cell]][[/row]][[/table]]",
                "<table>\n<tr>\n<td><p>lead</p><ul>\n<li>u1\n<p>u2</p>\n</li>\n</ul></td>\n</tr>\n</table>",
            ),
            (
                "i543-witness-unclosed-ol-hcell-ol-eof",
                "[[table]][[row]][[hcell]][[ol]][[li]]h[[/hcell]][[/row]][[/table]]\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]",
                "<table>\n<tr>\n<th>\n<ol>\n<li>h</li>\n</ol>\n</th>\n</tr>\n</table>\n[[ol_]]<br />\n[[li]]b<ul>\n<li style=\"list-style: none\"><br />\n\n",
            ),
            (
                "i543-var-unclosed-ol-cell-ul-eof",
                "[[table]][[row]][[cell]][[ol]][[li]]c[[/cell]][[/row]][[/table]]\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]",
                "<table>\n<tr>\n<td>\n<ol>\n<li>c</li>\n</ol>\n</td>\n</tr>\n</table>\n[[ul]]<br />\n[[li]]b<ul>\n<li style=\"list-style: none\"><br />\n\n",
            ),
            (
                "i543-ctrl-unclosed-ul-cell-ol-eof",
                "[[table]][[row]][[cell]][[ul]][[li]]u[[/cell]][[/row]][[/table]]\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
                "<table>\n<tr>\n<td>\n<ul>\n<li>u</li>\n</ul>\n</td>\n</tr>\n</table>\n[[ol_]]<br />\n[[li]]a<br />\n",
            ),
            (
                "i544-witness-root-upper-ol-scored-blank-ul",
                "[[OL_]]\n[[LI]]a[[/LI]]\n[[/OL]]\n\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]",
                "<ul>\n<li>a</li>\n</ul><ul>\n<li>b</li>\n</ul>",
            ),
            (
                "i544-var-root-upper-ul-scored-blank-ol",
                "[[UL_]]\n[[LI]]a[[/LI]]\n[[/UL]]\n\n[[ol]]\n[[li]]b[[/li]]\n[[/ol]]",
                "<ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol><br />\n",
            ),
            (
                "i544-ctrl-footnote-upper-ul-scored-blank-ol",
                "x[[footnote]][[UL_]]\n[[LI]]a[[/LI]]\n[[/UL]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]][[/footnote]]",
                "<p>x<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>a\n<ol>\n<li>b</li>\n</ol>\n</li>\n</ul></div></div>",
            ),
            (
                "i545-witness-upper-ul-scored-eof",
                "[[UL_]]\n[[LI]]u[[/LI]]\n[[/UL]]",
                "<ul>\n<li>u\n",
            ),
            (
                "i545-var-table-upper-ol-scored-eof",
                "[[table]][[row]][[cell]]t[[/cell]][[/row]][[/table]]\n[[OL_]]\n[[LI]]--o--[[/LI]]\n[[/OL]]",
                "<table>\n<tr>\n<td>t</td>\n</tr>\n</table><ul>\n<li><span style=\"text-decoration: line-through;\">o</span>\n",
            ),
            (
                "i545-ctrl-upper-ul-unscored-eof",
                "[[UL]]\n[[LI]]u[[/LI]]\n[[/UL]]",
                "<ul>\n<li>u<br />\n",
            ),
            (
                "i546-witness-strike-ul-blank-ul-scored-tail",
                "[[ul]]\n[[li]]--a[[/li]]\n[[/ul]]\n\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]\n\nc--",
                "<ul>\n<li><span style=\"text-decoration: line-through;\">a</span></li>\n</ul><span style=\"text-decoration: line-through;\"><br /></span><ul>\n<li><span style=\"text-decoration: line-through;\">b</span></li>\n</ul><span style=\"text-decoration: line-through;\">c</span>",
            ),
            (
                "i546-var-strike-ol-blank-ul-blank-tail",
                "[[ol]]\n[[li]]--a[[/li]]\n[[/ol]]\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n\nc--",
                "<ol>\n<li><span style=\"text-decoration: line-through;\">a</span></li>\n</ol><span style=\"text-decoration: line-through;\"><br /></span><ul>\n<li><span style=\"text-decoration: line-through;\">b</span></li>\n</ul><span style=\"text-decoration: line-through;\"><br />\nc</span>",
            ),
            (
                "i546-ctrl-strike-across-li-blank-blocked",
                "[[ul]]\n[[li]]--a\n\nb--[[/li]]\n[[/ul]]",
                "<ul>\n<li>&#8212;ab&#8212;</li>\n</ul><br />\n",
            ),
            (
                "i547-witness-nested-upper-ul-scored-in-ol-li",
                "[[ol_]]\n[[li]]o1\n[[UL_]]\n[[LI]]u1[[/LI]]\n[[/UL]]\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>o1</li>\n<li>u1</li>\n</ol>",
            ),
            (
                "i547-var-footnote-nested-upper-ul-scored-in-ol",
                "Fn[[footnote]][[ol_]]\n[[li]]o1\n[[UL_]]\n[[LI]]u1[[/LI]]\n[[/UL]]\n[[/li]]\n[[/ol]]\n\ntail[[/footnote]].",
                "<p>Fn<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>.</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ol>\n<li>o1</li>\n<li>u1</li>\n</ol>\ntail</div></div>",
            ),
            (
                "i547-ctrl-nested-lower-ul-scored-in-ol-li",
                "[[ol_]]\n[[li]]o1\n[[ul_]]\n[[li]]u1[[/li]]\n[[/ul]]\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>o1\n<ul>\n<li>u1</li>\n</ul>\n</li>\n</ol>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr223_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc223-01",
                "* **a\n[[ul_]]b**[[/ul]]\n",
                "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>",
            ),
            (
                "rc223-02",
                "* **a\n[[ul_]][[li_]]b**[[/li]][[/ul]]\n",
                "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>[[li_]]b</strong>[[/li]]</li>\n</ul>",
            ),
            (
                "rc223-03",
                "* ^^a\n[[ol_]]b^^[[/ol]]\n",
                "<ul>\n<li><sup>a</sup></li>\n</ul><ol>\n<li style=\"list-style: none\"><sup>b</sup></li>\n</ol>",
            ),
            (
                "rc223-04",
                "# {{a\n[[ul_]]b}}[[/ul]]\n",
                "<ol>\n<li><tt>a</tt></li>\n</ol><ul>\n<li style=\"list-style: none\"><tt>b</tt></li>\n</ul>",
            ),
            (
                "rc223-05",
                "* **a\n[[ul_]]\n[[li]]b**[[/li]]\n[[/ul]]\n",
                "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul>",
            ),
            (
                "rc223-06",
                "* **a\n\n[[ul_]]b**[[/ul]]\n",
                "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>",
            ),
            (
                "rc223-07",
                "* **a\n\n\n[[ul_]]b**[[/ul]]\n",
                "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>",
            ),
            (
                "rc223-08",
                "* //a __b --c ,,d\n[[ul_]]d,, c-- b__ a//[[/ul]]\n",
                "<ul>\n<li><em>a <span style=\"text-decoration: underline;\">b <span style=\"text-decoration: line-through;\">c <sub>d</sub></span></span></em></li>\n</ul><ul>\n<li style=\"list-style: none\"><em><span style=\"text-decoration: underline;\"><sub>d</sub> c</span> b</em> a</li>\n</ul>",
            ),
            (
                "rc223-09",
                "# **a\n * //b\n[[ol_]]\n[[li]]c// d**[[/li]]\n[[/ol]]\n",
                "<ol>\n<li><strong>a</strong>\n<ul>\n<li><strong><em>b</em></strong></li>\n</ul>\n</li>\n</ol><ol>\n<li><strong><em>c</em> d</strong></li>\n</ol>",
            ),
            (
                "rc223-10",
                "* **a\n[[ul_]]\n[[li]]b\n\nc**[[/li]]\n[[/ul]]\n",
                "<ul>\n<li>**a</li>\n</ul><ul>\n<li>bc**</li>\n</ul>",
            ),
            (
                "rc223-11",
                "[[table]][[row]][[cell]]\n* **a\n[[ul_]]b**[[/ul]]\n[[/cell]][[/row]][[/table]]\n",
                "<table>\n<tr>\n<td><ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul></td>\n</tr>\n</table>",
            ),
            (
                "rc223-12",
                "* Top **bold //ital [[footnote]]fn1 __under[[/footnote]]\n # Sub --strike ^^sup ,,sub {{tt\n[[ul_]][[li_]]in li_}} ,,end^^ --end__ //end**[[/li]][[/ul]]\n||~ Th || [[table]][[row]][[cell]]**c1[[footnote]]fn2[[/footnote]]||pipe?[[/cell]][[cell]]c2**[[/cell]][[/row]][[/table]] ||\n[[footnoteblock title=\"All In One\"]]\n",
                "<ul>\n<li>Top <strong>bold //ital<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></strong>\n<ol>\n<li><strong>Sub &#8212;strike <sup>sup ,,sub <tt>tt</tt></sup></strong></li>\n</ol>\n</li>\n</ul><ul>\n<li style=\"list-style: none\"><strong><sup><tt>[[li_]]in li_</tt> ,,end</sup> &#8212;end__ //end</strong>[[/li]]</li>\n</ul>\n||~ Th ||\n<table>\n<tr>\n<td><strong>c1<sup class=\"footnoteref\"><a id=\"footnoteref-2\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-2')\">2</a></sup>||pipe?</strong></td>\n<td>c2</td>\n</tr>\n</table><p>||</p><div class=\"footnotes-footer\"><div class=\"title\">All In One</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn1 __under</div><div class=\"footnote-footer\" id=\"footnote-2\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. fn2</div></div>",
            ),
            (
                "rc223-13",
                "* **a\n[[ul]]b**[[/ul]]\n",
                "<ul>\n<li>**a</li>\n</ul><ul>\n<li style=\"list-style: none\">b**</li>\n</ul><br />\n",
            ),
            (
                "rc223-14",
                "# ^^a\n[[ol]]\n[[li]]b^^[[/li]]\n[[/ol]]\n",
                "<ol>\n<li>^^a</li>\n</ol><ol>\n<li>b^^</li>\n</ol><br />\n",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr226_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "571-witness",
                "[[ul_]]**a[[/ul]]\n* b**\n",
                "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul>",
            ),
            (
                "571-var-ol-li-num",
                "[[ol_]]\n[[li]]^^a[[/li]]\n[[/ol]]\n# b^^\n",
                "<ol>\n<li><sup>a</sup></li>\n</ol><ol>\n<li><sup>b</sup></li>\n</ol>",
            ),
            (
                "571-var-empty-bridge",
                "* **a\n[[ul_]][[/ul]]\n* b**\n",
                "<ul>\n<li><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul>",
            ),
            (
                "571-var-blank-between",
                "[[ul_]]**a[[/ul]]\n\n* b**\n",
                "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul>",
            ),
            (
                "571-ctrl-unscored",
                "[[ul]]**a[[/ul]]\n* b**\n",
                "<ul>\n<li style=\"list-style: none\">**a</li>\n</ul><ul>\n<li>b**</li>\n</ul>",
            ),
            (
                "573-witness",
                "* **a\n[[UL_]]b**[[/ul]]\n",
                "<ul>\n<li><strong>a</strong></li>\n</ul><strong>b</strong>",
            ),
            (
                "573-var-ol-upper",
                "* **a\n[[UL_]]b**[[/ul]]\n# ^^c\n[[OL_]]d^^[[/ol]]\n",
                "<ul>\n<li><strong>a</strong></li>\n</ul><strong>b</strong><ol>\n<li><sup>c</sup></li>\n</ol><sup>d</sup>",
            ),
            (
                "573-var-blank-upper",
                "# {{a\n\n[[UL_]]b}}[[/ul]]\n",
                "<ol>\n<li><tt>a</tt></li>\n</ol><tt>b</tt>",
            ),
            (
                "573-ctrl-unscored-upper",
                "* **a\n[[UL]]b**[[/ul]]\n",
                "<ul>\n<li>**a</li>\n</ul>\nb**<br />\n",
            ),
            (
                "576-witness",
                "[[ul]]\n[[li]]\n* **a\n[[ul_]]b**[[/ul]]\n[[/li]]\n[[/ul]]\n",
                "<ul>\n<li>\n<ul>\n<li><strong>a</strong></li>\n</ul>\n\n<ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>\n</li>\n</ul><br />\n",
            ),
            (
                "576-var-nested-ol",
                "[[ol]]\n[[li]]\n# ^^a\n[[ol_]]b^^[[/ol]]\n[[/li]]\n[[/ol]]\n",
                "<ol>\n<li>\n<ol>\n<li><sup>a</sup></li>\n</ol>\n\n<ol>\n<li style=\"list-style: none\"><sup>b</sup></li>\n</ol>\n</li>\n</ol><br />\n",
            ),
            (
                "576-ctrl-unscored-nested",
                "[[ul]]\n[[li]]\n* **a\n[[ul]]b**[[/ul]]\n[[/li]]\n[[/ul]]\n",
                "<ul>\n<li>\n<ul>\n<li>**a</li>\n</ul>\n\n<ul>\n<li style=\"list-style: none\">b**</li>\n</ul>\n</li>\n</ul><br />\n",
            ),
            (
                "577-witness",
                "* //c\n [[ul_]]d//[[/ul]]\n",
                "<ul>\n<li><em>c</em></li>\n</ul><ul>\n<li style=\"list-style: none\"><em>d</em></li>\n</ul>",
            ),
            (
                "577-var-multi-space-ol",
                "# __a\n  [[ol_]]b__[[/ol]]\n",
                "<ol>\n<li><span style=\"text-decoration: underline;\">a</span></li>\n</ol><ol>\n<li style=\"list-style: none\"><span style=\"text-decoration: underline;\">b</span></li>\n</ol>",
            ),
            (
                "577-ctrl-unscored-indent",
                "* //c\n [[ul]]d//[[/ul]]\n",
                "<ul>\n<li>//c</li>\n</ul><ul>\n<li style=\"list-style: none\">d//</li>\n</ul><br />\n",
            ),
            (
                "579-witness",
                "|| **a || b ||\n[[ul_]]c**[[/ul]]\n",
                "|| <strong>a || b ||</strong><ul>\n<li style=\"list-style: none\"><strong>c</strong></li>\n</ul>",
            ),
            (
                "579-var-full-table",
                "|| **a || b ||\n[[ul_]]c** //d[[/ul]]\n|| e// || f ||\n",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><strong>a</strong></td>\n<td>b</td>\n<td>\n<ul>\n<li style=\"list-style: none\">c <em>d</em></li>\n</ul>\n</td>\n<td>e</td>\n<td>f</td>\n</tr>\n</table>",
            ),
            (
                "579-ctrl-unscored-pipe",
                "|| **a || b ||\n[[ul]]c**[[/ul]]\n",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>**a</td>\n<td>b</td>\n</tr>\n</table><ul>\n<li style=\"list-style: none\">c**</li>\n</ul><br />\n",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr229_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "590-witness-pipe-upper-ul",
                "|| **a || b ||\n[[UL_]]c**[[/ul]]",
                "|| <strong>a || b ||c</strong>",
            ),
            (
                "590-witness-pipe-indented-ul",
                "|| //d || e ||\n [[ul_]]f//[[/ul]]",
                "|| <em>d || e ||</em><ul>\n<li style=\"list-style: none\"><em>f</em></li>\n</ul>",
            ),
            (
                "590-var-pipe-upper-ol",
                "|| __a || b ||\n[[OL_]]c__[[/ol]]",
                "|| <span style=\"text-decoration: underline;\">a || b ||c</span>",
            ),
            (
                "590-var-pipe-indented-ol",
                "|| ^^a || b ||\n  [[ol_]]c^^[[/ol]]",
                "|| <sup>a || b ||</sup><ol>\n<li style=\"list-style: none\"><sup>c</sup></li>\n</ol>",
            ),
            (
                "590-ctrl-pipe-unscored-indented",
                "|| //d || e ||\n [[ul]]f//[[/ul]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>//d</td>\n<td>e</td>\n</tr>\n</table><ul>\n<li style=\"list-style: none\">f//</li>\n</ul><br />\n",
            ),
            (
                "591-witness-cell-pipe-ul",
                "[[table]][[row]][[cell]]\n|| a || b ||\n[[ul_]]c[[/ul]]\n[[/cell]][[hcell]]H[[/hcell]][[/row]][[/table]]",
                "[[table]][[row]][[cell]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "591-witness-pipe-blank-ul-pipe-li",
                "|| **a || b ||\n\n[[ul_]]c**[[/ul]]\n\n|| //d || e ||\n[[ul_]]\n[[li]]f\n\ng//[[/li]]\n[[/ul]]",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><strong>a</strong></td>\n<td>b</td>\n<td>\n<ul>\n<li style=\"list-style: none\">c</li>\n</ul>\n</td>\n<td>//d</td>\n<td>e</td>\n</tr>\n</table>\ng//",
            ),
            (
                "591-var-cell-pipe-ol",
                "[[table]][[row]][[cell]]\n|| x || y ||\n[[ol_]]z[[/ol]]\n[[/cell]][[/row]][[/table]]",
                "[[table]][[row]][[cell]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table>",
            ),
            (
                "591-ctrl-cell-pipe-unscored",
                "[[table]][[row]][[cell]]\n|| a || b ||\n[[ul]]c[[/ul]]\n[[/cell]][[hcell]]H[[/hcell]][[/row]][[/table]]",
                "<table>\n<tr>\n<td><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><ul>\n<li style=\"list-style: none\">c</li>\n</ul></td>\n<th>H</th>\n</tr>\n</table>",
            ),
            (
                "592-witness-bib-before-ul",
                "[[bibliography]]\n: r1 : **a\n[[/bibliography]]\n[[ul_]]b**[[/ul]]",
                "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. <strong>a</strong></div></div><ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul>",
            ),
            (
                "592-witness-ul-before-bib",
                "[[ul_]]**a[[/ul]]\n[[bibliography]]\n: r2 : b**\n[[/bibliography]]",
                "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><div class=\"bibitems\"><div class=\"title\"><strong>Bibliography</strong></div><div class=\"bibitem\" id=\"bibitem-1\"><strong>1. b</strong></div></div>",
            ),
            (
                "592-var-bib-before-ol-blank",
                "[[bibliography]]\n: r1 : //a\n[[/bibliography]]\n\n[[ol_]]b//[[/ol]]",
                "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. <em>a</em></div></div><ol>\n<li style=\"list-style: none\"><em>b</em></li>\n</ol>",
            ),
            (
                "592-ctrl-bib-before-unscored",
                "[[bibliography]]\n: r1 : **a\n[[/bibliography]]\n[[ul]]b**[[/ul]]",
                "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. **a</div></div><ul>\n<li style=\"list-style: none\">b**</li>\n</ul><br />\n",
            ),
            (
                "593-witness-footnote-prose-ul",
                "Lead[[footnote]]\n**a\n[[ul_]]b**[[/ul]]\n[[/footnote]]\n[[footnoteblock]]",
                "<p>Lead<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. <strong>a</strong>\n<ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul></div></div>",
            ),
            (
                "593-var-footnote-prose-ol",
                "Lead[[footnote]]\n//a\n[[ol_]]b//[[/ol]]\n[[/footnote]]\n[[footnoteblock]]",
                "<p>Lead<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. <em>a</em>\n<ol>\n<li style=\"list-style: none\"><em>b</em></li>\n</ol></div></div>",
            ),
            (
                "593-ctrl-footnote-prose-unscored",
                "Lead[[footnote]]\n**a\n[[ul]]b**[[/ul]]\n[[/footnote]]\n[[footnoteblock]]",
                "<p>Lead<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. <strong>a<br /></strong>\n<ul>\n<li style=\"list-style: none\"><strong>b</strong></li>\n</ul><br />\n</div></div>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
        let bib = render_wikidot(
            "|| ((BIBCITE r1)) || ((bibcite  r1 )) ||\n[[ul_]]((bibcite r1)) and ((bibcite r2))[[/ul]]\n[[bibliography]]\n: r1 : Ref one\n: r2 : Ref two\n[[/bibliography]]",
        );
        assert!(
            bib.starts_with(
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"javascript:;\" class=\"bibcite\" id=\"bibcite-1-"
            ) && bib.ends_with(
                "\" onclick=\"WIKIDOT.page.utils.scrollToReference('bibitem-1')\">1</a></td>\n<td>((bibcite r1 ))</td>\n</tr>\n</table>"
            ),
            "case 591-witness-pipe-ul-bib: {bib:?}"
        );
    }

    #[test]
    fn wikidot_refcorr234_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "i607-witness-mixed-ul-attrs",
                "[[Ul class=\"outer\"]]\n[[Li]]Item 1[[/Li]]\n[[/Ul]]",
                "<ul>\n<li>Item 1<br />\n",
            ),
            (
                "i607-witness-upper-ul-attrs",
                "[[UL class=\"outer\"]]\n[[LI]]Item 1[[/LI]]\n[[/UL]]",
                "<ul>\n<li>Item 1<br />\n",
            ),
            (
                "i607-var-mixed-ol-style-id",
                "[[Ol style=\"color:red\" id=\"ol1\"]]\n[[Li]]Item A[[/Li]]\n[[/Ol]]",
                "<ul>\n<li>Item A<br />\n",
            ),
            (
                "i607-var-upper-ol-scored-attrs",
                "[[OL_ class=\"scored\"]]\n[[LI]]Scored A[[/LI]]\n[[/OL]]",
                "<ul>\n<li>Scored A\n",
            ),
            (
                "i607-var-upper-ul-scored-sibling-attrs",
                "[[UL_ class=\"first\"]]\n[[LI]]First[[/LI]]\n[[/UL]]\n\n[[ul class=\"second\"]]\n[[li]]Second[[/li]]\n[[/ul]]",
                "<ul>\n<li>First</li>\n</ul><ul class=\"second\">\n<li>Second</li>\n</ul><br />\n",
            ),
            (
                "i607-var-mixed-ul-li-attrs",
                "[[Ul class=\"outer\"]]\n[[Li class=\"inner\"]]Item 1[[/Li]]\n[[/Ul]]",
                "<ul>\n<li class=\"inner\">Item 1<br />\n",
            ),
            (
                "i607-ctrl-lower-ul-attrs",
                "[[ul class=\"outer\"]]\n[[li class=\"inner\"]]Item 1[[/li]]\n[[/ul]]",
                "<ul class=\"outer\">\n<li class=\"inner\">Item 1</li>\n</ul><br />\n",
            ),
            (
                "i608-witness-ul-li-native-bullet",
                "[[Ul]]\n[[Li]]A\n* Native\n[[LI]]B[[/LI]]\n[[/Li]]\n[[/Ul]]",
                "<ul>\n<li>A</li>\n</ul><ul>\n<li>Native</li>\n</ul>\n[[LI]]B[[/LI]]<br />\n<br />\n",
            ),
            (
                "i608-witness-ul-li-unclosed-ol-scored",
                "[[Ul class=\"outer\"]]\n[[Li]]Outer\n[[ol_]]\n[[li_]]Sub[[/li_]]\n[[/ol_]]\n[[/Li]]\n[[/Ul]]",
                "<ul>\n<li>Outer<br />\n[[ol_]]<br />\n[[li_]]Sub[[/li_]]<br />\n[[/ol_]]<br />\n<br />\n",
            ),
            (
                "i608-witness-full-nested-mixed-native",
                "[[Ul class=\"outer\"]]\n[[Li]]Outer item 1\n[[ol_ style=\"color:red\"]]\n[[li_]]Scored sub 1\n* Native inside li_\n # Nested native\n[[/li_]]\n[[LI]]Unscored sub 2\n[[ul_]]\n[[li]]Deepest item[[/li]]\n[[/ul_]]\n[[/LI]]\n[[/ol_]]\n[[/Li]]\n[[/Ul]]",
                "<ul>\n<li>Outer item 1<br />\n[[ol_ style=&quot;color:red&quot;]]<br />\n[[li_]]Scored sub 1</li>\n</ul><ul>\n<li>Native inside li_\n<ol>\n<li>Nested native</li>\n</ol>\n</li>\n</ul>\n[[/li_]]<br />\n[[LI]]Unscored sub 2<br />\n[[ul_]]<br />\n[[li]]Deepest item[[/li]]<br />\n[[/ul_]]<br />\n[[/LI]]<br />\n[[/ol_]]<br />\n<br />\n",
            ),
            (
                "i608-var-ol-li-native-number",
                "[[Ol]]\n[[Li]]Lead\n# One\n # Two\n[[/Li]]\n[[/Ol]]",
                "<ul>\n<li>Lead</li>\n</ul><ol>\n<li>One\n<ol>\n<li>Two</li>\n</ol>\n</li>\n</ol><br />\n",
            ),
            (
                "i608-var-upper-ul-scored-native-bullet",
                "[[UL_]]\n[[LI]]Lead\n* Native\n[[/LI]]\n[[/UL]]",
                "<ul>\n<li>Lead</li>\n</ul><ul>\n<li>Native</li>\n</ul>",
            ),
            (
                "i608-var-upper-ul-nested-closed-lower-ol",
                "[[Ul class=\"outer\"]]\n[[Li]]Outer\n[[ol]]\n[[li]]Inner[[/li]]\n[[/ol]]\n[[/Li]]\n[[/Ul]]",
                "<ul>\n<li>Outer<br /></li>\n</ul><ol>\n<li>Inner</li>\n</ol><br />\n",
            ),
            (
                "i608-ctrl-lower-ul-li-native-bullet",
                "[[ul]]\n[[li]]Outer\n* Native\n[[li]]Next[[/li]]\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>Outer\n<ul>\n<li>Native</li>\n</ul>\n[[li]]Next[[/li]]<br /></li>\n</ul><br />\n",
            ),
            (
                "i608-ctrl-lower-ul-unclosed-ol-scored-native",
                "[[ul class=\"outer\"]]\n[[li]]Outer\n[[ol_ style=\"color:red\"]]\n[[li_]]Sub\n* Native\n[[/li_]]\n[[li]]Next[[/li]]\n[[/ol_]]\n[[/li]]\n[[/ul]]",
                "<ul class=\"outer\">\n<li>Outer<br />\n[[ol_ style=&quot;color:red&quot;]]<br />\n[[li_]]Sub\n<ul>\n<li>Native</li>\n</ul>\n[[/li_]]<br />\n[[li]]Next[[/li]]<br />\n[[/ol_]]<br /></li>\n</ul><br />\n",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr235_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "i616-witness-color-ol-eof",
                "##green|After[[ol]]\n[[li]]Inside##[[/li]]\n[[/ol]]",
                "<span style=\"color: green\">After</span><ol>\n<li><span style=\"color: green\">Inside</span></li>\n</ol><br />\n",
            ),
            (
                "i616-witness-ul-scored-then-color-ol",
                "[[ul_]]\n[[li]]A[[/li]]\n[[/ul]]\n##green|After[[ol]]\n[[li]]Inside##[[/li]]\n[[/ol]]",
                "<ul>\n<li>A</li>\n</ul><span style=\"color: green\">After</span><ol>\n<li><span style=\"color: green\">Inside</span></li>\n</ol><br />\n",
            ),
            (
                "i616-var-hex-color-ol-eof",
                "###ff0088|HexLead[[ol]]\n[[li]]HexBody##[[/li]]\n[[/ol]]",
                "<span style=\"color: #ff0088\">HexLead</span><ol>\n<li><span style=\"color: #ff0088\">HexBody</span></li>\n</ol><br />\n",
            ),
            (
                "i616-var-ol-scored-then-color-ul",
                "[[ol_]]\n[[li]]One[[/li]]\n[[/ol]]\n##blue|Lead[[ul]]\n[[li]]Body##[[/li]]\n[[/ul]]",
                "<ol>\n<li>One</li>\n</ol><span style=\"color: blue\">Lead</span><ul>\n<li><span style=\"color: blue\">Body</span></li>\n</ul><br />\n",
            ),
            (
                "i616-ctrl-plain-ol-eof",
                "After [[ol]]\n[[li]]Inside[[/li]]\n[[/ol]]",
                "After<ol>\n<li>Inside</li>\n</ol><br />\n",
            ),
            (
                "i617-witness-ul-loose-prefix-eof",
                "[[Ul]]\nLoose\n[[Li]]Item[[/Li]]\n[[/Ul]]",
                "Loose<ul>\n<li>Item<br />\n",
            ),
            (
                "i617-witness-ul-loose-prefix-tail",
                "[[Ul]]\nLoose\n[[Li]]Item[[/Li]]\n[[/Ul]]\n\nTail",
                "<p>Loose</p><ul>\n<li>Item<br />\nTail</li>\n</ul>",
            ),
            (
                "i617-witness-ul-loose-before-and-after",
                "[[Ul class=\"loose\"]]\nLoose before first Li\n[[Li style=\"font-weight:bold\"]]Middle item[[/Li]]\nLoose after Li\n[[/Ul]]\n\nTrailing paragraph",
                "<p>Loose before first Li</p><ul>\n<li style=\"font-weight:bold\">Middle itemLoose after Li<br />\nTrailing paragraph</li>\n</ul>",
            ),
            (
                "i617-var-ol-loose-prefix-eof",
                "[[Ol]]\nLoose ol\n[[Li]]Item[[/Li]]\n[[/Ol]]",
                "Loose ol<ul>\n<li>Item<br />\n",
            ),
            (
                "i617-var-upper-ul-loose-prefix-two-li",
                "[[UL]]\nIntro\n[[LI]]One[[/LI]]\n[[LI]]Two[[/LI]]\n[[/UL]]\n\nEnd",
                "<p>Intro</p><ul>\n<li>One</li>\n<li>Two<br />\nEnd</li>\n</ul>",
            ),
            (
                "i617-ctrl-lower-ul-loose-prefix",
                "[[ul]]\nLoose\n[[li]]Item[[/li]]\n[[/ul]]",
                "<ul>\n<li style=\"list-style: none\">Loose</li>\n<li>Item</li>\n</ul><br />\n",
            ),
            (
                "i618-witness-scored-ol-pipe-tail",
                "[[ol_]]\n[[li]]First\n\nSecond\n||~ K ||\n|| 1 ||\n\nThird[[/li]]\n[[/ol]]\nTail",
                "<ol>\n<li>FirstSecond<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>K</th>\n</tr>\n<tr>\n<td>1</td>\n</tr>\n</table>\n<p>Third</p>\n</li>\n</ol>\nTail",
            ),
            (
                "i618-witness-scored-ol-pipe-eof",
                "[[ol_]]\n[[li]]First\n\nSecond\n||~ K ||\n|| 1 ||\n\nThird[[/li]]\n[[/ol]]",
                "<ol>\n<li>FirstSecond<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>K</th>\n</tr>\n<tr>\n<td>1</td>\n</tr>\n</table>Third</li>\n</ol>",
            ),
            (
                "i618-var-scored-ul-pipe-eof",
                "[[ul_]]\n[[li]]Alpha\n\nBeta\n||~ H ||~ I ||\n|| a || b ||\n\nGamma[[/li]]\n[[/ul]]",
                "<ul>\n<li>AlphaBeta<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>H</th>\n<th>I</th>\n</tr>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>Gamma</li>\n</ul>",
            ),
            (
                "i618-var-scored-ol-footnote-pipe-tail",
                "[[ol_ style=\"padding-left:20px\"]]\n[[li]]First para[[footnote]]Fn in scored ol_[[/footnote]]\n\nSecond para\n||~ K ||~ V ||\n|| 1 || 2 ||\n\nThird para after pipe table[[/li]]\n[[/ol]]\nTrailing line after ol_\n\n[[footnoteblock]]",
                "<ol style=\"padding-left:20px\">\n<li>First para<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>Second para<br />\n<table class=\"wiki-content-table\">\n<tr>\n<th>K</th>\n<th>V</th>\n</tr>\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n</table>\n<p>Third para after pipe table</p>\n</li>\n</ol>\nTrailing line after ol_\n<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. Fn in scored ol_</div></div>",
            ),
            (
                "i618-ctrl-scored-ol-three-paras",
                "[[ol_]]\n[[li]]First\n\nSecond\n\nThird[[/li]]\n[[/ol]]",
                "<ol>\n<li>First\n<p>Second</p>\nThird</li>\n</ol>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr233_589_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "589-witness",
                "[[UL_]]**a[[/ul]]\n* b**\n[[OL_]]^^c[[/ol]]\n# d^^",
                "<strong>a</strong><ul>\n<li><strong>b</strong></li>\n</ul><sup>c</sup><ol>\n<li><sup>d</sup></li>\n</ol>",
            ),
            (
                "589-var-lower",
                "[[ul_]]**a[[/ul]]\n* b**\n[[ol_]]^^c[[/ol]]\n# d^^",
                "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul><ol>\n<li style=\"list-style: none\"><sup>c</sup></li>\n</ol><ol>\n<li><sup>d</sup></li>\n</ol>",
            ),
            (
                "589-ctrl-trailing-text",
                "[[UL_]]**a[[/ul]]\n* b**\n[[OL_]]^^c[[/ol]]\n# d^^\ntrailing",
                "<strong>a</strong><ul>\n<li><strong>b</strong></li>\n</ul><sup>c</sup><ol>\n<li><sup>d</sup></li>\n</ol><p>trailing</p>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr240_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc240_01_i629_div_scored_ol_blank_li",
                "[[div_]]\n[[ol]]\n[[li]]\na\n\nb\n[[/li]]\n[[/ol]]\n[[/div]]",
                "<div><ol>\n<li>ab<br /></li>\n</ol></div>",
            ),
            (
                "rc240_02_i629_collapsible_div_scored_ul_scored_blank",
                "[[collapsible show=\"O\" hide=\"C\"]]\n[[div_]]\n[[ul_]]\n[[li]]a[[/li]]\nloose\n[[li]]\nb1\n\nb2\n[[/li]]\n[[/ul]]\n[[/div]]\n[[/collapsible]]",
                "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">O</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">C</a></div><div class=\"collapsible-block-content\"><div><ul>\n<li>aloose</li>\n<li>b1b2<br /></li>\n</ul></div></div></div></div>",
            ),
            (
                "rc240_03_i629_ctrl_div_unscored_ol_blank_li",
                "[[div]]\n[[ol]]\n[[li]]\na\n\nb\n[[/li]]\n[[/ol]]\n[[/div]]",
                "<div><ol>\n<li>a\n<p>b<br /></p>\n</li>\n</ol></div>",
            ),
            (
                "rc240_04_i630_ul_scored_deflist_blank_native",
                "[[ul_]]\n[[li]]\n: a : 1\n: b : 2\n\n* n\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>: a : 1<br />\n<dl>\n<dt>b</dt>\n<dd>2</dd>\n</dl>\n\n<ul>\n<li>n</li>\n</ul>\n</li>\n</ul>",
            ),
            (
                "rc240_05_i630_div_scored_ul_scored_deflist_native",
                "[[div_]]\n[[ul_]]\n[[li]]\n: a : 1\n: b : 2\n\n* n\n[[/li]]\n[[/ul]]\n[[/div]]",
                "<div><ul>\n<li>: a : 1<br />\n<dl>\n<dt>b</dt>\n<dd>2</dd>\n</dl>\n\n<ul>\n<li>n</li>\n</ul>\n</li>\n</ul></div>",
            ),
            (
                "rc240_06_i630_ctrl_ul_unscored_deflist_native",
                "[[ul]]\n[[li]]\n: a : 1\n: b : 2\n\n* n\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>: a : 1<br />\n<dl>\n<dt>b</dt>\n<dd>2</dd>\n</dl>\n\n<ul>\n<li>n</li>\n</ul>\n</li>\n</ul><br />\n",
            ),
            (
                "rc240_07_i631_ul_blockquote_around_li",
                "[[ul]]\n> before\n[[li]]\n> in\n[[/li]]\n> after\n[[/ul]]",
                "<ul>\n<li style=\"list-style: none; display: inline\"><blockquote><p>before</p></blockquote></li>\n<li><blockquote><p>in</p></blockquote><blockquote><p>after</p></blockquote></li>\n</ul><br />\n",
            ),
            (
                "rc240_08_i631_var_ol_blockquote_around_li",
                "[[ol]]\n> before\n[[li]]\n> in\n[[/li]]\n> after\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none; display: inline\"><blockquote><p>before</p></blockquote></li>\n<li><blockquote><p>in</p></blockquote><blockquote><p>after</p></blockquote></li>\n</ol><br />\n",
            ),
            (
                "rc240_09_i632_ul_scored_ol_nat_loose_post",
                "[[ul_]]\n[[li]]\nlead\n\n[[ol]]\n[[li]]in[[/li]]\n[[/ol]]\n* n\n # m\n[[/li]]\nloose\n[[li]]b[[/li]]\n[[/ul]]\npost",
                "<ul>\n<li>lead\n<ol>\n<li>in</li>\n</ol>\n\n<ul>\n<li>n\n<ol>\n<li>m</li>\n</ol>\n</li>\n</ul>\n\n<p>loose</p>\n</li>\n<li>b</li>\n</ul>\npost",
            ),
            (
                "rc240_10_i632_ctrl_ul_scored_nat_loose_eof",
                "[[ul_]]\n[[li]]\n* a\n[[/li]]\nloose\n[[li]]b[[/li]]\n[[/ul]]",
                "<ul>\n<li>\n<ul>\n<li>a</li>\n</ul>\nloose</li>\n<li>b</li>\n</ul>",
            ),
            (
                "rc240_11_i633_div_ul_scored_div_scored_loose_full",
                "[[div id=\"d-out\"]]\npre-list\n[[ul_]]\nloose-before\n[[li id=\"l-in\" style=\"padding:1px;\"]]\n[[div_ class=\"d-in\"]]\ninside scored div\n\nsecond para\n[[/div]]\ntail in li\n[[/li]]\nloose-after\n[[/ul]]\npost-list\n[[/div]]",
                "<div id=\"u-d-out\">pre-list<ul>\n<li style=\"list-style: none\">loose-before</li>\n<li id=\"u-l-in\" style=\"padding:1px;\"><div class=\"d-in\">inside scored divsecond para</div><br />\ntail in li<br />\nloose-after</li>\n</ul>\npost-list</div>",
            ),
            (
                "rc240_12_i633_div_ul_scored_crossed_div_tail_loose",
                "[[div]]\n[[ul_]]\n[[li]]\n[[div_]]d[[/div]]\ntail\n[[/li]]\nloose\n[[/ul]]\n[[/div]]",
                "<div><ul>\n<li>[[div_]]d</li>\n</ul></div><br />\ntail<br />\nloose[[/div]]",
            ),
            (
                "rc240_13_i634_mc_ol_scored_mixed_close_tail",
                "[[Ol_]]\n[[Li]]a\n* n\n[[/Li]]\n[[li]]b[[/li]]\n[[/oL]]\ntail",
                "<ul>\n<li>a</li>\n</ul><ul>\n<li>n</li>\n</ul><ul>\n<li>btail</li>\n</ul>",
            ),
            (
                "rc240_14_i634_mc_ul_then_text_then_ol_scored",
                "[[Ul]][[Li]]u[[/Li]][[/Ul]]\nmid\n[[Ol_]][[Li]]o[[/Li]][[/Ol]]",
                "<ul>\n<li>umid</li>\n<li>o\n",
            ),
            (
                "rc240_15_i635_mc_ul_nested_ol_scored_after",
                "[[Ul]]\n[[Li]]a\n[[ol_]]\n[[Li]]b[[/Li]]\n[[/ol]]\n[[/Li]]\n[[/Ul]]\nafter",
                "<ul>\n<li>a</li>\n</ul><ol>\n<li>b</li>\n</ol>\nafter",
            ),
            (
                "rc240_16_i635_div_mc_ul_unclosed_li",
                "[[div]]\n[[UL]]\n[[LI]]first\n[[LI]]second\n[[/LI]]\n[[/UL]]\n[[/div]]",
                "<div><ul>\n<li>first<br />\n[[LI]]second<br /></li>\n</ul></div>",
            ),
            (
                "rc240_17_i635_collapsible_mc_ol_inline",
                "[[collapsible show=\"M\" hide=\"N\"]]\n[[Ol]] [[Li]]x[[/Li]] [[/Ol]]\n[[/collapsible]]",
                "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">M</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">N</a></div><div class=\"collapsible-block-content\"><ul>\n<li>x</li>\n</ul></div></div></div>",
            ),
            (
                "rc240_18_i635_ctrl_mc_ul_loose_prefix_tail",
                "[[Ul]]\nLoose\n[[Li]]Item[[/Li]]\n[[/Ul]]\n\nTail",
                "<p>Loose</p><ul>\n<li>Item<br />\nTail</li>\n</ul>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr244_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc244-01",
                "[[ul_]]\n[[li]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\ntail\n[[/li]]\n[[/ul]]",
                "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table>tail<br /></li>\n</ul>",
            ),
            (
                "rc244-02",
                "[[ul]]\n[[li]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\ntail\n[[/li]]\n[[/ul]]",
                "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table>tail<br /></li>\n</ul><br />\n",
            ),
            (
                "rc244-03",
                "[[ol_]]\n[[li_]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\ntail\n[[/li]]\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none\">[[li_]]<table>\n<tr>\n<td>x</td>\n</tr>\n</table>tail<br />\n[[/li]]</li>\n</ol>",
            ),
            (
                "rc244-04",
                "[[ul_]]\n[[li]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\ntail\n[[/li]]\n[[/ul]]\n\nafter",
                "<ul>\n<li><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\n<p>tail<br /></p>\n</li>\n</ul>\nafter",
            ),
            (
                "rc244-05",
                "[[blockquote]]\n[[ul_]][[li_]]x[[/li]][[/ul]]\n[[/blockquote]]\n[[ul]][[li]]y[[/li]][[/ul]]",
                "[[blockquote]]<ul>\n<li style=\"list-style: none\">[[li_]]x[[/li]]</li>\n</ul>\n[[/blockquote]]<br />\n<ul>\n<li>y</li>\n</ul><br />\n",
            ),
            (
                "rc244-06",
                "[[blockquote]]\n[[ul_]][[li_]]x[[/li]][[/ul]]\n[[/blockquote]]",
                "<p>[[blockquote]]</p><ul>\n<li style=\"list-style: none\">[[li_]]x[[/li]]</li>\n</ul>\n[[/blockquote]]",
            ),
            (
                "rc244-07",
                "lead\n[[ol_]][[li]]x[[/li]][[/ol]]\nmid\n[[ol]][[li]]y[[/li]][[/ol]]",
                "lead<ol>\n<li>x</li>\n</ol>\nmid<br />\n<ol>\n<li>y</li>\n</ol><br />\n",
            ),
            (
                "rc244-08",
                "lead\n[[ul_]][[li_]]x[[/li]][[/ul]]\nmid\n[[ul]][[li]]y[[/li]][[/ul]]\n\nafter",
                "<p>lead</p><ul>\n<li style=\"list-style: none\">[[li_]]x[[/li]]</li>\n</ul>\nmid<br />\n<ul>\n<li>y</li>\n</ul><br />\nafter",
            ),
            (
                "rc244-09",
                "[[div_]]\n[[ul]]\n[[li_]][[div]]d[[/div]][[/li]]\n[[li]]u\n[[/ul]]\n[[/li]]\n[[/div]]",
                "<div><ul>\n<li style=\"list-style: none\">[[li_]][[div]]d</li>\n</ul></div>\n[[/li]]<br />\n[[li]]u[[/li]]<br />\n[[/div]]",
            ),
            (
                "rc244-10",
                "[[div_]]\n[[ol]]\n[[li_]][[div]]d[[/div]][[/li]]\n[[li]]u\n[[/ol]]\n[[/li]]\n[[/div]]",
                "<div><ol>\n<li style=\"list-style: none\">[[li_]][[div]]d</li>\n</ol></div>\n[[/li]]<br />\n[[li]]u<ul>\n<li style=\"list-style: none\">[[/li]]<br />\n[[/div]]\n",
            ),
            (
                "rc244-11",
                "[[ul]]\n[[li_]]d[[/li]]\n[[li]]u\n[[/ul]]\n[[/li]]",
                "<ul>\n<li style=\"list-style: none\">[[li_]]d[[/li]]<br />\n[[li]]u</li>\n</ul>\n[[/li]]",
            ),
            (
                "rc244-12",
                "[[div_]]\n[[ul]]\n[[li_]][[div]]d[[/div]][[/li]]\n[[li]]u\n[[/ul]]\ntail\n[[/div]]",
                "<div><ul>\n<li style=\"list-style: none\">[[li_]][[div]]d</li>\n</ul></div>\n[[/li]]<br />\n[[li]]utail<br />\n[[/div]]",
            ),
            (
                "rc244-13",
                "[[OL_]]\n[[LI_]]x[[/lI]]\n[[/oL]]",
                "[[LI_]]x[[/lI]]",
            ),
            (
                "rc244-14",
                "[[UL_]]\n[[LI_]]x[[/lI]]\n[[/uL]]",
                "[[LI_]]x[[/lI]]",
            ),
            (
                "rc244-15",
                "[[OL]]\n[[LI_]]x[[/lI]]\n[[/oL]]",
                "[[LI_]]x[[/lI]]<br />\n",
            ),
            (
                "rc244-16",
                "[[OL_]]\n[[LI]]x[[/lI]]\n[[/oL]]",
                "<ul>\n<li>x\n",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn utf8_multibyte_list_helpers_do_not_panic() {
        let bib_prefix = "あいうえおかきx";
        assert!(
            find_adjacent_preceding_bibliography_values(bib_prefix, bib_prefix.len())
                .is_none()
        );

        let inputs = [
            // Multibyte prefix landing mid-char at len - 10 ([[/table]]) and len - 17 ([[/bibliography]])
            "あいうえおかきx\n[[ul]]\n[[li]]項目[[/li]]\n[[/ul]]",
            "日本語テスト—境界\n[[ol]]\n[[li]]一番[[/li]]\n[[/ol]]",
            // Post-table unclosed list tail with multibyte line landing mid-char at len - 7 ([[/li]])
            "[[table]][[row]][[cell]][[ul]][[li]]A[[/cell]][[/row]][[/table]]\n[[ul]]\nあいうx\n[[/ul]]",
            "😀😀😀x\n[[ul]]\n[[li]]😀[[/li]]\n[[/ul]]",
        ];
        for input in inputs {
            let html = render_wikidot(input);
            assert!(!html.is_empty(), "expected non-empty HTML for: {input}");
        }
    }

    #[test]
    fn wikidot_refcorr289_parity() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "01_825_scored_upper_ul_li_blank_para",
                "[[UL_]][[LI]]a\n\nb[[/LI]][[LI]]c[[/LI]][[/UL]]\n\npara",
                "<ul>\n<li>a</li>\n</ul><p>b</p><ul>\n<li>cpara</li>\n</ul>",
            ),
            (
                "02_825_scored_upper_ul_li_blank_eof_ctrl",
                "[[UL_]][[LI]]a\n\nb[[/LI]][[LI]]c[[/LI]][[/UL]]",
                "<ul>\n<li>a</li>\n</ul>\nb<ul>\n<li>c\n",
            ),
            (
                "03_825_upper_ul_nested_ol_blank_para",
                "[[UL]][[LI]]a[[ol]][[li]]b\n\nc[[/li]][[/ol]][[/LI]][[LI]]d[[/LI]][[/UL]]\n\npara",
                "<ul>\n<li>a</li>\n</ul><ol>\n<li>b\n<p>c</p>\n</li>\n</ol><ul>\n<li>d<br />\npara</li>\n</ul>",
            ),
            (
                "13_829_noli_break_2tails_in_note",
                "[[note]]\n[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1\n\ntail2[[/ol]]\n[[/note]]\n\npara",
                "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\ntail2</li>\n</ol></div><p>para</p>",
            ),
            (
                "14_829_noli_break_2tails_in_collapsible",
                "[[collapsible]]\n[[ul_]][[li_]]a _\nb[[/li]]\n\ntail1\n\ntail2[[/ul]]\n[[/collapsible]]\n\npara",
                "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><ul>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\ntail2</li>\n</ul></div></div></div><p>para</p>",
            ),
            (
                "15_829_noli_break_2tails_in_scored_div",
                "[[div_]]\n[[ul_]][[li_]]a _\nb[[/li]]\n\ntail1\n\ntail2[[/ul]]\n[[/div]]\n\npara",
                "<div><ul>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\ntail2</li>\n</ul></div><p>para</p>",
            ),
            (
                "16_829_noli_break_2tails_in_div_ctrl",
                "[[div]]\n[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1\n\ntail2[[/ol]]\n[[/div]]\n\npara",
                "<div><ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\ntail2</li>\n</ol></div><p>para</p>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_wave146_list_parity_sweep() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc250_01_flattened_scored_ul_followed_by_unclosed_ul",
                "[[ol]]\n[[li]]outer\n[[UL_]]\n[[li]]u1[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]u2[[/li]]\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>outer</li>\n<li>u1[[ul]]<br />\n[[li]]u2[[/li]]<br /></li>\n</ol><br />\n",
            ),
            (
                "rc250_02_flattened_unscored_ul_followed_by_unclosed_ul",
                "[[ol]]\n[[li]]outer\n[[UL]]\n[[li]]u1[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]u2[[/li]]\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>outer<br /></li>\n<li>u1[[ul]]<br />\n[[li]]u2[[/li]]<br /></li>\n</ol><br />\n",
            ),
            (
                "rc250_05_flattened_scored_ul_blank_before_close_tail",
                "[[ol]]\n[[li]]start\n[[UL_]]\n[[li]]in[[/li]]\n\n[[/ul]]\nafter\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>start</li>\n<li>inafter<br /></li>\n</ol><br />\n",
            ),
            (
                "rc250_07_flattened_unscored_ul_blank_before_close_tail",
                "[[ol]]\n[[li]]start\n[[UL]]\n[[li]]in[[/li]]\n\n[[/ul]]\nafter\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>start<br /></li>\n<li>inafter<br /></li>\n</ol><br />\n",
            ),
            (
                "rc254_01_flattened_scored_ul_blank_after_close_tail",
                "[[ol]]\n[[li]]outer\n[[UL_]]\n[[li]]u1[[/li]]\n[[/ul]]\n\nafter\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>outer</li>\n<li>u1after<br /></li>\n</ol><br />\n",
            ),
            (
                "rc254_03_flattened_unscored_ul_blank_after_close_tail",
                "[[ol]]\n[[li]]outer\n[[UL]]\n[[li]]u1[[/li]]\n[[/ul]]\n\nafter\n[[/li]]\n[[/ol]]",
                "<ol>\n<li>outer<br /></li>\n<li>u1<br />\nafter<br /></li>\n</ol><br />\n",
            ),
            (
                "rc261_12_nested_scored_ol_two_run_loose_tail",
                "[[ul]]\n[[li]]outer\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n[[/ol]]\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>outer\n<ol>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\nlooseB</li>\n</ol>\n</li>\n</ul><br />\n",
            ),
            (
                "rc261_15_nested_scored_ol_two_run_loose_tail_with_after",
                "[[ul]]\n[[li]]outer\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n[[/ol]]\nafterInner\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>outer\n<ol>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\nlooseB</li>\n</ol>\nafterInner<br /></li>\n</ul><br />\n",
            ),
            (
                "rc284_07_scored_ol_noli_break_in_div",
                "[[div]]\n[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
                "<div><ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]tail1</li>\n</ol></div><p>para</p>",
            ),
            (
                "rc284_08_scored_ul_noli_break_in_note",
                "[[note]]\n[[ul_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ul]]\n[[/note]]\n\npara",
                "<div class=\"wiki-note\"><ul>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]tail1</li>\n</ul></div><p>para</p>",
            ),
            (
                "rc284_11_scored_ol_noli_break_toplevel_ctrl",
                "[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ol]]\n\npara",
                "<ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\n</li>\n</ol>\npara",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_wave152_list_parity_sweep() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc264_09_nested_scored_ol_three_run_loose_tail",
                "[[ul]]\n[[li]]outer\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n\nlooseC\n[[/ol]]\n[[/li]]\n[[/ul]]",
                "<ul>\n<li>outer\n<ol>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\n\n<p>looseB</p>\nlooseC</li>\n</ol>\n</li>\n</ul><br />\n",
            ),
            (
                "rc264_10_scored_ol_div_immediate_close_loose_tail",
                "[[div class=\"w\"]]\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n[[/ol]]\n[[/div]]",
                "<div class=\"w\"><ol>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\nlooseB</li>\n</ol></div>",
            ),
            (
                "rc264_12_scored_ul_div_three_run_loose_tail",
                "[[div class=\"w\"]]\n[[ul_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n\nlooseC\n[[/ul]]\n[[/div]]",
                "<div class=\"w\"><ul>\n<li>inner1\n<p>inner2<br />\nlooseA</p>\n\n<p>looseB</p>\nlooseC</li>\n</ul></div>",
            ),
            (
                "rc267_07_scored_ul_cell_loose_tail_wraps_final",
                "[[table]][[row]][[cell]]\n[[ul_]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ul]]\n[[/cell]][[/row]][[/table]]",
                "<table>\n<tr>\n<td>\n<ul>\n<li>a\n<p>b<br />\nloose1</p>\n\n<p>loose2</p>\n</li>\n</ul>\n</td>\n</tr>\n</table>",
            ),
            (
                "rc267_09_scored_ol_div_after_loose_tail_wraps_final",
                "[[div class=\"w\"]]\n[[ol_]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ol]]\nafter\n[[/div]]",
                "<div class=\"w\"><ol>\n<li>a\n<p>b<br />\nloose1</p>\n\n<p>loose2</p>\n</li>\n</ol>\nafter</div>",
            ),
            (
                "rc267_15_unscored_ul_div_three_run_loose_tail",
                "[[div class=\"w\"]]\n[[ul]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n\nloose3\n[[/ul]]\n[[/div]]",
                "<div class=\"w\"><ul>\n<li>a\n<p>b<br />\nloose1</p>\n\n<p>loose2</p>\n\n<p>loose3</p>\n</li>\n</ul></div>",
            ),
            (
                "rc269_15_scored_ol_note_immediate_close_loose_tail",
                "[[note]]\n[[ol_]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ol]]\n[[/note]]",
                "<div class=\"wiki-note\"><ol>\n<li>a\n<p>b<br />\nloose1</p>\nloose2</li>\n</ol></div>",
            ),
            (
                "rc269_16_scored_ol_divalign_loose_tail_wraps_final",
                "[[=]]\n[[ol_]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ol]]\n[[/=]]",
                "<div style=\"text-align: center;\"><ol>\n<li>a\n<p>b<br />\nloose1</p>\n\n<p>loose2</p>\n</li>\n</ol></div>",
            ),
            (
                "rc280_07_scored_ol_noli_before_blockquote_and_table",
                "[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ol]]\n\n[[blockquote]]bq1[[/blockquote]]\n\n[[ol_]][[li_]]c _\nd[[/li]]\n\ntail2[[/ol]]\n\n[[table]][[row]][[cell]]t1[[/cell]][[/row]][[/table]]",
                "<ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\n</li>\n</ol>\n[[blockquote]]bq1[[/blockquote]]<ol>\n<li style=\"list-style: none\">[[li_]]c<br />\nd[[/li]]\n<p>tail2</p>\n</li>\n</ol><table>\n<tr>\n<td>t1</td>\n</tr>\n</table>",
            ),
            (
                "rc287_01_scored_ul_nonfinal_li_blank_para",
                "[[ul_]][[li]]p1\n\np2[[/li]][[li]]p3[[/li]][[/ul]]\n\npara",
                "<ul>\n<li>p1\n<p>p2</p>\n</li>\n<li>p3</li>\n</ul>\npara",
            ),
            (
                "rc287_05_scored_ol_noli_break_in_cell_para",
                "[[table]][[row]][[cell]]\n[[ol_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ol]]\n[[/cell]][[/row]][[/table]]\n\npara",
                "<table>\n<tr>\n<td>\n<ol>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\n</li>\n</ol>\n</td>\n</tr>\n</table><p>para</p>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_wave156_list_parity_sweep() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc261_07_scored_ol_noli_blank_before_nested_scored_ul",
                "[[ol_]]\n[[li_]]\na\n\n\nb\n[[/li]]\n[[ul_]]\n[[li]]c\n\nd[[/li]]\n[[/ul]]\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none\">[[li_]]<br />\na\n<p>b<br />\n[[/li]]</p>\n\n<ul>\n<li>cd</li>\n</ul>\n</li>\n</ol>",
            ),
            (
                "rc261_10_scored_ol_unclosed_li_before_nested_scored_ul",
                "[[ol_]]\n[[li_]]\na\n\nb\n[[ul_]]\n[[li]]c[[/li]]\n[[/ul]]\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none\">[[li_]]<br />\nab\n<ul>\n<li>c</li>\n</ul>\n</li>\n</ol>",
            ),
            (
                "rc264_06_scored_ol_two_nested_scored_ul_both_blank_li",
                "[[ol_]]\n[[li_]]\na\n\nb\n[[/li]]\n[[ul_]]\n[[li]]c\n\nd[[/li]]\n[[/ul]]\n[[ul_]]\n[[li]]e\n\nf[[/li]]\n[[/ul]]\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none\">[[li_]]<br />\na\n<p>b<br />\n[[/li]]</p>\n\n<ul>\n<li>c\n<p>d</p>\n</li>\n</ul>\n\n<ul>\n<li>ef</li>\n</ul>\n</li>\n</ol>",
            ),
            (
                "rc264_07_scored_ol_two_nested_scored_ul_second_plain",
                "[[ol_]]\n[[li_]]\na\n\nb\n[[/li]]\n[[ul_]]\n[[li]]c\n\nd[[/li]]\n[[/ul]]\n[[ul_]]\n[[li]]e[[/li]]\n[[/ul]]\n[[/ol]]",
                "<ol>\n<li style=\"list-style: none\">[[li_]]<br />\na\n<p>b<br />\n[[/li]]</p>\n\n<ul>\n<li>cd</li>\n</ul>\n\n<ul>\n<li>e</li>\n</ul>\n</li>\n</ol>",
            ),
            (
                "rc272_10_span_unscored_ul_two_run_loose_tail",
                "[[span]]\n[[ul]]\n[[li]]\na\n\nb\n[[/li]]\nloose1\n\nloose2\n[[/ul]]\n[[/span]]",
                "<p><span><br /></span></p><ul>\n<li><span>a<br />\n<br /></span>\n<p><span>b<br />\nloose1</span></p>\n\n<p><span>loose2</span></p>\n</li>\n</ul>",
            ),
            (
                "rc272_15_note_ul_nested_scored_ol_mid_no_br",
                "[[note]]\n[[ul]]\n[[li]]\n[[ol_]]\n[[li]]in1[[/li]]\n[[/ol]]\n[[/li]]\nmid\n[[li]]two[[/li]]\n[[/ul]]\n[[/note]]",
                "<div class=\"wiki-note\"><ul>\n<li>\n<ol>\n<li>in1</li>\n</ol>\nmid</li>\n<li>two</li>\n</ul></div>",
            ),
            (
                "rc284_02_unscored_ul_nonfinal_li_blank_no_trailing",
                "[[ul]][[li]]p1\n\np2[[/li]][[li]]p3[[/li]][[/ul]]",
                "<ul>\n<li>p1p2</li>\n<li>p3</li>\n</ul><br />\n",
            ),
            (
                "rc284_06_unscored_ul_nonfinal_li_blank_trailing_pipe",
                "[[ul]][[li]]p1\n\np2[[/li]][[li]]p3[[/li]][[/ul]]\n\n|| a || b ||",
                "<ul>\n<li>p1p2</li>\n<li>p3</li>\n</ul><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "rc287_09_span_unscored_ul_li_blank_single_tail",
                "[[span]]\n[[ul]][[li]]s1\n\ns2[[/li]]\n\ntail1[[/ul]]\n[[/span]]\n\npara",
                "<p><span><br /></span></p><ul>\n<li><span>s1<br />\n<br /></span>\n<p><span>s2tail1</span></p>\n</li>\n</ul><p>para</p>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_wave162_list_parity_sweep() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc250_09_div_scored_upper_ul_blank_nested_ul",
                "[[div_]]\n[[Ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/div]]",
                "<div><ul>\n<li>a\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ul></div>",
            ),
            (
                "rc250_11_div_scored_upper_ol_blank_nested_ol",
                "[[div_]]\n[[Ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n\n[[ol_]]\n[[li]]b[[/li]]\n[[/ol]]\n[[/div]]",
                "<div><ul>\n<li>a\n<ol>\n<li>b</li>\n</ol>\n</li>\n</ul></div>",
            ),
            (
                "rc259_13_scored_ul_li_blank_two_run_tail_eof",
                "[[ul_]]\n[[li]]one\n\ntwo[[/li]]\n\n[[li_]]three\n\nfour[[/li]]\n[[/ul]]",
                "<ul>\n<li>one\n<p>two[[li_]]three</p>\nfour[[/li]]</li>\n</ul>",
            ),
            (
                "rc259_16_scored_ul_li_blank_two_run_loose_eof",
                "[[ul_]]\n[[li]]one\n\ntwo[[/li]]\n\nloose-a\n\nloose-b\n[[/ul]]",
                "<ul>\n<li>one\n<p>twoloose-a</p>\nloose-b</li>\n</ul>",
            ),
            (
                "rc259_17_scored_ul_li_blank_two_run_tail_para",
                "[[ul_]]\n[[li]]one\n\ntwo[[/li]]\n\n[[li_]]three\n\nfour[[/li]]\n[[/ul]]\n\ntrailing-para",
                "<ul>\n<li>one\n<p>two[[li_]]three</p>\n\n<p>four[[/li]]</p>\n</li>\n</ul>\ntrailing-para",
            ),
            (
                "rc274_18_div_unscored_ol_table_li_blank_tail",
                "[[div]]\n[[ol]][[li]][[table]][[row]][[cell]]c1[[/cell]][[/row]][[/table]][[/li]]\n\ntail[[/ol]]\n[[/div]]",
                "<div><ol>\n<li><table>\n<tr>\n<td>c1</td>\n</tr>\n</table>\n<p>tail</p>\n</li>\n</ol></div>",
            ),
            (
                "rc274_19_scored_ul_noli_blank_tail_before_ul_with_blank",
                "[[ul_]][[li_]]line1 _\nline2[[/li]]\n\ntail[[/ul]]\n\n[[ul]][[li_]]line3 _\nline4[[/li]]\n\ntail2[[/ul]]",
                "<ul>\n<li style=\"list-style: none\">[[li_]]line1<br />\nline2[[/li]]\n<p>tail</p>\n</li>\n</ul><ul>\n<li style=\"list-style: none\">[[li_]]line3<br />\nline4[[/li]]tail2</li>\n</ul><br />\n",
            ),
            (
                "rc282_18_scored_ul_noli_blank_tail_before_scored_ul_blank",
                "[[ul_]][[li_]]a _\nb[[/li]]\n\ntail1[[/ul]]\n\n[[ul_]][[li_]]c _\nd[[/li]]\n\ntail2[[/ul]]",
                "<ul>\n<li style=\"list-style: none\">[[li_]]a<br />\nb[[/li]]\n<p>tail1</p>\n</li>\n</ul><ul>\n<li style=\"list-style: none\">[[li_]]c<br />\nd[[/li]]tail2</li>\n</ul>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_wave167_list_parity_sweep() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "rc246_10_scored_upper_ul_prefix_nested_ol_unclosed",
                "[[UL_ class=\"u1\"]]\n[[LI_]]first\n[[Ol]]\n[[Li]]second[[/Li]]\n[[/Ol]]\n[[/LI]]\n[[/UL]]",
                "[[LI_]]first<br />\n<ul>\n<li>second[[/LI]]\n",
            ),
            (
                "rc247_16_unscored_upper_ul_scored_li_tail_br",
                "[[UL]]\n[[li]]a[[/li]]\n[[LI_]]b[[/lI]]\n[[/uL]]",
                "<ul>\n<li>a[[LI_]]b[[/lI]]<br />\n",
            ),
            (
                "rc268_04_native_ol_scored_anchor_eof_literal",
                "# [[a_ href=\"https://example.com/1\"]]A[[/a]]\n# [[a_ href=\"https://example.com/2\"]]B[[/a]]",
                "# <a href=\"https://example.com/1\">A</a># <a href=\"https://example.com/2\">B</a>",
            ),
            (
                "rc270_11_native_ol_nested_scored_anchor_keeps_next_item",
                "# [[a_ href=\"https://example.com/1\"]]Out [[a href=\"https://example.com/2\"]]In1[[/a]] [[a_ href=\"https://example.com/3\"]]In2[[/a]][[/a]]\n# Next",
                "<ol>\n<li><a href=\"https://example.com/1\">Out</a> <a href=\"https://example.com/2\">In1</a> <a href=\"https://example.com/3\">In2</a></li>\n<li>Next</li>\n</ol>",
            ),
            (
                "rc272_14_ul_nested_scored_ol_unclosed_li_literal",
                "[[ul]]\n[[li]]\n[[ol_]]\n[[li]]in1\n[[/ol]]\n[[/li]]\nmid\n[[li]]two[[/li]]\n[[/ul]]",
                "<ul>\n<li>\n<ol>\n<li style=\"list-style: none\">[[li]]in1</li>\n</ol>\n[[/li]]<br />\nmid<br />\n[[li]]two</li>\n</ul><br />\n",
            ),
            (
                "rc274_15_scored_ul_noli_table_blank_tail_wraps_mid_run",
                "[[ul_]][[li_]][[table]][[row]][[cell]]X[[/cell]][[/row]][[/table]][[/li]]\n\ntail[[/ul]]",
                "<ul>\n<li style=\"list-style: none\">[[li_]]<table>\n<tr>\n<td>X</td>\n</tr>\n</table>\n<p>[[/li]]</p>\ntail</li>\n</ul>",
            ),
            (
                "rc300_03_blockquote_ul_scored_anchor_joins_next_quoted_line",
                "> * item [[a_ href=\"https://example.com\"]]lk[[/a]]\n> next\n>\n> * item2",
                "<blockquote><ul>\n<li>item <a href=\"https://example.com\">lk</a>next</li>\n<li>item2</li>\n</ul></blockquote>",
            ),
            (
                "rc300_04_blockquote_ol_scored_anchor_joins_next_quoted_line",
                "> # item [[a_ href=\"https://example.com\"]]lk[[/a]]\n> next\n> # item2",
                "<blockquote><ol>\n<li>item <a href=\"https://example.com\">lk</a>next</li>\n<li>item2</li>\n</ol></blockquote>",
            ),
            (
                "rc300_07_blockquote_ul_next_line_scored_anchor_joins_item",
                "> * item1\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\nAfter no-blank",
                "<blockquote><ul>\n<li>item1<a href=\"https://example.com\">lk</a></li>\n</ul></blockquote><p>After no-blank</p>",
            ),
        ];
        for (id, source, expected) in cases {
            assert_eq!(render_wikidot(source), *expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_scored_li_note_collapsible_and_root_pipe_tail_parity() {
        let note_nonl = render_wikidot(
            "[[note]]\n[[ol_]][[li]]head\n\n||a||b||\n\ntail[[/li]][[li]]i2[[/li]][[/ol]]\n[[/note]]",
        );
        assert!(
            note_nonl.contains("</table>tail</li>"),
            "note_nonl={note_nonl}"
        );
        assert!(!note_nonl.contains("<p>tail</p>"), "note_nonl={note_nonl}");

        let note_nl = render_wikidot(
            "[[note]]\n[[ol_]]\n[[li]]\nfirst\n\nsecond\n[[/li]]\n[[/ol]]\n[[/note]]",
        );
        assert!(note_nl.contains("<p>second<br /></p>"), "note_nl={note_nl}");

        let root_divalign = render_wikidot(
            "[[ul_]][[li]]head\n\n||a||b||\n\ntail[[/li]][[/ul]]\n[[>]]\nright\n[[/>]]",
        );
        assert!(
            root_divalign.contains("</table>\n<p>tail</p>\n</li>"),
            "root_divalign={root_divalign}"
        );

        let root_blank_para =
            render_wikidot("[[ul_]][[li]]head\n\n||a||b||\n\ntail[[/li]][[/ul]]\n\npara");
        assert!(
            root_blank_para.contains("</table>\n<p>tail</p>\n</li>"),
            "root_blank_para={root_blank_para}"
        );
    }

    #[test]
    fn wikidot_upper_list_post_close_prose_and_divalign_nesting() {
        let with_para =
            render_wikidot("[[UL]][[LI]]a[[/LI]][[LI]]b[[/LI]][[/UL]]\n\npara");
        assert!(
            with_para.ends_with("para</li>\n</ul>"),
            "with_para={with_para}"
        );

        let divalign_scored = render_wikidot(
            "[[=]]\n[[UL_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/=]]",
        );
        assert!(
            divalign_scored.contains("<div style=\"text-align: center;\">")
                && divalign_scored.contains("<li>a\n<ul>\n<li>b</li>\n</ul>\n</li>"),
            "divalign_scored={divalign_scored}"
        );

        let divalign_unscored = render_wikidot(
            "[[<]]\n[[UL]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/<]]",
        );
        assert!(
            divalign_unscored.contains("<div style=\"text-align: left;\">")
                && divalign_unscored
                    .contains("<li>a<br />\n\n<ul>\n<li>b</li>\n</ul>\n</li>"),
            "divalign_unscored={divalign_unscored}"
        );
    }

    #[test]
    fn wikidot_top_level_scored_list_block_boundary_deflist_and_hr_inline() {
        let top_bq = render_wikidot("[[ol_]]\nintro\n> q\n: a : b\n[[/ol]]");
        assert!(
            top_bq.contains(": a : b</li>") && !top_bq.contains("<dl>"),
            "top_bq={top_bq}"
        );

        let in_div =
            render_wikidot("[[div]]\n[[ul_]]\nintro\n> q\n: a : b\n[[/ul]]\n[[/div]]");
        assert!(in_div.contains("<dl>"), "in_div={in_div}");

        let hr_in_div =
            render_wikidot("[[div]]\n[[ul_]]\n----\n: a : b\n[[/ul]]\n[[/div]]");
        assert!(
            hr_in_div.contains("style=\"list-style: none; display: inline\""),
            "hr_in_div={hr_in_div}"
        );

        let dl_eof = render_wikidot("[[ul]]\n+ H\n[[toc]]\n: a : b\n[[/ul]]");
        assert!(!dl_eof.ends_with("<br />\n"), "dl_eof={dl_eof}");
    }

    #[test]
    fn wikidot_scored_div_li_simple_table_blank_break_collapse() {
        let rendered = render_wikidot(
            "[[div_]]\n[[ul_]][[li]]lead\n\n|| c1 || c2 ||\n\ntail[[/li]][[li]]i2[[/li]][[/ul]]\n[[/div]]\n\npara",
        );
        assert!(
            !rendered.contains("lead<br />") && rendered.contains("</table>tail</li>"),
            "rendered={rendered}"
        );
    }

    #[test]
    fn wikidot_scored_div_loose_tail_heading_break_and_deflist_tail() {
        let div_loose = render_wikidot(
            "[[div_ class=\"dl\"]]\n[[ul_]]\n[[li]]one\n\ntwo[[/li]]\n\n[[li_]]three\n\nfour[[/li]]\n[[/ul]]\n[[/div]]",
        );
        assert!(
            div_loose.contains("<li>one\n<p>two[[li_]]three</p>\nfour[[/li]]</li>"),
            "div_loose={div_loose}"
        );

        let heading_us = render_wikidot("[[ul]][[li]]P _\n+* H1[[/li]][[/ul]]");
        assert_eq!(
            heading_us,
            "<ul>\n<li>P<br />\n<br />\n<h1><span>H1</span></h1></li>\n</ul>"
        );

        let deflist_tail = render_wikidot(
            "[[ul]]\n[[li]] one\n> quoted\n: term : def\ncontinued\n[[/li]]\n[[/ul]]\n",
        );
        assert!(
            deflist_tail.contains("<p>continued<br /></p>\n</li>"),
            "deflist_tail={deflist_tail}"
        );
    }

    #[test]
    fn wikidot_refcorr336_midline_inline_opener_lead_at_eof_and_refcorr254_preceding_prose()
     {
        let rc336_ol = render_wikidot("**bold[[ol]][[li]]a[[/li]][[/ol]]");
        assert!(
            rc336_ol.starts_with("**bold<ol>"),
            "unclosed inline opener before unscored [[ol]] at EOF should stay bare: {rc336_ol:?}"
        );
        let rc336_ul = render_wikidot("**bold[[ul]][[li]]a[[/li]][[/ul]]");
        assert!(
            rc336_ul.starts_with("**bold<ul>"),
            "unclosed inline opener before unscored [[ul]] at EOF should stay bare: {rc336_ul:?}"
        );

        let rc254_14 =
            render_wikidot("line1\nline2\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]");
        assert!(
            rc254_14.contains("<li>ab</li>"),
            "preceding prose before root [[ul]] should collapse final inline segment: {rc254_14:?}"
        );
    }

    #[test]
    fn wikidot_scored_list_blank_line_deflist_stays_literal() {
        let ol_only = render_wikidot("[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n\n: term : def");
        assert_eq!(ol_only, "<ol>\n<li>a</li>\n</ol>\n: term : def");

        let ol_with_para =
            render_wikidot("[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n\n: term : def\n\ntail");
        assert_eq!(
            ol_with_para,
            "<ol>\n<li>a</li>\n</ol>\n: term : def<p>tail</p>"
        );

        let ul_with_para =
            render_wikidot("[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n: term : def\n\ntail");
        assert_eq!(
            ul_with_para,
            "<ul>\n<li>a</li>\n</ul>\n: term : def<p>tail</p>"
        );
    }
}
