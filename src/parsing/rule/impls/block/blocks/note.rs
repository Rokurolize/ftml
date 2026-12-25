/*
 * parsing/rule/impls/block/blocks/note.rs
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
    restore_crossed_li_terminated_body_break, trim_wikidot_trailing_explicit_list_break,
    unwrap_wikidot_paragraph_after_explicit_list,
    wikidot_eject_after_lost_owner_collapsible,
    wikidot_eject_note_post_list_orphan_closer, wikidot_flat_pair_for_head,
};
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::tree::{AttributeMap, ListItem, ListType, PartialElement, WikidotBlockShell};

pub const BLOCK_NOTE: BlockRule = BlockRule {
    kind: BlockKind::Note,
    name: "block-note",
    accepts_names: &["note"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn: parse_note_block,
};

fn wikidot_bare_note_head_trailing_break(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let Some(rest) = parser.full_text().inner().get(opener_start..) else {
        return false;
    };
    let Some(head) = rest.get(.."[[note]]".len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("[[note]]") {
        return false;
    }
    let after_head = &rest["[[note]]".len()..];
    let trailing = after_head
        .bytes()
        .take_while(|byte| byte.is_ascii_whitespace() && !matches!(byte, b'\n' | b'\r'))
        .count();
    trailing > 0 && matches!(after_head.as_bytes().get(trailing), Some(b'\n' | b'\r'))
}

fn wikidot_note_head_eaten_by_scored_anchor(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let Some(rest) = parser.full_text().inner().get(opener_start..) else {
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
    let after_bytes = after_nl.as_bytes();
    if after_bytes.len() >= 5
        && after_bytes[..4].eq_ignore_ascii_case(b"[[a_")
        && matches!(after_bytes[4], b']' | b' ' | b'\t')
    {
        return after_nl.to_ascii_lowercase().contains("[[/a]]");
    }
    if after_bytes.len() >= 8
        && after_bytes[..7].eq_ignore_ascii_case(b"[[span_")
        && matches!(after_bytes[7], b']' | b' ' | b'\t')
    {
        return after_nl.to_ascii_lowercase().contains("[[/span]]");
    }
    false
}

fn wikidot_crossed_note_no_li_list(
    source: &str,
    body_start_byte: usize,
    body_end_byte: usize,
) -> Option<&'static str> {
    let body = source.get(body_start_byte..body_end_byte)?;
    let trimmed_body = body.trim_start_matches([' ', '\t', '\r', '\n']);
    let (list_name, after_head) = [
        ("[[ul_]]", "ul"),
        ("[[ol_]]", "ol"),
        ("[[ul]]", "ul"),
        ("[[ol]]", "ol"),
    ]
    .into_iter()
    .find_map(|(prefix, name)| {
        trimmed_body
            .get(..prefix.len())
            .filter(|s| s.eq_ignore_ascii_case(prefix))
            .map(|_| (name, &trimmed_body[prefix.len()..]))
    })?;
    let lower_body = after_head.to_ascii_lowercase();
    if lower_body.contains("[[li]]")
        || lower_body.contains("[[li ")
        || lower_body.contains(&format!("[[/{list_name}]]"))
    {
        return None;
    }
    let after_closer = source.get(body_end_byte..)?;
    let after_li_line = after_closer.trim_start_matches([' ', '\t', '\r', '\n']);
    let rest = after_li_line
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("[[/li]]"))
        .map(|_| &after_li_line[7..])?;
    let after_list_line = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    let expected_close = format!("[[/{list_name}]]");
    after_list_line
        .get(..expected_close.len())
        .filter(|s| s.eq_ignore_ascii_case(&expected_close))?;
    Some(list_name)
}

fn wikidot_crossed_note_scored_list_name(
    source: &str,
    body_start_byte: usize,
    body_end_byte: usize,
) -> Option<&'static str> {
    let body = source.get(body_start_byte..body_end_byte)?;
    let trimmed = body.trim_start_matches([' ', '\t', '\r', '\n']);
    let (list_name, after_head) = [("[[ul_]]", "ul"), ("[[ol_]]", "ol")]
        .into_iter()
        .find_map(|(prefix, name)| {
            trimmed
                .get(..prefix.len())
                .filter(|s| s.eq_ignore_ascii_case(prefix))
                .map(|_| (name, &trimmed[prefix.len()..]))
        })?;
    let close_tag = format!("[[/{list_name}]]");
    if after_head.to_ascii_lowercase().contains(&close_tag) {
        return None;
    }
    Some(list_name)
}

fn parse_note_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing highlight block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Note doesn't allow star flag");
    assert!(!flag_score, "Note doesn't allow score flag");
    assert_block_name(&BLOCK_NOTE, name);
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && parser.wikidot_byte_on_heading_line(opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && (wikidot_bare_note_head_trailing_break(parser, opener_start)
            || wikidot_note_head_eaten_by_scored_anchor(parser, opener_start))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.in_note() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let (arguments, body_start) =
        parser.get_head_map_with_body_start(&BLOCK_NOTE, in_head)?;

    if parser.settings().layout.legacy() && !arguments.is_empty() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    // lihoist p6: a note head on a list-item line with no closer inside the
    // enclosing explicit `[[li]]` body (its pair closer is allocated
    // outside the body, or it is unclosed) stays literal text in live.
    if parser.settings().layout.legacy()
        && crate::parsing::rule::impls::line_owner::head_on_list_item_line(
            parser.full_text().inner(),
            opener_start,
        )
        && let Some(li_head) = parser.wikidot_li_collect_head()
        && let Some(body_end) = parser.wikidot_li_body_end_by_head(li_head)
        && !crate::parsing::rule::impls::line_owner::closer_for_block_in_range(
            parser,
            opener_start,
            body_end,
            "note",
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if let Some(pair) = wikidot_flat_pair_for_head(parser, opener_start)
        && pair.kind == WikidotBlockKind::Note
    {
        consume_wikidot_flat_head_break(parser, false)?;
        let shell = WikidotBlockShell::Note {
            head: opener_start,
            outer_close_eof: parser.wikidot_pair_closer_on_heading_line(&pair),
        };
        return ok!(Element::Partial(PartialElement::WikidotBlockOpen(shell)));
    }

    let head_ended_at_break = matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    );
    if !parser.start_of_line() && !head_ended_at_break {
        return Err(parser.make_err(ParseErrorKind::NotSupportedInline));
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
            || parser
                .wikidot_scan_shows_stolen_head(WikidotBlockKind::Note, opener_start)
            // d446-neighbors: a note head inside a list item body with no
            // `[[/note]]` anywhere after it stays literal on live (a6/a7/a9);
            // the legacy body path would otherwise form a div ending at the
            // item boundary. Scan-blind zoned closers still fall through.
            || (parser.wikidot_li_collect_top().is_some()
                && !parser.has_body_end_block(&BLOCK_NOTE)))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let legacy = parser.settings().layout.legacy();
    parser.set_note_flag(legacy);
    let body_start_byte = parser.current().span.start;
    let body = if legacy {
        parser.get_body_elements_with_context(&BLOCK_NOTE, legacy, body_start, None)
    } else {
        parser.get_body_elements(&BLOCK_NOTE, legacy)
    };
    parser.set_note_flag(false);
    let (mut elements, errors, paragraph_safe) = body?.into();
    let body_end_byte = parser.current().span.start;
    let crossed_no_li_list = if legacy {
        wikidot_crossed_note_no_li_list(
            parser.full_text().inner(),
            body_start_byte,
            body_end_byte,
        )
    } else {
        None
    };
    let mut ejected = Vec::new();
    if legacy {
        restore_crossed_li_terminated_body_break(parser, body_start_byte, &mut elements);
        trim_wikidot_trailing_explicit_list_break(&mut elements);
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        unwrap_wikidot_paragraph_after_explicit_list(&mut elements);
        if let Some(after) = wikidot_eject_note_post_list_orphan_closer(&mut elements) {
            ejected.extend(after);
        }
        if arguments.is_empty()
            && let Some(after) = wikidot_eject_after_lost_owner_collapsible(
                parser,
                &mut elements,
                body_start_byte,
                body_end_byte,
            )
        {
            ejected = after;
        }
    }
    let row_suffix = if legacy {
        crate::parsing::rule::impls::eject_wikidot_row_suffix(parser, &mut elements)
    } else {
        Vec::new()
    };

    let crossed_sibling_li_list = if legacy
        && crossed_no_li_list.is_none()
        && row_suffix.is_empty()
        && ejected.is_empty()
    {
        match try_consume_wikidot_crossed_ol_sibling_li(parser, "note", &elements)? {
            Some(found) => Some(found),
            None => try_consume_wikidot_crossed_li_body_tail(
                parser,
                "note",
                "[[/note]]",
                &elements,
            )?,
        }
    } else {
        None
    };

    let element = Element::Container(Container::new(
        ContainerType::Note,
        elements,
        arguments.to_attribute_map(parser.settings()),
    ));

    if let Some((sibling_elements, extra_errors)) = crossed_sibling_li_list {
        let mut errors = errors;
        errors.extend(extra_errors);
        let mut output = vec![element];
        output.extend(sibling_elements);
        return ok!(false; output, errors);
    }

    if legacy && let Some(list_name) = crossed_no_li_list {
        parser.wikidot_li_cross_clear();
        parser.set_pending_note_list_closer(false);
        if parser.current().token == Token::LineBreak {
            let _ = parser.step();
        }
        let mut output = vec![element, Element::LineBreak];
        let mut errors = errors;
        let mut li_probe = parser.clone();
        if li_probe
            .get_end_block()
            .is_ok_and(|end| end.eq_ignore_ascii_case("li"))
        {
            parser.update(&li_probe);
            output.push(text!("[[/li]]"));
            if parser.current().token == Token::LineBreak {
                let _ = parser.step();
            }
            let mut list_probe = parser.clone();
            if list_probe
                .get_end_block()
                .is_ok_and(|end| end.eq_ignore_ascii_case(list_name))
            {
                parser.update(&list_probe);
                if list_name != "ol" {
                    if parser.current().token == Token::LineBreak {
                        let _ = parser.step();
                    }
                    let mut progressed = true;
                    while progressed
                        && !matches!(
                            parser.current().token,
                            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                        )
                    {
                        let before = parser.current().span.start;
                        let consumed = crate::parsing::consume::consume(parser)?;
                        errors.extend(consumed.errors);
                        output.extend(consumed.item);
                        progressed = parser.current().span.start != before;
                    }
                } else {
                    // gtr3-ol (REFCORR352 ae05/af11; REFCORR149 i272): a
                    // vanished `[[/ol]]` in this crossed tail leaves the
                    // whole remainder in a fresh degraded bullet list,
                    // unclosed when the remainder runs to EOF; a vanished
                    // `[[/ul]]` leaves the remainder bare (the path below).
                    // An empty remainder at EOF still opens the shell as
                    // an item-less unclosed list.
                    if parser.current().token == Token::LineBreak {
                        let _ = parser.step();
                    }
                    let mut remainder: Vec<Element<'t>> = Vec::new();
                    let mut ended_at_block_start = false;
                    let mut absorbed_paragraph = false;
                    let mut progressed = true;
                    while progressed && parser.current().token != Token::InputEnd {
                        if parser.current().token == Token::ParagraphBreak {
                            // Empty remainder, then a blank line: live
                            // Wikidot still shells the first following
                            // paragraph, so step over exactly one leading
                            // paragraph break and collect that paragraph
                            // (a later break closes the shell). When a
                            // block-led line follows the break instead, no
                            // shell opens: leave the break unconsumed.
                            if remainder.is_empty() && !absorbed_paragraph {
                                let mut probe = parser.clone();
                                let _ = probe.step();
                                if probe.current().token != Token::InputEnd
                                    && probe.start_of_line()
                                    && wikidot_crossed_tail_line_starts_block(&probe)
                                {
                                    break;
                                }
                                let _ = parser.step();
                                absorbed_paragraph = true;
                                continue;
                            }
                            break;
                        }
                        if parser.current().token == Token::LineBreak {
                            remainder.push(Element::LineBreak);
                            let _ = parser.step();
                            continue;
                        }
                        if parser.start_of_line()
                            && wikidot_crossed_tail_line_starts_block(parser)
                        {
                            ended_at_block_start = true;
                            break;
                        }
                        let before = parser.current().span.start;
                        let consumed = crate::parsing::consume::consume(parser)?;
                        errors.extend(consumed.errors);
                        remainder.extend(consumed.item);
                        progressed = parser.current().span.start != before;
                    }
                    if ended_at_block_start {
                        // A break directly before a following block line is
                        // the boundary, not item content (heading-after and
                        // list-after probes keep the item break-free).
                        while matches!(remainder.last(), Some(Element::LineBreak)) {
                            remainder.pop();
                        }
                    }
                    let at_eof = parser.current().token == Token::InputEnd;
                    if remainder.is_empty() && at_eof {
                        output.push(Element::List {
                            ltype: ListType::Bullet,
                            items: Vec::new(),
                            attributes: AttributeMap::new(),
                            wikidot_explicit_block: false,
                            wikidot_marker_head_spawn: false,
                            wikidot_unclosed: true,
                        });
                    } else if !remainder.is_empty() {
                        output.push(
                            crate::parsing::consume::wikidot_crossed_ol_tail_shell(
                                remainder, at_eof,
                            ),
                        );
                    }
                }
            }
        }
        return ok!(false; output, errors);
    }

    // BRIEF-RM83 shape 3 (u2note): a crossed outer note closer plus the
    // inner list's closer canonicalize onto one line (preproc); the note
    // rule consumes the sentinel like div/collapsible (probes
    // muse-probe-rm83-u2b / u2h / u2g).
    if legacy && parser.take_wikidot_crossed_list_break_sentinel()? {
        let mut output = vec![element];
        output.extend(ejected);
        // The preprocessor keeps the sentinel only where live keeps the
        // crossed note frame's post-close break (see div.rs).
        output.push(Element::LineBreak);
        output.extend(row_suffix);
        return ok!(false; output, errors);
    }

    if legacy
        && row_suffix.is_empty()
        && ejected.is_empty()
        && parser.current().token == Token::LineBreak
        && let Some(list_name) = wikidot_crossed_note_scored_list_name(
            parser.full_text().inner(),
            body_start_byte,
            body_end_byte,
        )
    {
        let mut probe = parser.clone();
        if probe.step().is_ok()
            && probe
                .get_end_block()
                .is_ok_and(|end| end.eq_ignore_ascii_case(list_name))
        {
            parser.step()?;
        }
    }

    // In the Wikidot layout the note stays paragraph-unsafe: text following
    // the closer is a bare continuation with no fresh paragraph, exactly like
    // the generic div block.
    if row_suffix.is_empty() && ejected.is_empty() {
        ok!(paragraph_safe && !legacy; element, errors)
    } else {
        let mut output = vec![element];
        output.extend(ejected);
        output.extend(row_suffix);
        ok!(false; output, errors)
    }
}

/// Whether the token at the parser's current position (a line start)
/// opens a block-level construct that ends a crossed scored-ol tail
/// remainder. A `[[...]]` head counts only when the block it opens
/// actually forms: a head whose block never closes degrades to literal
/// text in live Wikidot (an unclosed `[[div]]` line stays inside the
/// shelled item), and inline blocks ([[span]] and kin) stay item
/// content, so a head is probed with a speculative `consume` and counts
/// only when what it consumes is not paragraph-safe.
pub(super) fn wikidot_crossed_tail_line_starts_block<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool
where
    'r: 't,
{
    match parser.current().token {
        Token::Equals
        | Token::Heading
        | Token::BulletItem
        | Token::NumberedItem
        | Token::Quote
        | Token::TripleDash
        | Token::TableColumn
        | Token::TableColumnRight
        | Token::TableColumnCenter
        | Token::TableColumnTitle => true,
        Token::LeftBlock => {
            let snapshot = parser.snapshot_shared_registries();
            let mut probe = parser.clone();
            let paragraph_safe = crate::parsing::consume::consume(&mut probe)
                .is_ok_and(|consumed| consumed.paragraph_safe);
            parser.restore_shared_registries(snapshot);
            !paragraph_safe
        }
        _ => false,
    }
}

fn consume_wikidot_li_open_head(parser: &mut Parser<'_, '_>) -> bool {
    let mut head = parser.clone();
    if head.current().token != Token::LeftBlock {
        return false;
    }
    if head.step().is_err() {
        return false;
    }
    if !head.current().slice.eq_ignore_ascii_case("li") {
        return false;
    }
    if head.step().is_err() {
        return false;
    }
    if head.current().token != Token::RightBlock {
        return false;
    }
    if head.step().is_err() {
        return false;
    }
    parser.update(&head);
    true
}

pub(super) type CrossedSiblingLiOutcome<'t> = (Vec<Element<'t>>, Vec<ParseError>);

fn wikidot_crossed_item_text(elements: &[Element<'_>], out: &mut String) {
    for element in elements {
        match element {
            Element::Text(text)
            | Element::Raw(text)
            | Element::LiteralText(text)
            | Element::AngleRaw(text) => out.push_str(text),
            Element::Container(container) => {
                wikidot_crossed_item_text(container.elements(), out);
            }
            Element::List { items, .. } => {
                for item in items {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            wikidot_crossed_item_text(elements, out);
                        }
                        ListItem::SubList { element } => {
                            wikidot_crossed_item_text(
                                std::slice::from_ref(&**element),
                                out,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn wikidot_tail_opens_align_block(before_li: &str) -> bool {
    ["[[=", "[[>", "[[<"]
        .iter()
        .any(|head| before_li.contains(head))
}

fn wikidot_source_has_table_row(source: &str) -> bool {
    source
        .lines()
        .any(|line| line.trim_start().starts_with("||"))
}

fn wikidot_crossed_item_has_literal_block_opener(
    items: &[ListItem<'_>],
    block_name: &str,
) -> bool {
    let mut text = String::new();
    if let Some(ListItem::Elements { elements, .. }) = items.last() {
        wikidot_crossed_item_text(elements, &mut text);
    }
    let lower = text.to_ascii_lowercase();
    let needle = format!("[[{}", block_name);
    lower.match_indices(needle.as_str()).any(|(start, _)| {
        matches!(
            lower[start + needle.len()..].chars().next(),
            None | Some(']' | '_' | ' ' | '\t' | '\r' | '\n' | '|')
        )
    })
}

fn note_closer_aborts_list(end: &str, block_name: &str) -> bool {
    end.eq_ignore_ascii_case("ul")
        || end.eq_ignore_ascii_case("ol")
        || end.eq_ignore_ascii_case(block_name)
}

fn probe_matches_outer_closer<'r, 't>(
    probe: &mut Parser<'r, 't>,
    block_name: &str,
) -> bool
where
    'r: 't,
{
    probe
        .get_end_block()
        .is_ok_and(|end| end.eq_ignore_ascii_case(block_name))
}

fn note_consume_made_progress(before: usize, after: usize) -> bool {
    after > before
}

pub(super) fn try_consume_wikidot_crossed_li_body_tail<'r: 't, 't>(
    parser: &mut Parser<'r, 't>,
    block_name: &'static str,
    closer_text: &'static str,
    body_elements: &[Element<'t>],
) -> Result<Option<CrossedSiblingLiOutcome<'t>>, ParseError> {
    let Some(Element::List {
        items: tail_items,
        wikidot_explicit_block: true,
        ..
    }) = body_elements.last()
    else {
        return Ok(None);
    };

    let starts_with_blank = match parser.current().token {
        Token::ParagraphBreak => true,
        Token::LineBreak => false,
        _ => return Ok(None),
    };

    // Side-effect-free raw pre-check so non-crossed blocks never speculatively
    // run `consume` on subsequent blocks.
    let source = parser.full_text().inner();
    let rest = source.get(parser.current().span.start..).unwrap_or("");
    let lower_rest = rest.to_ascii_lowercase();
    let Some(li_close_rel) = lower_rest.find("[[/li]]") else {
        return Ok(None);
    };
    let before_li = &lower_rest[..li_close_rel];
    if before_li.trim().is_empty()
        || before_li.contains("[[/")
        || before_li.contains("[[li")
        || before_li.contains("[[ul")
        || before_li.contains("[[ol")
    {
        return Ok(None);
    }
    if !starts_with_blank
        && !wikidot_crossed_item_has_literal_block_opener(tail_items, block_name)
        && !wikidot_source_has_table_row(before_li)
        && !wikidot_tail_opens_align_block(before_li)
    {
        return Ok(None);
    }
    let after_li = &lower_rest[li_close_rel + 7..];
    let Some(list_close_rel) = after_li
        .find("[[/ul]]")
        .into_iter()
        .chain(after_li.find("[[/ol]]"))
        .min()
    else {
        return Ok(None);
    };
    if after_li[..list_close_rel].contains("[[li") {
        return Ok(None);
    }
    let after_list = &after_li[list_close_rel + 7..];
    let after_list_nl = after_list
        .strip_prefix("\r\n")
        .or_else(|| after_list.strip_prefix('\n'))
        .unwrap_or(after_list);
    if !after_list_nl.starts_with(&closer_text.to_ascii_lowercase()) {
        return Ok(None);
    }

    let mut probe = parser.clone();
    probe.step()?;

    // If `[[/li]]` immediately follows the inner container close, leave it to
    // the immediate-closer paths.
    if probe.current().token == Token::LeftBlockEnd
        && probe
            .clone()
            .get_end_block()
            .is_ok_and(|end| end.eq_ignore_ascii_case("li"))
    {
        return Ok(None);
    }

    let mut errors = Vec::new();
    let mut paragraphs: Vec<Vec<Element<'t>>> = Vec::new();
    let mut current: Vec<Element<'t>> = Vec::new();
    let mut saw_li_close = false;

    while probe.current().token != Token::InputEnd {
        if probe.current().token == Token::ParagraphBreak {
            if !starts_with_blank {
                return Ok(None);
            }
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
            probe.step()?;
            continue;
        }
        if probe.current().token == Token::LeftBlockEnd {
            let mut end_probe = probe.clone();
            if let Ok(end) = end_probe.get_end_block() {
                if end.eq_ignore_ascii_case("li") {
                    probe.update(&end_probe);
                    saw_li_close = true;
                    break;
                }
                if note_closer_aborts_list(&end, block_name) {
                    return Ok(None);
                }
            }
        }
        let before = probe.current().span.start;
        let consumed = crate::parsing::consume::consume(&mut probe)?;
        errors.extend(consumed.errors);
        current.extend(consumed.item);
        if !note_consume_made_progress(before, probe.current().span.start) {
            return Ok(None);
        }
    }

    if !saw_li_close || current.is_empty() {
        return Ok(None);
    }

    let mut tail_elements: Vec<Element<'t>> = Vec::new();
    let mut saw_list_close = false;
    while probe.current().token != Token::InputEnd {
        if probe.current().token == Token::LeftBlockEnd {
            let mut end_probe = probe.clone();
            if let Ok(end) = end_probe.get_end_block() {
                if end.eq_ignore_ascii_case("ul") || end.eq_ignore_ascii_case("ol") {
                    probe.update(&end_probe);
                    saw_list_close = true;
                    break;
                }
                if end.eq_ignore_ascii_case(block_name) {
                    return Ok(None);
                }
            }
        }
        if matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            probe.step()?;
            continue;
        }
        let before = probe.current().span.start;
        let consumed = crate::parsing::consume::consume(&mut probe)?;
        errors.extend(consumed.errors);
        tail_elements.extend(consumed.item);
        if !note_consume_made_progress(before, probe.current().span.start) {
            return Ok(None);
        }
    }

    if !saw_list_close {
        return Ok(None);
    }

    let mut had_nl_before_outer_close = false;
    if probe.current().token == Token::LineBreak {
        had_nl_before_outer_close = true;
        probe.step()?;
    }
    if !probe_matches_outer_closer(&mut probe, block_name) {
        unreachable!("after_list_nl pre-check already confirmed outer closer");
    }

    parser.update(&probe);
    parser.wikidot_li_cross_clear();

    if starts_with_blank {
        let mut output = Vec::with_capacity(paragraphs.len() + 2);
        for para in paragraphs {
            if para.iter().any(|el| matches!(el, Element::Table(_))) {
                output.extend(para);
            } else {
                output.push(Element::Container(Container::new(
                    ContainerType::Paragraph,
                    para,
                    AttributeMap::new(),
                )));
            }
        }
        current.extend(tail_elements);
        let mut tail = if let Some(last_table) = current
            .iter()
            .rposition(|el| matches!(el, Element::Table(_)))
        {
            let rest = current.split_off(last_table + 1);
            output.extend(current);
            rest
        } else {
            current
        };
        if had_nl_before_outer_close
            && !tail.is_empty()
            && !matches!(tail.last(), Some(Element::LineBreak))
        {
            tail.push(text!(" "));
        }
        tail.push(Element::Text(std::borrow::Cow::Borrowed(closer_text)));
        output.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            tail,
            AttributeMap::new(),
        )));
        Ok(Some((output, errors)))
    } else {
        let mut output = Vec::with_capacity(current.len() + tail_elements.len() + 2);
        output.push(Element::LineBreak);
        output.extend(current);
        output.extend(tail_elements);
        let closer = Element::Text(std::borrow::Cow::Borrowed(closer_text));
        if output
            .last()
            .is_some_and(|element| !element.paragraph_safe())
        {
            output.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                vec![closer],
                AttributeMap::new(),
            )));
        } else {
            output.push(closer);
        }
        Ok(Some((output, errors)))
    }
}

pub(super) fn try_consume_wikidot_crossed_ol_sibling_li<'r: 't, 't>(
    parser: &mut Parser<'r, 't>,
    block_name: &'static str,
    body_elements: &[Element<'t>],
) -> Result<Option<CrossedSiblingLiOutcome<'t>>, ParseError> {
    if !matches!(
        body_elements.last(),
        Some(Element::List {
            wikidot_explicit_block: true,
            ..
        })
    ) {
        return Ok(None);
    }

    let mut probe = parser.clone();
    if !probe
        .get_end_block()
        .is_ok_and(|end| end.eq_ignore_ascii_case("li"))
    {
        return Ok(None);
    }

    let mut errors = Vec::new();
    let mut items: Vec<ListItem<'t>> = Vec::new();

    loop {
        let mut next_probe = probe.clone();
        while next_probe.current().token == Token::LineBreak {
            if next_probe.step().is_err() {
                unreachable!("note probe step on LineBreak before InputEnd");
            }
        }
        if !consume_wikidot_li_open_head(&mut next_probe) {
            break;
        }
        probe.update(&next_probe);
        let mut item_elements = Vec::new();
        let mut closed_li = false;
        while probe.current().token != Token::InputEnd {
            let mut end_probe = probe.clone();
            if end_probe
                .get_end_block()
                .is_ok_and(|end| end.eq_ignore_ascii_case("li"))
            {
                probe.update(&end_probe);
                closed_li = true;
                break;
            }
            let before = probe.current().span.start;
            let consumed = crate::parsing::consume::consume(&mut probe)?;
            errors.extend(consumed.errors);
            item_elements.extend(consumed.item);
            if !note_consume_made_progress(before, probe.current().span.start) {
                break;
            }
        }
        if !closed_li {
            return Ok(None);
        }
        items.push(ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: item_elements,
        });
    }

    let no_sibling_list_close_tail = items.is_empty()
        && probe.current().token == Token::LeftBlockEnd
        && probe.clone().get_end_block().is_ok_and(|end| {
            end.eq_ignore_ascii_case("ul") || end.eq_ignore_ascii_case("ol")
        });
    let blank_tail_without_siblings = items.is_empty()
        && (probe.current().token == Token::ParagraphBreak || no_sibling_list_close_tail);
    if items.is_empty() && !blank_tail_without_siblings {
        return Ok(None);
    }

    let mut tail_elements = Vec::new();
    let mut matched_list_close = None;
    while probe.current().token != Token::InputEnd {
        let mut end_probe = probe.clone();
        if let Ok(end) = end_probe.get_end_block()
            && (end.eq_ignore_ascii_case("ol") || end.eq_ignore_ascii_case("ul"))
        {
            let closed_ol = end.eq_ignore_ascii_case("ol");
            probe.update(&end_probe);
            matched_list_close = Some(closed_ol);
            break;
        }
        if matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            probe.step()?;
            continue;
        }
        let before = probe.current().span.start;
        let consumed = crate::parsing::consume::consume(&mut probe)?;
        errors.extend(consumed.errors);
        tail_elements.extend(consumed.item);
        if !note_consume_made_progress(before, probe.current().span.start) {
            break;
        }
    }
    let Some(closed_ol) = matched_list_close else {
        return Ok(None);
    };
    if blank_tail_without_siblings
        && !no_sibling_list_close_tail
        && tail_elements.is_empty()
    {
        return Ok(None);
    }

    if probe.current().token == Token::LineBreak {
        probe.step()?;
    }
    let mut end_probe = probe.clone();
    if !end_probe
        .get_end_block()
        .is_ok_and(|end| end.eq_ignore_ascii_case(block_name))
    {
        return Ok(None);
    }

    let closer_text = match block_name {
        "note" => "[[/note]]",
        "collapsible" => "[[/collapsible]]",
        _ => return Ok(None),
    };
    if blank_tail_without_siblings && !closed_ol && tail_elements.is_empty() {
        parser.update(&probe);
        return Ok(Some((Vec::new(), errors)));
    }
    parser.update(&end_probe);

    if blank_tail_without_siblings {
        if !closed_ol {
            tail_elements.push(text!(closer_text));
            return Ok(Some((tail_elements, errors)));
        }
        let mut none_attrs = AttributeMap::new();
        none_attrs.insert_raw(
            std::borrow::Cow::Borrowed("style"),
            std::borrow::Cow::Borrowed("list-style: none"),
        );
        tail_elements.push(Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: vec![ListItem::Elements {
                attributes: none_attrs,
                elements: vec![text!(closer_text)],
            }],
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        });
        return Ok(Some((tail_elements, errors)));
    }

    if !tail_elements.is_empty()
        && let Some(ListItem::Elements { elements, .. }) = items.last_mut()
    {
        elements.extend(tail_elements);
    }

    if !closed_ol {
        parser.update(&probe);
        return Ok(Some((
            vec![Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::new(),
                items,
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }],
            errors,
        )));
    }

    let mut none_attrs = AttributeMap::new();
    none_attrs.insert_raw(
        std::borrow::Cow::Borrowed("style"),
        std::borrow::Cow::Borrowed("list-style: none"),
    );
    items.push(ListItem::Elements {
        attributes: none_attrs,
        elements: vec![text!(closer_text)],
    });

    Ok(Some((
        vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items,
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }],
        errors,
    )))
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Token;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render(source: &str, layout: Layout) -> (String, Vec<crate::parsing::ParseError>) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        (html, errors)
    }

    #[test]
    fn wikidot_note_matches_live_pagepreview() {
        let (html, errors) = render("[[note]]\nBody text.\n[[/note]]", Layout::Wikidot);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<div class=\"wiki-note\"><p>Body text.</p></div>");

        let (html, _) = render(
            "[[note]]\n[[note]]\nB\n[[/note]]\n[[/note]]",
            Layout::Wikidot,
        );
        assert_eq!(html.matches("wiki-note").count(), 1, "{html}");
        assert!(html.contains("[[note]]"), "{html}");

        let (html, _) = render("[[note class=\"x\"]]\nB\n[[/note]]", Layout::Wikidot);
        assert!(!html.contains("wiki-note"), "{html}");

        let (html, _) = render("[[note]]\nNo close.", Layout::Wikidot);
        assert!(!html.contains("wiki-note"), "{html}");
        assert!(html.contains("[[note]]"), "{html}");
    }

    #[test]
    fn wikijump_note_uses_native_dom_and_preserves_attributes() {
        let (html, errors) = render(
            "[[note class=\"custom\" data-kind=\"example\"]]\nBody\n[[/note]]",
            Layout::Wikijump,
        );

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            r#"<p><div class="wj-note custom" data-kind="example">Body</div></p>"#,
        );
    }

    #[test]
    fn wikijump_note_rejects_inline_openers() {
        let (html, errors) = render("prefix [[note]]Body[[/note]]", Layout::Wikijump);

        assert!(
            errors.iter().any(|error| error.kind()
                == crate::parsing::ParseErrorKind::NotSupportedInline),
            "html={html}; errors={errors:#?}",
        );
        assert!(!html.contains("class=\"wj-note"), "{html}");
    }

    #[test]
    fn wikijump_nested_notes_keep_native_ownership() {
        let source = "[[note]]\nA\n[[note]]\nB\n[[/note]]\nC\n[[/note]]";
        let (html, errors) = render(source, Layout::Wikijump);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches(r#"class="wj-note""#).count(), 2, "{html}");
        assert!(!html.contains("[[note]]"), "{html}");
        assert!(!html.contains("[[/note]]"), "{html}");
    }

    #[test]
    fn wikidot_note_keeps_line_break_before_pipe_table() {
        let (html, errors) =
            render("[[note]]\nx\n[[/note]]\n|| a ||\n|| b ||", Layout::Wikidot);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><p>x</p></div><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_note_crossed_explicit_list_with_literal_li_keeps_li_closer() {
        let (html, _) = render(
            "[[note]]\n[[ul_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ul]]\n[[/note]]",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ul>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ul></div><br />\n[[/li]][[/note]]",
        );

        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n[[/note]]",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">[[/note]]\n",
        );

        let (html, _) = render(
            "[[note]]\n[[ul_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ul]]\ntail",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ul>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ul></div><br />\n[[/li]]tail",
        );

        let (html, _) = render(
            "[[note]]\n[[ul]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ul]]\n[[/note]]",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ul>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ul></div><br />\n[[/li]][[/note]]",
        );
    }

    #[test]
    fn wikidot_note_crossed_scored_ol_tail_shell_boundaries() {
        // Frozen-PHP probes of the crossed scored-ol tail: the shelled
        // remainder closes before a following paragraph, heading, or real
        // list, and keeps single line breaks as item content.
        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n[[/note]]\n\npara",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">[[/note]]</li>\n</ul><p>para</p>",
        );

        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n[[/note]]\n+ Heading",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">[[/note]]</li>\n</ul>\n<h1 id=\"toc0\"><span>Heading</span></h1>",
        );

        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n[[/note]]\n* item",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">[[/note]]</li>\n</ul>\n<ul>\n<li>item</li>\n</ul>",
        );

        // Same-line tails: no break follows the vanished list closer, so
        // the ul path steps nothing and the ol remainder starts at once.
        let (html, _) = render(
            "[[note]]\n[[ul_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ul]]tail",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ul>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ul></div><br />\n[[/li]]tail",
        );

        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]tail",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">tail\n",
        );

        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n[[/note]]\nmore text",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">[[/note]]<br />\nmore text\n",
        );
    }

    #[test]
    fn wikidot_note_crossed_scored_ol_tail_extrapolated_boundaries() {
        // Frozen-PHP probes of the extrapolated crossed-tail shapes: a blank
        // line before a heading leaves the tail unshelled, an absorbed
        // paragraph keeps a following orphan closer as item text, and a
        // line-start span renders inside the item while a formed div block
        // closes the shell before it.
        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n\n+ HEAD\n",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<h1 id=\"toc0\"><span>HEAD</span></h1>",
        );
        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n\nAAA\n[[/note]]\n",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">AAA<br />\n[[/note]]\n",
        );
        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n[[/note]]\n[[span]]y[[/span]]\n",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">[[/note]]<br />\n<span>y</span>\n",
        );
        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n[[/note]]\n[[div]]\nINNER\n[[/div]]\n",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]<br />\n[[note]]x</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">[[/note]]</li>\n</ul>\n<div><p>INNER</p></div>",
        );
    }

    #[test]
    fn wikidot_note_preserves_paragraphs_around_and_inside_scored_list() {
        let (html, _) = render(
            "[[note]]\n\n[[<]]\n[[ol_]]\n\n[[li]]\na\n\nb[[/li]]\n[[/ol]][[/<]][[/note]]",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><p>[[&lt;]]</p><ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\n[[/&lt;]]</div>",
        );
    }

    #[test]
    fn wikidot_note_crossed_scored_explicit_list_omits_spurious_post_close_break() {
        let (html, _) = render(
            "[[note]]\n[[ul_]]\n[[li_]]y[[/li]]\n[[/note]]\n[[/ul]]\n@@alpha@@",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ul>\n<li style=\"list-style: none\">[[li_]]y[[/li]]</li>\n</ul></div>\n<span style=\"white-space: pre-wrap;\">alpha</span>",
        );

        let (html, _) = render(
            "[[note]]\n[[ol_]]\n[[li_]]y[[/li]]\n[[/note]]\n[[/ol]]\n@@alpha@@",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li style=\"list-style: none\">[[li_]]y[[/li]]</li>\n</ol></div>\n<ul>\n<li style=\"list-style: none\"><span style=\"white-space: pre-wrap;\">alpha</span>\n",
        );

        let (html, _) = render(
            "[[note]]\n[[ul_]]\n[[li_]]y[[/li]]\n[[/note]]\n[[/ul]]\nalpha",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ul>\n<li style=\"list-style: none\">[[li_]]y[[/li]]</li>\n</ul></div>\nalpha",
        );
    }

    #[test]
    fn wikidot_refcorr289_827_crossed_note_sibling_li_tail() {
        let (html, _) = render(
            "[[note]]\n[[ol_]][[li]][[note]]n1[[/note]][[/li]][[li]]i2[[/li]]\n\ntail1[[/ol]]\n[[/note]]\n\npara",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li>[[note]]n1</li>\n</ol></div><ul>\n<li>i2tail1</li>\n<li style=\"list-style: none\">[[/note]]</li>\n</ul><p>para</p>",
        );

        let (html, _) = render(
            "[[note]]\n[[ol_]][[li]][[note]]n1[[/note]][[/li]][[li]]i2[[/li]][[/ol]]\n[[/note]]\n\npara",
            Layout::Wikidot,
        );
        assert_eq!(
            html,
            "<div class=\"wiki-note\"><ol>\n<li>[[note]]n1</li>\n</ol></div><ul>\n<li>i2</li>\n<li style=\"list-style: none\">[[/note]]</li>\n</ul><p>para</p>",
        );
        let (html, _) = render(
            "[[note]]\n[[span_]]sp1[[/span]]\n[[/note]]",
            Layout::Wikidot,
        );
        assert_eq!(html, "<p>[[note]]<span>sp1</span>[[/note]]</p>");
        let (html, _) = render(
            "[[collapsible show=\"+a\" hide=\"-a\"]]\n[[ol]][[li]][[collapsible show=\"+b\" hide=\"-b\"]]c1[[/collapsible]][[/li]]\n\ntail1[[/ol]]\n[[/collapsible]]\n\npara",
            Layout::Wikidot,
        );
        assert!(
            html.ends_with("tail1<ul>\n<li style=\"list-style: none\">[[/collapsible]]</li>\n</ul><p>para</p>"),
            "{html}"
        );
    }

    #[test]
    fn wikidot_crossed_outer_container_explicit_list_tails() {
        let cases = [
            (
                "note-ul-blank",
                "[[note]]\n[[ul]][[li]]a\n\n[[note]]inner[[/note]]\n\nb[[/li]][[/ul]]\n[[/note]]\n\npara",
                "<div class=\"wiki-note\"><ul>\n<li>a\n<p>[[note]]inner</p>\n</li>\n</ul></div><p>b [[/note]]</p><p>para</p>",
            ),
            (
                "note-ol-blank",
                "[[note]]\n[[ol]][[li]]a\n\n[[note]]inner[[/note]]\n\nb[[/li]][[/ol]]\n[[/note]]\n\npara",
                "<div class=\"wiki-note\"><ol>\n<li>a\n<p>[[note]]inner</p>\n</li>\n</ol></div><p>b [[/note]]</p><p>para</p>",
            ),
            (
                "align-center-ol-blank",
                "[[=]]\n[[ol]][[li]]a\n\n[[=]]inner[[/=]]\n\nb[[/li]][[/ol]]\n[[/=]]\n\npara",
                "<div style=\"text-align: center;\"><ol>\n<li>a\n<p>[[=]]inner</p>\n</li>\n</ol></div><p>b [[/=]]</p><p>para</p>",
            ),
            (
                "div-ul-multi-para-tail",
                "[[div]]\n[[ul]][[li]]a\n\n[[div]]in[[/div]]\n\nb\n\nc[[/li]]\n\ntail[[/ul]]\n[[/div]]\n\npara",
                "<div><ul>\n<li>a\n<p>[[div]]in</p>\n</li>\n</ul></div><p>b</p><p>ctail [[/div]]</p><p>para</p>",
            ),
            (
                "div-unscored-ul-immediate-li",
                "[[div]]\n[[ul]][[li]][[div]]d1[[/div]][[/li]]\n\ntail1[[/ul]]\n[[/div]]",
                "<div><ul>\n<li>[[div]]d1</li>\n</ul></div>\ntail1[[/div]]",
            ),
            (
                "div-unscored-ol-immediate-li",
                "[[div]]\n[[ol]][[li]][[div]]d1[[/div]][[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
                "<div><ol>\n<li>[[div]]d1</li>\n</ol></div>\ntail1<ul>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
            ),
            (
                "div-ol-own-closer-crossed-text-tail",
                "[[div]]\n[[ol]][[li]]A\n[[/div]]\nnext[[/li]]\n[[/ol]]\n[[/div]]\n\npara",
                "<div><ol>\n<li>A</li>\n</ol></div><br />\nnext<ul>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
            ),
            (
                "div-scored-literal-li-blank",
                "[[div_]]\n[[ol]]\n[[li_]][[div]]d[[/div]]\n\n[[/li]]\n[[/ol]]\n[[/div]]",
                "<div><ol>\n<li style=\"list-style: none\">[[li_]][[div]]d</li>\n</ol></div><p>[[/li]] [[/div]]</p>",
            ),
            (
                "div-unscored-literal-li-nl",
                "[[div]]\n[[ol]]\n[[li_]][[div]]d[[/div]]\n[[/li]]\n[[/ol]]\n[[/div]]",
                "<div><ol>\n<li style=\"list-style: none\">[[li_]][[div]]d</li>\n</ol></div><br />\n[[/li]]<ul>\n<li style=\"list-style: none\">[[/div]]\n",
            ),
        ];
        for (name, input, expected) in cases {
            let (html, _) = render(input, Layout::Wikidot);
            assert_eq!(html, expected, "case {name}");
        }
        let (coll_no_blank, _) = render(
            "[[collapsible]]\n[[ul]][[li]]a\n[[collapsible]]inner[[/collapsible]]\nb[[/li]][[/ul]]\n[[/collapsible]]\n\npara",
            Layout::Wikidot,
        );
        assert!(
            coll_no_blank
                .ends_with("</div></div></div><br />\nb[[/collapsible]]<p>para</p>"),
            "{coll_no_blank}"
        );
    }

    #[test]
    fn wikidot_crossed_item_text_collects_sublist_items() {
        use crate::tree::{AttributeMap, Element, ListItem, ListType};
        use std::borrow::Cow;

        let nested = Element::List {
            ltype: ListType::Bullet,
            items: vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: vec![Element::Text(Cow::Borrowed("b"))],
            }],
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let elements = vec![Element::List {
            ltype: ListType::Bullet,
            items: vec![
                ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: vec![Element::Text(Cow::Borrowed("a"))],
                },
                ListItem::SubList {
                    element: Box::new(nested),
                },
            ],
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        let mut text = String::new();
        super::wikidot_crossed_item_text(&elements, &mut text);
        assert_eq!(text, "ab");
    }

    #[test]
    fn wikidot_crossed_opener_search_handles_sublist_last_item() {
        use crate::tree::{AttributeMap, Element, ListItem, ListType};
        use std::borrow::Cow;

        let sublist_items = vec![ListItem::SubList {
            element: Box::new(Element::List {
                ltype: ListType::Bullet,
                items: vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: vec![Element::Text(Cow::Borrowed("[[div]]"))],
                }],
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }),
        }];
        assert!(!super::wikidot_crossed_item_has_literal_block_opener(
            &sublist_items,
            "div"
        ));
        let opener_items = vec![ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: vec![Element::Text(Cow::Borrowed("x [[div]] y"))],
        }];
        assert!(super::wikidot_crossed_item_has_literal_block_opener(
            &opener_items,
            "div"
        ));
    }

    #[test]
    fn wikidot_crossed_li_body_keeps_tables_outside_paragraph() {
        let (ds03, _) = render(
            "[[div_ class=\"colmod-block\"]]\n[[ul]][[li class=\"folded\"]][[div class=\"colmod-link-top\"]]\n[[/div]][[/div]]\n\n||~ Anomaly Class ||\n|| Astaroth ||\n[[/li]][[/ul]]\n[[/div]]\n\n[reader@example.org [[$pts$]]]",
            Layout::Wikidot,
        );
        assert!(
            ds03.contains(
                "</div><table class=\"wiki-content-table\">\n<tr>\n<th>Anomaly Class</th>\n</tr>\n<tr>\n<td>Astaroth</td>\n</tr>\n</table><p>[[/div]]</p>"
            ),
            "{ds03}"
        );

        let (para_and_text, _) = render(
            "[[div_ class=\"c\"]]\n[[ul]][[li]][[div class=\"d\"]]\n[[/div]][[/div]]\n\n|| b ||\n\nhello\n[[/li]][[/ul]]\n[[/div]]\n\ntail",
            Layout::Wikidot,
        );
        assert!(
            para_and_text.contains(
                "</div><table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n</tr>\n</table><p>hello<br />\n[[/div]]</p><p>tail</p>"
            ),
            "{para_and_text}"
        );

        let (table_then_inline, _) = render(
            "[[div_ class=\"c\"]]\n[[ul]][[li]][[div class=\"d\"]]\n[[/div]][[/div]]\n\n|| a ||\nhello[[/li]][[/ul]]\n[[/div]]\n\ntail",
            Layout::Wikidot,
        );
        assert!(
            table_then_inline.contains(
                "</div><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>hello [[/div]]</p><p>tail</p>"
            ),
            "{table_then_inline}"
        );

        let (text_no_table, _) = render(
            "[[div_ class=\"c\"]]\n[[ul]][[li]][[div class=\"d\"]]\n[[/div]][[/div]]\n\nhello\n[[/li]][[/ul]]\n[[/div]]\n\ntail",
            Layout::Wikidot,
        );
        assert!(
            text_no_table.contains("</div><p>hello<br />\n[[/div]]</p><p>tail</p>"),
            "{text_no_table}"
        );
    }
    #[test]
    fn note_head_helpers_reject_out_of_range_opener_positions() {
        use crate::parsing::Parser;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!super::wikidot_bare_note_head_trailing_break(&parser, 100));
        assert!(!super::wikidot_note_head_eaten_by_scored_anchor(
            &parser, 100
        ));
    }

    #[test]
    fn consume_wikidot_li_open_head_rejects_malformed_and_accepts_plain_li() {
        use crate::parsing::Parser;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!super::consume_wikidot_li_open_head(&mut parser));

        let tokenization = crate::tokenize("[[span]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block token");
        }
        assert!(!super::consume_wikidot_li_open_head(&mut parser));

        let tokenization = crate::tokenize("[[li]]after");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block token");
        }
        assert!(super::consume_wikidot_li_open_head(&mut parser));
        assert_eq!(parser.current().slice, "after");
    }

    #[test]
    fn crossed_li_body_tail_returns_none_on_paragraph_break_without_leading_blank() {
        use crate::parsing::Parser;
        use crate::tree::{AttributeMap, Element, ListItem, ListType};
        use std::borrow::Cow;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\nx\n\n[[/li]][[/ul]]\n[[/note]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("line break token");
        }
        let body = vec![Element::List {
            ltype: ListType::Bullet,
            items: vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: vec![Element::Text(Cow::Borrowed("[[note"))],
            }],
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        assert!(
            super::try_consume_wikidot_crossed_li_body_tail(
                &mut parser,
                "note",
                "[[/note]]",
                &body,
            )
            .expect("crossed tail result")
            .is_none()
        );
    }

    #[test]
    fn crossed_ol_sibling_li_covers_blank_tail_without_sibling_lists() {
        use crate::parsing::Parser;
        use crate::tree::{AttributeMap, Element, ListType};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let body = vec![Element::List {
            ltype: ListType::Bullet,
            items: Vec::new(),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];

        let source = "[[/li]]\n\n[[/ul]]\n[[/note]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end block token");
        }
        assert!(
            super::try_consume_wikidot_crossed_ol_sibling_li(&mut parser, "note", &body,)
                .expect("sibling result")
                .is_none()
        );

        let source = "[[/li]]\n\ntail[[/ul]]\n[[/note]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end block token");
        }
        let outcome =
            super::try_consume_wikidot_crossed_ol_sibling_li(&mut parser, "note", &body)
                .expect("sibling result")
                .expect("sibling list outcome");
        let (elements, _errors) = outcome;
        assert!(elements.iter().any(|element| matches!(
            element,
            Element::Text(text) if text.as_ref() == "[[/note]]"
        )));

        let source = "[[/li]]\n\ntail[[/ul]]\n[[/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end block token");
        }
        assert!(
            super::try_consume_wikidot_crossed_ol_sibling_li(&mut parser, "div", &body,)
                .expect("sibling result")
                .is_none()
        );
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Element, ListItem, ListType};

    fn token<'a>(
        token: Token,
        slice: &'a str,
        span: std::ops::Range<usize>,
    ) -> crate::parsing::ExtractedToken<'a> {
        crate::parsing::ExtractedToken { token, slice, span }
    }

    #[test]
    fn note_legacy_arguments_and_li_head_steps() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[note class=\"x\"]]\nbody\n[[/note]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span.start < 7 {
            parser.step().unwrap();
        }
        assert!(parse_note_block(&mut parser, "note", 0, false, false, true).is_err());

        let source = "[[li]]";
        let tokenization = crate::tokenize(source);
        for tokens in [
            vec![token(Token::LeftBlock, "[[", 0..2)],
            vec![
                token(Token::LeftBlock, "[[", 0..2),
                token(Token::Identifier, "li", 2..4),
            ],
            vec![
                token(Token::LeftBlock, "[[", 0..2),
                token(Token::Identifier, "li", 2..4),
                token(Token::RightBlock, "]]", 4..6),
            ],
        ] {
            let custom = tokenization.with_tokens(tokens);
            let mut parser = Parser::new(&custom, &page_info, &settings);
            assert!(!consume_wikidot_li_open_head(&mut parser));
        }

        let tokenization = crate::tokenize("\\\n[[/li]][[/ul]]\n[[/note]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LineBreak
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let body = vec![Element::List {
            ltype: ListType::Bullet,
            items: vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: vec![text!("[[note]]")],
            }],
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        assert!(
            try_consume_wikidot_crossed_li_body_tail(
                &mut parser,
                "note",
                "[[/note]]",
                &body,
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn note_crossed_tail_and_orphan_shapes_parse() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\n\nx\n\n[[/li]][[/ul]]\n[[/note]]",
            "[[/li]][[/ul]][[/note]]",
            "[[note]]\n* [[collapsible]]\n[[/collapsible]]tail\n[[/note]]",
            "[[note]]\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/note]]",
            "[[note]]\n[[ul_]]\n[[li]]x[[/li]]\n[[/li]]\n[[/ul]]\n[[/note]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::ParagraphBreak
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let body = vec![Element::List {
                ltype: ListType::Bullet,
                items: vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: vec![text!("[[div]]")],
                }],
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }];
            let _ = try_consume_wikidot_crossed_li_body_tail(
                &mut parser,
                "note",
                "[[/note]]",
                &body,
            );
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
    }

    #[test]
    fn note_sibling_li_loop_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let body = vec![Element::List {
            ltype: ListType::Bullet,
            items: Vec::new(),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        for source in [
            "\n\n[[/li]]\n[[/ul]]\n[[/note]]",
            "[[/li]]\n[[/ul]]\n[[/note]]",
            "[[/li]]\n[[/ul]]",
            "[[/li]]\n[[/ul]]\n[[/other]]",
            "[[/li]]\n[[/ul]]\n[[/note]]tail",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlockEnd
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let _ = try_consume_wikidot_crossed_ol_sibling_li(&mut parser, "note", &body);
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
    use crate::tree::{AttributeMap, Element, ListItem, ListType};

    fn explicit_list_body() -> Vec<Element<'static>> {
        vec![Element::List {
            ltype: ListType::Bullet,
            items: vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Vec::new(),
            }],
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }]
    }

    #[test]
    fn note_crossed_tail_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let body = explicit_list_body();
        for (source, expected_some) in [
            (
                "\n\nx\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/note]]",
                true,
            ),
            (
                "\n\nx\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}code]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/note]]\u{5b}\u{5b}/code]]",
                false,
            ),
            (
                "\n\nx\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/note]]",
                true,
            ),
            (
                "\n\n \n\nx\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/note]]",
                true,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::ParagraphBreak
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let result = try_consume_wikidot_crossed_li_body_tail(
                &mut parser,
                "note",
                "\u{5b}\u{5b}/note]]",
                &body,
            )
            .unwrap();
            assert_eq!(result.is_some(), expected_some, "{source:?}");
        }
        for source in [
            "\u{5b}\u{5b}note]]\n\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li_]]\n\u{5b}\u{5b}note]]x\u{5b}\u{5b}/note]]\n \u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/note]]",
            "\u{5b}\u{5b}note]]\n\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li_]]\n\u{5b}\u{5b}note]]x\u{5b}\u{5b}/note]]\n\u{5b}\u{5b}/li]] \u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/note]]",
            "\u{5b}\u{5b}note]]\n\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li_]]\n\u{5b}\u{5b}note]]x\u{5b}\u{5b}/note]]\n\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/note]]",
            "\u{5b}\u{5b}note]]\n\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li_]]\n\u{5b}\u{5b}note]]x\u{5b}\u{5b}/note]]\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/note]]",
            "\u{5b}\u{5b}note]]\n\u{5b}\u{5b}ol]]\n\u{5b}\u{5b}li_]]\n\u{5b}\u{5b}note]]x\u{5b}\u{5b}/note]]\n\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ol]]\u{5b}\u{5b}/note]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
    }

    #[test]
    fn note_list_abort_and_progress_helpers_cover_all_branches() {
        assert!(note_closer_aborts_list("UL", "note"));
        assert!(note_closer_aborts_list("ol", "note"));
        assert!(note_closer_aborts_list("NOTE", "note"));
        assert!(!note_closer_aborts_list("div", "note"));

        assert!(note_consume_made_progress(5, 6));
        assert!(!note_consume_made_progress(5, 5));
        assert!(!note_consume_made_progress(5, 4));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\u{5b}\u{5b}/note]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(probe_matches_outer_closer(&mut parser, "note"));

        let tokenization = crate::tokenize("\u{5b}\u{5b}/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(!probe_matches_outer_closer(&mut parser, "note"));

        let tokenization = crate::tokenize("plain");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(!probe_matches_outer_closer(&mut parser, "note"));
    }

    #[test]
    fn note_crossed_li_body_tail_rejects_nested_li_opener() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let body = explicit_list_body();
        let source = "\n\nx\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}li]]y\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\u{5b}\u{5b}/note]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let result = try_consume_wikidot_crossed_li_body_tail(
            &mut parser,
            "note",
            "\u{5b}\u{5b}/note]]",
            &body,
        )
        .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn note_batch46_non_aborting_closer_hits_false_branch() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let body = explicit_list_body();
        let source = "\n\nx y[[/li]]\n[[/ul]]\n[[/note]]";
        let base = crate::tokenize(source);
        let y_start = source.find('y').unwrap();
        let mut tokens = Vec::new();
        for tok in base.tokens() {
            if tok.span.start == y_start {
                tokens.push(crate::parsing::ExtractedToken {
                    token: Token::LeftBlockEnd,
                    slice: "[[/",
                    span: y_start..y_start,
                });
                tokens.push(crate::parsing::ExtractedToken {
                    token: Token::Identifier,
                    slice: "div",
                    span: y_start..y_start,
                });
                tokens.push(crate::parsing::ExtractedToken {
                    token: Token::RightBlock,
                    slice: "]]",
                    span: y_start..y_start + 1,
                });
                continue;
            }
            tokens.push(tok.clone());
        }
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let _ = try_consume_wikidot_crossed_li_body_tail(
            &mut parser,
            "note",
            "\u{5b}\u{5b}/note]]",
            &body,
        );
    }

    #[test]
    fn note_batch50_zero_progress_guards() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let body = explicit_list_body();
        fn inject_zw_ws<'t>(
            source: &'t str,
            marker: char,
        ) -> crate::tokenizer::Tokenization<'t> {
            let base = crate::tokenize(source);
            let pos = source.find(marker).unwrap();
            let mut tokens = Vec::new();
            for tok in base.tokens() {
                if tok.span.start == pos {
                    tokens.push(crate::parsing::ExtractedToken {
                        token: Token::Whitespace,
                        slice: "",
                        span: pos..pos,
                    });
                }
                tokens.push(tok.clone());
            }
            base.with_tokens(tokens)
        }

        let s807 = "\n\nx[[/li]]z[[/ul]]\n[[/note]]";
        let t807 = inject_zw_ws(s807, 'z');
        let mut p807 = Parser::new(&t807, &page_info, &settings);
        p807.step().unwrap();
        let r807 = try_consume_wikidot_crossed_li_body_tail(
            &mut p807,
            "note",
            "[[/note]]",
            &body,
        );
        assert!(r807.unwrap().is_none());

        let s940 = "[[/li]]\n[[li]]z[[/li]]\n[[/ul]]\n[[/note]]";
        let t940 = inject_zw_ws(s940, 'z');
        let mut p940 = Parser::new(&t940, &page_info, &settings);
        p940.step().unwrap();
        let r940 = try_consume_wikidot_crossed_ol_sibling_li(&mut p940, "note", &body);
        assert!(r940.unwrap().is_none());

        let s987 = "[[/li]]\n[[li]]a[[/li]]z[[/ul]]\n[[/note]]";
        let t987 = inject_zw_ws(s987, 'z');
        let mut p987 = Parser::new(&t987, &page_info, &settings);
        p987.step().unwrap();
        let r987 = try_consume_wikidot_crossed_ol_sibling_li(&mut p987, "note", &body);
        assert!(r987.unwrap().is_none());
    }
}
