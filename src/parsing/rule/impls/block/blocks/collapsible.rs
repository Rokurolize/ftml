/*
 * parsing/rule/impls/block/blocks/collapsible.rs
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

use super::prelude::*;
use super::{
    consume_wikidot_flat_head_break, drop_wikidot_trailing_vanish_breaks,
    merge_adjacent_native_lists, restore_crossed_li_terminated_body_break,
    trim_wikidot_trailing_explicit_list_break,
    unwrap_wikidot_paragraph_after_explicit_list, wikidot_block_pair_for_block_head_byte,
    wikidot_flat_pair_for_head,
};
use crate::parsing::condition::ParseCondition;
use crate::parsing::consume::consume;
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::parsing::rule::impls::RULE_BLOCK;
use crate::parsing::rule::impls::block::parser::BlockBodyStart;
use crate::parsing::{ParseError, ParseErrorKind};
use crate::tree::{
    AttributeMap, Container, ContainerType, PartialElement,
    WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER, WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER,
    WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER,
    WIKIDOT_HEADING_COLLAPSIBLE_TAIL_PARAGRAPH_MARKER, WikidotBlockShell,
};
use std::borrow::Cow;

pub const BLOCK_COLLAPSIBLE: BlockRule = BlockRule {
    kind: BlockKind::Collapsible,
    name: "block-collapsible",
    accepts_names: &["collapsible"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn,
};

pub(crate) struct CollapsibleHead<'t> {
    attributes: AttributeMap<'t>,
    start_open: bool,
    show_text: Option<Cow<'t, str>>,
    hide_text: Option<Cow<'t, str>>,
    show_top: bool,
    show_bottom: bool,
}

impl<'t> CollapsibleHead<'t> {
    pub(crate) fn show_text(&self) -> Option<&str> {
        self.show_text.as_deref()
    }

    pub(crate) fn hide_text(&self) -> Option<&str> {
        self.hide_text.as_deref()
    }

    pub(crate) fn into_element(self, elements: Vec<Element<'t>>) -> Element<'t> {
        self.into_element_with_unfolded_tail(elements, None)
    }

    fn into_element_with_unfolded_tail(
        self,
        elements: Vec<Element<'t>>,
        unfolded_tail_start: Option<usize>,
    ) -> Element<'t> {
        Element::Collapsible {
            elements,
            unfolded_tail_start,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: self.attributes,
            start_open: self.start_open,
            show_text: self.show_text,
            hide_text: self.hide_text,
            show_top: self.show_top,
            show_bottom: self.show_bottom,
        }
    }
}

pub(crate) fn parse_collapsible_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    in_head: bool,
) -> Result<(CollapsibleHead<'t>, BlockBodyStart), ParseError>
where
    'r: 't,
{
    let (mut arguments, body_start) =
        parser.get_head_map_with_body_start_wikidot(&BLOCK_COLLAPSIBLE, in_head)?;
    let show_text = wikidot_collapsible_label(&mut arguments, "show");
    let hide_text = wikidot_collapsible_label(&mut arguments, "hide");
    let start_open = if parser.settings().layout.legacy() {
        matches!(arguments.get("folded").as_deref(), Some("no" | "false"))
    } else {
        !arguments.get_bool(parser, "folded")?.unwrap_or(true)
    };
    let HideLocation {
        show_top,
        show_bottom,
    } = match arguments.get("hideLocation") {
        Some(value) => parse_hide_location(&value, parser)?,
        None => HideLocation::TOP,
    };
    let attributes = arguments.to_attribute_map(parser.settings());
    assert_block_name(&BLOCK_COLLAPSIBLE, name);

    Ok((
        CollapsibleHead {
            attributes,
            start_open,
            show_text,
            hide_text,
            show_top,
            show_bottom,
        },
        body_start,
    ))
}

fn wikidot_reopen_body_paragraphs<'t>(body: Vec<Element<'t>>) -> Vec<Element<'t>> {
    if body.is_empty() {
        return body;
    }
    let inline_only = body.iter().all(|element| {
        element.paragraph_safe()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
    });
    if !inline_only {
        return body;
    }
    vec![Element::Container(Container::new(
        ContainerType::Paragraph,
        body,
        AttributeMap::new(),
    ))]
}

/// The rest of the heading line after a same-line collapsible closer. Live
/// keeps it in the heading's trailing run and the terminating break starts the
/// next line as a fresh chunk, so the break is consumed rather than rendered.
fn collect_wikidot_heading_line_tail_after_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Vec<Element<'t>>> {
    let mut elements = Vec::new();
    while parser.current().token == Token::Whitespace {
        parser.step()?;
    }
    if matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        return Ok(crate::parsing::ParseSuccess::new(
            elements,
            Vec::new(),
            false,
        ));
    }
    let line_end = parser
        .wikidot_heading_line_range(parser.current().span.start)
        .map(|(_, end)| end)
        .unwrap_or_else(|| parser.full_text().inner().len());
    let conditions = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
        ParseCondition::AtSourceByte(line_end),
    ];
    let collected = crate::parsing::collect::collect_consume_before(
        parser,
        RULE_BLOCK,
        &conditions,
        &[],
        None,
    );
    let ((mut tail, _last), errors, _) = collected?.into();
    elements.append(&mut tail);
    if parser.current().token == Token::LineBreak {
        parser.step()?;
    }
    Ok(crate::parsing::ParseSuccess::new(elements, errors, false))
}

/// The body collected after a heading-line collapsible head is an ordinary
/// paragraph chunk in live: the heading line ends at the head, so its paragraph
/// must not merge into the heading's trailing run. The first paragraph carries
/// a lowering-only marker (stripped when rendered).
fn wikidot_heading_collapsible_body<'t>(body: Vec<Element<'t>>) -> Vec<Element<'t>> {
    let mut body = wikidot_reopen_body_paragraphs(body);
    if let Some(Element::Container(container)) = body.first_mut()
        && container.ctype() == ContainerType::Paragraph
    {
        container
            .attributes_mut()
            .insert(WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER, cow!(""));
    }
    body
}

fn collect_wikidot_heading_line_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
) -> ParseResult<'r, 't, Vec<Element<'t>>> {
    let mut elements = Vec::new();
    while parser.current().token == Token::Whitespace {
        parser.step()?;
    }
    if matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        return Ok(crate::parsing::ParseSuccess::new(
            elements,
            Vec::new(),
            false,
        ));
    }
    let current = parser.current().span.start;
    let line_end = parser
        .wikidot_heading_line_range(opener_start)
        .map(|(_, end)| end)
        .unwrap_or_else(|| parser.full_text().inner().len());
    let closer = parser
        .wikidot_heading_flat_closers(current)
        .first()
        .map(|(byte, _, _)| *byte);
    let stop = closer.unwrap_or(line_end);
    let conditions = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
        ParseCondition::AtSourceByte(stop),
    ];
    parser.set_wikidot_heading_line_tail(true);
    let collected = crate::parsing::collect::collect_consume_before(
        parser,
        RULE_BLOCK,
        &conditions,
        &[],
        None,
    );
    parser.set_wikidot_heading_line_tail(false);
    let ((mut tail, _last), errors, _) = collected?.into();
    if closer.is_some() {
        if !tail.is_empty() {
            tail = vec![Element::Container(Container::new(
                ContainerType::Paragraph,
                tail,
                AttributeMap::new(),
            ))];
        }
    } else if parser.current().token == Token::LineBreak {
        parser.step()?;
    }
    elements.extend(tail);
    Ok(crate::parsing::ParseSuccess::new(elements, errors, false))
}

/// Live renders an empty label when the head value evaluated to empty through
/// raw inline markup, and the default label for an authored empty value.
fn wikidot_collapsible_label<'t>(
    arguments: &mut Arguments<'t>,
    key: &'t str,
) -> Option<std::borrow::Cow<'t, str>> {
    let explicit_empty = arguments.is_explicit_empty(key);
    let value = arguments.get(key);
    if explicit_empty {
        Some(std::borrow::Cow::Borrowed(
            crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER,
        ))
    } else {
        value
    }
}

fn quoted_list_item_holds_only_this_collapsible(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    if !parser.settings().layout.legacy() || parser.native_blockquote_depth().is_none() {
        return false;
    }
    let source = parser.full_text().inner();
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let (_, rest) =
        crate::preproc::quote_depth_and_body(&source[line_start..opener_start]);
    if rest.trim() != "*" && rest.trim() != "#" {
        return false;
    }
    source[opener_start..].lines().skip(1).any(|line| {
        let (_, body) = crate::preproc::quote_depth_and_body(line);
        let body = body.trim();
        let body = if body.starts_with('*') || body.starts_with('#') {
            body[1..].trim_start_matches([' ', '\t'])
        } else {
            body
        };
        body.to_ascii_lowercase().starts_with("[[/collapsible]]")
    })
}

fn wikidot_collapsible_closer_is_bare(source: &str, byte: usize) -> bool {
    const CLOSER: &[u8] = b"[[/collapsible]]";
    source
        .as_bytes()
        .get(byte..byte.saturating_add(CLOSER.len()))
        .is_some_and(|slice| slice.eq_ignore_ascii_case(CLOSER))
}

fn wikidot_collapsible_close_crosses_footnote(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let Some(head_end) = source[opener_start..]
        .find("]]")
        .map(|at| opener_start + at + 2)
    else {
        return false;
    };
    let lowered = source.to_ascii_lowercase();
    let Some(close_at) = lowered[head_end..]
        .find("[[/collapsible]]")
        .map(|at| head_end + at)
    else {
        return false;
    };
    let after_head = &lowered[head_end..close_at];
    let after_close = &lowered[close_at + "[[/collapsible]]".len()..];
    let before = &lowered[..opener_start];
    if let Some(open_at) = before.rfind("[[footnote") {
        return before[open_at..].ends_with("]]")
            && (after_head == "[[/footnote]]"
                || after_head.is_empty() && after_close.starts_with("[[/footnote]]"));
    }
    after_head == "[[footnote]]" && after_close.starts_with("[[/footnote]]")
}

fn wikidot_crossed_inline_bare_div_close(
    parser: &Parser<'_, '_>,
    opener_start: usize,
    body_start_byte: usize,
) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let Some(pair) = parser.wikidot_block_pair_at_head_byte(opener_start) else {
        return false;
    };
    pair.kind == WikidotBlockKind::Collapsible
        && crate::parsing::wikidot_block_shapes::wikidot_crossed_inline_bare_div_close_in_body(
            parser.full_text().inner(),
            body_start_byte,
            pair.closer_byte,
        )
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing collapsible block (in-head {in_head})");
    assert!(!flag_star, "Collapsible doesn't allow star flag");
    assert!(!flag_score, "Collapsible doesn't allow score flag");
    assert_block_name(&BLOCK_COLLAPSIBLE, name);

    if parser.settings().layout.legacy() && parser.in_wikidot_heading_line_tail() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && let Some(pair) = wikidot_block_pair_for_block_head_byte(parser, opener_start)
        && pair.kind == WikidotBlockKind::Collapsible
    {
        let (crossed_div, wrapped_center) = parser
            .wikidot_outer_div_still_open_at_collapsible_close(
                pair.head_byte,
                pair.closer_byte,
            );
        if !wikidot_collapsible_closer_is_bare(
            parser.full_text().inner(),
            pair.closer_byte,
        ) || crossed_div && !pair.flat
            || wrapped_center
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }

    // L85: the dispatcher consumes the head and any trailing spaces before
    // entry, so capture the head-end line break position now; live keeps a
    // break for trailing spaces after a collapsible head (z-head-trail-space-c).
    let wikidot_head_break_at =
        (parser.current().token == Token::LineBreak).then(|| parser.current().span.start);
    let before_head_break = parser.clone();
    let (head, mut body_start) = parse_collapsible_head(parser, name, in_head)?;
    // L85: detect trailing spaces after the head from source: the head-end
    // line break directly preceded by spaces means live emits a break inside
    // the opening paragraph (z-head-trail-space-c).
    let mut wikidot_trailing_space_break = parser.settings().layout.legacy()
        && body_start == BlockBodyStart::NextPhysicalLine
        && wikidot_head_break_at.is_some_and(|break_at| {
            let source = parser.full_text().inner().as_bytes();
            let mut i = break_at;
            while i > 0 && matches!(source[i - 1], b' ' | b'\t') {
                i -= 1;
            }
            i < break_at && i >= 2 && source[i - 2] == b']' && source[i - 1] == b']'
        });

    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && let Some((reopen_head, reopen_heading)) = parser.take_wikidot_heading_reopen()
        && reopen_head == opener_start
    {
        let label_empty = reopen_heading.label_empty;
        let reopen_label_had_trailing_space = reopen_heading.label_had_trailing_space;
        let shell = WikidotBlockShell::Collapsible {
            head: opener_start,
            start_open: head.start_open,
            show_text: head.show_text,
            hide_text: head.hide_text,
            show_top: head.show_top,
            show_bottom: head.show_bottom,
            reopen_heading: Some(reopen_heading),
            outer_close_eof: false,
        };
        let mut elements =
            vec![Element::Partial(PartialElement::WikidotBlockOpen(shell))];
        let current = parser.current().span.start;
        let source = parser.full_text().inner();
        let same_line_closer = parser
            .wikidot_heading_pair_same_line_closer(opener_start)
            .or_else(|| {
                parser
                    .wikidot_heading_flat_closers(current)
                    .first()
                    .map(|(byte, _, _)| *byte)
                    .filter(|&byte| !source[opener_start..byte].contains('\n'))
            });
        let mut errors = Vec::new();
        let close = Element::Partial(PartialElement::WikidotBlockClose(
            crate::tree::WikidotBlockCloseKind::Collapsible { head: opener_start },
        ));
        if let Some(stop) = same_line_closer {
            let conditions = [
                ParseCondition::current(Token::LineBreak),
                ParseCondition::current(Token::ParagraphBreak),
                ParseCondition::current(Token::InputEnd),
                ParseCondition::AtSourceByte(stop),
            ];
            parser.set_wikidot_heading_line_tail(true);
            let collected = crate::parsing::collect::collect_consume_before(
                parser,
                RULE_BLOCK,
                &conditions,
                &[],
                None,
            );
            parser.set_wikidot_heading_line_tail(false);
            let ((body, _last), mut collected_errors, _) = collected?.into();
            errors.append(&mut collected_errors);
            let mut closer = parser.clone();
            if closer.get_end_block().is_ok() {
                parser.update(&closer);
            }
            // The rest of the heading line is the tail of the ended heading
            // line: live renders it in the heading wrapper span and the next
            // source line starts a fresh paragraph chunk, so consume the
            // line break here.
            let (line_tail, mut line_tail_errors, _) =
                collect_wikidot_heading_line_tail_after_close(parser)?.into();
            errors.append(&mut line_tail_errors);
            elements.push(Element::Partial(
                PartialElement::WikidotCollapsibleHeadingEnd,
            ));
            let mut body_elements = wikidot_heading_collapsible_body(body);
            if line_tail.is_empty()
                && let Some(Element::Container(container)) = body_elements.first_mut()
                && container.ctype() == ContainerType::Paragraph
            {
                container
                    .attributes_mut()
                    .insert(WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER, cow!(""));
            }
            elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                body_elements,
            )));
            elements.push(close);
            if line_tail.is_empty() {
                elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                    line_tail,
                )));
            } else {
                let mut tail_attributes = AttributeMap::new();
                tail_attributes.insert(WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER, cow!(""));
                elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                    vec![Element::Container(Container::new(
                        ContainerType::Paragraph,
                        line_tail,
                        tail_attributes,
                    ))],
                )));
            }
            return ok!(false; Elements::Multiple(elements), errors);
        }

        let immediate_heading_close = parser
            .wikidot_block_pair_at_head_byte(opener_start)
            .is_some_and(|pair| {
                if pair.kind != WikidotBlockKind::Collapsible
                    || !parser.wikidot_pair_closer_on_heading_line(&pair)
                {
                    return false;
                }
                let source = parser.full_text().inner();
                let Some((_, head_line_end)) =
                    parser.wikidot_heading_line_range(opener_start)
                else {
                    return false;
                };
                let close_line_start = source[..pair.closer_byte]
                    .rfind('\n')
                    .map_or(0, |offset| offset + 1);
                close_line_start == head_line_end + 1
            });
        if immediate_heading_close {
            let Some((_, head_line_end)) =
                parser.wikidot_heading_line_range(opener_start)
            else {
                unreachable!("immediate heading close requires a heading line");
            };
            let conditions = [
                ParseCondition::current(Token::LineBreak),
                ParseCondition::current(Token::ParagraphBreak),
                ParseCondition::current(Token::InputEnd),
                ParseCondition::AtSourceByte(head_line_end),
            ];
            parser.set_wikidot_heading_line_tail(true);
            let collected = crate::parsing::collect::collect_consume_before(
                parser,
                RULE_BLOCK,
                &conditions,
                &[],
                None,
            );
            parser.set_wikidot_heading_line_tail(false);
            let ((body, _last), mut collected_errors, _) = collected?.into();
            errors.append(&mut collected_errors);
            if parser.current().token == Token::LineBreak {
                parser.step()?;
            }
            if label_empty {
                elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                    body,
                )));
                elements.push(Element::Partial(
                    PartialElement::WikidotCollapsibleHeadingEnd,
                ));
            } else {
                elements.push(Element::Partial(
                    PartialElement::WikidotCollapsibleHeadingEnd,
                ));
                let mut body_elements = wikidot_heading_collapsible_body(body);
                if let Some(Element::Container(container)) = body_elements.first_mut()
                    && container.ctype() == ContainerType::Paragraph
                {
                    container
                        .attributes_mut()
                        .insert(WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER, cow!(""));
                }
                elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                    body_elements,
                )));
            }
            elements.push(close);
            return ok!(false; Elements::Multiple(elements), errors);
        }

        let tail = collect_wikidot_heading_line_tail(parser, opener_start)?;
        let tail_inside_heading = label_empty || reopen_label_had_trailing_space;
        if tail_inside_heading {
            if !tail.item.is_empty() {
                elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                    tail.item,
                )));
            }
            elements.push(Element::Partial(
                PartialElement::WikidotCollapsibleHeadingEnd,
            ));
        } else {
            elements.push(Element::Partial(
                PartialElement::WikidotCollapsibleHeadingEnd,
            ));
            if !tail.item.is_empty() {
                let mut tail_attributes = AttributeMap::new();
                tail_attributes
                    .insert(WIKIDOT_HEADING_COLLAPSIBLE_TAIL_PARAGRAPH_MARKER, cow!(""));
                elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                    vec![Element::Container(Container::new(
                        ContainerType::Paragraph,
                        tail.item,
                        tail_attributes,
                    ))],
                )));
            }
        }
        if let Some(pair) = wikidot_flat_pair_for_head(parser, opener_start)
            && pair.kind == WikidotBlockKind::Collapsible
        {
            return ok!(false; Elements::Multiple(elements), errors);
        }
        let previous_context = parser.in_wikidot_collapsible();
        parser.set_in_wikidot_collapsible(true);
        let body = parser.get_body_elements_with_literal_quote_context(
            &BLOCK_COLLAPSIBLE,
            true,
            BlockBodyStart::NextPhysicalLine,
            Some(opener_start),
        );
        parser.set_in_wikidot_collapsible(previous_context);
        let (body_elements, mut body_errors, _) = body?.into();
        errors.append(&mut body_errors);
        elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
            wikidot_heading_collapsible_body(body_elements),
        )));
        elements.push(close);
        return ok!(false; Elements::Multiple(elements), errors);
    }

    if let Some(pair) = wikidot_flat_pair_for_head(parser, opener_start)
        && pair.kind == WikidotBlockKind::Collapsible
    {
        consume_wikidot_flat_head_break(parser, true)?;
        let shell = WikidotBlockShell::Collapsible {
            head: opener_start,
            start_open: head.start_open,
            show_text: head.show_text,
            hide_text: head.hide_text,
            show_top: head.show_top,
            show_bottom: head.show_bottom,
            reopen_heading: None,
            outer_close_eof: parser.wikidot_pair_closer_on_heading_line(&pair),
        };
        return ok!(Element::Partial(PartialElement::WikidotBlockOpen(shell)));
    }
    // First-fit binding: a scan-seen head with a visible same-kind closer
    // after it lost that closer to an outer opener and must stay literal.
    // Scan-blind heads (zoned closers, dropped arguments) and truly unclosed
    // heads fall through to the legacy path, which already fails unclosed.
    if parser.settings().layout.legacy()
        && parser
            .wikidot_block_pair_at_head_byte(opener_start)
            .is_none()
        && !wikidot_collapsible_close_crosses_footnote(parser, opener_start)
        && (parser.discarding_hidden_body()
            || parser.wikidot_scan_shows_stolen_head(
                WikidotBlockKind::Collapsible,
                opener_start,
            )
            // d446-neighbors: a collapsible head inside a list item body with
            // no `[[/collapsible]]` anywhere after it stays literal on live
            // (u13); the legacy body path would otherwise form a block ending
            // at the item boundary. Scan-blind zoned closers still fall through.
            || (parser.wikidot_li_collect_top().is_some()
                && !parser.has_body_end_block(&BLOCK_COLLAPSIBLE)))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let previous_collapsible_context = parser.in_wikidot_collapsible();
    if parser.settings().layout.legacy() {
        parser.set_in_wikidot_collapsible(true);
    }
    // REFCORR172 (#367): when `in_head` is true, `parse_collapsible_head`
    // stops right after `]]`, leaving trailing horizontal whitespace and the
    // head-end line break unconsumed. Consume them so the body starts on the
    // next physical line and retains the leading `<br />` inside the opening
    // paragraph (including inside an enclosing `[[size]]` span).
    if parser.settings().layout.legacy()
        && body_start == BlockBodyStart::Inline
        && parser.current().token == Token::Whitespace
    {
        let mut probe = parser.clone();
        while probe.current().token == Token::Whitespace {
            probe.step()?;
        }
        if probe.current().token == Token::LineBreak {
            probe.step()?;
            parser.update(&probe);
            body_start = BlockBodyStart::NextPhysicalLine;
            wikidot_trailing_space_break = true;
        }
    }
    // A collapsible that is the whole quoted list item does not take the
    // following items as its body. Live leaves the shell empty and consumes
    // the later `* [[/collapsible]]` line. The quote-depth scan never sees
    // that closer, because a bullet sits in front of it.
    if body_start == BlockBodyStart::NextPhysicalLine
        && quoted_list_item_holds_only_this_collapsible(parser, opener_start)
    {
        let mut probe = before_head_break;
        while !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            if probe.step().is_err() {
                break;
            }
        }
        parser.update(&probe);
        parser.set_pending_wikidot_collapsible_closer(true);
        parser.set_in_wikidot_collapsible(previous_collapsible_context);
        return ok!(false; head.into_element(Vec::new()));
    }
    let in_quote_rows = parser.in_native_blockquote_line();
    let body_start_byte = parser.current().span.start;
    let borrowed_quote_rows = parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_some()
        && parser.quote_body_cursor().is_none()
        && parser.in_wikidot_div_body();
    let inline_pipe_table = parser.settings().layout.legacy()
        && body_start == BlockBodyStart::Inline
        && matches!(
            parser.current().token,
            Token::TableColumn
                | Token::TableColumnTitle
                | Token::TableColumnCenter
                | Token::TableColumnRight
        );
    // Live Wikidot re-parses the collapsible body as its own chunk, so a
    // native list or definition list starting on the opener line is at a
    // line start there even though the block head precedes it physically.
    let inline_list_start = parser.settings().layout.legacy()
        && body_start == BlockBodyStart::Inline
        && matches!(
            parser.current().token,
            Token::BulletItem | Token::NumberedItem | Token::Colon
        );
    let mark_inline_start = inline_pipe_table || inline_list_start;
    let body = if borrowed_quote_rows {
        let saved_depth = parser.native_blockquote_depth();
        parser.set_native_blockquote_depth(None);
        if mark_inline_start {
            parser.mark_virtual_start_of_line();
        }
        let collected = parser.get_body_elements(&BLOCK_COLLAPSIBLE, true);
        parser.set_native_blockquote_depth(saved_depth);
        collected
    } else if inline_pipe_table
        && parser.native_blockquote_depth().is_some()
        && parser.has_body_end_block_on_line(&BLOCK_COLLAPSIBLE)
    {
        let saved_depth = parser.native_blockquote_depth();
        parser.set_native_blockquote_depth(None);
        parser.mark_virtual_start_of_line();
        let collected = parser.get_body_elements(&BLOCK_COLLAPSIBLE, true);
        parser.set_native_blockquote_depth(saved_depth);
        collected
    } else {
        if mark_inline_start {
            parser.mark_virtual_start_of_line();
        }
        parser.get_body_elements_with_literal_quote_context(
            &BLOCK_COLLAPSIBLE,
            true,
            body_start,
            Some(opener_start),
        )
    };
    let body = match body {
        Ok(body) => body,
        Err(error) => {
            parser.set_in_wikidot_collapsible(previous_collapsible_context);
            return Err(error);
        }
    };
    let (mut elements, mut errors, _) = body.into();
    if borrowed_quote_rows
        && elements.len() == 1
        && matches!(
            elements.first(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Blockquote
        )
        && let Some(Element::Container(mut container)) = elements.pop()
    {
        elements.append(container.elements_mut());
    }
    if parser.settings().layout.legacy() && in_quote_rows {
        merge_adjacent_native_lists(&mut elements);
    }
    if wikidot_trailing_space_break && !elements.is_empty() {
        // L85: live keeps the trailing-space break inside the opening
        // paragraph (z-head-trail-space-c), not before the content.
        if let Some(Element::Container(container)) = elements.first_mut()
            && container.ctype() == ContainerType::Paragraph
        {
            container.elements_mut().insert(0, Element::LineBreak);
        } else {
            elements.insert(0, Element::LineBreak);
        }
    }
    let mut unfolded_tail_start = if parser.take_wikidot_collapsible_content_closed() {
        let tail_start = elements.len();
        let tail = parser.get_body_elements_with_literal_quote_context(
            &BLOCK_COLLAPSIBLE,
            true,
            BlockBodyStart::NextPhysicalLine,
            Some(opener_start),
        );
        let tail = match tail {
            Ok(tail) => tail,
            Err(error) => {
                parser.set_in_wikidot_collapsible(previous_collapsible_context);
                return Err(error);
            }
        };
        let (tail, tail_errors, _) = tail.into();
        errors.extend(tail_errors);
        elements.extend(prepare_wikidot_unfolded_tail(tail));
        Some(tail_start)
    } else {
        None
    };
    if unfolded_tail_start.is_none()
        && parser.settings().layout.legacy()
        && let Some(index) =
            crate::parsing::rule::impls::keep_wikidot_row_suffix(parser, &mut elements)
    {
        let suffix_follows_align =
            elements.get(index.wrapping_sub(1)).is_some_and(|element| {
                matches!(
                    element,
                    Element::Container(container)
                        if matches!(container.ctype(), ContainerType::Align(_))
                )
            });
        if !suffix_follows_align {
            unfolded_tail_start = Some(index);
        }
    }
    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_COLLAPSIBLE);
    parser.set_in_wikidot_collapsible(previous_collapsible_context);
    if parser.settings().layout.legacy() {
        if super::wikidot_block_close_was_on_centered_line(parser, "[[/collapsible]]") {
            elements.push(super::wikidot_empty_centered_paragraph());
        }
        restore_crossed_li_terminated_body_break(parser, opener_start, &mut elements);
        trim_wikidot_trailing_explicit_list_break(&mut elements);
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        unwrap_wikidot_paragraph_after_explicit_list(&mut elements);
    }
    if parser.settings().layout.legacy()
        && parser.pending_wikidot_collapsible_closer()
        && parser.current().token == Token::LineBreak
    {
        parser.step()?;
    }

    let crossed_inline_bare_div_close =
        wikidot_crossed_inline_bare_div_close(parser, opener_start, body_start_byte);
    let inline_quote_body = parser.settings().layout.legacy()
        && in_quote_rows
        && body_start == BlockBodyStart::Inline
        && elements.is_empty();
    let mut collected_suffix = Vec::new();
    if inline_quote_body
        && parser.native_blockquote_depth().is_some()
        && !parser.start_of_line()
        && !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        )
    {
        let mut paragraph_safe = true;
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            collected_suffix
                .extend(consume(parser)?.chain(&mut errors, &mut paragraph_safe));
        }
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        if matches!(
            collected_suffix.first(),
            Some(Element::Text(text)) if text.as_ref() == "\n"
        ) {
            collected_suffix.remove(0);
        }
    }
    if collected_suffix.len() == 1
        && matches!(collected_suffix.first(), Some(Element::Text(_)))
    {
        let body = std::mem::take(&mut collected_suffix);
        elements = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            body,
            AttributeMap::new(),
        ))];
    }

    let mut element = head.into_element_with_unfolded_tail(elements, unfolded_tail_start);
    if parser.settings().layout.legacy()
        && let Element::Collapsible {
            show_bottom: true,
            elements,
            wikidot_bottom_label_spans,
            ..
        } = &mut element
        && wikidot_collapsible_body_completes_span_scope(elements)
    {
        *wikidot_bottom_label_spans = Some(Vec::new());
    }
    if crossed_inline_bare_div_close
        && let Element::Collapsible { attributes, .. } = &mut element
    {
        attributes.insert_raw(
            std::borrow::Cow::Borrowed(
                crate::tree::WIKIDOT_COLLAPSIBLE_CROSSED_DIV_MARKER,
            ),
            std::borrow::Cow::Borrowed(""),
        );
    }

    let crossed_sibling_li_list = if parser.settings().layout.legacy()
        && collected_suffix.is_empty()
        && !fused_close
        && let Element::Collapsible { elements, .. } = &element
    {
        match super::note::try_consume_wikidot_crossed_ol_sibling_li(
            parser,
            "collapsible",
            elements,
        )? {
            Some(found) => Some(found),
            None => super::note::try_consume_wikidot_crossed_li_body_tail(
                parser,
                "collapsible",
                "[[/collapsible]]",
                elements,
            )?,
        }
    } else {
        None
    };

    let mut output = vec![element];
    if let Some((sibling_elements, extra_errors)) = crossed_sibling_li_list {
        errors.extend(extra_errors);
        output.extend(sibling_elements);
        return ok!(false; output, errors);
    }
    output.extend(collected_suffix);
    if fused_close {
        output.push(text!("]"));
    }
    if parser.take_wikidot_crossed_ol_tail_sentinel()? {
        output.push(super::wikidot_crossed_ol_tail_element());
        return ok!(false; output, errors);
    }
    if parser.take_wikidot_crossed_list_break_sentinel()? {
        // BRIEF-RM83 shape 2: see div.rs — the preprocessor keeps the
        // sentinel only where live keeps the post-frame break.
        output.push(Element::LineBreak);
        return ok!(false; output, errors);
    }
    if crossed_inline_bare_div_close
        && !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        )
    {
        let mut paragraph_safe = true;
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            let suffix = consume(parser)?.chain(&mut errors, &mut paragraph_safe);
            output.extend(suffix);
        }
    }
    if parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_some()
        && !parser.start_of_line()
        && !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        )
    {
        let mut paragraph_safe = true;
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            let suffix = consume(parser)?.chain(&mut errors, &mut paragraph_safe);
            output.extend(suffix);
        }
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
    }

    ok!(false; output, errors)
}

fn prepare_wikidot_unfolded_tail(mut elements: Vec<Element<'_>>) -> Vec<Element<'_>> {
    if let [Element::Container(container)] = elements.as_slice()
        && container.ctype() == crate::tree::ContainerType::Paragraph
    {
        elements = container.elements().to_vec();
    }
    elements.insert(0, Element::LineBreak);
    elements
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct HideLocation {
    pub(crate) show_top: bool,
    pub(crate) show_bottom: bool,
}

impl HideLocation {
    pub(crate) const TOP: Self = Self {
        show_top: true,
        show_bottom: false,
    };
    const BOTTOM: Self = Self {
        show_top: false,
        show_bottom: true,
    };
    const BOTH: Self = Self {
        show_top: true,
        show_bottom: true,
    };
    const NONE: Self = Self {
        show_top: false,
        show_bottom: false,
    };
}

pub(crate) fn parse_hide_location(
    s: &str,
    parser: &Parser,
) -> Result<HideLocation, ParseError> {
    if parser.settings().layout.legacy() {
        return Ok(match s {
            "bottom" => HideLocation::BOTTOM,
            "both" => HideLocation::BOTH,
            _ => HideLocation::TOP,
        });
    }

    const NAMES: [(&str, HideLocation); 6] = [
        ("top", HideLocation::TOP),
        ("side", HideLocation::TOP),
        ("bottom", HideLocation::BOTTOM),
        ("both", HideLocation::BOTH),
        ("neither", HideLocation::NONE),
        ("none", HideLocation::NONE),
    ];

    let s = s.trim();
    for &(name, value) in &NAMES {
        if name.eq_ignore_ascii_case(s) {
            return Ok(value);
        }
    }

    warn!("Unknown hideLocation argument '{s}'");
    Err(parser.make_err(ParseErrorKind::BlockMalformedArguments))
}

/// REFCORR242 (#641): when a Wikidot collapsible body completes a nested
/// `[[size]]` or `[[span]]` scope, `inline_scope`'s block-boundary drop retires
/// any outer `[[size]]`/`[[span]]` wrapper after the collapsible body, so the
/// bottom hide link renders without the outer span wrapper.
fn wikidot_collapsible_body_completes_span_scope(elements: &[Element<'_>]) -> bool {
    fn walk(
        elements: &[Element<'_>],
        saw_span_open: &mut bool,
        saw_size_open: &mut bool,
    ) -> bool {
        for element in elements {
            match element {
                Element::Container(c) if c.ctype() == ContainerType::Span => {
                    return true;
                }
                Element::Container(c) => {
                    if walk(c.elements(), saw_span_open, saw_size_open) {
                        return true;
                    }
                }
                Element::Partial(PartialElement::InlineSpanOpen(..)) => {
                    *saw_span_open = true;
                }
                Element::Partial(PartialElement::InlineSpanClose(_))
                    if *saw_span_open =>
                {
                    return true;
                }
                Element::Partial(PartialElement::InlineSizeOpen(..)) => {
                    *saw_size_open = true;
                }
                Element::Partial(PartialElement::InlineSizeClose(_))
                    if *saw_size_open =>
                {
                    return true;
                }
                _ => {}
            }
        }
        false
    }
    let mut saw_span_open = false;
    let mut saw_size_open = false;
    walk(elements, &mut saw_span_open, &mut saw_size_open)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender, text::TextRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn collapsible_hide_location_controls_visible_handles() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize(
            "[[collapsible folded=\"no\" hideLocation=\"both\"]]Body[[/collapsible]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        match tree.elements.as_slice() {
            [
                Element::Collapsible {
                    start_open,
                    show_top,
                    show_bottom,
                    ..
                },
            ] => {
                assert!(*start_open);
                assert!(*show_top);
                assert!(*show_bottom);
            }
            other => panic!("expected collapsible element, got {other:?}"),
        }

        let tokenization =
            crate::tokenize("[[collapsible hideLocation=\"side\"]]Body[[/collapsible]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("+&nbsp;show&nbsp;block"), "{html}");
        assert!(html.contains("–&nbsp;hide&nbsp;block"), "{html}");

        let (html, _, errors) =
            render("[[collapsible hideLocation=\"neither\"]]Body[[/collapsible]]");
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("–&nbsp;hide&nbsp;block"), "{html}");
    }

    fn render(input: &str) -> (String, String, Vec<ParseError>) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let text = TextRender.render(&tree, &page_info, &settings);
        (html, text, errors)
    }

    #[test]
    fn wikidot_crossed_collapsible_with_spaced_closer_stays_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "[[collapsible show=\"episode\" hide=\"close\"]]\n[[div class=\"content-panel\"]]\nbody\n[[/collapsible ]]\n[[/div]]\noutside\n",
            "> [[=]]\n> [[collapsible show=\"poetry\" hide=\"poetry\"]]\n> [[/=]]\n> originally written here\n> [[/collapsible ]]\noutside\n",
        ];
        for source in sources {
            let mut prepared = source.to_owned();
            crate::preprocess_for_layout(&mut prepared, settings.layout);
            let tokenization = crate::tokenize(&prepared);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(html.contains("[[collapsible show=&quot;"), "{html}");
            assert!(!html.contains("collapsible-block"), "{html}");
        }
    }

    #[test]
    fn wikidot_collapsible_uses_legacy_labels_and_drops_outer_attributes() {
        let (html, _, errors) = render(
            r#"[[collapsible id="hider" class="custom" style="color: teal" data-hider="yes"]]Body[[/collapsible]]"#,
        );

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("+&nbsp;show&nbsp;block"), "{html}");
        assert!(html.contains("–&nbsp;hide&nbsp;block"), "{html}");
        assert!(!html.contains("custom"), "{html}");
        assert!(!html.contains("hider"), "{html}");
        assert!(!html.contains("color: teal"), "{html}");
        assert!(!html.contains("data-hider"), "{html}");

        let (html, _, errors) =
            render(r#"[[collapsible show="" hide="close"]]Body[[/collapsible]]"#);
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("+&nbsp;show&nbsp;block"), "{html}");
    }

    #[test]
    fn quoted_multiline_collapsibles_remain_native_and_bounded() {
        let mut input = String::new();
        for index in 0..24 {
            input.push_str(&format!(
                concat!(
                    "> title-{0}\n",
                    "> [[collapsible show=\"show-{0}\" hide=\"hide-{0}\"]]\n",
                    "> \n",
                    "> body-{0}\n",
                    "> [[/collapsible]]\n",
                    "\n",
                ),
                index,
            ));
        }
        input.push_str("following-page-content\n");

        crate::reset_work();
        let (html, text, errors) = render(&input);
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 24);
        assert_eq!(html.matches("<blockquote>").count(), 24);
        assert!(html.contains("show-0"), "{html}");
        assert!(html.contains("hide-23"), "{html}");
        assert!(html.contains("body-0"), "{html}");
        assert!(html.contains("body-23"), "{html}");
        assert!(html.contains("following-page-content"), "{html}");
        assert!(!html.contains("[[collapsible"), "{html}");
        assert!(!html.contains("[[/collapsible]]"), "{html}");
        assert!(text.contains("body-0"), "{text}");
        assert!(text.contains("body-23"), "{text}");
    }

    #[test]
    fn continuous_unclosed_quoted_collapsibles_are_bounded() {
        let mut input = String::new();
        for index in 0..1024 {
            input.push_str(&format!(
                "> [[collapsible show=\"show-{index}\"]]\n> readable-{index}\n",
            ));
        }

        crate::reset_work();
        let (html, _, _) = render(&input);
        assert!(
            crate::work_within_quadratic_bound(64, 4096),
            "work {} exceeded quadratic bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 0);
        assert!(html.contains("[[collapsible"), "{html}");
        assert!(html.contains("readable-0"), "{html}");
        assert!(html.contains("readable-1023"), "{html}");
    }

    #[test]
    fn quoted_collapsible_keeps_inline_body_on_generic_path() {
        let input = concat!(
            "> [[collapsible show=\"show\" hide=\"hide\"]]inline body\n",
            "[[/collapsible]]\n",
            "following content\n",
        );
        let (html, _, errors) = render(input);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert!(html.contains("inline body"), "{html}");
        assert!(
            html.contains("</blockquote><br />\nfollowing content"),
            "{html}"
        );
        assert!(!html.contains("<p>following content</p>"), "{html}");
    }

    #[test]
    fn quoted_multiline_collapsible_allows_immediate_close_and_spaces() {
        let input = concat!(
            "> [[collapsible show=\"show\" hide=\"hide\"]]\n",
            "> [[/collapsible]]   \n",
            "> following quote\n",
        );
        let (html, _, errors) = render(input);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
        assert!(html.contains("following quote"), "{html}");
        assert!(!html.contains("[[/collapsible]]"), "{html}");
    }

    #[test]
    fn quoted_midline_close_stays_literal_until_standalone_close() {
        let input = concat!(
            "> [[collapsible show=\"show\"]]\n",
            "> before [[/collapsible]] stray\n",
            "> body after false close\n",
            "> [[/collapsible]]\n",
            "> following quote\n",
        );
        let (html, text, _errors) = render(input);

        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
        assert!(
            html.contains(
                r#"<div class="collapsible-block-content"><p>before</p></div>"#
            ),
            "{html}"
        );
        assert!(
            html.contains("stray<br />\nbody after false close"),
            "{html}"
        );
        assert!(html.contains("[[/collapsible]]<br />"), "{html}");
        assert!(html.contains("body after false close"), "{html}");
        assert!(html.contains("following quote"), "{html}");
        assert!(!text.contains("[[/collapsible]] stray"), "{text}");
        assert!(text.contains("[[/collapsible]]"), "{text}");
        assert!(text.contains("body after false close"), "{text}");
    }

    #[test]
    fn quoted_close_with_trailing_text_closes_before_the_remaining_line() {
        let input = concat!(
            "> [[collapsible show=\"show\" hide=\"hide\"]]\n",
            "> body\n",
            "> [[/collapsible]] still quoted\n",
            "following page\n",
        );
        let (html, _, _) = render(input);

        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert!(!html.contains("[[collapsible"), "{html}");
        assert!(!html.contains("[[/collapsible]]"), "{html}");
        let quoted = html.find("still quoted").expect("quoted text missing");
        let blockquote_end = html
            .find("</blockquote>")
            .expect("blockquote close missing");
        let following = html.find("following page").expect("following text missing");
        assert!(quoted < blockquote_end, "{html}");
        assert!(blockquote_end < following, "{html}");
    }

    #[test]
    fn quoted_collapsible_ends_at_quote_boundary_before_a_later_close() {
        let (html, _, errors) = render(concat!(
            "> [[collapsible show=\"show\"]]\n",
            "unquoted body\n",
            "[[/collapsible]]\n",
            "following page\n",
        ));
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert!(
            html.contains("</blockquote><p>unquoted body</p><br />\nfollowing page"),
            "{html}"
        );
        assert!(!html.contains("[[collapsible"), "{html}");

        let (html, _, errors) = render(concat!(
            "> [[collapsible show=\"show\"]]\n",
            "> body\n",
            "\n",
            "> [[/collapsible]]\n",
            "following page\n",
        ));
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert!(
            html.contains("<div class=\"collapsible-block-content\"><p>body</p></div>"),
            "{html}"
        );
        assert!(html.contains("</blockquote><p>following page"), "{html}");
        assert!(!html.contains("[[collapsible"), "{html}");
    }

    #[test]
    fn nested_span_does_not_hide_an_earlier_collapsible_close() {
        let input = concat!(
            "> [[collapsible show=\"show\"]]\n",
            "> [[span]]\n",
            "> [[/collapsible]]\n",
            "> [[/span]]\n",
            "\n",
            "> escaped page content\n",
            "> [[/collapsible]]\n",
            "following page\n",
        );
        let (html, _, _) = render(input);

        assert_eq!(
            html.matches("class=\"collapsible-block\"").count(),
            1,
            "{html}"
        );
        assert!(!html.contains("[[collapsible show"), "{html}");
        assert!(html.contains("escaped page content"), "{html}");
        assert!(html.contains("following page"), "{html}");
    }

    #[test]
    fn nested_multiline_inline_collector_prepares_each_quote_prefix() {
        let input = concat!(
            "> [[collapsible show=\"show\"]]\n",
            "> **alpha\n",
            "> beta**\n",
            "> [[/collapsible]]\n",
            "> following quote\n",
        );
        let (html, _, errors) = render(input);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html.matches("class=\"collapsible-block\"").count(),
            1,
            "{html}"
        );
        assert!(
            html.contains("<strong>alpha<br />\nbeta</strong>"),
            "{html}"
        );
        assert!(html.contains("following quote"), "{html}");
        assert!(!html.contains("&gt; beta"), "{html}");
    }

    #[test]
    fn quoted_collapsible_reuses_block_level_paragraph_semantics() {
        let input = concat!(
            "> [[collapsible show=\"show\"]]\n",
            "> text before rule\n",
            "> ----\n",
            "> text after rule\n",
            "> [[/collapsible]]\n",
        );
        let (html, _, errors) = render(input);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("<p>text before rule</p><hr>"), "{html}");
        assert!(html.contains("<p>text after rule</p>"), "{html}");
        assert!(!html.contains("text before rule<br>"), "{html}");
    }

    #[test]
    fn quoted_collapsible_preserves_nested_native_quote_depths() {
        let input = concat!(
            "> [[collapsible show=\"show\"]]\n",
            ">> nested one\n",
            ">>> nested two\n",
            "> [[/collapsible]]\n",
            "> following quote\n",
            "following page\n",
        );
        let (html, _, errors) = render(input);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert_eq!(html.matches("<blockquote>").count(), 3, "{html}");
        assert!(html.contains("nested one"), "{html}");
        assert!(html.contains("nested two"), "{html}");
        assert!(html.contains("following quote"), "{html}");
        assert!(html.contains("following page"), "{html}");
        assert!(!html.contains("[[collapsible"), "{html}");
    }

    #[test]
    fn nested_quoted_collapsibles_restore_outer_quote_cursor() {
        let input = concat!(
            "> [[collapsible show=\"outer\"]]\n",
            ">> [[collapsible show=\"inner\"]]\n",
            ">> inner body\n",
            ">> [[/collapsible]]\n",
            "> outer body\n",
            "> [[/collapsible]]\n",
            "> following quote\n",
        );
        let (html, _, errors) = render(input);

        assert!(!errors.is_empty());
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert_eq!(html.matches("<blockquote>").count(), 2, "{html}");
        assert!(
            html.contains("[[collapsible show=&quot;inner&quot;]]"),
            "{html}"
        );
        assert!(html.contains("inner body"), "{html}");
        assert!(html.contains("outer body"), "{html}");
        assert!(html.contains("following quote"), "{html}");
        assert!(
            html.contains(
                "</blockquote><p>outer body<br />\n[[/collapsible]]<br />\nfollowing quote</p>"
            ),
            "{html}"
        );
    }

    #[test]
    fn nested_spaced_quote_collapsible_uses_absolute_depth() {
        let input = concat!(
            "> [[collapsible show=\"outer\"]]\n",
            "> > [[collapsible show=\"inner\"]]\n",
            "> > inner body\n",
            "> > [[/collapsible]]\n",
            "> outer body\n",
            "> [[/collapsible]]\n",
            "> following quote\n",
        );
        let (html, _, errors) = render(input);

        assert!(!errors.is_empty());
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
        assert!(
            html.contains("&gt; [[collapsible show=&quot;inner&quot;]]"),
            "{html}"
        );
        assert!(html.contains("inner body"), "{html}");
        assert!(html.contains("outer body"), "{html}");
        assert!(html.contains("following quote"), "{html}");
        assert!(html.contains("[[/collapsible]]"), "{html}");
        assert!(!html.contains("<p>outer body"), "{html}");
    }

    #[test]
    fn quoted_collapsible_scopes_close_policy_away_from_inline_blocks() {
        let input = concat!(
            "> [[collapsible show=\"show\"]]\n",
            "> [[span]]inline span[[/span]]\n",
            "> [[/collapsible]]\n",
        );
        let (html, _, errors) = render(input);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert!(html.contains("<span>inline span</span>"), "{html}");
        assert!(!html.contains("[[span]]"), "{html}");
    }

    #[test]
    fn quoted_collapsible_keeps_nested_raw_text_block_markers_literal() {
        let input = concat!(
            "> [[collapsible show=\"show\"]]\n",
            "> [[code]]\n",
            "> hello code\n",
            "> [[/collapsible]] literal code text\n",
            "> [[/code]]\n",
            "> [[raw]]\n",
            "> **raw text**\n",
            "> [[/raw]]\n",
            "> [[/collapsible]]\n",
            "> following quote\n",
        );
        let (html, _, _errors) = render(input);

        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
        assert!(html.contains("hello code"), "{html}");
        assert!(
            !html.contains("[[/collapsible]] literal code text"),
            "{html}"
        );
        assert!(html.contains("literal code text"), "{html}");
        assert!(html.contains("<strong>raw text</strong>"), "{html}");
        assert!(html.contains("[[code]]"), "{html}");
        assert!(html.contains("[[/code]]"), "{html}");
        assert!(html.contains("[[raw]]"), "{html}");
        assert!(html.contains("[[/raw]]"), "{html}");
        assert!(!html.contains("&gt; hello code"), "{html}");
        assert!(html.contains("following quote"), "{html}");
    }

    #[test]
    fn quoted_collapsible_with_trailing_opener_content_closes_at_its_quoted_closer() {
        let source = concat!(
            "[[# toc]]\n",
            "> [[size larger]] [[collapsible show=\"Table of Contents\" hide=\"Fold\"]] [[/size]]\n",
            "> = **Table of Contents**\n",
            "> @@ @@[#nexus List of Nexuses]\n",
            "> @@    @@[#esterberg FP-120 | Esterberg]\n",
            "> [[/collapsible]]\n",
            "\n",
            "> Nexus\n",
            "> /ˈnɛksəs/\n",
            "\n",
            "-----\n",
            "\n",
            "[[collapsible show=\"Adding a Nexus to the List?\" hide=\"I am a block of cheese in a Nexus\"]]\n",
            "\n",
            "**Table of Contents**\n",
            "\n",
            "[[code]]\n",
            "> @@    @@[#name Nx-##| Name]\n",
            "[[/code]]\n",
            "-----\n",
            "\n",
            "**For Nexuses:**\n",
            "\n",
            "[[code]]\n",
            "\n",
            "[[# name]]\n",
            "**Area Class:** Insert Area Class\n",
            "[[/code]]\n",
            "\n",
            "-----\n",
            "\n",
            "**For Free Ports:**\n",
            "\n",
            "[[code]]\n",
            "[[# name]]\n",
            "**Area Class:** ##purple|**Free Port**##\n",
            "[[/code]]\n",
            "\n",
            "[[/collapsible]]\n",
            "\n",
            "[[size 200%]]**Documentation of a Nexus**[[/size]]\n",
        );
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert_eq!(
            html.matches("class=\"collapsible-block\"").count(),
            2,
            "{html}"
        );
        assert_eq!(tree.code_blocks.len(), 3, "{:?}", tree.code_blocks);
        assert_eq!(html.matches("<div class=\"code\">").count(), 3, "{html}");
        assert!(!html.contains("[[collapsible"), "{html}");
        assert!(!html.contains("[[/collapsible]]"), "{html}");
        assert!(!html.contains("[[code]]"), "{html}");
    }

    #[test]
    fn quoted_collapsible_opener_tails_do_not_hide_the_quoted_closer() {
        for tail in [" ", "\t", " x", " [[/size]]"] {
            let source = format!(
                "> [[collapsible show=\"T\" hide=\"F\"]]{tail}\n> body\n> [[/collapsible]]\n\nB\n\n[[collapsible show=\"A\" hide=\"a\"]]\n[[code]]\nx\n[[/code]]\n[[/collapsible]]\n"
            );
            let (html, _, _) = render(&source);
            assert_eq!(
                html.matches("class=\"collapsible-block\"").count(),
                2,
                "{tail:?}: {html}"
            );
            assert_eq!(
                html.matches("<div class=\"code\">").count(),
                1,
                "{tail:?}: {html}"
            );
        }
    }

    #[test]
    fn wikidot_spaced_and_nested_collapsible_openers_remain_literal() {
        let (html, _, errors) = render(concat!(
            "[[ collapsible hideLocation=\"both\" ]]\n",
            "spaced body\n",
            "[[/collapsible]]\n",
            "[[collapsible show=\"outer\"]]\n",
            "outer body\n",
            "[[collapsible show=\"inner\"]]\n",
            "inner body\n",
            "[[/collapsible]]\n",
            "[[/collapsible]]",
        ));

        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert!(html.contains("[[ collapsible hideLocation="), "{html}");
        assert!(html.contains("spaced body"), "{html}");
        assert!(
            html.contains("[[collapsible show=&quot;inner&quot;]]"),
            "{html}"
        );
        assert!(html.contains("inner body"), "{html}");
        assert!(html.contains("[[/collapsible]]"), "{html}");
        assert!(!errors.is_empty());
    }

    #[test]
    fn quoted_raw_markers_retain_physical_line_breaks_in_collapsible_body() {
        let (html, _, _errors) = render(concat!(
            "> [[collapsible]]\n",
            "> [[raw]]\n",
            "> raw body\n",
            "> [[/raw]]\n",
            "> [[/collapsible]]\n",
        ));

        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert!(
            html.contains("<p>[[raw]]<br />\nraw body<br />\n[[/raw]]</p>"),
            "{html}"
        );
    }

    #[test]
    fn repeated_unclosed_quoted_code_blocks_are_bounded() {
        let mut input = String::from("> [[collapsible show=\"show\"]]\n");
        for index in 0..512 {
            input.push_str(&format!("> [[code]]\n> readable-code-{index}\n",));
        }
        input.push_str("> [[/collapsible]]\n");

        crate::reset_work();
        let (html, _, _errors) = render(&input);
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
        assert!(html.contains("[[code]]"), "{html}");
        assert!(html.contains("readable-code-0"), "{html}");
        assert!(html.contains("readable-code-511"), "{html}");
    }

    #[test]
    fn wikidot_span_keeps_doubled_break_before_collapsible() {
        let (html, _, errors) = render(
            "[[ul]]\n[[li]]\n[[span]]\n[[collapsible]]\n[[code]]\nk\n[[/code]]\n[[/collapsible]]\n[[/span]]\n[[/li]]\n[[/ul]]",
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert!(
            html.starts_with(
                "<ul>\n<li><span><br />\n<br /></span><div class=\"collapsible-block\">"
            ),
            "{html}"
        );
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    }

    #[test]
    fn wikidot_center_memos_after_raw_div_samples_renders_collapsible() {
        let input = include_str!(
            "../../../../../../test/collapsible/wikidot-center-after-raw-div-samples-memos/input.ftml"
        );
        let (html, _, _errors) = render(input);
        assert!(
            !html.contains("[[collapsible"),
            "collapsible opener should not render literally: {html}"
        );
        assert!(
            html.contains("More&nbsp;memos"),
            "expected folded label: {html}"
        );
        assert!(html.contains("class=\"collapsible-block\""));
    }

    #[test]
    fn wikidot_same_line_collapsible_relines_pipe_table_body() {
        for source in [
            "[[collapsible show=\"s\" hide=\"h\"]]|||| x ||||||[[/collapsible]]",
            ">  [[collapsible show=\"s\" hide=\"h\"]]|||| x ||||||[[/collapsible]]",
        ] {
            let (html, _, errors) = render(source);
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert!(
                html.contains("<table class=\"wiki-content-table\">\n<tr>\n<td colspan=\"2\">x</td>\n</tr>\n</table>"),
                "{source:?}: {html}",
            );
        }
    }

    #[test]
    fn wikidot_collapsible_head_consumes_valid_size_in_quoted_attributes() {
        let (html, _, errors) = render(
            "[[collapsible show=\"+ open\" hide=\"- [[size 150%]]close[[/size]]\"]]\nbody\n[[/collapsible]]",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;open</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\"></a></div><div class=\"collapsible-block-content\"><p>body</p></div></div></div>",
        );

        let (html_show, _, errors) = render(
            "[[collapsible show=\"+ [[size 150%]]open[[/size]]\" folded=\"no\"]]\nbody\n[[/collapsible]]",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html_show,
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\" style=\"display:none\"><a class=\"collapsible-block-link\" href=\"javascript:;\"></a></div><div class=\"collapsible-block-unfolded\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>body</p></div></div></div>",
        );

        let (html_invalid, _, _) = render(
            "[[collapsible show=\"+ [[size bogus]]open[[/size]]\" hide=\"- close\"]]\nbody\n[[/collapsible]]",
        );
        assert!(
            html_invalid.contains("<div class=\"collapsible-block-content\"><p>open[[/size]]&quot; hide=&quot;- close&quot;]]<br />\nbody</p></div>"),
            "{html_invalid}",
        );

        let (html_unclosed, _, _) = render(
            "[[collapsible show=\"+ [[size 150%]]open\" hide=\"- close\"]]\nbody\n[[/collapsible]]",
        );
        assert!(
            html_unclosed.contains("<div class=\"collapsible-block-content\"><p>open&quot; hide=&quot;- close&quot;]]<br />\nbody</p></div>"),
            "{html_unclosed}",
        );
    }

    #[test]
    fn wikidot_quoted_size_wrapped_collapsible_keeps_body_inside_content() {
        let repro = concat!(
            "> [[size 100%]] [[collapsible show=\"a\" hide=\"b\"]] [[/size]]\n",
            "> body\n",
            "> [[size 100%]] [[/collapsible]] [[/size]]",
        );
        let (html, _, errors) = render(repro);
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.contains(
                "<div class=\"collapsible-block-content\"><p><br />\nbody<br /></p></div>"
            ),
            "{html}",
        );
        assert!(!html.contains("</div></div></div> <p>body</p>"), "{html}");

        let multiline = concat!(
            ">> [[size 100%]] [[collapsible show=\"a\" hide=\"b\"]] [[/size]]\n",
            ">> line1\n",
            ">> line2\n",
            ">> [[size 100%]] [[/collapsible]] [[/size]]",
        );
        let (html, _, errors) = render(multiline);
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.contains("<div class=\"collapsible-block-content\"><p><br />\nline1<br />\nline2<br /></p></div>"),
            "{html}",
        );
    }

    /// Live-pinned against saved Wikidot page
    /// `https://sandbox-for-codex.wikidot.com/n10-en-triage-20261208-120156-5cf1a104`
    /// (rev 0, `revision_id=1548880178`, case `n10_16_bq_collapsible_singleline_table`).
    #[test]
    fn quoted_collapsible_singleline_explicit_table_renders_table() {
        let source = concat!(
            "> [[collapsible show=\"S\" hide=\"H\"]]\n",
            "> [[table]][[row]][[cell]]\n",
            "> [[/cell]][[/row]][[/table]]\n",
            "> [[/collapsible]]",
        );
        let (html, _, errors) = render(source);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<blockquote>",
                "<div class=\"collapsible-block\">",
                "<div class=\"collapsible-block-folded\">",
                "<a class=\"collapsible-block-link\" href=\"javascript:;\">S</a>",
                "</div>",
                "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
                "<div class=\"collapsible-block-unfolded-link\">",
                "<a class=\"collapsible-block-link\" href=\"javascript:;\">H</a>",
                "</div>",
                "<div class=\"collapsible-block-content\">",
                "<table>\n<tr>\n<td></td>\n</tr>\n</table>",
                "</div>",
                "</div>",
                "</div>",
                "</blockquote>",
            ),
        );
    }

    #[test]
    fn wikidot_collapsible_empty_raw_span_labels_render_empty_links() {
        for source in [
            "[[collapsible show=\"@@@@\" hide=\"@@@@\"]]\nhi\n[[/collapsible]]",
            "[[collapsible show=\"@@@@@\" hide=\"@@@@@@\"]]\nhi\n[[/collapsible]]",
            "[[collapsible show=\"@@@@hi\" hide=\"hi@@@@\"]]\nhi\n[[/collapsible]]",
            "[[collapsible show=\" @@@@ \" hide=\"@@@@ @@@@\"]]\nhi\n[[/collapsible]]",
        ] {
            let (html, _, errors) = render(source);
            assert!(errors.is_empty(), "{source}: {errors:#?}");
            assert_eq!(
                html,
                concat!(
                    "<div class=\"collapsible-block\">",
                    "<div class=\"collapsible-block-folded\">",
                    "<a class=\"collapsible-block-link\" href=\"javascript:;\"></a>",
                    "</div>",
                    "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
                    "<div class=\"collapsible-block-unfolded-link\">",
                    "<a class=\"collapsible-block-link\" href=\"javascript:;\"></a>",
                    "</div>",
                    "<div class=\"collapsible-block-content\"><p>hi</p></div>",
                    "</div>",
                    "</div>",
                ),
                "{source}",
            );
        }

        let (only_show, _, errors) =
            render("[[collapsible show=\"@@@@\"]]\nhi\n[[/collapsible]]");
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            only_show.contains("<div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\"></a></div>"),
            "{only_show}",
        );
        assert!(
            only_show.contains("–&nbsp;hide&nbsp;block</a>"),
            "{only_show}"
        );

        let (only_hide, _, errors) =
            render("[[collapsible hide=\"@@@@\"]]\nhi\n[[/collapsible]]");
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            only_hide.contains("+&nbsp;show&nbsp;block</a>"),
            "{only_hide}"
        );
        assert!(
            only_hide.contains("<div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\"></a></div>"),
            "{only_hide}",
        );

        let (literal_three, _, errors) =
            render("[[collapsible show=\"@@@\"]]\nhi\n[[/collapsible]]");
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(literal_three.contains(">@@@</a>"), "{literal_three}");
    }

    #[test]
    fn wikidot_collapsible_preserves_paragraphs_around_and_inside_scored_list() {
        let (html, _, errors) = render(
            "[[collapsible]]\ngamma212\n[[ol_]]\n\n[[li]]\na\n\nb[[/li]]\n[[/ol]]\n[[/collapsible]]",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.contains(
                "<div class=\"collapsible-block-content\"><p>gamma212</p><ol>\n<li>a\n<p>b</p>\n</li>\n</ol></div>"
            ),
            "{html}",
        );
    }

    #[test]
    fn wikidot_refcorr172_size_collapsible_trailing_whitespace_preserves_leading_break() {
        let expected_with_trailing_span = concat!(
            "<div class=\"collapsible-block\">",
            "<div class=\"collapsible-block-folded\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">o</a></span></div>",
            "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
            "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">c</a></span></div>",
            "<div class=\"collapsible-block-content\"><p><span style=\"font-size:90%;\"><br />\ninside</span></p></div>",
            "</div></div><span style=\"font-size:90%;\"><br /></span>",
        );
        // i367-size-collapsible-tab
        let (tab_html, _, errors) = render(
            "[[size 90%]]\n[[collapsible show=\"o\" hide=\"c\"]]\t\ninside\n[[/collapsible]]\n[[/size]]",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(tab_html, expected_with_trailing_span);

        // i367-size-collapsible-space
        let (space_html, _, errors) = render(
            "[[size 90%]]\n[[collapsible show=\"o\" hide=\"c\"]] \ninside\n[[/collapsible]]\n[[/size]]",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(space_html, expected_with_trailing_span);

        // i367-size-collapsible-tab-inner-close
        let (inner_close_html, _, errors) = render(
            "[[size 90%]]\n[[collapsible show=\"o\" hide=\"c\"]]\t\ninside[[/size]]\n[[/collapsible]]",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            inner_close_html,
            concat!(
                "<div class=\"collapsible-block\">",
                "<div class=\"collapsible-block-folded\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">o</a></span></div>",
                "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
                "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">c</a></span></div>",
                "<div class=\"collapsible-block-content\"><p><span style=\"font-size:90%;\"><br />\ninside</span></p></div>",
                "</div></div>",
            ),
        );

        // ctrl-size-collapsible-plain
        let (plain_html, _, errors) = render(
            "[[size 90%]]\n[[collapsible show=\"o\" hide=\"c\"]]\ninside\n[[/collapsible]]\n[[/size]]",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            plain_html,
            concat!(
                "<div class=\"collapsible-block\">",
                "<div class=\"collapsible-block-folded\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">o</a></span></div>",
                "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
                "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">c</a></span></div>",
                "<div class=\"collapsible-block-content\"><p><span style=\"font-size:90%;\">inside</span></p></div>",
                "</div></div><span style=\"font-size:90%;\"><br /></span>",
            ),
        );
    }

    #[test]
    fn heading_line_second_collapsible_parses_as_collapsible_block() {
        let (html, _, errors) =
            render("+ [[collapsible]]x[[/collapsible]] [[collapsible]]y[[/collapsible]]");
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html.matches("class=\"collapsible-block\"").count(),
            2,
            "{html}",
        );
        assert!(
            html.contains(
                "<div class=\"collapsible-block-content\"><p><span>y</span></p></div>"
            ),
            "{html}",
        );
    }

    #[test]
    fn wikidot_refcorr242_parity() {
        const COLL_OPEN: &str = concat!(
            "<div class=\"collapsible-block\">",
            "<div class=\"collapsible-block-folded\"><span style=\"font-size:110%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;S</a></span></div>",
            "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
            "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:110%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;H</a></span></div>",
            "<div class=\"collapsible-block-content\">",
        );
        let cases: &[(&str, &str, String)] = &[
            (
                "rc242-01",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]x[[/size]]\n[[/collapsible]]\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div></div></div><br />\nAfter<br />\n"),
            ),
            (
                "rc242-03",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]x[[/size]] tail-in-coll\n[[/collapsible]]\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span> tail-in-coll</span></p></div></div></div><br />\nAfter<br />\n"),
            ),
            (
                "rc242-04",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]a[[/size]] [[size 80%]]b[[/size]]\n[[/collapsible]]\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">a</span> <span style=\"font-size:80%;\">b</span></span></p></div></div></div><br />\nAfter<br />\n"),
            ),
            (
                "rc242-05",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\nline1\n[[size 90%]]x[[/size]]\nline3\n[[/collapsible]]\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\">line1<br />\n<span style=\"font-size:90%;\">x</span><br />\nline3</span></p></div></div></div><br />\nAfter<br />\n"),
            ),
            (
                "rc242-06",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[span class=\"b\"]]x[[/span]]\n[[/collapsible]]\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span class=\"b\">x</span></span></p></div></div></div><br />\nAfter<br />\n"),
            ),
            (
                "rc242-07",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\" hideLocation=\"both\"]]\n[[size 90%]]x[[/size]]\n[[/collapsible]]\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;H</a></div></div></div><br />\nAfter<br />\n"),
            ),
            (
                "rc242-08",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]x[[/size]]\n[[/collapsible]]\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div></div></div><br />\n"),
            ),
            (
                "rc242-09",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\nlead [[size 90%]]x[[/size]]\n[[/collapsible]]\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\">lead <span style=\"font-size:90%;\">x</span></span></p></div></div></div><br />\nAfter<br />\n"),
            ),
            (
                "rc242-10",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]x[[/size]]\n[[/collapsible]]\n\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div></div></div><p>After<br /></p>"),
            ),
            (
                "rc242-11",
                "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\nx\n[[/collapsible]]\nAfter\n[[/size]]",
                format!("{COLL_OPEN}<p><span style=\"font-size:110%;\">x</span></p></div></div></div><span style=\"font-size:110%;\"><br />\nAfter<br /></span>"),
            ),
            (
                "rc242-12",
                "[[size 110%]]\n[[div]]\n[[size 90%]]x[[/size]]\n[[/div]]\nAfter\n[[/size]]",
                "<div><p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div><br />\nAfter<br />\n".to_string(),
            ),
        ];
        for (name, input, expected) in cases {
            let (html, _, _) = render(input);
            assert_eq!(html, *expected, "case: {name}");
        }
        let (rc02_html, _, _) = render(
            "[[size 110%]]  \n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]inside coll[[/size]]  \n[[/collapsible]]  \n[[tabview]]\n[[tab T]]\n[[size 130%]]inside tab[[/size]]  \n[[/tab]]\n[[/tabview]]\n[[/size]]\n[[size 140%]]unclosed-at-eof",
        );
        assert!(
            rc02_html.starts_with(&format!(
                "{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">inside coll</span></span></p></div></div></div><br />\n"
            )),
            "rc242-02 prefix: {rc02_html}",
        );
        assert!(
            rc02_html
                .contains("<p><span style=\"font-size:130%;\">inside tab</span></p>")
                && rc02_html.ends_with("<br />\n<br />\n[[size 140%]]unclosed-at-eof"),
            "rc242-02 tail: {rc02_html}",
        );
    }

    #[test]
    fn wikidot_refcorr289_827_crossed_collapsible_sibling_li_tail() {
        let (html, _, _) = render(
            "[[collapsible]]\n[[ol_]][[li]][[collapsible]]c1[[/collapsible]][[/li]][[li]]i2[[/li]]\n\ntail1[[/ol]]\n[[/collapsible]]\n\npara",
        );
        assert!(
            html.contains("<ol>\n<li>[[collapsible]]c1</li>\n</ol></div></div></div><ul>\n<li>i2tail1</li>\n<li style=\"list-style: none\">[[/collapsible]]</li>\n</ul><p>para</p>"),
            "rc289-09 html: {html}",
        );
    }
}
