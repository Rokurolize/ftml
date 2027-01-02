/*
 * parsing/rule/impls/block/blocks/list/parse.rs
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

use super::*;
use crate::parsing::paragraph::ParagraphStack;
use crate::parsing::rule::impls::list::{
    trim_leading_inline_spaces, trim_trailing_inline_spaces,
};

pub(super) fn restore_wikidot_li_underscore_break_before_heading(
    elements: &mut Vec<Element<'_>>,
    source: &str,
) {
    if !elements
        .iter()
        .any(|el| matches!(el, Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_))))
    {
        return;
    }
    let mut previous_line: Option<&str> = None;
    let has_underscore_before_heading = source.split('\n').any(|line| {
        let Some(prev) = previous_line.replace(line) else {
            return false;
        };
        let prev = prev.trim_end_matches('\r');
        let next = line.trim_start_matches([' ', '\t']);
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

pub(super) fn wikidot_li_source_has_blank_after_deflist(source: &str) -> bool {
    // One pass: only the line immediately after the last definition-list
    // line decides, so no line vector is materialized.
    let mut awaiting_after_line = false;
    let mut blank_after_last_deflist = false;
    for line in source.split('\n') {
        if awaiting_after_line {
            blank_after_last_deflist = line.trim_matches([' ', '\t', '\r']).is_empty();
            awaiting_after_line = false;
        }
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if trimmed.starts_with(':') && trimmed[1..].contains(':') {
            blank_after_last_deflist = false;
            awaiting_after_line = true;
        }
    }
    blank_after_last_deflist
}

pub(super) fn wikidot_explicit_list_ends_with_same_line_heading(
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

pub(super) fn wikidot_explicit_list_ends_with_unterminated_deflist(
    element: &Element<'_>,
    list_source: &str,
    after_close: &str,
) -> bool {
    if !after_close
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
    {
        return false;
    }
    let Element::List { items, .. } = element else {
        return false;
    };
    let Some(ListItem::Elements { elements, .. }) = items.last() else {
        return false;
    };
    if !matches!(
        elements.iter().rev().find(|el| !el.is_whitespace()),
        Some(Element::DefinitionList(_))
    ) {
        return false;
    }
    let lower = list_source.to_ascii_lowercase();
    let Some(close_pos) = lower.rfind("[[/li]]") else {
        return false;
    };
    let last_line = list_source[..close_pos]
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .trim_matches([' ', '\t', '\r']);
    last_line.starts_with(':') && last_line.contains(" : ")
}

struct ExplicitListContext<'a> {
    block_rule: &'a BlockRule,
    list_type: ListType,
    name: &'a str,
    opener_start: usize,
    flag_score: bool,
    in_head: bool,
    nested: bool,
    in_item_body_block: bool,
    wikidot: bool,
    never_close: bool,
    is_list_container: bool,
}

enum HeadGateResult<'t> {
    Demoted(Elements<'t>),
    Proceed {
        attributes: AttributeMap<'t>,
        this_list_ordinal: Option<usize>,
    },
}

enum CollectBodyResult<'r, 't> {
    Early(ParseSuccess<'r, 't, Elements<'t>>),
    Body(CollectedListBody<'t>),
}

struct CollectedListBody<'t> {
    elements: Vec<Element<'t>>,
    errors: Vec<ParseError>,
    borrowed_closer_splits: Vec<usize>,
    closer_has_same_line_residual: bool,
    never_close_outcome: NeverCloseTailOutcome,
    hoist_count: usize,
    anchor_chromes: Vec<Element<'t>>,
    anchor_unstarred: bool,
}

struct AssembledListItems<'t> {
    items: Vec<ListItem<'t>>,
    literal_elements: Vec<Element<'t>>,
    partial_item_indices: Vec<usize>,
    partial_count: usize,
    skipped_empty_partial: bool,
    never_close_loose_prefix: Vec<Element<'t>>,
    content_follows: bool,
    cross_keep_empty: bool,
    opener_line_trailing_space: bool,
    wrap_gates: WikidotListWrapGates,
    top_li_leading_nl_flags: Vec<bool>,
    literal_item_options: LiteralListItemOptions,
}

fn check_list_block_head_gates<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
) -> ParseResult<'r, 't, HeadGateResult<'t>> {
    let block_rule = ctx.block_rule;
    let wikidot = ctx.wikidot;
    let nested = ctx.nested;
    let opener_start = ctx.opener_start;
    let name = ctx.name;

    if wikidot {
        parser.drop_wikidot_list_anchor_chromes_at(parser.wikidot_li_pairing_depth());
        parser.drop_wikidot_run_formations_at(parser.wikidot_li_pairing_depth());
    }

    let arguments = parser.get_head_map_wikidot(block_rule, ctx.in_head)?;
    let mut attributes = arguments.to_attribute_map(parser.settings());
    if wikidot {
        crate::parsing::rule::impls::block::arguments::retain_wikidot_html_attributes(
            &mut attributes,
        );
        normalize_wikidot_explist_id(&mut attributes);
        if name != block_rule.accepts_names[0] {
            attributes = AttributeMap::new();
        }
        if !nested
            && let Some(demoted) =
                try_consume_wikidot_post_table_unclosed_list_tail(parser, opener_start)
        {
            return ok!(false; HeadGateResult::Demoted(demoted));
        }
    }
    // lihoist p6 (discriminated per LT46 and MF65b probes): a list head on
    // an item line stays literal in live only when the enclosing explicit
    // list is UNORDERED, the head is not an `ol`, and the body has no deep
    // marker line; otherwise the head opens a lost-owner formation.
    let head_name = block_rule.accepts_names[0];
    let li_head_for_gate = parser.wikidot_li_collect_head();
    let gate_body_end =
        li_head_for_gate.and_then(|head| parser.wikidot_li_gate_body_end(head));
    let gate_has_deep = gate_body_end
        .is_some_and(|end| parser.wikidot_body_has_deep_marker(opener_start, end));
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
    if parser.settings().layout.legacy() && !parser.has_body_end_block(block_rule) {
        let survives = wikidot
            && block_rule.is_list_container()
            && !ctx.never_close
            && wikidot_list_opener_survives_closer_accounting(parser, opener_start);
        if !survives {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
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
        && (parser.body_end_boundary_accepts("collapsible")
            || parser.body_end_boundary_accepts("div")
            || parser.body_end_boundary_accepts("note")
            || parser.wikidot_container_pair_encloses(opener_start))
        && wikidot_remaining_list_closers_ahead(parser) > nested_enclosing_depth;
    if wikidot
        && block_rule.is_list_container()
        && nested_enclosing_depth > 0
        && nested_is_lowercase
        && (parser.body_end_boundary_accepts("collapsible")
            || wikidot_in_borrowed_continuation(parser)
            || wikidot_any_enclosing_explicit_list_is_upper(parser))
        && wikidot_remaining_list_closers_ahead(parser) <= nested_enclosing_depth
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let greedy_names: &[&str] = if parser.wikidot_li_cross_list_close()
        || (block_rule.is_list_container()
            && (parser.wikidot_li_pairing_depth() <= 1
                || nested_has_surplus_closers
                || (wikidot
                    && !ctx.never_close
                    && wikidot_list_opener_survives_closer_accounting(
                        parser,
                        opener_start,
                    )))) {
        &["ul", "ol"]
    } else {
        &[block_rule.accepts_names[0]]
    };
    if wikidot && parser.wikidot_greedy_tail_eats_closers(opener_start, greedy_names) {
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

    if wikidot
        && parser.wikidot_li_pairing_depth() == 1
        && parser.wikidot_list_pairing_needed()
        && parser.wikidot_source_has_li_marker()
        && (parser.wikidot_list_closer_present(false)
            || parser.wikidot_list_closer_present(true))
    {
        parser.compute_wikidot_li_pairing();
        parser.compute_wikidot_li_cross_scan();
    }
    let this_list_ordinal = if wikidot
        && parser.wikidot_li_pairing_depth() == 1
        && parser.in_wikidot_advanced_table_cell_body()
    {
        Some(parser.wikidot_cell_list_ordinal())
    } else {
        None
    };
    ok!(false; HeadGateResult::Proceed {
        attributes,
        this_list_ordinal,
    })
}

fn collect_explicit_list_body<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
) -> Result<CollectBodyResult<'r, 't>, ParseError> {
    let wikidot = ctx.wikidot;
    let block_rule = ctx.block_rule;
    let is_list_container = ctx.is_list_container;
    let never_close = ctx.never_close;
    let opener_start = ctx.opener_start;

    let body_starts_on_opener_line = !parser.full_text().inner()
        [opener_start..parser.current().span_start()]
        .contains('\n');
    let inline_quote_unquoted_list = wikidot
        && is_list_container
        && parser.native_blockquote_depth().is_some()
        && body_starts_on_opener_line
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
            })
            && !(body_starts_on_opener_line
                && parser.has_body_end_block_on_line(block_rule)));
    let _scored_list_guard =
        wikidot.then(|| WikidotExplicitListScoredGuard::push(parser, ctx.flag_score));
    let _upper_list_guard =
        wikidot.then(|| WikidotExplicitListUpperGuard::push(parser, never_close));
    let _borrowed_closer_guard =
        wikidot.then(|| WikidotBorrowedListCloserGuard::push(parser));
    let prev_never_close_cross =
        never_close.then(|| parser.set_wikidot_li_cross_list_close(true));
    let leaves_heading_line = wikidot && parser.in_wikidot_heading_line();
    let single_line = parser.in_wikidot_single_line_content();
    if leaves_heading_line {
        parser.set_in_wikidot_heading_line(false);
        parser.set_in_wikidot_single_line_content(false);
    }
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
    if leaves_heading_line {
        parser.set_in_wikidot_heading_line(true);
        parser.set_in_wikidot_single_line_content(single_line);
    }
    if let Some(prev) = prev_never_close_cross {
        parser.set_wikidot_li_cross_list_close(prev);
    }
    let body = body?;
    let fused_close = parser.wikidot_body_closed_with_fused_close(block_rule);
    let list_end = parser.current().span_start();
    let closer_has_same_line_residual = !matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) && !wikidot_list_closer_residual_is_ignored(
        parser,
        parser.in_native_blockquote_line() || parser.in_quote_body(),
    );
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
        wikidot_record_parent_borrowed_list_closer(parser);
    }
    let mut borrowed_closer_splits: Vec<usize> = Vec::new();
    if wikidot && !never_close {
        while wikidot_take_borrowed_list_closer(parser) {
            let before = parser.current().span_start();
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
            let moved = parser.current().span_start() != before;
            borrowed_closer_splits.push(elements.len());
            elements.extend(segment_elements);
            errors.extend(segment_errors);
            if !moved {
                break;
            }
        }
        // An empty borrowed segment records the same split twice; the
        // assembly cursor relies on strictly increasing splits, and
        // membership semantics are unchanged by deduplication.
        borrowed_closer_splits.dedup();
    }
    // BRIEF-UE57b: pre-li soft-end left the body empty. Live dissolves
    // the list entirely — emit nothing instead of the
    // dissolve-to-break the ordinary empty body uses.
    if parser.take_wikidot_evaporated_list() {
        return Ok(CollectBodyResult::Early(ParseSuccess::new(
            Elements::None,
            errors,
            false,
        )));
    }

    let mut never_close_outcome = NeverCloseTailOutcome {
        unclosed: false,
        swallowed_break: false,
        had_tail: false,
        had_post_close_tail: false,
        absorbed_scored: false,
        close_upper_in_cell_blank: false,
        list_end: if borrowed_closer_splits.is_empty() {
            list_end
        } else {
            parser.current().span_start()
        },
        fused_close,
        closer_line_marker,
    };
    if never_close
        && let Some(result) = apply_wikidot_never_close_tail(
            parser,
            block_rule,
            opener_start,
            ctx.flag_score,
            ctx.nested,
            quote_context_body,
            closer_has_same_line_residual,
            &mut never_close_outcome,
            &mut elements,
            &mut errors,
        )?
    {
        return Ok(CollectBodyResult::Early(result?));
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
    Ok(CollectBodyResult::Body(CollectedListBody {
        elements,
        errors,
        borrowed_closer_splits,
        closer_has_same_line_residual,
        never_close_outcome,
        hoist_count,
        anchor_chromes,
        anchor_unstarred,
    }))
}

#[allow(clippy::too_many_arguments)]
fn build_empty_explicit_list_result<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
    attributes: &AttributeMap<'t>,
    list_end: usize,
    fused_close: bool,
    closer_has_same_line_residual: bool,
    errors: Vec<ParseError>,
    allow_midline_prose_lead: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let _ = list_end;
    if !parser.settings().layout.legacy() {
        return Err(parser.make_err(ParseErrorKind::ListEmpty));
    }
    if ctx.nested {
        return if fused_close {
            ok!(false; text!("]"), errors)
        } else {
            ok!(false; Elements::None, errors)
        };
    }
    record_wikidot_explicit_list_end(parser);
    if parser.wikidot_preserve_empty_lists() && parser.body_end_boundaries_is_empty() {
        let empty_list = Element::List {
            ltype: ctx.list_type,
            items: Box::new(Vec::new()),
            attributes: attributes.clone(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        return if fused_close {
            ok!(false; vec![empty_list, text!("]")], errors)
        } else {
            ok!(false; empty_list, errors)
        };
    }
    if fused_close {
        parser.mark_wikidot_math_image_occupied();
        return ok!(false; text!("]"), errors);
    }
    if allow_midline_prose_lead {
        if !closer_has_same_line_residual
            && (wikidot_has_midline_prose_lead(
                parser.full_text().inner(),
                ctx.opener_start,
            ) || (ctx.flag_score
                && wikidot_has_inline_prefix_on_line(
                    parser.full_text().inner(),
                    ctx.opener_start,
                )))
            && !parser.wikidot_next_line_has_content()
        {
            return ok!(true; Elements::None, errors);
        }
        if !closer_has_same_line_residual
            && !ctx.flag_score
            && wikidot_has_inline_prefix_on_line(
                parser.full_text().inner(),
                ctx.opener_start,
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
            return Ok(success);
        }
        return ok!(false; Element::LineBreak, errors);
    }
    if ctx.flag_score {
        let mut marker_attrs = AttributeMap::new();
        marker_attrs.insert(
            crate::parsing::inline_format::WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER,
            Cow::Borrowed(""),
        );
        let bridge = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            Vec::new(),
            marker_attrs,
        )));
        return ok!(false; bridge, errors);
    }
    ok!(false; Element::LineBreak, errors)
}

/// Drops the leading elements matching `predicate` with one bulk
/// removal. The list assembly paths used to remove them one at a time
/// with `Vec::remove(0)`, shifting the whole remainder per element and
/// turning a long leading run into quadratic copying.
fn drain_leading_matches<T>(elements: &mut Vec<T>, predicate: impl Fn(&T) -> bool) {
    let count = elements
        .iter()
        .take_while(|element| predicate(element))
        .count();
    if count > 0 {
        elements.drain(..count).for_each(drop);
    }
}

#[allow(clippy::too_many_arguments)]
fn assemble_explicit_list_items<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
    elements: Vec<Element<'t>>,
    borrowed_closer_splits: &[usize],
    list_end: usize,
    never_close_unclosed: bool,
    deeper_blank_before_content: bool,
    wrap_gates: WikidotListWrapGates,
) -> AssembledListItems<'t> {
    let wikidot = ctx.wikidot;
    let flag_score = ctx.flag_score;
    let nested = ctx.nested;
    let opener_start = ctx.opener_start;
    let li_wrap_enclosing = wrap_gates.wrap_enclosing;
    let head_is_own_line = wrap_gates.head_is_own_line;

    let mut items = Vec::new();
    let mut literal_elements = Vec::new();
    let mut partial_item_indices: Vec<usize> = Vec::new();
    let mut partial_count = 0usize;
    let mut skipped_empty_partial = false;

    let content_follows =
        wikidot_content_follows(parser.full_text().inner(), parser.remaining());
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
        )
        && !head_line_break_is_absorbed(
            parser.full_text().inner(),
            opener_start,
            &elements,
        );
    let (nested_explicit_scored_flags, top_li_leading_nl_flags) = if wikidot {
        let body_slice = &parser.full_text().inner()[opener_start..list_end];
        let inner_body = body_slice
            .find("]]")
            .map(|offset| &body_slice[offset + 2..])
            .unwrap_or("");
        (
            wikidot_top_level_nested_list_scored_flags(inner_body),
            wikidot_top_level_li_leading_nl_flags(inner_body),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let literal_item_options = LiteralListItemOptions {
        append_to_last: wikidot,
        outer_list_is_scored: flag_score,
        content_follows,
        f7_enclosing: li_wrap_enclosing,
        deeper_blank_before_content,
    };
    let mut nested_explicit_list_idx = 0usize;
    let mut borrowed_split_no_append = false;
    let mut never_close_loose_prefix: Vec<Element<'t>> = Vec::new();
    // `borrowed_closer_splits` is built in increasing order (each entry
    // is the running element count when a borrowed segment was appended,
    // deduplicated at construction), so one cursor replaces the
    // per-element membership scan.
    let mut split_cursor = 0usize;

    for (element_idx, element) in elements.into_iter().enumerate() {
        if borrowed_closer_splits.get(split_cursor) == Some(&element_idx) {
            split_cursor += 1;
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
            Element::Partial(PartialElement::ListItem(mut list_item)) => {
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
                if wikidot
                    && let ListItem::Elements {
                        elements,
                        attributes,
                    } = &mut list_item
                    && attributes
                        .get()
                        .get("style")
                        .is_some_and(|style| style.starts_with("list-style: none"))
                    && let [
                        Element::Text(_),
                        Element::Container(quote),
                        Element::DefinitionList(_),
                        ..,
                    ] = elements.as_mut_slice()
                    && quote.ctype() == ContainerType::Blockquote
                {
                    if let (
                        Some(ListItem::SubList { .. }),
                        [Element::Text(_), Element::Container(prefix_quote)],
                    ) = (items.last(), literal_elements.as_mut_slice())
                        && prefix_quote.ctype() == ContainerType::Blockquote
                    {
                        prefix_quote.set_internal_flag(
                            crate::tree::WikidotInternalFlags::BLOCKQUOTE_BLOCK_NEWLINES,
                        );
                        literal_elements.insert(1, Element::Text(Cow::Borrowed("\n")));
                        literal_elements.push(Element::Text(Cow::Borrowed("\n")));
                        inline_wikidot_sublist_item(
                            &mut items,
                            literal_elements.drain(..),
                        );
                    }
                    quote.set_internal_flag(
                        crate::tree::WikidotInternalFlags::BLOCKQUOTE_BLOCK_NEWLINES,
                    );
                    elements.insert(1, Element::Text(Cow::Borrowed("\n")));
                    elements.insert(3, Element::Text(Cow::Borrowed("\n")));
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
                    inline_wikidot_sublist_item(&mut items, []);
                    let list_body_source = parser
                        .full_text()
                        .inner()
                        .get(opener_start..list_end)
                        .unwrap_or("");
                    let split_lead =
                        wikidot_li_has_split_literal_lead(&list_item, list_body_source);
                    let Some(ListItem::Elements {
                        elements: item_elements,
                        ..
                    }) = items.last_mut()
                    else {
                        unreachable!("pre-li inline left Elements tail");
                    };
                    if split_lead {
                        join_wikidot_mid_list_literals(
                            parser.full_text().inner(),
                            item_elements,
                            &mut literal_elements,
                        );
                    } else {
                        drain_leading_matches(&mut literal_elements, |el| {
                            matches!(el, Element::LineBreak | Element::LineBreaks(_))
                        });
                        while literal_elements.last().is_some_and(|el| {
                            matches!(el, Element::LineBreak | Element::LineBreaks(_))
                        }) {
                            literal_elements.pop();
                        }
                        item_elements.append(&mut literal_elements);
                    }
                } else if never_close_unclosed
                    && !nested
                    && !parser.in_footnote()
                    && !parser.in_wikidot_advanced_table_cell_body()
                    && items.is_empty()
                    && partial_count == 0
                    && literal_elements.iter().any(|el| !el.is_whitespace())
                {
                    trim_literal_prefix_whitespace(&mut literal_elements);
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
                        && literal_elements.iter().all(element_is_safe_or_break)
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
                        drain_leading_matches(&mut tail, |el| {
                            el.is_whitespace()
                                || matches!(
                                    el,
                                    Element::LineBreak | Element::LineBreaks(_)
                                )
                        });
                        while tail.last().is_some_and(|el| {
                            el.is_whitespace()
                                || matches!(
                                    el,
                                    Element::LineBreak | Element::LineBreaks(_)
                                )
                        }) {
                            tail.pop();
                        }
                        prev_els.push(Element::Container(Box::new(Container::new(
                            ContainerType::Paragraph,
                            tail,
                            AttributeMap::new(),
                        ))));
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
                    inline_wikidot_sublist_item(&mut items, []);
                    let Some(ListItem::Elements {
                        elements: item_elements,
                        ..
                    }) = items.last_mut()
                    else {
                        unreachable!("inlined trailing sublist item");
                    };
                    join_wikidot_mid_list_literals(
                        parser.full_text().inner(),
                        item_elements,
                        &mut literal_elements,
                    );
                } else {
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
                if wikidot {
                    match items.pop() {
                        Some(ListItem::SubList { element: sub }) => {
                            let mut attributes = AttributeMap::new();
                            assert!(attributes.insert(
                                "style",
                                cow!("list-style: none; display: inline")
                            ));
                            items.push(ListItem::Elements {
                                elements: Box::new(vec![*sub]),
                                attributes,
                            });
                        }
                        Some(item) => items.push(item),
                        None => {}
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

    AssembledListItems {
        items,
        literal_elements,
        partial_item_indices,
        partial_count,
        skipped_empty_partial,
        never_close_loose_prefix,
        content_follows,
        cross_keep_empty,
        opener_line_trailing_space,
        wrap_gates,
        top_li_leading_nl_flags,
        literal_item_options,
    }
}

fn finalize_explicit_list_trailing_literals<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
    assembled: &mut AssembledListItems<'t>,
    list_end: usize,
    never_close_swallowed_break: bool,
) -> (bool, bool, bool) {
    let wikidot = ctx.wikidot;
    let nested = ctx.nested;
    let flag_score = ctx.flag_score;
    let opener_start = ctx.opener_start;
    let items = &mut assembled.items;
    let literal_elements = &mut assembled.literal_elements;
    let partial_count = assembled.partial_count;
    let content_follows = assembled.content_follows;
    let li_wrap_enclosing = assembled.wrap_gates.wrap_enclosing;
    let mid_join_enclosed = assembled.wrap_gates.mid_join_enclosed;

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
                items,
                literal_elements,
            );
        if !joined_frame_tail
            && !li_wrap_enclosing
            && matches!(items.last(), Some(ListItem::SubList { .. }))
        {
            inline_wikidot_sublist_item(items, []);
            wikidot_assemble_blank_runs(
                parser.full_text().inner(),
                literal_elements,
                BareRunEdge::Last,
            );
            trailing_joined = true;
        }
    }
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
                && (has_literal_li_close_text(literal_elements)
                    || list_body_source.to_ascii_lowercase().contains("[[/li]]")
                    || after_list
                        .trim_start_matches([' ', '\t', '\r', '\n'])
                        .get(..7)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[/li]]")))
                && wikidot_after_scored_close_has_trailing_prose(after_list);
            if nested_scored_li_close_trailing_prose {
                wikidot_wrap_scored_blank_runs(
                    parser.full_text().inner(),
                    literal_elements,
                );
            } else {
                let bare_edge = if assembled.wrap_gates.frame_wraps {
                    let has_three_plus_runs = flag_score
                        && literal_elements.iter().all(Element::paragraph_safe)
                        && wikidot_plan_blank_runs(
                            parser.full_text().inner(),
                            literal_elements,
                        )
                        .len()
                            >= 3;
                    if flag_score
                        && has_literal_li_close_text(literal_elements)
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
                    && has_literal_li_close_text(literal_elements)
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
                    literal_elements,
                    bare_edge,
                );
            }
        } else if !li_wrap_enclosing
            && !nested
            && matches!(items.last(), Some(ListItem::Elements { .. }))
        {
            wikidot_assemble_blank_runs(
                parser.full_text().inner(),
                literal_elements,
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
            literal_elements,
        );
    }
    if wikidot && matches!(items.last(), Some(ListItem::Elements { .. })) {
        strip_wikidot_blank_after_literal_li_close(
            literal_elements,
            &parser.full_text().inner()[opener_start..list_end],
        );
    }
    if assembled.opener_line_trailing_space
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
            let blank_plan = wikidot_plan_blank_runs(
                parser.full_text().inner(),
                literal_elements,
            );
            if matches!(
                blank_plan.first(),
                Some(WikidotBlankSegmentPlan::Run { .. })
            ) {
                let blank_segments = wikidot_build_blank_segments(
                    std::mem::take(literal_elements),
                    &blank_plan,
                );
                let mut seg_iter = blank_segments.into_iter();
                let Some(WikidotBlankSegment::Run {
                    elements: first_run,
                    ..
                }) = seg_iter.next()
                else {
                    unreachable!("verified first blank run");
                };
                let Some(Element::Container(container)) = item_elements.last_mut() else {
                    unreachable!("verified trailing paragraph");
                };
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
                *literal_elements = rebuilt;
            }
        } else {
            let blank_plan = wikidot_plan_blank_runs(
                parser.full_text().inner(),
                literal_elements,
            );
            if blank_plan.len() >= 2
                && matches!(
                    (&blank_plan[0], &blank_plan[1]),
                    (
                        WikidotBlankSegmentPlan::Run { .. },
                        WikidotBlankSegmentPlan::Run {
                            blank_before: true,
                            ..
                        }
                    )
                )
            {
                let blank_segments = wikidot_build_blank_segments(
                    std::mem::take(literal_elements),
                    &blank_plan,
                );
                let mut seg_iter = blank_segments.into_iter();
                let Some(WikidotBlankSegment::Run {
                    elements: first_run,
                    ..
                }) = seg_iter.next()
                else {
                    unreachable!("verified two-run blank head");
                };
                let Some(Element::Container(container)) = item_elements.last_mut() else {
                    unreachable!("verified trailing paragraph head");
                };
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
                *literal_elements = rebuilt;
                loose_tail_merged = true;
            } else if !flag_score
                && parser.in_wikidot_span_body()
                && blank_plan.len() == 1
                && matches!(blank_plan[0], WikidotBlankSegmentPlan::Run { .. })
                && let Some(Element::Container(container)) = item_elements.last_mut()
            {
                let blank_segments = wikidot_build_blank_segments(
                    std::mem::take(literal_elements),
                    &blank_plan,
                );
                let Some(WikidotBlankSegment::Run {
                    elements: first_run,
                    ..
                }) = blank_segments.into_iter().next()
                else {
                    unreachable!("planned single blank run");
                };
                container.elements_mut().extend(first_run);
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
        let blank_plan = wikidot_plan_blank_runs(
            parser.full_text().inner(),
            literal_elements,
        );
        if blank_plan.len() >= 2
            && matches!(
                (&blank_plan[0], &blank_plan[1]),
                (
                    WikidotBlankSegmentPlan::Run { .. },
                    WikidotBlankSegmentPlan::Other { .. }
                        | WikidotBlankSegmentPlan::Run {
                            blank_before: true,
                            ..
                        }
                )
            )
        {
            let blank_segments = wikidot_build_blank_segments(
                std::mem::take(literal_elements),
                &blank_plan,
            );
            let mut seg_iter = blank_segments.into_iter();
            let mut rebuilt = Vec::new();
            let Some(WikidotBlankSegment::Run {
                elements: mut first_run,
                ..
            }) = seg_iter.next()
            else {
                unreachable!("verified leading run segment");
            };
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
            *literal_elements = rebuilt;
        }
    } else if wikidot
        && !nested
        && partial_count > 0
        && matches!(items.last(), Some(ListItem::Elements { .. }))
        && segment_starts_with_literal_li(literal_elements)
        && literal_elements.iter().all(|el| {
            el.paragraph_safe()
                || matches!(el, Element::LineBreak | Element::LineBreaks(_))
        })
    {
        if !flag_score && content_follows {
            let blank_plan = wikidot_plan_blank_runs(
                parser.full_text().inner(),
                literal_elements,
            );
            if blank_plan.len() >= 2
                && matches!(
                    (&blank_plan[0], &blank_plan[1]),
                    (
                        WikidotBlankSegmentPlan::Run { .. },
                        WikidotBlankSegmentPlan::Run {
                            blank_before: true,
                            ..
                        }
                    )
                )
            {
                let blank_segments = wikidot_build_blank_segments(
                    std::mem::take(literal_elements),
                    &blank_plan,
                );
                let mut seg_iter = blank_segments.into_iter();
                let mut rebuilt = Vec::new();
                let Some(WikidotBlankSegment::Run {
                    elements: mut first_run,
                    ..
                }) = seg_iter.next()
                else {
                    unreachable!("checked leading blank run");
                };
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
                                push_wikidot_mid_list_paragraph(&mut rebuilt, &mut run);
                            } else {
                                unreachable!("subsequent run follows blank");
                            }
                        }
                        WikidotBlankSegment::Other(_) => {
                            unreachable!("literal li prefix is paragraph safe");
                        }
                    }
                }
                *literal_elements = rebuilt;
            }
        } else {
            strip_wikidot_blank_breaks_in_literal_li_prefix(
                parser.full_text().inner(),
                literal_elements,
            );
        }
    } else if wikidot
        && !nested
        && partial_count > 0
        && content_follows
        && matches!(items.last(), Some(ListItem::Elements { .. }))
        && segment_starts_with_literal_li(literal_elements)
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
        drain_leading_matches(&mut tail, |el| {
            matches!(el, Element::LineBreak | Element::LineBreaks(_))
        });
        push_wikidot_mid_list_paragraph(literal_elements, &mut tail);
        preserved_math_tail_paragraph = true;
    } else if wikidot
        && !nested
        && partial_count > 0
        && matches!(items.last(), Some(ListItem::Elements { .. }))
        && segment_starts_with_literal_li(literal_elements)
        && wikidot_after_list_is_adjacent_split_lead_explicit_list(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
        )
        && let Some(dl_idx) = literal_elements
            .iter()
            .rposition(|el| matches!(el, Element::DefinitionList(_)))
        && dl_idx + 1 < literal_elements.len()
        && literal_elements[dl_idx + 1..]
            .iter()
            .all(element_is_safe_or_break)
        && literal_elements[dl_idx + 1..].iter().any(|el| {
            !el.is_whitespace()
                && !matches!(el, Element::LineBreak | Element::LineBreaks(_))
        })
    {
        let mut tail = literal_elements.split_off(dl_idx + 1);
        drain_leading_matches(&mut tail, |el| {
            matches!(el, Element::LineBreak | Element::LineBreaks(_))
        });
        trim_trailing_horizontal_ws(&mut tail);
        push_wikidot_mid_list_paragraph(literal_elements, &mut tail);
        preserved_math_tail_paragraph = true;
    }
    if wikidot {
        strip_wikidot_clearfloat_line_breaks(literal_elements);
        let after_list = parser.full_text().inner().get(list_end..).unwrap_or("");
        if !nested && !wikidot_after_list_is_eof_or_break_block(after_list) {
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
                let mut tail = std::mem::take(literal_elements);
                drain_leading_matches(&mut tail, |el| {
                    el.is_whitespace()
                        || matches!(el, Element::LineBreak | Element::LineBreaks(_))
                });
                trim_trailing_horizontal_ws(&mut tail);
                push_wikidot_mid_list_paragraph(literal_elements, &mut tail);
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
                drain_leading_matches(&mut tail, |el| {
                    matches!(el, Element::LineBreak | Element::LineBreaks(_))
                });
                trim_trailing_horizontal_ws(&mut tail);
                push_wikidot_mid_list_paragraph(literal_elements, &mut tail);
            }
        }
    }
    push_literal_list_item(items, literal_elements, assembled.literal_item_options);
    if wikidot
        && flag_score
        && !nested
        && !parser.in_footnote()
        && !parser.in_wikidot_advanced_table_cell_body()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body()
    {
        let full = parser.full_text().inner();
        let list_slice = full.get(opener_start..list_end).unwrap_or("");
        let after_close = full.get(list_end..).unwrap_or("");
        neutralize_wikidot_scored_block_boundary_deflist(items, list_slice, after_close);
    }

    if wikidot && !flag_score && !assembled.cross_keep_empty {
        items.retain(|item| {
            !matches!(
                item,
                ListItem::Elements { elements, .. } if elements.is_empty()
            )
        });
    }
    (
        preserved_math_tail_paragraph,
        loose_tail_merged,
        scored_trailing_space_blank,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_post_item_list_passes<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
    items: &mut Vec<ListItem<'t>>,
    partial_item_indices: &[usize],
    partial_count: usize,
    skipped_empty_partial: bool,
    attributes: &AttributeMap<'t>,
    this_list_ordinal: Option<usize>,
    list_end: usize,
    hoist_count: usize,
) -> (Option<Vec<Element<'t>>>, Option<Vec<Element<'t>>>, bool) {
    let wikidot = ctx.wikidot;
    let flag_score = ctx.flag_score;
    let list_type = ctx.list_type;
    let opener_start = ctx.opener_start;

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
                items,
                partial_item_indices,
                &heads,
                &closes,
            );
        }
    }

    if wikidot && flag_score {
        for item in items.iter_mut() {
            if let ListItem::Elements { elements, .. } = item
                && matches!(elements.last(), Some(Element::LineBreak))
                && wikidot_li_trailing_text_is_unformed_scored_head(elements)
            {
                elements.pop();
            }
        }
        for item in items.iter_mut() {
            if let ListItem::Elements { elements, .. } = item
                && elements.iter().any(|element| {
                    matches!(element, Element::Table(table) if table.table_type == TableType::Simple)
                })
            {
                wikidot_wrap_post_table_bracket_run(elements);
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
                    let eject_vec = flatten_cross_li_eject_items(ejected);
                    parser.extend_wikidot_cross_li_eject(eject_vec);
                    parser.set_wikidot_cross_li_fired();
                }
                Some(_) => {}
                None => {
                    let outer = Element::List {
                        ltype: list_type,
                        items: Box::new(std::mem::take(items)),
                        attributes: attributes.clone(),
                        wikidot_explicit_block: true,
                        wikidot_marker_head_spawn: false,
                        wikidot_unclosed: false,
                    };
                    parser.set_wikidot_cross_li_outer(outer);
                    parser.set_wikidot_cross_li_fired();
                    return (b5_escaped, None, true);
                }
            }
        } else {
            items.pop_if(|item| {
                matches!(item, ListItem::Elements { elements, .. } if elements.is_empty())
            });
        }
    }

    let mut escape_tail: Option<Vec<Element<'t>>> = None;
    if wikidot && !flag_score && list_type == ListType::Numbered && b5_escaped.is_none() {
        escape_tail = multi_formation_escape(parser, items, hoist_count);
        if escape_tail.is_some() {
            parser.set_wikidot_tail_mode(0);
        }
    }
    (b5_escaped, escape_tail, false)
}

fn wikidot_partial_item_trailing_blank_wraps(
    full: &str,
    opener_start: usize,
    list_end: usize,
    partial_count: usize,
) -> Option<Vec<bool>> {
    let slice = full.get(opener_start..list_end)?;
    let lower = slice.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut wraps = Vec::new();
    let mut depth = 0usize;
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("[[") {
        let open = pos + rel;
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
        let raw_name = &lower[name_start..cursor];
        let base = raw_name.strip_suffix('_').unwrap_or(raw_name);
        let close_rel = lower[cursor..].find("]]")?;
        let tag_end = cursor + close_rel + 2;
        if base == "ul" || base == "ol" {
            if is_close {
                depth = depth.saturating_sub(1);
            } else {
                depth += 1;
            }
        } else if base == "li" && is_close && depth == 1 {
            wraps.push(wikidot_li_has_trailing_blank_line_content(
                &full[opener_start + tag_end..],
                false,
            ));
        }
        pos = tag_end;
    }
    if wraps.len() == partial_count {
        Some(wraps)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_post_empty_list_item_rewrites<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
    items: &mut Vec<ListItem<'t>>,
    partial_item_indices: &[usize],
    list_end: usize,
    top_li_leading_nl_flags: &[bool],
    scored_trailing_space_blank: bool,
    preserved_math_tail_paragraph: bool,
    loose_tail_merged: bool,
    never_close_unclosed: bool,
) {
    let wikidot = ctx.wikidot;
    let flag_score = ctx.flag_score;
    let nested = ctx.nested;
    let never_close = ctx.never_close;

    let partial_trailing_blank_wraps = if wikidot && !flag_score {
        let full = parser.full_text().inner();
        let full = if parser.in_footnote() {
            wikidot_truncate_at_footnote_close(full, list_end)
        } else {
            full
        };
        wikidot_partial_item_trailing_blank_wraps(
            full,
            ctx.opener_start,
            list_end,
            partial_item_indices.len(),
        )
    } else {
        None
    };
    apply_wikidot_scored_trailing_unwrap(
        parser,
        list_end,
        wikidot,
        flag_score,
        scored_trailing_space_blank,
        preserved_math_tail_paragraph,
        loose_tail_merged,
        never_close_unclosed,
        nested,
        items,
        partial_item_indices,
        top_li_leading_nl_flags,
    );
    if wikidot
        && !flag_score
        && !nested
        && !never_close
        && !wikidot_current_explicit_list_is_upper(parser)
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body()
        && !parser.in_wikidot_advanced_table_cell_body()
        && !parser.in_wikidot_simple_table_cell()
        && !wikidot_in_alignment_body(parser)
        && !wikidot_crossed_alignment_context(parser, ctx.opener_start, list_end)
        && !{
            let full = parser.full_text().inner();
            let prefix = full.get(..ctx.opener_start).unwrap_or("");
            let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
            let prev_line = if line_start == 0 {
                ""
            } else {
                prefix[..line_start - 1].rsplit('\n').next().unwrap_or("")
            };
            prev_line.trim_start_matches([' ', '\t']).starts_with("||")
        }
        && !parser.body_end_boundary_accepts("div")
        && !parser.body_end_boundary_accepts("note")
        && !parser.body_end_boundary_accepts("collapsible")
        && !parser.body_end_boundary_accepts("tab")
        && !parser.body_end_boundary_accepts("tabview")
        && !wikidot_after_close_has_inline_prose(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
        )
    {
        let list_source = parser
            .full_text()
            .inner()
            .get(ctx.opener_start..list_end)
            .unwrap_or("");
        let last_item_trailing_blank =
            list_source.rsplit_once("[[li").is_some_and(|(_, rest)| {
                rest.split_once("[[/li").is_some_and(|(body, _)| {
                    body.ends_with("\n\n") || body.ends_with("\r\n\r\n")
                })
            });
        let only_last_item = partial_item_indices.last().copied();
        for &idx in partial_item_indices {
            if Some(idx) != only_last_item
                || last_item_trailing_blank
                || partial_trailing_blank_wraps.as_ref().is_some_and(|wraps| {
                    wraps.get(partial_item_indices.len() - 1).copied() == Some(true)
                })
            {
                continue;
            }
            if let Some(ListItem::Elements { elements, .. }) = items.get_mut(idx)
                && !elements
                    .iter()
                    .any(|el| matches!(el, Element::Text(text) if text.contains("[[")))
                && elements.len() >= 2
                && matches!(
                    elements.last(),
                    Some(Element::Container(c))
                        if c.ctype() == ContainerType::Paragraph
                            && c.elements().iter().all(Element::paragraph_safe)
                )
                && elements
                    .iter()
                    .take(elements.len().saturating_sub(1))
                    .all(Element::paragraph_safe)
            {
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
                if partial_trailing_blank_wraps
                    .as_ref()
                    .is_some_and(|wraps| wraps[pos])
                {
                    continue;
                }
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
                    && elements
                        .iter()
                        .take(elements.len().saturating_sub(1))
                        .all(Element::paragraph_safe)
                    && matches!(
                        elements.last(),
                        Some(Element::Container(c))
                            if c.ctype() == ContainerType::Paragraph
                                && c.elements().iter().all(Element::paragraph_safe)
                                && !matches!(c.elements().last(), Some(Element::LineBreak))
                    )
                {
                    unwrap_wikidot_scored_li_paragraphs(elements);
                }
            }
        }
    }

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
        for item in items.iter_mut() {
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
                && !wikidot_item_subtree_has_footnote(elements)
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
                elements.push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    tail,
                    AttributeMap::new(),
                ))));
            }
        }
    }

    let in_tableadv_cell = parser.in_wikidot_advanced_table_cell_body();
    if wikidot
        && !never_close
        && (!nested || in_tableadv_cell)
        && wikidot_deflist_tail_follower_wraps(
            parser.full_text().inner().get(list_end..).unwrap_or(""),
            in_tableadv_cell,
        )
    {
        for item in items.iter_mut() {
            let ListItem::Elements {
                elements,
                attributes,
            } = item
            else {
                continue;
            };
            let Some(deflist_idx) = elements
                .iter()
                .rposition(|el| matches!(el, Element::DefinitionList(_)))
            else {
                continue;
            };
            let tail_slice = &elements[deflist_idx + 1..];
            if !tail_slice.is_empty()
                && tail_slice.iter().all(Element::paragraph_safe)
                && !tail_slice.iter().any(|el| {
                    matches!(
                        el,
                        Element::Text(text) | Element::Raw(text) if text.contains("[[")
                    )
                })
                && tail_slice.iter().any(|el| {
                    !el.is_whitespace()
                        && !matches!(el, Element::LineBreak | Element::LineBreaks(_))
                })
            {
                let tail = elements.split_off(deflist_idx + 1);
                let mut container =
                    Container::new(ContainerType::Paragraph, tail, AttributeMap::new());
                if !attributes
                    .get()
                    .contains_key(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER)
                {
                    container.set_internal_flag(
                        WikidotInternalFlags::DEFLIST_TAIL_INLINE_PARAGRAPH,
                    );
                } else {
                    container.set_internal_flag(
                        WikidotInternalFlags::DEFLIST_TAIL_BLANK_PARAGRAPH,
                    );
                }
                elements.push(Element::Container(Box::new(container)));
            }
        }
    }
}

fn wikidot_deflist_tail_follower_wraps(after_list: &str, in_tableadv_cell: bool) -> bool {
    let mut rest = after_list;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        if trimmed.is_empty() {
            return in_tableadv_cell;
        }
        let line = trimmed.split('\n').next().unwrap_or(trimmed);
        let line = line.trim_end_matches([' ', '\t', '\r']);
        let lower = line.to_ascii_lowercase();
        if let Some(after_close) = lower.strip_prefix("[[/") {
            let name_end = after_close
                .find([']', ' ', '\t'])
                .unwrap_or(after_close.len());
            let name = after_close[..name_end].trim_end_matches('_');
            if matches!(name, "li" | "ul" | "ol")
                && let Some(close_end) = line.find("]]")
            {
                rest = &trimmed[close_end + 2..];
                continue;
            }
            return !matches!(name, "div" | "note" | "collapsible");
        }
        let pluses = line.bytes().take_while(|&b| b == b'+').count();
        if line.starts_with('>')
            || lower.starts_with("----")
            || lower.starts_with("====")
            || lower.starts_with("~~~~")
            || lower.starts_with("* ")
            || lower.starts_with("# ")
            || lower.starts_with(": ")
            || ((1..=6).contains(&pluses)
                && line
                    .as_bytes()
                    .get(pluses)
                    .is_some_and(|&b| b == b' ' || b == b'\t'))
        {
            return false;
        }
        if let Some(inner) = lower.strip_prefix("[[") {
            let name_end = inner.find([']', ' ', '\t']).unwrap_or(inner.len());
            let name = inner[..name_end].trim_end_matches('_');
            if matches!(
                name,
                "ul" | "ol" | "code" | "math" | "bibliography" | "note" | "collapsible"
            ) || (name == "div" && !lower.contains("[[/div]]"))
            {
                return false;
            }
        }
        return true;
    }
}

fn stamp_scored_list_bibliography_cross_segments<'t>(
    element: &mut Element<'t>,
    source: &'t str,
    opener_start: usize,
    list_end: usize,
    nested: bool,
) {
    let Element::List {
        items, attributes, ..
    } = element
    else {
        return;
    };
    if wikidot_list_items_have_blank_line(items) {
        return;
    }
    attributes.insert(
        crate::parsing::inline_format::WIKIDOT_LIST_SCORED_NO_BLANK_MARKER,
        Cow::Borrowed(""),
    );
    if nested {
        return;
    }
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
        crate::parsing::inline_format::normalize_wikidot_cross_segments(&mut segments);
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
        crate::parsing::inline_format::normalize_wikidot_cross_segments(&mut segments);
    }
}

fn try_splice_pipe_row_after_crossed_table<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    element: &mut Element<'t>,
    errors: &mut Vec<ParseError>,
    opener_start: usize,
    list_end: usize,
    list_type: ListType,
) -> bool {
    if !wikidot_crossed_table_tail_has_following_pipe_row(
        parser.full_text().inner(),
        opener_start,
        list_end,
        list_type,
    ) {
        return false;
    }
    if try_splice_pipe_follower_list_closed_tail(parser, element, errors) {
        return true;
    }
    let mut spliced = false;
    if let Element::List {
        items,
        attributes,
        wikidot_unclosed,
        ..
    } = element
        && let Some(ListItem::Elements { elements, .. }) = items.last_mut()
        && let Some(Element::Table(table)) = elements.last_mut()
        && table.table_type == TableType::Simple
        && !table.rows.is_empty()
    {
        let mut sub = (**parser).clone();
        step_past_optional_pipe_linebreak(&mut sub);
        spliced = apply_pipe_table_result(
            crate::parsing::rule::impls::table::wikidot_consume_pipe_table_at_current(
                &mut sub,
            ),
            parser,
            &sub,
            table,
            attributes,
            wikidot_unclosed,
            errors,
        );
    }
    let _ = spliced;
    false
}

fn step_past_optional_pipe_linebreak(parser: &mut Parser<'_, '_>) {
    if parser.current().token == Token::LineBreak {
        let _ = parser.step();
    }
}

fn apply_pipe_table_result<'r, 't>(
    result: Option<(crate::tree::Table<'t>, Vec<ParseError>)>,
    parser: &mut ParserWrap<'_, 'r, 't>,
    sub: &Parser<'r, 't>,
    table: &mut crate::tree::Table<'t>,
    attributes: &mut AttributeMap<'t>,
    wikidot_unclosed: &mut bool,
    errors: &mut Vec<ParseError>,
) -> bool {
    if let Some((next_table, next_errors)) = result {
        append_pipe_table_rows(table, next_table.rows.into_iter());
        *wikidot_unclosed = true;
        attributes.insert(
            WIKIDOT_IMPLIED_LIST_MARKER,
            Cow::Borrowed(WIKIDOT_CROSSED_LIST),
        );
        errors.extend(next_errors);
        parser.update(sub);
        parser.record_wikidot_post_list_follower_wrap(false);
        true
    } else {
        false
    }
}

fn append_pipe_table_rows<'t>(
    table: &mut crate::tree::Table<'t>,
    mut next_rows: impl Iterator<Item = crate::tree::TableRow<'t>>,
) {
    if let Some(last_row) = table.rows.last_mut() {
        last_row.cells.push(crate::tree::TableCell {
            elements: Vec::new(),
            header: false,
            column_span: std::num::NonZeroU32::new(1).unwrap(),
            align: None,
            attributes: crate::tree::AttributeMap::new(),
        });
    }
    let mut first_cells = next_rows.next().map_or_else(Vec::new, |row| row.cells);
    if let Some(last_row) = table.rows.last_mut() {
        last_row.cells.append(&mut first_cells);
    }
    table.rows.extend(next_rows);
}

struct CrossedPipeFollowerListTail {
    row_line_end: usize,
    native_start: usize,
    closer_start: usize,
    closer_end: usize,
}

fn scan_bracket_tag(text: &str, start: usize) -> Option<(usize, bool, &str)> {
    let rest = text.get(start..)?;
    if !rest.starts_with("[[") {
        return None;
    }
    let close = rest[2..].find("]]")? + 2;
    let content = &rest[2..close];
    if content.contains('\n') {
        return None;
    }
    let trimmed = content.trim_start_matches([' ', '\t']);
    let (closing, after_slash) = match trimmed.strip_prefix('/') {
        Some(stripped) => (true, stripped),
        None => (false, trimmed),
    };
    let word = after_slash.split_whitespace().next()?;
    let name = word.trim_end_matches('_');
    Some((start + close + 2, closing, name))
}

fn balanced_list_close_in(text: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    let mut depth = 1usize;
    let mut index = from;
    let bytes = text.as_bytes();
    while index + 1 < text.len() {
        if bytes[index] == b'[' && bytes[index + 1] == b'[' {
            match scan_bracket_tag(text, index) {
                Some((tag_end, closing, tag_name)) => {
                    if tag_name.eq_ignore_ascii_case(name) {
                        if closing {
                            depth -= 1;
                            if depth == 0 {
                                return Some((index, tag_end));
                            }
                        } else {
                            depth += 1;
                        }
                    }
                    index = tag_end;
                    continue;
                }
                None => {
                    index += 2;
                    continue;
                }
            }
        }
        index += 1;
    }
    None
}

fn crossed_pipe_follower_list_tail(
    source: &str,
    row_start: usize,
) -> Option<CrossedPipeFollowerListTail> {
    let mut line_start = row_start;
    let row_line_end = loop {
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |offset| line_start + offset);
        let line = source[line_start..line_end].trim_end_matches('\r');
        if line_start == row_start {
            if !line.starts_with("||") {
                return None;
            }
        } else if line.trim_start_matches([' ', '\t']).starts_with("||") {
            return None;
        }
        if line.trim_end().ends_with("||") {
            break line_end;
        }
        if line_end == source.len() {
            return None;
        }
        line_start = line_end + 1;
    };
    let row_text = &source[row_start..row_line_end];
    let mut index = 0usize;
    let (opener_end, opener_name) = loop {
        let rel = row_text[index..].find("[[")? + index;
        match scan_bracket_tag(row_text, rel) {
            Some((tag_end, closing, name)) => {
                if !closing
                    && (name.eq_ignore_ascii_case("ul")
                        || name.eq_ignore_ascii_case("ol"))
                    && balanced_list_close_in(row_text, tag_end, name).is_none()
                {
                    break (tag_end, name);
                }
                index = tag_end.max(rel + 2);
            }
            None => {
                index = rel + 2;
            }
        }
    };
    let (closer_start, closer_end) =
        balanced_list_close_in(source, row_start + opener_end, opener_name)?;
    let closer_line_start = source[..closer_start]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let native_start = row_line_end + 1;
    let mut line_start = native_start;
    while line_start <= closer_line_start {
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |offset| line_start + offset);
        let line = source[line_start..line_end].trim_end_matches('\r');
        let trimmed = line.trim_start_matches([' ', '\t']);
        if !(trimmed.starts_with("* ") || trimmed.starts_with("# ")) {
            return None;
        }
        if line_start == closer_line_start {
            break;
        }
        line_start = line_end + 1;
    }
    let closer_line_end = source[closer_start..]
        .find('\n')
        .map_or(source.len(), |offset| closer_start + offset);
    if !source[closer_end..closer_line_end]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
    {
        return None;
    }
    Some(CrossedPipeFollowerListTail {
        row_line_end,
        native_start,
        closer_start,
        closer_end,
    })
}

fn try_splice_pipe_follower_list_closed_tail<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    element: &mut Element<'t>,
    errors: &mut Vec<ParseError>,
) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    let Some(ListItem::Elements { elements, .. }) = items.last_mut() else {
        return false;
    };
    let Some(Element::Table(table)) = elements.last_mut() else {
        return false;
    };
    if table.table_type != TableType::Simple || table.rows.is_empty() {
        return false;
    }

    let mut sub = (**parser).clone();
    step_past_optional_pipe_linebreak(&mut sub);
    if sub.current().token != Token::TableColumn {
        return false;
    }
    let row_start = sub.current().span_start();
    let source = parser.full_text().inner();
    let Some(shape) = crossed_pipe_follower_list_tail(source, row_start) else {
        return false;
    };
    let tokenization = crate::tokenize(source);
    let tokens = tokenization.tokens();
    let is_column = |token: &crate::parsing::ExtractedToken| {
        matches!(
            token.token,
            Token::TableColumn
                | Token::TableColumnTitle
                | Token::TableColumnCenter
                | Token::TableColumnRight
        )
    };
    let insert_at = tokens
        .iter()
        .rposition(|token| {
            is_column(token)
                && token.span_start() >= row_start
                && token.span_end() <= shape.row_line_end
        })
        .map_or(row_start, |trailing| tokens[trailing].span_start());
    let pieces = (insert_at > row_start).then(|| {
        crossed_follower_candidate_pieces(
            source,
            parser.page_info(),
            parser.settings(),
            Some(parser.snapshot_shared_registries()),
            row_start,
            insert_at,
            &source[shape.closer_start..shape.closer_end],
            shape.native_start,
            shape.closer_start,
            shape.closer_end,
        )
    });
    let Some((
        next_table,
        next_errors,
        native_list,
        fragment_errors,
        registries,
    )): Option<CrossedFollowerPieces<'t>> = pieces.flatten() else {
        return false;
    };
    parser.restore_shared_registries(registries);

    append_pipe_table_rows(table, next_table.rows.into_iter());
    elements.push(native_list);
    errors.extend(next_errors);
    errors.extend(fragment_errors);
    loop {
        if sub.current().span_start() >= shape.closer_end
            || sub.current().token == Token::InputEnd
            || sub.step().is_err()
        {
            break;
        }
    }
    if sub.current().token == Token::LineBreak {
        let _ = sub.step();
    }
    parser.update(&sub);
    true
}

type CrossedFollowerPieces<'t> = (
    crate::tree::Table<'t>,
    Vec<ParseError>,
    Element<'t>,
    Vec<ParseError>,
    crate::parsing::parser::SharedRegistries<'static>,
);

#[allow(clippy::too_many_arguments)]
fn crossed_follower_candidate_pieces<'p>(
    source: &str,
    page_info: &crate::data::PageInfo<'p>,
    settings: &crate::settings::WikitextSettings,
    registries: Option<crate::parsing::parser::SharedRegistries<'_>>,
    row_start: usize,
    insert_at: usize,
    closer_text: &str,
    native_start: usize,
    closer_start: usize,
    closer_end: usize,
) -> Option<CrossedFollowerPieces<'static>> {
    let shift = closer_text.len();
    let mut synthetic = String::with_capacity(source.len() + shift);
    synthetic.push_str(&source[..insert_at]);
    synthetic.push_str(closer_text);
    synthetic.push_str(&source[insert_at..]);
    let tokenization = crate::tokenize(&synthetic);
    let tokens = tokenization.tokens();
    let is_column = |token: &crate::parsing::ExtractedToken| {
        matches!(
            token.token,
            Token::TableColumn
                | Token::TableColumnTitle
                | Token::TableColumnCenter
                | Token::TableColumnRight
        )
    };
    let row_index = tokens
        .iter()
        .position(|token| token.span_start() == row_start && is_column(token))?;
    let trailing_index = tokens
        .iter()
        .position(|token| is_column(token) && token.span_start() == insert_at + shift)?;
    if trailing_index <= row_index {
        return None;
    }
    let input_end = tokens.last().cloned()?;
    debug_assert_eq!(input_end.token, Token::InputEnd);

    let mut row_tokens: Vec<crate::parsing::ExtractedToken> =
        tokens[..trailing_index].to_vec();
    row_tokens.push(tokens[trailing_index].clone());
    row_tokens.extend(
        tokens
            .get(trailing_index + 1)
            .filter(|token| token.token == Token::LineBreak)
            .cloned(),
    );
    row_tokens.push(input_end.clone());
    let row_tokenization = tokenization.with_tokens(row_tokens);
    let mut row_parser =
        crate::parsing::parser::Parser::new(&row_tokenization, page_info, settings);
    if let Some(registries) = registries {
        row_parser.restore_shared_registries(registries);
    }
    for _ in 0..row_index {
        row_parser.step().ok()?;
    }
    if row_parser.current().span_start() != row_start
        || row_parser.current().token != Token::TableColumn
    {
        return None;
    }
    let (next_table, next_errors) =
        crate::parsing::rule::impls::table::wikidot_consume_pipe_table_at_current(
            &mut row_parser,
        )
        .filter(|(table, _)| !table.rows.is_empty())?;

    let shifted_native_start = native_start + shift;
    let native_index = tokens
        .iter()
        .position(|token| token.span_start() >= shifted_native_start)?;
    let real_closer_index = tokens.iter().position(|token| {
        token.span_start() == closer_start + shift && token.token == Token::LeftBlockEnd
    })?;
    if native_index >= real_closer_index
        || real_closer_index + 2 >= tokens.len()
        || tokens[real_closer_index + 2].token != Token::RightBlock
        || tokens[real_closer_index + 2].span_end() != closer_end + shift
    {
        return None;
    }
    let mut native_tokens: Vec<crate::parsing::ExtractedToken> =
        tokens[..real_closer_index].to_vec();
    native_tokens.push(input_end);
    if crate::work::exhaustion().is_some() {
        return None;
    }
    let native_tokenization = tokenization.with_tokens(native_tokens);
    let mut native_parser =
        crate::parsing::parser::Parser::new(&native_tokenization, page_info, settings);
    native_parser.restore_shared_registries(row_parser.snapshot_shared_registries());
    for _ in 0..native_index {
        native_parser.step().ok()?;
    }
    if native_parser.current().span_start() != shifted_native_start
        || !native_parser.start_of_line()
        || !matches!(
            native_parser.current().token,
            Token::BulletItem | Token::NumberedItem
        )
    {
        return None;
    }
    let success = crate::parsing::rule::impls::list::RULE_LIST
        .try_consume(&mut native_parser)
        .ok()?;
    let fragment_errors = success.errors;
    let mut fragment: Vec<Element<'static>> = success
        .item
        .into_iter()
        .map(|element| element.to_owned())
        .collect();
    let first_kept = fragment
        .iter()
        .position(|element| {
            !matches!(element, Element::LineBreak | Element::LineBreaks(_))
        })
        .unwrap_or(fragment.len());
    fragment.drain(..first_kept);
    let last_kept = fragment
        .iter()
        .rposition(|element| {
            !matches!(element, Element::LineBreak | Element::LineBreaks(_))
        })
        .map_or(0, |index| index + 1);
    fragment.truncate(last_kept);
    let native_list =
        <[Element<'static>; 1]>::try_from(fragment)
            .ok()
            .and_then(|[element]| {
                matches!(element, Element::List { .. }).then_some(element)
            })?;
    let remap_errors = |errors: Vec<ParseError>| -> Vec<ParseError> {
        errors
            .iter()
            .map(|error| {
                let span = error.span();
                let start = if span.start < insert_at {
                    span.start
                } else if span.start < insert_at + shift {
                    closer_start
                } else {
                    span.start - shift
                };
                let end = if span.end <= insert_at {
                    span.end
                } else if span.end <= insert_at + shift {
                    closer_end
                } else {
                    span.end - shift
                };
                error.with_span(start..end)
            })
            .collect()
    };
    let mut candidate_table = next_table.to_owned();
    for row in candidate_table.rows.iter_mut() {
        for cell in row.cells.iter_mut() {
            trim_wikidot_break_edge_spaces(&mut cell.elements);
        }
    }
    Some((
        candidate_table,
        remap_errors(next_errors),
        native_list,
        remap_errors(fragment_errors),
        native_parser.snapshot_shared_registries().to_owned(),
    ))
}

fn trim_wikidot_break_edge_spaces(elements: &mut Vec<Element<'static>>) {
    let mut index = 1;
    while index < elements.len() {
        let edge_space = matches!(
            &elements[index],
            Element::Text(text)
                if !text.is_empty()
                    && text.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
        );
        if edge_space
            && matches!(
                elements[index - 1],
                Element::LineBreak | Element::LineBreaks(_)
            )
        {
            elements.remove(index);
        } else {
            index += 1;
        }
    }
    for element in elements.iter_mut() {
        match element {
            Element::Container(container) => {
                trim_wikidot_break_edge_spaces(container.elements_mut());
            }
            Element::List { .. } => trim_wikidot_list_break_edge_spaces(element),
            _ => {}
        }
    }
}

fn trim_wikidot_list_break_edge_spaces(element: &mut Element<'static>) {
    let Element::List { items, .. } = element else {
        return;
    };
    let generic = items.iter().any(|item| match item {
        ListItem::Elements { attributes, .. } => attributes
            .get()
            .get("style")
            .is_some_and(|style| style.starts_with("list-style: none")),
        ListItem::SubList { .. } => false,
    });
    if !generic {
        return;
    }
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                trim_wikidot_break_edge_spaces(elements);
            }
            ListItem::SubList { element } => {
                trim_wikidot_list_break_edge_spaces(element);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn try_rejoin_following_native_list<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    element: &mut Element<'t>,
    errors: &mut Vec<ParseError>,
    ctx: &ExplicitListContext<'_>,
    closer_line_marker: Option<char>,
    closer_has_same_line_residual: bool,
    fused_close: bool,
    opener_on_list_item_line: bool,
) {
    let rejoin_marker = if ctx.wikidot
        && !ctx.nested
        && !ctx.flag_score
        && !fused_close
        && !opener_on_list_item_line
    {
        match (closer_line_marker, &mut *element) {
            (
                Some('*'),
                Element::List {
                    ltype: ListType::Bullet,
                    items,
                    ..
                },
            ) => Some((ListType::Bullet, items)),
            (
                Some('#'),
                Element::List {
                    ltype: ListType::Numbered,
                    items,
                    ..
                },
            ) => Some((ListType::Numbered, items)),
            _ => None,
        }
    } else {
        None
    };
    let Some((rejoin_ltype, base_items)) = rejoin_marker else {
        return;
    };
    if closer_has_same_line_residual
        || parser.body_end_boundary_accepts("iftags")
        || parser.has_pending_iftags_end_ahead()
    {
        return;
    }
    let mut absorb = (**parser).clone();
    if absorb.current().token == Token::LineBreak {
        let _ = absorb.step();
    }
    if !absorb.start_of_line() {
        return;
    }
    let Some(next_ltype) = (match absorb.current().token {
        Token::BulletItem => Some(ListType::Bullet),
        Token::NumberedItem => Some(ListType::Numbered),
        _ => None,
    }) else {
        return;
    };
    if next_ltype != rejoin_ltype {
        return;
    }
    let Ok(success) =
        crate::parsing::rule::impls::list::RULE_LIST.try_consume(&mut absorb)
    else {
        return;
    };
    let (extra_elements, extra_errors, _): (Elements<'t>, Vec<ParseError>, bool) =
        success.into();
    let extra_elements: Vec<Element<'t>> = extra_elements.into_iter().collect();
    for extra in extra_elements {
        if let Element::List {
            items: extra_items,
            ltype: extra_lt,
            ..
        } = extra
            && extra_lt == rejoin_ltype
        {
            base_items.extend(*extra_items);
        }
    }
    if !extra_errors.is_empty() {
        errors.extend(extra_errors);
    }
    let _ = &mut *parser;
    parser.update(&absorb);
}

#[allow(clippy::too_many_arguments)]
fn emit_explicit_list_result<'r, 't>(
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
    mut element: Element<'t>,
    mut errors: Vec<ParseError>,
    never_close_outcome: NeverCloseTailOutcome,
    never_close_prefix_output: Vec<Element<'t>>,
    never_close_split_tail: Option<Vec<Element<'t>>>,
    crossed_flags: CrossedTailFlags,
    closer_has_same_line_residual: bool,
    anchor_chromes: Vec<Element<'t>>,
    anchor_unstarred: bool,
    b5_escaped: Option<Vec<Element<'t>>>,
    escape_tail: Option<Vec<Element<'t>>>,
    scored_trailing_space_blank: bool,
    crossed_splice_terminated: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let wikidot = ctx.wikidot;
    let nested = ctx.nested;
    let continues_item = nested && !ctx.in_item_body_block;
    let flag_score = ctx.flag_score;
    let list_type = ctx.list_type;
    let opener_start = ctx.opener_start;
    let list_end = never_close_outcome.list_end;
    let fused_close = never_close_outcome.fused_close;
    let closer_line_marker = never_close_outcome.closer_line_marker;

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
    record_wikidot_explicit_list_end(parser);
    if let Some(escape_tail) = escape_tail {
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
                return ok!(false; vec![element], errors);
            }
            F::MathBlock { blank } if list_type == ListType::Numbered && !fused_close => {
                let _ = anchor_chromes;
                parser.arm_wikidot_anchor_capture(None, blank, true);
                return ok!(false; vec![element], errors);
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
        && !continues_item
        && !flag_score
        && !closer_has_same_line_residual
        && !content_after_list
        && !parser.pending_note_list_closer()
        && !parser.wikidot_cross_list_terminated_body()
        && !crossed_splice_terminated
    {
        maybe_stamp_post_list_blank_gap(parser, &mut element, list_end);
        let mut output = never_close_prefix_output;
        output.push(element);
        if let Some(split_tail) = never_close_split_tail {
            output.extend(split_tail);
        }
        if fused_close {
            output.push(text!("]"));
            if parser.current().token == Token::LineBreak {
                output.push(Element::LineBreak);
            }
        } else {
            let closer_anchor = matches!(
                (closer_line_marker, list_type),
                (Some('#'), ListType::Bullet)
            ) && !parser.wikidot_next_skipping_blanks_is_block();
            let closer_drops_break = closer_line_marker.is_some() && !closer_anchor;
            if closer_anchor {
                output.push(Element::List {
                    ltype: ListType::Bullet,
                    items: Box::new(Vec::new()),
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: true,
                    wikidot_marker_head_spawn: false,
                    wikidot_unclosed: true,
                });
            }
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
                && !ctx.never_close
                && !crossed_flags.crossed_explicit_table_unclosed
                && !crossed_flags.crossed_blockquote_ul_unclosed
                && !wikidot_explicit_list_ends_with_simple_table(&output[0])
                && !wikidot_explicit_list_ends_with_same_line_heading(
                    &output[0],
                    parser
                        .full_text()
                        .inner()
                        .get(opener_start..list_end)
                        .unwrap_or(""),
                )
                && !wikidot_explicit_list_ends_with_unterminated_deflist(
                    &output[0],
                    parser
                        .full_text()
                        .inner()
                        .get(opener_start..list_end)
                        .unwrap_or(""),
                    parser.full_text().inner().get(list_end..).unwrap_or(""),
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
                        .look_ahead(0)
                        .is_some_and(|next| next.token == Token::InputEnd))
                && !(parser.current().token == Token::ParagraphBreak
                    && parser
                        .current_slice()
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
        return ok!(false; output, errors);
    }
    if fused_close && !nested && !flag_score {
        let source = parser.full_text().inner();
        let line_start = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
        let line_prefix = source[line_start..opener_start].trim_start();
        let in_native_item_line = (line_prefix.starts_with('*')
            || line_prefix.starts_with('#'))
            && line_prefix[1..].starts_with([' ', '\t']);
        let same_line_residual = !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        );
        if !in_native_item_line && same_line_residual {
            return ok!(false; vec![element, Element::LineBreak, text!("]")], errors);
        }
    }
    if fused_close {
        return ok!(false; vec![element, text!("]")], errors);
    }
    if list_type == ListType::Numbered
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
        return success_elements_with_paragraph_safety(false, output, errors);
    }
    if wikidot
        && !continues_item
        && !follower_wrap
        && parser.current().token == Token::LineBreak
        && parser.wikidot_next_line_is_post_list_keep_head()
    {
        parser.step()?;
        return ok!(false; vec![element, Element::LineBreak], errors);
    }
    if wikidot
        && flag_score
        && continues_item
        && parser.current().token == Token::LineBreak
        && parser.wikidot_next_line_opens_list_break_block()
    {
        parser.step()?;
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
        let next_pipe_byte = next_tok.span_start();
        crate::parsing::rule::impls::table::set_wikidot_scored_list_literal_pipe_byte(
            parser,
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
        && let Some(after_break) = parser.full_text().inner().get(next_tok.span_start()..)
        && {
            let first_line = after_break.split('\n').next().unwrap_or("");
            first_line.starts_with(':') && first_line.contains(" : ")
        }
    {
        parser.step()?;
        let mut output = vec![element, Element::Text(Cow::Borrowed("\n"))];
        output.push(text!(":"));
        parser.step()?;
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            let before = parser.current().span_start();
            let consumed = crate::parsing::consume::consume(parser)?;
            errors.extend(consumed.errors);
            output.extend(consumed.item);
            if parser.current().span_start() <= before {
                break;
            }
        }
        return ok!(false; output, errors);
    }
    if wikidot
        && parser.in_wikidot_scored_span_body()
        && let Element::List { attributes, .. } = &mut element
    {
        let source = parser.full_text().inner();
        let through_close = source[..list_end].trim_end_matches([' ', '\t', '\r', '\n']);
        let line_start = through_close.rfind('\n').map_or(0, |index| index + 1);
        if crate::parsing::rule::impls::table::wikidot_pipe_row_span_crossed_list_end(
            parser, line_start,
        ) == Some(through_close.len())
        {
            attributes.insert(
                crate::tree::WIKIDOT_LIST_PIPE_ROW_SPAN_MARKER,
                Cow::Borrowed(""),
            );
        }
    }
    maybe_stamp_post_list_blank_gap(parser, &mut element, list_end);
    if never_close_outcome.close_upper_in_cell_blank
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

pub(super) fn parse_list_block_impl<'r, 't>(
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
    let in_item_body_block = nested
        && parser.in_block_within_partial()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body();
    let wikidot = parser.settings().layout.legacy();
    let parser = &mut ParserWrap::new(parser, AcceptsPartial::ListItem);

    assert!(!flag_star, "List block doesn't allow star flag");
    assert_block_name(block_rule, name);

    let ctx = ExplicitListContext {
        block_rule,
        list_type,
        name,
        opener_start,
        flag_score,
        in_head,
        nested,
        in_item_body_block,
        wikidot,
        never_close: wikidot && name != block_rule.accepts_names[0],
        is_list_container: block_rule.is_list_container(),
    };

    let (mut attributes, this_list_ordinal) =
        match check_list_block_head_gates(parser, &ctx)?.item {
            HeadGateResult::Demoted(demoted) => return ok!(false; demoted),
            HeadGateResult::Proceed {
                attributes,
                this_list_ordinal,
            } => (attributes, this_list_ordinal),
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

    let mut collected = match collect_explicit_list_body(parser, &ctx)? {
        CollectBodyResult::Early(early) => return Ok(early),
        CollectBodyResult::Body(body) => body,
    };
    let list_end = collected.never_close_outcome.list_end;
    let fused_close = collected.never_close_outcome.fused_close;
    let mut closer_has_same_line_residual = collected.closer_has_same_line_residual;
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

    if flag_score {
        strip_newlines(&mut collected.elements);
    }

    if collected.elements.is_empty() {
        return build_empty_explicit_list_result(
            parser,
            &ctx,
            &attributes,
            list_end,
            fused_close,
            closer_has_same_line_residual,
            collected.errors,
            false,
        );
    }

    let mut assembled = assemble_explicit_list_items(
        parser,
        &ctx,
        collected.elements,
        &collected.borrowed_closer_splits,
        list_end,
        collected.never_close_outcome.unclosed,
        deeper_blank_before_content,
        wrap_gates,
    );

    if wikidot
        && !nested
        && !flag_score
        && collected.never_close_outcome.closer_line_marker.is_some()
        && !parser.in_wikidot_advanced_table_cell_body()
        && absorb_wikidot_table_close_tail_on_closer_line(parser, &mut assembled.items)
    {
        closer_has_same_line_residual = false;
    }

    let (preserved_math_tail_paragraph, loose_tail_merged, scored_trailing_space_blank) =
        finalize_explicit_list_trailing_literals(
            parser,
            &ctx,
            &mut assembled,
            list_end,
            collected.never_close_outcome.swallowed_break,
        );

    let (b5_escaped, escape_tail, cross_ejected_none) = apply_post_item_list_passes(
        parser,
        &ctx,
        &mut assembled.items,
        &assembled.partial_item_indices,
        assembled.partial_count,
        assembled.skipped_empty_partial,
        &attributes,
        this_list_ordinal,
        list_end,
        collected.hoist_count,
    );
    if cross_ejected_none {
        return ok!(false; Elements::None, collected.errors);
    }

    if assembled.items.is_empty() {
        return finish_empty_explicit_list(
            b5_escaped,
            parser,
            &ctx,
            &attributes,
            list_end,
            fused_close,
            closer_has_same_line_residual,
            collected.errors,
        );
    }

    apply_post_empty_list_item_rewrites(
        parser,
        &ctx,
        &mut assembled.items,
        &assembled.partial_item_indices,
        list_end,
        &assembled.top_li_leading_nl_flags,
        scored_trailing_space_blank,
        preserved_math_tail_paragraph,
        loose_tail_merged,
        collected.never_close_outcome.unclosed,
    );

    let crossed_flags = apply_wikidot_crossed_tail_flags(
        parser,
        opener_start,
        list_end,
        wikidot,
        nested,
        flag_score,
        list_type,
        assembled.content_follows,
        &mut assembled.items,
    )?;

    if wikidot
        && !collected.never_close_outcome.unclosed
        && !fused_close
        && parser.current().token == Token::Bold
        && parser
            .full_text()
            .inner()
            .get(..opener_start)
            .and_then(|lead| lead.strip_suffix("**"))
            .is_some_and(|lead| !lead.ends_with('*'))
    {
        for item in &mut assembled.items {
            if let ListItem::Elements { elements, .. } = item
                && elements
                    .iter()
                    .any(|element| matches!(element, Element::HorizontalRule))
            {
                wrap_rule_tails(elements);
            }
        }
    }

    let crossed_unclosed = crossed_flags.mid_list_table_unclosed
        || crossed_flags.crossed_explicit_table_unclosed
        || crossed_flags.crossed_blockquote_ul_unclosed;
    if crossed_unclosed {
        attributes.insert(
            WIKIDOT_IMPLIED_LIST_MARKER,
            Cow::Borrowed(WIKIDOT_CROSSED_LIST),
        );
    }
    let mut element = Element::List {
        ltype: list_type,
        items: Box::new(assembled.items),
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
        wikidot_unclosed: crossed_unclosed,
    };
    if wikidot
        && !nested
        && !flag_score
        && parser.current().token == Token::InputEnd
        && WikidotListRowTail::after_list_head(parser.full_text().inner(), opener_start)
            .is_some()
        && let Element::List {
            wikidot_unclosed, ..
        } = &mut element
    {
        *wikidot_unclosed = true;
        return ok!(false; element, collected.errors);
    }
    let never_close_prefix_output: Vec<Element<'t>> =
        if !assembled.never_close_loose_prefix.is_empty() {
            if collected.never_close_outcome.had_post_close_tail {
                vec![Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    assembled.never_close_loose_prefix,
                    AttributeMap::new(),
                )))]
            } else {
                if flag_score {
                    assembled.never_close_loose_prefix.push(Element::LineBreak);
                }
                assembled.never_close_loose_prefix
            }
        } else {
            Vec::new()
        };
    if collected.never_close_outcome.unclosed
        && let Element::List {
            items,
            wikidot_unclosed,
            ..
        } = &mut element
    {
        let follower = wikidot_upper_list_follower(parser.full_text().inner(), list_end);
        if !parser.in_footnote()
            && !parser.in_wikidot_advanced_table_cell_body()
            && ((!collected.never_close_outcome.had_post_close_tail
                && (follower == UpperListFollower::Nothing
                    || !parser.body_end_boundaries_is_empty()))
                || collected.never_close_outcome.absorbed_scored
                || (parser.body_end_boundaries_is_empty()
                    && (wikidot_list_joins_block_run(
                        parser.full_text().inner(),
                        opener_start,
                    ) || wikidot_page_ends_in_scored_inline(
                        parser.full_text().inner(),
                    ) || parser.full_text().inner()[opener_start..list_end]
                        .contains("[[image"))))
        {
            *wikidot_unclosed = true;
        }
        if !collected.never_close_outcome.had_post_close_tail
            && !flag_score
            && !collected.never_close_outcome.absorbed_scored
            && !closer_has_same_line_residual
            && (follower != UpperListFollower::Block
                || !parser.body_end_boundaries_is_empty())
            && !parser.in_wikidot_advanced_table_cell_body()
            && let Some(ListItem::Elements { elements, .. }) = items
                .iter_mut()
                .rfind(|item| matches!(item, ListItem::Elements { .. }))
        {
            elements.push(Element::LineBreak);
        }
    }
    let never_close_split_tail = if collected.never_close_outcome.unclosed
        && !nested
        && !parser.in_footnote()
        && !parser.in_wikidot_advanced_table_cell_body()
    {
        split_wikidot_never_close_nested_list(&mut element).or_else(|| {
            split_wikidot_never_close_paragraph(
                &mut element,
                collected.never_close_outcome.had_tail,
            )
        })
    } else {
        None
    };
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
    if wikidot && flag_score {
        stamp_scored_list_bibliography_cross_segments(
            &mut element,
            parser.full_text().inner(),
            opener_start,
            list_end,
            nested,
        );
    }
    try_rejoin_following_native_list(
        parser,
        &mut element,
        &mut collected.errors,
        &ctx,
        collected.never_close_outcome.closer_line_marker,
        closer_has_same_line_residual,
        fused_close,
        crossed_flags.opener_on_list_item_line,
    );
    if wikidot
        && flag_score
        && wikidot_scored_row_tail_close_at_eof(
            parser.full_text().inner(),
            opener_start,
            list_end,
            list_type,
        )
    {
        reshape_wikidot_scored_row_tail_close(&mut element);
    }
    if wikidot
        && !nested
        && flag_score
        && !parser.in_footnote()
        && !parser.in_wikidot_advanced_table_cell_body()
        && wikidot_scored_table_tail_swallows_page_tail(
            &element,
            parser.full_text().inner(),
            opener_start,
            list_end,
            list_type,
        )
        && let Element::List {
            wikidot_unclosed, ..
        } = &mut element
    {
        *wikidot_unclosed = true;
        loop {
            if parser.current().token == Token::InputEnd || parser.step().is_err() {
                break;
            }
        }
    }
    let crossed_splice_terminated = wikidot
        && !nested
        && !flag_score
        && !parser.in_footnote()
        && !parser.in_wikidot_advanced_table_cell_body()
        && try_splice_pipe_row_after_crossed_table(
            parser,
            &mut element,
            &mut collected.errors,
            opener_start,
            list_end,
            list_type,
        );
    emit_explicit_list_result(
        parser,
        &ctx,
        element,
        collected.errors,
        collected.never_close_outcome,
        never_close_prefix_output,
        never_close_split_tail,
        crossed_flags,
        closer_has_same_line_residual,
        collected.anchor_chromes,
        collected.anchor_unstarred,
        b5_escaped,
        escape_tail,
        scored_trailing_space_blank,
        crossed_splice_terminated,
    )
}

pub(super) fn wikidot_has_midline_color_lead_at_eof(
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

pub(super) fn extract_bibliography_entry_values(body: &str) -> Vec<&str> {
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

pub(super) fn find_adjacent_preceding_bibliography_values(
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

pub(super) fn find_adjacent_following_bibliography_values(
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
pub(super) fn wikidot_li_wrap_enclosing(
    parser: &Parser<'_, '_>,
    from_byte: usize,
) -> bool {
    wikidot_list_wrap_gates(parser, from_byte).wrap_enclosing
}

pub(super) struct WikidotListWrapGates {
    pub(super) wrap_enclosing: bool,
    pub(super) frame_wraps: bool,
    /// Whether the PU81 mid join also runs inside an enclosing flat frame or
    /// advanced table cell (BRIEF-DIVMID). Live keeps text between two
    /// native lists joined into one inline-styled item inside
    /// div/note/collapsible/align bodies and table cells exactly as at page
    /// root; the frame-veto followers still opt the frame tail back out
    /// (BRIEF-RM83 shape 4).
    pub(super) mid_join_enclosed: bool,
    /// Whether the list head starts its own line (only indentation before
    /// it). A head hoisted off a list or quote item line is a lost-owner
    /// formation whose items are emitted at the owner level, where live
    /// keeps the inter-list text unjoined (frozen pin
    /// list/hoisted-between-lazy-line).
    pub(super) head_is_own_line: bool,
}

pub(super) fn wikidot_list_wrap_gates(
    parser: &Parser<'_, '_>,
    from_byte: usize,
) -> WikidotListWrapGates {
    use crate::parsing::rule::impls::line_owner::{
        WikidotListFollower, wikidot_list_follower_kind,
    };
    let follower = wikidot_list_follower_kind(parser, from_byte);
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

/// PU81 (plainul-text-mid): turns a trailing lone native sub-list into the
/// open inline-styled item the sibling-list merge below produces, so
/// pending literal content (or the arriving list) can join it.
fn inline_wikidot_sublist_item<'t>(
    items: &mut Vec<ListItem<'t>>,
    tail: impl IntoIterator<Item = Element<'t>>,
) {
    if matches!(items.last(), Some(ListItem::SubList { .. }))
        && let Some(ListItem::SubList { element: sub }) = items.pop()
    {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("style", cow!("list-style: none; display: inline")));
        let mut elements = vec![*sub];
        elements.extend(tail);
        items.push(ListItem::Elements {
            elements: Box::new(elements),
            attributes,
        });
    }
}

/// REFCORR182 (#406): whether an explicit `[[li]]` item contains an internal
/// blank-line or block split (horizontal rule, heading, blockquote, paragraph,
/// or authored blank line) after a non-empty literal lead segment.
pub(super) fn wikidot_li_has_split_literal_lead(
    list_item: &ListItem<'_>,
    list_body_source: &str,
) -> bool {
    if let ListItem::Elements { elements, .. } = list_item {
        let mut seen_lead = false;
        for element in elements.iter() {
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

pub(super) fn wikidot_list_head_is_own_line(source: &str, head_byte: usize) -> bool {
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
pub(super) fn join_wikidot_frame_tail_literals<'t>(
    source: &str,
    items: &mut Vec<ListItem<'t>>,
    pending: &mut Vec<Element<'t>>,
) -> bool {
    if matches!(items.last(), Some(ListItem::SubList { .. })) {
        inline_wikidot_sublist_item(items, []);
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
pub(super) fn wikidot_blank_line_before(source: &str, content_start: usize) -> bool {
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
pub(super) enum WikidotBlankSegment<'t> {
    Run {
        elements: Vec<Element<'t>>,
        blank_before: bool,
    },
    Other(Box<Element<'t>>),
}

/// MIDBLANK: the borrowed shape of one blank-delimited piece of pending
/// mid literals, expressed as index ranges into the element slice the
/// plan was computed from. Planning borrows the elements, so speculative
/// callers can inspect the segmentation (segment count, leading segment
/// kinds, blank flags) without cloning the vector; the owning split
/// builds real segments from the plan only when the shape matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WikidotBlankSegmentPlan {
    Run {
        start: usize,
        end: usize,
        blank_before: bool,
    },
    Other {
        index: usize,
    },
}

/// MIDBLANK: computes the blank-run segmentation of `elements` without
/// moving them. A break cluster between two content elements joins the
/// surrounding run unless the next content element starts its line after
/// a blank line, in which case the cluster belongs to no segment and the
/// following run is marked `blank_before`. Leading and trailing
/// separators belong to no segment either.
pub(super) fn wikidot_plan_blank_runs(
    source: &str,
    elements: &[Element<'_>],
) -> Vec<WikidotBlankSegmentPlan> {
    fn is_separator(element: &Element<'_>) -> bool {
        element.is_whitespace() || matches!(element, Element::LineBreaks(_))
    }
    let start = elements
        .iter()
        .position(|element| !is_separator(element))
        .unwrap_or(elements.len());
    let end = elements
        .iter()
        .rposition(|element| !is_separator(element))
        .map_or(start, |index| index + 1);
    let mut plan = Vec::new();
    let mut run_start: Option<usize> = None;
    let mut run_blank_before = false;
    let mut cluster_start: Option<usize> = None;
    for (offset, element) in elements[start..end].iter().enumerate() {
        let index = start + offset;
        if is_separator(element) {
            if cluster_start.is_none() {
                cluster_start = Some(index);
            }
            continue;
        }
        if !element.paragraph_safe() {
            if let Some(run) = run_start.take() {
                plan.push(WikidotBlankSegmentPlan::Run {
                    start: run,
                    end: cluster_start.unwrap_or(index),
                    blank_before: run_blank_before,
                });
            }
            run_blank_before = false;
            cluster_start = None;
            plan.push(WikidotBlankSegmentPlan::Other { index });
            continue;
        }
        if let Some(cluster) = cluster_start.take() {
            let blank = element_source_offset(source, element)
                .is_some_and(|offset| wikidot_blank_line_before(source, offset));
            if blank {
                if let Some(run) = run_start.take() {
                    plan.push(WikidotBlankSegmentPlan::Run {
                        start: run,
                        end: cluster,
                        blank_before: run_blank_before,
                    });
                }
                run_blank_before = true;
            } else if run_start.is_none() {
                run_start = Some(cluster);
            }
        }
        if run_start.is_none() {
            run_start = Some(index);
        }
    }
    if let Some(run) = run_start.take() {
        plan.push(WikidotBlankSegmentPlan::Run {
            start: run,
            end: cluster_start.unwrap_or(end),
            blank_before: run_blank_before,
        });
    }
    plan
}

/// Builds the owning segments described by `plan` out of `pending`.
/// Elements the plan does not cover (trimmed separators and dropped
/// break clusters) are discarded.
pub(super) fn wikidot_build_blank_segments<'t>(
    pending: Vec<Element<'t>>,
    plan: &[WikidotBlankSegmentPlan],
) -> Vec<WikidotBlankSegment<'t>> {
    let mut segments = Vec::with_capacity(plan.len());
    let mut plan_iter = plan.iter();
    let mut current = plan_iter.next();
    let mut open_run: Option<(Vec<Element<'t>>, bool)> = None;
    for (index, element) in pending.into_iter().enumerate() {
        while let Some(entry) = current {
            let entry_end = match *entry {
                WikidotBlankSegmentPlan::Run { end, .. } => end,
                WikidotBlankSegmentPlan::Other { index } => index + 1,
            };
            if index < entry_end {
                break;
            }
            if let Some((elements, blank_before)) = open_run.take() {
                segments.push(WikidotBlankSegment::Run {
                    elements,
                    blank_before,
                });
            }
            current = plan_iter.next();
        }
        match current {
            Some(WikidotBlankSegmentPlan::Run {
                start,
                blank_before,
                ..
            }) if index >= *start => {
                open_run
                    .get_or_insert_with(|| (Vec::new(), *blank_before))
                    .0
                    .push(element);
            }
            Some(WikidotBlankSegmentPlan::Other { index: other }) if index == *other => {
                segments.push(WikidotBlankSegment::Other(Box::new(element)));
            }
            _ => {}
        }
    }
    if let Some((elements, blank_before)) = open_run.take() {
        segments.push(WikidotBlankSegment::Run {
            elements,
            blank_before,
        });
    }
    segments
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
pub(super) fn wikidot_split_blank_runs<'t>(
    source: &str,
    pending: Vec<Element<'t>>,
) -> Vec<WikidotBlankSegment<'t>> {
    let plan = wikidot_plan_blank_runs(source, &pending);
    wikidot_build_blank_segments(pending, &plan)
}

/// MIDBLANK: appends one run bare (no paragraph wrap), dropping its
/// trailing breaks (they are separators, not run content). Leading breaks
/// stay: they glue the run to a preceding formed block on live
/// (muse-probe-midblank-mid-div-textlast-noblank renders `<br>t1` bare).
pub(super) fn wikidot_push_bare_mid_run<'t>(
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
pub(super) enum BareRunEdge {
    First,
    Last,
    Both,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct LiteralListItemOptions {
    pub(super) append_to_last: bool,
    pub(super) outer_list_is_scored: bool,
    pub(super) content_follows: bool,
    pub(super) f7_enclosing: bool,
    pub(super) deeper_blank_before_content: bool,
}

pub(super) fn wikidot_assemble_blank_runs(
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
        let probe_plan = wikidot_plan_blank_runs(source, pending);
        let saw_blank_run_after_table = {
            let mut saw_table = false;
            probe_plan.iter().any(|entry| match entry {
                WikidotBlankSegmentPlan::Other { index }
                    if matches!(pending[*index], Element::Table(_)) =>
                {
                    saw_table = true;
                    false
                }
                WikidotBlankSegmentPlan::Run {
                    blank_before: true, ..
                } if saw_table => true,
                _ => false,
            })
        };
        if !saw_blank_run_after_table {
            return;
        }
    }
    let segments = wikidot_split_blank_runs(source, std::mem::take(pending));
    if segments.len() <= 1 {
        *pending = segments
            .into_iter()
            .flat_map(|seg| match seg {
                WikidotBlankSegment::Run { elements, .. } => elements,
                WikidotBlankSegment::Other(_) => unreachable!(),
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
                    unreachable!();
                }
                combined.push(*element);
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
pub(super) fn join_wikidot_mid_list_literals<'t>(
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

pub(super) fn push_wikidot_mid_list_paragraph<'t>(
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
    item_elements.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        std::mem::take(run),
        AttributeMap::new(),
    ))));
}

fn literal_text_content(elements: &[Element<'_>]) -> Option<String> {
    let mut text = String::new();
    for element in elements {
        match element {
            Element::Text(part) => text.push_str(part),
            Element::LineBreak | Element::LineBreaks(_) => {}
            _ => return None,
        }
    }
    Some(text)
}

fn has_literal_scored_li_marker(elements: &[Element<'_>]) -> bool {
    let literal_only = elements.iter().all(|element| {
        matches!(
            element,
            Element::Text(_) | Element::LineBreak | Element::LineBreaks(_)
        )
    });
    let mut text = String::new();
    for element in elements {
        if let Element::Text(part) = element {
            text.push_str(part);
        }
    }
    literal_only && text.to_ascii_lowercase().contains("[[li_]]")
}

fn wrap_wikidot_crossed_table_li_close<'t>(elements: &mut Vec<Element<'t>>) {
    let Some(table_idx) = elements.iter().rposition(|element| {
        matches!(element, Element::Table(table) if table.table_type == TableType::Simple)
    }) else {
        return;
    };
    if table_idx + 1 >= elements.len()
        || !has_literal_scored_li_marker(&elements[..table_idx])
        || literal_text_content(&elements[table_idx + 1..])
            .is_none_or(|text| !text.eq_ignore_ascii_case("[[/li]]"))
    {
        return;
    }
    let mut tail = elements.split_off(table_idx + 1);
    let leading_breaks = tail
        .iter()
        .take_while(|element| {
            matches!(element, Element::LineBreak | Element::LineBreaks(_))
        })
        .count();
    tail.drain(..leading_breaks);
    push_wikidot_mid_list_paragraph(elements, &mut tail);
}

pub(super) fn wikidot_wrap_post_table_bracket_run<'t>(elements: &mut Vec<Element<'t>>) {
    let table_index = elements
        .iter()
        .rposition(|element| {
            matches!(element, Element::Table(table) if table.table_type == TableType::Simple)
        })
        .unwrap_or(elements.len());
    let start = table_index + 1;
    if start >= elements.len() {
        return;
    }
    if !elements[start..]
        .iter()
        .all(|element| element.paragraph_safe())
    {
        return;
    }
    if let Some(Element::Text(head)) = elements.get(start)
        && head.starts_with("[[")
        && !post_table_run_is_pair_span(elements, start)
    {
        let run: Vec<Element<'t>> = elements.drain(start..).collect();
        elements.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            run,
            AttributeMap::new(),
        ))));
    }
}

pub(super) fn push_literal_list_item<'t>(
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
        wrap_wikidot_crossed_table_li_close(elements);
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
                        | Element::ClearFloat(_)
                        | Element::ContentSeparator
                        | Element::Code(_)
                        | Element::Collapsible(_)
                        | Element::TableOfContents { .. }
                        | Element::BibliographyBlock { .. }
                        | Element::WikidotBlockFrame { .. }
                        | Element::Partial(PartialElement::WikidotBlockOpen(
                            crate::tree::WikidotBlockShell::Div { .. }
                                | crate::tree::WikidotBlockShell::Align { .. }
                                | crate::tree::WikidotBlockShell::Collapsible { .. }
                        ))
                ) || matches!(element, Element::Table(table) if table.table_type == TableType::Advanced)
                    || matches!(element, Element::Image(image) if image.alignment.is_some())
            }) || deeper_blank_before_content)
        {
            "list-style: none; display: inline"
        } else {
            "list-style: none"
        };
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("style", cow!(style)));
        items.push(ListItem::Elements {
            elements: Box::new(std::mem::take(elements)),
            attributes,
        });
    }
}

pub(super) fn wikidot_li_flat_spans(
    parser: &Parser<'_, '_>,
    items: &[ListItem],
) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for item in items {
        let ListItem::Elements { elements, .. } = item else {
            continue;
        };
        for element in elements.iter() {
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

pub(super) fn wikidot_li_span_covers(spans: &[(usize, usize)], pos: usize) -> bool {
    spans
        .iter()
        .any(|(head, closer)| *head < pos && pos < *closer)
}

pub(super) fn wikidot_li_open_heads(elements: &[Element]) -> Vec<usize> {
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

pub(super) fn wikidot_li_apply_b5<'t>(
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
            inner_items.push((*elements, attributes));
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
                    elements: Box::new(elements),
                    attributes,
                })
                .collect();
            outer_elements.push(Element::List {
                ltype: list_type,
                items: Box::new(inner_list_items),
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

pub(super) fn wikidot_li_split_external_close<'t>(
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
    let (item_index, mut escaped) =
        items
            .iter_mut()
            .enumerate()
            .find_map(|(item_index, item)| {
                let ListItem::Elements { elements, .. } = item else {
                    return None;
                };
                let at = elements.iter().position(|element| {
                    let Element::Partial(PartialElement::WikidotBlockClose(kind)) =
                        element
                    else {
                        return false;
                    };
                    !head_inside(kind.head_byte())
                })?;
                Some((item_index, elements.split_off(at)))
            })?;
    let mut drained: Vec<Element<'t>> = Vec::new();
    for later in items.drain(item_index + 1..) {
        let ListItem::Elements { elements, .. } = later else {
            continue;
        };
        drained.extend(*elements);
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

pub(super) fn strip_wikidot_clearfloat_line_breaks(elements: &mut Vec<Element<'_>>) {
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

pub(super) fn join_lines<'t>(lines: Vec<Vec<Element<'t>>>) -> Vec<Element<'t>> {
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
pub(super) fn unowned_dissolve_unwrap<'t>(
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
                ListItem::Elements { elements, .. } => *elements,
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
    let (pos, items) =
        elements
            .iter_mut()
            .enumerate()
            .find_map(|(pos, element)| match element {
                Element::List {
                    items,
                    wikidot_explicit_block: false,
                    wikidot_marker_head_spawn: _,
                    wikidot_unclosed: false,
                    ..
                } => Some((pos, std::mem::take(items))),
                _ => None,
            })?;
    elements.remove(pos);
    let mut dissolved: Vec<Vec<Element<'t>>> = items
        .into_iter()
        .map(|item| match item {
            ListItem::Elements { elements, .. } => *elements,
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
pub(super) fn wikidot_li_body_ends_with_dissolved_bare_div(source: &str) -> bool {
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
pub(super) fn wikidot_li_element_has_formed_flat_container(
    element: &Element<'_>,
) -> bool {
    match element {
        Element::Container(container) => {
            matches!(container.ctype(), ContainerType::Div | ContainerType::Note)
                || container
                    .elements()
                    .iter()
                    .any(wikidot_li_element_has_formed_flat_container)
        }
        Element::Collapsible(collapsible) => collapsible
            .elements
            .iter()
            .any(wikidot_li_element_has_formed_flat_container),
        // Note/collapsible formations land as wikidot block frames at this
        // stage (note-x-between, coll-x-between probes).
        Element::WikidotBlockFrame(_) => true,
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
pub(super) fn wikidot_li_body_ends_with_empty_native_marker(source: &str) -> bool {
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

pub(super) fn wikidot_li_text_is_bare_block_marker(text: &str) -> bool {
    let text = text.trim();
    if !text.starts_with("[[") || !text.ends_with("]]") {
        return false;
    }
    let Some(inner) = text
        .strip_prefix("[[")
        .and_then(|inner| inner.strip_suffix("]]"))
    else {
        unreachable!();
    };
    let inner = inner.strip_prefix('/').unwrap_or(inner);
    let name = inner.split_whitespace().next().unwrap_or(inner);
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn wikidot_li_is_inline_marker_partial(element: &Element<'_>) -> bool {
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
pub(super) fn wikidot_li_marker_only_nested_list(element: &Element<'_>) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    !items.is_empty()
        && items.iter().all(|item| match item {
            ListItem::Elements { elements, .. } => {
                let mut joined = String::new();
                let mut saw_marker_partial = false;
                for e in elements.iter() {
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

pub(super) fn trailing_wikidot_bibliography(elements: &[Element<'_>]) -> bool {
    matches!(
        elements.last(),
        Some(Element::BibliographyBlock { .. })
            | Some(Element::Partial(PartialElement::WikidotBlockClose(
                WikidotBlockCloseKind::BibliographyCrossed { .. }
            )))
    )
}

pub(super) fn note_list_would_take_enclosing_closer<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
    kind: &str,
) -> bool {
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

pub(super) fn enclosing_same_kind_list_open(
    source: &str,
    opener_start: usize,
    kind: &str,
) -> bool {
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

pub(super) fn enclosing_same_kind_list_inside_li(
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

pub(super) fn same_kind_list_depth_before(
    source: &str,
    opener_start: usize,
    kind: &str,
) -> i32 {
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

pub(super) fn same_kind_closers_ahead<'r, 't>(
    parser: &Parser<'r, 't>,
    kind: &str,
) -> usize {
    let stop_signature = parser.hard_body_end_stop_signature();
    let ordered = kind.eq_ignore_ascii_case("ol");
    if !parser.wikidot_list_closer_present(ordered) {
        return 0;
    }
    if let Some(closers) = parser.wikidot_list_closer_scan_outcome(true, ordered) {
        return closers;
    }
    let mut scan = parser.clone();
    let mut nested = 0i32;
    let mut closers = 0usize;
    // Suffix-fill trace: one entry per token the scan starts on, holding
    // (token start, same-kind raw balance before the token). A completed
    // scan can answer every later position on its path from this trace
    // alone (see `fill_same_kind_closer_scan_trace`), so a run of sibling
    // list heads pays for one tail scan instead of one per head.
    let mut trace: Vec<(usize, i32)> = Vec::new();
    let mut balance = 0i32;
    loop {
        if scan.current().token == Token::InputEnd || scan.at_hard_body_end_boundary() {
            break;
        }
        trace.push((scan.current().span_start(), balance));
        let before = scan.current().span_start();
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
                        balance += 1;
                    }
                }
            }
            Token::LeftBlockEnd => {
                let mut probe = scan.clone();
                if let Ok(name) = probe.get_end_block() {
                    if !name.ends_with('_') && name.eq_ignore_ascii_case(kind) {
                        balance -= 1;
                        if nested == 0 {
                            closers += 1;
                        } else {
                            nested -= 1;
                        }
                    }
                    scan.update(&probe);
                    if scan.current().span_start() == before {
                        unreachable!();
                    }
                    continue;
                }
            }
            _ => {}
        }
        if scan.step().is_err() || scan.current().span_start() == before {
            unreachable!();
        }
    }
    parser.cache_wikidot_list_closer_scan(true, ordered, stop_signature.clone(), closers);
    fill_same_kind_closer_scan_trace(parser, ordered, stop_signature, &trace, balance);
    closers
}

// Answers every position on a completed `same_kind_closers_ahead` scan's
// trace and stores them in the closer-scan memo. The scan's counted result
// from a position is `max(0, balance - suffix_min_balance)` over the rest
// of the scanned range (the reflected-walk identity: a closer counts
// exactly when the raw balance reaches a new minimum). Entries are keyed
// with the requesting parser's hard-boundary stop signature, captured
// before the scan runs (scan probes can push boundaries, so the stack
// read after a scan is not the requester's), and a scan only ever
// serves positions on its own path, whose fresh scans stop at the same
// tokens under the same signature.
fn fill_same_kind_closer_scan_trace(
    parser: &Parser<'_, '_>,
    ordered: bool,
    stop_signature: crate::parsing::body_end::BodyEndStopSignature,
    trace: &[(usize, i32)],
    final_balance: i32,
) {
    let mut suffix_min = final_balance;
    for &(position, balance) in trace.iter().rev() {
        let closers = balance.saturating_sub(suffix_min).max(0) as usize;
        parser.cache_wikidot_list_closer_scan_at(
            position,
            true,
            ordered,
            stop_signature.clone(),
            closers,
        );
        suffix_min = suffix_min.min(balance);
    }
}

pub(super) fn list_marker_at(text: &str, start: usize, kind: &str) -> Option<bool> {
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

pub(super) fn neutralize_wikidot_unmatched_double_dash(elements: &mut [Element<'_>]) {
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

pub(super) fn has_literal_li_close_text(elements: &[Element<'_>]) -> bool {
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

pub(super) fn strip_first_literal_li_close<'t>(elements: &mut Vec<Element<'t>>) -> bool {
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

pub(super) fn strip_wikidot_blank_after_literal_li_close(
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

pub(super) fn trim_wikidot_trailing_spaces_before_nested_explicit_list(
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

pub(super) fn wikidot_nested_list_has_surplus_li_close(source: &str) -> bool {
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

pub(super) fn wikidot_nested_list_body_has_blank_li(body: &str) -> bool {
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

pub(super) fn wikidot_top_level_li_leading_nl_flags(source: &str) -> Vec<bool> {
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

pub(super) fn wikidot_li_has_simple_table_before_last_para(
    elements: &[Element<'_>],
) -> bool {
    let Some(Element::Container(last)) = elements.last() else {
        return false;
    };
    if last.ctype() != ContainerType::Paragraph {
        return false;
    }
    elements
        .iter()
        .take(elements.len().saturating_sub(1))
        .any(|el| {
            matches!(
                el,
                Element::Table(table) if table.table_type == TableType::Simple
            )
        })
}

pub(super) fn wikidot_closer_on_native_list_item_line(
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

pub(super) fn trim_trailing_horizontal_ws(elements: &mut Vec<Element<'_>>) {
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

pub(super) fn wikidot_single_nl_followed_by_tabview<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    if parser.current().token != Token::LineBreak {
        return false;
    }
    let mut probe = parser.clone();
    if probe.step().is_err() {
        unreachable!();
    }
    while probe.current().token == Token::Whitespace {
        if probe.step().is_err() {
            unreachable!();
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
            probe.step().expect("step past head whitespace");
        }
        if probe.current().token != Token::RightBlock {
            return false;
        }
    }
    true
}

pub(super) fn wikidot_blank_separated_from_explicit_table_or_div<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    let mut saw_blank = false;
    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            Token::Whitespace | Token::LineBreak => {
                if probe.step().is_err() {
                    unreachable!();
                }
            }
            Token::ParagraphBreak => {
                saw_blank = true;
                if probe.step().is_err() {
                    unreachable!();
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
            unreachable!();
        }
    }
    while probe.current().token == Token::Whitespace {
        if probe.step().is_err() {
            unreachable!();
        }
    }
    if !matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        return false;
    }
    let head_start = probe.current().span_start();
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

pub(super) fn parse_list_item<'r, 't>(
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
        crate::parsing::rule::impls::block::arguments::retain_wikidot_html_attributes(
            &mut attributes,
        );
        normalize_wikidot_explist_id(&mut attributes);
    }
    let body_start = parser.current().span_start();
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
            && !(wikidot_enclosing_explicit_list_is_upper(parser)
                && parser.has_body_end_block(&BLOCK_LI))
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        if wikidot_current_explicit_list_is_scored(parser)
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
        let source = parser.full_text().inner();
        let row_tail = parser
            .wikidot_li_body_end_by_head(opener_start)
            .and_then(|close| source[..close].rfind('\n'))
            .and_then(|newline| WikidotListRowTail::at_row(source, newline + 1))
            .filter(|tail| tail.item_start == opener_start);
        let body = parser.get_wikidot_li_body_segments(&BLOCK_LI, row_tail);
        if installed {
            parser.set_quote_body_cursor(previous_cursor);
        }
        parser.pop_wikidot_li_collect();
        let body = body?;
        let source_end = parser.current().span_start();
        let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_LI);
        let (mut segments, errors, _) = body.into();
        let row_tail_pair =
            if row_tail.is_some() && parser.current().token == Token::InputEnd {
                WikidotListRowTail::split_follower_paragraph(&mut segments)
            } else {
                None
            };
        if let Some((mut body, mut paragraph)) = row_tail_pair {
            let keep = body
                .iter()
                .rposition(|element| !matches!(element, Element::LineBreak))
                .map_or(0, |index| index + 1);
            body.truncate(keep);
            strip_newlines(&mut paragraph);
            body.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                paragraph,
                AttributeMap::new(),
            ))));
            let item = ListItem::Elements {
                elements: Box::new(body),
                attributes,
            };
            return success_elements_with_paragraph_safety(
                false,
                Element::Partial(PartialElement::ListItem(item)),
                errors,
            );
        }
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
                .wikidot_li_cross_pair_at(parser.current().span_start())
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
        let remainder = wikidot_footnote_bounded_remainder(
            &parser.full_text().inner()[source_end..],
            parser.in_footnote(),
        );
        let in_scored_list = wikidot_current_explicit_list_is_scored(parser);
        let trailing_blank_after_close =
            wikidot_li_has_trailing_blank_line_content(remainder, in_scored_list);
        let flat_pair_open = parser.wikidot_flat_pair_open_at(body_start);
        let doc_final_follower =
            crate::parsing::rule::impls::line_owner::wikidot_list_follower_kind(
                parser, body_start,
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
                    && (wikidot_current_explicit_list_is_upper(parser)
                        || wikidot_remainder_after_list_close(remainder)
                            .is_some_and(wikidot_after_list_close_is_footnote_end)));
        let need_chunk_doc_final = (!enclosing_block || doc_final_follower)
            || (!flat_pair_open && !parser.wikidot_li_collect_inside_item());
        let chunk_is_doc_final = need_chunk_doc_final
            && (wikidot_li_last_run_is_doc_final(remainder, in_scored_list)
                || (parser.in_footnote()
                    && wikidot_current_explicit_list_is_upper(parser)));
        let last_run_is_doc_final =
            (!enclosing_block || doc_final_follower) && chunk_is_doc_final;
        // A nested item's chunk ends at its own enclosing list close:
        // content the outer item carries afterwards does not flip the run
        // (probes muse-probe-plainrun-2-a/c and -27). A flat block spanning
        // the item still forces the paragraph (probe -2-b).
        let plain_run_is_doc_final = !flat_pair_open
            && (chunk_is_doc_final || parser.wikidot_li_collect_inside_item());
        let last_run_is_paragraph = (segments.len() > 1
            && !terminated_at_cross_close
            && !in_scored_list
            && !parser.in_footnote()
            && !parser.in_wikidot_span_body()
            && !parser.in_wikidot_scored_span_body()
            && !parser.in_wikidot_size_body()
            && !parser.in_wikidot_anchor_body()
            && !parser.in_wikidot_literal_alias_body()
            && !parser.in_wikidot_bibliography_body()
            && !parser.in_wikidot_advanced_table_cell_body()
            && !wikidot_in_alignment_body(parser)
            && !wikidot_current_explicit_list_is_upper(parser))
        .then(|| {
            wikidot_last_run_is_paragraph(
                remainder,
                parser.quote_body_required_depth().unwrap_or(0),
            )
        })
        .flatten();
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
                        parser,
                        body_start,
                    ),
                quoted_li_close_hoisted: parser
                    .peek_wikidot_quote_boundary_quoted_li_close(),
                leading_space_break,
                in_scored_list,
                last_run_is_paragraph,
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
                    || (!wikidot_current_explicit_list_is_upper(parser)
                        && trailing_blank_after_close)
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
                in_flow_container: parser.body_end_boundary_accepts("div")
                    || parser.body_end_boundary_accepts("note")
                    || parser.body_end_boundary_accepts("collapsible"),
                in_upper_list: wikidot_current_explicit_list_is_upper(parser),
                in_alignment: wikidot_in_alignment_body(parser)
                    || wikidot_crossed_alignment_context(
                        parser,
                        opener_start,
                        source_end,
                    ),
                followed_by_plain_item: wikidot_remainder_followed_by_plain_item(
                    remainder,
                ),
                trailing_blank_after_close,
                wrap_last_strict: parser.body_end_boundary_accepts("div")
                    || parser.wikidot_flat_pair_open_at(body_start)
                    || parser.body_end_boundary_accepts("note")
                    || parser.body_end_boundary_accepts("collapsible")
                    || parser.in_wikidot_advanced_table_cell_body()
                    || parser.in_wikidot_span_body()
                    || parser.in_wikidot_scored_span_body()
                    || parser.in_wikidot_size_body()
                    || (!wikidot_current_explicit_list_is_upper(parser)
                        && trailing_blank_after_close),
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
        restore_wikidot_li_underscore_break_before_heading(&mut elements, source);
        reconcile_wikidot_nested_scored_literal_li_close(
            &mut elements,
            !terminated_at_cross_close,
            source,
            wikidot_current_explicit_list_is_scored(parser),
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
            let element =
                Element::Partial(PartialElement::WikidotFoster(Box::new(elements)));
            return success_elements_with_paragraph_safety(false, element, errors);
        }
        if elements.iter().any(|element| {
            matches!(element, Element::Partial(PartialElement::ListItem(_)))
        }) {
            let (flattened_scored, _flattened_blank_before, flattened_blank_after) =
                parser
                    .shared
                    .store
                    .cursor
                    .borrow()
                    .wikidot_flattened_upper_meta
                    .replace((false, false, false));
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
                    result.extend((!current.is_empty() || first_attrs.is_some()).then(
                        || {
                            Element::Partial(PartialElement::ListItem(
                                ListItem::Elements {
                                    elements: Box::new(std::mem::take(&mut current)),
                                    attributes: first_attrs.take().unwrap_or_default(),
                                },
                            ))
                        },
                    ));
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
                push_li_residual_item(
                    &mut result,
                    current,
                    &mut first_attrs,
                    flattened_scored,
                    flattened_blank_after,
                );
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
                        elements: Box::new(first),
                        attributes: attributes.clone(),
                    }));
                let mut result = vec![element];
                for elems in output {
                    result.push(Element::Partial(PartialElement::ListItem(
                        ListItem::Elements {
                            elements: Box::new(elems),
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
        let full = parser.full_text().inner();
        let splice_from = splice_dissolved_formation_run(&mut elements, source);
        wrap_dissolved_formation_tail(
            &mut elements,
            source,
            full,
            body_start,
            splice_from,
        );
        // lihoist p23: a body folding to a single native run list whose only
        // items are depth-2+ marker lines is no formation in live — the
        // lines dissolve to a paragraph when a starred list pair formation
        // closes inside the body, and to bare text otherwise.
        if elements.len() == 1
            && let Some(Element::List { items, .. }) = elements.first()
            && let Some(inner) = deep_marker_run_items(items)
        {
            let deep_formation =
                crate::parsing::rule::impls::line_owner::starred_list_closer_in_source(
                    source,
                );
            elements = unwrap_deep_marker_run_list(inner, deep_formation);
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
                Some(*tail_items.clone())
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
                    elements: Box::new(elements),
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
        let partial_escape = if let [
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
        ] = &mut elements[..core_end]
            && plain_native(tail_items)
            && rest.iter().all(|element| {
                element.is_whitespace()
                    || matches!(
                        element,
                        Element::Partial(PartialElement::WikidotBlockClose(_))
                    )
            }) {
            super::super::wikidot_straddle_split_at_explicit_list_end(
                parser, tail_items, body_start, source_end,
            )
            .map(|split| {
                let escaped_items = tail_items[split..].to_vec();
                tail_items.truncate(split);
                escaped_items
            })
        } else {
            None
        };
        if let Some(escaped_items) = partial_escape {
            let element =
                Element::Partial(PartialElement::ListItem(ListItem::Elements {
                    elements: Box::new(elements),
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
                let Some(Element::List { items: target, .. }) = elements.last_mut()
                else {
                    unreachable!("closer target head is list");
                };
                target.push(ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![Element::Text(Cow::Owned(closer_text))]),
                });
            }
        }
        let list_item = ListItem::Elements {
            elements: Box::new(elements),
            attributes,
        };
        let element = if parser.accepts_partial() == AcceptsPartial::ListItem {
            Element::Partial(PartialElement::ListItem(list_item))
        } else {
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(vec![list_item]),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }
        };
        return success_elements_with_paragraph_safety(false, element, errors);
    }

    let body = parser.get_body_elements(&BLOCK_LI, false)?;
    let source_end = parser.current().span_start();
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
        elements: Box::new(elements),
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
pub(super) fn wikidot_li_body_has_inner_blank_line(source: &str) -> bool {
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

pub(super) fn normalize_wikidot_explist_id(attributes: &mut AttributeMap<'_>) {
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

pub(super) fn wikidot_li_break_saves_vanishing_item(elements: &[Element<'_>]) -> bool {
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

pub(super) fn wikidot_li_segment_is_blank(segment: &[Element]) -> bool {
    segment.iter().all(Element::is_whitespace)
}

pub(super) fn segment_is_inline_content(segment: &[Element]) -> bool {
    !segment.is_empty() && segment.iter().all(Element::paragraph_safe)
}

fn is_aligned_image(element: &Element) -> bool {
    matches!(element, Element::Image(image) if image.alignment.is_some())
}

fn contains_image(elements: &[Element]) -> bool {
    elements.iter().any(|element| {
        is_aligned_image(element)
            || ParagraphStack::wikidot_element_contains_unaligned_image(element)
    })
}

/// Appends one paragraph of an item body. A paragraph holding an unaligned
/// image stays bare, and an aligned image stands alone between the
/// paragraphs of the text around it.
fn push_item_paragraph<'t>(elements: &mut Vec<Element<'t>>, paragraph: Vec<Element<'t>>) {
    let mut run = Vec::new();
    let mut after_image = false;
    for element in paragraph {
        if is_aligned_image(&element) {
            run.pop_if(|last| *last == Element::LineBreak);
            trim_trailing_inline_spaces(&mut run);
            push_item_paragraph_run(elements, std::mem::take(&mut run));
            elements.push(element);
            after_image = true;
        } else if !(std::mem::take(&mut after_image) && element == Element::LineBreak) {
            run.push(element);
        }
    }
    push_item_paragraph_run(elements, run);
}

fn push_item_paragraph_run<'t>(
    elements: &mut Vec<Element<'t>>,
    mut run: Vec<Element<'t>>,
) {
    if elements.last().is_some_and(is_aligned_image) {
        trim_leading_inline_spaces(&mut run);
    }
    if contains_image(&run) || run.iter().all(|element| *element == Element::LineBreak) {
        elements.append(&mut run);
    } else {
        elements.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            run,
            AttributeMap::new(),
        ))));
    }
}

pub(super) fn segment_has_block_marker(segment: &[Element]) -> bool {
    segment
        .iter()
        .any(|element| matches!(element, Element::Text(text) if text.contains("[[")))
}

/// Whether an explicit `[[li]]` body segment opens with a literal inner
/// `[[li...]]` marker. In PHP `ExplicitListParser`, an inner `[[li]]` while
/// already inside an open item strips one trailing newline from the preceding
/// chunk and stays literal, turning a blank-line gap into `<br />\n` rather
/// than a new `<p>` paragraph.
pub(super) fn wikidot_source_has_blank_line(slice: &str) -> bool {
    let mut saw_nl = false;
    for line in slice.split('\n') {
        if saw_nl && line.trim_matches([' ', '\t', '\r']).is_empty() {
            return true;
        }
        saw_nl = true;
    }
    false
}

pub(super) fn wikidot_has_midline_prose_lead(source: &str, opener_start: usize) -> bool {
    if opener_start == 0 || opener_start > source.len() {
        return false;
    }
    if !matches!(source.as_bytes()[opener_start - 1], b' ' | b'\t') {
        return false;
    }
    wikidot_has_inline_prefix_on_line(source, opener_start)
}

pub(super) fn wikidot_has_inline_prefix_on_line(
    source: &str,
    opener_start: usize,
) -> bool {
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

pub(super) fn wikidot_list_opener_has_trailing_space(
    source: &str,
    opener_start: usize,
) -> bool {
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

pub(super) fn strip_wikidot_blank_breaks_in_literal_li_prefix(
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

pub(super) fn segment_starts_with_literal_li(segment: &[Element]) -> bool {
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

#[derive(Clone, Copy)]
pub(super) struct DocFinalSignals {
    pub(super) literal: bool,
    pub(super) plain: bool,
}

pub(super) fn deep_marker_head(element: &Element) -> bool {
    matches!(element, Element::Text(text) if text.starts_with("**") || text.starts_with("##"))
}

fn deep_marker_run_items<'t>(items: &[ListItem<'t>]) -> Option<Vec<Element<'t>>> {
    if items.is_empty() {
        return None;
    }
    let mut flattened = Vec::new();
    for item in items {
        let ListItem::Elements { elements, .. } = item else {
            return None;
        };
        if elements.is_empty()
            || !deep_marker_head(&elements[0])
            || !elements
                .iter()
                .all(|element| matches!(element, Element::Text(_) | Element::LineBreak))
        {
            return None;
        }
        flattened.extend(elements.iter().cloned());
    }
    Some(flattened)
}

pub(super) fn splice_dissolved_formation_run<'t>(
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
        splice_from.get_or_insert(elements.len() - 1);
        let Some(Element::List { items, .. }) = elements.pop() else {
            unreachable!();
        };
        for item in items.into_iter() {
            let ListItem::Elements {
                elements: inner, ..
            } = item
            else {
                unreachable!();
            };
            elements.extend(*inner);
        }
    }
}

pub(super) fn wrap_dissolved_formation_tail<'t>(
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
        unreachable!();
    }
    let follower_wraps = wikidot_anchor_follower_kind(full_source, body_start)
        .is_some_and(|follower| follower.wraps());
    if !follower_wraps {
        return;
    }
    let tail: Vec<Element<'t>> = elements.split_off(wrap_from);
    elements.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        tail,
        AttributeMap::new(),
    ))));
}

/// lihoist p23-early (LT46): splits one list whose items mix deep-marker
/// literal lines with other item lines into li-body segments: each deep
/// line becomes its own paragraph, the remaining items regroup into
/// native lists (run fuse/promote semantics, so single-list wrappers
/// dissolve). Returns None (keep the body as-is) for line interiors the
/// saved-page probes did not cover, e.g. text after a nested list or a
/// non-inline block inside a deep line's item.
pub(super) fn split_mixed_deep_marker_list<'t>(
    list: Element<'t>,
) -> Option<Vec<Element<'t>>> {
    let Element::List {
        ltype,
        items,
        attributes,
        ..
    } = list
    else {
        return None;
    };
    let mut segments: Vec<Element<'t>> = Vec::new();
    let mut group: Vec<ListItem<'t>> = Vec::new();
    let flush_group = |group: &mut Vec<ListItem<'t>>, segments: &mut Vec<Element<'t>>| {
        if !group.is_empty() {
            segments.push(Element::List {
                ltype,
                items: Box::new(std::mem::take(group)),
                attributes: attributes.clone(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            });
        }
    };
    for item in items.into_iter() {
        let elements = match item {
            ListItem::Elements {
                attributes,
                elements,
            } if attributes
                .get()
                .get("style")
                .is_some_and(|style| style == "list-style: none")
                && elements.first().is_some_and(deep_marker_head) =>
            {
                elements
            }
            item => {
                group.extend(crate::parsing::rule::impls::list::fuse_wikidot_run_item(
                    item,
                ));
                continue;
            }
        };
        let mut paragraph: Vec<Element<'t>> = Vec::new();
        let mut seen_nested_list = false;
        let mut valid = true;
        for element in elements.into_iter() {
            match element {
                Element::List {
                    items: inner_items, ..
                } => {
                    if !paragraph.is_empty() {
                        let mut para = std::mem::take(&mut paragraph);
                        while matches!(para.last(), Some(Element::LineBreak)) {
                            para.pop();
                        }
                        flush_group(&mut group, &mut segments);
                        segments.push(Element::Container(Box::new(Container::new(
                            ContainerType::Paragraph,
                            para,
                            AttributeMap::new(),
                        ))));
                    }
                    for inner in inner_items.into_iter() {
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
            flush_group(&mut group, &mut segments);
            segments.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                para,
                AttributeMap::new(),
            ))));
        }
    }
    flush_group(&mut group, &mut segments);
    (!segments.is_empty()).then_some(segments)
}

/// L85 scope-5: live keeps a single break after these formed blocks in
/// item bodies (li-div/align/code/coll/note-contained; li-tabview per
/// probes muse-probe-f8g3793-span-min2/table-min3/table-min4/span-min1 and
/// muse-probe-f8g3793-div-nested-tabview); every other paragraph-unsafe
/// element (tables, rules, lists) still drops it.
pub(super) fn tabview_break_stays_in_open_span(
    segment: &[Element<'_>],
    index: usize,
) -> bool {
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

pub(super) fn wikidot_li_frame_depth_delta(element: &Element) -> i32 {
    match element {
        Element::Partial(PartialElement::WikidotBlockOpen(_)) => 1,
        Element::Partial(PartialElement::WikidotBlockClose(_)) => -1,
        _ => 0,
    }
}

pub(super) fn wikidot_li_break_kept_before_block(element: &Element) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div
                | ContainerType::Note
                | ContainerType::Header(_)
                | ContainerType::Blockquote
        ),
        Element::Collapsible { .. } | Element::HorizontalRule => true,
        _ => false,
    }
}

pub(super) fn wikidot_li_break_kept_after_block(element: &Element) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div | ContainerType::Align(_) | ContainerType::Note
        ),
        Element::Collapsible { .. } | Element::Code { .. } | Element::TabView(_) => true,
        _ => false,
    }
}

pub(super) fn wikidot_li_trailing_break_dropped_after_block_blank(
    element: &Element,
) -> bool {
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

pub(super) fn wikidot_li_trailing_break_dropped_after_block_always(
    element: &Element,
) -> bool {
    matches!(
        element,
        Element::Math { .. } | Element::TableOfContents { .. }
    )
}

pub(super) fn wikidot_li_doc_final_block_follower_cut(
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
pub(super) fn wikidot_li_last_run_is_doc_final(
    remainder: &str,
    in_scored_list: bool,
) -> bool {
    let mut window = DOC_FINAL_WINDOW;
    loop {
        let end = remainder.floor_char_boundary(window);
        let whole = end == remainder.len();
        crate::work::record_work(end / 64 + 1);
        if !doc_final_verdict(&remainder[..end], in_scored_list, whole) {
            return false;
        }
        if whole {
            return true;
        }
        window = window.saturating_mul(4);
    }
}

const DOC_FINAL_WINDOW: usize = 1024;

/// Whether no content follows the first chunk separator in `prefix`. When
/// `whole` is false the source continues past `prefix`: `false` still holds
/// for the full source, and `true` only means that no content was seen yet.
fn doc_final_verdict(prefix: &str, in_scored_list: bool, whole: bool) -> bool {
    let cut = wikidot_li_doc_final_block_follower_cut(prefix, in_scored_list);
    let whole = whole || cut.is_some();
    let mut stream = prefix[..cut.unwrap_or(prefix.len())].to_ascii_lowercase();
    if !whole {
        stream.truncate(stream.rfind('\n').map_or(0, |newline| newline + 1));
    }
    for (open_pat, close_pat) in [
        ("[[div", "[[/div]]"),
        ("[[note", "[[/note]]"),
        ("[[code", "[[/code]]"),
        ("[[math", "[[/math]]"),
        ("[[collapsible", "[[/collapsible]]"),
    ] {
        remove_tagged_regions(&mut stream, open_pat, whole, |rest| {
            if !matches!(rest.as_bytes().first(), Some(b']' | b' ' | b'\t')) {
                return RegionEnd::Literal;
            }
            rest.find(close_pat).map_or(RegionEnd::Unclosed, |close| {
                RegionEnd::At(close + close_pat.len())
            })
        });
    }
    remove_tagged_regions(&mut stream, "[[li", whole, |rest| {
        if !matches!(rest.as_bytes().first(), Some(b']' | b' ' | b'\t')) {
            return RegionEnd::Literal;
        }
        let Some(tag_end) = rest.find("]]") else {
            return RegionEnd::Unclosed;
        };
        let after_tag = &rest[tag_end + 2..];
        let content = after_tag.find(|c| !matches!(c, ' ' | '\t' | '\n'));
        if content.is_none() && !whole {
            return RegionEnd::Unclosed;
        }
        let blank = &after_tag[..content.unwrap_or(after_tag.len())];
        RegionEnd::At(tag_end + 2 + blank.rfind('\n').map_or(0, |newline| newline + 1))
    });
    remove_tagged_regions(&mut stream, "[[/li", whole, |rest| {
        rest.find("]]").map_or(RegionEnd::Unclosed, |tag_end| {
            let end = tag_end + 2;
            RegionEnd::At(end + usize::from(rest.as_bytes().get(end) == Some(&b'\n')))
        })
    });
    let mut separators = doc_final_separators(&stream);
    let Some(first) = separators.next() else {
        return true;
    };
    let mut chunk_start = first.end;
    loop {
        let next = separators.find(|separator| separator.start >= chunk_start);
        let chunk_end = match &next {
            Some(separator) => separator.start,
            None if whole => stream.len(),
            None => return true,
        };
        if has_text_outside_tags(&stream[chunk_start..chunk_end]) {
            return false;
        }
        let Some(separator) = next else {
            return true;
        };
        chunk_start = separator.end;
    }
}

enum RegionEnd {
    At(usize),
    Literal,
    Unclosed,
}

/// Removes every region that starts at `open_pat`, rescanning the seam each
/// removal leaves. Scanning stops at the first opener that is not a tag. An
/// unclosed region ends the scan too, and also ends a `stream` that is only a
/// prefix, since its closer may come later.
fn remove_tagged_regions(
    stream: &mut String,
    open_pat: &str,
    whole: bool,
    region_end: impl Fn(&str) -> RegionEnd,
) {
    let mut kept = String::with_capacity(stream.len());
    let mut rest = std::mem::take(stream);
    let mut cursor = 0;
    while let Some(open_rel) = rest[cursor..].find(open_pat) {
        let open = cursor + open_rel;
        let after_name = open + open_pat.len();
        match region_end(&rest[after_name..]) {
            RegionEnd::Literal => break,
            RegionEnd::Unclosed => {
                if !whole {
                    rest.truncate(open);
                }
                break;
            }
            RegionEnd::At(end) => {
                kept.push_str(&rest[cursor..open]);
                let seam = (1..open_pat.len())
                    .rfind(|&length| kept.ends_with(&open_pat[..length]))
                    .unwrap_or(0);
                kept.truncate(kept.len() - seam);
                let end = after_name + end;
                cursor = rest.floor_char_boundary(end - seam);
                rest.replace_range(cursor..end, &open_pat[..seam]);
            }
        }
    }
    kept.push_str(&rest[cursor..]);
    *stream = kept;
}

fn doc_final_separators(stream: &str) -> impl Iterator<Item = std::ops::Range<usize>> {
    let bytes = stream.as_bytes();
    (0..bytes.len()).filter_map(move |start| match bytes[start] {
        b'[' if stream[start..].starts_with("[[/ul]]")
            || stream[start..].starts_with("[[/ol]]") =>
        {
            Some(start..start + 7)
        }
        b'\n'
            if stream[..start]
                .trim_end_matches([' ', '\t'])
                .ends_with('\n') =>
        {
            Some(start..start + 1)
        }
        _ => None,
    })
}

fn has_text_outside_tags(chunk: &str) -> bool {
    let mut content = chunk.to_owned();
    remove_tagged_regions(&mut content, "[[", true, |rest| {
        rest.find("]]")
            .map_or(RegionEnd::Unclosed, |tag_end| RegionEnd::At(tag_end + 2))
    });
    content.chars().any(|c| !c.is_whitespace())
}

pub(super) struct LiSegmentFlags {
    pub(super) in_bibliography_body: bool,
    pub(super) note_yielded_list_closer: bool,
    pub(super) terminated_at_cross_close: bool,
    pub(super) in_cell: bool,
    pub(super) enclosing_block: bool,
    pub(super) shadowed_div_region: bool,
    pub(super) suppress_trail: bool,
    pub(super) quoted_li_close_hoisted: bool,
    pub(super) leading_space_break: bool,
    pub(super) in_scored_list: bool,
    /// Known only for plain items outside inline and cell bodies.
    pub(super) last_run_is_paragraph: Option<bool>,
    pub(super) in_footnote: bool,
    pub(super) in_span: bool,
    pub(super) in_size: bool,
    pub(super) wrap_last_inline_segment: bool,
    pub(super) wrap_last_strict: bool,
    pub(super) in_flow_container: bool,
    pub(super) in_upper_list: bool,
    pub(super) in_alignment: bool,
    pub(super) followed_by_plain_item: bool,
    pub(super) trailing_blank_after_close: bool,
    pub(super) preserve_trailing_space_before_loose_line: bool,
    pub(super) has_preceding_content: bool,
}

pub(super) fn wikidot_list_has_preceding_content(
    source: &str,
    li_opener_start: usize,
) -> bool {
    let Some(before) = source.get(..li_opener_start) else {
        return false;
    };
    let list_pos = before.rmatch_indices("[[").map(|(at, _)| at).find(|at| {
        before.get(at + 2..at + 4).is_some_and(|name| {
            name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
        })
    });
    let Some(list_pos) = list_pos else {
        return false;
    };
    !before[..list_pos].trim().is_empty()
}

/// REFCORR196 (#454): when `[[/li]]` is immediately followed on the next line by
/// a literal loose text line (not a blank line, list structural tag, or stage-1
/// block opener), live Wikidot preserves a single trailing space from the item
/// body so the joined loose text stays space-separated.
pub(super) fn wikidot_li_followed_by_inline_loose_line(remainder: &str) -> bool {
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

pub(super) fn wikidot_li_source_has_leading_newline(source: &str) -> bool {
    source.starts_with('\n') || source.starts_with("\r\n")
}

pub(super) fn wikidot_has_blank_line_then_content(s: &str) -> bool {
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

pub(super) fn wikidot_in_alignment_body(parser: &Parser<'_, '_>) -> bool {
    parser.body_end_boundary_accepts("=")
        || parser.body_end_boundary_accepts("==")
        || parser.body_end_boundary_accepts("<")
        || parser.body_end_boundary_accepts(">")
}

pub(super) fn wikidot_crossed_alignment_context(
    parser: &Parser<'_, '_>,
    before_cut: usize,
    after_cut: usize,
) -> bool {
    let closes_after = parser
        .wikidot_last_alignment_closers()
        .map(|last| last.is_some_and(|at| at >= after_cut));
    if closes_after == [false; 4] {
        return false;
    }
    let [open_lt, open_gt, open_eq, open_justify] =
        parser.wikidot_alignment_state_at(before_cut);
    [open_lt, open_gt, open_eq, open_justify]
        .into_iter()
        .zip(closes_after)
        .any(|(open, closes)| open && closes)
}

fn wikidot_remainder_followed_by_plain_item(remainder: &str) -> bool {
    let trimmed = remainder.trim_start_matches([' ', '\t', '\r', '\n']);
    let lower = trimmed.to_ascii_lowercase();
    let lower = if lower.starts_with("[[/li")
        && let Some(close_end) = lower.find("]]")
    {
        lower[close_end + 2..].trim_start_matches([' ', '\t', '\r', '\n'])
    } else {
        &lower
    };
    let Some(rest) = lower.strip_prefix("[[li") else {
        return false;
    };
    let Some(head_end) = rest.find("]]") else {
        return false;
    };
    let body = &rest[head_end + 2..];
    let Some(close) = body.find("[[/li") else {
        return false;
    };
    let body = &body[..close];
    !body.contains("\n\n") && !body.contains("\r\n\r\n")
}

pub(super) fn wikidot_after_close_has_inline_prose(after: &str) -> bool {
    let mut rest = after;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t', '\r']);
        if let Some(after_nl) = trimmed.strip_prefix('\n') {
            rest = after_nl;
            continue;
        }
        if trimmed.is_empty() {
            return false;
        }
        let line = trimmed.split('\n').next().unwrap_or(trimmed);
        let line = line.trim_end_matches([' ', '\t', '\r']);
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("[[/") {
            return false;
        }
        if lower.starts_with("[[") || lower.starts_with('<') {
            return false;
        }
        if lower.starts_with('>')
            || lower.starts_with("----")
            || lower.starts_with("====")
            || lower.starts_with("~~~~")
            || lower.starts_with("||")
            || lower.starts_with("* ")
            || lower.starts_with("# ")
            || lower.starts_with(": ")
        {
            return false;
        }
        let pluses = line.bytes().take_while(|&b| b == b'+').count();
        if (1..=6).contains(&pluses)
            && line
                .as_bytes()
                .get(pluses)
                .is_some_and(|&b| b == b' ' || b == b'\t')
        {
            return false;
        }
        if lower.starts_with("[!--") {
            if let Some(end_rel) = lower.find("--]") {
                rest = &trimmed[end_rel + 3..];
                continue;
            }
            return false;
        }
        return true;
    }
}

pub(super) fn wikidot_truncate_at_footnote_close(text: &str, start: usize) -> &str {
    let tail = text.get(start..).unwrap_or_default();
    let lower = tail.to_ascii_lowercase();
    match lower.find("[[/footnote]]") {
        Some(idx) => &text[..start + idx + "[[/footnote]]".len()],
        None => text,
    }
}

pub(super) fn wikidot_footnote_bounded_remainder(
    remainder: &str,
    in_footnote: bool,
) -> &str {
    if !in_footnote {
        return remainder;
    }
    wikidot_truncate_at_footnote_close(remainder, 0)
}

pub(super) fn wikidot_li_has_trailing_blank_line_content(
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
        if wikidot_has_blank_line_then_content(after_close) {
            if let Some((_, content_start)) =
                wikidot_first_blank_line_content(after_close)
            {
                return wikidot_content_after_blank_wraps(
                    &after_close[content_start..],
                    in_scored_list,
                    false,
                );
            }
            return true;
        }
        if !in_scored_list && wikidot_close_follower_line_wraps(after_close) {
            return true;
        }
    }
    wikidot_trailing_blank_scan_across_list_tags(remainder, in_scored_list)
}

/// Whether the first content line directly after a list close (no blank
/// line in between) still makes an unscored item's trailing segment
/// loose: live wraps the segment when another block run follows the
/// list (a native list item, a definition list line, a table row, a
/// math block, or plain prose), while a horizontal rule, an explicit
/// list tag, or the footnote close leaves the segment fused
/// (refcorr360 cu07, cu09, cu15, cu17).
pub(super) fn wikidot_close_follower_line_wraps(after_close: &str) -> bool {
    let rest = after_close.trim_start_matches([' ', '\t']);
    let rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let line = rest[..line_end].trim_matches([' ', '\t', '\r']);
    if line.is_empty() {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    if lower
        .get(..13)
        .is_some_and(|p| p.eq_ignore_ascii_case("[[/footnote]]"))
        || lower.starts_with("[[footnoteblock")
    {
        return false;
    }
    if line.len() >= 4 && line.bytes().all(|byte| byte == b'-') {
        return false;
    }
    if lower.starts_with("[[") {
        return lower.starts_with("[[math]]") || lower.starts_with("[[math ");
    }
    if line.starts_with("* ")
        || line.starts_with("# ")
        || line.starts_with(": ")
        || line.starts_with("||")
    {
        return true;
    }
    !line.starts_with('>') && !line.starts_with('+')
}

pub(super) fn wikidot_first_blank_line_content(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while let Some(newline) = s[i..].find('\n') {
        let end = i + newline + 1;
        if newline > 0 && bytes[end - 2] == b'\r' {
            i = end - 2;
        } else {
            i = end - 1;
        }
        let nl_len = end - i;
        let mut j = i + nl_len;
        let mut blank = false;
        loop {
            while matches!(bytes.get(j), Some(b' ' | b'\t')) {
                j += 1;
            }
            if bytes.get(j) == Some(&b'\n') {
                blank = true;
                j += 1;
            } else if bytes.get(j) == Some(&b'\r') && bytes.get(j + 1) == Some(&b'\n') {
                blank = true;
                j += 2;
            } else {
                break;
            }
        }
        if blank && j < bytes.len() && !matches!(bytes[j], b' ' | b'\t' | b'\r' | b'\n') {
            return Some((i, j));
        }
        i += nl_len;
    }
    None
}

pub(super) fn wikidot_trailing_blank_scan_across_list_tags(
    remainder: &str,
    in_scored_list: bool,
) -> bool {
    let bytes = remainder.as_bytes();
    let mut i = 0;
    while matches!(bytes.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    if remainder[i..].starts_with("\r\n") {
        i += 2;
    } else if bytes.get(i) == Some(&b'\n') {
        i += 1;
    }
    let tag = &remainder[i..];
    let closer_prefix = tag.get(..7).is_some_and(|prefix| {
        prefix.eq_ignore_ascii_case("[[/ul]]")
            || prefix.eq_ignore_ascii_case("[[/ol]]")
            || prefix.eq_ignore_ascii_case("[[/li]]")
    });
    let li_open = tag
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[li"))
        && tag
            .as_bytes()
            .get(4)
            .is_none_or(|&b| b != b'_' && !b.is_ascii_alphanumeric());
    let list_open = ["[[ul", "[[ol"].iter().any(|name| {
        tag.get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name))
            && {
                let mut j = 4;
                if tag.as_bytes().get(j) == Some(&b'_') {
                    j += 1;
                }
                matches!(tag.as_bytes().get(j), Some(b' ' | b'\t' | b']'))
            }
    });
    if !closer_prefix && !li_open && !list_open {
        return false;
    }
    let Some((blank_start, content_start)) = wikidot_first_blank_line_content(remainder)
    else {
        return false;
    };
    let before_blank = remainder[..blank_start].to_ascii_lowercase();
    // A block-level follower between the final list close and the blank
    // line ends the run the item's trailing segment could join, so live
    // fuses the segment instead of wrapping it (refcorr361 cv06/cv10
    // div, cw08/cu21 heading, cw09/cw21 note, cu19/cu20 quote, cu23
    // rule). Only the region after the last list close is inspected:
    // blocks inside sibling items (refcorr284 case 05's table) and the
    // list tags themselves stay transparent.
    let last_close = ["[[/ul]]", "[[/ol]]"]
        .iter()
        .filter_map(|close| before_blank.rfind(close))
        .max();
    if let Some(close_idx) = last_close {
        let region = &remainder[close_idx + 7..blank_start];
        if region.lines().any(wikidot_line_is_block_follower) {
            return false;
        }
    }
    if before_blank.contains("[[/ul]]") || before_blank.contains("[[/ol]]") {
        return wikidot_content_after_blank_wraps(
            &remainder[content_start..],
            in_scored_list,
            true,
        );
    }
    true
}

pub(super) fn wikidot_content_after_blank_wraps(
    content: &str,
    in_scored_list: bool,
    footnoteblock_veto: bool,
) -> bool {
    let mut rest = content;
    loop {
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let line = &rest[..line_end];
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if trimmed
            .get(..13)
            .is_some_and(|p| p.eq_ignore_ascii_case("[[/footnote]]"))
            || (footnoteblock_veto
                && trimmed
                    .get(..15)
                    .is_some_and(|p| p.eq_ignore_ascii_case("[[footnoteblock")))
        {
            return false;
        }
        if !in_scored_list && trimmed.starts_with("||") {
            return false;
        }
        let Some(open_rel) = wikidot_list_opener_offset(&line.to_ascii_lowercase())
        else {
            return true;
        };
        match wikidot_skip_explicit_list(rest, open_rel) {
            Some(end) => {
                let tail = &rest[end..];
                match wikidot_first_blank_line_content(tail) {
                    Some((_, content_start)) => {
                        rest = &tail[content_start..];
                    }
                    None => return false,
                }
            }
            None => return true,
        }
    }
}

pub(super) fn wikidot_list_opener_offset(lower_line: &str) -> Option<usize> {
    ["[[ul", "[[ol"]
        .iter()
        .filter_map(|name| {
            lower_line.find(name).filter(|&idx| {
                let mut j = idx + 4;
                if lower_line.as_bytes().get(j) == Some(&b'_') {
                    j += 1;
                }
                matches!(lower_line.as_bytes().get(j), Some(b' ' | b'\t' | b']'))
            })
        })
        .min()
}

pub(super) fn wikidot_skip_explicit_list(s: &str, open_idx: usize) -> Option<usize> {
    let body_start = open_idx + 4;
    s[body_start..]
        .match_indices("[[/")
        .map(|(at, _)| body_start + at + 3)
        .find(|&name| {
            s.get(name..name + 4).is_some_and(|closer| {
                closer.eq_ignore_ascii_case("ul]]") || closer.eq_ignore_ascii_case("ol]]")
            })
        })
        .map(|name| name + 4)
}

/// One source line that opens a block-level construct at page level:
/// a quote line, a heading line, a horizontal rule, or a stage-1 block
/// opener tag. Used to detect that a closed list is followed by a block
/// before any blank line, which ends the trailing segment's run.
fn wikidot_line_is_block_follower(line: &str) -> bool {
    let stripped = line
        .trim_start_matches([' ', '\t'])
        .trim_end_matches([' ', '\t', '\r']);
    if stripped.starts_with('>') {
        return true;
    }
    let pluses = stripped.bytes().take_while(|byte| *byte == b'+').count();
    if (1..=6).contains(&pluses) && stripped[pluses..].starts_with([' ', '\t']) {
        return true;
    }
    if stripped.len() >= 4 && stripped.bytes().all(|byte| byte == b'-') {
        return true;
    }
    if let Some(rest) = stripped.strip_prefix("[[") {
        let name_end = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        return matches!(
            name.as_str(),
            "bibliography"
                | "blockquote"
                | "code"
                | "collapsible"
                | "div"
                | "footnoteblock"
                | "html"
                | "math"
                | "note"
                | "table"
                | "tabview"
                | "toc"
        );
    }
    false
}

pub(super) fn wikidot_li_source_has_leading_space_break(source: &str) -> bool {
    let trimmed = source.trim_start_matches([' ', '\t']);
    trimmed.len() < source.len()
        && (trimmed.starts_with('\n') || trimmed.starts_with("\r\n"))
}

pub(super) fn wikidot_li_ends_with_line_anchored_literal_pipe_row(
    elements: &[Element<'_>],
) -> bool {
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

pub(super) fn assemble_wikidot_li_segments<'t>(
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
    let has_marker = body_before_close.contains("[[");
    let has_literal_marker = body_before_close.split("[[").skip(1).any(|tag| {
        !tag.trim_start_matches(['=', '<', '>', 'f', 'F'])
            .get(..5)
            .is_some_and(|name| name.eq_ignore_ascii_case("image"))
    });
    let trailing_blank_before_close =
        body_before_close.ends_with("\n\n") || body_before_close.ends_with("\r\n\r\n");
    let collapse_root_last_inline = if flags.in_upper_list
        || has_literal_marker
        || flags.in_alignment
    {
        !flags.wrap_last_inline_segment
            && doc_final.literal
            && (body_before_close.ends_with('\n')
                || first_has_inline_formatting
                || flags.in_footnote
                || flags.has_preceding_content)
    } else {
        !flags.in_span
            && !flags.in_size
            && !flags.in_cell
            && !trailing_blank_before_close
            && !flags.trailing_blank_after_close
            && (doc_final.literal
                || (flags.followed_by_plain_item && !flags.in_scored_list && !has_marker))
            && (flags.in_scored_list || !flags.in_flow_container)
    };
    let last_plain_run_is_paragraph = matches!(
        kept.as_slice(),
        [.., penultimate, last]
            if segment_is_inline_content(last)
                && segment_is_inline_content(penultimate)
                && (!collapse_root_last_inline || segment_has_block_marker(last))
    );
    let last_run_after_note_is_paragraph = matches!(
        kept.as_slice(),
        [.., penultimate, last]
            if segment_is_inline_content(last)
                && penultimate
                    .iter()
                    .rev()
                    .find(|element| {
                        !matches!(
                            element,
                            Element::LineBreak | Element::LineBreaks(_)
                        )
                    })
                    .is_some_and(|element| {
                        matches!(
                            element,
                            Element::Container(container)
                                if container.ctype() == ContainerType::Note
                        )
                    })
    );
    // Wikidot drops the newline after a nested list closer, so the text after
    // it does not start a run of its own.
    let last_run_is_paragraph = flags.last_run_is_paragraph.filter(|_| {
        !kept.iter().any(|segment| segment_has_block_marker(segment))
            && kept.last().is_some_and(|segment| {
                crate::parsing::inline_format::segment_partials_balanced(segment)
            })
            && !matches!(
                kept.iter().rev().nth(1).and_then(|segment| {
                    segment
                        .iter()
                        .rfind(|element| **element != Element::LineBreak)
                }),
                Some(Element::List {
                    wikidot_explicit_block: true,
                    ..
                })
            )
    });
    let mut elements: Vec<Element<'t>> = Vec::new();
    let kept_last = kept.len().saturating_sub(1);
    for (index, mut segment) in kept.into_iter().enumerate() {
        // Live wraps every blank-separated inline segment after the first in a
        // paragraph in the document-final chunk too.
        let middle_inline =
            index > 0 && index < kept_last && segment_is_inline_content(&segment);
        let closing_paragraph = index == kept_last
            && match last_run_is_paragraph {
                Some(is_paragraph) => {
                    index > 0
                        && segment_is_inline_content(&segment)
                        && (is_paragraph || had_trailing_empty)
                }
                None => {
                    last_plain_run_is_paragraph
                        || trailing_blank_post_list_run
                        || last_run_after_note_is_paragraph
                }
            };
        let paragraph = middle_inline || closing_paragraph;
        let split_at_images = paragraph && contains_image(&segment);
        let wrapped = paragraph && !split_at_images;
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
            let previous_is_paragraph = elements
                .iter()
                .rev()
                .find(|element| {
                    !matches!(element, Element::LineBreak | Element::LineBreaks(_))
                })
                .is_some_and(|element| {
                    matches!(
                        element,
                        Element::Container(container)
                            if container.ctype() == ContainerType::Paragraph
                    )
                });
            if flags.in_size
                && !flags.in_span
                && !previous_is_paragraph
                && !matches!(
                    elements.as_slice(),
                    [.., Element::LineBreak, Element::LineBreak]
                )
            {
                elements.push(Element::LineBreak);
                elements.push(Element::LineBreak);
            }
            elements.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                segment,
                AttributeMap::new(),
            ))));
        } else if split_at_images {
            push_item_paragraph(&mut elements, segment);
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

fn wikidot_item_subtree_has_footnote(elements: &[Element<'_>]) -> bool {
    fn visit(element: &Element<'_>) -> bool {
        matches!(element, Element::Footnote(_)) || {
            let mut found = false;
            crate::parsing::inline_scope::visit_children(element, &mut |children| {
                found = found || children.iter().any(visit);
            });
            found
        }
    }
    elements.iter().any(visit)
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
pub(super) fn wrap_post_heading_segments<'t>(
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
            out.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                breaks,
                AttributeMap::new(),
            ))));
        } else if wrap {
            push_item_paragraph(out, std::mem::take(chunk));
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

fn wrap_rule_tails(elements: &mut Vec<Element<'_>>) {
    let mut output = Vec::with_capacity(elements.len());
    let mut run = Vec::new();
    let mut after_rule = false;
    for element in std::mem::take(elements) {
        if after_rule && element.paragraph_safe() {
            run.push(element);
            continue;
        }
        if matches!(element, Element::HorizontalRule) {
            push_rule_tail(&mut output, &mut run);
            after_rule = true;
        } else {
            output.append(&mut run);
            after_rule = false;
        }
        output.push(element);
    }
    push_rule_tail(&mut output, &mut run);
    *elements = output;
}

fn push_rule_tail<'t>(output: &mut Vec<Element<'t>>, run: &mut Vec<Element<'t>>) {
    if run.iter().any(|element| !element.is_whitespace()) {
        output.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            std::mem::take(run),
            AttributeMap::new(),
        ))));
    } else {
        output.append(run);
    }
}

pub(super) fn trim_wikidot_block_gaps(elements: &mut Vec<Element<'_>>) {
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
        if parser.current().token == Token::LeftBlockEnd {
            break;
        }
        if parser.current().token != Token::LeftBlock {
            break;
        }
        let head_pos = parser.current().span_start();
        let mut probe = parser.clone();
        let Ok(crate::parsing::rule::impls::block::BlockHeadName {
            name, in_head, ..
        }) = probe.get_block_name(false)
        else {
            break;
        };
        let name = name.strip_suffix('_').unwrap_or(&name);
        if !name.eq_ignore_ascii_case("li") {
            break;
        }
        parser.update(&probe);
        let arguments = parser.get_head_map_wikidot(&BLOCK_LI, in_head)?;
        let mut attributes = arguments.to_attribute_map(parser.settings());
        if parser.settings().layout.legacy() {
            crate::parsing::rule::impls::block::arguments::retain_wikidot_html_attributes(
                &mut attributes,
            );
        }
        let body_start = parser.current().span_start();
        parser.push_wikidot_li_collect(Some(head_pos));
        let body = parser.get_wikidot_li_body_segments(&BLOCK_LI, None);
        parser.pop_wikidot_li_collect();
        let body = body?;
        let source_end = parser.current().span_start();
        let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_LI);
        let (segments, segment_errors, _) = body.into();
        errors.extend(segment_errors);
        let source = &parser.full_text().inner()[body_start..source_end];
        let consumed = parser.wikidot_consumed_li_close();
        let terminated_at_cross_close = (parser.current().token == Token::LeftBlockEnd
            && parser
                .wikidot_li_cross_pair_at(parser.current().span_start())
                .is_some_and(|(_, crossed)| crossed))
            || consumed.is_some();
        let enclosing_block = parser.wikidot_flat_pair_open_at(body_start);
        let shadowed_div_region =
            parser.take_wikidot_li_shadowed_div_region_at(body_start, source_end);
        // BRIEF-TB74 (ledger item 74(e)): see the explicit-item call site.
        let remainder = wikidot_footnote_bounded_remainder(
            &parser.full_text().inner()[source_end..],
            parser.in_footnote(),
        );
        let in_scored_list = wikidot_current_explicit_list_is_scored(parser);
        let trailing_blank_after_close =
            wikidot_li_has_trailing_blank_line_content(remainder, in_scored_list);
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
                        parser,
                        body_start,
                    ),
                quoted_li_close_hoisted: parser
                    .peek_wikidot_quote_boundary_quoted_li_close(),
                leading_space_break: false,
                in_scored_list,
                last_run_is_paragraph: None,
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
                    || wikidot_li_trailing_blank_wraps(
                        in_scored_list,
                        parser.in_wikidot_span_body(),
                        remainder,
                    ),
                in_flow_container: parser.body_end_boundary_accepts("div")
                    || parser.body_end_boundary_accepts("note")
                    || parser.body_end_boundary_accepts("collapsible"),
                in_upper_list: wikidot_current_explicit_list_is_upper(parser),
                in_alignment: wikidot_in_alignment_body(parser)
                    || wikidot_crossed_alignment_context(
                        parser,
                        head_pos,
                        source_end,
                    ),
                followed_by_plain_item: wikidot_remainder_followed_by_plain_item(
                    remainder,
                ),
                trailing_blank_after_close,
                wrap_last_strict: parser.body_end_boundary_accepts("div")
                    || parser.wikidot_flat_pair_open_at(body_start)
                    || parser.body_end_boundary_accepts("note")
                    || parser.body_end_boundary_accepts("collapsible")
                    || parser.in_wikidot_advanced_table_cell_body()
                    || parser.in_wikidot_span_body()
                    || parser.in_wikidot_size_body()
                    || trailing_blank_after_close,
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
            prepend_wikidot_swallowed_block_break(&mut elements);
        }
        if consumed.is_some() {
            parser.clear_wikidot_consumed_li_close();
        }
        trim_wikidot_li_tail_and_fused_close(
            &mut elements,
            parser.wikidot_li_closed_at_shallower_quote_line(),
            fused_close,
        );
        items.push(ListItem::Elements {
            elements: Box::new(elements),
            attributes,
        });
    }
    if items.is_empty() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let element = Element::List {
        ltype: ListType::Bullet,
        items: Box::new(items),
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
pub(super) fn multi_formation_escape<'t>(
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
    split_formation_tail(items, hoists - 1)
}

#[test]
fn formation_split_requires_a_leading_elements_item() {
    let mut items = vec![ListItem::SubList {
        element: Box::new(Element::LineBreak),
    }];
    assert!(split_formation_tail(&mut items, 0).is_none());
    assert_eq!(items.len(), 1);
}

fn split_formation_tail<'t>(
    items: &mut Vec<ListItem<'t>>,
    remaining: usize,
) -> Option<Vec<Element<'t>>> {
    let only_item = items.len() == 1;
    let Some(ListItem::Elements { elements, .. }) = items.first_mut() else {
        return None;
    };
    let first_list = elements.iter().position(|element| {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: false,
                ..
            }
        )
    })?;
    let split = first_list + 1;
    if only_item && elements.len() == split {
        return None;
    }
    let rest_elements = elements.split_off(split);
    let rest_items = items.split_off(1);
    Some(multi_formation_escaped_tail(
        rest_elements,
        rest_items,
        remaining,
    ))
}

/// BRIEF-MF65b: regroups the escaped tail into renderable elements.
/// Nested flipped formation lists render as numbered lists unless a plain
/// text-like element has already appeared in the tail (then the bullet run
/// wins, matching live) or every numbered hoist is consumed. Items fused
/// into the would-be outer list regroup into one escaped list per hoist.
pub(super) fn multi_formation_escaped_tail<'t>(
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
            items: Box::new(std::mem::take(pending)),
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

#[allow(clippy::too_many_arguments)]
fn finish_empty_explicit_list<'r, 't>(
    b5_escaped: Option<Vec<Element<'t>>>,
    parser: &mut ParserWrap<'_, 'r, 't>,
    ctx: &ExplicitListContext<'_>,
    attributes: &AttributeMap<'t>,
    list_end: usize,
    fused_close: bool,
    closer_has_same_line_residual: bool,
    errors: Vec<ParseError>,
) -> ParseResult<'r, 't, Elements<'t>> {
    match b5_escaped {
        Some(escaped) => Ok(b5_escaped_parse_success(escaped, errors)),
        None => build_empty_explicit_list_result(
            parser,
            ctx,
            attributes,
            list_end,
            fused_close,
            closer_has_same_line_residual,
            errors,
            true,
        ),
    }
}

fn b5_escaped_parse_success<'r, 't>(
    escaped: Vec<Element<'t>>,
    errors: Vec<ParseError>,
) -> crate::parsing::ParseSuccess<'r, 't, Elements<'t>> {
    let count = escaped.len();
    let mut success = crate::parsing::ParseSuccess::new(escaped.into(), errors, false);
    success.paragraph_split = Some(vec![(count, false, ParagraphSplitKind::Paragraph)]);
    success
}

fn push_li_residual_item<'t>(
    result: &mut Vec<Element<'t>>,
    mut current: Vec<Element<'t>>,
    first_attrs: &mut Option<AttributeMap<'t>>,
    flattened_scored: bool,
    flattened_blank_after: bool,
) {
    if let Some(Element::Partial(PartialElement::ListItem(ListItem::Elements {
        elements: last_item_elements,
        ..
    }))) = result.last_mut()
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
                elements: Box::new(current),
                attributes: first_attrs.take().unwrap_or_default(),
            },
        )));
    }
}

fn prepend_wikidot_swallowed_block_break(elements: &mut Vec<Element<'_>>) {
    if elements.is_empty() {
        elements.push(Element::LineBreak);
    } else {
        elements.insert(0, Element::LineBreak);
    }
}

fn trim_wikidot_li_tail_and_fused_close(
    elements: &mut Vec<Element<'_>>,
    closed_at_shallower_quote_line: bool,
    fused_close: bool,
) {
    if closed_at_shallower_quote_line
        && matches!(elements.last(), Some(Element::LineBreak))
    {
        elements.pop();
    }
    if fused_close {
        elements.push(text!("]"));
    }
}

fn flatten_cross_li_eject_items<'t>(items: Vec<ListItem<'t>>) -> Vec<Element<'t>> {
    let mut eject_vec = Vec::new();
    for item in items {
        match item {
            ListItem::Elements { elements, .. } => {
                eject_vec.extend(*elements);
            }
            ListItem::SubList { element } => {
                eject_vec.push(*element);
            }
        }
    }
    eject_vec
}

fn wikidot_li_trailing_blank_wraps(
    in_scored_list: bool,
    in_span_body: bool,
    remainder: &str,
) -> bool {
    wikidot_li_has_trailing_blank_line_content(remainder, in_scored_list)
        || (in_scored_list
            && !in_span_body
            && wikidot_scored_li_has_trailing_space_blank_after_list_close(remainder))
}

fn trim_literal_prefix_whitespace(elements: &mut Vec<Element<'_>>) {
    while elements.first().is_some_and(Element::is_whitespace) {
        elements.remove(0);
    }
    while elements.last().is_some_and(Element::is_whitespace) {
        elements.pop();
    }
}

fn element_is_safe_or_break(el: &Element<'_>) -> bool {
    el.paragraph_safe() || matches!(el, Element::LineBreak | Element::LineBreaks(_))
}

fn unwrap_deep_marker_run_list<'t>(
    inner: Vec<Element<'t>>,
    deep_formation: bool,
) -> Vec<Element<'t>> {
    if deep_formation {
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            inner,
            AttributeMap::new(),
        )))]
    } else {
        inner
    }
}

#[cfg(test)]
mod crossed_pipe_follower_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::parser::Parser;
    use crate::parsing::parser_wrap::ParserWrap;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::AcceptsPartial;

    #[test]
    fn doc_final_verdict_sees_content_after_the_first_separator() {
        for (source, expected) in [
            ("", true),
            ("x", true),
            ("[[/ul]]\n", true),
            ("x\n\n", true),
            ("[[/ul]]\nx", false),
            ("x\n \ny", false),
            ("[[/ul]]\n[[span]]\n", true),
            ("[[/ul]]\n[[div]]\nx\n[[/div]]", true),
            ("[[/ul]]\n[[div]]\nx", false),
            ("[[/ul]]\n[[divx]]x[[/div]]", false),
            ("[[/ul]]\n[[d[[div]]x[[/div]]iv]]y[[/div]]", true),
            ("[[/ol]][[l[[li 日]]i]]", true),
            ("[[li]]\n\n[[/li]]\nx[[/ul]]", true),
            ("[[/ul]]\n> x", true),
        ] {
            assert_eq!(
                doc_final_verdict(source, false, true),
                expected,
                "{source:?}"
            );
        }
    }

    #[test]
    fn doc_final_verdict_on_a_prefix_never_contradicts_the_whole() {
        let fragments = [
            "x", "\n", "日", "[[d", "iv]]", "[[div]]", "[[/div]]", "[[li]]", "[[/li]]",
            "[[/ul]]", "[[l", "i]]", "\n> q\n",
        ];
        let mut sources = vec![String::new()];
        for _ in 0..4 {
            sources = sources
                .iter()
                .flat_map(|source| {
                    fragments.map(|fragment| format!("{source}{fragment}"))
                })
                .collect();
        }
        for source in &sources {
            let whole = doc_final_verdict(source, false, true);
            for (end, _) in source.char_indices() {
                assert!(
                    !whole || doc_final_verdict(&source[..end], false, false),
                    "{source:?} at {end}",
                );
            }
        }
        for tail in ["\n\ny", "[[/ul]]\n\n", "[[/div]]\n\ny", "\n[[/li]]\n"] {
            let source = format!("[[div]]{}{tail}", "z\n".repeat(DOC_FINAL_WINDOW));
            assert_eq!(
                wikidot_li_last_run_is_doc_final(&source, false),
                doc_final_verdict(&source, false, true),
                "{tail:?}",
            );
        }
    }

    const ROUND20: &str = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n|| a [[ul]] b ||\n* || c ||\n* d [[/ul]]\n";

    fn settings() -> WikitextSettings {
        WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
    }

    #[test]
    fn crossed_pipe_follower_keeps_footnote_registries() {
        let page_info = PageInfo::dummy();
        let settings = settings();
        // The spliced native list is parsed by a candidate parser; its
        // footnote must register in the main registry with the next index,
        // between the footnotes before and after the crossed tail.
        let mut source = "before[[footnote]]n1[[/footnote]]\n[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n|| a [[ul]] b ||\n* || c[[footnote]]n2[[/footnote]] ||\n* d [[/ul]]\nafter[[footnote]]n3[[/footnote]]".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(tree.footnotes.len(), 3, "{source}");
        #[cfg(feature = "html")]
        {
            use crate::render::{Render, html::HtmlRender};
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            for id in ["footnote-1", "footnote-2", "footnote-3"] {
                assert!(html.contains(id), "{id}: {html}");
            }
            assert!(!html.contains("footnote-4"), "{html}");
            assert_eq!(html.matches("id=\"footnoteref-2\"").count(), 1, "{html}");
        }
    }

    fn base_li_flags() -> LiSegmentFlags {
        LiSegmentFlags {
            in_bibliography_body: false,
            note_yielded_list_closer: false,
            terminated_at_cross_close: false,
            in_cell: false,
            enclosing_block: false,
            shadowed_div_region: false,
            suppress_trail: false,
            quoted_li_close_hoisted: false,
            leading_space_break: false,
            in_scored_list: false,
            last_run_is_paragraph: None,
            in_footnote: false,
            in_span: false,
            in_size: false,
            wrap_last_inline_segment: false,
            wrap_last_strict: false,
            in_flow_container: false,
            in_upper_list: false,
            in_alignment: false,
            followed_by_plain_item: false,
            trailing_blank_after_close: false,
            preserve_trailing_space_before_loose_line: false,
            has_preceding_content: false,
        }
    }

    fn deep_none_item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert("style", cow!("list-style: none"));
        ListItem::Elements {
            elements: Box::new(elements),
            attributes,
        }
    }

    #[test]
    fn tabview_break_span_depth_shapes() {
        let open = Element::Partial(PartialElement::InlineSpanOpen(
            AttributeMap::new(),
            Box::new(Cow::Borrowed("[[span]]")),
            false,
        ));
        let close = Element::Partial(PartialElement::InlineSpanClose(Box::new(
            Cow::Borrowed("[[/span]]"),
        )));
        let segment = vec![
            open.clone(),
            close,
            open,
            Element::TabView(Vec::new()),
            text!("x"),
        ];
        assert!(tabview_break_stays_in_open_span(&segment, 4));
        let no_tab = vec![text!("x"), Element::TabView(Vec::new())];
        assert!(!tabview_break_stays_in_open_span(&no_tab, 1));
    }

    #[test]
    fn dissolved_formation_splice_and_list_helpers() {
        let body_source = "* [[ul]]\n* [[li]]";
        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        assert_eq!(
            splice_dissolved_formation_run(&mut elements, body_source),
            None
        );

        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("x")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        assert_eq!(
            splice_dissolved_formation_run(&mut elements, body_source),
            Some(0)
        );
        assert_eq!(elements, vec![text!("x")]);

        let nested_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("child")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let deep = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![deep_none_item(vec![
                text!("**deep**"),
                Element::LineBreak,
                nested_list,
            ])]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let split = split_mixed_deep_marker_list(deep).unwrap();
        assert_eq!(split.len(), 2);

        let deep_tail = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![deep_none_item(vec![
                text!("**deep**"),
                Element::LineBreak,
            ])]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let split_tail = split_mixed_deep_marker_list(deep_tail).unwrap();
        assert_eq!(split_tail.len(), 1);
    }

    #[test]
    fn li_form_and_dissolve_helpers() {
        assert!(!wikidot_li_body_ends_with_dissolved_bare_div("  \n"));
        let frame =
            Element::WikidotBlockFrame(Box::new(crate::tree::WikidotBlockFrameElement {
                attributes: AttributeMap::new(),
                children: Vec::new(),
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            }));
        assert!(wikidot_li_element_has_formed_flat_container(&frame));
        assert!(!wikidot_li_element_has_formed_flat_container(&text!("x")));

        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::LineBreak),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        let unwrapped =
            unowned_dissolve_unwrap(&mut elements, &AttributeMap::new()).unwrap();
        assert_eq!(unwrapped, vec![vec![Element::LineBreak]]);

        let mut elements = vec![
            text!("before"),
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(vec![ListItem::SubList {
                    element: Box::new(Element::LineBreak),
                }]),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            },
            text!("after"),
        ];
        let unwrapped =
            unowned_dissolve_unwrap(&mut elements, &AttributeMap::new()).unwrap();
        assert_eq!(unwrapped.len(), 2);
        assert_eq!(unwrapped[0], vec![text!("before")]);
        assert_eq!(unwrapped[1], vec![Element::LineBreak, text!("after")]);

        let mut elements = vec![
            text!("before"),
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            },
        ];
        assert!(unowned_dissolve_unwrap(&mut elements, &AttributeMap::new()).is_none());
    }

    #[test]
    fn li_segment_assembly_marker_break_paths() {
        let segments = vec![
            vec![text!("a")],
            vec![Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                vec![text!("q")],
                AttributeMap::new(),
            )))],
            vec![text!(" ")],
        ];
        let assembled = assemble_wikidot_li_segments(
            segments,
            "* ",
            base_li_flags(),
            DocFinalSignals {
                literal: false,
                plain: false,
            },
        );
        assert!(!matches!(assembled.last(), Some(Element::LineBreak)));
    }

    #[test]
    fn implicit_list_parsing_handles_li_and_rejects_other_heads() {
        let mut parser = leaked_wikidot_parser("[[li]]x[[/li]]");
        parser.note_wikidot_li_swallowed_block(6);
        parser.step().unwrap();
        assert!(parse_wikidot_implicit_list_block(&mut parser).is_ok());
        assert!(!parser.take_wikidot_li_swallowed_block_at(0, 20));

        let mut parser = leaked_wikidot_parser("[[div]]x[[/div]]");
        parser.step().unwrap();
        assert!(parse_wikidot_implicit_list_block(&mut parser).is_err());

        let mut parser = leaked_wikidot_parser("plain");
        parser.step().unwrap();
        assert!(parse_wikidot_implicit_list_block(&mut parser).is_err());

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[li]]x[[/li]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(parse_wikidot_implicit_list_block(&mut parser).is_ok());
    }

    #[test]
    fn explicit_list_string_predicates_and_normalization() {
        assert!(!wikidot_explicit_list_ends_with_same_line_heading(
            &Element::LineBreak,
            "+ head"
        ));
        assert!(!wikidot_has_midline_color_lead_at_eof("x", usize::MAX, 0));
        assert!(wikidot_blank_line_before("a\r\n\r\nb", 5));
        assert!(!wikidot_blank_line_before("abc", 0));
        assert!(!wikidot_blank_line_before("abc", 10));

        let invalid = "[[bibliography!]]\n: a : b\n[[/bibliography]]";
        assert!(
            find_adjacent_preceding_bibliography_values(invalid, invalid.len()).is_none()
        );
        assert!(find_adjacent_following_bibliography_values(invalid, 0).is_none());

        assert!(!wikidot_closer_on_native_list_item_line(
            "abc",
            0,
            &Element::LineBreak
        ));
        assert!(!wikidot_list_opener_has_trailing_space("abc", 10));
        assert!(!wikidot_list_has_preceding_content("abc", 10));

        let mut attributes = AttributeMap::new();
        attributes.insert("id", std::borrow::Cow::Borrowed("u-"));
        normalize_wikidot_explist_id(&mut attributes);
        assert!(matches!(
            attributes.get().get("id"),
            Some(id) if id.as_ref() == "u-"
        ));
    }

    #[test]
    fn trailing_whitespace_and_mid_paragraph_helpers() {
        let mut elements = vec![
            text!("  x  "),
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            },
        ];
        trim_wikidot_trailing_spaces_before_nested_explicit_list(&mut elements);
        assert!(matches!(&elements[0], Element::Text(t) if &**t == "  x"));

        let mut elements = vec![text!("x  ")];
        trim_trailing_horizontal_ws(&mut elements);
        assert_eq!(elements, vec![text!("x")]);

        let mut output = Vec::new();
        let mut run = vec![Element::LineBreak];
        wikidot_push_bare_mid_run(&mut output, &mut run);
        assert!(output.is_empty());

        let mut output = Vec::new();
        let mut run = vec![Element::LineBreak];
        push_wikidot_mid_list_paragraph(&mut output, &mut run);
        assert!(output.is_empty());

        let mut items = vec![ListItem::Elements {
            elements: Box::new(vec![text!("x")]),
            attributes: AttributeMap::new(),
        }];
        let mut pending = vec![text!("p")];
        assert!(!join_wikidot_frame_tail_literals(
            "x",
            &mut items,
            &mut pending
        ));
    }

    #[test]
    fn literal_lead_detection_shapes() {
        let plain_item = ListItem::Elements {
            elements: Box::new(vec![text!("x")]),
            attributes: AttributeMap::new(),
        };
        assert!(!wikidot_li_has_split_literal_lead(&plain_item, "plain"));
        let sub_item = ListItem::SubList {
            element: Box::new(Element::LineBreak),
        };
        assert!(!wikidot_li_has_split_literal_lead(&sub_item, "[[li broken"));
        assert!(!wikidot_li_has_split_literal_lead(&sub_item, "[[lix"));
    }

    #[test]
    fn bibliography_cross_segments_stamp_marker() {
        let mut other = Element::LineBreak;
        stamp_scored_list_bibliography_cross_segments(&mut other, "", 0, 0, false);

        let source = "[[bibliography]]\n: a : b\n[[/bibliography]]\n[[ul]][[li]]x[[/li]][[/ul]]\n[[bibliography]]\n: c : d\n[[/bibliography]]";
        let opener_start = source.find("[[ul]]").unwrap();
        let list_end = source.find("[[/ul]]").unwrap() + "[[/ul]]".len();
        let mut element = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed("x"))]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        stamp_scored_list_bibliography_cross_segments(
            &mut element,
            source,
            opener_start,
            list_end,
            false,
        );
        assert!(matches!(
            &element,
            Element::List { attributes, .. }
                if attributes
                    .get()
                    .contains_key(crate::parsing::inline_format::WIKIDOT_LIST_SCORED_NO_BLANK_MARKER)
        ));
    }

    #[test]
    fn single_nl_tabview_predicate_shapes() {
        for source in [
            "\n[[tabview]]\n",
            "\n[[tabview ]]\n",
            "\n  [[tabview]]\n",
            "\n[[tabs]]\n",
            "\n[[div]]\n",
        ] {
            let source: &'static str = Box::leak(source.to_owned().into_boxed_str());
            let mut parser = leaked_wikidot_parser(source);
            while parser.current().token != Token::LineBreak
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let _ = wikidot_single_nl_followed_by_tabview(&parser);
        }
    }

    fn leaked_wikidot_parser(source: &'static str) -> Parser<'static, 'static> {
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static WikitextSettings = Box::leak(Box::new(settings()));
        let tokenization: &'static crate::Tokenization<'static> =
            Box::leak(Box::new(crate::tokenize(source)));
        Parser::new(tokenization, page_info, settings)
    }

    fn wikidot_open_shell() -> Element<'static> {
        Element::Partial(PartialElement::WikidotBlockOpen(
            crate::tree::WikidotBlockShell::Div {
                head: 0,
                attributes: AttributeMap::new(),
                scored: false,
                outer_close_eof: false,
            },
        ))
    }

    fn wikidot_close_kind() -> Element<'static> {
        Element::Partial(PartialElement::WikidotBlockClose(
            crate::tree::WikidotBlockCloseKind::Collapsible { head: 0 },
        ))
    }

    #[test]
    fn li_flat_spans_and_open_heads() {
        let parser = leaked_wikidot_parser("[[div]]\nA\n[[/div]]");
        let items = vec![
            ListItem::SubList {
                element: Box::new(Element::LineBreak),
            },
            ListItem::Elements {
                elements: Box::new(vec![wikidot_open_shell()]),
                attributes: AttributeMap::new(),
            },
        ];
        let spans = wikidot_li_flat_spans(&parser, &items);
        let pair = parser.wikidot_block_pair_at_head_byte(0).unwrap();
        assert_eq!(spans, vec![(pair.head_byte, pair.closer_byte)]);
        let elements = vec![wikidot_open_shell(), text!("x")];
        assert_eq!(wikidot_li_open_heads(&elements), vec![0]);
    }

    #[test]
    fn li_apply_b5_merges_and_ejects_closes() {
        let parser = leaked_wikidot_parser("[[div]]\nA\n[[/div]]");
        let pair = parser.wikidot_block_pair_at_head_byte(0).unwrap();
        let closer = pair.closer_byte;
        let outer = ListItem::Elements {
            elements: Box::new(vec![wikidot_open_shell(), text!("outer")]),
            attributes: AttributeMap::new(),
        };
        let inner = ListItem::Elements {
            elements: Box::new(vec![text!("pre"), wikidot_close_kind(), text!("post")]),
            attributes: AttributeMap::new(),
        };
        let mut items = vec![outer, inner];
        let escaped = wikidot_li_apply_b5(
            &parser,
            ListType::Bullet,
            &mut items,
            &[0],
            &[0, 5],
            &[5, 5],
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(escaped.len(), 2);

        let mut items = vec![
            ListItem::SubList {
                element: Box::new(Element::LineBreak),
            },
            ListItem::Elements {
                elements: Box::new(vec![wikidot_open_shell()]),
                attributes: AttributeMap::new(),
            },
        ];
        let escaped = wikidot_li_apply_b5(
            &parser,
            ListType::Bullet,
            &mut items,
            &[0],
            &[0, 5],
            &[5],
        );
        assert!(escaped.is_none());
        assert_eq!(items.len(), 2);

        let mut items = vec![ListItem::Elements {
            elements: Box::new(vec![wikidot_open_shell()]),
            attributes: AttributeMap::new(),
        }];
        let escaped = wikidot_li_apply_b5(
            &parser,
            ListType::Bullet,
            &mut items,
            &[0],
            &[0],
            &[closer],
        );
        assert!(escaped.is_none());
        assert_eq!(items.len(), 1);

        let mut items = vec![
            ListItem::Elements {
                elements: Box::new(vec![wikidot_open_shell()]),
                attributes: AttributeMap::new(),
            },
            ListItem::SubList {
                element: Box::new(Element::LineBreak),
            },
        ];
        let escaped = wikidot_li_apply_b5(
            &parser,
            ListType::Bullet,
            &mut items,
            &[0],
            &[0, 5],
            &[5],
        );
        assert!(escaped.is_none());
        assert_eq!(items.len(), 1);

        let mut items = vec![
            ListItem::Elements {
                elements: Box::new(vec![wikidot_open_shell(), text!("outer")]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![text!("pre")]),
                attributes: AttributeMap::new(),
            },
        ];
        let escaped = wikidot_li_apply_b5(
            &parser,
            ListType::Bullet,
            &mut items,
            &[0],
            &[0, 5],
            &[5],
        );
        assert!(escaped.is_none());
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn li_split_external_close_ejects_tail() {
        let mut items = vec![
            ListItem::SubList {
                element: Box::new(Element::LineBreak),
            },
            ListItem::Elements {
                elements: Box::new(vec![text!("a"), wikidot_close_kind(), text!("b")]),
                attributes: AttributeMap::new(),
            },
            ListItem::SubList {
                element: Box::new(Element::LineBreak),
            },
            ListItem::Elements {
                elements: Box::new(vec![text!("tail")]),
                attributes: AttributeMap::new(),
            },
        ];
        let escaped = wikidot_li_split_external_close(&mut items, &[10], &[20]).unwrap();
        assert_eq!(escaped.len(), 3);
        assert_eq!(items.len(), 2);

        let mut items = vec![ListItem::Elements {
            elements: Box::new(vec![wikidot_close_kind()]),
            attributes: AttributeMap::new(),
        }];
        let escaped = wikidot_li_split_external_close(&mut items, &[10], &[20]).unwrap();
        assert_eq!(escaped.len(), 1);
        assert!(items.is_empty());
    }

    #[test]
    fn scan_bracket_tag_contract() {
        assert_eq!(scan_bracket_tag("xy", 0), None);
        assert_eq!(scan_bracket_tag("[[\n]]", 0), None);
        assert_eq!(scan_bracket_tag("[[ul]]", 0), Some((6, false, "ul")));
        assert_eq!(scan_bracket_tag("[[/ul]]", 0), Some((7, true, "ul")));
        assert_eq!(scan_bracket_tag("[[ul_]]", 0), Some((7, false, "ul")));
        assert_eq!(
            scan_bracket_tag("[[ul class=x]]", 0),
            Some((14, false, "ul"))
        );
    }

    #[test]
    fn balanced_list_close_contract() {
        assert_eq!(
            balanced_list_close_in(
                "[[ul]] [[div]]x[[/div]] [[ul]] [[/ul]] [[/ul]]",
                6,
                "ul"
            ),
            Some((39, 46)),
        );
        assert_eq!(
            balanced_list_close_in("[[ul]] [[\n]] [[/ul]]", 6, "ul"),
            Some((13, 20)),
        );
        assert_eq!(balanced_list_close_in("[[ul]] x", 6, "ul"), None);
    }

    #[test]
    fn tail_shape_round20() {
        let row_start = ROUND20.find("|| a ").unwrap();
        let shape = crossed_pipe_follower_list_tail(ROUND20, row_start).unwrap();
        assert_eq!(shape.row_line_end, ROUND20.find("\n* || c ||").unwrap());
        assert_eq!(shape.native_start, ROUND20.find("* || c ||").unwrap());
        assert_eq!(shape.closer_start, ROUND20.rfind("[[/ul]]").unwrap());
        assert_eq!(shape.closer_end, shape.closer_start + 7);
    }

    #[test]
    fn tail_shape_declines() {
        assert!(crossed_pipe_follower_list_tail("hello\n", 0).is_none());
        assert!(crossed_pipe_follower_list_tail("|| a [[ b ||", 0).is_none());
        let prose = ROUND20.replace("* || c ||", "prose line");
        let row_start = prose.find("|| a ").unwrap();
        assert!(crossed_pipe_follower_list_tail(&prose, row_start).is_none());
        let after = ROUND20.replace("* d [[/ul]]\n", "* d [[/ul]] x\n");
        let row_start = after.find("|| a ").unwrap();
        assert!(crossed_pipe_follower_list_tail(&after, row_start).is_none());
    }

    const ROUND25_I: &str = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n|| a [[ul]] b _\n _ ||\n* || c ||\n* d[[/ul]]\n";

    #[test]
    fn tail_shape_two_line_row() {
        let row_start = ROUND25_I.find("|| a ").unwrap();
        let shape = crossed_pipe_follower_list_tail(ROUND25_I, row_start).unwrap();
        assert_eq!(shape.row_line_end, ROUND25_I.find("\n* || c ||").unwrap());
        assert_eq!(shape.native_start, ROUND25_I.find("* || c ||").unwrap());
        assert_eq!(shape.closer_start, ROUND25_I.rfind("[[/ul]]").unwrap());
        assert_eq!(shape.closer_end, shape.closer_start + 7);
    }

    #[test]
    fn tail_shape_two_line_declines() {
        let new_row = ROUND25_I.replace(" _ ||\n", "|| x ||\n");
        let row_start = new_row.find("|| a ").unwrap();
        assert!(crossed_pipe_follower_list_tail(&new_row, row_start).is_none());
        let unclosed = "|| a [[ul]] b _\n _ x";
        assert!(crossed_pipe_follower_list_tail(unclosed, 0).is_none());
    }

    fn generic_item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert("style", cow!("list-style: none"));
        ListItem::Elements {
            attributes,
            elements: Box::new(elements),
        }
    }

    fn bullet_list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    #[test]
    fn break_edge_space_trim() {
        let mut elements = vec![
            Element::Text(cow!("b")),
            Element::LineBreak,
            Element::Text(cow!(" ")),
            Element::Text(cow!("_")),
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            Element::Text(cow!("\t")),
            Element::Text(cow!("x")),
            Element::LineBreak,
            Element::Text(cow!("")),
            Element::Text(cow!("y")),
        ];
        trim_wikidot_break_edge_spaces(&mut elements);
        assert_eq!(
            elements,
            vec![
                Element::Text(cow!("b")),
                Element::LineBreak,
                Element::Text(cow!("_")),
                Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
                Element::Text(cow!("x")),
                Element::LineBreak,
                Element::Text(cow!("")),
                Element::Text(cow!("y")),
            ],
        );
    }

    #[test]
    fn break_edge_space_trim_containers_and_lists() {
        let container = crate::tree::Container::new(
            crate::tree::ContainerType::Paragraph,
            vec![
                Element::Text(cow!("a")),
                Element::LineBreak,
                Element::Text(cow!(" ")),
                Element::Text(cow!("b")),
            ],
            AttributeMap::new(),
        );
        let mut elements = vec![Element::Container(Box::new(container))];
        trim_wikidot_break_edge_spaces(&mut elements);
        let expected = vec![Element::Container(Box::new(crate::tree::Container::new(
            crate::tree::ContainerType::Paragraph,
            vec![
                Element::Text(cow!("a")),
                Element::LineBreak,
                Element::Text(cow!("b")),
            ],
            AttributeMap::new(),
        )))];
        assert_eq!(elements, expected);
        let mut not_a_list = Element::Text(cow!("x"));
        trim_wikidot_list_break_edge_spaces(&mut not_a_list);
        assert_eq!(not_a_list, Element::Text(cow!("x")));
        let plain_item = |elements: Vec<Element<'static>>| ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(elements),
        };
        let spaced = || {
            vec![
                Element::Text(cow!("a")),
                Element::LineBreak,
                Element::Text(cow!(" ")),
                Element::Text(cow!("b")),
            ]
        };
        let mut plain = bullet_list(vec![plain_item(spaced())]);
        trim_wikidot_list_break_edge_spaces(&mut plain);
        assert_eq!(plain, bullet_list(vec![plain_item(spaced())]));
        let nested = bullet_list(vec![generic_item(vec![
            Element::Text(cow!("n")),
            Element::LineBreak,
            Element::Text(cow!(" ")),
            Element::Text(cow!("m")),
        ])]);
        let mut generic = bullet_list(vec![
            ListItem::SubList {
                element: Box::new(nested),
            },
            generic_item(vec![
                Element::Text(cow!("b")),
                Element::LineBreak,
                Element::Text(cow!(" ")),
                Element::Text(cow!("_")),
            ]),
        ]);
        trim_wikidot_list_break_edge_spaces(&mut generic);
        let expected_nested = bullet_list(vec![generic_item(vec![
            Element::Text(cow!("n")),
            Element::LineBreak,
            Element::Text(cow!("m")),
        ])]);
        let expected_generic = bullet_list(vec![
            ListItem::SubList {
                element: Box::new(expected_nested),
            },
            generic_item(vec![
                Element::Text(cow!("b")),
                Element::LineBreak,
                Element::Text(cow!("_")),
            ]),
        ]);
        assert_eq!(generic, expected_generic);
    }

    #[test]
    fn tail_shape_variants() {
        let spaced = ROUND20.replace("* d [[/ul]]\n", "* d [[/ul]]  \n");
        let row_start = spaced.find("|| a ").unwrap();
        assert!(crossed_pipe_follower_list_tail(&spaced, row_start).is_some());
        let ordered = "[[ol]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ol]]\n|| a [[ol]] b ||\n* || c ||\n* d [[/ol]]\n";
        let row_start = ordered.find("|| a ").unwrap();
        assert!(crossed_pipe_follower_list_tail(ordered, row_start).is_some());
        let tagged = ROUND20.replace("|| a [[ul]] b ||", "|| a [[q]]z[[/q]] [[ul]] b ||");
        let row_start = tagged.find("|| a ").unwrap();
        assert!(crossed_pipe_follower_list_tail(&tagged, row_start).is_some());
    }

    type PiecesOutcome = (usize, Vec<(usize, usize)>, Vec<(usize, usize)>);

    fn pieces(
        source: &str,
        row_start: usize,
        insert_at: usize,
        closer_text: &str,
        native_start: usize,
        closer_start: usize,
        closer_end: usize,
    ) -> Option<PiecesOutcome> {
        let page_info = PageInfo::dummy();
        let settings = settings();
        crossed_follower_candidate_pieces(
            source,
            &page_info,
            &settings,
            None,
            row_start,
            insert_at,
            closer_text,
            native_start,
            closer_start,
            closer_end,
        )
        .map(
            |(table, next_errors, _list, fragment_errors, _registries)| {
                (
                    table.rows.len(),
                    next_errors
                        .iter()
                        .map(|error| (error.span().start, error.span().end))
                        .collect(),
                    fragment_errors
                        .iter()
                        .map(|error| (error.span().start, error.span().end))
                        .collect(),
                )
            },
        )
    }

    fn round20_args(source: &str) -> (usize, usize, usize, usize, usize) {
        let row_start = source.find("|| a ").unwrap();
        let row_line_end = source[row_start..].find('\n').unwrap() + row_start;
        let insert_at = source[row_start..row_line_end].rfind("||").unwrap() + row_start;
        let native_start =
            source[row_line_end + 1..].find("* ").unwrap() + row_line_end + 1;
        let closer_start = source.rfind("[[/").unwrap();
        let closer_end = source[closer_start..].find("]]").unwrap() + closer_start + 2;
        (row_start, insert_at, native_start, closer_start, closer_end)
    }

    #[test]
    fn pieces_round20() {
        let (r, i, n, cs, ce) = round20_args(ROUND20);
        let (rows, _next, mut frag) =
            pieces(ROUND20, r, i, "[[/ul]]", n, cs, ce).unwrap();
        assert_eq!(rows, 1);
        frag.sort_unstable();
        assert_eq!(frag, vec![(72, 74), (72, 74), (77, 79), (77, 79)]);
    }

    #[test]
    fn pieces_round20_stops_on_budget_exhaustion() {
        let (r, i, n, cs, ce) = round20_args(ROUND20);
        crate::work::reset_work();
        assert!(pieces(ROUND20, r, i, "[[/ul]]", n, cs, ce).is_some());
        let cost = crate::work::work_units() as u64;
        for limit in 0..cost {
            let outcome = crate::work::with_limits(None, Some(limit), || {
                pieces(ROUND20, r, i, "[[/ul]]", n, cs, ce)
            });
            assert!(outcome.is_err());
        }
    }

    #[test]
    fn pieces_remap_arms() {
        let g5 = ROUND20.replace("|| a [[ul]] b ||", "|| a [[ul]] [[div]] b ||");
        let (r, i, n, cs, ce) = round20_args(&g5);
        let (_rows, mut next, _frag) = pieces(&g5, r, i, "[[/ul]]", n, cs, ce).unwrap();
        next.sort_unstable();
        assert_eq!(next, vec![(65, 67), (70, 72), (73, 74)]);
        let g6 = ROUND20.replace("|| a [[ul]] b ||", "|| a [[div]] b ||");
        let (r, i, n, cs, ce) = round20_args(&g6);
        let (_rows, mut next, _frag) = pieces(&g6, r, i, "[[/ul]]", n, cs, ce).unwrap();
        next.sort_unstable();
        assert_eq!(next, vec![(58, 60), (63, 65), (66, 67), (85, 92), (85, 92)]);
    }

    #[test]
    fn pieces_declines() {
        let (r, i, n, cs, ce) = round20_args(ROUND20);
        let early = ROUND20.find("|| h").unwrap();
        assert!(pieces(ROUND20, r, early, "", n, cs, ce).is_none());
        assert!(pieces(ROUND20, r, i, "[[/ul]]", cs, cs, ce).is_none());
        assert!(pieces(ROUND20, r, i, "[[/ul]]", n + 1, cs, ce).is_none());
        assert!(pieces("||~ a || b ||\n", 0, 6, "[[/ul]]", 0, 0, 0).is_none());
    }

    fn list_element(last: Element<'static>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![last]),
            }]),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn table_element(table_type: TableType, rows: usize) -> Element<'static> {
        list_element(Element::Table(Box::new(crate::tree::Table {
            table_type,
            attributes: AttributeMap::new(),
            rows: (0..rows)
                .map(|_| crate::tree::TableRow {
                    attributes: AttributeMap::new(),
                    cells: Vec::new(),
                })
                .collect(),
        })))
    }

    fn fallback(source: &'static str, at: usize, element: &mut Element<'static>) -> bool {
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static WikitextSettings = Box::leak(Box::new(settings()));
        let tokenization: &'static crate::Tokenization<'static> =
            Box::leak(Box::new(crate::tokenize(source)));
        let mut parser = Parser::new(tokenization, page_info, settings);
        while parser.current().span_start() < at
            && parser.current().token != Token::InputEnd
        {
            let _ = parser.step();
        }
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::ListItem);
        let mut errors = Vec::new();
        try_splice_pipe_follower_list_closed_tail(&mut wrap, element, &mut errors)
    }

    #[test]
    fn fallback_declines() {
        let mut el = Element::LineBreak;
        assert!(!fallback("x", 0, &mut el));
        let mut el = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::LineBreak),
            }]),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        };
        assert!(!fallback("x", 0, &mut el));
        let mut el = list_element(Element::LineBreak);
        assert!(!fallback("x", 0, &mut el));
        let mut el = table_element(TableType::Advanced, 1);
        assert!(!fallback("x", 0, &mut el));
        let mut el = table_element(TableType::Simple, 0);
        assert!(!fallback("x", 0, &mut el));
        let mut el = table_element(TableType::Simple, 1);
        assert!(!fallback(ROUND20, 0, &mut el));
        let code_closer = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n|| a [[ul]] b ||\n* || c ||\n* d [[code]]\n[[/ul]]\n[[/code]]\n";
        let at = code_closer.find("|| a ").unwrap();
        let mut el = table_element(TableType::Simple, 1);
        assert!(!fallback(code_closer, at, &mut el));
        let tagged: &'static str = Box::leak(
            ROUND20
                .replace("|| a [[ul]] b ||", "|| a [[q]]z[[/q]] [[ul]] b ||")
                .into_boxed_str(),
        );
        let at = tagged.find("|| a ").unwrap();
        let mut el = table_element(TableType::Simple, 1);
        assert!(!fallback(tagged, at, &mut el));
    }

    #[test]
    fn fallback_splices_round20() {
        let at = ROUND20.find("|| a ").unwrap();
        let mut el = table_element(TableType::Simple, 1);
        assert!(fallback(ROUND20, at, &mut el));
    }

    #[test]
    fn residual_parse_helper_edge_paths() {
        let parser = leaked_wikidot_parser("[[div]]\nA\n[[/div]]");
        let duplicated = vec![ListItem::Elements {
            elements: Box::new(vec![wikidot_open_shell(), wikidot_open_shell()]),
            attributes: AttributeMap::new(),
        }];
        assert_eq!(wikidot_li_flat_spans(&parser, &duplicated).len(), 1);

        let mut outer_only = vec![ListItem::Elements {
            elements: Box::new(vec![wikidot_open_shell()]),
            attributes: AttributeMap::new(),
        }];
        let escaped = wikidot_li_apply_b5(
            &parser,
            ListType::Bullet,
            &mut outer_only,
            &[0],
            &[0, 5],
            &[5],
        );
        assert!(escaped.is_none());

        let mut close_first = vec![
            ListItem::Elements {
                elements: Box::new(vec![wikidot_open_shell(), text!("outer")]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![wikidot_close_kind(), text!("post")]),
                attributes: AttributeMap::new(),
            },
        ];
        let escaped = wikidot_li_apply_b5(
            &parser,
            ListType::Bullet,
            &mut close_first,
            &[0],
            &[0, 5],
            &[5, 5],
        );
        assert!(escaped.is_some());

        let mut no_close = vec![text!("plain")];
        assert!(!strip_first_literal_li_close(&mut no_close));

        let inner_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("x")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let second_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("y")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut spliced = vec![inner_list.clone(), second_list];
        assert_eq!(
            splice_dissolved_formation_run(&mut spliced, "* [[ul]]\n* [[li]]"),
            Some(1)
        );
        assert_eq!(spliced, vec![inner_list.clone(), text!("y")]);

        let deep = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![deep_none_item(vec![
                text!("**deep**"),
                inner_list.clone(),
                inner_list,
            ])]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        assert!(split_mixed_deep_marker_list(deep).is_some());
    }

    #[test]
    fn residual_empty_list_midline_and_malformed_tabview_shapes() {
        let source = "x[[ul_]]";
        let tokenization = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let parser_settings = settings();
        let mut parser = Parser::new(&tokenization, &page_info, &parser_settings);
        parser.step().unwrap();
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let ctx = ExplicitListContext {
            block_rule: &crate::parsing::rule::impls::block::blocks::BLOCK_UL,
            list_type: ListType::Bullet,
            name: "ul_",
            opener_start: 1,
            flag_score: true,
            in_head: false,
            nested: false,
            in_item_body_block: false,
            wikidot: true,
            never_close: false,
            is_list_container: true,
        };
        assert!(
            build_empty_explicit_list_result(
                &mut wrap,
                &ctx,
                &AttributeMap::new(),
                source.len(),
                false,
                false,
                Vec::new(),
                true,
            )
            .is_ok()
        );

        for source in ["\n", "\n ", "\n[[tabview x", "\n[[tabview]]"] {
            let source: &'static str = Box::leak(source.to_owned().into_boxed_str());
            let mut parser = leaked_wikidot_parser(source);
            while parser.current().token != Token::LineBreak
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let _ = wikidot_single_nl_followed_by_tabview(&parser);
        }
    }

    #[test]
    fn wikijump_layout_list_item_skips_wikidot_passes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[li]]x[[/li]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let _ = parse_list_item(&mut parser, "li", 0, false, false, false);
    }

    #[test]
    fn residual_bibliography_sublist_and_rejoin_mismatch() {
        let source = "[[bibliography]]\n: a : b\n[[/bibliography]]\n[[ul]][[li]]x[[/li]][[/ul]]\n[[bibliography]]\n: c : d\n[[/bibliography]]";
        let opener_start = source.find("[[ul]]").unwrap();
        let list_end = source.find("[[/ul]]").unwrap() + "[[/ul]]".len();
        let mut element = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::LineBreak),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        stamp_scored_list_bibliography_cross_segments(
            &mut element,
            source,
            opener_start,
            list_end,
            false,
        );
        assert!(matches!(element, Element::List { .. }));

        let mut parser = leaked_wikidot_parser("# next");
        parser.step().unwrap();
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let ctx = ExplicitListContext {
            block_rule: &crate::parsing::rule::impls::block::blocks::BLOCK_UL,
            list_type: ListType::Bullet,
            name: "ul",
            opener_start: 0,
            flag_score: false,
            in_head: false,
            nested: false,
            in_item_body_block: false,
            wikidot: true,
            never_close: false,
            is_list_container: true,
        };
        let mut element = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut errors = Vec::new();
        try_rejoin_following_native_list(
            &mut wrap,
            &mut element,
            &mut errors,
            &ctx,
            Some('*'),
            false,
            false,
            false,
        );
        assert!(matches!(element, Element::List { .. }));
    }

    #[test]
    fn marker_only_nested_list_drops_trailing_break_after_flat_block() {
        let note = Element::Container(Box::new(Container::new(
            ContainerType::Note,
            vec![text!("note")],
            AttributeMap::new(),
        )));
        let marker_list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("[[div]]")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let segments = vec![vec![note], vec![marker_list], vec![Element::LineBreak]];
        let assembled = assemble_wikidot_li_segments(
            segments,
            "* x\n",
            base_li_flags(),
            DocFinalSignals {
                literal: false,
                plain: false,
            },
        );
        assert!(!matches!(assembled.last(), Some(Element::LineBreak)));
    }

    fn list_ctx(list_type: ListType, flag_score: bool) -> ExplicitListContext<'static> {
        ExplicitListContext {
            block_rule: &crate::parsing::rule::impls::block::blocks::BLOCK_UL,
            list_type,
            name: "ul",
            opener_start: 0,
            flag_score,
            in_head: false,
            nested: false,
            in_item_body_block: false,
            wikidot: true,
            never_close: false,
            is_list_container: true,
        }
    }

    fn plain_gates() -> WikidotListWrapGates {
        WikidotListWrapGates {
            wrap_enclosing: false,
            frame_wraps: false,
            mid_join_enclosed: false,
            head_is_own_line: false,
        }
    }

    fn native_list_item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    fn never_close_outcome(list_end: usize, fused_close: bool) -> NeverCloseTailOutcome {
        NeverCloseTailOutcome {
            unclosed: false,
            swallowed_break: false,
            had_tail: false,
            had_post_close_tail: false,
            absorbed_scored: false,
            close_upper_in_cell_blank: false,
            list_end,
            fused_close,
            closer_line_marker: None,
        }
    }

    fn crossed_flags() -> CrossedTailFlags {
        CrossedTailFlags {
            mid_list_table_unclosed: false,
            crossed_explicit_table_unclosed: false,
            crossed_blockquote_ul_unclosed: false,
            opener_on_list_item_line: false,
        }
    }

    fn assembled_for_finalize(
        items: Vec<ListItem<'static>>,
        literal_elements: Vec<Element<'static>>,
        flag_score: bool,
        content_follows: bool,
    ) -> AssembledListItems<'static> {
        AssembledListItems {
            items,
            literal_elements,
            partial_item_indices: vec![0],
            partial_count: 1,
            skipped_empty_partial: false,
            never_close_loose_prefix: Vec::new(),
            content_follows,
            cross_keep_empty: false,
            opener_line_trailing_space: false,
            wrap_gates: plain_gates(),
            top_li_leading_nl_flags: Vec::new(),
            literal_item_options: LiteralListItemOptions {
                append_to_last: true,
                outer_list_is_scored: flag_score,
                content_follows,
                f7_enclosing: false,
                deeper_blank_before_content: false,
            },
        }
    }

    fn paragraph_element(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn finalize_explicit_list_trailing_literal_branches() {
        let source: &'static str = "a\n\nb \n\ncontent";
        let mut parser = leaked_wikidot_parser(source);
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let items = vec![native_list_item(vec![
            text!("base"),
            paragraph_element(vec![text!("old")]),
        ])];
        let literal = vec![
            Element::Text(Cow::Borrowed(&source[0..1])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[3..4])),
            table,
        ];
        let mut assembled = assembled_for_finalize(items, literal, true, false);
        let ctx = list_ctx(ListType::Bullet, true);
        let _ = finalize_explicit_list_trailing_literals(
            &mut wrap,
            &ctx,
            &mut assembled,
            4,
            false,
        );
        assert!(matches!(
            &assembled.items[0],
            ListItem::Elements { elements, .. }
                if matches!(&elements[1], Element::Container(c)
                    if c.elements().iter().any(|el| matches!(el, Element::Text(t) if &**t == "a")))
        ));

        let source: &'static str = "\n\u{5b}\u{5b}ul\u{5d}\u{5d}\n\u{5b}\u{5b}li\u{5d}\u{5d}text\n+ Heading\n\u{5b}\u{5b}/li\u{5d}\u{5d}\n\u{5b}\u{5b}/ul\u{5d}\u{5d}";
        let mut parser = leaked_wikidot_parser(source);
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let items = vec![native_list_item(vec![text!("base")])];
        let literal = vec![
            text!("\u{5b}\u{5b}li\u{5d}\u{5d}x"),
            Element::DefinitionList(vec![crate::tree::DefinitionListItem {
                key_string: Cow::Borrowed("k"),
                key_elements: vec![text!("k")],
                value_elements: vec![text!("v")],
            }]),
            Element::LineBreak,
            text!("tail"),
        ];
        let mut assembled = assembled_for_finalize(items, literal, false, false);
        let ctx = list_ctx(ListType::Bullet, false);
        let _ = finalize_explicit_list_trailing_literals(
            &mut wrap,
            &ctx,
            &mut assembled,
            0,
            false,
        );
        assert!(assembled.items.iter().any(|item| matches!(
            item,
            ListItem::Elements { elements, .. }
                if elements.iter().any(|el| matches!(
                    el,
                    Element::Container(c)
                        if c.ctype() == ContainerType::Paragraph
                            && c.elements().iter().any(|inner| matches!(
                                inner,
                                Element::Text(t) if &**t == "tail"
                            ))
                ))
        )));

        let source: &'static str = "x";
        let mut parser = leaked_wikidot_parser(source);
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let items = vec![native_list_item(vec![
            text!("base"),
            Element::HorizontalRule,
        ])];
        let literal = vec![Element::LineBreak, text!("tail")];
        let mut assembled = assembled_for_finalize(items, literal, false, false);
        let ctx = list_ctx(ListType::Bullet, false);
        let _ = finalize_explicit_list_trailing_literals(
            &mut wrap,
            &ctx,
            &mut assembled,
            0,
            false,
        );
        assert!(assembled.items.iter().any(|item| matches!(
            item,
            ListItem::Elements { elements, .. }
                if elements.iter().any(|el| matches!(
                    el,
                    Element::Container(c)
                        if c.ctype() == ContainerType::Paragraph
                            && c.elements().iter().any(|inner| matches!(
                                inner,
                                Element::Text(t) if &**t == "tail"
                            ))
                ))
        )));
    }

    #[test]
    fn implicit_list_rejects_malformed_and_non_li_heads() {
        for source in [
            "\u{5b}\u{5b}",
            "\u{5b}\u{5b}\n",
            "\u{5b}\u{5b}!",
            "\u{5b}\u{5b} ",
        ] {
            let mut parser = leaked_wikidot_parser(source);
            parser.step().unwrap();
            let result = parse_wikidot_implicit_list_block(&mut parser);
            assert!(result.is_err());
        }
    }

    #[test]
    fn assemble_explicit_list_items_handles_literal_and_scored_tails() {
        let mut parser = leaked_wikidot_parser("x");
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::ListItem);
        let native = bullet_list(vec![native_list_item(vec![text!("child")])]);
        let elements = vec![
            native,
            Element::LineBreak,
            text!("pre"),
            Element::LineBreak,
            Element::Partial(PartialElement::ListItem(native_list_item(vec![text!(
                "after"
            )]))),
        ];
        let assembled = assemble_explicit_list_items(
            &mut wrap,
            &list_ctx(ListType::Bullet, false),
            elements,
            &[],
            1,
            false,
            false,
            plain_gates(),
        );
        assert_eq!(assembled.items.len(), 2);
        assert!(matches!(
            &assembled.items[0],
            ListItem::Elements { elements, .. }
                if matches!(elements.last(), Some(Element::Text(t)) if &**t == "pre")
        ));

        let mut parser = leaked_wikidot_parser("x");
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::ListItem);
        let elements = vec![
            text!(" "),
            text!("keep"),
            text!(" "),
            Element::Partial(PartialElement::ListItem(native_list_item(vec![text!(
                "after"
            )]))),
        ];
        let assembled = assemble_explicit_list_items(
            &mut wrap,
            &list_ctx(ListType::Bullet, false),
            elements,
            &[],
            1,
            true,
            false,
            plain_gates(),
        );
        assert_eq!(assembled.never_close_loose_prefix, vec![text!("keep")]);

        let mut parser = leaked_wikidot_parser("\np");
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::ListItem);
        let native = bullet_list(vec![native_list_item(vec![text!("child")])]);
        let elements = vec![
            Element::Partial(PartialElement::ListItem(native_list_item(vec![
                text!("a"),
                native,
            ]))),
            Element::LineBreak,
            text!(" "),
            text!("tail"),
            text!(" "),
            Element::LineBreak,
            Element::Partial(PartialElement::ListItem(native_list_item(vec![text!(
                "b"
            )]))),
        ];
        let assembled = assemble_explicit_list_items(
            &mut wrap,
            &list_ctx(ListType::Bullet, true),
            elements,
            &[],
            0,
            false,
            false,
            plain_gates(),
        );
        assert!(matches!(
            &assembled.items[0],
            ListItem::Elements { elements, .. }
                if matches!(
                    elements.last(),
                    Some(Element::Container(c))
                        if matches!(c.elements(), [Element::Text(t)] if &**t == "tail")
                )
        ));
    }

    #[test]
    fn li_flat_spans_without_block_pair_are_empty() {
        let parser = leaked_wikidot_parser("x");
        let items = vec![native_list_item(vec![wikidot_open_shell()])];
        assert!(wikidot_li_flat_spans(&parser, &items).is_empty());
    }

    #[test]
    fn rejoin_following_native_list_extends_matching_items() {
        let mut parser = leaked_wikidot_parser("* next");
        parser.step().unwrap();
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let ctx = list_ctx(ListType::Bullet, false);
        let mut element = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut errors = Vec::new();
        try_rejoin_following_native_list(
            &mut wrap,
            &mut element,
            &mut errors,
            &ctx,
            Some('*'),
            false,
            false,
            false,
        );
        assert!(matches!(
            &element,
            Element::List { items, .. } if items.len() == 1
        ));

        let mut mixed_parser = leaked_wikidot_parser("* a\n# b");
        mixed_parser.step().unwrap();
        let mut mixed_wrap = ParserWrap::new(&mut mixed_parser, AcceptsPartial::None);
        let mut mixed_element = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut mixed_errors = Vec::new();
        try_rejoin_following_native_list(
            &mut mixed_wrap,
            &mut mixed_element,
            &mut mixed_errors,
            &ctx,
            Some('*'),
            false,
            false,
            false,
        );
        assert!(matches!(
            &mixed_element,
            Element::List { items, .. } if items.len() == 1
        ));
    }

    #[test]
    fn emit_explicit_list_result_covers_b5_and_anchor_followers() {
        {
            let mut parser = leaked_wikidot_parser("x");
            let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
            let result = emit_explicit_list_result(
                &mut wrap,
                &list_ctx(ListType::Bullet, false),
                Element::LineBreak,
                Vec::new(),
                never_close_outcome(0, true),
                Vec::new(),
                None,
                crossed_flags(),
                false,
                Vec::new(),
                false,
                Some(vec![text!("escaped")]),
                None,
                false,
                false,
            );
            let success = result.expect("b5 emit should succeed");
            let elements: &[Element] = success.item.as_ref();
            assert!(
                elements
                    .iter()
                    .any(|el| matches!(el, Element::Text(t) if &**t == "]"))
            );
        }

        for (source, fused, expected_loc) in [
            ("\nnext", false, 0),
            ("\n\u{5b}\u{5b}math\u{5d}\u{5d}\nx", false, 0),
            ("\n\n|| a ||", true, 0),
        ] {
            let source: &'static str = Box::leak(source.to_owned().into_boxed_str());
            let mut parser = leaked_wikidot_parser(source);
            parser.step().unwrap();
            let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
            let chrome = Element::List {
                ltype: ListType::Bullet,
                items: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: true,
            };
            let result = emit_explicit_list_result(
                &mut wrap,
                &list_ctx(ListType::Numbered, false),
                Element::LineBreak,
                Vec::new(),
                never_close_outcome(expected_loc, fused),
                Vec::new(),
                None,
                crossed_flags(),
                false,
                vec![chrome],
                true,
                None,
                None,
                false,
                false,
            );
            assert!(result.is_ok());
        }

        {
            let mut parser = leaked_wikidot_parser(" \nnext");
            parser.step().unwrap();
            let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
            let result = emit_explicit_list_result(
                &mut wrap,
                &list_ctx(ListType::Bullet, true),
                Element::LineBreak,
                Vec::new(),
                never_close_outcome(0, false),
                Vec::new(),
                None,
                crossed_flags(),
                false,
                Vec::new(),
                false,
                None,
                None,
                false,
                false,
            );
            assert!(result.is_ok());
        }

        {
            let mut parser = leaked_wikidot_parser("\n+ heading");
            parser.step().unwrap();
            let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
            let chrome = Element::List {
                ltype: ListType::Bullet,
                items: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: true,
            };
            let result = emit_explicit_list_result(
                &mut wrap,
                &list_ctx(ListType::Numbered, false),
                Element::LineBreak,
                Vec::new(),
                never_close_outcome(0, false),
                Vec::new(),
                None,
                crossed_flags(),
                false,
                vec![chrome],
                false,
                None,
                None,
                false,
                false,
            );
            assert!(result.is_ok());
        }

        {
            let mut parser = leaked_wikidot_parser(
                "\n\u{5b}\u{5b}div\u{5d}\u{5d}x\n\ny\n\u{5b}\u{5b}/div\u{5d}\u{5d}",
            );
            parser.step().unwrap();
            let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
            let chrome = Element::List {
                ltype: ListType::Bullet,
                items: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: true,
            };
            let result = emit_explicit_list_result(
                &mut wrap,
                &list_ctx(ListType::Numbered, false),
                Element::LineBreak,
                Vec::new(),
                never_close_outcome(0, false),
                Vec::new(),
                None,
                crossed_flags(),
                false,
                vec![chrome],
                false,
                None,
                None,
                false,
                false,
            );
            let success = result.expect("legacy emit should succeed");
            assert!(
                matches!(
                    success.item,
                    Elements::Multiple(ref elements)
                        if elements.iter().any(|el| matches!(
                            el,
                            Element::List {
                                wikidot_unclosed: false,
                                ..
                            }
                        ))
                ),
                "{:?}",
                success.item
            );
        }
    }

    #[test]
    fn assemble_explicit_list_items_uses_linebreak_trimming_branches() {
        let mut parser = leaked_wikidot_parser("x");
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::ListItem);
        let native = bullet_list(vec![native_list_item(vec![text!("child")])]);
        let linebreaks = Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap());
        let elements = vec![
            native,
            linebreaks,
            text!("pre"),
            Element::Partial(PartialElement::ListItem(native_list_item(vec![text!(
                "after"
            )]))),
        ];
        let assembled = assemble_explicit_list_items(
            &mut wrap,
            &list_ctx(ListType::Bullet, false),
            elements,
            &[],
            1,
            false,
            false,
            plain_gates(),
        );
        assert!(matches!(
            &assembled.items[0],
            ListItem::Elements { elements, .. }
                if elements.iter().any(|el| matches!(el, Element::Text(t) if &**t == "pre"))
                    && !elements.iter().any(|el| matches!(el, Element::LineBreaks(_)))
        ));

        let mut parser = leaked_wikidot_parser("\np");
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::ListItem);
        let native = bullet_list(vec![native_list_item(vec![text!("child")])]);
        let linebreaks = Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap());
        let elements = vec![
            Element::Partial(PartialElement::ListItem(native_list_item(vec![
                text!("a"),
                native,
            ]))),
            linebreaks,
            text!("tail"),
            Element::Partial(PartialElement::ListItem(native_list_item(vec![text!(
                "b"
            )]))),
        ];
        let assembled = assemble_explicit_list_items(
            &mut wrap,
            &list_ctx(ListType::Bullet, true),
            elements,
            &[],
            0,
            false,
            false,
            plain_gates(),
        );
        assert!(matches!(
            &assembled.items[0],
            ListItem::Elements { elements, .. }
                if matches!(
                    elements.last(),
                    Some(Element::Container(c))
                        if c.ctype() == ContainerType::Paragraph
                            && c.elements()
                                .iter()
                                .any(|inner| matches!(inner, Element::Text(t) if &**t == "tail"))
                )
        ));
    }

    #[test]
    fn finalize_explicit_list_trailing_literal_table_first_segment() {
        let source: &'static str = " \n\ncontent";
        let mut parser = leaked_wikidot_parser(source);
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let items = vec![native_list_item(vec![
            text!("base"),
            paragraph_element(vec![text!("old")]),
        ])];
        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let mut assembled =
            assembled_for_finalize(items, vec![table.clone()], true, false);
        let ctx = list_ctx(ListType::Bullet, true);
        let _ = finalize_explicit_list_trailing_literals(
            &mut wrap,
            &ctx,
            &mut assembled,
            0,
            false,
        );
        assert!(assembled.items.iter().any(|item| matches!(
            item,
            ListItem::Elements { elements, .. }
                if elements.iter().any(|el| matches!(el, Element::Table(_)))
        )));
    }

    #[test]
    fn emit_explicit_list_result_non_list_chrome_branches() {
        let mut parser = leaked_wikidot_parser("\nnext");
        parser.step().unwrap();
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let result = emit_explicit_list_result(
            &mut wrap,
            &list_ctx(ListType::Numbered, false),
            Element::LineBreak,
            Vec::new(),
            never_close_outcome(0, false),
            Vec::new(),
            None,
            crossed_flags(),
            false,
            vec![text!("c")],
            true,
            None,
            None,
            false,
            false,
        );
        assert!(result.is_ok());

        let mut parser = leaked_wikidot_parser("\n\n|| a ||");
        parser.step().unwrap();
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let result = emit_explicit_list_result(
            &mut wrap,
            &list_ctx(ListType::Numbered, false),
            Element::LineBreak,
            Vec::new(),
            never_close_outcome(0, false),
            Vec::new(),
            None,
            crossed_flags(),
            false,
            vec![text!("c")],
            true,
            None,
            None,
            false,
            false,
        );
        let success = result.expect("table blank emit should succeed");
        assert!(
            success
                .item
                .as_ref()
                .iter()
                .any(|el| matches!(el, Element::Text(t) if &**t == "c"))
        );

        let mut parser = leaked_wikidot_parser(
            "\n\u{5b}\u{5b}div\u{5d}\u{5d}x\n\ny\n\u{5b}\u{5b}/div\u{5d}\u{5d}",
        );
        parser.step().unwrap();
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let result = emit_explicit_list_result(
            &mut wrap,
            &list_ctx(ListType::Numbered, false),
            Element::LineBreak,
            Vec::new(),
            never_close_outcome(0, false),
            Vec::new(),
            None,
            crossed_flags(),
            false,
            vec![text!("c")],
            false,
            None,
            None,
            false,
            false,
        );
        let success = result.expect("legacy keep closed emit should succeed");
        assert!(
            success
                .item
                .as_ref()
                .iter()
                .any(|el| matches!(el, Element::Text(t) if &**t == "c"))
        );

        let mut parser = leaked_wikidot_parser("\n+ heading");
        parser.step().unwrap();
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let result = emit_explicit_list_result(
            &mut wrap,
            &list_ctx(ListType::Numbered, false),
            Element::LineBreak,
            Vec::new(),
            never_close_outcome(0, false),
            Vec::new(),
            None,
            crossed_flags(),
            false,
            vec![text!("c")],
            false,
            None,
            None,
            false,
            false,
        );
        let success = result.expect("keep closed emit should succeed");
        assert!(
            success
                .item
                .as_ref()
                .iter()
                .any(|el| matches!(el, Element::Text(t) if &**t == "c"))
        );

        let mut parser = leaked_wikidot_parser(" \n next");
        while parser.current().span_start() < 2
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let result = emit_explicit_list_result(
            &mut wrap,
            &list_ctx(ListType::Bullet, true),
            Element::LineBreak,
            Vec::new(),
            never_close_outcome(0, false),
            Vec::new(),
            None,
            crossed_flags(),
            false,
            Vec::new(),
            false,
            None,
            None,
            false,
            false,
        );
        let success = result.expect("single newline content emit should succeed");
        assert!(
            success
                .item
                .as_ref()
                .iter()
                .any(|el| matches!(el, Element::Text(t) if &**t == "\n"))
        );
    }

    #[test]
    fn deep_marker_run_items_rejects_non_deep_items() {
        assert!(deep_marker_run_items(&[]).is_none());
        assert!(
            deep_marker_run_items(&[ListItem::SubList {
                element: Box::new(Element::LineBreak),
            }])
            .is_none()
        );
        assert!(
            deep_marker_run_items(&[native_list_item(vec![text!("ordinary")])]).is_none()
        );
    }

    #[test]
    fn split_mixed_deep_marker_list_keeps_regular_items() {
        assert!(split_mixed_deep_marker_list(text!("ordinary")).is_none());
        let split = split_mixed_deep_marker_list(bullet_list(vec![
            native_list_item(vec![text!("ordinary")]),
            deep_none_item(vec![text!("**deep**")]),
        ]))
        .unwrap();
        assert!(split.iter().any(|element| matches!(element,
            Element::List { items, .. }
                if items.iter().any(|item| matches!(item,
                    ListItem::Elements { elements, .. }
                        if elements.iter().any(|element| matches!(element, Element::Text(text) if text == "ordinary"))
                ))
        )));
        assert!(split.iter().any(|element| matches!(element,
            Element::Container(container)
                if container.elements().iter().any(|element| matches!(element, Element::Text(text) if text == "**deep**"))
        )));
    }

    #[test]
    fn split_mixed_deep_marker_list_empty_paragraph_branches() {
        let nested = bullet_list(vec![native_list_item(vec![text!("child")])]);
        let deep = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![deep_none_item(vec![
                text!("**deep**"),
                nested.clone(),
                nested,
            ])]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        assert!(split_mixed_deep_marker_list(deep).is_some());
    }

    #[test]
    fn b5_escaped_and_li_residual_helpers() {
        let success = b5_escaped_parse_success(vec![text!("x"), text!("y")], Vec::new());
        assert!(!success.paragraph_safe);
        assert_eq!(
            success.paragraph_split,
            Some(vec![(2, false, ParagraphSplitKind::Paragraph)])
        );
        assert_eq!(success.item.as_ref(), &[text!("x"), text!("y")]);

        let mut result = Vec::new();
        let mut attrs = Some(AttributeMap::new());
        push_li_residual_item(&mut result, vec![text!("tail")], &mut attrs, false, false);
        assert!(attrs.is_none());
        assert_eq!(result.len(), 1);
        assert!(matches!(
            &result[0],
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements,
                ..
            })) if elements.as_slice() == [text!("tail")]
        ));

        push_li_residual_item(
            &mut result,
            vec![Element::LineBreak, text!("more")],
            &mut attrs,
            false,
            true,
        );
        assert!(matches!(
            &result[0],
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements,
                ..
            })) if elements.as_slice() == [text!("tail"), Element::LineBreak, text!("more")]
        ));
    }

    #[test]
    fn wikidot_li_swallowed_and_tail_helpers() {
        let mut empty = Vec::new();
        prepend_wikidot_swallowed_block_break(&mut empty);
        assert_eq!(empty, vec![Element::LineBreak]);

        let mut nonempty = vec![text!("x")];
        prepend_wikidot_swallowed_block_break(&mut nonempty);
        assert_eq!(nonempty, vec![Element::LineBreak, text!("x")]);

        let mut tail = vec![text!("x"), Element::LineBreak];
        trim_wikidot_li_tail_and_fused_close(&mut tail, true, true);
        assert_eq!(tail, vec![text!("x"), text!("]")]);

        let mut unchanged = vec![text!("x"), Element::LineBreak];
        trim_wikidot_li_tail_and_fused_close(&mut unchanged, false, false);
        assert_eq!(unchanged, vec![text!("x"), Element::LineBreak]);
    }

    #[test]
    fn flatten_cross_li_and_trailing_blank_wrap_helpers() {
        let items = vec![
            ListItem::Elements {
                elements: Box::new(vec![text!("a")]),
                attributes: AttributeMap::new(),
            },
            ListItem::SubList {
                element: Box::new(text!("b")),
            },
        ];
        assert_eq!(
            flatten_cross_li_eject_items(items),
            vec![text!("a"), text!("b")]
        );
        assert!(!wikidot_li_trailing_blank_wraps(true, false, "[[/li]]"));
        assert!(!wikidot_li_trailing_blank_wraps(true, true, "[[/li]]"));
        assert!(wikidot_li_trailing_blank_wraps(
            true,
            false,
            "[[/ul]] \n\nmore"
        ));
    }

    #[test]
    fn literal_prefix_safe_or_break_and_deep_marker_helpers() {
        let mut elements = vec![text!(" "), text!("a"), text!(" ")];
        trim_literal_prefix_whitespace(&mut elements);
        assert_eq!(elements, vec![text!("a")]);

        assert!(element_is_safe_or_break(&text!("a")));
        assert!(element_is_safe_or_break(&Element::LineBreak));
        assert!(!element_is_safe_or_break(&Element::HorizontalRule));

        let wrapped = unwrap_deep_marker_run_list(vec![text!("x")], true);
        assert!(matches!(
            wrapped.as_slice(),
            [Element::Container(c)]
                if c.ctype() == ContainerType::Paragraph && c.elements() == [text!("x")]
        ));
        assert_eq!(
            unwrap_deep_marker_run_list(vec![text!("x")], false),
            vec![text!("x")]
        );
    }

    #[test]
    fn single_nl_followed_by_tabview_steps_past_head_whitespace() {
        let mut parser = leaked_wikidot_parser("\n[[tabview ]]\n");
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        assert!(wikidot_single_nl_followed_by_tabview(&parser));

        let page_info = PageInfo::dummy();
        let settings = settings();
        let source = "\n[[tabview  ]]\n";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            crate::parsing::ExtractedToken::new(Token::LineBreak, "\n", 0..1),
            crate::parsing::ExtractedToken::new(Token::LeftBlock, "[[", 1..3),
            crate::parsing::ExtractedToken::new(Token::Identifier, "tabview", 3..10),
            crate::parsing::ExtractedToken::new(Token::Whitespace, " ", 10..11),
            crate::parsing::ExtractedToken::new(Token::Whitespace, " ", 11..12),
            crate::parsing::ExtractedToken::new(Token::RightBlock, "]]", 12..14),
            crate::parsing::ExtractedToken::new(Token::LineBreak, "\n", 14..15),
            crate::parsing::ExtractedToken::new(Token::InputEnd, "", 15..15),
        ]);
        let mut two_ws = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_single_nl_followed_by_tabview(&two_ws));
        let _ = two_ws.step();
    }

    #[test]
    fn list_parse_batch50_zero_progress_colon_tail() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n:k : v";
        let base = crate::tokenize(source);
        let colon_pos = source.find(":k").unwrap();
        let mut tokens = Vec::new();
        for tok in base.tokens() {
            if tok.span_start() == colon_pos + 1 {
                tokens.push(crate::parsing::ExtractedToken::new(
                    Token::Whitespace,
                    "",
                    (colon_pos + 1)..(colon_pos + 1),
                ));
            }
            tokens.push(tok.clone());
        }
        let tokenization = base.with_tokens(tokens);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(matches!(
            tree.elements.as_slice(),
            [
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                },
                Element::Text(nl),
                Element::Text(colon),
                Element::Container(_),
            ] if nl.as_ref() == "\n" && colon.as_ref() == ":"
        ));
    }

    #[test]
    fn optional_pipe_linebreak_handles_present_and_absent_tokens() {
        let mut with_break = leaked_wikidot_parser("\nx");
        while with_break.current().token != Token::LineBreak
            && with_break.current().token != Token::InputEnd
        {
            with_break.step().unwrap();
        }
        assert_eq!(with_break.current().token, Token::LineBreak);
        step_past_optional_pipe_linebreak(&mut with_break);
        assert_ne!(with_break.current().token, Token::LineBreak);
        assert!(with_break.current().span_start() > 0);

        let mut without_break = leaked_wikidot_parser("x");
        while without_break.current().token == Token::InputStart {
            without_break.step().unwrap();
        }
        let token = without_break.current().token;
        assert_ne!(token, Token::LineBreak);
        step_past_optional_pipe_linebreak(&mut without_break);
        assert_eq!(without_break.current().token, token);
    }

    #[test]
    fn absent_pipe_table_result_keeps_parser_and_table_unchanged() {
        let mut parser = leaked_wikidot_parser("x");
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::ListItem);
        let sub = (&*wrap).clone();
        let mut table = crate::tree::Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        };
        let mut attributes = AttributeMap::new();
        let mut wikidot_unclosed = false;
        let mut errors = Vec::new();

        assert!(!apply_pipe_table_result(
            None,
            &mut wrap,
            &sub,
            &mut table,
            &mut attributes,
            &mut wikidot_unclosed,
            &mut errors,
        ));

        assert!(table.rows.is_empty());
        assert!(attributes.get().is_empty());
        assert!(!wikidot_unclosed);
        assert!(errors.is_empty());
        assert_eq!(wrap.current().span_start(), sub.current().span_start());
    }

    #[test]
    fn append_pipe_table_rows_on_empty_destination_keeps_following_rows() {
        let mut table = crate::tree::Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        };
        let mut first_attributes = AttributeMap::new();
        first_attributes.insert("id", Cow::Borrowed("first"));
        let mut second_attributes = AttributeMap::new();
        second_attributes.insert("id", Cow::Borrowed("second"));
        let first = crate::tree::TableRow {
            attributes: first_attributes,
            cells: Vec::new(),
        };
        let second = crate::tree::TableRow {
            attributes: second_attributes,
            cells: Vec::new(),
        };

        append_pipe_table_rows(&mut table, vec![first, second.clone()].into_iter());

        assert_eq!(table.rows, vec![second]);
    }

    #[test]
    fn finish_empty_explicit_list_handles_b5_escaped() {
        let mut parser = leaked_wikidot_parser("x");
        let mut wrap = ParserWrap::new(&mut parser, AcceptsPartial::None);
        let ctx = ExplicitListContext {
            block_rule: &crate::parsing::rule::impls::block::blocks::BLOCK_UL,
            list_type: ListType::Bullet,
            name: "ul",
            opener_start: 0,
            flag_score: false,
            in_head: false,
            nested: false,
            in_item_body_block: false,
            wikidot: true,
            never_close: false,
            is_list_container: true,
        };
        let attrs = AttributeMap::new();
        let result = finish_empty_explicit_list(
            Some(vec![text!("escaped")]),
            &mut wrap,
            &ctx,
            &attrs,
            0,
            false,
            false,
            Vec::new(),
        );
        assert!(result.is_ok());
    }
}
