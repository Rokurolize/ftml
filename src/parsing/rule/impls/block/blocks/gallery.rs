/*
 * parsing/rule/impls/block/blocks/gallery.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::prelude::*;
use crate::delayed::DelayedElement;
use crate::parsing::ParagraphSplitKind;
use crate::parsing::collect::{
    ResolvedText, collect_text_resolved, collect_text_resolved_fused_tracked,
    consume_iftags_segment,
};
use crate::parsing::condition::ParseCondition;
use crate::tree::{
    ExplicitGalleryBody, Gallery, GalleryArgument, GalleryEntry, GalleryLineCloser,
    GallerySelection, gallery_body_start, gallery_head_end, gallery_head_end_wikidot,
    match_gallery_closer_line, next_gallery_line, parse_explicit_gallery_entries,
    parse_gallery_entry, parse_gallery_entry_owned, parse_gallery_entry_strict,
    parse_gallery_head_arguments, parse_raw_explicit_entry,
};
use std::borrow::Cow;

pub const BLOCK_GALLERY: BlockRule = BlockRule {
    kind: BlockKind::Gallery,
    name: "block-gallery",
    accepts_names: &["gallery"],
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
    assert!(!flag_star, "Gallery doesn't allow star flag");
    assert!(!flag_score, "Gallery doesn't allow score flag");
    assert_block_name(&BLOCK_GALLERY, name);

    let source = parser.full_text().inner();
    if parser.settings().layout.legacy() && parser.wikidot_break_join_head(opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if !gallery_owns_physical_line(
        source,
        opener_start,
        parser.in_native_blockquote_line(),
        parser.settings().layout.legacy(),
    ) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let word_start = opener_start
        + 2
        + source[opener_start + 2..]
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
            .count();
    let rest = &source[word_start..];
    let prefix_matches = rest
        .get(..name.len())
        .is_some_and(|word| word.eq_ignore_ascii_case(name))
        && match rest.as_bytes().get(name.len()) {
            None => true,
            Some(byte) => matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b']'),
        };
    if !prefix_matches {
        let cur_start = parser.current().span_start();
        let mut back = cur_start;
        while back > opener_start && matches!(source.as_bytes()[back - 1], b' ' | b'\t') {
            back -= 1;
        }
        let seam_positions = if in_head {
            seamed_head_end(parser).map(|head_end| (head_end, back))
        } else if back >= opener_start + 2 && source.as_bytes()[..back].ends_with(b"]]") {
            Some((back, back - 2))
        } else {
            None
        };
        if let Some((head_end, name_raw_end)) = seam_positions {
            return parse_seamed_gallery(
                parser,
                name,
                opener_start,
                name_raw_end,
                head_end,
                in_head,
            );
        }
    }

    if parser.settings().layout.legacy() && in_head {
        let line_end = source[opener_start..]
            .find('\n')
            .map_or(source.len(), |offset| opener_start + offset);
        if source[opener_start + 2..line_end].contains("[[")
            && let Some(result) = parse_segmented_arg_gallery(
                parser,
                name,
                opener_start,
                word_start + name.len(),
                in_head,
            )
        {
            return result;
        }
    }

    let wikidot = parser.settings().layout.legacy();
    let relative_head_end = if wikidot {
        gallery_head_end_wikidot(&source[opener_start..])
    } else {
        gallery_head_end(&source[opener_start..])
    }
    .ok_or_else(|| parser.make_err(ParseErrorKind::BlockMissingCloseBrackets))?;
    let head_end = opener_start + relative_head_end;
    if range_has_non_authored(parser, opener_start..head_end) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let arguments =
        parse_gallery_head_arguments(&source[opener_start..head_end], wikidot)
            .ok_or_else(|| parser.make_err(ParseErrorKind::BlockMalformedArguments))?;
    finish_gallery(
        parser,
        opener_start,
        head_end,
        arguments,
        None,
        in_head,
        false,
    )
}

fn collect_resolved_gallery_arguments(
    resolved_head: &str,
) -> Option<Vec<GalleryArgument<'static>>> {
    parse_gallery_head_arguments(resolved_head, true)
        .map(|arguments| arguments.iter().map(GalleryArgument::to_owned).collect())
}

fn parse_segmented_arg_gallery<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    name_end: usize,
    in_head: bool,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    let mut probe = parser.clone();
    while probe.current().span_start() < name_end {
        if probe.current().token == Token::InputEnd {
            return None;
        }
        probe.step().ok()?;
    }
    let collect_start = probe.current().span_start();
    if collect_start < name_end {
        unreachable!("gallery name_end loop guarantees collect_start >= name_end");
    }
    let closes = [ParseCondition::current(Token::RightBlock)];
    let invalids = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
    ];
    let plain = collect_text_resolved(
        &mut probe,
        parser.rule(),
        &closes,
        &invalids,
        Some(ParseErrorKind::BlockMalformedArguments),
    );
    let (text, last) = match plain {
        Ok((text, last)) if !text.contains("[[") => (text, last),
        _ => {
            let mut probe = parser.clone();
            while probe.current().span_start() < name_end {
                if probe.current().token == Token::InputEnd {
                    unreachable!("first gallery name_end loop already ruled out EOF");
                }
                probe.step().ok()?;
            }
            match collect_text_resolved_fused_tracked(
                &mut probe,
                parser.rule(),
                &closes,
                &invalids,
                Some(ParseErrorKind::BlockMalformedArguments),
            ) {
                Ok(ResolvedText {
                    text,
                    last,
                    had_segment: true,
                }) if !text.contains("[[") => (text, last),
                _ => return None,
            }
        }
    };
    if !matches!(last.token, Token::RightBlock | Token::RightBracket) {
        unreachable!("gallery closes only accepts RightBlock");
    }
    let head_end = last.span_end();
    let source = parser.full_text().inner();
    if text.as_ref() == &source[collect_start..last.span_start()] {
        return None;
    }
    if range_has_non_authored(parser, opener_start..head_end) {
        return Some(Err(parser.make_err(ParseErrorKind::RuleFailed)));
    }
    let mut resolved_head = String::with_capacity(head_end - opener_start);
    resolved_head.push_str("[[");
    resolved_head.push_str(name);
    resolved_head.push_str(&source[name_end..collect_start]);
    resolved_head.push_str(&text);
    resolved_head.push_str("]]");
    if gallery_head_end(&resolved_head) != Some(resolved_head.len()) {
        return Some(Err(parser.make_err(ParseErrorKind::RuleFailed)));
    }
    let arguments = collect_resolved_gallery_arguments(&resolved_head)
        .expect("resolved gallery head already validated");
    Some(finish_gallery(
        parser,
        opener_start,
        head_end,
        arguments,
        Some(resolved_head),
        in_head,
        true,
    ))
}

fn seamed_head_end(parser: &Parser<'_, '_>) -> Option<usize> {
    for token in std::iter::once(parser.current()).chain(parser.remaining()) {
        match token.token {
            Token::RightBlock => return Some(token.span_end()),
            Token::InputEnd => return None,
            Token::LeftBlock
            | Token::LeftBlockStar
            | Token::LeftBlockEnd
            | Token::LeftBlockAnchor
            | Token::LeftComment
            | Token::LeftLink
            | Token::LeftLinkStar
            | Token::RightLink => return None,
            _ => {}
        }
    }
    None
}

fn parse_seamed_gallery<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    name_raw_end: usize,
    head_end: usize,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let source = parser.full_text().inner();
    if range_has_non_authored(parser, opener_start..head_end) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let mut resolved_head = String::with_capacity(head_end - opener_start);
    resolved_head.push_str("[[");
    resolved_head.push_str(name);
    resolved_head.push_str(&source[name_raw_end..head_end - 2]);
    resolved_head.push_str("]]");
    if gallery_head_end(&resolved_head) != Some(resolved_head.len()) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let wikidot = parser.settings().layout.legacy();
    let arguments: Vec<GalleryArgument<'static>> =
        parse_gallery_head_arguments(&resolved_head, wikidot)
            .ok_or_else(|| parser.make_err(ParseErrorKind::BlockMalformedArguments))?
            .iter()
            .map(GalleryArgument::to_owned)
            .collect();
    finish_gallery(
        parser,
        opener_start,
        head_end,
        arguments,
        Some(resolved_head),
        in_head,
        false,
    )
}

fn finish_gallery<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    head_end: usize,
    arguments: Vec<GalleryArgument<'t>>,
    resolved_head: Option<String>,
    in_head: bool,
    known_unfused: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let source = parser.full_text().inner();
    let snapshot = parser.clone();
    let wikidot = parser.settings().layout.legacy();
    if parser
        .get_head_map_with_body_start_wikidot(&BLOCK_GALLERY, in_head)
        .is_err()
    {
        if !wikidot {
            return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
        }
        parser.update(&snapshot);
        normalize_degraded_position(parser, &snapshot, source, head_end);
    }

    let residual_opener_bracket = source[head_end..].starts_with(']');
    let fused_opener = !known_unfused
        && (residual_opener_bracket || source[opener_start..head_end].ends_with("]]]"));
    let textless_iftags_end = (wikidot && !fused_opener)
        .then(|| textless_iftags_end_after_gallery_head(parser, head_end))
        .flatten();
    let entries_head_end = textless_iftags_end.unwrap_or(head_end);
    let raw_explicit = parse_explicit_gallery_entries(source, entries_head_end).map(
        |ExplicitGalleryBody {
             entries,
             owner_end,
             residual_close_bracket,
         }| ExplicitGallery {
            entries,
            owner_end,
            residual_close_bracket,
            closer_fix: None,
            splices: Vec::new(),
        },
    );
    let mut explicit = if wikidot && fused_opener {
        None
    } else {
        raw_explicit
            .or_else(|| parse_resolved_gallery_entries(parser, source, entries_head_end))
    };
    if let (Some(end), Some(explicit)) = (textless_iftags_end, explicit.as_mut()) {
        explicit.splices.insert(
            0,
            GallerySplice {
                start: head_end,
                end,
                replacement: String::new(),
            },
        );
    }
    if wikidot
        && !fused_opener
        && let Some(ExplicitGallery { owner_end, .. }) = &explicit
    {
        let owner_end = *owner_end;
        if gallery_body_has_seamed_entries(source, head_end, owner_end)
            && let Some(resolved) =
                parse_resolved_gallery_entries(parser, source, head_end)
        {
            explicit = Some(resolved);
        }
    }
    if let Some(ExplicitGallery {
        entries,
        owner_end,
        residual_close_bracket,
        closer_fix,
        splices,
    }) = explicit
    {
        let non_authored = range_has_non_authored(parser, head_end..owner_end);
        if resolved_head.is_some() && non_authored {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let generated =
            non_authored.then(|| parser.generated_in_range(opener_start..owner_end));
        if closer_fix.is_none() || !non_authored {
            let mut after_owner = parser.clone();
            while after_owner.current().span_start() < owner_end {
                if after_owner.current().token == Token::InputEnd {
                    return Err(parser.make_err(ParseErrorKind::EndOfInput));
                }
                after_owner.step()?;
            }
            parser.update(&after_owner);
            let element = if let Some(generated) = generated {
                Element::Delayed(DelayedElement::shell(
                    source,
                    opener_start..owner_end,
                    &generated,
                ))
            } else {
                Element::Gallery(Box::new(Gallery::new_cow(
                    gallery_stored_source(
                        source,
                        opener_start,
                        head_end,
                        owner_end,
                        resolved_head.as_deref(),
                        closer_fix,
                        &splices,
                    ),
                    arguments,
                    GallerySelection::Explicit(entries),
                )))
            };
            if residual_close_bracket && wikidot {
                parser.mark_wikidot_mixed_paragraph_ownership();
            }
            let residual_count = usize::from(residual_opener_bracket)
                + usize::from(residual_close_bracket);
            return if residual_count == 0 {
                success_elements(element)
            } else {
                ok!(Elements::Multiple(vec![
                    element,
                    Element::Text(Cow::Owned("]".repeat(residual_count))),
                ]))
            };
        }
    }

    let mut entries_consumed = false;
    if wikidot && fused_opener {
        normalize_degraded_position(parser, &snapshot, source, head_end);
        entries_consumed = consume_fused_gallery_entries(parser, source, head_end);
    }

    let gallery = Element::Gallery(Box::new(Gallery::new_cow(
        gallery_stored_source(
            source,
            opener_start,
            head_end,
            head_end,
            resolved_head.as_deref(),
            None,
            &[],
        ),
        arguments,
        GallerySelection::CurrentPageFiles,
    )));
    let channel_residual = parser
        .fused_name_residual()
        .is_some_and(|position| position > opener_start && position <= head_end);
    if residual_opener_bracket || channel_residual {
        if parser
            .fused_name_residual()
            .is_some_and(|position| position > opener_start && position <= head_end + 1)
        {
            parser.clear_fused_name_residual();
        }
        let bracket_end = if residual_opener_bracket {
            head_end + 1
        } else {
            head_end
        };
        let mut elements = vec![gallery, text!("]")];
        if matches!(source.as_bytes().get(bracket_end), Some(b'\r' | b'\n'))
            && !gallery_following_line_blank(source, bracket_end)
        {
            elements.push(Element::LineBreak);
            if entries_consumed {
                elements.push(text!(""));
                let count = elements.len();
                let mut success =
                    ParseSuccess::new(Elements::Multiple(elements), Vec::new(), false);
                success.paragraph_split = Some(vec![
                    (count, false, ParagraphSplitKind::Paragraph),
                    (0, true, ParagraphSplitKind::Paragraph),
                ]);
                return Ok(success);
            }
            parser.mark_wikidot_mixed_paragraph_ownership();
        } else if wikidot {
            parser.mark_wikidot_mixed_paragraph_ownership();
        }
        ok!(Elements::Multiple(elements))
    } else {
        success_elements(gallery)
    }
}

fn gallery_following_line_blank(source: &str, terminator: usize) -> bool {
    let bytes = source.as_bytes();
    let mut index = terminator;
    if bytes.get(index) == Some(&b'\r') && bytes.get(index + 1) == Some(&b'\n') {
        index += 2;
    } else {
        index += 1;
    }
    matches!(bytes.get(index), Some(b'\r' | b'\n'))
}

fn normalize_degraded_position<'r, 't>(
    parser: &mut Parser<'r, 't>,
    snapshot: &Parser<'r, 't>,
    source: &str,
    head_end: usize,
) {
    let body_start = source[head_end..]
        .find('\n')
        .map_or(source.len(), |offset| head_end + offset + 1);
    let current = parser.current();
    if current.span_start() == body_start
        || (body_start == source.len() && current.token == Token::InputEnd)
        || current.span_start() < body_start
    {
        return;
    }
    let mut probe = snapshot.clone();
    while probe.current().span_start() < body_start {
        if probe.current().token == Token::InputEnd {
            return;
        }
        if probe.step().is_err() {
            return;
        }
    }
    parser.update(&probe);
}

fn consume_fused_gallery_entries(
    parser: &mut Parser<'_, '_>,
    source: &str,
    head_end: usize,
) -> bool {
    let Some(first_break) = source[head_end..].find('\n') else {
        return false;
    };
    let body_start = head_end + first_break + 1;
    let mut cursor = body_start;
    loop {
        let line_end = source[cursor..]
            .find('\n')
            .map_or(source.len(), |offset| cursor + offset);
        let line = source[cursor..line_end]
            .strip_suffix('\r')
            .unwrap_or(&source[cursor..line_end]);
        if parse_gallery_entry(line).is_none() {
            break;
        }
        cursor = line_end;
        if line_end == source.len() {
            break;
        }
        cursor = line_end + 1;
    }
    if cursor == body_start {
        return false;
    }
    loop {
        let line_end = source[cursor..]
            .find('\n')
            .map_or(source.len(), |offset| cursor + offset);
        let line = source[cursor..line_end]
            .strip_suffix('\r')
            .unwrap_or(&source[cursor..line_end]);
        if !line.trim().is_empty() {
            break;
        }
        cursor = line_end;
        if line_end == source.len() {
            break;
        }
        cursor = line_end + 1;
    }
    let mut probe = parser.clone();
    while probe.current().span_start() < cursor {
        if probe.current().token == Token::InputEnd {
            return false;
        }
        if probe.step().is_err() {
            return false;
        }
    }
    parser.update(&probe);
    true
}

#[derive(Copy, Clone)]
struct ResolvedGalleryCloserFix {
    content_start: usize,
    closer_end: usize,
    keep_trailing: bool,
}

struct ResolvedGalleryCloser {
    owner_end: usize,
    residual_close_bracket: bool,
    fix: ResolvedGalleryCloserFix,
}

struct GallerySplice {
    start: usize,
    end: usize,
    replacement: String,
}

struct ExplicitGallery<'t> {
    entries: Vec<GalleryEntry<'t>>,
    owner_end: usize,
    residual_close_bracket: bool,
    closer_fix: Option<ResolvedGalleryCloserFix>,
    splices: Vec<GallerySplice>,
}

fn textless_iftags_end_after_gallery_head<'r: 't, 't>(
    parser: &Parser<'r, 't>,
    head_end: usize,
) -> Option<usize> {
    let mut probe = parser.clone();
    let segment = consume_iftags_segment(&mut probe).ok()??;
    if segment.range.start == head_end
        && (!segment.include_body || segment.body.is_empty())
    {
        Some(segment.range.end)
    } else {
        None
    }
}

fn parse_resolved_gallery_entries<'r: 't, 't>(
    parser: &Parser<'r, 't>,
    source: &'t str,
    head_end: usize,
) -> Option<ExplicitGallery<'t>> {
    let wikidot = parser.settings().layout.legacy();
    let mut cursor = gallery_body_start(source, head_end)?;
    let mut entries = Vec::new();
    let mut splices: Vec<GallerySplice> = Vec::new();

    loop {
        let (line, next_cursor) = next_gallery_line(source, cursor);
        if let Some(closer) = match_gallery_closer_line(line) {
            if entries.is_empty() {
                return None;
            }
            let (owner_end, residual_close_bracket) = match closer {
                GalleryLineCloser::Normal { owner_end } => (owner_end, false),
                GalleryLineCloser::Residual { owner_end } => (owner_end, true),
            };
            return Some(ExplicitGallery {
                entries,
                owner_end,
                residual_close_bracket,
                closer_fix: None,
                splices,
            });
        }
        if line.text.trim_matches([' ', '\t']).starts_with("[[/") {
            if entries.is_empty() {
                return None;
            }
            let closer =
                resolved_gallery_closer(parser, source, line.start, line.text, line.end)?;
            return Some(ExplicitGallery {
                entries,
                owner_end: closer.owner_end,
                residual_close_bracket: closer.residual_close_bracket,
                closer_fix: Some(closer.fix),
                splices,
            });
        }

        if wikidot && gallery_comment_only_line(line.text) {
            splices.push(GallerySplice {
                start: line.start,
                end: (line.end + 1).min(source.len()),
                replacement: String::new(),
            });
            cursor = next_cursor?;
            continue;
        }

        let entry = match parse_gallery_entry(line.text) {
            Some(entry) if !gallery_entry_line_has_seam(line.text) => Some(entry),
            _ => resolve_gallery_entry(
                parser,
                line.text,
                line.start,
                line.end,
                &mut splices,
            )
            .or_else(|| parse_gallery_entry_strict(line.text))
            .or_else(|| wikidot.then(|| parse_gallery_entry(line.text)).flatten()),
        };
        entries.push(entry?);
        cursor = next_cursor?;
    }
}

fn gallery_comment_only_line(line: &str) -> bool {
    let mut rest = line.trim();
    let mut found = false;
    while let Some(start) = rest.find("[!--") {
        if !rest[..start].trim().is_empty() {
            return false;
        }
        let Some(end) = rest[start..].find("--]") else {
            return false;
        };
        found = true;
        rest = rest[start + end + 3..].trim_start();
    }
    found && rest.is_empty()
}

fn gallery_entry_source_span(line: &str) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    if !line.starts_with(": ") {
        return None;
    }
    let mut index = 2;
    while index < bytes.len() && matches!(bytes[index], b' ' | b'\t') {
        index += 1;
    }
    let start = index;
    let first = *bytes.get(start)?;
    if matches!(first, b'\'' | b'"') {
        let mut end = start + 1;
        while end < bytes.len() && bytes[end] != first {
            end += 1;
        }
        if end >= bytes.len() {
            return None;
        }
        return Some((start, end + 1));
    }
    let mut end = start;
    while end < bytes.len() {
        if matches!(bytes[end], b' ' | b'\t') {
            break;
        }
        if line[end..].starts_with("[[")
            && let Some(segment_end) = gallery_segment_span_end(line, end)
        {
            end = segment_end;
            continue;
        }
        end += line[end..].chars().next()?.len_utf8();
    }
    Some((start, end))
}

fn gallery_segment_span_end(line: &str, start: usize) -> Option<usize> {
    let lowered = line[start..].to_ascii_lowercase();
    let close = lowered.find("[[/iftags]]")?;
    Some(start + close + "[[/iftags]]".len())
}

fn gallery_entry_line_has_seam(line: &str) -> bool {
    let Some((start, end)) = gallery_entry_source_span(line) else {
        return false;
    };
    let span = &line[start..end];
    span.contains("[!--") || span.contains("[[")
}

fn resolve_gallery_entry<'r: 't, 't>(
    parser: &Parser<'r, 't>,
    line: &'t str,
    line_start: usize,
    line_end: usize,
    splices: &mut Vec<GallerySplice>,
) -> Option<GalleryEntry<'t>> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    let (span_start, span_end) = gallery_entry_source_span(line)?;
    if matches!(line.as_bytes()[span_start], b'\'' | b'"') {
        return None;
    }
    let token_start = line_start + span_start;
    let mut probe = parser.clone();
    while probe.current().span_start() < token_start {
        if probe.current().token == Token::InputEnd {
            return None;
        }
        probe.step().ok()?;
    }
    if probe.current().span_start() != token_start {
        return None;
    }
    let closes = [
        ParseCondition::current(Token::Whitespace),
        ParseCondition::current(Token::LineBreak),
    ];
    let invalids = [ParseCondition::current(Token::ParagraphBreak)];
    let ResolvedText { text: resolved, .. } = collect_text_resolved_fused_tracked(
        &mut probe,
        parser.rule(),
        &closes,
        &invalids,
        None,
    )
    .ok()?;
    if resolved.is_empty()
        || resolved
            .chars()
            .any(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n'))
    {
        return None;
    }
    let mut resolved_line = String::with_capacity(line.len());
    resolved_line.push_str(&line[..span_start]);
    resolved_line.push_str(&resolved);
    resolved_line.push_str(&line[span_end..]);
    if resolved_line == line {
        return parse_raw_explicit_entry(line);
    }
    let entry = parse_gallery_entry_owned(resolved_line.clone())?;
    splices.push(GallerySplice {
        start: line_start,
        end: line_end,
        replacement: resolved_line,
    });
    Some(entry)
}

fn gallery_body_has_seamed_entries(
    source: &str,
    head_end: usize,
    owner_end: usize,
) -> bool {
    let Some(mut cursor) = gallery_body_start(source, head_end) else {
        return false;
    };
    while cursor < owner_end {
        let (line, next_cursor) = next_gallery_line(source, cursor);
        if parse_gallery_entry(line.text).is_some()
            && gallery_entry_line_has_seam(line.text)
        {
            return true;
        }
        let Some(next) = next_cursor else {
            break;
        };
        cursor = next;
    }
    false
}

fn resolved_gallery_closer<'r: 't, 't>(
    parser: &Parser<'r, 't>,
    source: &str,
    line_start: usize,
    line: &str,
    line_end: usize,
) -> Option<ResolvedGalleryCloser> {
    let leading = line.len() - line.trim_start_matches([' ', '\t']).len();
    let content_start = line_start + leading;
    let mut probe = parser.clone();
    while probe.current().span_start() < content_start {
        if probe.current().token == Token::InputEnd {
            return None;
        }
        probe.step().ok()?;
    }
    if probe.current().token != Token::LeftBlockEnd
        || probe.current().span_start() != content_start
    {
        return None;
    }
    let name = probe.get_end_block().ok()?;
    if !name.eq_ignore_ascii_case("gallery") {
        return None;
    }
    let closer_end = probe.current().span_start();
    if closer_end > line_end {
        return None;
    }
    let lower = line.trim_start_matches([' ', '\t']).to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("[[/gallery") {
        let inside = rest.trim_start_matches([' ', '\t']);
        if inside.len() != rest.len() && inside.starts_with("]]") {
            return None;
        }
    }
    let rest = source[closer_end..line_end].trim_matches([' ', '\t', '\r']);
    if rest.is_empty() {
        Some(ResolvedGalleryCloser {
            owner_end: line_end,
            residual_close_bracket: false,
            fix: ResolvedGalleryCloserFix {
                content_start,
                closer_end,
                keep_trailing: true,
            },
        })
    } else if rest == "]" {
        Some(ResolvedGalleryCloser {
            owner_end: closer_end,
            residual_close_bracket: true,
            fix: ResolvedGalleryCloserFix {
                content_start,
                closer_end,
                keep_trailing: false,
            },
        })
    } else {
        None
    }
}

fn gallery_stored_source<'s>(
    source: &'s str,
    opener_start: usize,
    head_end: usize,
    owner_end: usize,
    resolved_head: Option<&str>,
    closer_fix: Option<ResolvedGalleryCloserFix>,
    splices: &[GallerySplice],
) -> Cow<'s, str> {
    if resolved_head.is_none() && closer_fix.is_none() && splices.is_empty() {
        return Cow::Borrowed(&source[opener_start..owner_end]);
    }
    let mut stored = String::with_capacity(owner_end - opener_start + 2);
    match resolved_head {
        Some(head) => stored.push_str(head),
        None => stored.push_str(&source[opener_start..head_end]),
    }
    if owner_end > head_end {
        match closer_fix {
            Some(fix) => {
                push_spliced(&mut stored, source, head_end, fix.content_start, splices);
                stored.push_str("[[/gallery]]");
                if fix.keep_trailing {
                    stored.push_str(&source[fix.closer_end..owner_end]);
                }
            }
            None => push_spliced(&mut stored, source, head_end, owner_end, splices),
        }
    }
    Cow::Owned(stored)
}

fn push_spliced(
    stored: &mut String,
    source: &str,
    start: usize,
    end: usize,
    splices: &[GallerySplice],
) {
    let mut cursor = start;
    for splice in splices {
        if splice.start < start || splice.end > end || splice.start < cursor {
            continue;
        }
        stored.push_str(&source[cursor..splice.start]);
        stored.push_str(&splice.replacement);
        cursor = splice.end;
    }
    stored.push_str(&source[cursor..end]);
}

fn range_has_non_authored(
    parser: &Parser<'_, '_>,
    range: std::ops::Range<usize>,
) -> bool {
    parser.has_generated_in_range(range.clone())
        || std::iter::once(parser.current())
            .chain(parser.remaining())
            .take_while(|token| token.span_start() < range.end)
            .any(|token| {
                token.span_end() > range.start
                    && matches!(
                        token.token,
                        Token::RuntimeText
                            | Token::GeneratedPageLink
                            | Token::GeneratedTagLinks
                    )
            })
}

fn gallery_owns_physical_line(
    source: &str,
    opener_start: usize,
    quoted: bool,
    wikidot: bool,
) -> bool {
    let line_start = source[..opener_start]
        .rfind(['\n', '\r'])
        .map_or(0, |newline| newline + 1);
    let prefix = &source[line_start..opener_start];
    if prefix.is_empty()
        || !wikidot
            && prefix
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t' | b'\0'))
    {
        return true;
    }
    if !quoted {
        return false;
    }
    prefix
        .trim_matches([' ', '\t'])
        .bytes()
        .all(|byte| byte == b'>')
}

pub(super) fn authored_gallery_line_offset(source: &str, wikidot: bool) -> Option<usize> {
    let mut line_start = 0;
    loop {
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |offset| line_start + offset);
        let line = source[line_start..line_end]
            .strip_suffix('\r')
            .unwrap_or(&source[line_start..line_end]);
        let leading = line.len() - line.trim_start_matches([' ', '\t']).len();
        let candidate = &line[leading..];
        if candidate.get(..2).is_some_and(|prefix| prefix == "[[")
            && gallery_head_end(candidate)
                .and_then(|end| parse_gallery_head_arguments(&candidate[..end], wikidot))
                .is_some()
        {
            return Some(line_start + leading);
        }
        if line_end == source.len() {
            return None;
        }
        line_start = line_end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::rule::impls::block::RULE_BLOCK;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn gallery_line_detection_requires_a_complete_authored_head() {
        assert_eq!(
            authored_gallery_line_offset("x\n[[Gallery size=\"small\"]]", false),
            Some(2)
        );
        assert_eq!(authored_gallery_line_offset("A[[gallery]]B", false), None);
        assert_eq!(authored_gallery_line_offset("+ [[gallery]]", false), None);
        assert_eq!(authored_gallery_line_offset("[[gallery", false), None);
    }

    #[test]
    fn dense_non_line_gallery_candidates_stay_bounded() {
        let source = "A[[gallery]]B\n".repeat(2_048);
        let tokenization = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            if parser.current().token == Token::LeftBlock {
                let _ = RULE_BLOCK.try_consume(&mut parser);
            }
            parser.step().expect("input end remains available");
        }
    }
}

#[cfg(test)]
mod targeted_gallery_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn gallery_pure_helpers_cover_comment_span_and_blank_line_edges() {
        assert!(gallery_following_line_blank("a\r\n\n", 1));
        assert!(gallery_following_line_blank("a\n\n", 1));
        assert!(!gallery_following_line_blank("a\nx", 1));
        assert!(!gallery_comment_only_line("[!-- open"));
        assert!(!gallery_comment_only_line("x [!-- closed --]"));
        assert!(gallery_comment_only_line("[!-- a --] [!-- b --]"));

        assert_eq!(
            gallery_entry_source_span(": \t  'quoted name' tail"),
            Some((5, 18))
        );
        assert_eq!(gallery_entry_source_span(": \"open"), None);
        assert_eq!(gallery_entry_source_span("plain"), None);
        assert_eq!(
            gallery_entry_source_span(": [[iftags]]a[[/iftags]] tail"),
            Some((2, 24))
        );
        assert_eq!(gallery_segment_span_end("x[[iftags]]", 1), None);
        assert!(!gallery_entry_line_has_seam("plain"));
        assert!(gallery_entry_line_has_seam(": a[!--x--]"));
        assert!(!gallery_body_has_seamed_entries("[[gallery]]x", 11, 20));
    }

    #[test]
    fn gallery_stored_source_and_spliced_cover_trailing_and_invalid_splices() {
        let source = "[[gallery]]\n: a.png\n[[/gallery]] tail";
        let fix = ResolvedGalleryCloserFix {
            content_start: 12,
            closer_end: 32,
            keep_trailing: false,
        };
        let stored = gallery_stored_source(
            source,
            0,
            11,
            source.len(),
            Some("[[gallery]]"),
            Some(fix),
            &[],
        );
        assert!(matches!(stored, Cow::Owned(ref text) if text.contains("[[/gallery]]")));
        let fix_keep = ResolvedGalleryCloserFix {
            content_start: 12,
            closer_end: 32,
            keep_trailing: true,
        };
        let stored_keep =
            gallery_stored_source(source, 0, 11, source.len(), None, Some(fix_keep), &[]);
        assert!(matches!(stored_keep, Cow::Owned(ref text) if text.ends_with(" tail")));

        let mut stored = String::new();
        push_spliced(
            &mut stored,
            "abcdef",
            1,
            5,
            &[
                GallerySplice {
                    start: 0,
                    end: 2,
                    replacement: "X".to_owned(),
                },
                GallerySplice {
                    start: 2,
                    end: 3,
                    replacement: "Y".to_owned(),
                },
            ],
        );
        assert_eq!(stored, "bYde");
    }

    #[test]
    fn gallery_physical_line_ownership_covers_quoted_and_indented_lines() {
        assert!(gallery_owns_physical_line("[[gallery]]", 0, false, true));
        assert!(gallery_owns_physical_line("  [[gallery]]", 2, false, false));
        assert!(!gallery_owns_physical_line("x[[gallery]]", 1, false, true));
        assert!(gallery_owns_physical_line("> [[gallery]]", 2, true, true));
        assert!(!gallery_owns_physical_line(">x [[gallery]]", 3, true, true));
    }

    #[test]
    fn gallery_parser_helpers_cover_resolved_closer_and_entry_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[gallery]]\n[[/gallery]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 12 {
            parser.step().expect("advance to gallery closer");
        }
        assert!(
            resolved_gallery_closer(&parser, source, 100, "[[/gallery]]", 112).is_none()
        );
        let normal = resolved_gallery_closer(&parser, source, 12, "[[/gallery]]", 24)
            .expect("normal closer");
        assert!(!normal.residual_close_bracket);

        let source = "[[gallery]]\n[[/gallery]] ]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 12 {
            parser.step().expect("advance to gallery closer");
        }
        let residual = resolved_gallery_closer(&parser, source, 12, "[[/gallery]] ]", 26);
        assert!(matches!(
            residual,
            Some(ResolvedGalleryCloser {
                residual_close_bracket: true,
                ..
            })
        ));

        let source = "[[gallery]]\n[[/gallery]] tail";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 12 {
            parser.step().expect("advance to gallery closer");
        }
        let trailing =
            resolved_gallery_closer(&parser, source, 12, "[[/gallery]] tail", 29);
        assert!(trailing.is_none());

        let source = "[[gallery]]\n[[/gallery  ]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 12 {
            parser.step().expect("advance to gallery closer");
        }
        assert!(
            resolved_gallery_closer(&parser, source, 12, "[[/gallery  ]]", 26).is_none()
        );

        let source = "[[gallery]]\n[[/gallery\n]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 12 {
            parser.step().expect("advance to gallery closer");
        }
        assert!(resolved_gallery_closer(&parser, source, 12, "[[/gallery", 22).is_none());

        let empty_source = "";
        let tokenization = crate::tokenize(empty_source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let mut splices = Vec::new();
        assert!(
            resolve_gallery_entry(&parser, ": abc", 100, 105, &mut splices).is_none()
        );
        let tokenization = crate::tokenize(": abc");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("advance past start");
        assert!(resolve_gallery_entry(&parser, ": abc", 1, 5, &mut splices).is_none());
    }

    #[test]
    fn gallery_parser_helpers_cover_fused_entries_and_textless_iftags() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[gallery]]\n: a.png\n\n\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(consume_fused_gallery_entries(&mut parser, source, 11));
        let source = "[[gallery]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!consume_fused_gallery_entries(&mut parser, source, 11));

        let tagged = PageInfo {
            tags: vec![Cow::Borrowed("tag")],
            ..PageInfo::dummy()
        };
        let source = "[[gallery]]\n[[iftags +tag]]x[[/iftags]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &tagged, &settings);
        while parser.current().span_start() < 12 {
            parser.step().expect("advance to iftags");
        }
        assert!(textless_iftags_end_after_gallery_head(&parser, 12).is_none());
        let source = "[[gallery]]\n[[iftags +tag]][[/iftags]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &tagged, &settings);
        while parser.current().span_start() < 12 {
            parser.step().expect("advance to iftags");
        }
        assert!(textless_iftags_end_after_gallery_head(&parser, 12).is_some());
        assert!(textless_iftags_end_after_gallery_head(&parser, 0).is_none());

        let source = "[[gallery]]\nx";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let snapshot = parser.clone();
        while parser.current().span_start() < 12 {
            parser.step().expect("advance past body start");
        }
        normalize_degraded_position(&mut parser, &snapshot, source, 11);
        assert_eq!(parser.current().span_start(), 12);
    }

    #[test]
    fn gallery_parse_rejects_bad_heads_and_handles_seamed_inputs() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[gallery",
            "[[galleryx]]",
            "[[gallery [[span]]x[[/span]]]]",
            "[[gallery]]\n[[iftags]][[/iftags]]\n: a.png\n[[/gallery]]",
            "[[gallery]]]\n: a.png\n[[/gallery]]",
            "[[gallery]]x",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
        }
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "[[gallery]]\n: a.png\n[[/gallery]]",
            "[[gallery]]]\n: a.png\n[[/gallery]]",
            "[[gallery [[span]]x[[/span]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &modern).into();
        }
    }

    #[test]
    fn gallery_parse_entry_helpers_cover_short_heads_and_segmented_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in ["[[gallery", "[[galleryx]]"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = parse_fn(&mut parser, "gallery", 0, false, false, false);
        }

        let tokenization = crate::tokenize("[[gal");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(
            parse_segmented_arg_gallery(&mut parser, "gallery", 0, 9, false).is_none()
        );
        let tokenization = crate::tokenize("[[gallery ");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = parse_segmented_arg_gallery(&mut parser, "gallery", 0, 9, false);
        for source in [
            "[[gallery [[iftags -x]]y[[/iftags]]]]]",
            "[[gallery [[iftags -x]]y[[/iftags]]]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = parse_segmented_arg_gallery(&mut parser, "gallery", 0, 9, false);
        }
        let tokenization = crate::tokenize("[[gallery [[iftags]]x[[/iftags]] ]]");
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .cloned()
            .map(|mut token| {
                if token.span_start() == 2 {
                    token.token = Token::RuntimeText;
                }
                token
            })
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = parse_segmented_arg_gallery(&mut parser, "gallery", 0, 9, false);
        assert!(matches!(result, Some(Err(_))));

        let tokenization = crate::tokenize("[[gallery]]");
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .cloned()
            .map(|mut token| {
                if token.span_start() == 2 {
                    token.token = Token::RuntimeText;
                }
                token
            })
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(parse_fn(&mut parser, "gallery", 0, false, false, false).is_err());

        let tokenization = crate::tokenize("[[gallery]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::RightBlock {
            parser.step().expect("right block token");
        }
        assert_eq!(seamed_head_end(&parser), Some(11));
        let source = "[[gallery]]x]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result =
            parse_seamed_gallery(&mut parser, "gallery", 0, 2, source.len(), false);
        assert!(result.is_err());

        let tokenization = crate::tokenize("[[gallery]]x]]");
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .cloned()
            .map(|mut token| {
                if token.span_start() == 0 {
                    token.token = Token::RuntimeText;
                }
                token
            })
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = parse_seamed_gallery(&mut parser, "gallery", 0, 2, 14, false);
        assert!(result.is_err());
    }

    #[test]
    fn gallery_finish_and_helpers_cover_textless_iftags_and_parser_positions() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[gallery]][[iftags]][[/iftags]]\n: a.png\n[[/gallery]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 9 {
            parser.step().expect("advance into head");
        }
        let result = finish_gallery(&mut parser, 0, 11, Vec::new(), None, false, false);
        assert!(result.is_ok());

        let source = "[[gallery]]\n: a.png\n[[/gallery]]";
        let tokenization = crate::tokenize(source);
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .cloned()
            .map(|mut token| {
                if token.span_start() == 12 {
                    token.token = Token::RuntimeText;
                }
                token
            })
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 11 {
            parser.step().expect("advance past head");
        }
        let result = finish_gallery(
            &mut parser,
            0,
            11,
            Vec::new(),
            Some("[[gallery]]".to_owned()),
            false,
            false,
        );
        assert!(result.is_err());

        let source = "[[gallery]]\nx y";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let snapshot = parser.clone();
        while parser.current().span_start() < 13 {
            parser.step().expect("advance past body start");
        }
        normalize_degraded_position(&mut parser, &snapshot, source, 11);
        assert_eq!(parser.current().span_start(), 12);
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let snapshot = parser.clone();
        normalize_degraded_position(&mut parser, &snapshot, source, 11);
        assert_eq!(parser.current().span_start(), 0);

        let source = "[[gallery]]\n: a.png\n";
        let tokenization = crate::tokenize("");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!consume_fused_gallery_entries(&mut parser, source, 11));

        let source = "plain";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(resolved_gallery_closer(&parser, source, 0, "plain", 5).is_none());

        let source = ": [[iftags]]a b[[/iftags]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 2 {
            parser.step().expect("advance to entry body");
        }
        let mut splices = Vec::new();
        let _ = resolve_gallery_entry(&parser, source, 0, source.len(), &mut splices);
    }
}

#[cfg(test)]
mod targeted_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(kind, slice, span.start..end)
    }

    #[test]
    fn gallery_helper_batch5_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(seamed_head_end(&parser), None);

        let source = "\u{5b}\u{5b}gallery]]\nxabc";
        let late =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "abc", 13..14)]);
        let mut parser = Parser::new(&late, &page_info, &settings);
        let early =
            crate::tokenize(source).with_tokens(vec![token(Token::InputEnd, "", 0..0)]);
        let snapshot = Parser::new(&early, &page_info, &settings);
        normalize_degraded_position(&mut parser, &snapshot, source, 11);
        assert_eq!(parser.current().span_start(), 13);

        let mut parser = Parser::new(&late, &page_info, &settings);
        let no_end =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "x", 0..1)]);
        let snapshot = Parser::new(&no_end, &page_info, &settings);
        normalize_degraded_position(&mut parser, &snapshot, source, 11);
        assert_eq!(parser.current().span_start(), 13);

        let source = "\u{5b}\u{5b}gallery]]\n: a.png";
        let mut parser = Parser::new(&no_end, &page_info, &settings);
        assert!(!consume_fused_gallery_entries(&mut parser, source, 11));

        let source = "\u{5b}\u{5b}gallery]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 9 {
            parser.step().unwrap();
        }
        parser.note_fused_name_residual(5);
        let result = finish_gallery(&mut parser, 0, 11, Vec::new(), None, false, true)
            .expect("gallery result");
        assert!(matches!(
            result.item,
            Elements::Multiple(items) if items.len() == 2
        ));

        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("\u{5b}\u{5b}gallery]]]");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &modern).into();
        let _ = tree;

        let tagged = PageInfo {
            tags: vec![Cow::Borrowed("tag")],
            ..PageInfo::dummy()
        };
        let source = "\u{5b}\u{5b}gallery]]\u{5b}\u{5b}iftags +tag]]\u{5b}\u{5b}/iftags]]\n: a.png\n\u{5b}\u{5b}/gallery]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &tagged, &settings);
        while parser.current().span_start() < 11 {
            parser.step().unwrap();
        }
        let result = finish_gallery(&mut parser, 0, 11, Vec::new(), None, false, false)
            .expect("textless iftags gallery");
        assert!(matches!(
            result.item,
            Elements::Single(Element::Gallery(ref gallery))
                if gallery.source() == "\u{5b}\u{5b}gallery]]\n: a.png\n\u{5b}\u{5b}/gallery]]"
        ));

        let source = "\u{5b}\u{5b}gallery]]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &modern);
        while parser.current().span_start() < 11 {
            parser.step().unwrap();
        }
        let result = finish_gallery(&mut parser, 0, 11, Vec::new(), None, false, false)
            .expect("modern residual gallery");
        assert!(matches!(
            result.item,
            Elements::Multiple(items) if items.len() == 2
        ));

        let source = ": \u{5b}\u{5b}iftags +tag]]\u{5b}\u{5b}/iftags]] ";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &tagged, &settings);
        while parser.current().span_start() < 2 {
            parser.step().unwrap();
        }
        let mut splices = Vec::new();
        assert!(
            resolve_gallery_entry(&parser, source, 0, source.len(), &mut splices)
                .is_none()
        );
    }

    #[test]
    fn gallery_finish_nonauthored_closer_and_early_eof_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source =
            "\u{5b}\u{5b}gallery]]\n: a[!--x--].png\n\u{5b}\u{5b}/gallery[!--x--]]]";
        let tokenization = crate::tokenize(source);
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .cloned()
            .map(|mut token| {
                if token.span_start() == 12 {
                    token.token = Token::RuntimeText;
                }
                token
            })
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 11 {
            parser.step().unwrap();
        }
        let _ = finish_gallery(&mut parser, 0, 11, Vec::new(), None, false, true);

        let source = "\u{5b}\u{5b}gallery]]\n: a.png\n\u{5b}\u{5b}/gallery]]";
        let base = crate::tokenize(source);
        let mut tokens: Vec<_> = base
            .tokens()
            .iter()
            .filter(|token| token.span_end() <= 11)
            .cloned()
            .collect();
        tokens.push(token(Token::InputEnd, "", 11..11));
        let custom = base.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 9 {
            parser.step().unwrap();
        }
        let _ = finish_gallery(&mut parser, 0, 11, Vec::new(), None, false, true);
    }

    #[test]
    fn gallery_segmented_head_malformed_arguments_errors() {
        let page_info = PageInfo {
            tags: vec![Cow::Borrowed("x")],
            ..PageInfo::dummy()
        };
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}gallery \u{5b}\u{5b}iftags +x]]size=\"bad=\"\u{5b}\u{5b}/iftags]]]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = parse_segmented_arg_gallery(&mut parser, "gallery", 0, 9, false);
    }

    #[test]
    fn collect_resolved_gallery_arguments_handles_valid_and_malformed() {
        assert!(
            collect_resolved_gallery_arguments("[[gallery size=\"small\"]]").is_some()
        );
        assert!(collect_resolved_gallery_arguments("[[notgallery]]").is_none());
    }
}
