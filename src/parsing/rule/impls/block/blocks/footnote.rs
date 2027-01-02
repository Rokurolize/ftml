/*
 * parsing/rule/impls/block/blocks/footnote.rs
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

use super::append_wikidot_footnote_trailing_list_break;
use super::prelude::*;
use crate::delayed::DelayedElement;
use crate::parsing::parse_boolean;
use crate::parsing::rule::impls::comment_closer_token_count;
use crate::tree::AttributeMap;
use crate::tree::{ClearFloat, InlineFormatKind, ListItem, ListType, PartialElement};
use std::borrow::Cow;
use std::ops::{Deref, DerefMut};

pub const BLOCK_FOOTNOTE: BlockRule = BlockRule {
    kind: BlockKind::Footnote,
    name: "block-footnote",
    accepts_names: &["footnote"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: false,
    parse_fn: parse_footnote_ref,
};

fn take_container_if<'t>(
    elements: &mut Vec<Element<'t>>,
    index: usize,
    pred: impl FnOnce(&Container<'t>) -> bool,
) -> Option<Box<Container<'t>>> {
    let mut slot = Element::LineBreak;
    std::mem::swap(&mut slot, &mut elements[index]);
    match slot {
        Element::Container(container) if pred(&container) => {
            elements.remove(index);
            Some(container)
        }
        other => {
            elements[index] = other;
            None
        }
    }
}

fn pop_trailing_text<'t>(elements: &mut Vec<Element<'t>>) -> Option<Cow<'t, str>> {
    let slot = elements.pop()?;
    match slot {
        Element::Text(text) => Some(text),
        other => {
            elements.push(other);
            None
        }
    }
}

fn take_literal_div_tail_pair<'t>(
    elements: &mut Vec<Element<'t>>,
    index: usize,
) -> Option<(Cow<'t, str>, Cow<'t, str>, Vec<Element<'t>>)> {
    let mut before_slot = Element::LineBreak;
    std::mem::swap(&mut before_slot, &mut elements[index]);
    let Element::Text(before) = before_slot else {
        elements[index] = before_slot;
        return None;
    };
    if !wikidot_footnote_literal_div_pair_tail(&before) {
        elements[index] = Element::Text(before);
        return None;
    }
    let Some(container) = take_container_if(elements, index + 1, |container| {
        container.ctype() == ContainerType::Paragraph && !container.elements().is_empty()
    }) else {
        elements[index] = Element::Text(before);
        return None;
    };
    let attrs = container.attributes().clone();
    let mut children: Vec<Element<'t>> = (*container).into();
    let tail_slot = children.remove(0);
    let Element::Text(tail) = tail_slot else {
        children.insert(0, tail_slot);
        elements.insert(
            index + 1,
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                children,
                attrs,
            ))),
        );
        elements[index] = Element::Text(before);
        return None;
    };
    elements.remove(index);
    Some((before, tail, children))
}

fn take_blockquote_paragraphs<'t>(
    elements: &mut Vec<Element<'t>>,
    index: usize,
) -> Option<Vec<Vec<Element<'t>>>> {
    let mut slot = Element::LineBreak;
    std::mem::swap(&mut slot, &mut elements[index]);
    let Element::Container(container) = slot else {
        elements[index] = slot;
        return None;
    };
    if container.ctype() != ContainerType::Blockquote {
        elements[index] = Element::Container(container);
        return None;
    }
    let attrs = container.attributes().clone();
    let children: Vec<Element<'t>> = (*container).into();
    let mut paragraphs = Vec::with_capacity(children.len());
    let mut iter = children.into_iter();
    while let Some(child) = iter.next() {
        match child {
            Element::Container(paragraph)
                if paragraph.ctype() == ContainerType::Paragraph =>
            {
                paragraphs.push(paragraph);
            }
            other => {
                let mut restored = Vec::with_capacity(paragraphs.len() + 1);
                restored.extend(paragraphs.into_iter().map(Element::Container));
                restored.push(other);
                restored.extend(iter);
                elements[index] = Element::Container(Box::new(Container::new(
                    ContainerType::Blockquote,
                    restored,
                    attrs,
                )));
                return None;
            }
        }
    }
    elements.remove(index);
    Some(paragraphs.into_iter().map(|p| (*p).into()).collect())
}

pub const BLOCK_FOOTNOTE_BLOCK: BlockRule = BlockRule {
    kind: BlockKind::FootnoteBlock,
    name: "block-footnote-block",
    accepts_names: &["footnoteblock"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_footnote_block,
};

fn apply_wikidot_footnote_body_source_adjustments<'t>(
    body: &'t str,
    elements: &mut Vec<Element<'t>>,
) {
    if wikidot_footnote_has_trimmed_leading_break(body) {
        while matches!(elements.first(), Some(Element::LineBreak)) {
            elements.remove(0);
        }
    }
    if !wikidot_footnote_has_single_break_witness(body)
        && wikidot_footnote_visible_body_empty(body)
    {
        elements.clear();
    } else if wikidot_footnote_apply_trailing_underscore_break(body, elements) {
    } else if !elements.is_empty()
        && !matches!(elements.last(), Some(Element::LineBreak))
        && wikidot_footnote_has_trailing_control_witness(body)
    {
        elements.push(Element::LineBreak);
    }
    if !elements.is_empty()
        && matches!(elements.first(), Some(Element::LineBreak))
        && wikidot_footnote_separator_visible(body)
    {
        elements.insert(0, Element::LiteralText(Cow::Borrowed(" ")));
    }
    if let Some((line, blank_before)) =
        wikidot_footnote_malformed_trailing_colon_line(body)
    {
        wikidot_footnote_strip_trailing_text(elements, line);
        wikidot_footnote_strip_malformed_empty_definition(elements, line);
        if !blank_before
            && !elements.is_empty()
            && !matches!(elements.last(), Some(Element::LineBreak))
        {
            elements.push(Element::LineBreak);
        }
    }
    if let Some((line, text)) = wikidot_footnote_trailing_center_line(body)
        && wikidot_footnote_strip_trailing_text(elements, line)
    {
        if matches!(elements.last(), Some(Element::LineBreak)) {
            elements.pop();
        }
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert(
            "style",
            cow!(crate::tree::Alignment::Center.wd_html_style())
        ));
        elements.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(cow!(text))],
            attributes,
        ))));
    }
}

pub(in crate::parsing::rule::impls::block) fn parse_footnote_ref<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing footnote ref block (in-head {in_head})");

    if parser.settings().layout.legacy() && name != "footnote" {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.in_footnote() {
        return Err(parser.make_err(if parser.settings().layout.legacy() {
            ParseErrorKind::RuleFailed
        } else {
            ParseErrorKind::FootnotesNested
        }));
    }

    if parser.settings().layout.legacy()
        && parser
            .full_text()
            .inner()
            .get(opener_start + "[[footnote]]".len()..)
            .is_none_or(|rest| !rest.contains("[[/footnote]]"))
        && !parser.has_body_end_block(&BLOCK_FOOTNOTE)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && parser.in_wikidot_bibliography_body()
        && wikidot_unclosed_before_bibliography_closer(parser, opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let parser = &mut ParserWrap::new(parser);
    parser.set_wikidot_footnote_body_head_byte(Some(opener_start));

    assert!(!flag_star, "Footnote reference doesn't allow star flag");
    assert!(!flag_score, "Footnote reference doesn't allow score flag");
    assert_block_name(&BLOCK_FOOTNOTE, name);

    parser.get_head_none(&BLOCK_FOOTNOTE, in_head)?;

    let suppress_wikidot_body_reference = parser.settings().layout.legacy()
        && (wikidot_bare_quote_line_before_footnote(parser, opener_start)
            || wikidot_quoted_footnote_inside_quote_div(parser, opener_start));
    let control_before_footnote = parser.settings().layout.legacy()
        && wikidot_discarded_control_before_footnote(parser, opener_start);

    if parser.settings().layout.legacy() {
        parser.arm_footnote_zone();
        parser.detach_quote_context();
    }

    let body = parser.get_body_elements(&BLOCK_FOOTNOTE, true)?;
    if parser.settings().layout.legacy()
        && wikidot_quote_close_tail_at(parser, opener_start)
    {
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) && parser.step().is_ok()
        {}
    }
    let yielded_close = if parser.settings().layout.legacy() {
        wikidot_leave_enclosing_closer_for_parent(parser)?
    } else {
        None
    };
    if yielded_close.is_some() {
        wikidot_consume_pending_footnote_ref_closer(parser)?;
    }
    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_FOOTNOTE);
    let keep_swallowed_token_break = parser.settings().layout.legacy()
        && wikidot_fused_close_swallowed_token(parser.full_text().inner(), opener_start);
    let (mut elements, errors, _) = body.into();
    let sole_dissolved_list_break = parser.settings().layout.legacy()
        && matches!(elements.as_slice(), [Element::LineBreak]);
    let preserve_leading_ff_paragraph = parser.settings().layout.legacy()
        && wikidot_footnote_body_source(parser.full_text().inner(), opener_start)
            .is_some_and(wikidot_footnote_has_leading_ff_paragraph_break);

    if elements.len() == 1 {
        match elements.pop().unwrap() {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && !preserve_leading_ff_paragraph =>
            {
                let mut new_elements: Vec<Element> = (*container).into();
                elements.append(&mut new_elements);
            }

            element => elements.push(element),
        };
    } else if parser.settings().layout.legacy()
        && !preserve_leading_ff_paragraph
        && !elements.is_empty()
        && let Some(container) = take_container_if(&mut elements, 0, |container| {
            container.ctype() == ContainerType::Paragraph
        })
    {
        let mut first: Vec<Element> = (*container).into();
        if matches!(
            elements.first(),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        ) && wikidot_footnote_body_source(parser.full_text().inner(), opener_start)
            .is_some_and(wikidot_footnote_has_blank_before_unscored_list)
        {
            shield_wikidot_em_dash_text(&mut first);
        }
        first.append(&mut elements);
        elements = first;
    }

    if parser.settings().layout.legacy()
        && !preserve_leading_ff_paragraph
        && let Some(body) =
            wikidot_footnote_body_source(parser.full_text().inner(), opener_start)
    {
        unwrap_wikidot_scored_inline_blank_paragraphs(&mut elements, body);
    }

    if preserve_leading_ff_paragraph {
        wikidot_wrap_leading_ff_literal_div(&mut elements);
    }

    if parser.settings().layout.legacy()
        && !keep_swallowed_token_break
        && let Some(Element::Container(container)) = elements.last_mut()
        && container.ctype() == ContainerType::Paragraph
        && matches!(container.elements().last(), Some(Element::LineBreak))
    {
        container.elements_mut().pop();
    }
    if parser.settings().layout.legacy()
        && matches!(
            elements.as_slice(),
            [.., Element::Code(_), Element::LineBreak]
        )
    {
        elements.pop();
    }
    if parser.settings().layout.legacy()
        && !keep_swallowed_token_break
        && !sole_dissolved_list_break
        && matches!(elements.last(), Some(Element::LineBreak))
    {
        elements.pop();
    }
    if parser.settings().layout.legacy() {
        restore_wikidot_footnote_first_body_line(
            &mut elements,
            parser.full_text().inner(),
            opener_start,
        );
        if let Some(body) =
            wikidot_footnote_body_source(parser.full_text().inner(), opener_start)
        {
            apply_wikidot_footnote_body_source_adjustments(body, &mut elements);
        }
    }
    if parser.settings().layout.legacy() {
        let repaired =
            crate::parsing::footnote::repair_wikidot_footnote_list_chrome(&mut elements);
        let note_took_the_list_break = parser.take_suppress_footnote_list_break();
        let closer_marker = wikidot_footnote_closer_line_marker(parser, opener_start);
        match closer_marker {
            Some(WikidotFootnoteCloserLine::List {
                marker,
                separated,
                blank_before,
            }) => {
                let trailing = wikidot_footnote_trailing_text(&elements);
                let body_ends_with_marker =
                    trailing.trim_end_matches([' ', '\t']) == marker;
                let sole_marker = matches!(
                    elements.as_slice(),
                    [Element::Text(text)] if text.as_ref() == marker
                ) && wikidot_empty_body_list_close(
                    parser.full_text().inner(),
                    opener_start,
                );
                let body_ends_with_paragraph = matches!(
                    elements.last(),
                    Some(Element::Container(container))
                        if container.ctype() == ContainerType::Paragraph
                );
                if blank_before {
                    if !(body_ends_with_marker && body_ends_with_paragraph) {
                        wikidot_footnote_strip_trailing_marker(&mut elements, marker);
                        pop_trailing_line_break(&mut elements);
                        elements.push(wikidot_footnote_marker_paragraph(marker));
                    }
                } else if matches!(elements.last(), Some(Element::List { .. })) {
                    elements.push(wikidot_footnote_marker_paragraph(marker));
                } else if !sole_marker && (separated || !body_ends_with_marker) {
                    if !elements.is_empty()
                        && !matches!(elements.last(), Some(Element::LineBreak))
                    {
                        elements.push(Element::LineBreak);
                    }
                    elements.push(text!(marker));
                }
            }
            Some(WikidotFootnoteCloserLine::QuotedList { marker, literal }) => {
                let trailing = wikidot_footnote_trailing_text(&elements);
                let trailing = trailing.trim_end_matches([' ', '\t']);
                if !elements.is_empty()
                    && !trailing.ends_with(marker)
                    && trailing != literal
                {
                    elements.push(Element::Container(Box::new(Container::new(
                        ContainerType::Blockquote,
                        vec![Element::Container(Box::new(Container::new(
                            ContainerType::Paragraph,
                            vec![text!(marker)],
                            AttributeMap::new(),
                        )))],
                        AttributeMap::new(),
                    ))));
                }
            }
            Some(WikidotFootnoteCloserLine::Literal {
                marker,
                separated,
                blank_before,
            }) => {
                let marker_text = wikidot_footnote_literal_text(&marker);
                let trailing = wikidot_footnote_trailing_text(&elements);
                let body_ends_with_marker = matches!(
                    trailing.trim_end_matches([' ', '\t']),
                    text if text == marker.as_ref() || text == marker_text.as_str()
                );
                if blank_before {
                    let body_ends_with_paragraph = matches!(
                        elements.last(),
                        Some(Element::Container(container))
                            if container.ctype() == ContainerType::Paragraph
                    );
                    if !(body_ends_with_marker && body_ends_with_paragraph) {
                        wikidot_footnote_strip_trailing_marker(&mut elements, &marker);
                        pop_trailing_line_break(&mut elements);
                        elements.push(wikidot_footnote_marker_paragraph(&marker));
                    }
                } else if separated || !body_ends_with_marker {
                    clear_sole_line_break(&mut elements);
                    if !elements.is_empty()
                        && !matches!(elements.last(), Some(Element::LineBreak))
                    {
                        elements.push(Element::LineBreak);
                    }
                    elements.push(Element::Text(marker));
                }
            }
            Some(WikidotFootnoteCloserLine::HorizontalRule) => {
                elements.push(Element::HorizontalRule);
            }
            Some(WikidotFootnoteCloserLine::ContentSeparator(marker)) => {
                if elements.is_empty() {
                    elements.push(Element::Text(marker));
                } else {
                    elements.push(Element::ContentSeparator);
                }
            }
            Some(WikidotFootnoteCloserLine::ClearFloat { kind, marker }) => {
                if elements.is_empty() {
                    elements.push(Element::Text(marker));
                } else {
                    elements.push(Element::ClearFloat(kind));
                }
            }
            Some(WikidotFootnoteCloserLine::DefinitionTerm(text)) => {
                clear_sole_line_break(&mut elements);
                if elements.is_empty()
                    && !wikidot_joined_definition_term_swallows_footnote(
                        parser.full_text().inner(),
                        opener_start,
                    )
                {
                    elements.push(Element::Text(text));
                }
            }
            Some(WikidotFootnoteCloserLine::Suppressed) => {}
            None if !note_took_the_list_break => {
                append_wikidot_footnote_trailing_list_break(&mut elements, !repaired);
            }
            None => {}
        }
    }

    if parser.settings().layout.legacy()
        && wikidot_footnote_in_bibliography(parser.full_text().inner(), opener_start)
        && let Some(marker) =
            wikidot_marked_bare_close(parser.full_text().inner(), opener_start)
    {
        while matches!(
            elements.as_slice(),
            [.., Element::LineBreak, Element::Text(text)] if text.as_ref() == marker
        ) {
            elements.truncate(elements.len() - 2);
        }
    }

    if parser.settings().layout.legacy() {
        restore_wikidot_footnote_trailing_colon_line(
            &mut elements,
            parser.full_text().inner(),
            opener_start,
        );
    }

    if parser.settings().layout.legacy() {
        restore_wikidot_footnote_continuation_break(&mut elements);
        bare_wikidot_footnote_spent_quote_tail(&mut elements);
        merge_wikidot_footnote_literal_div_tail(&mut elements);
        repair_wikidot_footnote_bibliography_marker_line(parser, &mut elements);
        restore_wikidot_literal_block_line_break(&mut elements);
    }

    let row_tail = if parser.settings().layout.legacy() {
        footnote_row_tail(parser, &mut elements)
    } else {
        Vec::new()
    };
    let index = parser.push_footnote(elements);
    if !row_tail.is_empty() {
        parser.set_footnote_row_tail(index, row_tail);
    }
    let mut reference = crate::tree::FootnoteRef::new(index);
    reference.preserve_preceding_space = parser.settings().layout.legacy()
        && wikidot_token_space_precedes_footnote(
            parser.full_text().inner(),
            opener_start,
        );
    reference.drop_after_quote_close = parser.settings().layout.legacy()
        && wikidot_footnote_follows_quote_close(parser.full_text().inner(), opener_start);

    if suppress_wikidot_body_reference {
        return ok!(false; Vec::new(), errors);
    }
    let yielded_collapsible = yielded_close
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case("collapsible"));
    let yielded_span = yielded_close
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case("span"));
    if yielded_close.is_none() {
        if !control_before_footnote {
            if fused_close {
                return ok!(true; vec![Element::Footnote(reference), text!("]")], errors);
            }
            return ok!(Element::Footnote(reference), errors);
        }
        let mut reference_elements = vec![
            Element::Delayed(DelayedElement::wikidot_discarded_control_before_footnote()),
            Element::Footnote(reference),
        ];
        if fused_close {
            reference_elements.push(text!("]"));
        }
        return ok!(reference_elements, errors);
    }
    let mut reference_elements = Vec::new();
    if control_before_footnote {
        reference_elements.push(Element::Delayed(
            DelayedElement::wikidot_discarded_control_before_footnote(),
        ));
    }
    if yielded_collapsible {
        reference_elements.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Footnote(reference)],
            AttributeMap::new(),
        ))));
        parser.set_footnote_block();
        reference_elements.push(Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        });
    } else {
        reference_elements.push(Element::Footnote(reference));
        if yielded_span {
            reference_elements.push(Element::Partial(PartialElement::InlineSpanClose(
                Box::new(cow!("[[/span]]")),
            )));
        }
    }
    if fused_close {
        reference_elements.push(text!("]"));
    }
    ok!(reference_elements, errors)
}

fn wikidot_discarded_control_before_footnote(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    parser
        .full_text()
        .inner()
        .get(..opener_start)
        .and_then(|prefix| prefix.chars().next_back())
        .is_some_and(|character| {
            crate::parsing::is_discarded_control(character) && !character.is_whitespace()
        })
}

const WIKIDOT_PHP_TRIM: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\u{000b}'];

fn wikidot_footnote_body_source(source: &str, opener_start: usize) -> Option<&str> {
    let opener_end = opener_start + source.get(opener_start..)?.find("]]")? + 2;
    let rest = source.get(opener_end..)?;
    let close = rest.to_ascii_lowercase().find("[[/footnote]]")?;
    rest.get(..close)
}

fn wikidot_footnote_trimmed_body(body: &str) -> &str {
    body.trim_matches(WIKIDOT_PHP_TRIM)
}

fn unwrap_wikidot_scored_inline_blank_paragraphs<'t>(
    elements: &mut Vec<Element<'t>>,
    body: &str,
) {
    let mut remaining = count_leading_scored_closer_collapsed_blanks(body);
    if remaining == 0 {
        return;
    }
    let mut index = 1;
    while remaining > 0 && index < elements.len() {
        let prev_is_inline_block = matches!(
            &elements[index - 1],
            Element::Anchor { .. }
                | Element::List { .. }
                | Element::Partial(
                    PartialElement::InlineSpanClose(_)
                        | PartialElement::InlineAnchorClose(_)
                )
        ) || matches!(
            &elements[index - 1],
            Element::Container(container) if container.ctype() == ContainerType::Span
        );
        if prev_is_inline_block
            && let Some(container) = take_container_if(elements, index, |container| {
                container.ctype() == ContainerType::Paragraph
                    && container.attributes().get().is_empty()
            })
        {
            let children: Vec<Element<'t>> = (*container).into();
            let added = children.len();
            elements.splice(index..index, children);
            remaining -= 1;
            index += added.max(1);
        } else if matches!(
            &elements[index],
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Paragraph
                        | ContainerType::Div
                        | ContainerType::Blockquote
                        | ContainerType::Header(_)
                )
        ) {
            break;
        } else {
            index += 1;
        }
    }
}

fn count_leading_scored_closer_collapsed_blanks(body: &str) -> usize {
    let trimmed = wikidot_footnote_trimmed_body(body);
    let bytes = trimmed.as_bytes();
    let mut closer_count = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'\n' {
                let end = j + 1;
                let before = &trimmed[..i];
                let after = &trimmed[end..];
                let closer_collapsed = wikidot_ends_with_closed_scored_inline(before);
                let opener_collapsed = wikidot_starts_with_closed_scored_inline(after);
                if closer_collapsed {
                    closer_count += 1;
                }
                if !closer_collapsed
                    && !opener_collapsed
                    && !wikidot_blank_inside_explicit_list(before, after)
                {
                    break;
                }
                i = end;
                continue;
            } else if j < bytes.len()
                && wikidot_ends_with_closed_explicit_list(&trimmed[..i])
            {
                closer_count += 1;
            }
        }
        i += 1;
    }
    closer_count
}

fn wikidot_ends_with_closed_explicit_list(before: &str) -> bool {
    let lower = before.trim_end_matches([' ', '\t']).to_ascii_lowercase();
    lower.ends_with("[[/ul]]") || lower.ends_with("[[/ol]]")
}

fn wikidot_footnote_has_blank_before_unscored_list(body: &str) -> bool {
    let trimmed = wikidot_footnote_trimmed_body(body);
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i + 1;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'\n' {
                let after = trimmed[j + 1..].trim_start_matches([' ', '\t']);
                let lower = after.to_ascii_lowercase();
                if (lower.starts_with("[[ul") || lower.starts_with("[[ol"))
                    && !lower.starts_with("[[ul_")
                    && !lower.starts_with("[[ol_")
                    && let Some(tail) = lower.get(4..)
                    && (tail.starts_with("]]")
                        || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace))
                {
                    return true;
                }
                return false;
            }
        }
        i += 1;
    }
    false
}

fn shield_wikidot_em_dash_text<'t>(elements: &mut [Element<'t>]) {
    for element in elements {
        if let Element::Text(text) = element
            && (text.contains("--") || text.contains('\u{2014}'))
        {
            let replaced = text.replace("--", "\u{2014}");
            *element = Element::LiteralText(Cow::Owned(replaced));
        }
    }
}

fn wikidot_blank_inside_explicit_list(before: &str, after: &str) -> bool {
    let after_lower = after.to_ascii_lowercase();
    if !after_lower.contains("[[/ul]]") && !after_lower.contains("[[/ol]]") {
        return false;
    }
    let lower = before.to_ascii_lowercase();
    let mut depth = 0usize;
    let mut pos = 0usize;
    while pos < lower.len() {
        let rest = &lower[pos..];
        if rest.starts_with("[[/ul]]") || rest.starts_with("[[/ol]]") {
            depth = depth.saturating_sub(1);
            pos += 7;
            continue;
        }
        if rest.starts_with("[[ul") || rest.starts_with("[[ol") {
            let after_name = &rest[4..];
            let tail = after_name.strip_prefix('_').unwrap_or(after_name);
            if (tail.starts_with("]]")
                || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace))
                && let Some(end_bracket) = tail.find("]]")
            {
                depth += 1;
                pos += 4 + (after_name.len() - tail.len()) + end_bracket + 2;
                continue;
            }
        }
        pos += rest.chars().next().map_or(1, char::len_utf8);
    }
    depth > 0
}

fn wikidot_ends_with_closed_scored_inline(before: &str) -> bool {
    let trimmed = before.trim_end_matches([' ', '\t']);
    let lower = trimmed.to_ascii_lowercase();
    let tag = if lower.ends_with("[[/span]]") {
        "span"
    } else if lower.ends_with("[[/a]]") {
        "a"
    } else if lower.ends_with("[[/ul]]") {
        "ul"
    } else if lower.ends_with("[[/ol]]") {
        "ol"
    } else {
        return false;
    };
    let open_prefix = format!("[[{tag}");
    let close_tok = format!("[[/{tag}]]");
    let mut stack = Vec::new();
    let mut last_closed_scored = false;
    let mut pos = 0;
    while pos < lower.len() {
        let rest = &lower[pos..];
        if rest.starts_with(&close_tok) {
            last_closed_scored = stack.pop().unwrap_or(false);
            pos += close_tok.len();
            continue;
        }
        if rest.starts_with(&open_prefix) {
            let after_name = &rest[open_prefix.len()..];
            let (scored, tail) = if let Some(t) = after_name.strip_prefix('_') {
                (true, t)
            } else {
                (false, after_name)
            };
            if (tail.starts_with("]]")
                || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace))
                && let Some(end_bracket) = tail.find("]]")
            {
                stack.push(scored);
                pos += open_prefix.len() + usize::from(scored) + end_bracket + 2;
                continue;
            }
        }
        pos += rest.chars().next().map_or(1, char::len_utf8);
    }
    last_closed_scored
}

fn wikidot_starts_with_closed_scored_inline(after: &str) -> bool {
    let trimmed = after.trim_start_matches([' ', '\t']);
    let lower = trimmed.to_ascii_lowercase();
    let (tag, tail) = if let Some(t) = lower.strip_prefix("[[span_") {
        ("span", t)
    } else if let Some(t) = lower.strip_prefix("[[a_") {
        ("a", t)
    } else if let Some(t) = lower.strip_prefix("[[ul_") {
        ("ul", t)
    } else if let Some(t) = lower.strip_prefix("[[ol_") {
        ("ol", t)
    } else {
        return false;
    };
    if !(tail.starts_with("]]")
        || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace))
    {
        return false;
    }
    let Some(end_bracket) = tail.find("]]") else {
        return false;
    };
    tail[end_bracket + 2..].contains(&format!("[[/{tag}]]"))
}

fn wikidot_wrap_leading_ff_literal_div<'t>(elements: &mut [Element<'t>]) {
    if elements.len() != 1 {
        return;
    }
    let stripped = match &elements[0] {
        Element::Text(text) => text
            .strip_prefix('\n')
            .filter(|stripped| stripped.starts_with("[[div]]"))
            .map(str::to_owned),
        _ => None,
    };
    if let Some(stripped) = stripped {
        elements[0] = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Owned(stripped))],
            AttributeMap::new(),
        )));
    }
}

fn wikidot_footnote_has_leading_ff_paragraph_break(body: &str) -> bool {
    let bytes = body.as_bytes();
    let mut index = 0;
    let mut form_feed = false;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => break,
            0x0c => form_feed = true,
            b' ' | b'\t' | b'\r' | 0x00 | 0x0b => {}
            _ => return false,
        }
        index += 1;
    }
    form_feed && bytes.get(index) == Some(&b'\n') && bytes.get(index + 1) == Some(&b'\n')
}

fn wikidot_footnote_has_trimmed_leading_break(body: &str) -> bool {
    let mut control = false;
    for character in body.chars() {
        if character == '\n' {
            return control;
        }
        if !WIKIDOT_PHP_TRIM.contains(&character) {
            return false;
        }
        control |= crate::parsing::is_discarded_control(character);
    }
    false
}

fn wikidot_footnote_has_single_break_witness(body: &str) -> bool {
    let bytes = wikidot_footnote_trimmed_body(body).as_bytes();
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] != b'\n'
            && bytes[index + 1] == b'\n'
            && (index + 2 == bytes.len() || bytes[index + 2] != b'\n')
        {
            return true;
        }
        index += 1;
    }
    false
}

fn wikidot_footnote_without_comments(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(start) = lower.find("[!--") else {
            out.push_str(rest);
            break;
        };
        let after = &rest[start + 4..];
        let Some(end) = lower[start + 4..].find("--]") else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        rest = &after[end + 3..];
    }
    out
}

fn wikidot_footnote_without_empty_raws(body: &str) -> String {
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'@' {
            let mut end = index;
            while end < bytes.len() && bytes[end] == b'@' {
                end += 1;
            }
            if end - index != 4 {
                out.push_str(&body[index..end]);
            }
            index = end;
        } else {
            let character = body[index..]
                .chars()
                .next()
                .expect("index is on a character boundary");
            out.push(character);
            index += character.len_utf8();
        }
    }
    out
}

fn wikidot_footnote_visible_body_empty(body: &str) -> bool {
    let stripped =
        wikidot_footnote_without_empty_raws(&wikidot_footnote_without_comments(body));
    stripped
        .chars()
        .filter(|character| !crate::parsing::is_discarded_control(*character))
        .all(|character| WIKIDOT_PHP_TRIM.contains(&character))
}

fn wikidot_footnote_separator_visible(body: &str) -> bool {
    let stripped =
        wikidot_footnote_without_empty_raws(&wikidot_footnote_without_comments(body));
    wikidot_footnote_trimmed_body(&stripped)
        .chars()
        .take_while(|character| *character != '\n')
        .any(|character| !matches!(character as u32, 0x00..=0x1a | 0x1c..=0x20))
}

fn wikidot_footnote_edge_control_witness(byte: u8) -> bool {
    matches!(byte, 0x01..=0x08 | 0x0c | 0x0e..=0x1a | 0x1c..=0x1f)
}

fn wikidot_footnote_apply_trailing_underscore_break<'t>(
    body: &'t str,
    elements: &mut Vec<Element<'t>>,
) -> bool {
    let is_trim =
        |c: char| c.is_ascii_whitespace() || matches!(c, '\0' | '\u{0001}' | '\u{001f}');
    let mut trimmed_end = body.trim_end_matches(is_trim);
    while let Some(before_close) = trimmed_end.strip_suffix("--]") {
        let Some(open) = before_close.rfind("[!--") else {
            break;
        };
        trimmed_end = before_close[..open].trim_end_matches(is_trim);
    }
    let trimmed = trimmed_end.trim_start_matches(is_trim);
    if !trimmed.ends_with(" _") || elements.is_empty() {
        return false;
    }
    if matches!(elements.last(), Some(Element::LineBreaks(_))) {
        return true;
    }
    let after_trimmed = &body[trimmed_end.len()..];
    if after_trimmed.contains('\n') {
        elements.push(Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()));
        return true;
    }
    let stripped = match elements.last_mut() {
        Some(Element::Text(text)) => {
            if let Some(prefix) = text.strip_suffix('_') {
                let prefix = prefix.trim_end_matches([' ', '\t']);
                if prefix.is_empty() {
                    elements.pop();
                } else {
                    *text = Cow::Owned(prefix.to_owned());
                }
                true
            } else {
                false
            }
        }
        _ => false,
    };
    if stripped {
        while let Some(Element::Text(text)) = elements.last_mut() {
            let trimmed_text = text.trim_end_matches([' ', '\t']);
            if trimmed_text.is_empty() {
                elements.pop();
            } else {
                if trimmed_text.len() != text.len() {
                    *text = Cow::Owned(trimmed_text.to_owned());
                }
                break;
            }
        }
        elements.push(Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()));
    }
    stripped
}

fn wikidot_footnote_has_trailing_control_witness(body: &str) -> bool {
    let bytes = wikidot_footnote_trimmed_body(body).as_bytes();
    let mut end = bytes.len();
    while end > 0 && wikidot_footnote_edge_control_witness(bytes[end - 1]) {
        end -= 1;
    }
    end < bytes.len() && end >= 2 && bytes[end - 1] == b'\n' && bytes[end - 2] != b'\n'
}

fn wikidot_footnote_malformed_trailing_colon_line(body: &str) -> Option<(&str, bool)> {
    let trimmed = wikidot_footnote_trimmed_body(body);
    let line_start = trimmed.rfind('\n').map_or(0, |index| index + 1);
    if line_start == 0 {
        return None;
    }
    let blank_before = line_start >= 2 && trimmed.as_bytes()[line_start - 2] == b'\n';
    let previous = &trimmed[..line_start - 1];
    let previous_start = previous.rfind('\n').map_or(0, |index| index + 1);
    let previous = &previous[previous_start..];
    let previous_bytes = previous.as_bytes();
    if previous_bytes.first() == Some(&b':')
        && previous_bytes
            .get(1)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
    {
        return None;
    }
    let line = &trimmed[line_start..];
    let bytes = line.as_bytes();
    if bytes.len() < 3 || bytes[0] != b':' || !matches!(bytes[1], b' ' | b'\t') {
        return None;
    }
    if line[2..].contains(" : ") {
        return None;
    }
    Some((line, blank_before))
}

fn wikidot_footnote_trailing_center_line(body: &str) -> Option<(&str, &str)> {
    let trimmed = wikidot_footnote_trimmed_body(body);
    let line_start = trimmed.rfind('\n').map_or(0, |index| index + 1);
    if line_start == 0 {
        return None;
    }
    let before = &trimmed[..line_start - 1];
    if !before.lines().any(|line| !line.trim().is_empty()) {
        return None;
    }
    let line = &trimmed[line_start..];
    let rest = line
        .strip_prefix("= ")
        .or_else(|| line.strip_prefix("=\t"))?;
    if rest.trim().is_empty() {
        return None;
    }
    Some((line, rest))
}

fn wikidot_footnote_strip_malformed_empty_definition<'t>(
    elements: &mut Vec<Element<'t>>,
    line: &str,
) {
    let Some(rest) = line.strip_prefix(": ").or_else(|| line.strip_prefix(":\t")) else {
        return;
    };
    let Some(key) = rest.strip_suffix(" :") else {
        return;
    };
    if key.trim().is_empty() {
        return;
    }
    let matches_empty_definition = matches!(
        elements.last(),
        Some(Element::DefinitionList(items))
            if items.len() == 1
                && items[0].key_string == key
                && items[0].value_elements.is_empty()
    );
    if matches_empty_definition {
        elements.pop();
    }
}

fn wikidot_footnote_strip_trailing_text<'t>(
    elements: &mut Vec<Element<'t>>,
    text: &str,
) -> bool {
    let target: String = text
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();
    if target.is_empty() {
        return false;
    }
    let target_len = target.chars().count();
    let mut collected = String::new();
    let mut trailing = Vec::new();
    while let Some(text) = pop_trailing_text(elements) {
        collected.insert_str(0, &text);
        trailing.push(text);
        if collected
            .chars()
            .filter(|character| !character.is_ascii_whitespace())
            .count()
            > target_len + 8
        {
            break;
        }
    }
    let tail: String = collected
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();
    if !tail.ends_with(&target) {
        for text in trailing.into_iter().rev() {
            elements.push(Element::Text(text));
        }
        return false;
    }
    let mut needed = target_len;
    let mut kept = Vec::new();
    for chunk in trailing {
        if needed == 0 {
            kept.push(chunk);
            continue;
        }
        let mut characters: Vec<char> = chunk.chars().collect();
        while let Some(character) = characters.pop() {
            if !character.is_ascii_whitespace() {
                needed -= 1;
            }
            if needed == 0 {
                break;
            }
        }
        if !characters.is_empty() {
            kept.push(Cow::Owned(characters.into_iter().collect()));
        }
    }
    for chunk in kept.into_iter().rev() {
        elements.push(Element::Text(chunk));
    }
    true
}

fn restore_wikidot_literal_block_line_break(elements: &mut Vec<Element<'_>>) {
    for index in 1..elements.len() {
        let Element::Text(text) = &mut elements[index] else {
            continue;
        };
        if !text.as_ref().eq_ignore_ascii_case("\n[[div]][[/div]]") {
            continue;
        }
        let rest = text.trim_start_matches('\n').to_owned();
        *text = Cow::Owned(rest);
        elements.insert(index, Element::LineBreak);
    }
}

fn wikidot_bare_quote_line_before_footnote(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    if opener_start == 0 || source.as_bytes().get(opener_start - 1) != Some(&b'\n') {
        return false;
    }
    let previous_end = opener_start - 1;
    let previous_start = source[..previous_end]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let previous = &source[previous_start..previous_end];
    (previous.starts_with('>')
        && previous
            .as_bytes()
            .get(1)
            .is_some_and(|byte| !matches!(byte, b' ' | b'\t')))
        || crate::preproc::whitespace::wikidot_marked_backslash_head(previous)
}

fn wikidot_quoted_footnote_inside_quote_div(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let prefix = &source[line_start..opener_start];
    if !prefix.starts_with('>')
        || !prefix[1..]
            .chars()
            .all(|character| matches!(character, ' ' | '\t' | '>'))
    {
        return false;
    }
    source[..line_start].contains("[[div]]")
        && source[opener_start..].contains("[[/div]]")
}

fn wikidot_unclosed_before_bibliography_closer(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let Some(region) = source.get(opener_start..) else {
        return false;
    };
    let footnote_close = region
        .to_ascii_lowercase()
        .find("[[/footnote]]")
        .map(|index| opener_start + index);
    let bibliography_close = region
        .to_ascii_lowercase()
        .find("[[/bibliography]]")
        .map(|index| opener_start + index);
    matches!((footnote_close, bibliography_close), (None, Some(_)))
}

fn wikidot_quote_close_tail_at(parser: &Parser<'_, '_>, opener_start: usize) -> bool {
    let source = parser.full_text().inner();
    let Some(before) = source.get(opener_start..parser.current().span_start()) else {
        return false;
    };
    let Some(closer) = before.rfind("[[/footnote]]") else {
        return false;
    };
    let closer_end = opener_start + closer + "[[/footnote]]".len();
    let Some(tail) = source.get(closer_end..parser.current().span_end()) else {
        return false;
    };
    if tail.is_empty()
        || tail.contains(['\n', '\r'])
        || tail.trim_start().starts_with("[[")
    {
        return false;
    }
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let opener_prefix = source[line_start..opener_start].trim_end_matches([' ', '\t']);
    if !opener_prefix.ends_with('>') {
        return false;
    }
    let close_line_start = source[..opener_start + closer]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let close_prefix =
        source[close_line_start..opener_start + closer].trim_end_matches([' ', '\t']);
    !close_prefix.is_empty() && close_prefix.chars().all(|ch| ch == '>')
}

fn wikidot_footnote_follows_quote_close(source: &str, opener_start: usize) -> bool {
    const CLOSER: &str = "[[/footnote]]";
    let Some(before) = source.get(..opener_start) else {
        return false;
    };
    let trimmed = before.trim_end_matches([' ', '\t', '\n', '\r']);
    let Some(prefix) = trimmed.strip_suffix(CLOSER) else {
        return false;
    };
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let line = prefix[line_start..].trim_end_matches([' ', '\t']);
    if line.is_empty() || !line.chars().all(|ch| ch == '>') {
        return false;
    }
    source[..line_start].contains("> [[footnote]]")
}

fn restore_wikidot_footnote_first_body_line(
    elements: &mut Vec<Element<'_>>,
    source: &str,
    opener_start: usize,
) {
    let Some(line) = wikidot_footnote_first_body_line(source, opener_start) else {
        return;
    };
    if line.contains("[[") {
        return;
    }
    let quote_len = line.bytes().take_while(|byte| *byte == b'>').count();
    if quote_len >= 2 {
        let mut replacement =
            crate::preproc::typography::WIKIDOT_RIGHT_GUILLEMET_SENTINEL_STR
                .repeat(quote_len / 2);
        if quote_len % 2 == 1 {
            replacement.push('>');
        }
        if let Some(Element::Text(text)) = elements.first_mut()
            && text
                .as_ref()
                .bytes()
                .take_while(|byte| *byte == b'>')
                .count()
                == quote_len
        {
            let tail = text[quote_len..].to_string();
            *text = Cow::Owned(format!("{replacement}{tail}"));
        }
    } else if quote_len == 1 && elements.is_empty() {
        elements.push(Element::Text(Cow::Owned(line.to_owned())));
    } else if line.starts_with("= ")
        && line.len() > 2
        && !matches!(elements.first(), Some(Element::Text(text)) if text.as_ref() == "= ")
    {
        elements.insert(0, text!("= "));
    }
}

fn wikidot_footnote_first_body_line(source: &str, opener_start: usize) -> Option<&str> {
    let offset = source.get(opener_start..)?.find("]]")?;
    let opener_end = opener_start + offset + 2;
    let rest = source.get(opener_end..)?;
    let rest = rest
        .strip_prefix('\n')
        .or_else(|| rest.strip_prefix("\r\n"))?;
    let end = rest.find('\n').unwrap_or(rest.len());
    Some(rest[..end].trim_end_matches('\r'))
}

fn restore_wikidot_footnote_continuation_break(elements: &mut Vec<Element<'_>>) {
    for index in 1..elements.len().saturating_sub(3) {
        let matches_shape = matches!(
            &elements[index..index + 4],
            [
                Element::Text(first),
                Element::Text(second),
                Element::Text(space),
                Element::Collapsible { .. },
            ] if first.as_ref() == ":" && second.as_ref() == ":" && space.as_ref() == " "
        );
        if matches_shape {
            elements.insert(index, Element::LineBreak);
            return;
        }
    }
}

fn wikidot_footnote_in_bibliography(source: &str, opener_start: usize) -> bool {
    const BIBLIOGRAPHY_OPEN: &str = "[[bibliography]]";
    let Some(before) = source.get(..opener_start) else {
        return false;
    };
    let Some(open) = before.rfind(BIBLIOGRAPHY_OPEN) else {
        return false;
    };
    source[open + BIBLIOGRAPHY_OPEN.len()..].starts_with("[[footnote]]")
}

fn wikidot_marked_bare_close(source: &str, opener_start: usize) -> Option<&'static str> {
    let rest = source.get(opener_start..)?;
    let closer = rest.find("[[/footnote]]")?;
    let prefix = &rest[..closer];
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let line = prefix[line_start..].trim_end_matches([' ', '\t']);
    if !line.is_empty() && line.chars().all(|ch| ch == '>') {
        return Some(">");
    }
    if line == "*" {
        return Some("*");
    }
    if line == "#" {
        return Some("#");
    }
    None
}

fn restore_wikidot_footnote_trailing_colon_line<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
    opener_start: usize,
) {
    let Some(body) = wikidot_footnote_body_source(source, opener_start) else {
        return;
    };
    let trimmed = wikidot_footnote_trimmed_body(body);
    let line_start = trimmed.rfind('\n').map_or(0, |index| index + 1);
    if &trimmed[line_start..] != ":" {
        return;
    }

    let paragraph = trimmed[..line_start]
        .split('\n')
        .any(|line| line.starts_with(": "));
    let trailing_colon = matches!(
        elements.last(),
        Some(Element::Text(text)) if text.as_ref() == ":"
    );
    let trailing_colon_paragraph = matches!(
        elements.last(),
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Paragraph
                && matches!(container.elements(), [Element::Text(text)] if text.as_ref() == ":")
    );
    if !paragraph {
        if trailing_colon || trailing_colon_paragraph {
            return;
        }
        if !elements.is_empty() && !matches!(elements.last(), Some(Element::LineBreak)) {
            elements.push(Element::LineBreak);
        }
        elements.push(text!(":"));
        return;
    }
    if trailing_colon_paragraph {
        return;
    }
    if trailing_colon {
        elements.pop();
    } else if matches!(
        elements.last(),
        Some(Element::Text(_) | Element::LiteralText(_))
    ) {
        elements.push(Element::LineBreak);
    }
    elements.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        vec![text!(":")],
        AttributeMap::new(),
    ))));
}

fn wikidot_joined_definition_term_swallows_footnote(
    source: &str,
    opener_start: usize,
) -> bool {
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let term = &source[line_start..opener_start];
    (term.starts_with(": ") || term.starts_with(":\t"))
        && term[2..]
            .chars()
            .any(|character| !character.is_ascii_whitespace())
}

fn wikidot_fused_close_swallowed_token(source: &str, opener_start: usize) -> bool {
    let Some(before) = source.get(opener_start..) else {
        return false;
    };
    let Some(closer) = before.find("[[/footnote]]") else {
        return false;
    };
    let prefix = &before[..closer];
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    if line_start == 0 {
        return false;
    }
    let line = &prefix[line_start..];
    let Some(marker) = line.as_bytes().first() else {
        return false;
    };
    matches!(marker, b'_' | b'*' | b'@')
        && line.len() == 4
        && line.bytes().all(|byte| byte == *marker)
}

fn wikidot_token_space_precedes_footnote(source: &str, opener_start: usize) -> bool {
    let Some(before) = source.get(..opener_start) else {
        return false;
    };
    let line = before.rsplit('\n').next().unwrap_or(before);
    if let Some(rest) = line
        .strip_prefix("## ")
        .or_else(|| line.strip_prefix("** "))
        && rest.trim_start_matches([' ', '\t']) == "****"
    {
        return true;
    }
    let token = before.trim_end_matches([' ', '\t']);
    for (opener, closer) in [("{{", "}}"), ("``", "``")] {
        let Some(rest) = token.strip_suffix(closer) else {
            continue;
        };
        let Some(start) = rest.rfind(opener) else {
            continue;
        };
        let inner = &rest[start + opener.len()..];
        if !inner.is_empty() && inner.chars().all(|ch| matches!(ch, ' ' | '\t')) {
            return true;
        }
    }
    false
}

fn wikidot_leave_enclosing_closer_for_parent<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<String>, ParseError> {
    let Some(name) = parser.wikidot_footnote_at_enclosing_closer() else {
        return Ok(None);
    };
    let close_start = parser.current().span_start();
    let bare = name.strip_suffix('_').unwrap_or(name.as_ref()).to_owned();
    if bare.eq_ignore_ascii_case("span") {
        let close_token = format!("[[/{bare}]]");
        let end_byte = close_start + close_token.len();
        while parser.current().span_start() < end_byte {
            parser.step()?;
        }
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        return Ok(Some(bare));
    }
    let borrowed_state = parser.clone();
    let close_token = format!("[[/{bare}]]");
    let end_byte = close_start + close_token.len();
    while parser.current().span_start() < end_byte {
        parser.step()?;
    }
    if parser.current().token == Token::LineBreak {
        parser.step()?;
    }
    if bare.eq_ignore_ascii_case("collapsible") {
        let footnote_closer = (parser.current().token == Token::LeftBlockEnd)
            .then(|| {
                let mut probe = parser.clone();
                probe
                    .get_end_block()
                    .ok()
                    .is_some_and(|name| name.eq_ignore_ascii_case("footnote"))
                    .then(|| parser.current().span_start())
            })
            .flatten();
        parser.update(&borrowed_state);
        parser.set_yielded_footnote_closer(footnote_closer.is_some());
    }
    Ok(Some(bare))
}

fn wikidot_consume_pending_footnote_ref_closer<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<(), ParseError> {
    if parser.current().token != Token::LeftBlockEnd {
        return Ok(());
    }
    let mut probe = parser.clone();
    let Ok(name) = probe.get_end_block() else {
        return Ok(());
    };
    if !name.eq_ignore_ascii_case("footnote") {
        return Ok(());
    }
    parser.update(&probe);
    let _ = parser.get_end_block();
    Ok(())
}

enum WikidotFootnoteCloserLine<'t> {
    List {
        marker: &'static str,
        separated: bool,
        blank_before: bool,
    },
    QuotedList {
        marker: &'static str,
        literal: Cow<'t, str>,
    },
    Literal {
        marker: Cow<'t, str>,
        separated: bool,
        blank_before: bool,
    },
    HorizontalRule,
    ContentSeparator(Cow<'t, str>),
    ClearFloat {
        kind: ClearFloat,
        marker: Cow<'t, str>,
    },
    DefinitionTerm(Cow<'t, str>),
    Suppressed,
}

fn wikidot_footnote_trailing_text(elements: &[Element<'_>]) -> String {
    let mut tail = String::new();
    for element in elements.iter().rev() {
        match element {
            Element::Text(text) => tail.insert_str(0, text),
            Element::Container(container) => {
                tail.insert_str(0, &wikidot_footnote_trailing_text(container.elements()));
                break;
            }
            _ => break,
        }
    }
    tail
}

fn wikidot_footnote_marker_paragraph(marker: &str) -> Element<'static> {
    Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        vec![Element::Text(Cow::Owned(marker.to_owned()))],
        AttributeMap::new(),
    )))
}

fn wikidot_footnote_literal_text(marker: &str) -> String {
    let mut text = marker.to_owned();
    crate::preproc::typography::substitute_wikidot(&mut text);
    text
}

fn pop_trailing_line_break(elements: &mut Vec<Element<'_>>) {
    if matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
    }
}

fn clear_sole_line_break(elements: &mut Vec<Element<'_>>) {
    if matches!(elements.as_slice(), [Element::LineBreak]) {
        elements.clear();
    }
}

fn wikidot_footnote_strip_trailing_marker(
    elements: &mut Vec<Element<'_>>,
    marker: &str,
) -> bool {
    let rendered = wikidot_footnote_literal_text(marker);
    for target in [marker, rendered.as_str()] {
        let mut collected = String::new();
        let mut index = elements.len();
        while index > 0 {
            let Element::Text(chunk) = &elements[index - 1] else {
                break;
            };
            collected.insert_str(0, chunk);
            index -= 1;
            if collected == target {
                elements.truncate(index);
                return true;
            }
            if !target.ends_with(collected.as_str()) {
                break;
            }
        }
    }
    false
}

fn wikidot_empty_body_list_close(source: &str, opener_start: usize) -> bool {
    const OPENER: &str = "[[footnote]]";
    let Some(closer) = source
        .get(opener_start..)
        .and_then(|rest| rest.find("[[/footnote]]"))
    else {
        return false;
    };
    let Some(body) = source.get(opener_start + OPENER.len()..opener_start + closer)
    else {
        return false;
    };
    body.matches('\n').count() == 1 && (body.trim() == "*" || body.trim() == "#")
}

fn wikidot_footnote_blank_line_before(
    source: &str,
    opener_start: usize,
    line_start: usize,
) -> bool {
    let Some(opener_end) = source
        .get(opener_start..)
        .and_then(|rest| rest.find("]]"))
        .map(|index| opener_start + index + 2)
    else {
        return false;
    };
    if opener_end >= line_start {
        return false;
    }
    let Some(body_before) = source.get(opener_end..line_start) else {
        return false;
    };
    let Some(rest) = body_before.strip_suffix('\n') else {
        return false;
    };
    let previous_line = rest.rsplit('\n').next().unwrap_or(rest);
    if !previous_line.trim_matches([' ', '\t', '\r']).is_empty() {
        return false;
    }
    let earlier = rest.rsplit_once('\n').map_or("", |(before, _)| before);
    !earlier.trim_matches(WIKIDOT_PHP_TRIM).is_empty()
}

fn wikidot_footnote_closer_line_marker<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> Option<WikidotFootnoteCloserLine<'t>> {
    let source = parser.full_text().inner();
    let mut end = parser.current().span_start().min(source.len());
    while end > 0 && matches!(source.as_bytes()[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    if !source.as_bytes()[..end].ends_with(b"]]") {
        return None;
    }
    let lowered = source[..end].to_ascii_lowercase();
    let opener = lowered.rfind("[[/footnote")?;
    let line_start = source[..opener].rfind('\n').map_or(0, |index| index + 1);
    if line_start <= opener_start {
        return None;
    }
    let raw_prefix = &source[line_start..opener];
    let prefix = raw_prefix.trim_end_matches([' ', '\t']);
    let marker_count =
        |marker: char| !prefix.is_empty() && prefix.chars().all(|ch| ch == marker);
    let separated = raw_prefix.len() != prefix.len();
    let blank_before =
        wikidot_footnote_blank_line_before(source, opener_start, line_start);
    match prefix {
        "*" => {
            return Some(WikidotFootnoteCloserLine::List {
                marker: "*",
                separated,
                blank_before,
            });
        }
        "#" => {
            return Some(WikidotFootnoteCloserLine::List {
                marker: "#",
                separated,
                blank_before,
            });
        }
        "=" => {
            return Some(WikidotFootnoteCloserLine::Literal {
                marker: Cow::Borrowed(prefix),
                separated,
                blank_before,
            });
        }
        _ => {}
    }
    if prefix.len() >= 4 && marker_count('-') {
        return Some(WikidotFootnoteCloserLine::HorizontalRule);
    }
    if prefix.len() >= 4 && marker_count('=') {
        return Some(WikidotFootnoteCloserLine::ContentSeparator(Cow::Borrowed(
            prefix,
        )));
    }
    let tilde_count = prefix.bytes().take_while(|byte| *byte == b'~').count();
    if tilde_count >= 4 {
        let kind = match &prefix[tilde_count..] {
            "" => Some(ClearFloat::Both),
            "<" => Some(ClearFloat::Left),
            ">" => Some(ClearFloat::Right),
            _ => None,
        };
        return Some(match kind {
            Some(kind) => WikidotFootnoteCloserLine::ClearFloat {
                kind,
                marker: Cow::Borrowed(prefix),
            },
            None => WikidotFootnoteCloserLine::Literal {
                marker: Cow::Borrowed(prefix),
                separated,
                blank_before,
            },
        });
    }
    if prefix.len() <= 6 && marker_count('+') {
        return Some(WikidotFootnoteCloserLine::Literal {
            marker: Cow::Borrowed(prefix),
            separated,
            blank_before,
        });
    }
    if (prefix.starts_with(": ") || prefix.starts_with(":\t"))
        && !prefix[2..].contains(':')
    {
        return Some(WikidotFootnoteCloserLine::DefinitionTerm(Cow::Borrowed(
            prefix,
        )));
    }
    if prefix.starts_with('>') {
        let quote_len = prefix.bytes().take_while(|byte| *byte == b'>').count();
        let tight = !prefix[quote_len..].starts_with([' ', '\t']);
        let spaced_marker_only = raw_prefix.len() != prefix.len()
            && !prefix.is_empty()
            && prefix.chars().all(|ch| ch == '>');
        let after_quote = prefix[quote_len..].trim_start_matches([' ', '\t']);
        if after_quote == "*" {
            return Some(WikidotFootnoteCloserLine::QuotedList {
                marker: "*",
                literal: Cow::Borrowed(prefix),
            });
        }
        if after_quote == "#" {
            return Some(WikidotFootnoteCloserLine::QuotedList {
                marker: "#",
                literal: Cow::Borrowed(prefix),
            });
        }
        if (tight && !spaced_marker_only) || prefix.contains("[[/div]]") {
            return Some(WikidotFootnoteCloserLine::Suppressed);
        }
    }
    None
}

fn wikidot_footnote_literal_div_pair_tail(text: &str) -> bool {
    let Some(open) = text.rfind("[[div]]") else {
        return false;
    };
    let inner = &text[open + "[[div]]".len()..];
    let inner = inner.strip_suffix('\n').unwrap_or(inner);
    let Some(body) = inner.strip_suffix("[[/div]]") else {
        return false;
    };
    !body.contains(['[', ']'])
}

fn literal_div_format_close<'t>(
    tail: &str,
    children: &[Element<'t>],
    marker: &str,
) -> Option<(String, bool)> {
    if tail == marker {
        return Some((String::new(), false));
    }
    if matches!(children.first(), Some(Element::Text(text)) if text.as_ref() == marker) {
        return Some((tail.to_owned(), true));
    }
    if let Some(body) = tail.strip_suffix(marker) {
        return Some((body.to_owned(), false));
    }
    None
}

fn literal_div_format_opener(
    elements: &[Element<'_>],
    index: usize,
    marker: &str,
) -> Option<usize> {
    let mut cursor = index;
    while cursor > 0 {
        cursor -= 1;
        match &elements[cursor] {
            Element::Text(text) if text.as_ref() == marker => return Some(cursor),
            Element::Text(_) => {}
            _ => return None,
        }
    }
    None
}

fn merge_wikidot_footnote_literal_div_tail(elements: &mut Vec<Element<'_>>) {
    let mut index = 0usize;
    while index + 1 < elements.len() {
        let trailing_div = match (&elements[index], &elements[index + 1]) {
            (Element::Container(container), Element::Text(after))
                if container.ctype() == ContainerType::Paragraph
                    && container.attributes().get().is_empty()
                    && !container.elements().is_empty()
                    && after.starts_with('\n') =>
            {
                let trimmed = after.trim_matches('\n');
                (!trimmed.contains('\n')
                    && trimmed.starts_with("[[div]]")
                    && wikidot_footnote_literal_div_pair_tail(trimmed))
                .then(|| trimmed.to_owned())
            }
            _ => None,
        };
        if let Some(trimmed) = trailing_div {
            let (head, tail) = elements.split_at_mut(index + 1);
            if let Element::Container(container) = &mut head[index] {
                if !matches!(container.elements().last(), Some(Element::LineBreak)) {
                    container.elements_mut().push(Element::LineBreak);
                }
                container
                    .elements_mut()
                    .push(Element::Text(Cow::Owned(trimmed)));
            }
            let _ = tail;
            elements.remove(index + 1);
        } else {
            index += 1;
        }
    }
    for index in 0..elements.len().saturating_sub(1) {
        let Some((mut before, tail, mut children)) =
            take_literal_div_tail_pair(elements, index)
        else {
            continue;
        };
        if index == 0 && before.starts_with('\n') {
            before.to_mut().remove(0);
        }
        let marker_pair = [
            ("--", ContainerType::Strikethrough),
            (",,", ContainerType::Subscript),
        ]
        .into_iter()
        .find_map(|(marker, ctype)| {
            let (tail_body, close_child) =
                literal_div_format_close(&tail, &children, marker)?;
            let opener = literal_div_format_opener(elements, index, marker)?;
            Some((ctype, opener, tail_body, close_child))
        });
        if let Some((ctype, opener_index, tail_body, close_child)) = marker_pair {
            if close_child {
                children.remove(0);
            }
            let mut contents: Vec<Element> =
                elements.drain(opener_index + 1..index).collect();
            elements.remove(opener_index);
            contents.push(Element::Text(before));
            if !tail_body.is_empty() {
                contents.push(Element::Text(Cow::Owned(tail_body)));
            }
            elements.insert(
                opener_index,
                Element::Container(Box::new(Container::new(
                    ctype,
                    contents,
                    AttributeMap::new(),
                ))),
            );
            for (offset, child) in children.into_iter().enumerate() {
                elements.insert(opener_index + 1 + offset, child);
            }
        } else {
            before.to_mut().push_str(&tail);
            elements.insert(index, Element::Text(before));
            for (offset, child) in children.into_iter().enumerate() {
                elements.insert(index + 1 + offset, child);
            }
        }
        break;
    }
}

fn repair_wikidot_footnote_bibliography_marker_line<'t>(
    parser: &Parser<'_, 't>,
    elements: &mut Vec<Element<'t>>,
) {
    let matches_shape = matches!(
        elements.last(),
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Paragraph
                && matches!(container.elements(), [Element::Text(text)] if text == "[[/bibliography]]")
    );
    if !matches_shape
        || !elements.iter().any(|element| {
            matches!(element, Element::Text(text) if text.contains("[[bibliography]]"))
        })
    {
        return;
    }
    enum BibLineMarker {
        List(ListType),
        Quote,
    }
    let source = parser.full_text().inner();
    let Some(marker) = source.lines().find_map(|line| {
        if !line
            .trim_end_matches([' ', '\t'])
            .ends_with("[[/bibliography]]")
        {
            return None;
        }
        match line.chars().next() {
            Some('*') => Some(BibLineMarker::List(ListType::Bullet)),
            Some('#') => Some(BibLineMarker::List(ListType::Numbered)),
            Some('>') => Some(BibLineMarker::Quote),
            _ => None,
        }
    }) else {
        return;
    };
    let text = text!("[[/bibliography]]");
    let replacement = match marker {
        BibLineMarker::List(ltype) => Element::List {
            ltype,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![text]),
            }]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        },
        BibLineMarker::Quote => Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![text],
                AttributeMap::new(),
            )))],
            AttributeMap::new(),
        ))),
    };
    if matches!(elements.get(elements.len() - 2), Some(Element::LineBreak)) {
        elements.remove(elements.len() - 2);
    }
    let last = elements.len() - 1;
    elements[last] = replacement;
}

fn bare_wikidot_footnote_spent_quote_tail(elements: &mut Vec<Element>) {
    let mut index = 0;
    let mut leaked = false;
    while let Some(Element::Text(text)) = elements.get(index) {
        if !text.chars().all(|ch| ch == '>' || ch == ' ') {
            return;
        }
        leaked |= text.contains('>');
        index += 1;
    }
    if !leaked {
        return;
    }
    let Some(block) = elements.get(index) else {
        return;
    };
    if block.paragraph_safe()
        || matches!(
            block,
            Element::Container(container)
                if container.ctype() == ContainerType::Blockquote
        )
    {
        return;
    }
    let tail_index = index + 1;
    if tail_index >= elements.len() {
        return;
    }
    let Some(paragraphs) = take_blockquote_paragraphs(elements, tail_index) else {
        return;
    };
    let mut replacement = vec![Element::LineBreak];
    for (position, mut inner) in paragraphs.into_iter().enumerate() {
        if position > 0 {
            replacement.push(Element::LineBreak);
        }
        replacement.append(&mut inner);
    }
    elements.splice(tail_index..tail_index, replacement);
}

fn footnote_row_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    if parser.wikidot_row_suffix_at().is_some()
        && let Some(index) =
            crate::parsing::rule::impls::wikidot_row_suffix_start_index(elements)
        && wikidot_scope_open_at(&elements[..index])
    {
        return Vec::new();
    }
    crate::parsing::rule::impls::eject_wikidot_row_suffix(parser, elements)
}

fn wikidot_scope_open_at(elements: &[Element<'_>]) -> bool {
    let mut span = 0;
    let mut size = 0;
    let mut color = 0;
    let mut anchor = 0;
    let mut block = 0;
    let mut formats: Vec<(InlineFormatKind, i32)> = Vec::new();
    fn scan(
        elements: &[Element<'_>],
        span: &mut i32,
        size: &mut i32,
        color: &mut i32,
        anchor: &mut i32,
        block: &mut i32,
        formats: &mut Vec<(InlineFormatKind, i32)>,
    ) {
        for element in elements {
            match element {
                Element::Partial(PartialElement::InlineSpanOpen(..)) => *span += 1,
                Element::Partial(PartialElement::InlineSpanClose(..)) => *span -= 1,
                Element::Partial(PartialElement::InlineSizeOpen(..)) => *size += 1,
                Element::Partial(PartialElement::InlineSizeClose(..)) => *size -= 1,
                Element::Partial(PartialElement::InlineColorOpen(..)) => *color += 1,
                Element::Partial(PartialElement::InlineColorClose) => *color -= 1,
                Element::Partial(PartialElement::InlineAnchorOpen(..)) => *anchor += 1,
                Element::Partial(PartialElement::InlineAnchorClose(..)) => *anchor -= 1,
                Element::Partial(PartialElement::InlineFormatOpen(kind)) => {
                    match formats.iter_mut().find(|(k, _)| k == kind) {
                        Some((_, count)) => *count += 1,
                        None => formats.push((*kind, 1)),
                    }
                }
                Element::Partial(PartialElement::InlineFormatClose(kind)) => {
                    if let Some((_, count)) = formats.iter_mut().find(|(k, _)| k == kind)
                    {
                        *count -= 1;
                    }
                }
                Element::Partial(PartialElement::WikidotBlockOpen(_)) => *block += 1,
                Element::Partial(PartialElement::WikidotBlockClose(_)) => *block -= 1,
                Element::Container(container) => scan(
                    container.elements(),
                    span,
                    size,
                    color,
                    anchor,
                    block,
                    formats,
                ),
                Element::WikidotBlockFrame(frame) => {
                    scan(&frame.children, span, size, color, anchor, block, formats)
                }
                Element::Partial(PartialElement::WikidotFoster(children))
                | Element::Partial(PartialElement::WikidotCollapsibleTail(children)) => {
                    scan(children, span, size, color, anchor, block, formats)
                }
                _ => {}
            }
        }
    }
    scan(
        elements,
        &mut span,
        &mut size,
        &mut color,
        &mut anchor,
        &mut block,
        &mut formats,
    );
    span > 0
        || size > 0
        || color > 0
        || anchor > 0
        || block > 0
        || formats.iter().any(|(_, count)| *count > 0)
}

fn parse_footnote_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing footnote list block (in-head {in_head})");
    assert!(!flag_star, "Footnote block doesn't allow star flag");
    assert!(!flag_score, "Footnote block doesn't allow score flag");
    assert_block_name(&BLOCK_FOOTNOTE_BLOCK, name);

    if parser.settings().layout.legacy() && name != "footnoteblock" {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.in_footnote() {
        return Err(parser.make_err(if parser.settings().layout.legacy() {
            ParseErrorKind::RuleFailed
        } else {
            ParseErrorKind::FootnotesNested
        }));
    }

    if parser.settings().layout.legacy() && parser.has_footnote_block() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let mut arguments = parser.get_head_map_wikidot(&BLOCK_FOOTNOTE_BLOCK, in_head)?;
    if parser.settings().layout.legacy() && in_head {
        let mut probe = parser.clone();
        while probe.current().token == Token::Whitespace {
            probe.step()?;
        }
        if probe.current().token == Token::LineBreak {
            probe.step()?;
            parser.update(&probe);
        }
    }

    let title_explicit_empty = arguments.is_explicit_empty("title");
    let title = arguments.get("title").map(|title| {
        if title_explicit_empty
            || (parser.settings().layout.legacy()
                && !title.is_empty()
                && title
                    .bytes()
                    .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n')))
        {
            Cow::Borrowed(crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER)
        } else if parser.settings().layout.legacy() && title.contains(['\r', '\n']) {
            let mut collapsed = String::with_capacity(title.len());
            let mut prev_newline = false;
            for ch in title.chars() {
                if matches!(ch, '\r' | '\n') {
                    if !prev_newline {
                        collapsed.push(' ');
                        prev_newline = true;
                    }
                } else {
                    collapsed.push(ch);
                    prev_newline = false;
                }
            }
            Cow::Owned(collapsed)
        } else {
            title
        }
    });
    let hide = arguments
        .get("hide")
        .map(|value| parse_boolean(value.as_ref()).unwrap_or(false))
        .unwrap_or(false);

    if !arguments.is_empty() {
        warn!("Invalid argument keys found");
        if !parser.settings().layout.legacy() {
            return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
        }
    }

    let inline_suffix = footnote_block_has_inline_suffix(parser);
    let inline_prefix =
        footnote_block_line_prefix(parser, opener_start).is_inline_prose();
    let inline_prose = inline_prefix || inline_suffix;
    let tail_attached = footnote_block_tail_attached(parser);
    let leading_ws_prefix = parser.settings().layout.legacy()
        && !inline_prefix
        && wikidot_footnote_block_has_leading_ws_prefix(parser, opener_start);
    let trailing_ws_newline = parser.settings().layout.legacy()
        && !inline_suffix
        && wikidot_footnote_block_has_trailing_ws_before_newline(parser, opener_start)
        && !wikidot_footnote_block_followed_by_scored_list(parser, opener_start);
    let nonempty_trailing_ws_before_unscored_list = trailing_ws_newline
        && !inline_prefix
        && (parser.footnote_count() > 0
            || wikidot_source_has_footnote_after(
                parser.full_text().inner(),
                opener_start,
            ))
        && wikidot_footnote_block_followed_by_unscored_list(parser, opener_start);
    let empty_mid_doc_trailing_ws = trailing_ws_newline
        && !inline_prefix
        && !wikidot_footnote_block_preceded_by_bof_or_blank_line(parser, opener_start)
        && parser.footnote_count() == 0
        && !wikidot_source_has_footnote_after(parser.full_text().inner(), opener_start);
    let empty_mid_doc_followed_by_blank_or_heading = empty_mid_doc_trailing_ws
        && wikidot_footnote_block_trailing_ws_followed_by_blank_or_heading(
            parser,
            opener_start,
        );
    let empty_mid_doc_after_block = empty_mid_doc_trailing_ws
        && wikidot_footnote_block_preceded_by_block_line(parser, opener_start);
    let empty_bof_trailing_ws_break = if trailing_ws_newline
        && !inline_prefix
        && parser.full_text().inner()[..opener_start]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        && parser.footnote_count() == 0
        && !wikidot_source_has_footnote_after(parser.full_text().inner(), opener_start)
    {
        wikidot_empty_bof_footnoteblock_trailing_ws_break(parser, opener_start)
    } else {
        None
    };

    let empty_after_blank_line_trailing_ws = trailing_ws_newline
        && !inline_prefix
        && opener_start > 0
        && !parser.full_text().inner()[..opener_start].trim().is_empty()
        && wikidot_footnote_block_preceded_by_bof_or_blank_line(parser, opener_start)
        && parser.footnote_count() == 0
        && !wikidot_source_has_footnote_after(parser.full_text().inner(), opener_start)
        && !wikidot_footnote_block_trailing_ws_followed_by_blank_or_heading(
            parser,
            opener_start,
        )
        && wikidot_footnote_block_precedes_inline_line(
            parser.full_text().inner(),
            opener_start,
        );

    parser.set_footnote_block();

    let head_attached = !inline_prefix
        && wikidot_footnote_block_head_attached(parser, opener_start, leading_ws_prefix);

    let element = Element::FootnoteBlock {
        title: title.map(Box::new),
        hide,
        wikidot_wrappers: Box::new(Vec::new()),
        wikidot_inline_suffix: inline_suffix
            || (trailing_ws_newline && !nonempty_trailing_ws_before_unscored_list),
        wikidot_inline_prefix: inline_prefix || leading_ws_prefix,
        wikidot_tail_attached: tail_attached,
        wikidot_head_attached: head_attached,
    };
    let row_tails = parser.footnote_row_tails_flat();
    if row_tails.is_empty() {
        if empty_after_blank_line_trailing_ws {
            return ok!(true; vec![element, Element::LineBreak]);
        }
        if empty_mid_doc_trailing_ws {
            if empty_mid_doc_after_block {
                ok!(false; vec![element, Element::LineBreak])
            } else {
                let mut output = vec![Element::LineBreak, element];
                if !empty_mid_doc_followed_by_blank_or_heading {
                    output.push(Element::LineBreak);
                }
                ok!(true; output)
            }
        } else if let Some(paragraph_safe) = empty_bof_trailing_ws_break {
            ok!(paragraph_safe; vec![element, Element::LineBreak])
        } else if nonempty_trailing_ws_before_unscored_list {
            ok!(false; vec![
                element,
                Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            ])
        } else if parser.settings().layout.legacy()
            && !inline_prose
            && parser.wikidot_break_join_head(opener_start)
            && parser.footnote_count() == 0
            && !wikidot_source_has_footnote_after(
                parser.full_text().inner(),
                opener_start,
            )
            && !matches!(
                parser.current().token,
                Token::InputEnd | Token::ParagraphBreak
            )
        {
            ok!(true; vec![element, Element::LineBreak])
        } else {
            ok!(inline_prose; element)
        }
    } else {
        let mut output = vec![element];
        output.extend(row_tails);
        ok!(false; output)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FootnoteBlockLinePrefix {
    OwnLine,
    InlineProse,
}

impl FootnoteBlockLinePrefix {
    fn is_inline_prose(self) -> bool {
        self == FootnoteBlockLinePrefix::InlineProse
    }
}

fn footnote_block_line_prefix(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> FootnoteBlockLinePrefix {
    if parser.settings().layout.legacy()
        && wikidot_footnote_block_has_inline_prefix(parser, opener_start)
    {
        FootnoteBlockLinePrefix::InlineProse
    } else {
        FootnoteBlockLinePrefix::OwnLine
    }
}

fn footnote_block_has_inline_suffix(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }

    let current = parser.current();
    if matches!(
        current.token,
        Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
    ) {
        return false;
    }

    let source = parser.full_text().inner();
    if let Some(after_sentinel) = source[current.span_start()..]
        .strip_prefix(crate::preproc::WIKIDOT_TABLE_SPLIT_FOOTNOTEBLOCK_SENTINEL)
    {
        return after_sentinel
            .strip_prefix('\n')
            .is_some_and(|rest| rest.starts_with("||"));
    }
    let whitespace_run = source[..current.span_start()]
        .bytes()
        .rev()
        .take_while(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        .collect::<Vec<_>>();
    if whitespace_run.contains(&b'\n') {
        return false;
    }
    if matches!(current.token, Token::Whitespace) {
        return match source[current.span_start()..]
            .chars()
            .find(|character| !matches!(character, ' ' | '\t'))
        {
            Some(character) => !matches!(character, '\n' | '\r'),
            None => false,
        };
    }
    true
}

fn footnote_block_tail_attached(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let current = parser.current();
    match current.token {
        Token::ParagraphBreak | Token::InputEnd => false,
        Token::Whitespace => {
            let source = parser.full_text().inner();
            source[current.span_start()..]
                .chars()
                .find(|character| !matches!(character, ' ' | '\t'))
                .is_some_and(|character| !matches!(character, '\n' | '\r'))
        }
        _ => true,
    }
}

fn wikidot_footnote_block_has_inline_prefix(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);

    source[line_start..opener_start]
        .chars()
        .any(|character| !matches!(character, ' ' | '\t' | '\0'))
}

fn wikidot_line_ends_with_underscore_break(line: &str) -> bool {
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.strip_suffix('_')
        .is_some_and(|prefix| prefix.ends_with([' ', '\t']))
}

fn wikidot_footnote_block_head_attached(
    parser: &Parser<'_, '_>,
    opener_start: usize,
    leading_ws_prefix: bool,
) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let source = parser.full_text().inner();
    let before = &source[..opener_start.min(source.len())];
    let Some(nl) = before.rfind('\n') else {
        return false;
    };
    let before_nl = before[..nl].strip_suffix('\r').unwrap_or(&before[..nl]);
    let prev_line_start = before_nl.rfind('\n').map_or(0, |index| index + 1);
    let prev_line = &before_nl[prev_line_start..];
    if leading_ws_prefix {
        if !prev_line.trim_matches([' ', '\t', '\r', '\n']).is_empty() {
            return true;
        }
        if prev_line_start == 0 {
            return false;
        }
        let prev2_end = prev_line_start - 1;
        let before_prev2 = before_nl[..prev2_end]
            .strip_suffix('\r')
            .unwrap_or(&before_nl[..prev2_end]);
        let prev2_start = before_prev2.rfind('\n').map_or(0, |index| index + 1);
        return wikidot_line_ends_with_underscore_break(&before_prev2[prev2_start..]);
    }
    wikidot_line_ends_with_underscore_break(prev_line)
}

fn wikidot_footnote_block_has_leading_ws_prefix(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let prefix = &source[line_start..opener_start];
    !prefix.is_empty() && prefix.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

fn wikidot_footnote_block_has_trailing_ws_before_newline(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let Some(rel_end) = source[opener_start..].find("]]") else {
        return false;
    };
    let after = &source[opener_start + rel_end + 2..];
    let ws_len = after
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    if ws_len == 0 {
        return false;
    }
    let rest = &after[ws_len..];
    let after_nl = if let Some(rest) = rest.strip_prefix("\r\n") {
        rest
    } else if let Some(rest) = rest.strip_prefix('\n') {
        rest
    } else {
        return false;
    };
    !after_nl
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .is_empty()
}

fn wikidot_footnote_block_trailing_ws_followed_by_blank_or_heading(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let Some(rel_end) = source[opener_start..].find("]]") else {
        return false;
    };
    let after = &source[opener_start + rel_end + 2..];
    let ws_len = after
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let rest = &after[ws_len..];
    let after_nl = if let Some(rest) = rest.strip_prefix("\r\n") {
        rest
    } else if let Some(rest) = rest.strip_prefix('\n') {
        rest
    } else {
        return false;
    };
    let next_line_end = after_nl.find('\n').unwrap_or(after_nl.len());
    let next_line = after_nl[..next_line_end].trim_matches([' ', '\t', '\r']);
    if next_line.is_empty() {
        return true;
    }
    let plus_count = next_line.bytes().take_while(|&b| b == b'+').count();
    if (1..=6).contains(&plus_count) {
        let after_plus = &next_line[plus_count..];
        let after_star = after_plus.strip_prefix('*').unwrap_or(after_plus);
        if after_star.starts_with([' ', '\t']) {
            return true;
        }
    }
    false
}

fn wikidot_footnote_block_precedes_inline_line(
    source: &str,
    opener_start: usize,
) -> bool {
    let next = source[opener_start..]
        .split_once('\n')
        .map_or("", |(_, following)| following);
    let align = ["[[=]]", "[[<]]", "[[>]]", "[[==]]"]
        .iter()
        .any(|head| next.starts_with(head));
    align
        || !(next.starts_with("[[")
            || next.starts_with("----")
            || next.starts_with(['*', '#', '>', '+', ':', '=', '~']))
}

fn wikidot_empty_bof_footnoteblock_trailing_ws_break(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> Option<bool> {
    if wikidot_footnote_block_trailing_ws_followed_by_blank_or_heading(
        parser,
        opener_start,
    ) {
        return None;
    }
    let source = parser.full_text().inner();
    let rel_end = source[opener_start..].find("]]")?;
    let after = &source[opener_start + rel_end + 2..];
    let rest = after.trim_start_matches([' ', '\t']);
    let after_nl = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))?;
    let trimmed_all = after_nl.trim_start_matches([' ', '\t', '\r', '\n']);
    let lower = trimmed_all.to_ascii_lowercase();
    if (lower.starts_with("[[ul_") || lower.starts_with("[[ol_"))
        && let Some(tail) = lower.get(5..)
        && (tail.starts_with("]]")
            || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace))
    {
        return None;
    }
    let next_line_end = after_nl.find('\n').unwrap_or(after_nl.len());
    let next_lower = after_nl[..next_line_end]
        .trim_matches([' ', '\t', '\r'])
        .to_ascii_lowercase();
    if [
        "[[code",
        "[[html",
        "[[math",
        "[[toc",
        "[[f<toc",
        "[[f>toc",
        "[[bibliography",
    ]
    .iter()
    .any(|prefix| {
        next_lower.strip_prefix(prefix).is_some_and(|tail| {
            tail.starts_with("]]")
                || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace)
        })
    }) {
        return None;
    }
    let next_raw_line = after_nl[..next_line_end].trim_end_matches('\r');
    let next_unindented = !next_raw_line.starts_with([' ', '\t']);
    let next_is_hr = next_unindented
        && next_lower.len() >= 4
        && next_lower.bytes().all(|byte| byte == b'-');
    let next_is_clear_float = next_unindented
        && (matches!(next_lower.as_str(), "~~~~<" | "~~~~>")
            || (next_lower.len() >= 4 && next_lower.bytes().all(|byte| byte == b'~')));
    let next_is_quote_or_list = next_raw_line == ">"
        || next_raw_line.starts_with("> ")
        || next_raw_line.starts_with(">\t")
        || next_lower.starts_with("* ")
        || next_lower.starts_with("*\t")
        || next_lower.starts_with("# ")
        || next_lower.starts_with("#\t");
    if next_is_hr || next_is_clear_float || next_is_quote_or_list {
        return None;
    }
    if next_raw_line.starts_with(": ") {
        return Some(false);
    }
    if (next_lower.starts_with("[[ul") || next_lower.starts_with("[[ol"))
        && let Some(tail) = next_lower.get(4..)
        && (tail.starts_with("]]")
            || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace))
    {
        if wikidot_contains_closed_explicit_table(after_nl) {
            return Some(true);
        }
        return Some(false);
    }
    Some(true)
}

fn wikidot_contains_closed_explicit_table(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(rel) = lower[cursor..].find("[[table") {
        let pos = cursor + rel + 7;
        let tail = &lower[pos..];
        if tail.starts_with("]]")
            || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace)
        {
            return lower[pos..].contains("[[/table]]");
        }
        cursor = pos;
    }
    false
}

fn wikidot_footnote_block_followed_by_scored_list(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let Some(rel_end) = source[opener_start..].find("]]") else {
        return false;
    };
    let after = &source[opener_start + rel_end + 2..];
    let rest = after.trim_start_matches([' ', '\t']);
    let Some(after_nl) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    let mut cursor = after_nl;
    loop {
        let trimmed_h = cursor.trim_start_matches([' ', '\t']);
        if let Some(next) = trimmed_h
            .strip_prefix("\r\n")
            .or_else(|| trimmed_h.strip_prefix('\n'))
        {
            cursor = next;
        } else {
            break;
        }
    }
    let lower = cursor.to_ascii_lowercase();
    (lower.starts_with("[[ul_") || lower.starts_with("[[ol_"))
        && lower.get(5..).is_some_and(|tail| {
            tail.starts_with("]]")
                || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace)
        })
}

fn wikidot_footnote_block_followed_by_unscored_list(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let Some(rel_end) = source[opener_start..].find("]]") else {
        return false;
    };
    let after = &source[opener_start + rel_end + 2..];
    let rest = after.trim_start_matches([' ', '\t']);
    let Some(after_nl) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    let next_line_end = after_nl.find('\n').unwrap_or(after_nl.len());
    let next_lower = after_nl[..next_line_end]
        .trim_matches([' ', '\t', '\r'])
        .to_ascii_lowercase();
    (next_lower.starts_with("[[ul") || next_lower.starts_with("[[ol"))
        && !next_lower.starts_with("[[ul_")
        && !next_lower.starts_with("[[ol_")
        && next_lower.get(4..).is_some_and(|tail| {
            tail.starts_with("]]")
                || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace)
        })
}

fn wikidot_footnote_block_preceded_by_block_line(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let before = &source[..opener_start.min(source.len())];
    let Some(nl) = before.rfind('\n') else {
        return false;
    };
    let before_nl = before[..nl].strip_suffix('\r').unwrap_or(&before[..nl]);
    let prev_line_start = before_nl.rfind('\n').map_or(0, |index| index + 1);
    let prev_line = before_nl[prev_line_start..].trim();
    (prev_line.starts_with("[[/") && prev_line.ends_with("]]"))
        || prev_line.starts_with("----")
        || (prev_line.starts_with('+')
            && prev_line.trim_start_matches('+').starts_with([' ', '\t']))
}

fn wikidot_footnote_block_preceded_by_bof_or_blank_line(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let before = &source[..opener_start.min(source.len())];
    let Some(nl) = before.rfind('\n') else {
        return true;
    };
    let before_nl = before[..nl].strip_suffix('\r').unwrap_or(&before[..nl]);
    let prev_line_start = before_nl.rfind('\n').map_or(0, |index| index + 1);
    let prev_line = &before_nl[prev_line_start..];
    prev_line.trim_matches([' ', '\t', '\r', '\n']).is_empty()
}

fn wikidot_source_has_footnote_after(source: &str, opener_start: usize) -> bool {
    let Some(rel_end) = source[opener_start..].find("]]") else {
        return false;
    };
    let mut rest = &source[opener_start + rel_end + 2..];
    while let Some(pos) = rest.find("[[") {
        let after = &rest[pos + 2..];
        if after.len() >= 8
            && after.as_bytes()[..8].eq_ignore_ascii_case(b"footnote")
            && after
                .as_bytes()
                .get(8)
                .is_some_and(|b| matches!(b, b']' | b' ' | b'\t' | b'\r' | b'\n'))
        {
            return true;
        }
        rest = after;
    }
    false
}

#[derive(Debug)]
struct ParserWrap<'p, 'r, 't> {
    parser: &'p mut Parser<'r, 't>,
    zone_restore: Option<Option<usize>>,
    list_depth_restore: Option<Option<usize>>,
    depth_restore: Option<Option<usize>>,
    cursor_restore: Option<Option<crate::parsing::parser::QuoteBodyCursor>>,
    note_restore: Option<bool>,
}

impl<'p, 'r, 't> ParserWrap<'p, 'r, 't> {
    #[inline]
    fn new(parser: &'p mut Parser<'r, 't>) -> Self {
        parser.set_footnote_flag(true);

        ParserWrap {
            parser,
            zone_restore: None,
            list_depth_restore: None,
            depth_restore: None,
            cursor_restore: None,
            note_restore: None,
        }
    }

    fn detach_quote_context(&mut self) {
        self.depth_restore = Some(self.parser.native_blockquote_depth());
        self.parser.set_native_blockquote_depth(None);
        self.cursor_restore = Some(self.parser.quote_body_cursor());
        self.parser.set_quote_body_cursor(None);
        self.note_restore = Some(self.parser.in_note());
        self.parser.set_note_flag(false);
    }

    fn arm_footnote_zone(&mut self) {
        let until = wikidot_footnote_zone_end(self.parser);
        self.zone_restore = Some(self.parser.wikidot_footnote_zone_until());
        self.parser.set_wikidot_footnote_zone_until(Some(until));
        self.list_depth_restore = Some(self.parser.list_depth_at_footnote());
        self.parser
            .set_list_depth_at_footnote(Some(self.parser.wikidot_li_pairing_depth()));
    }
}

impl<'r, 't> Deref for ParserWrap<'_, 'r, 't> {
    type Target = Parser<'r, 't>;

    #[inline]
    fn deref(&self) -> &Parser<'r, 't> {
        self.parser
    }
}

impl<'r, 't> DerefMut for ParserWrap<'_, 'r, 't> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Parser<'r, 't> {
        self.parser
    }
}

impl Drop for ParserWrap<'_, '_, '_> {
    fn drop(&mut self) {
        self.parser.set_footnote_flag(false);
        self.parser.set_wikidot_footnote_body_head_byte(None);
        if let Some(previous) = self.zone_restore {
            self.parser.set_wikidot_footnote_zone_until(previous);
        }
        if let Some(previous) = self.list_depth_restore {
            self.parser.set_list_depth_at_footnote(previous);
        }
        if let Some(previous) = self.depth_restore {
            self.parser.set_native_blockquote_depth(previous);
        }
        if let Some(previous) = self.cursor_restore {
            self.parser.set_quote_body_cursor(previous);
        }
        if let Some(previous) = self.note_restore {
            self.parser.set_note_flag(previous);
        }
    }
}

fn wikidot_footnote_zone_end(parser: &Parser<'_, '_>) -> usize {
    let mut scan = parser.clone();
    let mut line_has_content = false;
    let mut in_comment = false;

    loop {
        if in_comment && let Some(count) = comment_closer_token_count(&scan) {
            if scan.step_n(count).is_err() {
                return usize::MAX;
            }
            in_comment = false;
            continue;
        }

        let token = scan.current();
        match token.token {
            Token::InputEnd => return usize::MAX,
            Token::LineBreak | Token::ParagraphBreak => {
                if !in_comment && line_has_content {
                    return token.span_end();
                }
            }
            Token::Whitespace => {}
            Token::DiscardedControl => {
                if scan.token_slice(token) == "\u{000c}" {
                    line_has_content = true;
                }
            }
            Token::LeftComment => {
                in_comment = true;
            }
            Token::LeftBlockEnd => {
                if !in_comment
                    && scan.look_ahead(0).is_some_and(|next| {
                        next.token == Token::Identifier
                            && scan.token_slice(next).eq_ignore_ascii_case("footnote")
                    })
                {
                    return usize::MAX;
                }
                if !in_comment {
                    line_has_content = true;
                }
            }
            _ => {
                if !in_comment {
                    let slice = scan.token_slice(token);
                    if slice.contains('\n') {
                        let mut offset = 0usize;
                        let mut segments = slice.split('\n').peekable();
                        while let Some(line) = segments.next() {
                            let line_content =
                                line.chars().any(|character| !character.is_whitespace());
                            if segments.peek().is_some() {
                                if line_has_content || line_content {
                                    return token.span_start() + offset + line.len() + 1;
                                }
                                offset += line.len() + 1;
                            } else if line_content {
                                line_has_content = true;
                            }
                        }
                    } else {
                        line_has_content = true;
                    }
                }
            }
        }

        if scan.step().is_err() {
            return usize::MAX;
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(source: &str) -> (String, Vec<ParseError>) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        (HtmlRender.render(&tree, &page_info, &settings).body, errors)
    }

    #[test]
    fn bare_quote_gate_accepts_sole_backslash_marked_heads() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for head in ["> \\", "* \\", "# \\", ">> \\", "> > \\"] {
            let source = format!("{head}\n[[footnote]]b[[/footnote]]");
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let opener = source.find("[[footnote]]").unwrap();
            assert!(
                wikidot_bare_quote_line_before_footnote(&parser, opener),
                "{source:?}",
            );
        }
        for head in ["> x \\", "> \\\\", "> "] {
            let source = format!("{head}\n[[footnote]]b[[/footnote]]");
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let opener = source.find("[[footnote]]").unwrap();
            assert!(
                !wikidot_bare_quote_line_before_footnote(&parser, opener),
                "{source:?}",
            );
        }
    }

    #[test]
    fn parser_wrap_sets_and_resets_footnote_flag() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("text");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);

        {
            let mut wrapped = ParserWrap::new(&mut parser);
            assert!(wrapped.in_footnote());

            wrapped.set_footnote_block();
        }

        assert!(!parser.in_footnote());
        assert!(parser.has_footnote_block());
    }

    #[test]
    fn wikidot_footnote_body_enclosing_div_closer_pool_7024() {
        let source =
            "[[div]]\nx[[footnote]]n\n[[/div]]\n[[/footnote]]\n[[footnoteblock]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let close_pos = source.find("[[/div]]").unwrap();
        let footnote_pos = source.find("[[footnote]]").unwrap();
        assert!(footnote_pos > 0);
        assert!(
            parser
                .wikidot_block_pair_at_closer_byte(close_pos)
                .is_none(),
            "closer pair should be absent when footnote sits between div ends",
        );

        let (html, errors) = render_wikidot(source);
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(!html.contains("[[/div]]"), "{html}");
        assert_eq!(html.matches("class=\"footnotes-footer\"").count(), 1);
        let footer_start = html.find("footnotes-footer").unwrap();
        let after_ref = html.find("</sup>").unwrap();
        assert!(
            html[after_ref..footer_start].find("</div>").is_none(),
            "{html}",
        );
    }
}

#[cfg(test)]
mod targeted_footnote_block_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Container, ContainerType, Element};
    use std::borrow::Cow;

    #[test]
    fn targeted_footnote_block_string_helpers() {
        assert!(wikidot_footnote_has_blank_before_unscored_list(
            "a\n  \n[[ul]]x[[/ul]]"
        ));
        assert!(!wikidot_footnote_has_blank_before_unscored_list(
            "a\n[[ul]]"
        ));
        assert!(!wikidot_ends_with_closed_scored_inline(
            "[[span]]x[[/span]]"
        ));
        assert!(wikidot_ends_with_closed_scored_inline(
            "[[span_]]x[[/span]]"
        ));
        assert!(!wikidot_ends_with_closed_scored_inline("[[a]]x[[/a]]"));
        assert!(wikidot_ends_with_closed_scored_inline("[[a_]]x[[/a]]"));
        assert!(!wikidot_ends_with_closed_scored_inline("[[ul]]x[[/ul]]"));
        assert!(wikidot_ends_with_closed_scored_inline("[[ul_]]x[[/ul]]"));
        assert!(!wikidot_ends_with_closed_scored_inline("[[ol]]x[[/ol]]"));
        assert!(wikidot_ends_with_closed_scored_inline("[[ol_]]x[[/ol]]"));
        assert!(!wikidot_ends_with_closed_scored_inline("x[[/b]]"));
        assert!(wikidot_starts_with_closed_scored_inline(
            " [[span_]]x[[/span]]"
        ));
        assert!(!wikidot_starts_with_closed_scored_inline(" [[span_]]"));
        assert!(!wikidot_starts_with_closed_scored_inline("[[span]]"));

        let mut elements = Vec::new();
        assert!(!wikidot_footnote_apply_trailing_underscore_break(
            "--]",
            &mut elements
        ));
        let mut elements =
            vec![Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap())];
        assert!(wikidot_footnote_apply_trailing_underscore_break(
            "a _",
            &mut elements
        ));
        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(wikidot_footnote_apply_trailing_underscore_break(
            "a _\n",
            &mut elements
        ));
        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(!wikidot_footnote_apply_trailing_underscore_break(
            "a _",
            &mut elements
        ));
        let mut elements = vec![Element::LineBreak];
        assert!(!wikidot_footnote_apply_trailing_underscore_break(
            "a _",
            &mut elements
        ));
        let mut elements = vec![
            Element::Text(Cow::Borrowed("a ")),
            Element::Text(Cow::Borrowed("_")),
        ];
        assert!(wikidot_footnote_apply_trailing_underscore_break(
            "a _",
            &mut elements
        ));
        let mut elements = vec![Element::Text(Cow::Borrowed("a_"))];
        assert!(wikidot_footnote_apply_trailing_underscore_break(
            "a _",
            &mut elements
        ));
        assert_eq!(wikidot_footnote_trailing_center_line("a\n= "), None);
        assert_eq!(
            wikidot_footnote_trailing_center_line("a\n= x"),
            Some(("= x", "x"))
        );

        let mut elements = Vec::new();
        wikidot_footnote_strip_malformed_empty_definition(&mut elements, "x");
        wikidot_footnote_strip_malformed_empty_definition(&mut elements, ":  :");
        assert!(elements.is_empty());

        let mut elements = vec![Element::Text(Cow::Borrowed("a"))];
        assert!(!wikidot_footnote_strip_trailing_text(&mut elements, "  "));
        let mut elements = vec![Element::Text(Cow::Borrowed("abc"))];
        assert!(wikidot_footnote_strip_trailing_text(&mut elements, "bc"));
        assert_eq!(elements, vec![Element::Text(Cow::Borrowed("a"))]);

        assert!(!wikidot_unclosed_before_bibliography_closer(
            &Parser::new(
                &crate::tokenize("x"),
                &PageInfo::dummy(),
                &WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
            ),
            999
        ));
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_quote_close_tail_at(&parser, 999));
        assert!(!wikidot_footnote_follows_quote_close("x", 99));
        assert!(!wikidot_footnote_in_bibliography("x", 99));
        assert!(!wikidot_fused_close_swallowed_token("é", 1));
        assert!(!wikidot_fused_close_swallowed_token("x", 0));
        assert!(!wikidot_token_space_precedes_footnote("é", 1));
        assert!(wikidot_token_space_precedes_footnote("x {{   }}", 9));
        assert!(wikidot_token_space_precedes_footnote("##  ****", 8));

        let mut elements = vec![Element::Text(Cow::Borrowed(">>>tail"))];
        restore_wikidot_footnote_first_body_line(
            &mut elements,
            "[[footnote]]\n>>>tail\n[[/footnote]]",
            0,
        );
        let mut elements = Vec::new();
        restore_wikidot_footnote_first_body_line(
            &mut elements,
            "[[footnote]]\n>tail\n[[/footnote]]",
            0,
        );
        let mut elements = Vec::new();
        restore_wikidot_footnote_first_body_line(
            &mut elements,
            "[[footnote]]\n= center\n[[/footnote]]",
            0,
        );

        assert_eq!(wikidot_marked_bare_close("*[[/footnote]]", 0), Some("*"));
        assert_eq!(wikidot_marked_bare_close("#[[/footnote]]", 0), Some("#"));
        assert_eq!(wikidot_marked_bare_close("[[/footnote]]", 0), None);
        assert_eq!(wikidot_marked_bare_close("x", 99), None);

        let mut elements = Vec::new();
        restore_wikidot_footnote_trailing_colon_line(&mut elements, "x", 0);
        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        restore_wikidot_footnote_trailing_colon_line(
            &mut elements,
            "[[footnote]]x\n:[[/footnote]]",
            0,
        );
        assert!(elements.contains(&Element::Text(Cow::Borrowed(":"))));
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed(":"))],
            AttributeMap::new(),
        )))];
        restore_wikidot_footnote_trailing_colon_line(
            &mut elements,
            "[[footnote]]: a\n:[[/footnote]]",
            0,
        );
        let mut elements = vec![Element::Text(Cow::Borrowed(":"))];
        restore_wikidot_footnote_trailing_colon_line(
            &mut elements,
            "[[footnote]]: a\n:[[/footnote]]",
            0,
        );
        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        restore_wikidot_footnote_trailing_colon_line(
            &mut elements,
            "[[footnote]]: a\n:[[/footnote]]",
            0,
        );
        assert!(!wikidot_joined_definition_term_swallows_footnote(
            ":  [[footnote]]",
            3
        ));
        assert!(wikidot_joined_definition_term_swallows_footnote(
            ": term[[footnote]]",
            6
        ));

        let mut elements = vec![Element::Text(Cow::Borrowed("*"))];
        assert!(wikidot_footnote_strip_trailing_marker(&mut elements, "*"));
        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(!wikidot_footnote_strip_trailing_marker(&mut elements, "*"));
        assert!(!wikidot_empty_body_list_close("[[footnote]]x", 0));
        assert!(wikidot_empty_body_list_close(
            "[[footnote]]\n*[[/footnote]]",
            0
        ));
        assert!(!wikidot_footnote_blank_line_before("[[footnote]]x", 0, 99));
        assert!(!wikidot_footnote_blank_line_before("[[footnote]]", 0, 0));
        assert!(!wikidot_footnote_blank_line_before("[[footnote]]x", 0, 999));
        assert!(!wikidot_footnote_blank_line_before("[[footnote]]x", 0, 13));
    }
}

#[cfg(test)]
mod targeted_footnote_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, Container, ContainerType, Element, InlineFormatKind,
        PartialElement, WikidotBlockCloseKind, WikidotBlockFrameElement,
        WikidotBlockShell,
    };
    use std::borrow::Cow;

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    #[test]
    fn footnote_batch4_string_and_div_format_helpers() {
        assert_eq!(wikidot_footnote_trailing_center_line("a\n= \u{00a0}"), None);
        let mut elements = vec![text("ab")];
        assert!(!wikidot_footnote_strip_trailing_marker(&mut elements, "x"));
        let mut elements = vec![text("*")];
        assert!(!wikidot_footnote_strip_trailing_marker(&mut elements, "**"));
        assert!(!wikidot_empty_body_list_close("\u{5b}\u{5b}/footnote]]", 0));
        assert!(!wikidot_footnote_blank_line_before(
            "\u{5b}\u{5b}footnote",
            0,
            99
        ));
        assert!(!wikidot_contains_closed_explicit_table(
            "\u{5b}\u{5b}tablex]]"
        ));
        assert!(wikidot_contains_closed_explicit_table(
            "\u{5b}\u{5b}table]]\nx\n\u{5b}\u{5b}/table]]"
        ));
        assert!(!wikidot_contains_closed_explicit_table(
            "\u{5b}\u{5b}table]]\nx"
        ));
        assert!(!wikidot_source_has_footnote_after("no close", 0));

        let children = vec![text("--")];
        assert_eq!(
            literal_div_format_close("tail", &children, "--"),
            Some(("tail".to_owned(), true))
        );
        assert_eq!(
            literal_div_format_close("abc--", &[], "--"),
            Some(("abc".to_owned(), false))
        );
        assert_eq!(literal_div_format_close("abc", &[], "--"), None);

        let elements = vec![text("x"), text("--")];
        assert_eq!(literal_div_format_opener(&elements, 2, "--"), Some(1));
        let elements = vec![text("x")];
        assert_eq!(literal_div_format_opener(&elements, 1, "--"), None);
        let elements = vec![Element::HorizontalRule];
        assert_eq!(literal_div_format_opener(&elements, 1, "--"), None);
    }

    #[test]
    fn footnote_batch4_block_parser_predicates() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            ("<<footnoteblock", false),
            ("<<footnoteblock]]  \r\nbody", true),
            ("<<footnoteblock]]  \r\n", false),
            ("<<footnoteblock]]\nbody", false),
            ("<<footnoteblock]] \nbody", true),
        ] {
            let source = wiki(source);
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            assert_eq!(
                wikidot_footnote_block_has_trailing_ws_before_newline(&parser, 0),
                expected,
                "{source:?}"
            );
        }

        for (source, expected) in [
            ("<<footnoteblock", false),
            ("<<footnoteblock]] \r\n", true),
            ("<<footnoteblock]] x", false),
            ("<<footnoteblock]] \n+* h", true),
        ] {
            let source = wiki(source);
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            assert_eq!(
                wikidot_footnote_block_trailing_ws_followed_by_blank_or_heading(
                    &parser, 0
                ),
                expected,
                "{source:?}"
            );
        }

        for (source, expected) in [
            ("<<footnoteblock]]\n<<ul_]]x<</ul]]", None),
            ("<<footnoteblock]]\nbody", Some(true)),
        ] {
            let source = wiki(source);
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            assert_eq!(
                wikidot_empty_bof_footnoteblock_trailing_ws_break(&parser, 0),
                expected,
                "{source:?}"
            );
        }

        for (source, expected) in [
            ("<<footnoteblock", false),
            ("<<footnoteblock]]x", false),
            ("<<footnoteblock]]\n<<ul_]]x", true),
        ] {
            let source = wiki(source);
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            assert_eq!(
                wikidot_footnote_block_followed_by_scored_list(&parser, 0),
                expected,
                "{source:?}"
            );
        }

        for (source, expected) in [
            ("<<footnoteblock", false),
            ("<<footnoteblock]]x", false),
            ("<<footnoteblock]]\n<<ul]]x", true),
        ] {
            let source = wiki(source);
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            assert_eq!(
                wikidot_footnote_block_followed_by_unscored_list(&parser, 0),
                expected,
                "{source:?}"
            );
        }

        let tokenization = crate::tokenize("abc");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_footnote_block_preceded_by_block_line(&parser, 0));
        let tokenization = crate::tokenize("<<footnote]]x<</footnote]]  ");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_footnote_closer_line_marker(&parser, 0).is_none());

        for source in [
            "",
            "<</div]]x",
            "[!-- c --]x",
            "<</footnote]]x",
            "a\n",
            "<<div]]\nx",
        ] {
            let source = wiki(source);
            let tokenization = crate::tokenize(&source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = wikidot_footnote_zone_end(&parser);
        }
    }

    #[test]
    fn footnote_batch4_literal_div_tail_merges() {
        let mut elements = vec![
            paragraph(vec![text("x")]),
            Element::Text(Cow::Borrowed("\n\u{5b}\u{5b}div]]body\u{5b}\u{5b}/div]]")),
        ];
        merge_wikidot_footnote_literal_div_tail(&mut elements);
        assert_eq!(elements.len(), 1);
        let container = crate::test::element_container(&elements[0]).expect("paragraph");
        assert!(container.elements().iter().any(
            |element| matches!(element, Element::Text(text) if text.contains("\u{5b}\u{5b}div]]"))
        ));

        let mut elements = vec![
            text("--"),
            text("\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]"),
            paragraph(vec![text("tail"), text("--")]),
        ];
        merge_wikidot_footnote_literal_div_tail(&mut elements);
        assert!(matches!(
            elements.first(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Strikethrough
        ));

        let mut elements = vec![
            text("--"),
            text("\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]"),
            paragraph(vec![text("tail--"), text("child")]),
        ];
        merge_wikidot_footnote_literal_div_tail(&mut elements);
        assert!(matches!(
            elements.first(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Strikethrough
        ));
        assert!(elements.len() >= 2);

        let mut elements = vec![
            text("\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]"),
            paragraph(vec![text("plain")]),
        ];
        merge_wikidot_footnote_literal_div_tail(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![
            text(",,"),
            text("\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]"),
            paragraph(vec![text("tail,,")]),
        ];
        merge_wikidot_footnote_literal_div_tail(&mut elements);
        assert!(matches!(
            elements.first(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Subscript
        ));
    }

    #[test]
    fn footnote_batch4_bibliography_marker_and_spent_quote_tail() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("* \u{5b}\u{5b}/bibliography]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let mut elements = vec![
            text("\u{5b}\u{5b}bibliography]]"),
            Element::LineBreak,
            paragraph(vec![text("\u{5b}\u{5b}/bibliography]]")]),
        ];
        repair_wikidot_footnote_bibliography_marker_line(&parser, &mut elements);
        assert!(matches!(elements.last(), Some(Element::List { .. })));

        let tokenization = crate::tokenize("> \u{5b}\u{5b}/bibliography]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let mut elements = vec![
            text("\u{5b}\u{5b}bibliography]]"),
            paragraph(vec![text("\u{5b}\u{5b}/bibliography]]")]),
        ];
        repair_wikidot_footnote_bibliography_marker_line(&parser, &mut elements);
        assert!(matches!(
            elements.last(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Blockquote
        ));

        let mut elements = vec![
            text(">"),
            Element::HorizontalRule,
            Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                vec![paragraph(vec![text("a")]), paragraph(vec![text("b")])],
                AttributeMap::new(),
            ))),
        ];
        bare_wikidot_footnote_spent_quote_tail(&mut elements);
        assert!(
            elements
                .iter()
                .filter(|element| matches!(element, Element::LineBreak))
                .count()
                >= 2
        );
    }

    #[test]
    fn footnote_batch4_scope_open_scan_variants() {
        let attrs = AttributeMap::new();
        let span_open = || {
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(Cow::Borrowed("\u{5b}\u{5b}span]]")),
                false,
            ))
        };
        let elements = vec![
            span_open(),
            Element::Partial(PartialElement::InlineSpanClose(Box::new(Cow::Borrowed(
                "\u{5b}\u{5b}/span]]",
            )))),
            Element::Partial(PartialElement::InlineSizeOpen(Box::new((
                Cow::Borrowed("\u{5b}\u{5b}size 1]]"),
                Cow::Borrowed("1"),
                None,
            )))),
            Element::Partial(PartialElement::InlineSizeClose(Box::new(Cow::Borrowed(
                "\u{5b}\u{5b}/size]]",
            )))),
            Element::Partial(PartialElement::InlineColorOpen(
                Box::new(Cow::Borrowed("\u{5b}\u{5b}color red]]")),
                false,
            )),
            Element::Partial(PartialElement::InlineColorClose),
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            Element::Partial(PartialElement::InlineAnchorClose(Box::new(Cow::Borrowed(
                "\u{5b}\u{5b}/a]]",
            )))),
            Element::Partial(PartialElement::InlineFormatOpen(InlineFormatKind::Bold)),
            Element::Partial(PartialElement::InlineFormatOpen(InlineFormatKind::Bold)),
            Element::Partial(PartialElement::InlineFormatClose(InlineFormatKind::Bold)),
            Element::Partial(PartialElement::InlineFormatClose(
                InlineFormatKind::Italics,
            )),
            Element::Partial(PartialElement::WikidotBlockOpen(WikidotBlockShell::Note {
                head: 0,
                outer_close_eof: false,
            })),
            Element::Partial(PartialElement::WikidotBlockClose(
                WikidotBlockCloseKind::Note { head: 0 },
            )),
            paragraph(vec![span_open()]),
            Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
                attributes: attrs.clone(),
                children: vec![span_open()],
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            })),
            Element::Partial(PartialElement::WikidotFoster(Box::new(vec![span_open()]))),
            Element::Partial(PartialElement::WikidotCollapsibleTail(Box::new(vec![
                span_open(),
            ]))),
        ];
        assert!(wikidot_scope_open_at(&elements));
        let elements = vec![
            Element::Partial(PartialElement::InlineSpanClose(Box::new(Cow::Borrowed(
                "\u{5b}\u{5b}/span]]",
            )))),
            Element::Partial(PartialElement::InlineSizeClose(Box::new(Cow::Borrowed(
                "\u{5b}\u{5b}/size]]",
            )))),
            Element::Partial(PartialElement::InlineColorClose),
            Element::Partial(PartialElement::InlineAnchorClose(Box::new(Cow::Borrowed(
                "\u{5b}\u{5b}/a]]",
            )))),
            Element::Partial(PartialElement::InlineFormatClose(InlineFormatKind::Bold)),
            Element::Partial(PartialElement::WikidotBlockClose(
                WikidotBlockCloseKind::Note { head: 0 },
            )),
            Element::Text(Cow::Borrowed("plain")),
        ];
        assert!(!wikidot_scope_open_at(&elements));
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_footnote_batch4_parse_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    #[test]
    fn footnote_batch4_parse_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "<<bibliography]]\n: a : b <<footnote]]x\n<</bibliography]]",
            "<<footnote]]\nx\n= center<</footnote]]",
            "<<footnote]]\n= center<</footnote]]",
            "<<footnote]]\nx\n\n*<</footnote]]",
            "<<footnote]]\nx\n * <</footnote]]",
            "<<footnote]]\nx\n* <</footnote]]",
            "<<footnote]]\nx\n#<</footnote]]",
            "<<footnote]]\nx\n\n#<</footnote]]",
            "<<footnote]]\nx\n=<</footnote]]",
            "<<footnote]]\n=<</footnote]]",
            "<<footnote]]\nx\n+<</footnote]]",
            "<<footnote]]\nx\n----<</footnote]]",
            "<<footnote]]\nx\n====<</footnote]]",
            "<<footnote]]\nx\n~~~~<</footnote]]",
            "<<footnote]]\nx\n~~~~<<//footnote]]",
            "<<footnote]]\n~~~~<</footnote]]",
            "<<footnote]]\nx\n: term<</footnote]]",
            "<<footnote]]\n: term<</footnote]]",
            "<<footnote]]\n> *<</footnote]]",
            "<<footnote]]\n> <</div]]<</footnote]]",
            "<<footnote]]\nx\n\n<</div]]<</footnote]]",
            "<<span]]\u{0008}<<footnote]]x<</footnote]]#<</span]]",
            "<<collapsible]]\u{0008}<<footnote]]x<</footnote]]#",
            "\u{0008}<<footnote]]x<</footnote]]",
            "<<footnote]]x<</footnote]] tail",
            "> <<footnote]]x<</footnote]]",
            "> <<footnote]]x\n> <</footnote]] tail",
            "<<footnote]]\nx\n<</footnote]] tail",
            "<<footnote]]x\n\n<</footnote]]",
            "<<footnote]]<</footnote]]",
            "<<footnoteblock]]\n<</footnoteblock]]",
            "<<footnoteblock title=\"a\nb\"]]\nbody\n<</footnoteblock]]",
        ] {
            let input = wiki(source);
            let tokenization = crate::tokenize(&input);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
}

#[cfg(test)]
mod targeted_footnote_batch4_extra_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Element, PartialElement};
    use std::borrow::Cow;

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(token, slice, span.start..end)
    }

    #[test]
    fn footnote_batch4_zone_end_multiline_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let base = crate::tokenize("a\nb");
        let custom = base.with_tokens(vec![
            tok(Token::Other, "a\nb", 0..3),
            tok(Token::InputEnd, "", 3..3),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(wikidot_footnote_zone_end(&parser), 2);

        let base = crate::tokenize("\n b");
        let custom = base.with_tokens(vec![
            tok(Token::Other, "\n b", 0..3),
            tok(Token::InputEnd, "", 3..3),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(wikidot_footnote_zone_end(&parser), usize::MAX);

        let base = crate::tokenize("x\n y");
        let custom = base.with_tokens(vec![
            tok(Token::Other, "x", 0..1),
            tok(Token::Other, "\n y", 1..4),
            tok(Token::InputEnd, "", 4..4),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(wikidot_footnote_zone_end(&parser), 2);
    }

    #[test]
    fn footnote_batch4_row_tail_scope_open() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_wikidot_row_suffix_at(0);
        let mut elements = vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(Cow::Borrowed("\u{5b}\u{5b}span]]")),
                false,
            )),
            Element::Text(Cow::Borrowed("||")),
        ];
        assert!(footnote_row_tail(&mut parser, &mut elements).is_empty());
    }
}

#[cfg(test)]
mod targeted_footnote_batch4_more_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(token, slice, span.start..end)
    }

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    #[test]
    fn footnote_batch4_closer_marker_and_parse_candidates() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "<<bibliography]]\n<<footnote]]x\n<</bibliography]]",
            "<<bibliography]]\nfoo\n<<footnote]]x\n<</bibliography]]",
            "<<footnote]]x\n= center<</footnote]]",
            "<<footnote]]x\n= center \n<</footnote]]",
            "<<footnote]]x\n\n= center<</footnote]]",
            "<<footnote]]x\n= center y\n<</footnote]]",
            "<<footnote]]x\n* item\n\n*<</footnote]]",
            "<<footnote]]x\n\n*<</footnote]]",
            "<<footnote]]x\n\n=<</footnote]]",
            "<<footnote]]x\n\n= <</footnote]]",
            "<<footnote]]\n= <</footnote]]",
            "<<footnote]]\n=\t<</footnote]]",
            "<<footnote]]\n\n= <</footnote]]",
            "<<footnote]]\n: term<</footnote]]",
            "<<footnote]]\n \n: term<</footnote]]",
            "<<footnote]]\n\n: term<</footnote]]",
            "<<span]]\u{0008}<<footnote]]x<</span]]",
            "<<collapsible]]\u{0008}<<footnote]]x<</collapsible]]",
            "<<div]]\u{0008}<<footnote]]x\n<</div]]",
            "<<span]]\u{0008}<<footnote]]x<</footnote]]]<</span]]",
            "<<span]]\u{0008}<<footnote]]x<</footnote]]] <</span]]",
            "<<span]]\u{0008}<<footnote]]x<</footnote]]]x<</span]]",
            "<<collapsible]]\u{0008}<<footnote]]x<</footnote]]]<</collapsible]]",
            "<<footnote]]x\n= center\n<</footnote]]",
            "<<footnote]]x\n\n= center<</footnote]]",
            "<<footnote]]\nx\n= center<</footnote]]",
            "<<footnote]]x\n* item\n*<</footnote]]",
            "<<footnote]]\n*<</footnote]]",
            "<<footnote]]x\n\n#<</footnote]]",
            "<<footnote]]x\n\n= <</footnote]]",
            "<<footnote]]\n= <</footnote]]",
            "<<footnote]]\n\n: term<</footnote]]",
            "<<footnote]]\n \n: term<</footnote]]",
        ] {
            let input = wiki(source);
            let tokenization = crate::tokenize(&input);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }

    #[test]
    fn footnote_batch4_zone_scan_synthetic_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let base = crate::tokenize("x");
        let custom = base.with_tokens(vec![tok(Token::Other, "x", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(wikidot_footnote_zone_end(&parser), usize::MAX);

        let base = crate::tokenize("[!-- --]");
        let custom = base.with_tokens(vec![
            tok(Token::LeftComment, "[!--", 0..4),
            tok(Token::Other, "--", 4..6),
            tok(Token::RightBracket, "]", 6..7),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(wikidot_footnote_zone_end(&parser), usize::MAX);

        let base = crate::tokenize("x]]   ");
        let custom = base.with_tokens(vec![tok(Token::InputEnd, "", 7..7)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(wikidot_footnote_closer_line_marker(&parser, 0).is_none());

        let source = wiki("<<footnote]]x<</footnote]] tail");
        let base = crate::tokenize(&source);
        let custom = base.with_tokens(vec![tok(Token::InputEnd, "", source.len()..5)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_quote_close_tail_at(&parser, 0));
    }
}

#[cfg(test)]
mod targeted_footnote_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{ContainerType, Element};
    use std::borrow::Cow;

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(token, slice, span.start..end)
    }

    #[test]
    fn footnote_batch5_helper_branch_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut elements = vec![Element::Text(Cow::Borrowed("tail"))];
        restore_wikidot_footnote_first_body_line(
            &mut elements,
            "\u{5b}\u{5b}footnote]]\n>>>tail\n\u{5b}\u{5b}/footnote]]",
            0,
        );
        let mut elements = Vec::new();
        restore_wikidot_footnote_trailing_colon_line(
            &mut elements,
            "\u{5b}\u{5b}footnote]]x\n:\u{5b}\u{5b}/footnote]]",
            0,
        );
        assert_eq!(elements, vec![Element::Text(Cow::Borrowed(":"))]);
        assert!(!wikidot_token_space_precedes_footnote("x {{}}", 6));

        let mut elements = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed("x")), Element::LineBreak],
                AttributeMap::new(),
            ))),
            Element::Text(Cow::Borrowed("\n\u{5b}\u{5b}div]]body\u{5b}\u{5b}/div]]")),
        ];
        merge_wikidot_footnote_literal_div_tail(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![
            Element::Text(Cow::Borrowed("--")),
            Element::Text(Cow::Borrowed("\u{5b}\u{5b}div]]body\u{5b}\u{5b}/div]]")),
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed("--"))],
                AttributeMap::new(),
            ))),
        ];
        merge_wikidot_footnote_literal_div_tail(&mut elements);
        assert!(matches!(
            elements.first(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Strikethrough
        ));

        let source = "\u{5b}\u{5b}footnoteblock]] \n+*x";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            !wikidot_footnote_block_trailing_ws_followed_by_blank_or_heading(&parser, 0)
        );

        let source = "[!--\u{5b}\u{5b}/";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::LeftComment, "[!--", 0..4),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 4..7),
            tok(Token::InputEnd, "", 7..7),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(wikidot_footnote_zone_end(&parser), usize::MAX);

        let source = "\n";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::Other, "\n", 0..1),
            tok(Token::InputEnd, "", 1..1),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(wikidot_footnote_zone_end(&parser), usize::MAX);
    }

    #[test]
    fn footnote_batch5_parse_custom_body_and_marker_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}footnote]]x\n= center\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::Identifier, &source[12..13], 12..13),
            tok(Token::LineBreak, &source[13..14], 13..14),
            tok(Token::Other, &source[14..15], 14..15),
            tok(Token::Whitespace, &source[15..16], 15..16),
            tok(Token::Identifier, &source[16..22], 16..22),
            tok(Token::LeftBlockEnd, &source[22..25], 22..25),
            tok(Token::Identifier, &source[25..33], 25..33),
            tok(Token::RightBlock, &source[33..35], 33..35),
            tok(Token::InputEnd, "", 35..35),
        ]);
        let _ = crate::parse(&custom, &page_info, &settings);

        let source = "\u{5b}\u{5b}footnote]]x\n\n*\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::LineBreak, &source[12..13], 12..13),
            tok(Token::LeftBlockEnd, &source[16..19], 16..19),
            tok(Token::Identifier, &source[19..27], 19..27),
            tok(Token::RightBlock, &source[27..29], 27..29),
            tok(Token::InputEnd, "", 29..29),
        ]);
        let _ = crate::parse(&custom, &page_info, &settings);

        let source = "\u{5b}\u{5b}footnote]]\n* \u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::LeftBlockEnd, &source[15..18], 15..18),
            tok(Token::Identifier, &source[18..26], 18..26),
            tok(Token::RightBlock, &source[26..28], 26..28),
            tok(Token::InputEnd, "", 28..28),
        ]);
        let _ = crate::parse(&custom, &page_info, &settings);

        let source = "\u{5b}\u{5b}footnote]]x\n\n=\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::LineBreak, &source[12..13], 12..13),
            tok(Token::LeftBlockEnd, &source[16..19], 16..19),
            tok(Token::Identifier, &source[19..27], 19..27),
            tok(Token::RightBlock, &source[27..29], 27..29),
            tok(Token::InputEnd, "", 29..29),
        ]);
        let _ = crate::parse(&custom, &page_info, &settings);

        let source = "\u{5b}\u{5b}footnote]]x\n= \u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::LineBreak, &source[12..13], 12..13),
            tok(Token::LeftBlockEnd, &source[16..19], 16..19),
            tok(Token::Identifier, &source[19..27], 19..27),
            tok(Token::RightBlock, &source[27..29], 27..29),
            tok(Token::InputEnd, "", 29..29),
        ]);
        let _ = crate::parse(&custom, &page_info, &settings);

        let source = "\u{5b}\u{5b}footnote]]x\n: term\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::LineBreak, &source[12..13], 12..13),
            tok(Token::LeftBlockEnd, &source[20..23], 20..23),
            tok(Token::Identifier, &source[23..31], 23..31),
            tok(Token::RightBlock, &source[31..33], 31..33),
            tok(Token::InputEnd, "", 33..33),
        ]);
        let _ = crate::parse(&custom, &page_info, &settings);
    }

    #[test]
    fn footnote_batch5_parse_more_marker_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}footnoteblock title=\"a\n\nb\"]]\nbody\n\u{5b}\u{5b}/footnoteblock]]",
            "\u{5b}\u{5b}collapsible]]\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]]\u{5b}\u{5b}/collapsible]]",
            "\u{5b}\u{5b}collapsible]]\n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]]\u{5b}\u{5b}/collapsible]]",
            "\u{5b}\u{5b}footnote]]\n= center\u{5b}\u{5b}/footnote]]",
            "\u{5b}\u{5b}footnote]]\nx\n\u{5b}\u{5b}/footnote]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
    #[test]
    fn footnote_batch6_custom_marker_and_fused_yield_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}footnote]]x\n\n*\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::Identifier, &source[12..13], 12..13),
            tok(Token::LineBreak, &source[13..14], 13..14),
            tok(Token::LeftBlockEnd, &source[16..19], 16..19),
            tok(Token::Identifier, &source[19..27], 19..27),
            tok(Token::RightBlock, &source[27..29], 27..29),
            tok(Token::InputEnd, "", 29..29),
        ]);
        let parsed = crate::parsing::parse_internal(&page_info, &settings, &custom);
        assert_eq!(parsed.footnotes.len(), 1);
        let body = &parsed.footnotes[0];
        assert_eq!(body.len(), 2);
        assert!(matches!(&body[0], Element::Text(text) if text.as_ref() == "x"));
        assert!(matches!(&body[1], Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && matches!(container.elements(), [Element::Text(text)] if text.as_ref() == "*")));

        let source = "\u{5b}\u{5b}footnote]]x\n\n=\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::Identifier, &source[12..13], 12..13),
            tok(Token::LineBreak, &source[13..14], 13..14),
            tok(Token::LeftBlockEnd, &source[16..19], 16..19),
            tok(Token::Identifier, &source[19..27], 19..27),
            tok(Token::RightBlock, &source[27..29], 27..29),
            tok(Token::InputEnd, "", 29..29),
        ]);
        let parsed = crate::parsing::parse_internal(&page_info, &settings, &custom);
        assert_eq!(parsed.footnotes.len(), 1);
        let body = &parsed.footnotes[0];
        assert_eq!(body.len(), 2);
        assert!(matches!(&body[0], Element::Text(text) if text.as_ref() == "x"));
        assert!(matches!(&body[1], Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && matches!(container.elements(), [Element::Text(text)] if text.as_ref() == "=")));

        let source = "\u{5b}\u{5b}footnote]]\n=\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let closer = source.find("\u{5b}\u{5b}/footnote]]").expect("closer");
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::LineBreak, &source[12..13], 12..13),
            tok(
                Token::LeftBlockEnd,
                &source[closer..closer + 3],
                closer..closer + 3,
            ),
            tok(
                Token::Identifier,
                &source[closer + 3..closer + 11],
                closer + 3..closer + 11,
            ),
            tok(
                Token::RightBlock,
                &source[closer + 11..closer + 13],
                closer + 11..closer + 13,
            ),
            tok(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let parsed = crate::parsing::parse_internal(&page_info, &settings, &custom);
        assert_eq!(
            parsed.footnotes,
            vec![vec![Element::Text(Cow::Borrowed("="))]]
        );

        let source = "\u{5b}\u{5b}footnote]]\n: term\u{5b}\u{5b}/footnote]]";
        let base = crate::tokenize(source);
        let closer = source.find("\u{5b}\u{5b}/footnote]]").expect("closer");
        let custom = base.with_tokens(vec![
            tok(Token::InputStart, "", 0..0),
            tok(Token::LeftBlock, &source[0..2], 0..2),
            tok(Token::Identifier, &source[2..10], 2..10),
            tok(Token::RightBlock, &source[10..12], 10..12),
            tok(Token::LineBreak, &source[12..13], 12..13),
            tok(
                Token::LeftBlockEnd,
                &source[closer..closer + 3],
                closer..closer + 3,
            ),
            tok(
                Token::Identifier,
                &source[closer + 3..closer + 11],
                closer + 3..closer + 11,
            ),
            tok(
                Token::RightBlock,
                &source[closer + 11..closer + 13],
                closer + 11..closer + 13,
            ),
            tok(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let parsed = crate::parsing::parse_internal(&page_info, &settings, &custom);
        assert_eq!(
            parsed.footnotes,
            vec![vec![Element::Text(Cow::Borrowed(": term"))]]
        );

        let source = "\u{5b}\u{5b}span]]\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/span]]\u{5b}\u{5b}/footnote]]]";
        let base = crate::tokenize(source);
        let custom_tokens: Vec<_> = base
            .tokens()
            .iter()
            .map(|token| {
                if token.token == Token::RightLink && token.span_end() == source.len() {
                    tok(Token::RightBlock, token.slice_in(source), token.span())
                } else {
                    token.clone()
                }
            })
            .collect();
        let custom = base.with_tokens(custom_tokens);
        let parsed = crate::parsing::parse_internal(&page_info, &settings, &custom);
        assert_eq!(
            parsed.footnotes,
            vec![vec![Element::Text(Cow::Borrowed("x"))]]
        );
        let result = parsed.result.expect("footnote parse");
        assert!(
            matches!(
                result.item.as_slice(),
                [Element::Container(container)]
                    if matches!(
                        container.elements(),
                        [
                            _,
                            _,
                            Element::Partial(PartialElement::InlineSpanClose(_)),
                            Element::Text(text),
                        ] if text.as_ref() == "]"
                    )
            ),
            "expected paragraph with fused footnote bracket after span close, got {:?}",
            result.item
        );
    }

    #[test]
    fn footnote_unclosed_in_bibliography_and_strip_trailing_non_text() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}bibliography]]\n: a \u{5b}\u{5b}footnote]]x\n\u{5b}\u{5b}/bibliography]]";
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = tree;

        let mut elements = vec![Element::LineBreak];
        assert!(!wikidot_footnote_strip_trailing_text(&mut elements, "x"));

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("x"))],
            AttributeMap::new(),
        )))];
        bare_wikidot_footnote_spent_quote_tail(&mut elements);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn footnote_line_break_helpers_cover_both_branches() {
        let mut elems = vec![Element::Text(Cow::Borrowed("a")), Element::LineBreak];
        pop_trailing_line_break(&mut elems);
        assert_eq!(elems, vec![Element::Text(Cow::Borrowed("a"))]);
        pop_trailing_line_break(&mut elems);
        assert_eq!(elems, vec![Element::Text(Cow::Borrowed("a"))]);

        let mut sole = vec![Element::LineBreak];
        clear_sole_line_break(&mut sole);
        assert!(sole.is_empty());
        let mut multi = vec![Element::Text(Cow::Borrowed("a")), Element::LineBreak];
        clear_sole_line_break(&mut multi);
        assert_eq!(multi.len(), 2);

        assert!(!wikidot_ends_with_closed_scored_inline(
            "[[spanfoo[[/span]]"
        ));
    }

    #[test]
    fn footnote_unclosed_before_bibliography_closer_fails() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}footnote]]x\n\u{5b}\u{5b}/bibliography]]\n\u{5b}\u{5b}/footnote ]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.enter_wikidot_bibliography_body();
        parser.set_block(&BLOCK_FOOTNOTE);
        let result = parse_footnote_ref(&mut parser, "footnote", 0, false, false, false);
        assert!(result.is_err());
    }

    #[test]
    fn footnote_leave_enclosing_closer_rejects_non_yielding_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[footnote]][[div]][[/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let close_start = source.find("[[/div]]").unwrap();
        while parser.current().span_start() < close_start {
            parser.step().unwrap();
        }
        let mut wrap = ParserWrap::new(&mut parser);
        wrap.set_wikidot_footnote_body_head_byte(Some(0));
        wrap.push_body_end_boundary(&["div"], false);
        let result = wikidot_leave_enclosing_closer_for_parent(&mut wrap);
        assert!(matches!(result, Ok(None)));
        wrap.pop_body_end_boundary();
    }

    #[test]
    fn footnote_batch48_unclosed_before_bibliography_closer_variants() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}footnote]]x\n\u{5b}\u{5b}/bibliography]]\n\u{5b}\u{5b}/footnote_]]",
            "\u{5b}\u{5b}footnote]]x\n\u{5b}\u{5b}/bibliography]]\n\u{5b}\u{5b}/footnote ]]",
            "\u{5b}\u{5b}footnote]]x\n\u{5b}\u{5b}/bibliography]]\n\u{5b}\u{5b}/footnote\t]]",
            "\u{5b}\u{5b}footnote]]x\n\u{5b}\u{5b}/bibliography]]\n\u{5b}\u{5b}/footnote[!--c--]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            parser.enter_wikidot_bibliography_body();
            parser.set_block(&BLOCK_FOOTNOTE);
            let _ = parse_footnote_ref(&mut parser, "footnote", 0, false, false, false);
        }
        for source in [
            "\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote_]]",
            "\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote ]]",
            "\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote\t]]",
            "\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote[!--c--]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            parser.set_block(&BLOCK_FOOTNOTE);
            let _ = parse_footnote_ref(&mut parser, "footnote", 0, false, false, false);
        }
    }

    #[test]
    fn footnote_helpers_cover_non_matching_shapes() {
        let mut elements = vec![Element::LineBreak];
        assert!(pop_trailing_text(&mut elements).is_none());
        assert!(take_blockquote_paragraphs(&mut elements, 0).is_none());

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![],
            AttributeMap::new(),
        )))];
        assert!(take_blockquote_paragraphs(&mut elements, 0).is_none());

        let mut para_attrs = AttributeMap::new();
        para_attrs.insert("id", Cow::Borrowed("keep"));
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![text!("a")],
                    para_attrs,
                ))),
                Element::LineBreak,
            ],
            AttributeMap::new(),
        )))];
        assert!(take_blockquote_paragraphs(&mut elements, 0).is_none());
        assert!(matches!(
            &elements[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Blockquote
                    && container.elements().len() == 2
        ));

        let mut elements = vec![
            text!("[[div]][[/div]]"),
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::LineBreak],
                AttributeMap::new(),
            ))),
        ];
        assert!(take_literal_div_tail_pair(&mut elements, 0).is_none());
        assert_eq!(elements.len(), 2);

        let mut elements = vec![text!("[[div]][[/div]]"), Element::LineBreak];
        assert!(take_literal_div_tail_pair(&mut elements, 0).is_none());
        assert_eq!(elements.len(), 2);

        let mut elements = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![text!("a")],
                AttributeMap::new(),
            ))),
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![text!("b")],
                AttributeMap::new(),
            ))),
        ];
        unwrap_wikidot_scored_inline_blank_paragraphs(
            &mut elements,
            "[[span_]]a[[/span]]\n\nb",
        );
        assert_eq!(elements.len(), 2);

        let mut elements = vec![
            text!(">"),
            Element::HorizontalRule,
            Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                vec![Element::LineBreak],
                AttributeMap::new(),
            ))),
        ];
        bare_wikidot_footnote_spent_quote_tail(&mut elements);
        assert_eq!(elements.len(), 3);
    }
}
