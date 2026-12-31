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
    consume_wikidot_flat_head_break, restore_crossed_li_terminated_body_break,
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
        Element::Collapsible(Box::new(crate::tree::CollapsibleElement {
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
        }))
    }
}

pub(crate) fn parse_collapsible_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    in_head: bool,
) -> Result<(CollapsibleHead<'t>, BlockBodyStart), ParseError> {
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
    vec![Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        body,
        AttributeMap::new(),
    )))]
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
        .wikidot_heading_line_range(parser.current().span_start())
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
    let current = parser.current().span_start();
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
        tail = wrap_collapsible_heading_tail(tail);
    } else if parser.current().token == Token::LineBreak {
        parser.step()?;
    }
    elements.extend(tail);
    Ok(crate::parsing::ParseSuccess::new(elements, errors, false))
}

fn wrap_collapsible_heading_tail<'t>(tail: Vec<Element<'t>>) -> Vec<Element<'t>> {
    if tail.is_empty() {
        tail
    } else {
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            tail,
            AttributeMap::new(),
        )))]
    }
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

fn suppresses_wikidot_trailing_space_break(element: &Element<'_>) -> bool {
    match element {
        Element::HorizontalRule
        | Element::Code(_)
        | Element::Math(_)
        | Element::ClearFloat(_)
        | Element::TableOfContents { .. }
        | Element::FootnoteBlock { .. }
        | Element::BibliographyBlock { .. }
        | Element::Gallery(_) => true,
        Element::List {
            wikidot_explicit_block,
            ..
        } => !wikidot_explicit_block,
        Element::Image(image) => image.alignment.is_some(),
        Element::Table(table) => table.table_type == crate::tree::TableType::Advanced,
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Blockquote
                | ContainerType::Paragraph
                | ContainerType::Div
                | ContainerType::Note
                | ContainerType::Header(_)
        ),
        _ => false,
    }
}

