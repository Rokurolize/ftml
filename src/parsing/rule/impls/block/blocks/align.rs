/*
 * parsing/rule/impls/block/blocks/align.rs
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
    merge_adjacent_native_lists, trim_wikidot_trailing_explicit_list_break,
    unwrap_wikidot_paragraph_after_explicit_list, wikidot_flat_pair_for_head,
};
use crate::delayed::DelayedElement;
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::parsing::rule::impls::block::BlockBodyStart;
use crate::parsing::rule::impls::prelude::{ParseCondition, collect_container};
use crate::tree::{Alignment, AttributeMap, PartialElement, WikidotBlockShell};
use std::num::NonZeroU32;

macro_rules! make_align_block {
    ($block_const:ident, $block_kind:ident, $block_name:expr, $symbol:expr, $align:ident) => {
        use super::align::parse_alignment_block;
        use super::prelude::*;
        use crate::tree::Alignment;

        pub const $block_const: BlockRule = BlockRule {
            kind: BlockKind::$block_kind,
            name: $block_name,
            accepts_names: &[$symbol],
            accepts_star: false,
            accepts_score: false,
            accepts_newlines_outside_body: true,
            parse_fn,
        };

        fn parse_fn<'r, 't>(
            parser: &mut Parser<'r, 't>,
            name: &str,
            opener_start: usize,
            flag_star: bool,
            flag_score: bool,
            in_head: bool,
        ) -> ParseResult<'r, 't, Elements<'t>> {
            if parser.settings().layout.legacy() && parser.in_wikidot_heading_line_tail()
            {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            parse_alignment_block(
                (&$block_const, Alignment::$align),
                parser,
                name,
                opener_start,
                flag_star,
                flag_score,
                in_head,
            )
        }
    };
}

fn quote_row_opener_at_content_start(source: &str, opener_start: usize) -> bool {
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let prefix = &source[line_start..opener_start];
    let mut rest = prefix;
    loop {
        let trimmed = rest.trim_start_matches('>').trim_start_matches(' ');
        if trimmed.len() == rest.len() {
            break;
        }
        rest = trimmed;
    }
    rest.trim().is_empty()
}

pub fn parse_alignment_block<'r, 't>(
    (block_rule, alignment): (&BlockRule, Alignment),
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let block_name = block_rule.name;
    debug!(
        "Parsing align block {name}/{block_name}/{}, in-head {in_head}",
        alignment.name(),
    );
    assert!(!flag_star, "Alignment block doesn't allow star flag");
    assert!(!flag_score, "Alignment block doesn't allow score flag");
    assert_block_name(block_rule, name);

    if parser.wikidot_footnote_zone_blocks(opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && scored_inline_edge_blocks_align(parser, alignment, opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let in_quote_rows = parser.in_native_blockquote_line();
    if parser.settings().layout.legacy()
        && in_quote_rows
        && !quote_row_opener_at_content_start(parser.full_text().inner(), opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let escaped_owner = parser.settings().layout.legacy()
        && source[..opener_start]
            .bytes()
            .rev()
            .take_while(|byte| *byte == b'\\')
            .count()
            % 2
            == 1;

    // Live Wikidot gives these blocks line-owned openers: the opener must be
    // the first thing on its line and be followed immediately by a line
    // break. A mid-line or indented opener, or trailing text after it,
    // renders literally.
    if parser.settings().layout.legacy() && !in_head {
        let at_line_start = match opener_start
            .checked_sub(1)
            .map(|index| source.as_bytes()[index])
        {
            None => true,
            Some(b'\n' | b'\r') => {
                let prev = &source[..opener_start - 1];
                let prev = prev.strip_suffix('\r').unwrap_or(prev);
                let bytes = prev.as_bytes();
                !(bytes.len() >= 2
                    && bytes.last().copied() == Some(b'_')
                    && matches!(bytes.iter().rev().nth(1).copied(), Some(b' ' | b'\t')))
            }
            Some(_) => parser.in_native_blockquote_line(),
        };
        if !at_line_start {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let head_end = source[opener_start..]
            .find("]]")
            .map(|offset| opener_start + offset + 2)
            .unwrap_or(source.len());
        if !matches!(
            source.as_bytes().get(head_end).copied(),
            Some(b'\n' | b'\r')
        ) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }

    let span_keeps_head_breaks = align_span_keeps_head_breaks(parser, opener_start);
    let body_start = parser.get_head_none_with_body_start(block_rule, in_head)?;

    let heading_line_closer_byte = if parser.settings().layout.legacy() {
        parser
            .wikidot_block_pair_at_head_byte(opener_start)
            .and_then(|pair| {
                matches!(
                    pair.kind,
                    WikidotBlockKind::AlignCenter
                        | WikidotBlockKind::AlignRight
                        | WikidotBlockKind::AlignLeft
                        | WikidotBlockKind::AlignJustify
                )
                .then(|| pair.closer_byte)
                .filter(|_| parser.wikidot_pair_closer_on_heading_line(&pair))
            })
    } else {
        None
    };
    let skip_heading_flat_pair = heading_line_closer_byte.is_some();

    if !skip_heading_flat_pair
        && let Some(pair) = wikidot_flat_pair_for_head(parser, opener_start)
        && matches!(
            pair.kind,
            WikidotBlockKind::AlignCenter
                | WikidotBlockKind::AlignRight
                | WikidotBlockKind::AlignLeft
                | WikidotBlockKind::AlignJustify
        )
    {
        // Wikidot's align rule replaces the newline after `[[=]]` with two
        // newlines inside the block. An open span keeps them as breaks.
        // `span_keeps_head_breaks` was captured before the head newline was
        // consumed above.
        consume_wikidot_flat_head_break(parser, false)?;
        let shell = WikidotBlockShell::Align {
            head: opener_start,
            alignment,
            outer_close_eof: parser.wikidot_pair_closer_on_heading_line(&pair),
        };
        let open = Element::Partial(PartialElement::WikidotBlockOpen(shell));
        if span_keeps_head_breaks {
            // Separate LineBreak elements collapse to one in the paragraph
            // stack. Wikidot puts both newlines back as one run, and a span
            // keeps that run only when a block follows. Prose absorbs it.
            return ok!(Elements::Multiple(vec![
                open,
                Element::LineBreaks(NonZeroU32::new(2).unwrap()),
            ]));
        }
        return ok!(open);
    }

    // First-fit binding: a scan-seen head with a visible same-kind closer
    // after it lost that closer to an outer opener and must stay literal.
    // Scan-blind heads (zoned closers, dropped arguments) and truly unclosed
    // heads fall through to the legacy path, which already fails unclosed.
    if parser.settings().layout.legacy()
        && parser
            .wikidot_block_pair_at_head_byte(opener_start)
            .is_none()
        && (parser.discarding_hidden_body()
            || parser.wikidot_scan_shows_stolen_head(
                match alignment {
                    Alignment::Center => WikidotBlockKind::AlignCenter,
                    Alignment::Right => WikidotBlockKind::AlignRight,
                    Alignment::Left => WikidotBlockKind::AlignLeft,
                    Alignment::Justify => WikidotBlockKind::AlignJustify,
                },
                opener_start,
            ))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if !parser.has_body_end_block(block_rule) && heading_line_closer_byte.is_none() {
        return Err(parser.make_end_of_input_err());
    }

    if escaped_owner {
        return parse_escaped_align_owner(parser, block_rule, source, opener_start);
    }

    let wikidot_center =
        parser.settings().layout.legacy() && alignment == Alignment::Center;
    let mut pre_body_probe = heading_line_closer_byte.map(|_| parser.clone());
    if wikidot_center {
        parser.enter_wikidot_center_body();
    }
    let body = parser.get_body_elements_with_context(block_rule, true, body_start, None);
    if wikidot_center {
        parser.leave_wikidot_center_body();
    }
    let (mut elements, mut errors, mut heading_unwrap) = match body {
        Ok(collected) => {
            let (elements, errors, _) = collected.into();
            (elements, errors, false)
        }
        Err(err) => {
            let Some(first_closer_byte) = heading_line_closer_byte else {
                return Err(err);
            };
            let Some(mut probe) = pre_body_probe.take() else {
                unreachable!();
            };
            let Some((mut salvaged, salvage_errors)) = align_salvage_segment(
                &mut probe,
                block_rule,
                first_closer_byte,
                wikidot_center,
            ) else {
                return Err(err);
            };
            let closer_text = align_closer_text(alignment);
            {
                let source_inner = parser.full_text().inner();
                let first_end = first_closer_byte + closer_text.len();
                let literal = source_inner
                    .get(first_closer_byte..first_end)
                    .expect("align closer literal");
                append_align_closer_to_last_heading(&mut salvaged, literal);
            }
            parser.update(&probe);
            (salvaged, salvage_errors, true)
        }
    };
    if let Some(first_closer_byte) = heading_line_closer_byte
        && !heading_unwrap
    {
        let closer_text = align_closer_text(alignment);
        {
            let source_inner = parser.full_text().inner();
            let first_end = first_closer_byte + closer_text.len();
            let literal = source_inner
                .get(first_closer_byte..first_end)
                .expect("align closer literal");
            append_align_closer_to_last_heading(&mut elements, literal);
        }
        let first_ended_on_heading = align_last_consumed_closer(
            parser,
            alignment,
            first_closer_byte,
            parser.current().span.start,
        )
        .is_none_or(|(_, on_heading)| on_heading);
        let formed = if first_ended_on_heading {
            consume_heading_align_segments(
                parser,
                block_rule,
                alignment,
                wikidot_center,
                &closer_text,
                &mut elements,
                &mut errors,
            )
        } else {
            false
        };
        heading_unwrap = !formed && first_ended_on_heading;
    }
    if parser.settings().layout.legacy() {
        if in_quote_rows {
            merge_adjacent_native_lists(&mut elements);
        }
        trim_wikidot_trailing_explicit_list_break(&mut elements);
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        unwrap_wikidot_paragraph_after_explicit_list(&mut elements);
    }
    if heading_unwrap {
        let head_end = source[opener_start..]
            .find("]]")
            .map_or(source.len(), |offset| opener_start + offset + 2);
        let mut output = vec![text!(&source[opener_start..head_end]), Element::LineBreak];
        output.extend(elements);
        return ok!(false; Elements::Multiple(output), errors);
    }
    if span_keeps_head_breaks {
        elements.insert(0, Element::LineBreaks(NonZeroU32::new(2).unwrap()));
    }
    let row_suffix = if parser.settings().layout.legacy() {
        crate::parsing::rule::impls::eject_wikidot_row_suffix(parser, &mut elements)
    } else {
        Vec::new()
    };

    let crossed_li_tail = if parser.settings().layout.legacy() && row_suffix.is_empty() {
        let (align_name, align_closer) = match alignment {
            Alignment::Center => ("=", "[[/=]]"),
            Alignment::Right => (">", "[[/>]]"),
            Alignment::Left => ("<", "[[/<]]"),
            Alignment::Justify => ("==", "[[/==]]"),
        };
        super::note::try_consume_wikidot_crossed_li_body_tail(
            parser,
            align_name,
            align_closer,
            &elements,
        )?
    } else {
        None
    };

    let element = Element::Container(Container::new(
        ContainerType::Align(alignment),
        elements,
        AttributeMap::new(),
    ));

    if let Some((tail_elements, extra_errors)) = crossed_li_tail {
        errors.extend(extra_errors);
        let mut output = Vec::with_capacity(tail_elements.len() + 1);
        output.push(element);
        output.extend(tail_elements);
        ok!(false; output, errors)
    } else if row_suffix.is_empty() {
        ok!(element, errors)
    } else {
        let mut output = vec![element];
        output.extend(row_suffix);
        ok!(false; output, errors)
    }
}

fn parse_escaped_align_owner<'r, 't>(
    parser: &mut Parser<'r, 't>,
    block_rule: &BlockRule,
    source: &'t str,
    opener_start: usize,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let _ = parser.get_body_text(block_rule)?;
    let owner_end = parser.current().span.start;
    let generated = parser.generated_in_range(opener_start..owner_end);
    if generated.is_empty() {
        ok!(true; literal_elements(&source[opener_start..owner_end]))
    } else {
        ok!(true; Element::Delayed(DelayedElement::shell(
            source,
            opener_start..owner_end,
            &generated,
        )))
    }
}

fn consume_heading_align_segments<'r, 't>(
    parser: &mut Parser<'r, 't>,
    block_rule: &BlockRule,
    alignment: Alignment,
    wikidot_center: bool,
    closer_text: &str,
    elements: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
) -> bool
where
    'r: 't,
{
    let mut formed = false;
    loop {
        let segment_start = parser.current().span.start;
        let mut probe = parser.clone();
        if probe.current().token == Token::LineBreak {
            probe.step().expect("LineBreak is not InputEnd");
        }
        if probe.current().token == Token::InputEnd {
            break;
        }
        let mut segment_probe_start = probe.clone();
        if wikidot_center {
            probe.enter_wikidot_center_body();
        }
        let segment = probe.get_body_elements_with_context(
            block_rule,
            true,
            BlockBodyStart::NextPhysicalLine,
            None,
        );
        if wikidot_center {
            probe.leave_wikidot_center_body();
        }
        let Ok(segment) = segment else {
            let Some(segment_closer) =
                align_next_line_end_closer(parser, alignment, segment_start)
            else {
                break;
            };
            let Some((mut salvaged, salvage_errors)) = align_salvage_segment(
                &mut segment_probe_start,
                block_rule,
                segment_closer,
                wikidot_center,
            ) else {
                break;
            };
            errors.extend(salvage_errors);
            let segment_closer_on_heading =
                parser.wikidot_byte_on_heading_line(segment_closer);
            append_heading_closer_if_needed(
                &mut salvaged,
                parser.full_text().inner(),
                closer_text,
                segment_closer,
                segment_closer_on_heading,
            );
            elements.append(&mut salvaged);
            parser.update(&segment_probe_start);
            if !segment_closer_on_heading {
                formed = true;
                break;
            }
            continue;
        };
        let (mut segment_elements, segment_errors, _) = segment.into();
        errors.extend(segment_errors);
        let seg_from = segment_probe_start.current().span.start;
        let Some((segment_closer, segment_closer_on_heading)) =
            align_last_consumed_closer(
                parser,
                alignment,
                seg_from,
                probe.current().span.start,
            )
        else {
            break;
        };
        append_heading_closer_if_needed(
            &mut segment_elements,
            parser.full_text().inner(),
            closer_text,
            segment_closer,
            segment_closer_on_heading,
        );
        elements.append(&mut segment_elements);
        parser.update(&probe);
        if !segment_closer_on_heading {
            formed = true;
            break;
        }
    }
    formed
}

fn append_heading_closer_if_needed<'t>(
    segment_elements: &mut Vec<Element<'t>>,
    source_inner: &'t str,
    closer_text: &str,
    segment_closer: usize,
    segment_closer_on_heading: bool,
) {
    if segment_closer_on_heading {
        let segment_end = segment_closer + closer_text.len();
        let literal = source_inner
            .get(segment_closer..segment_end)
            .expect("align closer literal");
        append_align_closer_to_last_heading(segment_elements, literal);
    }
}

fn align_salvage_segment<'r, 't>(
    probe: &mut Parser<'r, 't>,
    block_rule: &BlockRule,
    closer_byte: usize,
    wikidot_center: bool,
) -> Option<(Vec<Element<'t>>, Vec<ParseError>)>
where
    'r: 't,
{
    if wikidot_center {
        probe.enter_wikidot_center_body();
    }
    let collected = collect_container(
        probe,
        block_rule.rule(),
        ContainerType::Paragraph,
        &[
            ParseCondition::AtSourceByte(closer_byte),
            ParseCondition::current(Token::InputEnd),
        ],
        &[],
        None,
    );
    if wikidot_center {
        probe.leave_wikidot_center_body();
    }
    let collected = collected.ok()?;
    let (elements, errors, _) = collected.into();
    if probe.current().span.start == closer_byte {
        let _ = probe.get_end_block();
    }
    let Elements::Single(Element::Container(container)) = elements else {
        unreachable!();
    };
    let children = Vec::<Element>::from(container);
    Some((children, errors))
}

fn align_closer_text(alignment: Alignment) -> String {
    let marker = match alignment {
        Alignment::Center => "=",
        Alignment::Right => ">",
        Alignment::Left => "<",
        Alignment::Justify => "==",
    };
    format!("[[/{marker}]]")
}

fn align_next_line_end_closer(
    parser: &Parser<'_, '_>,
    alignment: Alignment,
    from_byte: usize,
) -> Option<usize> {
    let closer = align_closer_text(alignment);
    let source = parser.full_text().inner();
    let mut search_from = from_byte;
    while let Some(offset) = source
        .get(search_from..)
        .and_then(|tail| tail.find(&closer))
    {
        let candidate = search_from + offset;
        let after = candidate + closer.len();
        if matches!(source.as_bytes().get(after), None | Some(b'\n' | b'\r')) {
            return Some(candidate);
        }
        search_from = candidate + closer.len();
    }
    None
}

fn align_last_consumed_closer(
    parser: &Parser<'_, '_>,
    alignment: Alignment,
    from_byte: usize,
    upto_byte: usize,
) -> Option<(usize, bool)> {
    let closer = align_closer_text(alignment);
    let mut search_from = from_byte;
    let mut last = None;
    while let Some(candidate) = align_next_line_end_closer(parser, alignment, search_from)
    {
        if candidate + closer.len() > upto_byte {
            break;
        }
        last = Some((candidate, parser.wikidot_byte_on_heading_line(candidate)));
        search_from = candidate + closer.len();
    }
    last
}

fn append_align_closer_to_heading_label<'t>(
    elements: &mut Vec<Element<'t>>,
    literal: &'t str,
) -> bool {
    for element in elements.iter_mut().rev() {
        if let Element::Container(container) = element {
            if container.ctype() == ContainerType::HeadingLabel {
                container.elements_mut().push(text!(literal));
                return true;
            }
            if append_align_closer_to_heading_label(container.elements_mut(), literal) {
                return true;
            }
        }
    }
    false
}

fn append_align_closer_to_last_heading<'t>(
    elements: &mut Vec<Element<'t>>,
    literal: &'t str,
) -> bool {
    for element in elements.iter_mut().rev() {
        match element {
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(_)) =>
            {
                if append_align_closer_to_heading_label(container.elements_mut(), literal)
                {
                    return true;
                }
            }
            Element::Container(container) => {
                let mut nested = std::mem::take(container.elements_mut());
                let found = append_align_closer_to_last_heading(&mut nested, literal);
                *container.elements_mut() = nested;
                if found {
                    return true;
                }
            }
            Element::Anchor { elements, .. } | Element::Color { elements, .. } => {
                if append_align_closer_to_last_heading(elements, literal) {
                    return true;
                }
            }
            Element::Collapsible(collapsible) => {
                if append_align_closer_to_last_heading(&mut collapsible.elements, literal)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn inside_scored_anchor(source: &str, pos: usize) -> bool {
    let lower = source[..pos].to_ascii_lowercase();
    let search_from = lower.rfind("[[/a]]").map_or(0, |idx| idx + 6);
    let tail = &lower[search_from..];
    let mut offset = 0;
    while let Some(rel) = tail[offset..].find("[[a") {
        let idx = offset + rel;
        let rest = &tail[idx + 3..];
        if rest.starts_with('_')
            && rest
                .as_bytes()
                .get(1)
                .is_none_or(|b| b.is_ascii_whitespace() || *b == b']')
            && rest.contains("]]")
        {
            return true;
        }
        if rest
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b']')
            && rest.contains("]]")
        {
            return false;
        }
        offset = idx + 3;
    }
    false
}

fn scored_inline_edge_blocks_align(
    parser: &Parser<'_, '_>,
    alignment: Alignment,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let opener_slice = &source[opener_start..];
    if let Some(head_end) = opener_slice.find("]]") {
        let after_head = &opener_slice[head_end + 2..];
        let after_hws = after_head.trim_start_matches([' ', '\t']);
        if let Some(next_line) = after_hws
            .strip_prefix("\r\n")
            .or_else(|| after_hws.strip_prefix('\n'))
            .or_else(|| after_hws.strip_prefix('\r'))
            && !next_line.starts_with(['\r', '\n'])
            && next_line.len() >= 4
            && next_line.as_bytes()[..4].eq_ignore_ascii_case(b"[[a_")
            && next_line
                .as_bytes()
                .get(4)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b']')
            && next_line[4..].to_ascii_lowercase().contains("[[/a]]")
        {
            return true;
        }
    }
    let before = source[..opener_start].trim_end_matches([' ', '\t', '\r', '\n']);
    if let Some(tag_body) = before.strip_suffix("]]")
        && let Some(open) = tag_body.rfind("[[")
        && !tag_body[open + 2..].contains(']')
    {
        let head = &tag_body[open + 2..];
        if parser.in_wikidot_scored_span_body()
            && head.len() >= 5
            && head.as_bytes()[..5].eq_ignore_ascii_case(b"span_")
            && head
                .as_bytes()
                .get(5)
                .is_none_or(|byte| byte.is_ascii_whitespace())
        {
            return true;
        }
        if head.len() >= 2
            && head.as_bytes()[..2].eq_ignore_ascii_case(b"a_")
            && head
                .as_bytes()
                .get(2)
                .is_none_or(|byte| byte.is_ascii_whitespace())
            && source[before.len()..opener_start]
                .bytes()
                .filter(|&b| b == b'\n')
                .count()
                <= 1
            && source[opener_start..]
                .to_ascii_lowercase()
                .contains("[[/a]]")
        {
            return true;
        }
    }
    if let Some(pair) = parser.wikidot_block_pair_at_head_byte(opener_start)
        && let Some(close_len) = source[pair.closer_byte..].find("]]")
    {
        let after_raw = &source[pair.closer_byte + close_len + 2..];
        let after = after_raw.trim_start_matches(['\r', '\n']);
        if parser.in_wikidot_scored_span_body()
            && after.len() >= 9
            && after.as_bytes()[..9].eq_ignore_ascii_case(b"[[/span]]")
        {
            return true;
        }
        let after_one_nl = after_raw
            .strip_prefix("\r\n")
            .or_else(|| after_raw.strip_prefix('\n'))
            .or_else(|| after_raw.strip_prefix('\r'))
            .unwrap_or(after_raw);
        if after_one_nl.len() >= 6
            && after_one_nl.as_bytes()[..6].eq_ignore_ascii_case(b"[[/a]]")
            && inside_scored_anchor(source, opener_start)
        {
            return true;
        }
        let ws_end = after_raw
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            .count();
        let ws = &after_raw[..ws_end];
        let after_ws = &after_raw[ws_end..];
        if (ws.contains('\n') || ws.contains('\r'))
            && after_ws.len() >= 7
            && after_ws.as_bytes()[..7].eq_ignore_ascii_case(b"[[span_")
            && after_ws
                .as_bytes()
                .get(7)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b']')
            && after_ws[7..].to_ascii_lowercase().contains("[[/span]]")
        {
            return true;
        }
    } else if inside_scored_anchor(source, opener_start)
        && let Some(closer_byte) =
            align_next_line_end_closer(parser, alignment, opener_start)
    {
        let closer = align_closer_text(alignment);
        let after_raw = &source[closer_byte + closer.len()..];
        let after_one_nl = after_raw
            .strip_prefix("\r\n")
            .or_else(|| after_raw.strip_prefix('\n'))
            .or_else(|| after_raw.strip_prefix('\r'))
            .unwrap_or(after_raw);
        if after_one_nl.len() >= 6
            && after_one_nl.as_bytes()[..6].eq_ignore_ascii_case(b"[[/a]]")
        {
            return true;
        }
    }
    false
}

fn align_span_keeps_head_breaks(parser: &Parser<'_, '_>, _opener_start: usize) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let in_span = parser.in_wikidot_span_body() || parser.in_wikidot_scored_span_body();
    let in_size = parser.in_wikidot_size_body();
    if !in_span && !in_size {
        return false;
    }
    let span_absorbs = in_span && !parser.wikidot_span_opened_inside_cell();
    let size_absorbs = in_size && !parser.wikidot_size_opened_inside_cell();
    if parser.in_wikidot_advanced_table_cell_body() && (span_absorbs || size_absorbs) {
        return false;
    }
    if matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        return true;
    }
    if parser.current().token != Token::Whitespace {
        return false;
    }
    let mut lookahead = parser.clone();
    lookahead.step().is_ok()
        && matches!(
            lookahead.current().token,
            Token::LineBreak | Token::ParagraphBreak
        )
}

fn literal_elements(source: &str) -> Elements<'_> {
    let mut elements = Vec::new();
    for chunk in source.split_inclusive('\n') {
        let has_newline = chunk.ends_with('\n');
        let line = chunk.strip_suffix('\n').unwrap_or(chunk);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.is_empty() {
            elements.push(text!(line));
        }
        if has_newline {
            elements.push(Element::LineBreak);
        }
    }
    Elements::Multiple(elements)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn alignment_block_wraps_body_in_align_container() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[=]]\ncentered[[/=]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.elements.len(), 1);
        let container =
            crate::test::element_container(&tree.elements[0]).expect("align container");
        assert_eq!(container.ctype(), ContainerType::Align(Alignment::Center));
        assert_eq!(container.elements().len(), 1);
        let paragraph = crate::test::element_container(&container.elements()[0])
            .expect("paragraph container");
        assert_eq!(paragraph.ctype(), ContainerType::Paragraph);
        assert_eq!(paragraph.elements(), &[text!("centered")]);
    }

    #[test]
    fn wikidot_separates_adjacent_alignment_blocks_with_breaks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "[[=]]\n[[div class=\"blockquote\"]]\ncard body 0\n\n[[/div]]\n[[/=]]\n[[=]]\n[[div class=\"blockquote\"]]\ncard body 1\n\n[[/div]]\n[[/=]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            html,
            "<div style=\"text-align: center;\"><div class=\"blockquote\"><p>card body 0</p></div></div><br />\n<div style=\"text-align: center;\"><div class=\"blockquote\"><p>card body 1</p></div></div>",
        );
    }

    #[test]
    fn wikidot_alignment_close_unwraps_the_following_physical_line() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source| {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{errors:?}");
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[[=]]\ncentered\n[[/=]]\nafter"),
            "<div style=\"text-align: center;\"><p>centered</p></div><br />\nafter",
        );
        assert_eq!(
            render("[[=]]\ncentered\n[[/=]]"),
            "<div style=\"text-align: center;\"><p>centered</p></div>",
        );
        assert_eq!(
            render("[[=]]\ncentered\n[[/=]]\n\nafter"),
            "<div style=\"text-align: center;\"><p>centered</p></div><p>after</p>",
        );
    }

    #[test]
    fn quoted_alignment_blocks_remain_native_and_bounded() {
        const BLOCK_COUNT: usize = 64;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut input = String::new();
        for index in 0..BLOCK_COUNT {
            input.push_str("> [[>]]\n> right-");
            input.push_str(&index.to_string());
            input.push_str("\n> [[/>]]\n> after-");
            input.push_str(&index.to_string());
            input.push('\n');
        }
        input.push_str("outside-sentinel\n");
        crate::preprocess(&mut input);

        crate::reset_work();
        let tokenization = crate::tokenize(&input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("text-align: right;").count(), BLOCK_COUNT);
        for index in 0..BLOCK_COUNT {
            assert!(html.contains(&format!("right-{index}")), "{html}");
            assert!(html.contains(&format!("after-{index}")), "{html}");
        }
        assert!(html.contains("outside-sentinel"), "{html}");
        assert!(!html.contains("[[>]]"), "{html}");
        assert!(!html.contains("[[/>]]"), "{html}");
        assert_eq!(
            html.matches("<br />").count(),
            BLOCK_COUNT * 2 - 1,
            "{html}"
        );
        assert_eq!(html.matches("<p>").count(), BLOCK_COUNT + 1, "{html}");
    }

    #[test]
    fn unclosed_quoted_alignment_blocks_fail_closed_in_bounded_time() {
        const BLOCK_COUNT: usize = 512;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut input = String::new();
        for index in 0..BLOCK_COUNT {
            input.push_str("> [[>]] malformed-");
            input.push_str(&index.to_string());
            input.push('\n');
        }
        input.push_str("outside-sentinel\n");

        crate::reset_work();
        let tokenization = crate::tokenize(&input);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        for index in 0..BLOCK_COUNT {
            assert!(html.contains(&format!("malformed-{index}")), "{html}");
        }
        assert!(html.contains("outside-sentinel"), "{html}");
        assert_eq!(html.matches("[[&gt;]]").count(), BLOCK_COUNT, "{html}");
        assert!(!html.contains("text-align: right;"), "{html}");
    }

    #[test]
    fn wikidot_paragraph_break_separated_alignment_blocks_have_no_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "[[>]]\nRight\n[[/>]]\n\n[[<]]\nLeft\n[[/<]]\n\n[[=]]\nCenter\n[[/=]]\n\n[[==]]\nJustify\n[[/==]]\n\n\nDeep align blocks:\n[[=]]\nApple\n[[>]]\nBanana\n[[==]]\nCherry\n[[<]]\nBlueberry\n[[/<]]\n[[/==]]\n[[/>]]\n[[/=]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            html,
            "<div style=\"text-align: right;\"><p>Right</p></div><div style=\"text-align: left;\"><p>Left</p></div><div style=\"text-align: center;\"><p>Center</p></div><div style=\"text-align: justify;\"><p>Justify</p></div><p>Deep align blocks:<br /></p><div style=\"text-align: center;\"><p>Apple<br /></p><div style=\"text-align: right;\"><p>Banana<br /></p><div style=\"text-align: justify;\"><p>Cherry<br /></p><div style=\"text-align: left;\"><p>Blueberry</p></div></div></div></div>",
        );
    }

    #[test]
    fn wikidot_adjacent_line_alignment_blocks_keep_their_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[=]]\nA\n[[/=]]\n[[=]]\nB\n[[/=]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            html,
            "<div style=\"text-align: center;\"><p>A</p></div><br />\n<div style=\"text-align: center;\"><p>B</p></div>",
        );
    }

    #[test]
    fn wikidot_span_keeps_align_head_breaks_before_heading() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source =
            "[[=]]\n[[=]]\n[[span]]\n[[=]]\n+ h\n[[/=]]\n[[/span]]\n[[/=]]\n[[/=]]";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            html,
            "<div style=\"text-align: center;\"><div style=\"text-align: center;\"><p><span><br /></span></p><div style=\"text-align: center;\"><span><br />\n<br /></span><h1 id=\"toc0\"><span><span>h</span></span></h1></div><br />\n</div></div>",
        );
    }

    #[test]
    fn wikidot_unaligned_image_before_heading_stays_bare_in_align_and_div() {
        // Pinned against live Wikidot sandbox page
        // `sandbox-for-codex/ftml-2408-align-img-20261208-115236-28b7dcb2`
        // (rev 0 / 1548880107).
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source| {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{errors:?}");
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[[=]]\n[[image http://example.com/a.jpg]]\n\n++++ h\n\n[[/=]]"),
            "<div style=\"text-align: center;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"> <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render("[[=]]\n[[image http://example.com/a.jpg]]\n++++ h\n[[/=]]"),
            "<div style=\"text-align: center;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"><h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render("[[>]]\n[[image http://example.com/a.jpg]]\n\n++++ h\n\n[[/>]]"),
            "<div style=\"text-align: right;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"> <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render("[[<]]\n[[image http://example.com/a.jpg]]\n\n++++ h\n\n[[/<]]"),
            "<div style=\"text-align: left;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"> <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render("[[==]]\n[[image http://example.com/a.jpg]]\n\n++++ h\n\n[[/==]]"),
            "<div style=\"text-align: justify;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"> <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render("[[div]]\n[[image http://example.com/a.jpg]]\n\n++++ h\n\n[[/div]]"),
            "<div><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"> <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render(
                "[[=]]\ncaption [[image http://example.com/a.jpg]]\n\n++++ h\n\n[[/=]]",
            ),
            "<div style=\"text-align: center;\">caption <img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"> <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render(
                "[[=]]\n[[image http://example.com/a.jpg]]\n\n[[image http://example.com/b.jpg]]\n\n++++ h\n\n[[/=]]",
            ),
            "<div style=\"text-align: center;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"><img src=\"http://example.com/b.jpg\" alt=\"b.jpg\" class=\"image\"> <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render(
                "[[=]]\n[[image http://example.com/a.jpg link=\"http://example.com\"]]\n\n++++ h\n\n[[/=]]",
            ),
            "<div style=\"text-align: center;\"><a href=\"http://example.com\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"></a> <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        assert_eq!(
            render(
                "[[=]]\n[[image http://example.com/a.jpg]]\ncaption\n\n++++ h\n\n[[/=]]",
            ),
            "<div style=\"text-align: center;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"><br />\ncaption <h4 id=\"toc0\"><span>h</span></h4></div>",
        );
        // Controls: image before paragraph / HR stays bare, while plain text
        // before heading still wraps in `<p>`.
        assert_eq!(
            render("[[=]]\n[[image http://example.com/a.jpg]]\n\nhello\n\n[[/=]]"),
            "<div style=\"text-align: center;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"> <p>hello</p></div>",
        );
        assert_eq!(
            render("[[=]]\n[[image http://example.com/a.jpg]]\n\n----\n\n[[/=]]"),
            "<div style=\"text-align: center;\"><img src=\"http://example.com/a.jpg\" alt=\"a.jpg\" class=\"image\"> <hr></div>",
        );
        assert_eq!(
            render("[[=]]\nhello\n\n++++ h\n\n[[/=]]"),
            "<div style=\"text-align: center;\"><p>hello</p><h4 id=\"toc0\"><span>h</span></h4></div>",
        );
    }

    #[test]
    fn wikidot_refcorr249_scored_anchor_after_align_opener_blocks_align() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        assert_eq!(
            render("[[=]]\n[[a_ href=\"https://example.com\"]]y[[/a]]\n[[/=]]"),
            "<p>[[=]]<a href=\"https://example.com\">y</a>[[/=]]</p>",
        );
        assert_eq!(
            render("[[=]]\n[[a_ href=\"https://example.com\"]]y[[/a]]\n----\n[[/=]]"),
            "[[=]]<a href=\"https://example.com\">y</a><hr><p>[[/=]]</p>",
        );
        // Control: an intervening line prevents [[a_]] from consuming the align opener newline.
        assert_eq!(
            render("[[=]]\n[[# x]]\n[[a_ href=\"https://example.com\"]]y[[/a]]\n[[/=]]"),
            "<div style=\"text-align: center;\"><p><a name=\"x\"></a><a href=\"https://example.com\">y</a></p></div>",
        );
        assert_eq!(
            render(
                "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]] _\n[[>]]\n~~~~<\n[[/>]]"
            ),
            "<table>\n<tr>\n<td>x</td>\n</tr>\n</table><p><br />\n[[&gt;]]</p><div style=\"clear:left; height: 0px; font-size: 1px\"></div><p>[[/&gt;]]</p>",
        );
    }
}

#[cfg(test)]
mod targeted_align_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::rule::impls::block::{RULE_BLOCK, blocks::BLOCK_ALIGN_CENTER};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, CollapsibleElement, Container, ContainerType, Element, Heading,
        HeadingLevel,
    };

    #[test]
    fn targeted_align_helpers_cover_branches() {
        let literal = literal_elements("a\nb\r\n\n");
        assert!(matches!(literal, Elements::Multiple(_)));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x [[/=]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            align_last_consumed_closer(&parser, Alignment::Center, 0, 0),
            None
        );
        assert_eq!(
            align_next_line_end_closer(&parser, Alignment::Center, 0),
            Some(2)
        );
        assert_eq!(
            align_next_line_end_closer(&parser, Alignment::Right, 0),
            None
        );

        let tokenization = crate::tokenize(" \n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.enter_wikidot_span_body(false);
        while parser.current().token != Token::Whitespace {
            parser.step().expect("whitespace token");
        }
        assert!(align_span_keeps_head_breaks(&parser, 0));
        let tokenization = crate::tokenize("\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.enter_wikidot_span_body(false);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("line break token");
        }
        assert!(align_span_keeps_head_breaks(&parser, 0));
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.enter_wikidot_size_body();
        parser.step().expect("identifier");
        assert!(!align_span_keeps_head_breaks(&parser, 0));

        let mut elements = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![Element::Container(Container::new(
                ContainerType::HeadingLabel,
                Vec::new(),
                AttributeMap::new(),
            ))],
            AttributeMap::new(),
        ))];
        assert!(append_align_closer_to_heading_label(&mut elements, "x"));
        let mut elements = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(cow!("x"))],
            AttributeMap::new(),
        ))];
        assert!(!append_align_closer_to_heading_label(&mut elements, "x"));
        let mut elements = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![Element::Container(Container::new(
                ContainerType::Paragraph,
                vec![Element::Container(Container::new(
                    ContainerType::HeadingLabel,
                    Vec::new(),
                    AttributeMap::new(),
                ))],
                AttributeMap::new(),
            ))],
            AttributeMap::new(),
        ))];
        assert!(!append_align_closer_to_last_heading(&mut elements, "x"));
        let mut elements = vec![Element::Container(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![Element::Container(Container::new(
                ContainerType::HeadingLabel,
                Vec::new(),
                AttributeMap::new(),
            ))],
            AttributeMap::new(),
        ))];
        assert!(append_align_closer_to_last_heading(&mut elements, "x"));
        let mut elements = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![Element::Container(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::One,
                    has_toc: false,
                }),
                vec![Element::Container(Container::new(
                    ContainerType::HeadingLabel,
                    Vec::new(),
                    AttributeMap::new(),
                ))],
                AttributeMap::new(),
            ))],
            AttributeMap::new(),
        ))];
        assert!(append_align_closer_to_last_heading(&mut elements, "x"));
        let mut elements = vec![Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: vec![Element::Container(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::One,
                    has_toc: false,
                }),
                vec![Element::Container(Container::new(
                    ContainerType::HeadingLabel,
                    Vec::new(),
                    AttributeMap::new(),
                ))],
                AttributeMap::new(),
            ))],
        }];
        assert!(append_align_closer_to_last_heading(&mut elements, "x"));
        let mut elements = vec![Element::Collapsible(Box::new(CollapsibleElement {
            elements: vec![Element::Container(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::One,
                    has_toc: false,
                }),
                vec![Element::Container(Container::new(
                    ContainerType::HeadingLabel,
                    Vec::new(),
                    AttributeMap::new(),
                ))],
                AttributeMap::new(),
            ))],
            unfolded_tail_start: None,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: AttributeMap::new(),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: true,
            show_bottom: true,
        }))];
        assert!(append_align_closer_to_last_heading(&mut elements, "x"));

        let tokenization = crate::tokenize("x[[/=]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let mut probe = parser.clone();
        let _ = align_salvage_segment(&mut probe, &BLOCK_ALIGN_CENTER, 4, false);
        let _ = align_salvage_segment(&mut probe, &BLOCK_ALIGN_CENTER, 1, true);
        let _ = align_salvage_segment(&mut probe, &BLOCK_ALIGN_CENTER, 0, false);

        for source in [
            "[[=]]\ncentered\n[[/=]]",
            "\\[[=]]\ncentered\n[[/=]]",
            "+ [[=]]x[[/=]]",
            "[[=]]x[[/=]]",
            "[[=]]\n+ heading [[/=]]\n",
            "[[=]]\n+ heading\n[[/=]]\n",
            "[[=]]\nline\n[[/=]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = RULE_BLOCK.try_consume(&mut parser);
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_align_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{GeneratedInput, GeneratedKind, InputSegment, SlotId};
    use crate::layout::Layout;
    use crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_CENTER;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tokenizer::tokenize_delayed_segments;

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    fn render_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn align_escaped_owner_and_heading_closer_edges() {
        let html = render_wikidot("> \\\u{5b}\u{5b}=]]\n> centered\n> \u{5b}\u{5b}/=]]");
        assert!(!html.is_empty(), "{html}");

        for source in [
            "<<=]]\n+ heading <</=]]\nafter",
            "<<=]]\n+ heading\n+ <</=]]\nafter",
            "<<=]]\n+ heading <</=]]",
            "<<>]]\n+ heading <</>]]\nafter",
            "<<==]]\n+ heading <</==]]\nafter",
            "<<=]]\n++++ heading <</=]] tail\n<</==]]",
            "<<=]]\n+ h <</=]]\n+ second\n<</=]]",
        ] {
            let mut source = wiki(source);
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(!html.is_empty(), "{source:?}");
        }
    }

    #[test]
    fn align_escaped_owner_with_generated_slot_uses_delayed_shell() {
        let source = "> \\\u{5b}\u{5b}=]]\n> centered\n> \u{5b}\u{5b}/=]]";
        let offset = source.find("centered").expect("body");
        let segments = [
            InputSegment::text(0..offset, crate::delayed::TextOrigin::Authored),
            InputSegment::generated(GeneratedInput {
                source_range: offset..offset,
                id: SlotId::new(1),
                kind: GeneratedKind::PageLink,
                occurrence: 0,
            }),
            InputSegment::text(
                offset..source.len(),
                crate::delayed::TextOrigin::Authored,
            ),
        ];
        let tokenization = tokenize_delayed_segments(source, &segments);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(tree.elements.len() < 1000);
    }

    #[test]
    fn align_escaped_owner_direct_parse_and_salvage_candidates() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for closer_byte in 0..=8 {
            let tokenization = crate::tokenize("\u{5b}\u{5b}/=]]");
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlockEnd {
                parser.step().expect("closer");
            }
            let salvaged = align_salvage_segment(
                &mut parser,
                &BLOCK_ALIGN_CENTER,
                closer_byte,
                true,
            );
            assert!(salvaged.is_some());
        }

        for source in [
            wiki("<<=]]\n+ heading <</=]]\nafter"),
            wiki("<<=]]\n+ heading\n+ <</=]]\nafter"),
            wiki("<<=]]\n+ heading <</=]]"),
            wiki("<<>]]\n+ heading <</>]]\nafter"),
            wiki("<<==]]\n+ heading <</==]]\nafter"),
            wiki("<<=]]\n++++ heading <</=]] tail\n<</==]]"),
            wiki("<<=]]\n+ h <</=]]\n+ second\n<</=]]"),
        ] {
            let tokenization = crate::tokenize(&source);
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000);
        }
    }

    #[test]
    fn align_salvage_segment_at_closer_consumes_empty_elements() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\u{5b}\u{5b}/=]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let closer_byte = tokenization
            .tokens()
            .iter()
            .find(|token| token.token == Token::LeftBlockEnd)
            .expect("closer token")
            .span
            .start;
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("advance to closer");
        }
        let salvaged =
            align_salvage_segment(&mut parser, &BLOCK_ALIGN_CENTER, closer_byte, true);
        assert!(salvaged.is_some());
    }
}

#[cfg(test)]
mod targeted_align_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn align_literal_elements_without_trailing_newline() {
        assert!(matches!(literal_elements("abc"), Elements::Multiple(_)));
        assert!(matches!(literal_elements(""), Elements::Multiple(_)));
    }

    #[test]
    fn align_heading_closer_loop_and_salvage_sources() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}=]]\n+\u{5b}\u{5b}/=]]\nafter",
            "\u{5b}\u{5b}=]]\n+\u{5b}\u{5b}/=]]",
            "\u{5b}\u{5b}=]]\n+\u{5b}\u{5b}/=]]\nline\n\u{5b}\u{5b}/=]]\nafter",
            "\u{5b}\u{5b}=]]\n+\u{5b}\u{5b}/=]]\n+ h \u{5b}\u{5b}/=]]\nline\n\u{5b}\u{5b}/=]]\nafter",
            "\u{5b}\u{5b}=]]\n+\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}div]]\nline\n\u{5b}\u{5b}/=]]\nafter",
            "\u{5b}\u{5b}=]]\n+\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}div]]\nline\n+ h \u{5b}\u{5b}/=]]\nafter",
            "\u{5b}\u{5b}=]]\n+ \u{5b}\u{5b}/=]]\nline\n\u{5b}\u{5b}/=]]\nafter",
            "\u{5b}\u{5b}=]]\n+ \u{5b}\u{5b}/=]]\n+ h \u{5b}\u{5b}/=]]\nline\n\u{5b}\u{5b}/=]]\nafter",
            "\u{5b}\u{5b}=]]\n+\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}div]]\nline",
        ] {
            let mut processed = source.to_owned();
            crate::preprocess_for_layout(&mut processed, Layout::Wikidot);
            let tokenization = crate::tokenize(&processed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!tree.elements.is_empty(), "{source:?}");
        }
    }

    #[test]
    fn align_batch9_escaped_owner_and_heading_closer_segments() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for escaped in [
            "x\\\u{5b}\u{5b}=]]\nA\n\u{5b}\u{5b}/=]]",
            "x\\\u{5b}\u{5b}=]]\n@@y@@\n\u{5b}\u{5b}/=]]",
            "\\\u{5b}\u{5b}= ]]\nx\n\u{5b}\u{5b}/=]]",
            "\\\u{5b}\u{5b}= ]]\n@@x@@\n\u{5b}\u{5b}/=]]",
        ] {
            let opener_start = escaped.find("\u{5b}\u{5b}").expect("align opener");
            let tokenization = crate::tokenize(escaped);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::RightBlock {
                parser.step().expect("advance to right block");
            }
            let _ = parse_alignment_block(
                (
                    &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_CENTER,
                    Alignment::Center,
                ),
                &mut parser,
                "=",
                opener_start,
                false,
                false,
                true,
            );
        }
        for source in [
            "\u{5b}\u{5b}=]]\n+ heading \u{5b}\u{5b}/=]]",
            "\u{5b}\u{5b}=]]\n+ heading \u{5b}\u{5b}/=]]\n+ second",
            "\u{5b}\u{5b}=]]\n+ heading \u{5b}\u{5b}/=]]\n+ second \u{5b}\u{5b}/=]]",
            "\u{5b}\u{5b}=]]\n+ heading \u{5b}\u{5b}/=]]\n+ second \u{5b}\u{5b}/=]]\n+ third",
            "\u{5b}\u{5b}=]]\n+ \u{5b}\u{5b}/=]]\n+ \u{5b}\u{5b}/=]]\n+ x",
            "\u{5b}\u{5b}=]]\n+ \u{5b}\u{5b}/=]]\n\u{5b}\u{5b}div]]\n+ inner \u{5b}\u{5b}/=]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}=]]\n+ \u{5b}\u{5b}/=]]\n\u{5b}\u{5b}code]]\n\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}/code]]",
            "\u{5b}\u{5b}=]]\n+ h\u{5b}\u{5b}/=]]\n+ h2\u{5b}\u{5b}/=]]\ntail",
            "\u{5b}\u{5b}=]]\n+ h [!--c--]\u{5b}\u{5b}/=]]\n+ h2",
        ] {
            let mut processed = source.to_owned();
            crate::preprocess_for_layout(&mut processed, Layout::Wikidot);
            let tokenization = crate::tokenize(&processed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000, "{source:?}");
        }
    }

    #[test]
    fn align_batch21_escaped_owner_and_heading_closer_variants() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (block_rule, alignment, name, source) in [
            (
                &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_CENTER,
                Alignment::Center,
                "=",
                "x \\\u{5b}\u{5b}=]]\nA\n\u{5b}\u{5b}/=]]",
            ),
            (
                &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_CENTER,
                Alignment::Center,
                "=",
                "x \\\u{5b}\u{5b}=]]\n@@y@@\n\u{5b}\u{5b}/=]]",
            ),
            (
                &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_LEFT,
                Alignment::Left,
                "<",
                "x\\\u{5b}\u{5b}<]]\nA\n\u{5b}\u{5b}/<]]",
            ),
            (
                &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_RIGHT,
                Alignment::Right,
                ">",
                "x\\\u{5b}\u{5b}>]]\nA\n\u{5b}\u{5b}/>]]",
            ),
            (
                &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_JUSTIFY,
                Alignment::Justify,
                "==",
                "x\\\u{5b}\u{5b}==]]\nA\n\u{5b}\u{5b}/==]]",
            ),
        ] {
            let opener_start = source.find("\u{5b}\u{5b}").expect("align opener");
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::RightBlock {
                parser.step().expect("advance to right block");
            }
            let _ = parse_alignment_block(
                (block_rule, alignment),
                &mut parser,
                name,
                opener_start,
                false,
                false,
                true,
            );
        }
        for source in [
            "> \u{5b}\u{5b}=]]\n> + h \u{5b}\u{5b}/=]]\n> + h2",
            "> \u{5b}\u{5b}=]]\n> + h \u{5b}\u{5b}/=]]\n> + h2 \u{5b}\u{5b}/=]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}=]]\n+ h \u{5b}\u{5b}/=]]\n+ h2\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}<]]\n+ h \u{5b}\u{5b}/<]]\n+ h2 \u{5b}\u{5b}/<]]",
            "\u{5b}\u{5b}>]]\n+ h \u{5b}\u{5b}/>]]\n+ h2 \u{5b}\u{5b}/>]]",
            "\u{5b}\u{5b}==]]\n+ h \u{5b}\u{5b}/==]]\n+ h2 \u{5b}\u{5b}/==]]",
            "\u{5b}\u{5b}=]]\n+ h\n+ h2 \u{5b}\u{5b}/=]]\n+ h3 \u{5b}\u{5b}/=]]",
        ] {
            let mut processed = source.to_owned();
            crate::preprocess_for_layout(&mut processed, Layout::Wikidot);
            let tokenization = crate::tokenize(&processed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000, "{source:?}");
        }
    }

    #[test]
    fn parse_escaped_align_owner_literal_and_delayed_shell() {
        use crate::delayed::{
            GeneratedInput, GeneratedKind, InputSegment, SlotId, TextOrigin,
        };
        use crate::tokenizer::tokenize_delayed_segments;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let block_rule = &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_CENTER;

        let plain = "\u{5b}\u{5b}=]]\nA\n\u{5b}\u{5b}/=]]";
        let tokenization = crate::tokenize(plain);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span.start < 6 {
            parser.step().expect("advance to body");
        }
        let result = parse_escaped_align_owner(&mut parser, block_rule, plain, 0)
            .expect("escaped owner literal");
        assert!(matches!(result.item, Elements::Multiple(_)));

        let delayed = "\u{5b}\u{5b}=]]\nA\n\u{5b}\u{5b}/=]]";
        let tokenization = tokenize_delayed_segments(
            delayed,
            &[
                InputSegment::text(0..6, TextOrigin::Authored),
                InputSegment::generated(GeneratedInput {
                    source_range: 6..7,
                    id: SlotId::new(1),
                    kind: GeneratedKind::PageLink,
                    occurrence: 0,
                }),
                InputSegment::text(7..delayed.len(), TextOrigin::Authored),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span.start < 6 {
            parser.step().expect("advance to delayed body");
        }
        let result = parse_escaped_align_owner(&mut parser, block_rule, delayed, 0)
            .expect("escaped owner delayed");
        assert!(matches!(result.item, Elements::Single(Element::Delayed(_))));
    }

    #[test]
    fn consume_heading_align_segments_covers_loop_salvage_and_normal_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let block_rule = &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_CENTER;

        for (source, wikidot_center) in [
            ("", true),
            ("\nplain", true),
            ("\nline\n\u{5b}\u{5b}/=]]", true),
            ("\nline\n\u{5b}\u{5b}/=]] ", true),
            ("\nline\n\u{5b}\u{5b}/=]]", false),
            ("\n+ h \u{5b}\u{5b}/=]]\nline\n\u{5b}\u{5b}/=]]", true),
            ("\n+ h \u{5b}\u{5b}/=]]\n+ h2 \u{5b}\u{5b}/=]]", true),
            (
                "\n\u{5b}\u{5b}code]]\n\u{5b}\u{5b}/=]]\n\u{5b}\u{5b}/code]]",
                true,
            ),
            ("\n@@x\n\u{5b}\u{5b}/=]]", true),
            ("\n+ h \u{5b}\u{5b}/=]]\n", true),
            ("\n+ h \u{5b}\u{5b}/=]]\n", false),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            assert_eq!(parser.current().token, Token::InputStart);
            let _ = parser.step();
            let mut elements = Vec::new();
            let mut errors = Vec::new();
            let _ = consume_heading_align_segments(
                &mut parser,
                block_rule,
                Alignment::Center,
                wikidot_center,
                "\u{5b}\u{5b}/=]]",
                &mut elements,
                &mut errors,
            );
            assert!(elements.len() < 1000, "{source:?}");
        }

        let salvage_fail = "\n+ h \u{5b}\u{5b}/=]]\n";
        let tokenization = crate::tokenize(salvage_fail);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        assert_eq!(parser.current().token, Token::InputStart);
        let _ = parser.step();
        let mut elements = Vec::new();
        let mut errors = Vec::new();
        let _ = consume_heading_align_segments(
            &mut parser,
            block_rule,
            Alignment::Center,
            true,
            "\u{5b}\u{5b}/=]]",
            &mut elements,
            &mut errors,
        );
        assert!(elements.is_empty());

        for (source, expected_formed) in [
            ("\nline\n\u{5b}\u{5b}/=]]", false),
            ("\n+ h \u{5b}\u{5b}/>]]\n\u{5b}\u{5b}/=]]", false),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            assert_eq!(parser.current().token, Token::InputStart);
            let _ = parser.step();
            let mut elements = Vec::new();
            let mut errors = Vec::new();
            let formed = consume_heading_align_segments(
                &mut parser,
                block_rule,
                Alignment::Right,
                false,
                "\u{5b}\u{5b}/>]]",
                &mut elements,
                &mut errors,
            );
            assert_eq!(formed, expected_formed, "{source:?}");
        }
    }

    #[test]
    fn append_heading_closer_if_needed_handles_heading_and_plain_closers() {
        let source = "+ h \u{5b}\u{5b}/=]]";
        let closer = source.find("\u{5b}\u{5b}/=]]").expect("closer");
        let mut elements = vec![Element::Container(Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: crate::tree::HeadingLevel::One,
                has_toc: false,
            }),
            vec![Element::Container(Container::new(
                ContainerType::HeadingLabel,
                vec![text!("h")],
                AttributeMap::new(),
            ))],
            AttributeMap::new(),
        ))];
        append_heading_closer_if_needed(
            &mut elements,
            source,
            "\u{5b}\u{5b}/=]]",
            closer,
            false,
        );
        append_heading_closer_if_needed(
            &mut elements,
            source,
            "\u{5b}\u{5b}/=]]",
            closer,
            true,
        );
        assert!(matches!(
            elements.as_slice(),
            [Element::Container(header)]
                if matches!(
                    header.elements(),
                    [Element::Container(label)]
                        if label.ctype() == ContainerType::HeadingLabel
                            && matches!(
                                label.elements().last(),
                                Some(Element::Text(text)) if text.as_ref() == "\u{5b}\u{5b}/=]]"
                            )
                )
        ));
    }

    #[test]
    fn parse_alignment_block_reaches_escaped_owner_on_scan_blind_head() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\\\u{5b}\u{5b}=x]]\nfoo\n\u{5b}\u{5b}/=]]";
        let opener_start = 1;
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span.start < opener_start {
            parser.step().expect("advance to opener");
        }
        while parser.current().token != Token::RightBlock {
            parser.step().expect("advance to right block");
        }
        let result = parse_alignment_block(
            (
                &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_CENTER,
                Alignment::Center,
            ),
            &mut parser,
            "=",
            opener_start,
            false,
            false,
            true,
        )
        .expect("escaped scan-blind align owner succeeds");
        assert!(matches!(
            result.item,
            Elements::Multiple(ref elems)
                if elems.len() == 5
                    && matches!(&elems[0], Element::Text(t) if t.as_ref() == "\u{5b}\u{5b}=x]]")
        ));
    }

    #[test]
    fn parse_alignment_block_continues_heading_segments_after_backslash_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}=]]\n+ h \u{5b}\u{5b}/=]]\n\u{5b}\u{5b}/=]]\\",
            "\u{5b}\u{5b}=]]\n+ h \u{5b}\u{5b}/=]]\n\u{5b}\u{5b}/=]]\\\nx",
            "\u{5b}\u{5b}=]]\n+ h \u{5b}\u{5b}/=]]\n\u{5b}\u{5b}/=]]\\\nbody\n\u{5b}\u{5b}/=]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::RightBlock {
                parser.step().expect("advance to right block");
            }
            let result = parse_alignment_block(
                (
                    &crate::parsing::rule::impls::block::blocks::BLOCK_ALIGN_CENTER,
                    Alignment::Center,
                ),
                &mut parser,
                "=",
                0,
                false,
                false,
                true,
            );
            assert!(result.is_ok(), "{source:?} => {result:?}");
        }
    }
}
