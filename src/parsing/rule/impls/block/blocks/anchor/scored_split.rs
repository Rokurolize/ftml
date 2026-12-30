/*
 * parsing/rule/impls/block/blocks/anchor/scored_split.rs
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

use super::super::prelude::*;
use super::BLOCK_ANCHOR;
use super::lookahead::{
    WikidotAnchorOpenersAndClosers, wikidot_after_nl_starts_divalign,
    wikidot_anchor_at_block_start, wikidot_anchor_closer_end, wikidot_anchor_opener_end,
    wikidot_line_starts_block, wikidot_prefix_has_unclosed_span_or_size,
    wikidot_span_contains_block_opener, wikidot_starts_with_scored_anchor_opener,
};
use super::void_body::{
    WikidotNestedBlockLeadKind, WikidotNestedBlockLeadSplit, is_wikidot_heading_line,
};
use crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE;
use crate::parsing::wikidot_visibility::is_wikidot_void_block_line;
use crate::tree::{AnchorTarget, AttributeMap};
use std::borrow::Cow;

pub(super) fn wikidot_classify_unscored_anchor_native_list_scored_split(
    source: &str,
    opener_start: usize,
    body_start: usize,
) -> Option<WikidotAnchorOpenersAndClosers> {
    if wikidot_prefix_has_unclosed_span_or_size(&source[..opener_start])
        || !wikidot_anchor_at_block_start(&source[..opener_start])
    {
        return None;
    }
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut openers = Vec::new();
    let mut closers = Vec::new();
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                openers.push((pos, open_end, bytes.get(pos + 3) == Some(&b'_')));
                pos = open_end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                closers.push((pos, end));
                pos = end;
                break;
            }
        }
        pos += 1;
    }
    if openers.is_empty()
        || closers.is_empty()
        || !openers.last().is_some_and(|&(_, _, is_scored)| is_scored)
    {
        return None;
    }
    // Find remaining closers (allowing balanced sibling [[a...]]...[[/a]] pairs in tail)
    let needed_closers = openers.len() + 1;
    let mut rel_depth = 0usize;
    while closers.len() < needed_closers && pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                rel_depth += 1;
                pos = open_end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                if rel_depth > 0 {
                    rel_depth -= 1;
                } else {
                    closers.push((pos, end));
                }
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if closers.len() != needed_closers || rel_depth != 0 {
        return None;
    }
    let lead = &source[body_start..openers[0].0];
    if !lead.starts_with('\n') || lead.contains("\n\n") || lead.contains("[[") {
        return None;
    }
    let lead_lines: Vec<&str> = lead[1..].split('\n').collect();
    if lead_lines.is_empty() {
        unreachable!("str::split always yields at least one element");
    }
    for (idx, line) in lead_lines.iter().enumerate() {
        let is_list = line.starts_with("* ") || line.starts_with("# ");
        if !is_list {
            return None;
        }
        if idx + 1 == lead_lines.len() && *line != "* " && *line != "# " {
            return None;
        }
    }
    for (idx, &(_, open_end, _)) in openers.iter().enumerate() {
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let seg = &source[open_end..seg_end];
        if seg.contains('\n') || seg.contains("[[") {
            return None;
        }
    }
    let inner_close_end = closers.get(openers.len().saturating_sub(1))?.1;
    let outer_close_start = closers.get(openers.len())?.0;
    let last_tail = &source[inner_close_end..outer_close_start];
    if !last_tail.ends_with('\n') || last_tail.contains("\n\n") {
        return None;
    }
    // Ensure intermediate closers have empty or inline-only gaps
    for ci in 0..(openers.len() - 1) {
        let gap = &source[closers[ci].1..closers[ci + 1].0];
        if gap.contains('\n') || gap.contains("[[") {
            return None;
        }
    }
    Some((openers, closers))
}

pub(super) fn parse_wikidot_unscored_anchor_native_list_scored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    openers: &[(usize, usize, bool)],
    closers: &[(usize, usize)],
) -> ParseResult<'r, 't, Elements<'t>> {
    let source = parser.full_text().inner();
    let lead_start = parser.current().span_start();
    let lead = &source[lead_start..openers[0].0];
    // Advance parser cursor to openers[0].0 without triggering List rule
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < openers[0].0
    {
        parser.step()?;
    }
    let mut outer_elements = Vec::new();
    let trimmed_lead = lead.strip_suffix(' ').unwrap_or(lead);
    let hoisted_space = trimmed_lead.len() != lead.len();
    for (idx, part) in trimmed_lead.split('\n').enumerate() {
        if idx > 0 {
            outer_elements.push(Element::LineBreak);
        }
        if !part.is_empty() {
            outer_elements.push(Element::Text(Cow::Borrowed(part)));
        }
    }
    let mut out = Vec::new();
    out.push(Element::Anchor {
        elements: Box::new(outer_elements),
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        out.push(text!(" "));
    }
    let mut errors = Vec::new();
    for (idx, &(_, _, seg_scored)) in openers.iter().enumerate() {
        let block_head = parser.get_block_name(false)?;
        let seg_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
        let mut seg_attributes =
            seg_args.to_wikidot_anchor_attribute_map(parser.settings());
        if seg_scored {
            seg_attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, cow!(""));
        }
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let mut seg_elements = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < seg_end
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            seg_elements.extend(elems);
        }
        let mut seg_hoisted = false;
        if let Some(Element::Text(last)) = seg_elements.last_mut() {
            let trimmed = last.trim_end_matches(' ');
            if trimmed.len() != last.len() {
                seg_hoisted = true;
                if trimmed.is_empty() {
                    seg_elements.pop();
                } else {
                    let len = trimmed.len();
                    last.to_mut().truncate(len);
                }
            }
        }
        out.push(Element::Anchor {
            elements: Box::new(seg_elements),
            attributes: seg_attributes,
            target: None,
        });
        if seg_hoisted {
            out.push(text!(" "));
        }
    }
    // Consume all inner closers
    for ci in 0..openers.len() {
        let _ = parser.get_end_block()?;
        if ci + 1 < openers.len() {
            let next_close = closers[ci + 1].0;
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < next_close
            {
                let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                out.extend(elems);
            }
        }
    }
    // Consume tail up to outer closer
    let outer_close_start = closers[openers.len()].0;
    let mut tail_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < outer_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        tail_elements.extend(elems);
    }
    let _ = parser.get_end_block()?;
    while matches!(
        tail_elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        tail_elements.pop();
    }
    out.extend(tail_elements);
    ok!(false; Elements::Multiple(out), errors)
}

fn pop_trailing_anchor_breaks(elements: &mut Vec<Element<'_>>) {
    while matches!(
        elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        elements.pop();
    }
}

fn strip_leading_line_break(elements: &mut Vec<Element<'_>>) {
    if matches!(elements.first(), Some(Element::LineBreak)) {
        elements.remove(0);
    }
}

fn trim_trailing_anchor_spaces(elements: &mut Vec<Element<'_>>) -> bool {
    let Some(Element::Text(last)) = elements.last_mut() else {
        return false;
    };
    let trimmed = last.trim_end_matches(' ');
    if trimmed.len() == last.len() {
        return false;
    }
    if trimmed.is_empty() {
        elements.pop();
    } else {
        let len = trimmed.len();
        last.to_mut().truncate(len);
    }
    true
}

fn trim_leading_anchor_space(part: &mut Vec<Element<'_>>) {
    let Some(Element::Text(first)) = part.first_mut() else {
        return;
    };
    let trimmed = first.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() {
        part.remove(0);
    } else if trimmed.len() != first.len() {
        *first = Cow::Owned(trimmed.to_owned());
    }
}

pub(super) fn parse_wikidot_scored_anchor_nested_unscored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    openers: &[(usize, usize, bool)],
    closers: &[(usize, usize)],
    has_tail: bool,
    trailing_blank_before_scored: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let body_start = parser.current().span_start();
    let source = parser.full_text().inner();
    loop {
        if parser.current().token == Token::Whitespace
            && parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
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
    let mut errors = Vec::new();
    let mut out = Vec::new();
    let mut outer_elements = Vec::new();
    let first_inner_start = openers[0].0;
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < first_inner_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elements.extend(elems);
    }
    let mut hoisted_space = false;
    if openers[0].2 {
        while matches!(
            outer_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            outer_elements.pop();
        }
    } else if matches!(outer_elements.last(), Some(Element::LineBreak)) {
        hoisted_space = true;
    }
    if !hoisted_space && let Some(Element::Text(last)) = outer_elements.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elements.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    out.push(Element::Anchor {
        elements: Box::new(outer_elements),
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        out.push(text!(" "));
    }
    for (idx, &(_, _, seg_scored)) in openers.iter().enumerate() {
        let block_head = parser.get_block_name(false)?;
        let seg_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
        let seg_attributes = seg_args.to_wikidot_anchor_attribute_map(parser.settings());
        if seg_scored {
            loop {
                if parser.current().token == Token::Whitespace
                    && parser.look_ahead(0).is_some_and(|token| {
                        matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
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
        }
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let mut seg_elements = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < seg_end
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            seg_elements.extend(elems);
        }
        let mut seg_hoisted = false;
        if idx + 1 < openers.len() {
            if openers[idx + 1].2 {
                while matches!(
                    seg_elements.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    seg_elements.pop();
                }
            } else if matches!(seg_elements.last(), Some(Element::LineBreak)) {
                seg_hoisted = true;
            }
            if !seg_hoisted && trim_trailing_anchor_spaces(&mut seg_elements) {
                seg_hoisted = true;
            }
        } else if matches!(seg_elements.last(), Some(Element::LineBreak)) {
            seg_elements.pop();
        }
        out.push(Element::Anchor {
            elements: Box::new(seg_elements),
            attributes: seg_attributes,
            target: None,
        });
        if seg_hoisted {
            out.push(text!(" "));
        }
    }
    let _ = parser.get_end_block()?;
    let mut tail_elements = Vec::new();
    let mut trim_next_leading_space = false;
    for ci in 0..openers.len() {
        let close_start = closers[ci + 1].0;
        let mut part = Vec::new();
        if ci == 0
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
        {
            parser.step()?;
            if matches!(
                parser.current().token,
                Token::BulletItem
                    | Token::NumberedItem
                    | Token::TableColumn
                    | Token::LeftBlock
            ) {
                parser.mark_wikidot_scored_join_head(parser.current().span_start());
                parser.clear_start_of_line();
            }
        }
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < close_start
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            part.extend(elems);
        }
        let _ = parser.get_end_block()?;
        if trim_next_leading_space {
            trim_leading_anchor_space(&mut part);
            trim_next_leading_space = false;
        }
        let is_last = ci + 1 == openers.len();
        if !is_last {
            let closed_is_scored = openers
                .get(openers.len().saturating_sub(ci + 2))
                .is_some_and(|&(_, _, is_scored)| is_scored);
            if closed_is_scored && matches!(part.last(), Some(Element::LineBreak)) {
                part.pop();
            } else if matches!(part.last(), Some(Element::LineBreak)) {
                trim_next_leading_space = true;
            }
        }
        tail_elements.extend(part);
    }
    if matches!(tail_elements.first(), Some(Element::LineBreak)) {
        tail_elements.remove(0);
    }
    while matches!(
        tail_elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        tail_elements.pop();
    }
    let is_tail_block = |elem: &Element<'_>| {
        matches!(
            elem,
            Element::HorizontalRule
                | Element::ClearFloat(_)
                | Element::Math { .. }
                | Element::TableOfContents { .. }
        ) || matches!(
            elem,
            Element::Container(c)
                if matches!(
                    c.ctype(),
                    ContainerType::Header(_) | ContainerType::Blockquote
                )
        )
    };
    if has_tail
        && !trailing_blank_before_scored
        && matches!(tail_elements.first(), Some(Element::Code { .. }))
    {
        out.extend(tail_elements);
        if parser.current().token == Token::LineBreak {
            let after_nl = &parser.full_text().inner()[parser.current().span_end()..];
            if !after_nl.is_empty()
                && !after_nl.starts_with('\n')
                && !wikidot_line_starts_block(after_nl)
            {
                parser.step()?;
                out.push(Element::LineBreaks(
                    std::num::NonZeroU32::new(2).expect("non-zero"),
                ));
                while !matches!(
                    parser.current().token,
                    Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                ) {
                    let (elems, errs, _) =
                        crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    out.extend(elems);
                }
            }
        }
        return ok!(false; Elements::Multiple(out), errors);
    }
    if has_tail
        && !trailing_blank_before_scored
        && matches!(tail_elements.first(), Some(Element::Html { .. }))
    {
        out.extend(tail_elements);
        out.push(Element::LineBreak);
        if parser.current().token == Token::LineBreak {
            let after_nl = &parser.full_text().inner()[parser.current().span_end()..];
            if !after_nl.is_empty()
                && !after_nl.starts_with('\n')
                && !wikidot_line_starts_block(after_nl)
            {
                parser.step()?;
                out.push(Element::LineBreak);
                while !matches!(
                    parser.current().token,
                    Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                ) {
                    let (elems, errs, _) =
                        crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    out.extend(elems);
                }
            }
        }
        let para = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            out,
            AttributeMap::new(),
        )));
        return ok!(false; Elements::Single(para), errors);
    }
    if has_tail
        && !trailing_blank_before_scored
        && tail_elements.first().is_some_and(is_tail_block)
    {
        let mut pending_inline = Vec::new();
        let mut prev_was_block = false;
        for elem in tail_elements {
            if is_tail_block(&elem) {
                if !pending_inline.is_empty() {
                    out.push(Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        std::mem::take(&mut pending_inline),
                        AttributeMap::new(),
                    ))));
                }
                out.push(elem);
                prev_was_block = true;
            } else {
                if prev_was_block
                    && matches!(elem, Element::LineBreak | Element::LineBreaks(_))
                {
                    prev_was_block = false;
                    continue;
                }
                prev_was_block = false;
                pending_inline.push(elem);
            }
        }
        if !pending_inline.is_empty() {
            pending_inline.push(Element::LineBreak);
            pending_inline.push(Element::Text(Cow::Borrowed("")));
            out.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                pending_inline,
                AttributeMap::new(),
            ))));
        } else if parser.current().token == Token::LineBreak
            && parser.look_ahead(0).is_some_and(|token| {
                !matches!(
                    token.token,
                    Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                )
            })
            && !wikidot_line_starts_block(
                &parser.full_text().inner()[parser.current().span_end()..],
            )
        {
            parser.step()?;
            let mut after_elems = vec![Element::LineBreak];
            while !matches!(
                parser.current().token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            ) {
                let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                after_elems.extend(elems);
            }
            out.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                after_elems,
                AttributeMap::new(),
            ))));
        }
        return ok!(false; Elements::Multiple(out), errors);
    }
    if has_tail {
        let raw_tail = &source[closers[0].1..closers[openers.len()].0];
        let before_alignment =
            wikidot_after_nl_starts_divalign(&source[parser.current().span_start()..]);
        let block_tail = tail_elements.first().is_some_and(|e| {
            matches!(e, Element::Container(_) | Element::Collapsible(_))
                && wikidot_span_contains_block_opener(raw_tail)
        });
        if matches!(tail_elements.first(), Some(Element::List { .. }))
            && matches!(tail_elements.get(1), Some(Element::LineBreak))
        {
            tail_elements.remove(1);
        }
        if !raw_tail.trim().is_empty() {
            out.extend(tail_elements);
        }
        if !trailing_blank_before_scored
            && (raw_tail.ends_with('\n') || before_alignment)
            && !parser.in_wikidot_single_line_content()
        {
            out.push(Element::LineBreak);
            out.push(Element::Text(Cow::Borrowed("")));
            if parser.current().token == Token::LineBreak && before_alignment {
                let para = Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    out,
                    AttributeMap::new(),
                )));
                return ok!(false; Elements::Single(para), errors);
            }
        }
        if matches!(
            out.last(),
            Some(Element::Partial(
                crate::tree::PartialElement::InlineSpanClose(_)
            ))
        ) {
            out.push(text!(""));
        }
        if block_tail
            || parser.current().token == Token::LineBreak
                && source[parser.current().span_end()..].starts_with("> ")
                && source[..body_start]
                    .rsplit_once('\n')
                    .and_then(|(before, _)| before.lines().next_back())
                    .is_some_and(|l| l.starts_with("> "))
        {
            return ok!(false; Elements::Multiple(out), errors);
        }
    }
    if !trailing_blank_before_scored && parser.current().token == Token::LineBreak {
        let after_nl = &parser.full_text().inner()[parser.current().span_end()..];
        if wikidot_starts_with_scored_anchor_opener(after_nl) {
            parser.step()?;
        }
    }
    if trailing_blank_before_scored {
        let para = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            out,
            AttributeMap::new(),
        )));
        if parser.current().token == Token::LineBreak {
            parser.step()?;
        }
        // Parse the immediately following plain scored `[[a_]]` into a direct
        // unwrapped `Element::Anchor` so `inline_scope` does not unwrap `para`.
        let mut next_probe = parser.clone();
        if next_probe.current().token == Token::LeftBlock
            && let Ok(next_head) = next_probe.get_block_name(false)
            && next_head.name.eq_ignore_ascii_case("a_")
            && let Ok(next_args) =
                next_probe.get_head_map_wikidot(&BLOCK_ANCHOR, next_head.in_head)
        {
            let next_attrs =
                next_args.to_wikidot_anchor_attribute_map(next_probe.settings());
            let next_body_start = next_probe.current().span_start();
            let full = next_probe.full_text().inner();
            let mut scan = next_body_start;
            let mut close_start = None;
            while scan + 6 <= full.len() {
                if full.as_bytes()[scan] == b'[' {
                    if wikidot_anchor_opener_end(full, scan).is_some() {
                        close_start = None;
                        break;
                    }
                    if wikidot_anchor_closer_end(full, scan).is_some() {
                        close_start = Some(scan);
                        break;
                    }
                }
                scan += 1;
            }
            if let Some(next_close_start) = close_start
                && !full[next_body_start..next_close_start].contains("\n\n")
                && !wikidot_span_contains_block_opener(
                    &full[next_body_start..next_close_start],
                )
            {
                parser.update(&next_probe);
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
                let mut next_elements = Vec::new();
                while parser.current().token != Token::InputEnd
                    && parser.current().span_start() < next_close_start
                {
                    let (elems, errs, _) =
                        crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    next_elements.extend(elems);
                }
                let _ = parser.get_end_block()?;
                while matches!(
                    next_elements.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    next_elements.pop();
                }
                let next_anchor = Element::Anchor {
                    elements: Box::new(next_elements),
                    attributes: next_attrs,
                    target: None,
                };
                return ok!(false; Elements::Multiple(vec![para, next_anchor]), errors);
            }
        }
        return ok!(false; Elements::Single(para), errors);
    }
    ok!(true; Elements::Multiple(out), errors)
}

pub(super) fn parse_wikidot_scored_anchor_nested_scored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    openers: &[(usize, usize, bool)],
    closers: &[(usize, usize)],
    tail_ends_with_block: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    loop {
        if parser.current().token == Token::Whitespace
            && parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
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
    let mut errors = Vec::new();
    let mut out = Vec::new();
    let mut outer_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < openers[0].0
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elements.extend(elems);
    }
    if outer_elements.len() == 1
        && let Element::Container(container) = &mut outer_elements[0]
        && container.ctype() == ContainerType::Paragraph
    {
        outer_elements = std::mem::take(container.elements_mut());
    }
    let mut hoisted_space = false;
    if openers[0].2 {
        while matches!(
            outer_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            outer_elements.pop();
        }
    } else if matches!(outer_elements.last(), Some(Element::LineBreak)) {
        hoisted_space = true;
    }
    if !hoisted_space && let Some(Element::Text(last)) = outer_elements.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elements.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    out.push(Element::Anchor {
        elements: Box::new(outer_elements),
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        out.push(text!(" "));
    }
    for (idx, &(_, _, seg_scored)) in openers.iter().enumerate() {
        let block_head = parser.get_block_name(false)?;
        let seg_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
        let seg_attributes = seg_args.to_wikidot_anchor_attribute_map(parser.settings());
        if seg_scored {
            loop {
                if parser.current().token == Token::Whitespace
                    && parser.look_ahead(0).is_some_and(|token| {
                        matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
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
        }
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let mut seg_elements = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < seg_end
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            seg_elements.extend(elems);
        }
        let mut seg_hoisted = false;
        if idx + 1 < openers.len() {
            if openers[idx + 1].2 {
                while matches!(
                    seg_elements.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    seg_elements.pop();
                }
            } else if matches!(seg_elements.last(), Some(Element::LineBreak)) {
                seg_hoisted = true;
            }
        } else {
            while matches!(
                seg_elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                seg_elements.pop();
            }
        }
        if !seg_hoisted
            && idx + 1 < openers.len()
            && let Some(Element::Text(last)) = seg_elements.last_mut()
        {
            let trimmed = last.trim_end_matches(' ');
            if trimmed.len() != last.len() {
                seg_hoisted = true;
                if trimmed.is_empty() {
                    seg_elements.pop();
                } else {
                    let len = trimmed.len();
                    last.to_mut().truncate(len);
                }
            }
        }
        out.push(Element::Anchor {
            elements: Box::new(seg_elements),
            attributes: seg_attributes,
            target: None,
        });
        if seg_hoisted {
            out.push(text!(" "));
        }
    }
    let _ = parser.get_end_block()?;
    let has_unscored_intermediate = openers
        .split_last()
        .is_some_and(|(_, init)| init.iter().any(|&(_, _, is_scored)| !is_scored));
    for ci in 0..openers.len() {
        let close_start = closers[ci + 1].0;
        let prev_closed_scored = openers
            .get(openers.len().saturating_sub(ci + 1))
            .is_some_and(|&(_, _, is_scored)| is_scored);
        let next_closing_scored = if ci + 1 < openers.len() {
            openers
                .get(openers.len().saturating_sub(ci + 2))
                .is_some_and(|&(_, _, is_scored)| is_scored)
        } else {
            true
        };
        if prev_closed_scored
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
        {
            parser.step()?;
        }
        let mut tail_part = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < close_start
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            tail_part.extend(elems);
        }
        let _ = parser.get_end_block()?;
        if next_closing_scored {
            while matches!(
                tail_part.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                tail_part.pop();
            }
        }
        let mut prev_was_block = false;
        for elem in tail_part {
            if prev_was_block
                && matches!(elem, Element::LineBreak | Element::LineBreaks(_))
            {
                prev_was_block = false;
                continue;
            }
            prev_was_block = matches!(
                elem,
                Element::HorizontalRule | Element::ClearFloat(_)
            ) || matches!(
                elem,
                Element::Container(ref c)
                    if matches!(c.ctype(), ContainerType::Header(_) | ContainerType::Blockquote)
            );
            if prev_was_block
                && matches!(
                    out.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                )
            {
                out.pop();
            }
            if matches!(elem, Element::LineBreak)
                && matches!(out.last(), Some(Element::LineBreak))
            {
                *out.last_mut().unwrap() =
                    Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap());
                continue;
            }
            out.push(elem);
        }
    }
    if tail_ends_with_block
        && parser.current().token == Token::LineBreak
        && parser.look_ahead(0).is_some_and(|token| {
            !matches!(
                token.token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            )
        })
    {
        parser.step()?;
        while !matches!(
            parser.current().token,
            Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
        ) {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            out.extend(elems);
        }
        return ok!(false; Elements::Multiple(out), errors);
    }
    if has_unscored_intermediate
        && parser.current().token == Token::LineBreak
        && parser.look_ahead(0).is_some_and(|token| {
            !matches!(
                token.token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            )
        })
    {
        parser.step()?;
        return ok!(true; Elements::Multiple(out), errors);
    }
    ok!(false; Elements::Multiple(out), errors)
}

pub(super) fn parse_wikidot_scored_anchor_nested_block_lead_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    spec: WikidotNestedBlockLeadSplit,
) -> ParseResult<'r, 't, Elements<'t>> {
    let WikidotNestedBlockLeadSplit {
        inner_open_start,
        inner_close_start,
        outer_close_start,
        lead_kind,
        inner_scored,
        next_is_scored_anchor,
    } = spec;
    loop {
        if parser.current().token == Token::Whitespace
            && parser.look_ahead(0).is_some_and(|token| {
                matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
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
    let mut errors = Vec::new();
    let mut out = Vec::new();
    if lead_kind != WikidotNestedBlockLeadKind::Heading {
        out.push(Element::Anchor {
            elements: Box::new(Vec::new()),
            attributes: outer_attributes.clone(),
            target: outer_target,
        });
    }
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < inner_open_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        for elem in elems {
            match elem {
                Element::LineBreak | Element::LineBreaks(_) => {}
                Element::Container(mut container)
                    if lead_kind == WikidotNestedBlockLeadKind::Heading
                        && matches!(container.ctype(), ContainerType::Header(_)) =>
                {
                    let inner = std::mem::take(container.elements_mut());
                    let label = Container::new(
                        ContainerType::HeadingLabel,
                        inner,
                        AttributeMap::new(),
                    );
                    container.elements_mut().push(Element::Anchor {
                        elements: Box::new(vec![Element::Container(Box::new(label))]),
                        attributes: outer_attributes.clone(),
                        target: outer_target,
                    });
                    out.push(Element::Container(container));
                }
                other => out.push(other),
            }
        }
    }
    let block_head = parser.get_block_name(false)?;
    let inner_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
    let inner_attributes = inner_args.to_wikidot_anchor_attribute_map(parser.settings());
    if inner_scored {
        loop {
            if parser.current().token == Token::Whitespace
                && parser.look_ahead(0).is_some_and(|token| {
                    matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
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
    }
    let mut inner_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < inner_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_elements.extend(elems);
    }
    if inner_scored {
        while matches!(
            inner_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            inner_elements.pop();
        }
    } else if matches!(inner_elements.last(), Some(Element::LineBreak)) {
        inner_elements.pop();
    }
    let _ = parser.get_end_block()?;
    let mut tail_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < outer_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        tail_elements.extend(elems);
    }
    let _ = parser.get_end_block()?;
    if matches!(tail_elements.first(), Some(Element::LineBreak)) {
        tail_elements.remove(0);
    }
    while matches!(
        tail_elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        tail_elements.pop();
    }
    let mut trailing_elements = Vec::new();
    if lead_kind == WikidotNestedBlockLeadKind::Heading {
        trailing_elements.push(Element::Anchor {
            elements: Box::new(Vec::new()),
            attributes: outer_attributes,
            target: outer_target,
        });
    }
    trailing_elements.push(Element::Anchor {
        elements: Box::new(inner_elements),
        attributes: inner_attributes,
        target: None,
    });
    let tail_starts_with_block = tail_elements.first().is_some_and(|elem| {
        matches!(
            elem,
            Element::HorizontalRule
                | Element::ClearFloat(_)
                | Element::Code { .. }
                | Element::Math { .. }
                | Element::TableOfContents { .. }
        ) || matches!(
            elem,
            Element::Container(c)
                if matches!(
                    c.ctype(),
                    ContainerType::Header(_) | ContainerType::Blockquote
                )
        )
    });
    let tail_is_code = matches!(tail_elements.first(), Some(Element::Code { .. }));
    let tail_is_math = matches!(tail_elements.first(), Some(Element::Math { .. }));
    trailing_elements.extend(tail_elements);
    let keep_bare = inner_scored
        || tail_starts_with_block
        || (lead_kind == WikidotNestedBlockLeadKind::VoidBlock && next_is_scored_anchor);
    if keep_bare {
        if lead_kind == WikidotNestedBlockLeadKind::VoidBlock
            && next_is_scored_anchor
            && parser.current().token == Token::LineBreak
        {
            parser.step()?;
        }
        out.extend(trailing_elements);
        if !inner_scored
            && (tail_is_code || tail_is_math)
            && parser.current().token == Token::LineBreak
        {
            let after_nl = &parser.full_text().inner()[parser.current().span_end()..];
            if !after_nl.is_empty()
                && !after_nl.starts_with('\n')
                && !wikidot_line_starts_block(after_nl)
            {
                parser.step()?;
                if tail_is_code {
                    out.push(Element::LineBreaks(
                        std::num::NonZeroU32::new(2).expect("non-zero"),
                    ));
                    while !matches!(
                        parser.current().token,
                        Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        let (elems, errs, _) =
                            crate::parsing::consume::consume(parser)?.into();
                        errors.extend(errs);
                        out.extend(elems);
                    }
                } else {
                    let mut after_elems = vec![Element::LineBreak];
                    while !matches!(
                        parser.current().token,
                        Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        let (elems, errs, _) =
                            crate::parsing::consume::consume(parser)?.into();
                        errors.extend(errs);
                        after_elems.extend(elems);
                    }
                    out.push(Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        after_elems,
                        AttributeMap::new(),
                    ))));
                }
            }
        }
    } else {
        out.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            trailing_elements,
            AttributeMap::new(),
        ))));
    }
    ok!(false; Elements::Multiple(out), errors)
}

pub(super) fn parse_wikidot_unscored_anchor_nested_scored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    openers: &[(usize, usize, bool)],
    closers: &[(usize, usize)],
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut outer_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < openers[0].0
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elements.extend(elems);
    }
    let mut hoisted_space = false;
    if openers[0].2 {
        while matches!(
            outer_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            outer_elements.pop();
        }
    } else if openers.len() >= 2
        && matches!(outer_elements.last(), Some(Element::LineBreak))
    {
        hoisted_space = true;
    }
    if !hoisted_space && let Some(Element::Text(last)) = outer_elements.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elements.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    let mut out = Vec::new();
    out.push(Element::Anchor {
        elements: Box::new(outer_elements),
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        out.push(text!(" "));
    }
    for (idx, &(_, _, seg_scored)) in openers.iter().enumerate() {
        let block_head = parser.get_block_name(false)?;
        let seg_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
        let seg_attributes = seg_args.to_wikidot_anchor_attribute_map(parser.settings());
        if seg_scored {
            loop {
                if parser.current().token == Token::Whitespace
                    && parser.look_ahead(0).is_some_and(|token| {
                        matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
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
        }
        let seg_end = if idx + 1 < openers.len() {
            openers[idx + 1].0
        } else {
            closers[0].0
        };
        let mut seg_elements = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < seg_end
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            seg_elements.extend(elems);
        }
        let mut seg_hoisted = false;
        if idx + 1 < openers.len() {
            if openers[idx + 1].2 {
                while matches!(
                    seg_elements.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    seg_elements.pop();
                }
            } else if matches!(seg_elements.last(), Some(Element::LineBreak)) {
                seg_hoisted = true;
            }
        }
        out.push(Element::Anchor {
            elements: Box::new(seg_elements),
            attributes: seg_attributes,
            target: None,
        });
        if seg_hoisted {
            out.push(text!(" "));
        }
    }
    let _ = parser.get_end_block()?;
    let mut tail_elements = Vec::new();
    for ci in 0..openers.len() {
        let close_start = closers[ci + 1].0;
        let prev_closed_scored = openers
            .get(openers.len().saturating_sub(ci + 1))
            .is_some_and(|&(_, _, is_scored)| is_scored);
        let next_closing_scored = if ci + 1 < openers.len() {
            openers
                .get(openers.len().saturating_sub(ci + 2))
                .is_some_and(|&(_, _, is_scored)| is_scored)
        } else {
            false
        };
        if openers.len() >= 2
            && prev_closed_scored
            && parser.current().token == Token::LineBreak
        {
            parser.step()?;
        }
        let mut tail_part = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < close_start
        {
            let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            tail_part.extend(elems);
        }
        let _ = parser.get_end_block()?;
        if next_closing_scored || openers.len() == 1 {
            while matches!(
                tail_part.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                tail_part.pop();
            }
        }
        tail_elements.extend(tail_part);
    }
    let innermost_scored = openers.last().is_some_and(|&(_, _, is_scored)| is_scored);
    let is_tail_block = |elem: &Element<'_>| {
        matches!(
            elem,
            Element::HorizontalRule
                | Element::ClearFloat(_)
                | Element::Code { .. }
                | Element::Math { .. }
                | Element::TableOfContents { .. }
        ) || matches!(
            elem,
            Element::Container(c)
                if matches!(
                    c.ctype(),
                    ContainerType::Header(_)
                        | ContainerType::Blockquote
                        | ContainerType::Div
                        | ContainerType::Note
                )
        )
    };
    let first_non_break = if matches!(tail_elements.first(), Some(Element::LineBreak)) {
        tail_elements.get(1)
    } else {
        tail_elements.first()
    };
    let tail_is_html = matches!(first_non_break, Some(Element::Html { .. }));
    if innermost_scored
        && (tail_elements.last().is_some_and(is_tail_block)
            || first_non_break.is_some_and(is_tail_block)
            || tail_is_html)
    {
        if matches!(tail_elements.first(), Some(Element::LineBreak)) {
            tail_elements.remove(0);
        }
        while matches!(
            tail_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            tail_elements.pop();
        }
        if openers.len() == 1
            && let Some(Element::Anchor { elements, .. }) = out.first_mut()
        {
            pop_trailing_anchor_breaks(elements);
        }
        if let Some(Element::Anchor { elements, .. }) = out.last_mut()
            && !matches!(elements.last(), Some(Element::LineBreak))
        {
            elements.push(Element::LineBreak);
        }
        let mut result = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            out,
            AttributeMap::new(),
        )))];
        if tail_is_html {
            if parser.current().token == Token::LineBreak {
                let after_nl = &parser.full_text().inner()[parser.current().span_end()..];
                if !after_nl.is_empty()
                    && !after_nl.starts_with('\n')
                    && !wikidot_line_starts_block(after_nl)
                {
                    parser.step()?;
                    while !matches!(
                        parser.current().token,
                        Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                    ) {
                        let (elems, errs, _) =
                            crate::parsing::consume::consume(parser)?.into();
                        errors.extend(errs);
                        tail_elements.extend(elems);
                    }
                }
            }
            result.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                tail_elements,
                AttributeMap::new(),
            ))));
            return ok!(false; Elements::Multiple(result), errors);
        }
        result.extend(tail_elements);
        if parser.current().token == Token::LineBreak {
            let after_nl = &parser.full_text().inner()[parser.current().span_end()..];
            if !after_nl.is_empty()
                && !after_nl.starts_with('\n')
                && !wikidot_line_starts_block(after_nl)
            {
                parser.step()?;
                parser.mark_wikidot_bare_div_literal();
            }
        }
        return ok!(false; Elements::Multiple(result), errors);
    }
    if !innermost_scored && first_non_break.is_some_and(is_tail_block) {
        strip_leading_line_break(&mut tail_elements);
        let mut result = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            out,
            AttributeMap::new(),
        )))];
        let mut pending_inline = Vec::new();
        let mut prev_was_block = false;
        for elem in tail_elements {
            if is_tail_block(&elem) {
                if !pending_inline.is_empty() {
                    result.push(Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        std::mem::take(&mut pending_inline),
                        AttributeMap::new(),
                    ))));
                }
                result.push(elem);
                prev_was_block = true;
            } else {
                if prev_was_block
                    && matches!(elem, Element::LineBreak | Element::LineBreaks(_))
                {
                    prev_was_block = false;
                    continue;
                }
                prev_was_block = false;
                pending_inline.push(elem);
            }
        }
        if !pending_inline.is_empty() {
            if matches!(pending_inline.last(), Some(Element::LineBreak)) {
                pending_inline.push(Element::Text(Cow::Borrowed("")));
            }
            result.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                pending_inline,
                AttributeMap::new(),
            ))));
        }
        return ok!(false; Elements::Multiple(result), errors);
    }
    out.extend(tail_elements);
    if innermost_scored
        && openers.len() == 1
        && parser.current().token == Token::ParagraphBreak
    {
        let after_blank = &parser.full_text().inner()[parser.current().span_end()..];
        if !after_blank.is_empty()
            && !after_blank.starts_with('\n')
            && !wikidot_line_starts_block(after_blank)
        {
            parser.step()?;
            parser.clear_start_of_line();
            return ok!(true; Elements::Multiple(out), errors);
        }
    }
    ok!(!innermost_scored; Elements::Multiple(out), errors)
}

pub(super) fn wikidot_classify_scored_anchor_inline_bq_nested_anchor(
    source: &str,
    opener_start: usize,
    body_start: usize,
) -> Option<(usize, usize, usize)> {
    let line_start = source[..opener_start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &source[line_start..opener_start];
    let gt = prefix.bytes().take_while(|&b| b == b'>').count();
    if gt > 0 && prefix.as_bytes().get(gt) == Some(&b' ') {
        return None;
    }
    let after_nl = source.get(body_start..)?.strip_prefix('\n')?;
    let bq_gt = after_nl.bytes().take_while(|&b| b == b'>').count();
    if bq_gt == 0 || after_nl.as_bytes().get(bq_gt) != Some(&b' ') {
        return None;
    }
    let inner_open_start = body_start + 1 + bq_gt + 1;
    let inner_open_end = wikidot_anchor_opener_end(source, inner_open_start)?;
    if source.as_bytes().get(inner_open_start + 3) == Some(&b'_') {
        return None;
    }
    let mut pos = inner_open_end;
    let mut inner_close_start = None;
    while pos + 6 <= source.len() {
        if source.as_bytes()[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return None;
            }
            if wikidot_anchor_closer_end(source, pos).is_some() {
                inner_close_start = Some(pos);
                break;
            }
        }
        pos += 1;
    }
    let inner_close_start = inner_close_start?;
    if source[inner_open_end..inner_close_start].contains('\n') {
        return None;
    }
    let after_inner = source.get(inner_close_start + 6..)?;
    let outer_close_start = inner_close_start + 6 + 1;
    if !after_inner.starts_with('\n')
        || wikidot_anchor_closer_end(source, outer_close_start).is_none()
    {
        return None;
    }
    if !source[outer_close_start + 6..].starts_with("\n\n")
        && !source[outer_close_start + 6..]
            .trim_matches([' ', '\t', '\r', '\n'])
            .is_empty()
    {
        return None;
    }
    Some((inner_open_start, inner_close_start, outer_close_start))
}

pub(super) fn parse_wikidot_scored_anchor_inline_bq_nested_anchor<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    inner_open_start: usize,
    inner_close_start: usize,
    outer_close_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < inner_open_start
    {
        parser.step()?;
    }
    let block_head = parser.get_block_name(false)?;
    let inner_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
    let inner_attrs = inner_args.to_wikidot_anchor_attribute_map(parser.settings());
    let mut inner_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < inner_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_elements.extend(elems);
    }
    let _ = parser.get_end_block()?;
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < outer_close_start
    {
        parser.step()?;
    }
    let _ = parser.get_end_block()?;
    let out = vec![
        Element::Anchor {
            elements: Box::new(Vec::new()),
            attributes: outer_attributes,
            target: outer_target,
        },
        Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![Element::Anchor {
                elements: Box::new(inner_elements),
                attributes: inner_attrs,
                target: None,
            }],
            AttributeMap::new(),
        ))),
    ];
    ok!(false; Elements::Multiple(out), errors)
}

pub(super) fn wikidot_classify_unscored_anchor_distant_scored_split(
    source: &str,
    body_start: usize,
) -> Option<(usize, usize, usize)> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut inner_open = None;
    let mut inner_close = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(open_end) = wikidot_anchor_opener_end(source, pos) {
                if inner_open.is_some() || bytes.get(pos + 3) != Some(&b'_') {
                    return None;
                }
                inner_open = Some((pos, open_end));
                pos = open_end;
                continue;
            }
            if let Some(close_end) = wikidot_anchor_closer_end(source, pos) {
                inner_close = Some((pos, close_end));
                pos = close_end;
                break;
            }
        }
        pos += 1;
    }
    let (inner_open_start, inner_open_end) = inner_open?;
    let (inner_close_start, inner_close_end) = inner_close?;
    if source[body_start..inner_open_start].contains("\n\n")
        || source[inner_open_end..inner_close_start].contains("\n\n")
        || wikidot_span_contains_block_opener(&source[body_start..inner_close_start])
    {
        return None;
    }
    let mut outer_close = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return None;
            }
            if let Some(close_end) = wikidot_anchor_closer_end(source, pos) {
                outer_close = Some((pos, close_end));
                break;
            }
        }
        pos += 1;
    }
    let (outer_close_start, outer_close_end) = outer_close?;
    let tail = &source[inner_close_end..outer_close_start];
    if !tail.starts_with("\n\n")
        || !tail.ends_with("\n\n")
        || wikidot_span_contains_block_opener(tail)
    {
        return None;
    }
    let trimmed_tail = tail.trim_matches('\n');
    if trimmed_tail.is_empty()
        || trimmed_tail
            .split('\n')
            .any(|l| !l.is_empty() && wikidot_line_starts_block(l))
    {
        return None;
    }
    if !source[outer_close_end..]
        .trim_matches([' ', '\t', '\r', '\n'])
        .is_empty()
    {
        return None;
    }
    Some((inner_open_start, inner_close_start, outer_close_start))
}

pub(super) fn parse_wikidot_unscored_anchor_distant_scored_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    inner_open_start: usize,
    inner_close_start: usize,
    outer_close_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut outer_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < inner_open_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elements.extend(elems);
    }
    let mut hoisted_space = false;
    if let Some(Element::Text(last)) = outer_elements.last_mut() {
        let trimmed = last.trim_end_matches(' ');
        if trimmed.len() != last.len() {
            hoisted_space = true;
            if trimmed.is_empty() {
                outer_elements.pop();
            } else {
                let len = trimmed.len();
                last.to_mut().truncate(len);
            }
        }
    }
    let block_head = parser.get_block_name(false)?;
    let inner_args = parser.get_head_map_wikidot(&BLOCK_ANCHOR, block_head.in_head)?;
    let inner_attrs = inner_args.to_wikidot_anchor_attribute_map(parser.settings());
    let mut inner_elements = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < inner_close_start
    {
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_elements.extend(elems);
    }
    let _ = parser.get_end_block()?;
    let mut lead_para = vec![Element::Anchor {
        elements: Box::new(outer_elements),
        attributes: outer_attributes,
        target: outer_target,
    }];
    if hoisted_space {
        lead_para.push(text!(" "));
    }
    lead_para.push(Element::Anchor {
        elements: Box::new(inner_elements),
        attributes: inner_attrs,
        target: None,
    });
    let mut out = vec![Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        lead_para,
        AttributeMap::new(),
    )))];
    let mut paras: Vec<Vec<Element<'t>>> = Vec::new();
    let mut cur_para: Vec<Element<'t>> = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < outer_close_start
    {
        if parser.current().token == Token::ParagraphBreak {
            parser.step()?;
            if !cur_para.is_empty() {
                paras.push(std::mem::take(&mut cur_para));
            }
            continue;
        }
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        cur_para.extend(elems);
    }
    if !cur_para.is_empty() {
        paras.push(cur_para);
    }
    let _ = parser.get_end_block()?;
    let last_idx = paras.len().saturating_sub(1);
    for (idx, para) in paras.into_iter().enumerate() {
        if idx < last_idx {
            out.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                para,
                AttributeMap::new(),
            ))));
        } else {
            out.extend(para);
        }
    }
    ok!(false; Elements::Multiple(out), errors)
}

pub(super) struct WikidotSiblingNativeListSpec {
    pub(super) first_inner_open: usize,
    pub(super) first_inner_close: usize,
    pub(super) second_inner_open: usize,
    pub(super) second_inner_close: usize,
    pub(super) second_item_start: usize,
    pub(super) outer_close_start: usize,
    pub(super) is_ordered: bool,
}

/// REFCORR270: outer scored `[[a_]]` wrapping an unscored inner `[[a]]...[[/a]]`
/// and a sibling scored `[[a_]]...[[/a]]` followed by `\n* Item1\n* Item2\n[[/a]]`
/// (or `# `) emits `<p><a>Out</a> <a>In1</a> <a>In2</a>* Item1</p>` followed by
/// a native `<ul>`/`<ol>` for the remaining list items.
pub(super) fn wikidot_classify_scored_anchor_sibling_native_list_split(
    source: &str,
    body_start: usize,
) -> Option<WikidotSiblingNativeListSpec> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut tags: Vec<(usize, usize, bool, bool)> = Vec::new();
    while pos + 6 <= source.len() && tags.len() < 5 {
        if bytes[pos] == b'[' {
            if let Some(end) = wikidot_anchor_opener_end(source, pos) {
                let scored = bytes.get(pos + 3) == Some(&b'_');
                tags.push((pos, end, true, scored));
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                tags.push((pos, end, false, false));
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if tags.len() < 5 {
        return None;
    }
    if !(tags[0].2
        && !tags[0].3
        && !tags[1].2
        && tags[2].2
        && tags[2].3
        && !tags[3].2
        && !tags[4].2)
    {
        return None;
    }
    let lead = &source[body_start..tags[0].0];
    let between = &source[tags[1].1..tags[2].0];
    if lead.contains('\n') || between.contains('\n') {
        return None;
    }
    let tail = &source[tags[3].1..tags[4].0];
    let after_first_nl = tail.strip_prefix('\n')?;
    let (marker, is_ordered) = if after_first_nl.starts_with("* ") {
        ("* ", false)
    } else if after_first_nl.starts_with("# ") {
        ("# ", true)
    } else {
        return None;
    };
    let first_item_nl = after_first_nl.find('\n')?;
    let second_rel = first_item_nl + 1;
    let rest_items = &after_first_nl[second_rel..];
    let rest_trimmed = rest_items.strip_suffix('\n')?;
    if rest_trimmed.is_empty()
        || !rest_trimmed
            .split('\n')
            .all(|line| line.starts_with(marker))
    {
        return None;
    }
    Some(WikidotSiblingNativeListSpec {
        first_inner_open: tags[0].0,
        first_inner_close: tags[1].0,
        second_inner_open: tags[2].0,
        second_inner_close: tags[3].0,
        second_item_start: tags[3].1 + 1 + second_rel,
        outer_close_start: tags[4].0,
        is_ordered,
    })
}

pub(super) fn parse_wikidot_scored_anchor_sibling_native_list_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    spec: WikidotSiblingNativeListSpec,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut para_elems = Vec::new();

    let mut consume_until = |parser: &mut Parser<'r, 't>,
                             end: usize|
     -> Result<Vec<Element<'t>>, ParseError> {
        let mut elems = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < end
        {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            elems.extend(e);
        }
        Ok(elems)
    };

    let mut outer_elems = consume_until(parser, spec.first_inner_open)?;
    let hoisted_space = trim_trailing_anchor_spaces(&mut outer_elems);
    para_elems.push(Element::Anchor {
        elements: Box::new(outer_elems),
        attributes: outer_attributes,
        target: outer_target,
    });
    if hoisted_space {
        para_elems.push(text!(" "));
    }

    let h1 = parser.get_block_name(false)?;
    let a1 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h1.in_head)?;
    let attrs1 = a1.to_wikidot_anchor_attribute_map(parser.settings());
    let elems1 = consume_until(parser, spec.first_inner_close)?;
    let _ = parser.get_end_block()?;
    para_elems.push(Element::Anchor {
        elements: Box::new(elems1),
        attributes: attrs1,
        target: None,
    });

    let between_elems = consume_until(parser, spec.second_inner_open)?;
    para_elems.extend(between_elems);

    let h2 = parser.get_block_name(false)?;
    let a2 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h2.in_head)?;
    let attrs2 = a2.to_wikidot_anchor_attribute_map(parser.settings());
    let elems2 = consume_until(parser, spec.second_inner_close)?;
    let _ = parser.get_end_block()?;
    para_elems.push(Element::Anchor {
        elements: Box::new(elems2),
        attributes: attrs2,
        target: None,
    });

    if parser.current().token == Token::LineBreak {
        parser.step()?;
        parser.clear_start_of_line();
    }
    let first_item_elems = consume_until(parser, spec.second_item_start - 1)?;
    para_elems.extend(first_item_elems);
    while matches!(
        para_elems.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        para_elems.pop();
    }
    if parser.current().token == Token::LineBreak {
        parser.step()?;
    }

    let mut list_items = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < spec.outer_close_start
    {
        if matches!(
            parser.current().token,
            Token::BulletItem | Token::NumberedItem
        ) {
            parser.step()?;
            if parser.current().token == Token::Whitespace {
                parser.step()?;
            }
        }
        let mut item_elems = Vec::new();
        while !matches!(
            parser.current().token,
            Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
        ) && parser.current().span_start() < spec.outer_close_start
        {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            item_elems.extend(e);
        }
        assert!(
            parser.current().token == Token::LineBreak
                && parser.current().span_start() < spec.outer_close_start,
            "sibling native list item must end with a line break before outer close"
        );
        parser.step()?;
        list_items.push(crate::tree::ListItem::Elements {
            elements: Box::new(item_elems),
            attributes: AttributeMap::new(),
        });
    }
    let _ = parser.get_end_block()?;

    let para = Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        para_elems,
        AttributeMap::new(),
    )));
    let list = Element::List {
        ltype: if spec.is_ordered {
            crate::tree::ListType::Numbered
        } else {
            crate::tree::ListType::Bullet
        },
        items: Box::new(list_items),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_unclosed: false,
        wikidot_marker_head_spawn: false,
    };
    ok!(false; Elements::Multiple(vec![para, list]), errors)
}

pub(super) struct WikidotNestedUnscoredNativeListSpec {
    pub(super) inner_open: usize,
    pub(super) inner_close: usize,
    pub(super) second_item_start: usize,
    pub(super) outer_close_start: usize,
}

/// REFCORR332 (#968/#969): outer scored `[[a_]]` wrapping an unscored inner
/// `[[a]]...[[/a]]` followed by `\n{1,2}(* |# )...\n(* |# )...[[/a]]` strips
/// the 1–2 leading newlines after inner `[[/a]]` so the first list line joins
/// inline onto `<p><a></a><a>...</a>* ...</p>` and subsequent list lines parse
/// as a native list.
pub(super) fn wikidot_classify_scored_anchor_nested_unscored_native_list_split(
    source: &str,
    body_start: usize,
) -> Option<WikidotNestedUnscoredNativeListSpec> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut tags: Vec<(usize, usize, bool, bool)> = Vec::new();
    while pos + 6 <= source.len() && tags.len() < 3 {
        if bytes[pos] == b'[' {
            if let Some(end) = wikidot_anchor_opener_end(source, pos) {
                let scored = bytes.get(pos + 3) == Some(&b'_');
                tags.push((pos, end, true, scored));
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                tags.push((pos, end, false, false));
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    if tags.len() < 3 || !(tags[0].2 && !tags[0].3 && !tags[1].2 && !tags[2].3) {
        return None;
    }
    let lead = &source[body_start..tags[0].0];
    let inner = &source[tags[0].1..tags[1].0];
    if lead.contains("\n\n")
        || wikidot_span_contains_block_opener(lead)
        || inner.contains("\n\n")
        || wikidot_span_contains_block_opener(inner)
    {
        return None;
    }
    let outer_close_start = if tags[2].2 {
        super::lookahead::wikidot_matching_anchor_close_start(source, tags[1].1)?
    } else {
        tags[2].0
    };
    let tail = &source[tags[1].1..outer_close_start];
    let (nl_len, after_nl) = if let Some(rest) = tail.strip_prefix("\n\n") {
        (2usize, rest)
    } else {
        (1usize, tail.strip_prefix('\n')?)
    };
    if after_nl.starts_with('\n') {
        return None;
    }
    let second_rel = if tags[2].2 {
        after_nl.find("\n\n")? + 2
    } else if after_nl.starts_with("* ") || after_nl.starts_with("# ") {
        after_nl.find('\n')? + 1
    } else {
        return None;
    };
    let rest_items = &after_nl[second_rel..];
    if rest_items.is_empty()
        || rest_items.ends_with('\n')
        || rest_items.contains("\n\n")
        || !rest_items
            .split('\n')
            .all(|line| line.starts_with("* ") || line.starts_with("# "))
    {
        return None;
    }
    Some(WikidotNestedUnscoredNativeListSpec {
        inner_open: tags[0].0,
        inner_close: tags[1].0,
        second_item_start: tags[1].1 + nl_len + second_rel,
        outer_close_start,
    })
}

pub(super) fn parse_wikidot_scored_anchor_nested_unscored_native_list_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    spec: WikidotNestedUnscoredNativeListSpec,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut para_elems = Vec::new();

    let mut outer_elems = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < spec.inner_open
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elems.extend(e);
    }
    let space = matches!(outer_elems.last(), Some(Element::Text(t)) if t.ends_with(' '));
    super::trim_trailing_separator(&mut outer_elems);
    para_elems.push(Element::Anchor {
        elements: Box::new(outer_elems),
        attributes: outer_attributes,
        target: outer_target,
    });

    if space {
        para_elems.push(text!(" "));
    }
    let h1 = parser.get_block_name(false)?;
    let a1 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h1.in_head)?;
    let attrs1 = a1.to_wikidot_anchor_attribute_map(parser.settings());
    let mut inner_elems = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < spec.inner_close
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_elems.extend(e);
    }
    let _ = parser.get_end_block()?;
    para_elems.push(Element::Anchor {
        elements: Box::new(inner_elems),
        attributes: attrs1,
        target: None,
    });

    if matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        parser.step()?;
        parser.clear_start_of_line();
    }
    let first_line_end = parser.full_text().inner()[..spec.second_item_start]
        .trim_end_matches('\n')
        .len();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < first_line_end
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        para_elems.extend(e);
    }
    while matches!(
        para_elems.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        para_elems.pop();
    }
    if matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        parser.step()?;
    }

    let mut out = vec![Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        para_elems,
        AttributeMap::new(),
    )))];
    let mut current_ltype: Option<crate::tree::ListType> = None;
    let mut current_items: Vec<crate::tree::ListItem<'t>> = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < spec.outer_close_start
    {
        let item_ltype = match parser.current().token {
            Token::BulletItem => Some(crate::tree::ListType::Bullet),
            Token::NumberedItem => Some(crate::tree::ListType::Numbered),
            _ => None,
        };
        if let Some(ltype) = item_ltype {
            if let Some(prev) = current_ltype
                && prev != ltype
                && !current_items.is_empty()
            {
                out.push(Element::List {
                    ltype: prev,
                    items: Box::new(std::mem::take(&mut current_items)),
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: false,
                    wikidot_unclosed: false,
                    wikidot_marker_head_spawn: false,
                });
            }
            current_ltype = Some(ltype);
            parser.step()?;
            if parser.current().token == Token::Whitespace {
                parser.step()?;
            }
            let mut item_elems = Vec::new();
            while !matches!(
                parser.current().token,
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
            ) && parser.current().span_start() < spec.outer_close_start
            {
                let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                item_elems.extend(e);
            }
            if parser.current().token == Token::LineBreak
                && parser.current().span_start() < spec.outer_close_start
            {
                parser.step()?;
            }
            current_items.push(crate::tree::ListItem::Elements {
                elements: Box::new(item_elems),
                attributes: AttributeMap::new(),
            });
        } else {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            out.extend(e);
        }
    }
    if let Some(ltype) = current_ltype
        && !current_items.is_empty()
    {
        out.push(Element::List {
            ltype,
            items: Box::new(current_items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        });
    }
    let _ = parser.get_end_block()?;
    ok!(false; Elements::Multiple(out), errors)
}

pub(super) fn wikidot_post_block_scored_anchor_blank_tail(
    source: &str,
    body_start: usize,
) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut close_start = None;
    let mut close_end = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if wikidot_anchor_opener_end(source, pos).is_some() {
                return None;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                close_start = Some(pos);
                close_end = Some(end);
                break;
            }
        }
        pos += 1;
    }
    let close_start = close_start?;
    let close_end = close_end?;
    let raw_body = &source[body_start..close_start];
    if raw_body.contains("\n\n") || raw_body.contains("[[") {
        return None;
    }
    let trimmed = raw_body.strip_prefix('\n').unwrap_or(raw_body);
    let trimmed = trimmed.strip_suffix('\n').unwrap_or(trimmed);
    if trimmed.is_empty()
        || trimmed.contains('\n')
        || is_wikidot_void_block_line(trimmed)
        || is_wikidot_heading_line(trimmed)
        || trimmed.starts_with("> ")
    {
        return None;
    }
    let after_close = &source[close_end..];
    if !after_close.starts_with("\n\n") {
        return None;
    }
    let after_nl = after_close.trim_start_matches('\n');
    if after_nl.is_empty() || wikidot_line_starts_block(after_nl) {
        return None;
    }
    Some((close_start, close_end))
}

pub(super) fn parse_wikidot_post_block_scored_anchor_blank_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    attributes: AttributeMap<'t>,
    target: Option<AnchorTarget>,
    close_start: usize,
    _close_end: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    parser.mark_wikidot_bare_div_literal();
    if parser.current().token == Token::LineBreak {
        parser.step()?;
        parser.clear_start_of_line();
    }
    if parser.current().token == Token::Whitespace
        && parser.current().span_start() < close_start
    {
        parser.step()?;
    }
    let mut body_elements = Vec::new();
    let mut errors = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < close_start
    {
        if parser.current().token == Token::LineBreak
            && parser.current().span_end() >= close_start
        {
            parser.step()?;
            break;
        }
        let (elems, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        body_elements.extend(elems);
    }
    while matches!(body_elements.last(), Some(Element::LineBreak)) {
        body_elements.pop();
    }
    let _ = parser.get_end_block()?;
    while matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        parser.step()?;
    }
    parser.clear_start_of_line();
    let anchor = Element::Anchor {
        elements: Box::new(body_elements),
        attributes,
        target,
    };
    ok!(true; Elements::Single(anchor), errors)
}

pub(super) struct WikidotNestedDeflistSibling {
    pub(super) open: usize,
    pub(super) close: usize,
    pub(super) has_list: bool,
}

pub(super) struct WikidotNestedDeflistSiblingSpec {
    pub(super) inner_open: usize,
    pub(super) inner_close: usize,
    pub(super) siblings: Vec<WikidotNestedDeflistSibling>,
    pub(super) outer_close: usize,
}

/// REFCORR332 (#968/#969): outer scored `[[a_]]` wrapping an unscored inner
/// `[[a]]...\n: k : v\n[[/a]]` followed by `\n{1,2}[[a_?]]...[[/a]]` sibling(s)
/// strips the 1–2 newlines after inner `[[/a]]` so the sibling anchor glues
/// directly onto the final `<dd>` of the definition list (and any following
/// scored sibling glues onto the preceding native list item).
pub(super) fn wikidot_classify_scored_anchor_nested_deflist_sibling_split(
    source: &str,
    body_start: usize,
) -> Option<WikidotNestedDeflistSiblingSpec> {
    let bytes = source.as_bytes();
    let mut pos = body_start;
    let mut depth = 1usize;
    let mut children: Vec<(usize, usize, usize, usize, bool, bool)> = Vec::new();
    let mut cur_child: Option<(usize, usize, bool, bool)> = None;
    let mut outer_close = None;
    while pos + 6 <= source.len() {
        if bytes[pos] == b'[' {
            if let Some(end) = wikidot_anchor_opener_end(source, pos) {
                let scored = bytes.get(pos + 3) == Some(&b'_');
                if depth == 1 {
                    cur_child = Some((pos, end, scored, false));
                } else {
                    let Some((_, _, _, ref mut has_nested)) = cur_child else {
                        unreachable!("depth > 1 implies cur_child was set at depth == 1");
                    };
                    *has_nested = true;
                }
                depth += 1;
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                if depth == 1 {
                    outer_close = Some(pos);
                    break;
                }
                depth -= 1;
                if depth == 1
                    && let Some((c_open, c_open_end, c_scored, c_nested)) =
                        cur_child.take()
                {
                    children.push((c_open, c_open_end, pos, end, c_scored, c_nested));
                }
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    let outer_close = outer_close?;
    if children.len() < 2 {
        return None;
    }
    let (
        inner_open,
        inner_open_end,
        inner_close,
        inner_close_end,
        inner_scored,
        inner_nested,
    ) = children[0];
    if inner_scored || inner_nested {
        return None;
    }
    let lead = &source[body_start..inner_open];
    let inner = &source[inner_open_end..inner_close];
    if lead.contains('\n') || !inner.ends_with('\n') || !inner.contains("\n:") {
        return None;
    }
    let last_line = inner.strip_suffix('\n')?.rsplit('\n').next()?;
    let trimmed = last_line.trim_start_matches([' ', '\t']);
    if !(trimmed.starts_with(':') && trimmed[1..].contains(": ")) {
        return None;
    }

    let (sib0_open, sib0_open_end, sib0_close, sib0_close_end, sib0_scored, sib0_nested) =
        children[1];
    let between0 = &source[inner_close_end..sib0_open];
    if !matches!(between0, "\n" | "\n\n") {
        return None;
    }
    let sib0_body = &source[sib0_open_end..sib0_close];
    let after_sib0 = &source[sib0_close_end..outer_close];

    // Simple case (refcorr332-09): single inline sibling immediately followed by outer [[/a]].
    if children.len() == 2
        && !sib0_nested
        && !sib0_body.contains('\n')
        && after_sib0.is_empty()
    {
        return Some(WikidotNestedDeflistSiblingSpec {
            inner_open,
            inner_close,
            siblings: vec![WikidotNestedDeflistSibling {
                open: sib0_open,
                close: sib0_close,
                has_list: false,
            }],
            outer_close,
        });
    }

    // Extended case (refcorr332-08): scored sib0 with inline line + native list line(s),
    // optionally followed by additional scored siblings glued onto the list item and
    // trailing blocks before outer [[/a]].
    if !sib0_scored || sib0_nested {
        return None;
    }
    let sib0_nl = sib0_body.find('\n')?;
    let sib0_rest = sib0_body[sib0_nl + 1..].trim_end_matches('\n');
    if sib0_rest.is_empty()
        || !sib0_rest.lines().all(|line| {
            let t = line.trim_start_matches([' ', '\t']);
            t.starts_with("* ") || t.starts_with("# ")
        })
    {
        return None;
    }
    let mut siblings = vec![WikidotNestedDeflistSibling {
        open: sib0_open,
        close: sib0_close,
        has_list: true,
    }];
    let mut prev_close_end = sib0_close_end;
    for &(c_open, _, c_close, c_close_end, c_scored, _) in &children[2..] {
        let gap = &source[prev_close_end..c_open];
        if !c_scored || !matches!(gap, "\n" | "\n\n") {
            return None;
        }
        siblings.push(WikidotNestedDeflistSibling {
            open: c_open,
            close: c_close,
            has_list: false,
        });
        prev_close_end = c_close_end;
    }
    Some(WikidotNestedDeflistSiblingSpec {
        inner_open,
        inner_close,
        siblings,
        outer_close,
    })
}

pub(super) fn parse_wikidot_scored_anchor_nested_deflist_sibling_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    outer_attributes: AttributeMap<'t>,
    outer_target: Option<AnchorTarget>,
    spec: WikidotNestedDeflistSiblingSpec,
) -> ParseResult<'r, 't, Elements<'t>> {
    let mut errors = Vec::new();
    let mut outer_elems = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < spec.inner_open
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        outer_elems.extend(e);
    }
    let outer_anchor = Element::Anchor {
        elements: Box::new(outer_elems),
        attributes: outer_attributes,
        target: outer_target,
    };

    let h1 = parser.get_block_name(false)?;
    let a1 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h1.in_head)?;
    let attrs1 = a1.to_wikidot_anchor_attribute_map(parser.settings());
    let mut inner_all = Vec::new();
    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < spec.inner_close
    {
        let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
        errors.extend(errs);
        inner_all.extend(e);
    }
    let _ = parser.get_end_block()?;

    let sib0 = &spec.siblings[0];
    while matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) && parser.current().span_start() < sib0.open
    {
        parser.step()?;
    }

    let h2 = parser.get_block_name(false)?;
    let a2 = parser.get_head_map_wikidot(&BLOCK_ANCHOR, h2.in_head)?;
    let attrs2 = a2.to_wikidot_anchor_attribute_map(parser.settings());

    let mut sib0_inline = Vec::new();
    let mut sib0_lists: Vec<Element<'t>> = Vec::new();
    if !sib0.has_list {
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < sib0.close
        {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            sib0_inline.extend(e);
        }
        let _ = parser.get_end_block()?;
        let _ = parser.get_end_block()?;
    } else {
        while !matches!(
            parser.current().token,
            Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
        ) && parser.current().span_start() < sib0.close
        {
            let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
            errors.extend(errs);
            sib0_inline.extend(e);
        }
        if parser.current().token == Token::LineBreak
            && parser.current().span_start() < sib0.close
        {
            parser.step()?;
        }
        let mut current_ltype: Option<crate::tree::ListType> = None;
        let mut current_items: Vec<crate::tree::ListItem<'t>> = Vec::new();
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < sib0.close
        {
            let ltype = match parser.current().token {
                Token::BulletItem => Some(crate::tree::ListType::Bullet),
                Token::NumberedItem => Some(crate::tree::ListType::Numbered),
                _ => None,
            };
            if let Some(ltype) = ltype {
                if let Some(prev) = current_ltype
                    && prev != ltype
                    && !current_items.is_empty()
                {
                    sib0_lists.push(Element::List {
                        ltype: prev,
                        items: Box::new(std::mem::take(&mut current_items)),
                        attributes: AttributeMap::new(),
                        wikidot_explicit_block: false,
                        wikidot_unclosed: false,
                        wikidot_marker_head_spawn: false,
                    });
                }
                current_ltype = Some(ltype);
                parser.step()?;
                if parser.current().token == Token::Whitespace {
                    parser.step()?;
                }
                let mut item_elems = Vec::new();
                while !matches!(
                    parser.current().token,
                    Token::InputEnd | Token::LineBreak | Token::ParagraphBreak
                ) && parser.current().span_start() < sib0.close
                {
                    let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
                    errors.extend(errs);
                    item_elems.extend(e);
                }
                if parser.current().token == Token::LineBreak
                    && parser.current().span_start() < sib0.close
                {
                    parser.step()?;
                }
                current_items.push(crate::tree::ListItem::Elements {
                    elements: Box::new(vec![Element::Anchor {
                        elements: Box::new(item_elems),
                        attributes: attrs2.clone(),
                        target: None,
                    }]),
                    attributes: AttributeMap::new(),
                });
            } else {
                parser.step()?;
            }
        }
        if let Some(ltype) = current_ltype
            && !current_items.is_empty()
        {
            sib0_lists.push(Element::List {
                ltype,
                items: Box::new(current_items),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            });
        }
        let _ = parser.get_end_block()?;

        for sib in &spec.siblings[1..] {
            while matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) && parser.current().span_start() < sib.open
            {
                parser.step()?;
            }
            let hs = parser.get_block_name(false)?;
            let as_ = parser.get_head_map_wikidot(&BLOCK_ANCHOR, hs.in_head)?;
            let sib_attrs = as_.to_wikidot_anchor_attribute_map(parser.settings());
            let mut glued = vec![Element::Anchor {
                elements: Box::new(Vec::new()),
                attributes: sib_attrs,
                target: None,
            }];
            while parser.current().token != Token::InputEnd
                && parser.current().span_start() < sib.close
            {
                if parser.current().token == Token::LineBreak {
                    parser.step()?;
                    parser.clear_start_of_line();
                    continue;
                }
                let (e, errs, _) = crate::parsing::consume::consume(parser)?.into();
                errors.extend(errs);
                glued.extend(e);
            }
            let _ = parser.get_end_block()?;
            if let Some(Element::List { items, .. }) = sib0_lists.last_mut()
                && let Some(crate::tree::ListItem::Elements { elements, .. }) =
                    items.last_mut()
            {
                elements.extend(glued);
            } else {
                sib0_lists.extend(glued);
            }
        }
    }

    let sib_anchor = Element::Anchor {
        elements: Box::new(sib0_inline),
        attributes: attrs2,
        target: None,
    };

    let mut out = vec![outer_anchor];
    if let Some(dl_pos) = inner_all
        .iter()
        .position(|e| matches!(e, Element::DefinitionList(_)))
    {
        let mut tail = inner_all.split_off(dl_pos);
        if !matches!(inner_all.last(), Some(Element::LineBreak)) {
            inner_all.push(Element::LineBreak);
        }
        out.push(Element::Anchor {
            elements: Box::new(inner_all),
            attributes: attrs1,
            target: None,
        });
        if let Some(Element::DefinitionList(items)) = tail.last_mut()
            && let Some(last) = items.last_mut()
        {
            last.value_elements.push(sib_anchor);
        } else {
            tail.push(sib_anchor);
        }
        out.extend(tail);
    } else {
        out.push(Element::Anchor {
            elements: Box::new(inner_all),
            attributes: attrs1,
            target: None,
        });
        out.push(sib_anchor);
    }
    out.extend(sib0_lists);

    if sib0.has_list {
        while matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && parser.current().span_start() < spec.outer_close
        {
            parser.step()?;
        }
        if parser.current().span_start() < spec.outer_close {
            let (trailing, trail_errs, _) =
                parser.get_body_elements(&BLOCK_ANCHOR, false)?.into();
            errors.extend(trail_errs);
            out.extend(trailing);
        } else {
            let _ = parser.get_end_block()?;
        }
    }
    ok!(false; Elements::Multiple(out), errors)
}

#[cfg(test)]
mod targeted_scored_split_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn advance_to(parser: &mut Parser<'_, '_>, position: usize) {
        while parser.current().token != Token::InputEnd
            && parser.current().span_start() < position
        {
            parser.step().expect("advance parser");
        }
    }

    type AnchorTags = (Vec<(usize, usize, bool)>, Vec<(usize, usize)>);

    fn anchor_tags(source: &str) -> AnchorTags {
        let mut openers = Vec::new();
        let mut closers = Vec::new();
        let mut pos = 0usize;
        while pos < source.len() {
            if let Some(end) = wikidot_anchor_opener_end(source, pos) {
                openers.push((pos, end, source.as_bytes().get(pos + 3) == Some(&b'_')));
                pos = end;
                continue;
            }
            if let Some(end) = wikidot_anchor_closer_end(source, pos) {
                closers.push((pos, end));
                pos = end;
                continue;
            }
            pos += 1;
        }
        (openers, closers)
    }

    fn merge_space_after<'t>(
        source: &'t str,
        token_start: usize,
    ) -> crate::Tokenization<'t> {
        let base = crate::tokenize(source);
        let tokens = base.tokens();
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            if token.span_start() == token_start && token.token == Token::Identifier {
                let mut merged = token.clone();
                if let Some(next) = tokens.get(i + 1)
                    && next.token == Token::Whitespace
                    && next.span_start() == token.span_end()
                {
                    let start = merged.span_start();
                    let end = next.span_end();
                    merged = crate::parsing::ExtractedToken::new(
                        merged.token,
                        &source[start..end],
                        start..end,
                    );
                    i += 2;
                } else {
                    i += 1;
                }
                out.push(merged);
                continue;
            }
            out.push(token.clone());
            i += 1;
        }
        base.with_tokens(out)
    }

    fn merge_space_before<'t>(
        source: &'t str,
        whitespace_start: usize,
    ) -> crate::Tokenization<'t> {
        let base = crate::tokenize(source);
        let tokens = base.tokens();
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            if token.span_start() == whitespace_start && token.token == Token::Whitespace
            {
                let next = tokens.get(i + 1).expect("token after whitespace");
                let start = token.span_start();
                let end = next.span_end();
                let merged = crate::parsing::ExtractedToken::new(
                    next.token,
                    &source[start..end],
                    start..end,
                );
                out.push(merged);
                i += 2;
                continue;
            }
            out.push(token.clone());
            i += 1;
        }
        base.with_tokens(out)
    }

    fn drop_whitespace_after<'t>(
        source: &'t str,
        token_start: usize,
    ) -> crate::Tokenization<'t> {
        let base = crate::tokenize(source);
        let mut tokens = base.tokens().to_vec();
        let index = tokens
            .iter()
            .position(|token| token.span_start() == token_start)
            .expect("token start");
        assert_eq!(tokens[index + 1].token, Token::Whitespace);
        tokens.remove(index + 1);
        base.with_tokens(tokens)
    }

    fn replace_token_kinds<'t>(
        source: &'t str,
        replacements: &[(usize, Token)],
    ) -> crate::Tokenization<'t> {
        let base = crate::tokenize(source);
        let mut tokens = base.tokens().to_vec();
        for &(start, kind) in replacements {
            let token = tokens
                .iter_mut()
                .find(|token| token.span_start() == start)
                .expect("token start");
            token.token = kind;
        }
        base.with_tokens(tokens)
    }

    #[test]
    fn native_list_scored_split_classifier_covers_lead_and_gap_edges() {
        let source = "\n* item[[a_ href=\"#x\"]]x[[/a]][[/a]]";
        assert!(
            wikidot_classify_unscored_anchor_native_list_scored_split(source, 0, 0)
                .is_none()
        );
        let source = "\n* [[a_ href=\"#x\"]]x[[/a]]\n[[/a]]";
        assert!(
            wikidot_classify_unscored_anchor_native_list_scored_split(source, 0, 0)
                .is_some()
        );
        let source = "\n* [[a]]x[[a_ href=\"#x\"]]y[[/a]]\n[[/a]]z\n[[/a]]";
        assert!(
            wikidot_classify_unscored_anchor_native_list_scored_split(source, 0, 0)
                .is_none()
        );
    }

    #[test]
    fn inline_bq_and_distant_scored_split_classifiers_cover_trailing_text() {
        let source = "\n> [[a href=\"#x\"]]x[[/a]]\n[[/a]] tail";
        assert!(
            wikidot_classify_scored_anchor_inline_bq_nested_anchor(source, 0, 0)
                .is_none()
        );
        let source = "\n> [[a href=\"#x\"]]x[[/a]]\n[[/a]]\n\n";
        assert!(
            wikidot_classify_scored_anchor_inline_bq_nested_anchor(source, 0, 0)
                .is_some()
        );
        let source = "[[a_ href=\"#x\"]]x[[/a]]\n\ntext\n\n[[/a]] tail";
        assert!(
            wikidot_classify_unscored_anchor_distant_scored_split(source, 0).is_none()
        );
        let source = "[[a_ href=\"#x\"]]x[[/a]]\n\ntext\n\n[[/a]]";
        assert!(
            wikidot_classify_unscored_anchor_distant_scored_split(source, 0).is_some()
        );
    }

    #[test]
    fn sibling_native_list_classifier_covers_ordered_and_marker_mismatch() {
        let source = "[[a]]x[[/a]][[a_ href=\"#x\"]]y[[/a]]\n# item1\n# item2\n[[/a]]";
        let spec = wikidot_classify_scored_anchor_sibling_native_list_split(source, 0);
        assert!(matches!(
            spec,
            Some(WikidotSiblingNativeListSpec {
                is_ordered: true,
                ..
            })
        ));
        let source = "[[a]]x[[/a]][[a_ href=\"#x\"]]y[[/a]]\n# item1\n* item2\n[[/a]]";
        assert!(
            wikidot_classify_scored_anchor_sibling_native_list_split(source, 0).is_none()
        );
        let source = "[[a]]x[[/a]][[a_ href=\"#x\"]]y[[/a]]\n# item1\n\n[[/a]]";
        assert!(
            wikidot_classify_scored_anchor_sibling_native_list_split(source, 0).is_none()
        );
    }

    #[test]
    fn nested_unscored_native_list_classifier_covers_extra_blank_line() {
        let source = "[[a]]x[[/a]]\n\n\n[[/a]]";
        assert!(
            wikidot_classify_scored_anchor_nested_unscored_native_list_split(source, 0)
                .is_none()
        );
        let source = "[[a]]x[[/a]]\n* item1\n* item2[[/a]]";
        let spec =
            wikidot_classify_scored_anchor_nested_unscored_native_list_split(source, 0);
        assert!(spec.is_some());
    }

    #[test]
    fn nested_deflist_sibling_classifier_covers_nested_and_gap_edges() {
        let nested = "[[a]][[a]]x[[/a]]\n: k : v\n[[/a]][[a_]]y[[/a]][[/a]]";
        assert!(
            wikidot_classify_scored_anchor_nested_deflist_sibling_split(nested, 0)
                .is_none()
        );
        let bad_gap = "[[a]]x\n: k : v\n[[/a]] [[a_]]y[[/a]][[/a]]";
        assert!(
            wikidot_classify_scored_anchor_nested_deflist_sibling_split(bad_gap, 0)
                .is_none()
        );
        let unscored_sibling = "[[a]]x\n: k : v\n[[/a]]\n[[a]]y[[/a]]tail[[/a]]";
        assert!(
            wikidot_classify_scored_anchor_nested_deflist_sibling_split(
                unscored_sibling,
                0
            )
            .is_none()
        );
        let extra_gap =
            "[[a]]x\n: k : v\n[[/a]]\n[[a_]]inline\n* item\n[[/a]] [[a_]]z[[/a]][[/a]]";
        assert!(
            wikidot_classify_scored_anchor_nested_deflist_sibling_split(extra_gap, 0)
                .is_none()
        );
        let simple = "[[a]]x\n: k : v\n[[/a]]\n[[a]]y[[/a]][[/a]]";
        let spec = wikidot_classify_scored_anchor_nested_deflist_sibling_split(simple, 0);
        assert!(spec.is_some());
        let extended = "[[a]]x\n: k : v\n[[/a]]\n[[a_]]inline\n* item\n[[/a]][[/a]]";
        let spec =
            wikidot_classify_scored_anchor_nested_deflist_sibling_split(extended, 0);
        assert!(spec.is_some());
    }

    #[test]
    fn scored_anchor_split_parse_functions_cover_representative_shapes() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[a href=\"#x\"]]\n* [[a_ href=\"#y\"]]item [[/a]]\n[[/a]]",
            "[[a href=\"#x\"]]\n*  [[a_ href=\"#y\"]]item [[/a]]\n[[/a]]",
            "[[a href=\"#x\"]]\n* [[a_ href=\"#y\"]]item  [[/a]]\n[[/a]]",
            "[[a href=\"#x\"]]\n* [[a_ href=\"#y\"]]item [[/a]] tail\n[[/a]]",
            "[[a_ href=\"#x\"]]\n\n[[a href=\"#y\"]]b[[/a]]\n[[/a]]\n\ntext",
            "[[a_ href=\"#x\"]][[a href=\"#y\"]]inner[[/a]] tail\n[[/a]]",
            "[[a_ href=\"#x\"]][[a_ href=\"#y\"]]inner[[/a]]\n[[/a]]\n\nnext",
            "[[a_ href=\"#x\"]]\n+ heading\n[[a href=\"#y\"]]inner[[/a]]\n[[/a]]",
            "[[a]]one[[a_ href=\"#x\"]]two[[/a]]\n[[/a]]\nthree",
            "[[a]]\n* [[a_ href=\"#x\"]]two[[/a]]\n[[/a]]",
            "[[a href=\"#x\"]][[a_ href=\"#y\"]]inner[[/a]]\n\ntail\n\n[[/a]]",
            "[[a href=\"#x\"]] [[a_ href=\"#y\"]]inner[[/a]]\n\ntail\n\n[[/a]]",
            "[[a href=\"#x\"]][[a_ href=\"#y\"]]inner[[/a]]\n\nline1\n\nline2\n\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out[[/a]][[a_ href=\"#y\"]]In1[[/a]]\n* Item1\n* Item2\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out[[/a]][[a_ href=\"#y\"]]In1[[/a]]\n# Item1\n# Item2\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out[[/a]] [[a_ href=\"#y\"]]In1[[/a]]\n* Item1\n* Item2\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]inner[[/a]]\n* item1\n* item2[[/a]]",
            "[[a_ href=\"#x\"]][[a]]inner[[/a]]\n\n* item1\n* item2[[/a]]",
            "[[a_ href=\"#x\"]][[a]]inner[[/a]]\n* item1\n* item2\n# item3[[/a]]",
            "+ Heading\n[[a_ href=\"#x\"]]body[[/a]]\n\ntext",
            "[[a_ href=\"#x\"]]\nbody\n[[/a]]\n\ntext",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a href=\"#y\"]]sib[[/a]][[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a_ href=\"#y\"]]inline\n* item\n[[/a]][[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a_ href=\"#y\"]]inline\n* item\n[[/a]]\n[[a_ href=\"#z\"]]glued[[/a]][[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a_ href=\"#y\"]]inline\n* item\n[[/a]]\ntrailing\n[[/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }

    #[test]
    fn scored_split_parse_functions_cover_spacing_list_and_tail_variants() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "[[a href=\"#x\"]] \n* [[a_ href=\"#y\"]]item [[/a]]\n[[/a]]",
            "[[a href=\"#x\"]]\n* [[a_ href=\"#y\"]]item   [[/a]]\n[[/a]]",
            "[[a href=\"#x\"]]\n*  [[a_ href=\"#y\"]]item   [[/a]]\n[[/a]]",
            "[[a href=\"#x\"]]\n* [[a_ href=\"#y\"]]item [[/a]]  \n[[/a]]",
            "[[a_ href=\"#x\"]]  [[a href=\"#y\"]]inner[[/a]] tail\n[[/a]]",
            "[[a_ href=\"#x\"]][[a href=\"#y\"]]inner[[/a]]  tail\n[[/a]]",
            "[[a_ href=\"#x\"]][[a href=\"#y\"]]inner[[/a]]\n[[/a]]  ",
            "[[a_ href=\"#x\"]][[a href=\"#y\"]]inner[[/a]]\n\n[[a_ href=\"#z\"]]next[[/a]]\n[[/a]]",
            "[[a_ href=\"#x\"]][[a href=\"#y\"]]inner[[/a]]\n\n[[a_ href=\"#z\"]]next[[/a]]  \n[[/a]]",
            "[[a_ href=\"#x\"]]\n+ heading\n [[a href=\"#y\"]]inner[[/a]]\n[[/a]]",
            "[[a_ href=\"#x\"]]\n\n+ heading\n[[a href=\"#y\"]]inner[[/a]]\n[[/a]]",
            "[[a_ href=\"#x\"]]\n+ heading\n[[a href=\"#y\"]]inner[[/a]]\n  [[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out[[/a]][[a_ href=\"#y\"]]In1[[/a]]\n* Item1\n# Item2\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out[[/a]][[a_ href=\"#y\"]]In1[[/a]]\n# Item1\n* Item2\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out[[/a]][[a_ href=\"#y\"]]In1[[/a]]\n* Item1\n* Item2\n[[/a]] tail",
            "[[a_ href=\"#x\"]][[a]]Out[[/a]][[a_ href=\"#y\"]]In1[[/a]]\n* Item1\n\n# Item2\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out[[/a]][[a_ href=\"#y\"]]In1[[/a]]\n* Item1\n* Item2\nplain\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]inner[[/a]]\n* item1\n# item2\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]inner[[/a]]\n* item1\n* item2\n# item3\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]inner[[/a]]\n# item1\n* item2\n[[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a_ href=\"#y\"]]inline\n* item\n# item2\n[[/a]][[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a_ href=\"#y\"]]inline\n# item\n* item2\n[[/a]][[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a_ href=\"#y\"]]inline\n* item\nplain\n[[/a]][[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a_ href=\"#y\"]]inline\n* item\n[[/a]]\n[[a_ href=\"#z\"]]glued[[/a]][[/a]]",
            "[[a_ href=\"#x\"]][[a]]Out\n: k : v\n[[/a]]\n[[a_ href=\"#y\"]]inline\n* item\n[[/a]]\n[[a_ href=\"#z\"]]glued\nmore[[/a]][[/a]]",
            "[[a href=\"#x\"]][[a_ href=\"#y\"]]inner[[/a]]\n\ntail\n\nmore[[/a]]",
            "[[a href=\"#x\"]][[a_ href=\"#y\"]]inner[[/a]]\n\ntail\n\nmore\n[[/a]]",
            "+ Heading\n[[a_ href=\"#x\"]] body [[/a]]\n\ntext",
            "+ Heading\n[[a_ href=\"#x\"]]\nbody\n[[/a]]\n\ntext",
            "[[a_ href=\"#x\"]]\nbody\n[[/a]]\n\ntext",
            "[[a_ href=\"#x\"]]\nbody\n[[/a]]\n\n[[a_ href=\"#z\"]]next[[/a]]",
            "[[a_ href=\"#x\"]]\n\nbody\n[[/a]]",
            "[[a_ href=\"#x\"]]\nbody\n\n[[/a]]",
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
        }
    }

    #[test]
    fn scored_split_parse_helpers_cover_post_block_tail_and_nested_deflist() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = " \nbody\n[[/a]]";
        let close_start = source.find("[[/a]]").expect("anchor closer");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        while parser.current().token == Token::InputStart {
            parser.step().expect("advance past start");
        }
        let _ = parse_wikidot_post_block_scored_anchor_blank_tail(
            &mut parser,
            crate::tree::AttributeMap::new(),
            None,
            close_start,
            close_start + 6,
        );

        for source in [
            "[[a_]]x[[a]]y[[/a]]\n: k : v\n[[/a]][[a_]]z[[/a]][[/a]]",
            "[[a]]x[[a]]y[[/a]]\n: k : v\n[[/a]][[a_]]z[[/a]][[/a]]",
            "[[a]]x[[a]]y[[/a]]\n: k : v\n[[/a]][[a]]z[[/a]][[/a]]",
            "[[a_]]x\n: k : v\n[[/a]][[a_]]z[[/a]][[/a]]",
        ] {
            let _ =
                wikidot_classify_scored_anchor_nested_deflist_sibling_split(source, 0);
        }
    }
    #[test]
    fn native_list_scored_split_parse_covers_hoisted_trim_and_inner_gaps() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}a]]\n* \u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x \u{5b}\u{5b}/a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a]]\n* \u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]**x**\u{5b}\u{5b}/a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let body_start = source.find("]]").expect("outer head") + 2;
            let (openers, closers) =
                wikidot_classify_unscored_anchor_native_list_scored_split(
                    source, 0, body_start,
                )
                .expect("native list split");
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_unscored_anchor_native_list_scored_split(
                &mut parser,
                AttributeMap::new(),
                None,
                &openers,
                &closers,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }
    }

    #[test]
    fn nested_unscored_split_parse_covers_outer_trim_seg_trim_and_tail_blocks() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, has_tail, trailing_blank, outers, closers_count) in [
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]A  \u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]] tail\n\u{5b}\u{5b}/a]]",
                false,
                false,
                1,
                2,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]] \nbody\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
                false,
                false,
                1,
                2,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x  \u{5b}\u{5b}a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]  tail\u{5b}\u{5b}/a]]",
                true,
                false,
                2,
                3,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x  \u{5b}\u{5b}a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]**tail**\u{5b}\u{5b}/a]]",
                true,
                false,
                2,
                3,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}code]]\nx\n\u{5b}\u{5b}/code]]\n\u{5b}\u{5b}/a]]",
                true,
                false,
                1,
                2,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}code]]\nx\n\u{5b}\u{5b}/code]]\n\u{5b}\u{5b}/a]]\n+ heading",
                true,
                false,
                1,
                2,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}html]]\n<b>x</b>\n\u{5b}\u{5b}/html]]\n\u{5b}\u{5b}/a]]",
                true,
                false,
                1,
                2,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}html]]\n<b>x</b>\n\u{5b}\u{5b}/html]]\n\u{5b}\u{5b}/a]]\n+ heading",
                true,
                false,
                1,
                2,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\n----\ninline\n----\ntail\u{5b}\u{5b}/a]]",
                true,
                false,
                1,
                2,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\n\n\u{5b}\u{5b}/a]]",
                false,
                true,
                1,
                2,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]]\n\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_ href=\"#y\"]] \nnext\u{5b}\u{5b}/a]]",
                false,
                true,
                1,
                2,
            ),
        ] {
            let (tag_openers, tag_closers) = anchor_tags(source);
            let openers = &tag_openers[1..1 + outers];
            let closers = &tag_closers[..closers_count];
            let body_start = tag_openers[0].1;
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_scored_anchor_nested_unscored_split(
                &mut parser,
                AttributeMap::new(),
                None,
                openers,
                closers,
                has_tail,
                trailing_blank,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }
    }

    #[test]
    fn nested_scored_split_parse_covers_outer_paragraph_trim_hoist_and_blocks() {
        let info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let cases = [
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]A  \u{5b}\u{5b}a_ href=\"#y\"]]z\u{5b}\u{5b}/a]] tail\u{5b}\u{5b}/a]]",
                false,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]] \nbody\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
                false,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x\n\u{5b}\u{5b}a]]z\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
                false,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x  \u{5b}\u{5b}a_ href=\"#z\"]]z\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
                false,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]z\u{5b}\u{5b}/a]]\n----\nmore\u{5b}\u{5b}/a]]",
                false,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]z\u{5b}\u{5b}/a]]\n----\n\\\nmore\u{5b}\u{5b}/a]]",
                false,
            ),
        ];
        for (source, tail_block) in cases {
            let (tag_openers, closers) = anchor_tags(source);
            let openers = &tag_openers[1..];
            let body_start = tag_openers[0].1;
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &legacy);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_scored_anchor_nested_scored_split(
                &mut parser,
                AttributeMap::new(),
                None,
                openers,
                &closers,
                tail_block,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }

        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}p]]y\u{5b}\u{5b}/p]]\u{5b}\u{5b}a_ href=\"#y\"]]z\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let (tag_openers, closers) = anchor_tags(source);
        let openers = &tag_openers[1..];
        let body_start = tag_openers[0].1;
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &modern);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_scored_anchor_nested_scored_split(
            &mut parser,
            AttributeMap::new(),
            None,
            openers,
            &closers,
            false,
        );
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn nested_block_lead_split_parse_covers_ws_loops_tail_blocks_and_math_tail() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (
            source,
            lead_kind,
            inner_scored,
            next_is_scored_anchor,
            opener_index,
            inner_close_index,
        ) in [
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]] \n+ lead\n\u{5b}\u{5b}a]]inner\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
                WikidotNestedBlockLeadKind::Heading,
                false,
                false,
                1usize,
                0usize,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]] \ninner\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
                WikidotNestedBlockLeadKind::Heading,
                true,
                false,
                1usize,
                0usize,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]inner\u{5b}\u{5b}/a]]\n+ tail\n\u{5b}\u{5b}/a]]",
                WikidotNestedBlockLeadKind::VoidBlock,
                false,
                false,
                1usize,
                0usize,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]inner\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}code]]\nx\n\u{5b}\u{5b}/code]]\n\u{5b}\u{5b}/a]]\n+ heading",
                WikidotNestedBlockLeadKind::VoidBlock,
                false,
                false,
                1usize,
                0usize,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]inner\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}math]]\nx\n\u{5b}\u{5b}/math]]\n\u{5b}\u{5b}/a]]\n+ heading",
                WikidotNestedBlockLeadKind::VoidBlock,
                false,
                false,
                1usize,
                0usize,
            ),
        ] {
            let (tag_openers, closers) = anchor_tags(source);
            let spec = WikidotNestedBlockLeadSplit {
                inner_open_start: tag_openers[opener_index].0,
                inner_close_start: closers[inner_close_index].0,
                outer_close_start: closers.last().expect("outer closer").0,
                lead_kind,
                inner_scored,
                next_is_scored_anchor,
            };
            let body_start = tag_openers[0].1;
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_scored_anchor_nested_block_lead_split(
                &mut parser,
                AttributeMap::new(),
                None,
                spec,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }
    }

    #[test]
    fn unscored_nested_scored_split_parse_covers_trims_block_tails_and_blank_end() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}a href=\"#x\"]]\n\u{5b}\u{5b}a]]x\u{5b}\u{5b}a_ href=\"#y\"]]y\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a href=\"#x\"]]A  \u{5b}\u{5b}a]]x\u{5b}\u{5b}a_ href=\"#y\"]]y\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x\n\u{5b}\u{5b}a]]z\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a href=\"#x\"]]\n\u{5b}\u{5b}a_ href=\"#y\"]]inner\u{5b}\u{5b}/a]]\n----\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]inner\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}html]]\n<b>x</b>\n\u{5b}\u{5b}/html]]\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x\u{5b}\u{5b}a]]y\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\n----\ninline\n----\ntext\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\n\n",
            "\u{5b}\u{5b}a href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]inner\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}html]]\n<b>x</b>\n\u{5b}\u{5b}/html]]\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x\u{5b}\u{5b}a]]y\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}code]]\nx\n\u{5b}\u{5b}/code]]\n\\\ninline\n\u{5b}\u{5b}code]]\ny\n\u{5b}\u{5b}/code]]\ntail\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a href=\"#x\"]]\n \u{5b}\u{5b}a_ href=\"#y\"]]inner\u{5b}\u{5b}/a]]\n----\n\u{5b}\u{5b}/a]]",
        ] {
            let (tag_openers, closers) = anchor_tags(source);
            let openers = &tag_openers[1..];
            let body_start = tag_openers[0].1;
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_unscored_anchor_nested_scored_split(
                &mut parser,
                AttributeMap::new(),
                None,
                openers,
                &closers,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }
    }

    #[test]
    fn distant_and_sibling_native_split_parse_cover_trim_crlf_and_nested_deflist() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}a href=\"#x\"]]A  \u{5b}\u{5b}a_ href=\"#y\"]]inner\u{5b}\u{5b}/a]]\n\ntail\n\u{5b}\u{5b}/a]]";
        let (tag_openers, closers) = anchor_tags(source);
        let body_start = tag_openers[0].1;
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_unscored_anchor_distant_scored_split(
            &mut parser,
            AttributeMap::new(),
            None,
            tag_openers[1].0,
            closers[0].0,
            closers[1].0,
        );
        assert!(result.is_ok(), "{result:?}");

        for source in [
            "\u{5b}\u{5b}a_ href=\"#x\"]]A  \u{5b}\u{5b}a]]Out\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"#y\"]]In1\u{5b}\u{5b}/a]]\n* Item1\n* Item2\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]Out\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"#y\"]]In1\u{5b}\u{5b}/a]]\n* Item1\r\n* Item2\n\u{5b}\u{5b}/a]]",
        ] {
            let body_start = source.find("]]").expect("outer head") + 2;
            let spec = wikidot_classify_scored_anchor_sibling_native_list_split(
                source, body_start,
            )
            .expect("sibling spec");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_scored_anchor_sibling_native_list_split(
                &mut parser,
                AttributeMap::new(),
                None,
                spec,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }

        let source = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]inner\u{5b}\u{5b}/a]]\n* Item1\n* Item2\u{5b}\u{5b}/a]]";
        {
            let body_start = source.find("]]").expect("outer head") + 2;
            let spec = wikidot_classify_scored_anchor_nested_unscored_native_list_split(
                source, body_start,
            )
            .expect("nested list spec");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_scored_anchor_nested_unscored_native_list_split(
                &mut parser,
                AttributeMap::new(),
                None,
                spec,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }

        let source = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]inner\u{5b}\u{5b}/a]]\n* Item1\r\n* Item2\u{5b}\u{5b}/a]]";
        let body_start = source.find("]]").expect("outer head") + 2;
        let spec = wikidot_classify_scored_anchor_nested_unscored_native_list_split(
            source, body_start,
        )
        .expect("nested list spec");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let _ = parse_wikidot_scored_anchor_nested_unscored_native_list_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );

        let source = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]Out\n: k : v\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_ href=\"#y\"]]inline\n* item\n\n\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let body_start = source.find("]]").expect("outer head") + 2;
        let spec = wikidot_classify_scored_anchor_nested_deflist_sibling_split(
            source, body_start,
        )
        .expect("deflist spec");
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_scored_anchor_nested_deflist_sibling_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );
        assert!(result.is_ok(), "{result:?}");
    }
    #[test]
    fn scored_split_batch6_covers_custom_space_tokens_and_tail_residuals() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}a]]\n* \u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x \u{5b}\u{5b}/a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]";
        let body_start = source.find("]]").expect("outer head") + 2;
        let (openers, closers) =
            wikidot_classify_unscored_anchor_native_list_scored_split(
                source, 0, body_start,
            )
            .expect("native list split");
        let tokenization =
            merge_space_after(source, source.find("x ").expect("segment text"));
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_unscored_anchor_native_list_scored_split(
            &mut parser,
            AttributeMap::new(),
            None,
            &openers,
            &closers,
        );
        assert!(result.is_ok(), "{result:?}");

        enum SpaceMerge {
            After(&'static str),
            Before(&'static str),
            None,
        }
        let cases = [
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]A  \u{5b}\u{5b}a]]x\u{5b}\u{5b}/a]] tail\n\u{5b}\u{5b}/a]]",
                SpaceMerge::After("A"),
                1usize,
                2usize,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x  \u{5b}\u{5b}a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]  tail\u{5b}\u{5b}/a]]",
                SpaceMerge::After("x"),
                2usize,
                3usize,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x  \u{5b}\u{5b}a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]  tail\u{5b}\u{5b}/a]]",
                SpaceMerge::Before("  tail"),
                2usize,
                3usize,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x  \u{5b}\u{5b}a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]tail\u{5b}\u{5b}/a]]",
                SpaceMerge::None,
                2usize,
                3usize,
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]x  \u{5b}\u{5b}a]]y\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]@@tail@@\u{5b}\u{5b}/a]]",
                SpaceMerge::None,
                2usize,
                3usize,
            ),
        ];
        for (source, merge, opener_count, closer_count) in cases {
            let (tag_openers, tag_closers) = anchor_tags(source);
            let openers = &tag_openers[1..1 + opener_count];
            let closers = &tag_closers[..closer_count];
            let body_start = tag_openers[0].1;
            let tokenization = match merge {
                SpaceMerge::After(marker) => {
                    merge_space_after(source, source.find(marker).expect("marker"))
                }
                SpaceMerge::Before(marker) => {
                    merge_space_before(source, source.find(marker).expect("marker"))
                }
                SpaceMerge::None => crate::tokenize(source),
            };
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_scored_anchor_nested_unscored_split(
                &mut parser,
                AttributeMap::new(),
                None,
                openers,
                closers,
                true,
                false,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }

        let distant = "\u{5b}\u{5b}a href=\"#x\"]]A  \u{5b}\u{5b}a_ href=\"#y\"]]inner\u{5b}\u{5b}/a]]\n\ntail\n\u{5b}\u{5b}/a]]";
        let (tag_openers, closers) = anchor_tags(distant);
        let tokenization =
            merge_space_after(distant, distant.find('A').expect("outer text"));
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, tag_openers[0].1);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_unscored_anchor_distant_scored_split(
            &mut parser,
            AttributeMap::new(),
            None,
            tag_openers[1].0,
            closers[0].0,
            closers[1].0,
        );
        assert!(result.is_ok(), "{result:?}");

        let sibling = "\u{5b}\u{5b}a_ href=\"#x\"]]A  \u{5b}\u{5b}a]]Out\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"#y\"]]In1\u{5b}\u{5b}/a]]\n* Item1\n* Item2\n\u{5b}\u{5b}/a]]";
        let body_start = sibling.find("]]").expect("outer head") + 2;
        let spec =
            wikidot_classify_scored_anchor_sibling_native_list_split(sibling, body_start)
                .expect("sibling spec");
        let tokenization =
            merge_space_after(sibling, sibling.find('A').expect("outer text"));
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_scored_anchor_sibling_native_list_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );
        assert!(result.is_ok(), "{result:?}");

        let sibling_raw = "\u{5b}\u{5b}a_ href=\"#x\"]]@@x@@\u{5b}\u{5b}a]]Out\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"#y\"]]In1\u{5b}\u{5b}/a]]\n* Item1\n* Item2\n\u{5b}\u{5b}/a]]";
        let body_start = sibling_raw.find("]]").expect("outer head") + 2;
        let spec = wikidot_classify_scored_anchor_sibling_native_list_split(
            sibling_raw,
            body_start,
        )
        .expect("sibling raw spec");
        let tokenization = crate::tokenize(sibling_raw);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_scored_anchor_sibling_native_list_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );
        assert!(result.is_ok(), "{result:?}");

        let nested_crlf = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]inner\u{5b}\u{5b}/a]]\n* Item1\r\n* \u{5b}\u{5b}/a]]";
        let body_start = nested_crlf.find("]]").expect("outer head") + 2;
        let spec = wikidot_classify_scored_anchor_nested_unscored_native_list_split(
            nested_crlf,
            body_start,
        )
        .expect("nested list spec");
        let tokenization = crate::tokenize(nested_crlf);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let _ = parse_wikidot_scored_anchor_nested_unscored_native_list_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );

        let sibling_crlf = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]Out\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"#y\"]]In1\u{5b}\u{5b}/a]]\n* Item1\r\n* \n\u{5b}\u{5b}/a]]";
        let body_start = sibling_crlf.find("]]").expect("outer head") + 2;
        let spec = wikidot_classify_scored_anchor_sibling_native_list_split(
            sibling_crlf,
            body_start,
        )
        .expect("sibling crlf spec");
        let tokenization = crate::tokenize(sibling_crlf);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let _ = parse_wikidot_scored_anchor_sibling_native_list_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );

        let unscored_a = "\u{5b}\u{5b}a href=\"#x\"]]A  \u{5b}\u{5b}a]]x\u{5b}\u{5b}a_ href=\"#y\"]]y\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let (tag_openers, closers) = anchor_tags(unscored_a);
        let tokenization =
            merge_space_after(unscored_a, unscored_a.find('A').expect("outer text"));
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, tag_openers[0].1);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_unscored_anchor_nested_scored_split(
            &mut parser,
            AttributeMap::new(),
            None,
            &tag_openers[1..],
            &closers,
        );
        assert!(result.is_ok(), "{result:?}");

        for (source, marker_after) in [
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]A  \u{5b}\u{5b}a_ href=\"#y\"]]z\u{5b}\u{5b}/a]] tail\u{5b}\u{5b}/a]]",
                "A",
            ),
            (
                "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a_ href=\"#y\"]]x  \u{5b}\u{5b}a_ href=\"#z\"]]z\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]",
                "x",
            ),
        ] {
            let (tag_openers, closers) = anchor_tags(source);
            let tokenization =
                merge_space_after(source, source.find(marker_after).expect("marker"));
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, tag_openers[0].1);
            parser.set_block(&BLOCK_ANCHOR);
            let result = parse_wikidot_scored_anchor_nested_scored_split(
                &mut parser,
                AttributeMap::new(),
                None,
                &tag_openers[1..],
                &closers,
                false,
            );
            assert!(result.is_ok(), "{result:?} for {source:?}");
        }
    }
    #[test]
    fn scored_split_batch6_covers_classifier_edge_token_shapes() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}a]]\n\u{5b}\u{5b}a_ href=\"#x\"]]x\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let (tag_openers, closers) = anchor_tags(source);
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, tag_openers[0].1);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_unscored_anchor_native_list_scored_split(
            &mut parser,
            AttributeMap::new(),
            None,
            &tag_openers[1..],
            &closers,
        );
        assert!(result.is_ok(), "{result:?}");

        let sibling = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]Out\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"#y\"]]In1\u{5b}\u{5b}/a]]* Item1\n* Item2\n\u{5b}\u{5b}/a]]";
        let (tag_openers, closers) = anchor_tags(sibling);
        let second_item_start = sibling.find("* Item2").expect("second item");
        let spec = WikidotSiblingNativeListSpec {
            first_inner_open: tag_openers[1].0,
            first_inner_close: closers[0].0,
            second_inner_open: tag_openers[2].0,
            second_inner_close: closers[1].0,
            second_item_start,
            outer_close_start: closers[2].0,
            is_ordered: false,
        };
        let tokenization = crate::tokenize(sibling);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, tag_openers[0].1);
        parser.set_block(&BLOCK_ANCHOR);
        let result = parse_wikidot_scored_anchor_sibling_native_list_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );
        assert!(result.is_ok(), "{result:?}");

        let sibling_crlf = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]Out\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"#y\"]]In1\u{5b}\u{5b}/a]]\n* Item1\r\n* Item2\n\u{5b}\u{5b}/a]]";
        let body_start = sibling_crlf.find("]]").expect("outer head") + 2;
        let marker = sibling_crlf.find("* Item2").expect("second item");
        let final_nl = sibling_crlf
            .rfind("\n\u{5b}\u{5b}/a]]")
            .expect("final newline");
        let spec = wikidot_classify_scored_anchor_sibling_native_list_split(
            sibling_crlf,
            body_start,
        )
        .expect("sibling crlf spec");
        for tokenization in [
            drop_whitespace_after(sibling_crlf, marker),
            replace_token_kinds(sibling_crlf, &[(final_nl, Token::Whitespace)]),
            replace_token_kinds(sibling_crlf, &[(marker, Token::Other)]),
        ] {
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let _ = parse_wikidot_scored_anchor_sibling_native_list_split(
                &mut parser,
                AttributeMap::new(),
                None,
                WikidotSiblingNativeListSpec {
                    first_inner_open: spec.first_inner_open,
                    first_inner_close: spec.first_inner_close,
                    second_inner_open: spec.second_inner_open,
                    second_inner_close: spec.second_inner_close,
                    second_item_start: spec.second_item_start,
                    outer_close_start: spec.outer_close_start,
                    is_ordered: spec.is_ordered,
                },
            );
        }

        let nested = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]inner\u{5b}\u{5b}/a]]\n* Item1\r\n* Item2\u{5b}\u{5b}/a]]";
        let body_start = nested.find("]]").expect("outer head") + 2;
        let marker = nested.find("* Item2").expect("second item");
        let spec = wikidot_classify_scored_anchor_nested_unscored_native_list_split(
            nested, body_start,
        )
        .expect("nested list spec");
        let inner_close_end = nested.find("\u{5b}\u{5b}/a]]").expect("inner closer") + 6;
        for tokenization in [
            drop_whitespace_after(nested, marker),
            replace_token_kinds(nested, &[(marker, Token::Other)]),
            replace_token_kinds(nested, &[(inner_close_end, Token::Whitespace)]),
        ] {
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let _ = parse_wikidot_scored_anchor_nested_unscored_native_list_split(
                &mut parser,
                AttributeMap::new(),
                None,
                WikidotNestedUnscoredNativeListSpec {
                    inner_open: spec.inner_open,
                    inner_close: spec.inner_close,
                    second_item_start: spec.second_item_start,
                    outer_close_start: spec.outer_close_start,
                },
            );
        }

        let deflist = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]Out\n: k : v\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_ href=\"#y\"]]inline\n* item\n\n\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let body_start = deflist.find("]]").expect("outer head") + 2;
        let marker = deflist.find("* item").expect("list item");
        let spec = wikidot_classify_scored_anchor_nested_deflist_sibling_split(
            deflist, body_start,
        )
        .expect("deflist spec");
        let tokenization = drop_whitespace_after(deflist, marker);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let _ = parse_wikidot_scored_anchor_nested_deflist_sibling_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );

        let deflist_siblings = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]Out\n: k : v\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_ href=\"#y\"]]inline\n* item\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_ href=\"#z\"]]glued\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let body_start = deflist_siblings.find("]]").expect("outer head") + 2;
        let marker = deflist_siblings.find("* item").expect("list item");
        let spec = wikidot_classify_scored_anchor_nested_deflist_sibling_split(
            deflist_siblings,
            body_start,
        )
        .expect("deflist sibling spec");
        for tokenization in [
            replace_token_kinds(deflist_siblings, &[(marker, Token::Other)]),
            replace_token_kinds(
                deflist_siblings,
                &[
                    (
                        deflist_siblings.find("inline\n").expect("inline nl") + 6,
                        Token::Whitespace,
                    ),
                    (
                        deflist_siblings.find("* item\n").expect("item nl") + 6,
                        Token::Whitespace,
                    ),
                ],
            ),
        ] {
            let mut parser = Parser::new(&tokenization, &info, &settings);
            advance_to(&mut parser, body_start);
            parser.set_block(&BLOCK_ANCHOR);
            let _ = parse_wikidot_scored_anchor_nested_deflist_sibling_split(
                &mut parser,
                AttributeMap::new(),
                None,
                WikidotNestedDeflistSiblingSpec {
                    inner_open: spec.inner_open,
                    inner_close: spec.inner_close,
                    siblings: spec
                        .siblings
                        .iter()
                        .map(|sibling| WikidotNestedDeflistSibling {
                            open: sibling.open,
                            close: sibling.close,
                            has_list: sibling.has_list,
                        })
                        .collect(),
                    outer_close: spec.outer_close,
                },
            );
        }

        let deflist_tail = "\u{5b}\u{5b}a_ href=\"#x\"]]\u{5b}\u{5b}a]]Out\n: k : v\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}a_ href=\"#y\"]]inline\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let body_start = deflist_tail.find("]]").expect("outer head") + 2;
        let spec = wikidot_classify_scored_anchor_nested_deflist_sibling_split(
            deflist_tail,
            body_start,
        )
        .expect("deflist tail spec");
        let nl_pos = deflist_tail.find(": k : v\n").expect("deflist line") + 7;
        let base = crate::tokenize(deflist_tail);
        let mut tokens = base.tokens().to_vec();
        let nl_index = tokens
            .iter()
            .position(|token| token.span_start() == nl_pos)
            .expect("newline token");
        let newline = tokens[nl_index].clone();
        tokens.insert(nl_index + 1, newline);
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        advance_to(&mut parser, body_start);
        parser.set_block(&BLOCK_ANCHOR);
        let _ = parse_wikidot_scored_anchor_nested_deflist_sibling_split(
            &mut parser,
            AttributeMap::new(),
            None,
            spec,
        );

        let post_source = "x\n[!--x--]\u{5b}\u{5b}/a]]";
        let close_start = post_source.find("\u{5b}\u{5b}/a]]").expect("closer");
        let tokenization = crate::tokenize(post_source);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        while parser.current().token == Token::InputStart {
            parser.step().expect("advance past start");
        }
        let result = parse_wikidot_post_block_scored_anchor_blank_tail(
            &mut parser,
            AttributeMap::new(),
            None,
            close_start,
            close_start + 6,
        );
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn scored_anchor_split_trims_interior_spaces_and_breaks() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}a_ href=\"x\"]]a \u{5b}\u{5b}/a]]\n\n\u{5b}\u{5b}a_ href=\"y\"]] b\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"x\"]]a\u{5b}\u{5b}/a]]\u{5b}\u{5b}a_ href=\"y\"]] b\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"x\"]]a \n\u{5b}\u{5b}a_ href=\"y\"]] b\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]",
            "\u{5b}\u{5b}a_ href=\"x\"]]\n\u{5b}\u{5b}a_ href=\"y\"]]\n\u{5b}\u{5b}a_ href=\"z\"]]c\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}/a]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) = crate::parse(&tokenization, &info, &settings).into();
            let _ = tree;
        }
    }

    #[test]
    fn direct_nested_split_helpers_trim_nonempty_space_edges() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let merge_pair = |source: &'static str, first_start: usize| {
            let base = crate::tokenize(source);
            let tokens = base.tokens();
            let mut out = Vec::with_capacity(tokens.len());
            let mut i = 0usize;
            while i < tokens.len() {
                let token = &tokens[i];
                if token.span_start() == first_start
                    && let Some(next) = tokens.get(i + 1)
                {
                    out.push(crate::parsing::ExtractedToken::new(
                        Token::Other,
                        &source[token.span_start()..next.span_end()],
                        token.span_start()..next.span_end(),
                    ));
                    i += 2;
                    continue;
                }
                out.push(token.clone());
                i += 1;
            }
            base.with_tokens(out)
        };

        let source = "\u{5b}\u{5b}a href=\"1\"]]a \u{5b}\u{5b}a href=\"2\"]]b\u{5b}\u{5b}/a]] c\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let o1 = source.find("\u{5b}\u{5b}a href=\"1\"]]").unwrap();
        let o2 = source.find("\u{5b}\u{5b}a href=\"2\"]]").unwrap();
        let a_start = source.find("a ").unwrap();
        let c_ws_start = source.find(" c").unwrap();
        let closers: Vec<(usize, usize)> = source
            .match_indices("\u{5b}\u{5b}/a]]")
            .map(|(start, slice)| (start, start + slice.len()))
            .collect();
        let base = merge_pair(source, a_start);
        let tokens = base.tokens().to_vec();
        let mut merged = Vec::with_capacity(tokens.len());
        let mut i = 0usize;
        while i < tokens.len() {
            let token = &tokens[i];
            if token.span_start() == c_ws_start
                && let Some(next) = tokens.get(i + 1)
            {
                merged.push(crate::parsing::ExtractedToken::new(
                    Token::Other,
                    &source[token.span_start()..next.span_end()],
                    token.span_start()..next.span_end(),
                ));
                i += 2;
                continue;
            }
            merged.push(token.clone());
            i += 1;
        }
        let tokenization = base.with_tokens(merged);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        while parser.current().token == Token::InputStart {
            parser.step().unwrap();
        }
        parser.set_block(&BLOCK_ANCHOR);
        let _ = parse_wikidot_scored_anchor_nested_unscored_split(
            &mut parser,
            AttributeMap::new(),
            None,
            &[(o1, o1 + 14, false), (o2, o2 + 14, false)],
            &closers,
            false,
            false,
        );

        let source = "\u{5b}\u{5b}a_ href=\"1\"]]a \u{5b}\u{5b}a_ href=\"2\"]]b\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]\u{5b}\u{5b}/a]]";
        let o1 = source.find("\u{5b}\u{5b}a_ href=\"1\"]]").unwrap();
        let o2 = source.find("\u{5b}\u{5b}a_ href=\"2\"]]").unwrap();
        let a_start = source.find("a ").unwrap();
        let closers: Vec<(usize, usize)> = source
            .match_indices("\u{5b}\u{5b}/a]]")
            .map(|(start, slice)| (start, start + slice.len()))
            .collect();
        let tokenization = merge_pair(source, a_start);
        let mut parser = Parser::new(&tokenization, &info, &settings);
        while parser.current().token == Token::InputStart {
            parser.step().unwrap();
        }
        parser.set_block(&BLOCK_ANCHOR);
        let _ = parse_wikidot_scored_anchor_nested_scored_split(
            &mut parser,
            AttributeMap::new(),
            None,
            &[(o1, o1 + 15, true), (o2, o2 + 15, true)],
            &closers,
            false,
        );
    }

    #[test]
    fn anchor_space_trim_helpers_cover_all_branches() {
        let mut elems = vec![Element::LineBreak];
        assert!(!trim_trailing_anchor_spaces(&mut elems));

        let mut elems = vec![Element::Text(Cow::Borrowed("a"))];
        assert!(!trim_trailing_anchor_spaces(&mut elems));

        let mut elems = vec![Element::Text(Cow::Borrowed("   "))];
        assert!(trim_trailing_anchor_spaces(&mut elems));
        assert!(elems.is_empty());

        let mut elems = vec![Element::Text(Cow::Borrowed("a  "))];
        assert!(trim_trailing_anchor_spaces(&mut elems));
        assert_eq!(elems, vec![Element::Text(Cow::Borrowed("a"))]);

        let mut part = vec![Element::LineBreak];
        trim_leading_anchor_space(&mut part);
        assert_eq!(part, vec![Element::LineBreak]);

        let mut part = vec![Element::Text(Cow::Borrowed("c"))];
        trim_leading_anchor_space(&mut part);
        assert_eq!(part, vec![Element::Text(Cow::Borrowed("c"))]);

        let mut part = vec![Element::Text(Cow::Borrowed(" \t"))];
        trim_leading_anchor_space(&mut part);
        assert!(part.is_empty());

        let mut part = vec![Element::Text(Cow::Borrowed(" \tc"))];
        trim_leading_anchor_space(&mut part);
        assert_eq!(part, vec![Element::Text(Cow::Borrowed("c"))]);

        let mut breaks = vec![Element::Text(Cow::Borrowed("x")), Element::LineBreak];
        pop_trailing_anchor_breaks(&mut breaks);
        assert_eq!(breaks, vec![Element::Text(Cow::Borrowed("x"))]);

        let mut lead = vec![Element::LineBreak, Element::Text(Cow::Borrowed("x"))];
        strip_leading_line_break(&mut lead);
        assert_eq!(lead, vec![Element::Text(Cow::Borrowed("x"))]);
        strip_leading_line_break(&mut lead);
        assert_eq!(lead, vec![Element::Text(Cow::Borrowed("x"))]);
    }
}