fn wikidot_body_starts_with_blank_quote_line(
    parser: &Parser<'_, '_>,
    body_start_byte: usize,
) -> bool {
    if parser.native_blockquote_depth().is_none() {
        return false;
    }
    let Some(rest) = parser.full_text().inner().get(body_start_byte..) else {
        return false;
    };
    let line = rest
        .split_once('\n')
        .map_or(rest, |(head, _)| head)
        .trim_end_matches('\r');
    let quotes = line.bytes().take_while(|byte| *byte == b'>').count();
    quotes > 0 && &line[quotes..] == " "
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
    let wikidot_head_break_at = (parser.current().token == Token::LineBreak)
        .then(|| parser.current().span_start());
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
            head: crate::tree::byte_index_u32(opener_start),
            data: Box::new(crate::tree::WikidotCollapsibleShellData {
                start_open: head.start_open,
                show_text: head.show_text,
                hide_text: head.hide_text,
                show_top: head.show_top,
                show_bottom: head.show_bottom,
                reopen_heading: Some(reopen_heading),
            }),
            outer_close_eof: false,
        };
        let mut elements =
            vec![Element::Partial(PartialElement::WikidotBlockOpen(shell))];
        let current = parser.current().span_start();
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
            crate::tree::WikidotBlockCloseKind::Collapsible {
                head: crate::tree::byte_index_u32(opener_start),
            },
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
                Box::new(body_elements),
            )));
            elements.push(close);
            if line_tail.is_empty() {
                elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                    Box::new(line_tail),
                )));
            } else {
                let mut tail_attributes = AttributeMap::new();
                tail_attributes.insert(WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER, cow!(""));
                elements.push(Element::Partial(PartialElement::WikidotCollapsibleTail(
                    Box::new(vec![Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        line_tail,
                        tail_attributes,
                    )))]),
                )));
            }
            return ok!(false; Elements::Multiple(elements), errors);
        }

        if let Some(pair) = parser.wikidot_block_pair_at_head_byte(opener_start)
            && pair.kind == WikidotBlockKind::Collapsible
            && parser.wikidot_pair_closer_on_heading_line(&pair)
            && let Some((_, head_line_end)) =
                parser.wikidot_heading_line_range(opener_start)
            && parser.full_text().inner()[..pair.closer_byte]
                .rfind('\n')
                .map_or(0, |offset| offset + 1)
                == head_line_end + 1
        {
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
                    Box::new(body),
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
                    Box::new(body_elements),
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
                    Box::new(tail.item),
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
                    Box::new(vec![Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        tail.item,
                        tail_attributes,
                    )))]),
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
            Box::new(wikidot_heading_collapsible_body(body_elements)),
        )));
        elements.push(close);
        return ok!(false; Elements::Multiple(elements), errors);
    }

    if let Some(pair) = wikidot_flat_pair_for_head(parser, opener_start)
        && pair.kind == WikidotBlockKind::Collapsible
    {
        consume_wikidot_flat_head_break(parser, true)?;
        let shell = WikidotBlockShell::Collapsible {
            head: crate::tree::byte_index_u32(opener_start),
            data: Box::new(crate::tree::WikidotCollapsibleShellData {
                start_open: head.start_open,
                show_text: head.show_text,
                hide_text: head.hide_text,
                show_top: head.show_top,
                show_bottom: head.show_bottom,
                reopen_heading: None,
            }),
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
        super::advance_probe_to_physical_line_end(&mut probe);
        parser.update(&probe);
        parser.set_pending_wikidot_collapsible_closer(true);
        parser.set_in_wikidot_collapsible(previous_collapsible_context);
        return ok!(false; head.into_element(Vec::new()));
    }
    let in_quote_rows = parser.in_native_blockquote_line();
    let body_start_byte = parser.current().span_start();
    if wikidot_trailing_space_break
        && body_start == BlockBodyStart::NextPhysicalLine
        && wikidot_body_starts_with_blank_quote_line(parser, body_start_byte)
    {
        wikidot_trailing_space_break = false;
    }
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
    if wikidot_trailing_space_break && !elements.is_empty() {
        // L85: live keeps the trailing-space break inside the opening
        // paragraph (z-head-trail-space-c), not before the content.
        if let Some(Element::Container(container)) = elements.first_mut()
            && container.ctype() == ContainerType::Paragraph
            && !container.attributes().get().contains_key("style")
        {
            container.elements_mut().insert(0, Element::LineBreak);
        } else if !elements
            .first()
            .is_some_and(suppresses_wikidot_trailing_space_break)
        {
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
        super::drop_wikidot_trailing_vanish_breaks_for_block(
            parser,
            opener_start,
            body_start_byte,
            "[[/collapsible]]",
            &mut elements,
        );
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
        elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            body,
            AttributeMap::new(),
        )))];
    }

    let mut element = head.into_element_with_unfolded_tail(elements, unfolded_tail_start);
    if parser.settings().layout.legacy()
        && let Element::Collapsible(collapsible) = &mut element
        && collapsible.show_bottom
        && wikidot_collapsible_body_completes_span_scope(&collapsible.elements)
    {
        collapsible.wikidot_bottom_label_spans = Some(Vec::new());
    }
    if crossed_inline_bare_div_close
        && let Element::Collapsible(collapsible) = &mut element
    {
        collapsible.attributes.insert_raw(
            std::borrow::Cow::Borrowed(
                crate::tree::WIKIDOT_COLLAPSIBLE_CROSSED_DIV_MARKER,
            ),
            std::borrow::Cow::Borrowed(""),
        );
    }

    let crossed_sibling_li_list = if parser.settings().layout.legacy()
        && collected_suffix.is_empty()
        && !fused_close
        && let Element::Collapsible(collapsible) = &element
    {
        match super::note::try_consume_wikidot_crossed_ol_sibling_li(
            parser,
            "collapsible",
            &collapsible.elements,
        )? {
            Some(found) => Some(found),
            None => super::note::try_consume_wikidot_crossed_li_body_tail(
                parser,
                "collapsible",
                "[[/collapsible]]",
                &collapsible.elements,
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

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::AttributeMap;

    #[test]
    fn collapsible_heading_tail_helpers_cover_missing_ranges_and_line_breaks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("abc");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("text token");
        assert!(collect_wikidot_heading_line_tail_after_close(&mut parser).is_ok());

        let tokenization = crate::tokenize("abc");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("text token");
        assert!(collect_wikidot_heading_line_tail(&mut parser, 0).is_ok());

        let tokenization = crate::tokenize("\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("line break token");
        let tail =
            collect_wikidot_heading_line_tail(&mut parser, 0).expect("line break tail");
        assert!(tail.item.is_empty());

        let tokenization = crate::tokenize("abc");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_collapsible_close_crosses_footnote(&parser, 0));
    }

    #[test]
    fn collapsible_span_scope_helper_detects_span_containers() {
        let span = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![text!("x")],
            AttributeMap::new(),
        )));
        assert!(wikidot_collapsible_body_completes_span_scope(&[span]));
        assert!(!wikidot_collapsible_body_completes_span_scope(&[text!(
            "x"
        )]));
    }

    #[test]
    fn collapsible_heading_and_quote_parse_shapes_cover_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "+ [[collapsible]]x[[/collapsible]]",
            "+ [[collapsible]][[/collapsible]]\n\nAFTER",
            "++ [[collapsible]]alpha\n++ [[/collapsible]]\nafter",
            "+ [[collapsible]] **bold**\nbody\n[[/collapsible]]",
            "+ [[collapsible show=\"x\"]]label\nbody\n[[/collapsible]]",
            "> * [[collapsible]][[/collapsible]]x",
            "> [[collapsible]]\nbody\n[[/collapsible]]",
            "[[collapsible]]   \n[[div]]body[[/div]]\n[[/collapsible]]",
            "[[collapsible]]\nbody\n[[/collapsible]] tail",
            "[[collapsible hideLocation=\"bottom\"]]\n[[span]]x[[/span]]\n[[/collapsible]]",
        ] {
            let mut prepped = source.to_owned();
            crate::preprocess_for_layout(&mut prepped, Layout::Wikidot);
            let tokenization = crate::tokenize(&prepped);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            let _ = (html, errors);
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch4_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn collapsible_heading_and_quote_tail_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "+ [[collapsible]] [[/collapsible]]",
            "+ [[collapsible]][[/collapsible]]\n\nAFTER",
            "+ Head [[collapsible]]\nA\n[[/collapsible]]\nAfter",
            "+ Head [[collapsible]] tail\nA\n[[/collapsible]]\nAfter",
            "> * [[collapsible]][[/collapsible]]x\n> y",
            "> * [[collapsible]][[/collapsible]]\n> y",
            "> [[collapsible]][[/collapsible]]\n> tail",
            "> [[collapsible]][[/collapsible]]\n> other",
            "[[div]]\n> [[collapsible]]|| a ||\n[[/collapsible]]\n[[/div]]",
        ] {
            let mut prepped = source.to_owned();
            crate::preprocess_for_layout(&mut prepped, Layout::Wikidot);
            let tokenization = crate::tokenize(&prepped);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn collapsible_batch5_heading_quote_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "+ Head \u{5b}\u{5b}collapsible]]x\n+ \u{5b}\u{5b}/collapsible]]",
            "+ Head \u{5b}\u{5b}collapsible]]\n+ \u{5b}\u{5b}/collapsible]]",
            "+ Head \u{5b}\u{5b}collapsible]]x\n+ \u{5b}\u{5b}/collapsible]]\n+ after",
            "\u{5b}\u{5b}div]]\n> \u{5b}\u{5b}collapsible]]* x\n> \u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\n> \u{5b}\u{5b}collapsible]]|| a ||\n> \u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]",
            "> * \u{5b}\u{5b}collapsible]]trailing\n> y",
            "> * \u{5b}\u{5b}collapsible]]x\n> y",
            "> \u{5b}\u{5b}collapsible]]\n> x\n> \u{5b}\u{5b}/collapsible]]",
        ] {
            let mut prepped = source.to_owned();
            crate::preprocess_for_layout(&mut prepped, Layout::Wikidot);
            for input in [source.to_owned(), prepped] {
                let tokenization = crate::tokenize(&input);
                let (tree, _errors) =
                    crate::parse(&tokenization, &page_info, &settings).into();
                let _ = HtmlRender.render(&tree, &page_info, &settings);
            }
        }
    }

    #[test]
    fn collapsible_batch5_pending_closer_line_break_steps() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}collapsible]]\nx\n\u{5b}\u{5b}/collapsible]]\nviewer";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 13 {
            parser.step().unwrap();
        }
        parser.set_pending_wikidot_collapsible_closer(true);
        let _ = parse_fn(&mut parser, "collapsible", 0, false, false, false);
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch6_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn collapsible_batch6_heading_tail_closer_and_quoted_trailing_space() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}collapsible]]\n+ \u{5b}\u{5b}collapsible]]tail\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/collapsible]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let inner_head = source.find("+ \u{5b}\u{5b}collapsible").unwrap() + 2;
        let tail_pos = source.find("tail").unwrap();
        while parser.current().span_start() < tail_pos {
            parser.step().unwrap();
        }
        let tail = super::collect_wikidot_heading_line_tail(&mut parser, inner_head)
            .expect("heading tail");
        assert!(matches!(
            tail.item.as_slice(),
            [Element::Container(container)]
                if container.ctype() == ContainerType::Paragraph
        ));

        for source in [
            "> * \u{5b}\u{5b}collapsible]]  \n> * \u{5b}\u{5b}/collapsible]]",
            "> * \u{5b}\u{5b}collapsible]]\t\n> * \u{5b}\u{5b}/collapsible]]",
            "> * \u{5b}\u{5b}collapsible]] \n> * \u{5b}\u{5b}/collapsible]]\n> next",
        ] {
            let mut prepped = source.to_owned();
            crate::preprocess_for_layout(&mut prepped, Layout::Wikidot);
            for input in [source.to_owned(), prepped] {
                let tokenization = crate::tokenize(&input);
                let (tree, _errors) =
                    crate::parse(&tokenization, &page_info, &settings).into();
                let _ = HtmlRender.render(&tree, &page_info, &settings);
            }
        }
    }

    #[test]
    fn collapsible_batch6_inline_quote_suffix_removes_text_newline() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "> \u{5b}\u{5b}collapsible]]\u{5b}\u{5b}/collapsible]]\n";
        let y_pos = source.len() - 1;
        let tokenization = crate::tokenize(source);
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .cloned()
            .map(|mut token| {
                if token.span_start() == y_pos {
                    token.token = Token::Other;
                }
                token
            })
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let (tree, errors) = crate::parse(&custom, &page_info, &settings).into();
        let _ = HtmlRender.render(&tree, &page_info, &settings);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(
            format!("{tree:?}").contains("CollapsibleElement { elements: []"),
            "{tree:?}"
        );
    }

    #[test]
    fn wrap_collapsible_heading_tail_wraps_only_non_empty() {
        assert!(wrap_collapsible_heading_tail(Vec::new()).is_empty());
        let wrapped = wrap_collapsible_heading_tail(vec![text!("x")]);
        assert!(matches!(
            wrapped.as_slice(),
            [Element::Container(container)]
                if container.ctype() == ContainerType::Paragraph
                    && container.elements() == [text!("x")]
        ));
    }

    #[test]
    fn quoted_list_collapsible_with_trailing_ws_steps_probe() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "> * [[collapsible]]   \n> * x\n> * [[/collapsible]]\n";
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = HtmlRender.render(&tree, &page_info, &settings);
    }

    #[test]
    fn trailing_space_suppression_and_blank_quote_line_helpers() {
        use crate::tree::{
            Alignment, ClearFloat, CodeBlock, FloatAlignment, Heading, HeadingLevel,
            ImageElement, ImageSource, ListType, MathElement, SourceSha256, Table,
            TableType,
        };
        use std::borrow::Cow;

        let make_container = |ctype| {
            Element::Container(Box::new(Container::new(
                ctype,
                Vec::new(),
                AttributeMap::new(),
            )))
        };
        let make_list = |wikidot_explicit_block| Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let make_image = |alignment| {
            Element::Image(Box::new(ImageElement {
                source: ImageSource::Flickr {
                    photo_id: Cow::Borrowed("a"),
                },
                link: None,
                alignment,
                attributes: AttributeMap::new(),
                target: None,
            }))
        };
        let make_table = |table_type| {
            Element::Table(Box::new(Table {
                table_type,
                attributes: AttributeMap::new(),
                rows: Vec::new(),
            }))
        };

        assert!(suppresses_wikidot_trailing_space_break(
            &Element::HorizontalRule
        ));
        assert!(suppresses_wikidot_trailing_space_break(&Element::Code(
            Box::new(CodeBlock {
                contents: Cow::Borrowed("x"),
                ..CodeBlock::default()
            })
        )));
        assert!(suppresses_wikidot_trailing_space_break(&Element::Math(
            Box::new(MathElement {
                name: None,
                latex_source: Cow::Borrowed("x"),
                environment: None,
                wikidot_closer_line_br_prefix: false,
                wikidot_block_open_elements: Vec::new(),
                wikidot_label_spans: Vec::new(),
                wikidot_capture_eq: false,
            })
        )));
        assert!(suppresses_wikidot_trailing_space_break(
            &Element::ClearFloat(ClearFloat::Both)
        ));
        assert!(suppresses_wikidot_trailing_space_break(
            &Element::TableOfContents {
                attributes: AttributeMap::new(),
                align: None,
                wikidot_label_spans: Box::new(Vec::new()),
            }
        ));
        assert!(suppresses_wikidot_trailing_space_break(
            &Element::FootnoteBlock {
                title: None,
                hide: false,
                wikidot_wrappers: Box::new(Vec::new()),
                wikidot_inline_suffix: false,
                wikidot_inline_prefix: false,
                wikidot_tail_attached: false,
                wikidot_head_attached: false,
            }
        ));
        assert!(suppresses_wikidot_trailing_space_break(
            &Element::BibliographyBlock {
                index: 0,
                title: None,
                hide: false,
            }
        ));
        let gallery = Element::Gallery(
            serde_json::from_value(serde_json::json!({
                "source": "[[gallery]]",
                "arguments": [],
                "selection": {"type": "current-page-files"},
                "source-sha256": SourceSha256::digest("[[gallery]]").to_hex(),
            }))
            .unwrap(),
        );
        assert!(suppresses_wikidot_trailing_space_break(&gallery));
        assert!(suppresses_wikidot_trailing_space_break(&make_list(false)));
        assert!(!suppresses_wikidot_trailing_space_break(&make_list(true)));
        assert!(suppresses_wikidot_trailing_space_break(&make_image(
            FloatAlignment::parse("<")
        )));
        assert!(!suppresses_wikidot_trailing_space_break(&make_image(None)));
        assert!(suppresses_wikidot_trailing_space_break(&make_table(
            TableType::Advanced
        )));
        assert!(!suppresses_wikidot_trailing_space_break(&make_table(
            TableType::Simple
        )));
        assert!(suppresses_wikidot_trailing_space_break(&make_container(
            ContainerType::Blockquote
        )));
        assert!(suppresses_wikidot_trailing_space_break(&make_container(
            ContainerType::Paragraph
        )));
        assert!(suppresses_wikidot_trailing_space_break(&make_container(
            ContainerType::Div
        )));
        assert!(suppresses_wikidot_trailing_space_break(&make_container(
            ContainerType::Note
        )));
        assert!(suppresses_wikidot_trailing_space_break(&make_container(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            })
        )));
        assert!(!suppresses_wikidot_trailing_space_break(&make_container(
            ContainerType::Align(Alignment::Center)
        )));
        assert!(!suppresses_wikidot_trailing_space_break(&text!("x")));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("> \n>> \r\n>  \n>\n> x\nx");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_body_starts_with_blank_quote_line(&parser, 0));
        parser.set_native_blockquote_depth(Some(1));
        assert!(!wikidot_body_starts_with_blank_quote_line(&parser, 999));
        assert!(wikidot_body_starts_with_blank_quote_line(&parser, 0));
        assert!(wikidot_body_starts_with_blank_quote_line(&parser, 3));
        assert!(!wikidot_body_starts_with_blank_quote_line(&parser, 8));
        assert!(!wikidot_body_starts_with_blank_quote_line(&parser, 12));
        assert!(!wikidot_body_starts_with_blank_quote_line(&parser, 14));
        assert!(!wikidot_body_starts_with_blank_quote_line(&parser, 18));
    }
}
