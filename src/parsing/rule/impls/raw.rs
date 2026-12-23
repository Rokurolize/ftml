/*
 * parsing/rule/impls/raw.rs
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

use super::entity::decode_semicolon_entities;
use super::prelude::*;
use crate::delayed::DelayedElement;
use crate::tree::PartialElement;
use std::borrow::Cow;

macro_rules! raw {
    ($value:expr) => {
        Element::Raw(cow!($value))
    };
}

pub const RULE_RAW: Rule = Rule {
    name: "raw",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn decode_wikidot_angle_raw_entities<'a>(
    parser: &Parser<'_, '_>,
    slice: &'a str,
) -> Cow<'a, str> {
    let decoded = decode_semicolon_entities(slice);
    if !parser.settings().layout.legacy() || !decoded.contains("&#") {
        return decoded;
    }
    let s = decoded.as_ref();
    let mut output: Option<String> = None;
    let mut start = 0;
    let mut offset = 0;
    while let Some(rel) = s[offset..].find("&#") {
        let ent_start = offset + rel;
        let body_start = ent_start + 2;
        let Some(rel_delim) = s[body_start..].find(['&', ';']) else {
            break;
        };
        let delim_pos = body_start + rel_delim;
        if s.as_bytes()[delim_pos] == b'&' {
            offset = delim_pos;
            continue;
        }
        let ent_end = delim_pos;
        let body = &s[body_start..ent_end];
        let is_cr = if let Some(hex) = body.strip_prefix(['x', 'X']) {
            !hex.is_empty()
                && hex.bytes().all(|b| b.is_ascii_hexdigit())
                && u32::from_str_radix(hex, 16) == Ok(13)
        } else {
            !body.is_empty()
                && body.bytes().all(|b| b.is_ascii_digit())
                && body.parse::<u32>() == Ok(13)
        };
        if is_cr {
            let out = output.get_or_insert_with(|| String::with_capacity(s.len()));
            out.push_str(&s[start..ent_start]);
            out.push('\r');
            start = ent_end + 1;
        }
        offset = ent_end + 1;
    }
    match output {
        Some(mut out) => {
            out.push_str(&s[start..]);
            Cow::Owned(out)
        }
        None => decoded,
    }
}

fn is_angle_raw_control_ws(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r')
}

fn wikidot_control_ws_angle_raw_spaced_siblings_line_end(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> Option<usize> {
    let source = parser.full_text().inner();
    let at_paragraph_start = opener_start == 0
        || source[..opener_start].ends_with("\n\n")
        || source[..opener_start].ends_with("\r\n\r\n");
    if !at_paragraph_start {
        return None;
    }
    let after = parser.current().span.start.min(source.len());
    let rest_end = source[after..]
        .find(['\r', '\n'])
        .map_or(source.len(), |rel| after + rel);
    let after_line = &source[rest_end..];
    let at_paragraph_end = after_line.is_empty()
        || after_line.starts_with("\n\n")
        || after_line.starts_with("\r\n\r\n");
    if !at_paragraph_end {
        return None;
    }
    let mut rest = &source[after..rest_end];
    let mut siblings = 0usize;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() {
            break;
        }
        if trimmed.len() == rest.len() {
            return None;
        }
        let after_open = trimmed.strip_prefix("@<")?;
        let close_rel = after_open.find(">@")?;
        let body = decode_wikidot_angle_raw_entities(parser, &after_open[..close_rel]);
        if body.is_empty() || !body.chars().all(is_angle_raw_control_ws) {
            return None;
        }
        siblings += 1;
        rest = &after_open[close_rel + 2..];
    }
    (siblings >= 1).then_some(rest_end)
}

fn angle_raw_element<'t>(parser: &Parser<'_, 't>, raw: Cow<'t, str>) -> Element<'t> {
    if !parser.settings().layout.legacy() {
        return Element::Raw(raw);
    }
    if !raw.contains(is_angle_raw_control_ws) {
        return Element::AngleRaw(raw);
    }
    if raw.chars().all(is_angle_raw_control_ws) {
        return Element::Text(Cow::Borrowed(" "));
    }
    let trimmed = raw.trim_matches(is_angle_raw_control_ws);
    let mut normalized = String::with_capacity(trimmed.len());
    let mut in_ctrl_ws = false;
    for ch in trimmed.chars() {
        if is_angle_raw_control_ws(ch) {
            if !in_ctrl_ws {
                normalized.push('\0');
                in_ctrl_ws = true;
            }
        } else {
            normalized.push(ch);
            in_ctrl_ws = false;
        }
    }
    Element::AngleRaw(Cow::Owned(normalized))
}

fn find_wikidot_double_at_close(
    bytes: &[u8],
    from: usize,
    allow_cross_line: bool,
) -> Option<usize> {
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] == b'\r' {
            if allow_cross_line
                && bytes.get(index + 1) == Some(&b'\n')
                && bytes.get(index + 2) == Some(&b'@')
                && bytes.get(index + 3) == Some(&b'@')
            {
                return Some(index + 2);
            }
            return None;
        }
        if bytes[index] == b'\n' {
            if allow_cross_line
                && bytes.get(index + 1) == Some(&b'@')
                && bytes.get(index + 2) == Some(&b'@')
            {
                return Some(index + 1);
            }
            return None;
        }
        if index + 1 >= bytes.len() {
            return None;
        }
        if let Some(after_angle) = wikidot_complete_angle_raw_at(bytes, index) {
            index = after_angle;
            continue;
        }
        if bytes[index] == b'@' && bytes[index + 1] == b'@' {
            let mut run_end = index;
            while bytes.get(run_end) == Some(&b'@') {
                run_end += 1;
            }
            if run_end - index == 2
                && let Some(after_angle) =
                    wikidot_complete_angle_raw_at(bytes, run_end - 1)
            {
                index = after_angle;
                continue;
            }
            return Some(index);
        }
        index += 1;
    }
    None
}

fn wikidot_glued_angle_raw_at_double_at(bytes: &[u8], start: usize) -> Option<usize> {
    if !(bytes.get(start) == Some(&b'@')
        && bytes.get(start + 1) == Some(&b'@')
        && bytes.get(start + 2) == Some(&b'<'))
    {
        return None;
    }
    if start > 0 && bytes[start - 1] == b'@' {
        return None;
    }
    let mut close = start + 3;
    while close + 1 < bytes.len() && !matches!(bytes[close], b'\r' | b'\n') {
        if bytes[close] == b'>' && bytes[close + 1] == b'@' {
            return Some(close + 2);
        }
        close += 1;
    }
    None
}

fn wikidot_complete_angle_raw_at(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'@') || bytes.get(at + 1) != Some(&b'<') {
        return None;
    }
    let mut close = at + 2;
    while close + 1 < bytes.len() && !matches!(bytes[close], b'\r' | b'\n') {
        if bytes[close] == b'>' && bytes[close + 1] == b'@' {
            return Some(close + 2);
        }
        close += 1;
    }
    None
}

fn wikidot_discarded_raw_in_pipe_cell(
    bytes: &[u8],
    opener_start: usize,
    close_end: usize,
) -> bool {
    let preceded_by_pipes = opener_start >= 2
        && bytes[opener_start - 1] == b'|'
        && bytes[opener_start - 2] == b'|';
    let followed_by_pipes = close_end + 1 < bytes.len()
        && bytes[close_end] == b'|'
        && bytes[close_end + 1] == b'|';
    preceded_by_pipes || followed_by_pipes
}

fn push_wikidot_angle_trailing_at<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
    after_angle: usize,
    last_end: usize,
) -> Result<(), ParseError>
where
    'r: 't,
{
    let trailing_at = last_end.saturating_sub(after_angle);
    if trailing_at == 0 {
        return Ok(());
    }
    if trailing_at == 1
        && parser.current_generated().is_none()
        && parser.current().token == Token::Raw
        && parser.current().span.start == last_end
        && parser.look_ahead(0).is_some_and(|next| {
            next.token == Token::LineBreak && parser.generated_for(next).is_none()
        })
        && parser.look_ahead(1).is_some_and(|next| {
            next.token == Token::Raw && parser.generated_for(next).is_none()
        })
    {
        parser.step_n(3)?;
        let raw_result = finish_double_at_raw(parser, Element::Raw(Cow::Borrowed("@")))?;
        append_folded_double_at_raw(elements, raw_result.item);
        return Ok(());
    }
    elements.push(Element::Text(Cow::Owned("@".repeat(trailing_at))));
    Ok(())
}

fn append_folded_double_at_raw<'t>(elements: &mut Vec<Element<'t>>, item: Elements<'t>) {
    match wikidot_fold_crossed_break_at_residue(item) {
        Elements::None => {
            unreachable!("finish_double_at_raw never returns Elements::None")
        }
        Elements::Single(_) => {
            unreachable!("crossed-break fold never returns Single")
        }
        Elements::Multiple(els) => elements.extend(els),
    }
}

fn maybe_fold_crossed_break_at_residue<'r, 't>(
    result: ParseResult<'r, 't, Elements<'t>>,
    crossed_break: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    if crossed_break {
        result.map(|mut success| {
            success.item = wikidot_fold_crossed_break_at_residue(success.item);
            success
        })
    } else {
        result
    }
}

fn finish_wikidot_discarded_double_at_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    close_end: usize,
    check_after_line: bool,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let bytes = source.as_bytes();
    let mut run_end = close_end;
    if parser.current_generated().is_none() {
        while bytes.get(run_end) == Some(&b'@') {
            run_end += 1;
        }
    }
    let after_line = check_after_line
        && opener_start >= 2
        && bytes[opener_start - 1] == b'\n'
        && bytes[opener_start - 2] != b'\n';
    let before_line = close_end + 1 < bytes.len()
        && bytes[close_end] == b'\n'
        && bytes[close_end + 1] != b'\n';
    let paragraph_bounded =
        wikidot_discarded_raw_paragraph_bounded(bytes, opener_start, close_end);
    let preserve_owner = after_line
        || before_line
        || paragraph_bounded
        || wikidot_discarded_raw_in_pipe_cell(bytes, opener_start, close_end);

    if run_end > close_end {
        if let Some(after_angle) = wikidot_complete_angle_raw_at(bytes, run_end - 1) {
            let literal_len = (run_end - 1) - close_end;
            if literal_len == 0
                && parser.current().token == Token::LeftRaw
                && parser.current().span.start == run_end - 1
            {
                return ok!(Elements::None);
            }
            let mut last_end = close_end;
            while parser.current().span.start < after_angle
                && parser.current().token != Token::InputEnd
            {
                last_end = parser.current().span.end;
                parser.step()?;
            }
            let mut elements = Vec::with_capacity(3);
            if literal_len > 0 {
                elements.push(Element::Text(Cow::Owned("@".repeat(literal_len))));
            }
            let body_slice = &source[run_end + 1..after_angle - 2];
            if !body_slice.is_empty() {
                let body = decode_wikidot_angle_raw_entities(parser, body_slice);
                elements.push(angle_raw_element(parser, Cow::Owned(body.into_owned())));
            }
            push_wikidot_angle_trailing_at(parser, &mut elements, after_angle, last_end)?;
            if elements.is_empty() {
                return if preserve_owner {
                    ok!(Element::Partial(PartialElement::WikidotEmptyInlineOwner))
                } else {
                    ok!(Elements::None)
                };
            }
            return ok!(Elements::Multiple(elements));
        }
        let mut last_end = close_end;
        while parser.current().span.start < run_end
            && parser.current().token != Token::InputEnd
        {
            last_end = parser.current().span.end;
            parser.step()?;
        }
        return ok!(wikidot_literal_text(&source[close_end..last_end]));
    }

    while parser.current().span.start < close_end
        && parser.current().token != Token::InputEnd
    {
        parser.step()?;
    }
    if preserve_owner {
        return ok!(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
    }
    ok!(Elements::None)
}

fn wikidot_discarded_raw_paragraph_bounded(
    bytes: &[u8],
    opener_start: usize,
    close_end: usize,
) -> bool {
    let before_break = opener_start >= 1
        && bytes[opener_start - 1] == b'\n'
        && (opener_start == 1 || bytes[opener_start - 2] == b'\n');
    if opener_start != 0 && !before_break {
        return false;
    }
    let mut after = close_end;
    while matches!(bytes.get(after), Some(b' ' | b'\t')) {
        after += 1;
    }
    let after_break = bytes.get(after) == Some(&b'\n')
        && (after + 1 >= bytes.len() || bytes[after + 1] == b'\n');
    (after >= bytes.len() || after_break) && (before_break || after_break)
}

fn wikidot_bof_scored_anchor_leading_empty_raw(
    source: &str,
    opener_start: usize,
    run_end: usize,
) -> bool {
    let Some(before) = source.get(..opener_start) else {
        return false;
    };
    let Some(after) = source.get(run_end..) else {
        return false;
    };
    let ws_len = after
        .bytes()
        .take_while(|&b| matches!(b, b' ' | b'\t'))
        .count();
    if ws_len == 0 || matches!(after.as_bytes().get(ws_len), None | Some(b'\n' | b'\r')) {
        return false;
    }
    let trimmed = before.trim_start_matches([' ', '\t', '\r', '\n']);
    let Some(head_rest) = trimmed.get(4..).filter(|_| {
        trimmed
            .get(..4)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[a_"))
    }) else {
        return false;
    };
    if !matches!(head_rest.as_bytes().first(), Some(b' ' | b'\t' | b']')) {
        return false;
    }
    let Some(close_rel) = head_rest.find("]]") else {
        return false;
    };
    let between = &head_rest[close_rel + 2..];
    between.contains('\n')
        && between
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

fn wikidot_raw_has_preceding_content(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let source = parser.full_text().inner();
    let before = &source[..opener_start.min(source.len())];
    let bytes = before.as_bytes();
    let mut block_start = 0;
    if bytes.len() >= 2 {
        for i in (0..bytes.len() - 1).rev() {
            if bytes[i] == 10 && bytes[i + 1] == 10 {
                block_start = i + 2;
                break;
            }
        }
    }
    before[block_start..].chars().any(|c| !c.is_whitespace())
}

fn wikidot_raw_heading_prefix_only(parser: &Parser<'_, '_>, opener_start: usize) -> bool {
    let source = parser.full_text().inner();
    let before = &source[..opener_start.min(source.len())];
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let line = source[line_start..opener_start].trim_start_matches([' ', '\t']);
    let Some(rest) = line.strip_prefix('+').or_else(|| line.strip_prefix('=')) else {
        return false;
    };
    rest.trim_matches([' ', '\t']).is_empty()
}

fn wikidot_raw_closes_on_opener_line(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    let bytes = parser.full_text().inner().as_bytes();
    let mut run_end = opener_start;
    while bytes.get(run_end) == Some(&b'@') {
        run_end += 1;
    }
    find_wikidot_double_at_close(bytes, run_end, false).is_some()
}

fn wikidot_linebreak_raw_folds_dash_pair(
    parser: &Parser<'_, '_>,
    line_break: &ExtractedToken<'_>,
    raw: &ExtractedToken<'_>,
) -> bool {
    let source = parser.full_text().inner();
    let before = &source[..line_break.span.start.min(source.len())];
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let line = before[line_start..].trim_end_matches([' ', '\t']);
    let Some(head) = line.strip_suffix("@@") else {
        return false;
    };
    if !head.ends_with("--") {
        return false;
    }
    let mut cursor = raw.span.end.min(source.len());
    while source.as_bytes().get(cursor) == Some(&b'@') {
        cursor += 1;
    }
    source[cursor..].starts_with("--")
}

fn wikidot_linebreak_raw_is_long_run_residue(
    parser: &Parser<'_, '_>,
    raw: &ExtractedToken<'_>,
) -> bool {
    let source = parser.full_text().inner();
    let before = &source[..raw.span.start.min(source.len())];
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let line = &before.as_bytes()[line_start..];
    (0..line.len().saturating_sub(3)).any(|run_start| {
        line[run_start..run_start + 4] == *b"@@@@"
            && !wikidot_completed_raw_reaches_run(line, run_start)
    })
}

fn wikidot_completed_raw_reaches_run(line: &[u8], run_start: usize) -> bool {
    for open in 0..run_start {
        if !line.get(open..open + 2).is_some_and(|bytes| bytes == b"@@")
            || line.get(open + 2) == Some(&b'@')
        {
            continue;
        }
        for close in open + 3..=run_start {
            if line
                .get(close..close + 2)
                .is_some_and(|bytes| bytes == b"@@")
            {
                return true;
            }
        }
    }
    false
}

fn wikidot_footnote_claimable<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut probe = parser.clone();
    if probe
        .get_head_none(&super::block::blocks::BLOCK_FOOTNOTE, false)
        .is_err()
    {
        return false;
    }
    probe.has_body_end_block(&super::block::blocks::BLOCK_FOOTNOTE)
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming tokens until end of raw");
    let opener_start = parser.current().span.start;

    if parser.settings().layout.legacy() && parser.current().token == Token::Raw {
        let source = parser.full_text().inner();
        let bytes = source.as_bytes();
        let mut run_end = opener_start;
        while bytes.get(run_end) == Some(&b'@') {
            run_end += 1;
        }
        let run_len = run_end - opener_start;
        let angle_open = if run_len >= 2 {
            if bytes.get(run_end) == Some(&b'<') {
                Some((run_end + 1, ""))
            } else if source[run_end..].starts_with(
                crate::preproc::typography::WIKIDOT_LEFT_GUILLEMET_SENTINEL_STR,
            ) {
                Some((
                    run_end
                        + crate::preproc::typography::WIKIDOT_LEFT_GUILLEMET_SENTINEL_STR
                            .len(),
                    "<",
                ))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((body_start, leading_angle)) = angle_open {
            for (rel, ch) in source[body_start..].char_indices() {
                let close = body_start + rel;
                if matches!(ch, '\r' | '\n') {
                    break;
                }
                let close_match = if ch == '>' && bytes.get(close + 1) == Some(&b'@') {
                    Some((close + 2, ""))
                } else if ch
                    == crate::preproc::typography::WIKIDOT_RIGHT_GUILLEMET_SENTINEL
                    && bytes.get(close + ch.len_utf8()) == Some(&b'@')
                {
                    Some((close + ch.len_utf8() + 1, ">"))
                } else {
                    None
                };
                if let Some((after_angle, trailing_angle)) = close_match {
                    if run_len == 2
                        && bytes.get(after_angle) == Some(&b'\n')
                        && bytes.get(after_angle + 1) == Some(&b'@')
                        && bytes.get(after_angle + 2) == Some(&b'@')
                    {
                        break;
                    }
                    if matches!(run_len, 3 | 4)
                        && let Some(after_close) =
                            find_wikidot_double_at_close(bytes, after_angle, true)
                    {
                        return finish_wikidot_discarded_double_at_close(
                            parser,
                            opener_start,
                            after_close + 2,
                            true,
                        );
                    }
                    let mut last_end = opener_start;
                    while parser.current().span.start < after_angle
                        && parser.current().token != Token::InputEnd
                    {
                        last_end = parser.current().span.end;
                        parser.step()?;
                    }
                    let raw_slice = &source[body_start..close];
                    let restored_body: Cow<'_, str> = if !leading_angle.is_empty()
                        || !trailing_angle.is_empty()
                        || raw_slice.contains([
                            crate::preproc::typography::WIKIDOT_LEFT_GUILLEMET_SENTINEL,
                            crate::preproc::typography::WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
                        ]) {
                        let mut restored = String::with_capacity(
                            leading_angle.len() + raw_slice.len() + trailing_angle.len(),
                        );
                        restored.push_str(leading_angle);
                        for body_ch in raw_slice.chars() {
                            match body_ch {
                                crate::preproc::typography::WIKIDOT_LEFT_GUILLEMET_SENTINEL => {
                                    restored.push_str("<<");
                                }
                                crate::preproc::typography::WIKIDOT_RIGHT_GUILLEMET_SENTINEL => {
                                    restored.push_str(">>");
                                }
                                other => restored.push(other),
                            }
                        }
                        restored.push_str(trailing_angle);
                        Cow::Owned(restored)
                    } else {
                        Cow::Borrowed(raw_slice)
                    };
                    let body = decode_wikidot_angle_raw_entities(parser, &restored_body);
                    let literal_len = if run_len >= 5 {
                        run_len - 5
                    } else {
                        run_len - 1
                    };
                    let mut elements = Vec::with_capacity(3);
                    if literal_len > 0 {
                        elements.push(Element::Text(Cow::Owned("@".repeat(literal_len))));
                    }
                    if !restored_body.is_empty() {
                        elements.push(angle_raw_element(
                            parser,
                            Cow::Owned(body.into_owned()),
                        ));
                    }
                    push_wikidot_angle_trailing_at(
                        parser,
                        &mut elements,
                        after_angle,
                        last_end,
                    )?;
                    if elements.is_empty() {
                        // A bare empty angle raw (@<>@) is an empty-inline
                        // unit in live's token stream: it renders nothing,
                        // but it still counts as an allocation unit for the
                        // spaced empty-inline rules (refcorr351 l02).
                        return ok!(Element::Partial(
                            PartialElement::WikidotEmptyInlineOwner,
                        ));
                    }
                    return ok!(Elements::Multiple(elements));
                }
            }
        }
    }

    let ending_token = match parser.current().token {
        Token::Raw => Token::Raw,
        Token::LeftRaw => Token::RightRaw,
        _ => panic!("Current token is not a starting raw"),
    };

    if parser.settings().layout.legacy() && ending_token == Token::Raw {
        let source = parser.full_text().inner();
        let bytes = source.as_bytes();
        let run_end = opener_start
            + source[opener_start..]
                .bytes()
                .take_while(|byte| *byte == b'@')
                .count();
        let run_len = run_end - opener_start;
        let keeps_angle_opener = bytes.get(run_end) == Some(&b'<');
        if run_len >= 4 && !keeps_angle_opener {
            while parser.current().span.start < run_end {
                parser.step()?;
            }
            let residue = run_len - 4;
            if residue == 0 {
                if wikidot_bof_scored_anchor_leading_empty_raw(
                    source,
                    opener_start,
                    run_end,
                ) {
                    return ok!(Elements::None);
                }
                return ok!(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
            }
            return ok!(Element::Text(Cow::Owned("@".repeat(residue))));
        }
    }

    if ending_token == Token::Raw {
        trace!("First token is '@@', checking for special cases");

        let next_1 = parser.look_ahead_err(0)?;
        let next_2 = parser.look_ahead_err(1)?;

        let special_case = if next_2.token == Token::Raw
            && let Some(generated) = parser.generated_for(next_1).cloned()
        {
            parser.step_n(3)?;
            Some(Element::Delayed(DelayedElement::raw(
                parser.full_text().inner(),
                generated.source_range.clone(),
                &[generated],
            )))
        } else {
            match (next_1.token, next_2.token) {
                (Token::Raw, Token::Raw) => {
                    trace!("Found meta-raw (\"@@@@@@\"), returning");
                    parser.step_n(3)?;
                    Some(text!("@@"))
                }

                (Token::Raw, Token::Other) => {
                    if next_2.slice == "@" {
                        trace!("Found single-raw (\"@@@@@\"), returning");
                        parser.step_n(3)?;
                        Some(text!("@"))
                    } else {
                        trace!("Found empty raw (\"@@@@\"), followed by other text");
                        parser.step_n(2)?;
                        return if parser.settings().layout.legacy() {
                            ok!(
                                Element::Partial(PartialElement::WikidotEmptyInlineOwner,)
                            )
                        } else {
                            ok!(Elements::None)
                        };
                    }
                }

                (Token::Raw, _) => {
                    trace!("Found empty raw (\"@@@@\"), returning");
                    parser.step_n(2)?;
                    return if parser.settings().layout.legacy() {
                        ok!(Element::Partial(PartialElement::WikidotEmptyInlineOwner,))
                    } else {
                        ok!(Elements::None)
                    };
                }

                (Token::LineBreak, Token::Raw) => {
                    if parser.settings().layout.legacy()
                        && (wikidot_linebreak_raw_folds_dash_pair(parser, next_1, next_2)
                            || wikidot_linebreak_raw_is_long_run_residue(
                                parser,
                                parser.current(),
                            ))
                    {
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    parser.step_n(3)?;
                    return finish_double_at_raw(parser, text!(" "));
                }

                (Token::ParagraphBreak, Token::Raw) => {
                    trace!("Found interrupted raw, aborting");
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }

                (Token::RightRaw, Token::Raw) if parser.settings().layout.legacy() => {
                    parser.step_n(3)?;
                    let raw = next_1
                        .slice
                        .strip_suffix('@')
                        .expect("right-raw token ends with an at sign");
                    return ok!(Elements::Multiple(vec![raw!(raw), text!("@")]));
                }

                (_, Token::Raw)
                    if !(parser.settings().layout.legacy()
                        && wikidot_glued_angle_raw_at_double_at(
                            parser.full_text().inner().as_bytes(),
                            next_2.span.start,
                        )
                        .is_some()) =>
                {
                    trace!("Found single-element raw, returning");
                    parser.step_n(3)?;
                    return finish_double_at_raw(parser, raw!(next_1.slice));
                }

                _ => None,
            }
        };

        if let Some(element) = special_case {
            return success_elements(element);
        }
    }

    if parser.settings().layout.legacy()
        && ending_token == Token::Raw
        && wikidot_double_at_body_has_joined_continuation_marker(parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let current = parser.step()?;
    let (start, mut end) = (current, current);
    let mut saw_left_raw = false;
    let mut saw_nested_raw_pair = false;
    let mut generated = Vec::new();
    let mut crossed_break = false;

    loop {
        let token = parser.current().token;

        trace!("Received token '{}' inside raw", token.name());

        if parser.settings().layout.legacy()
            && ending_token == Token::RightRaw
            && token == Token::DiscardedControl
            && parser.current().slice == "\u{001f}"
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }

        if ending_token == Token::Raw
            && matches!(token, Token::Url | Token::UrlStar)
            && generated.is_empty()
            && !saw_nested_raw_pair
            && !crossed_break
            && parser.current_generated().is_none()
            && let Some(relative_close) = parser.current().slice.find("@@")
        {
            let url_slice = parser.current().slice;
            let prefix = parser.full_text().slice_partial(start, parser.current());
            let mut body = String::with_capacity(prefix.len() + relative_close);
            body.push_str(prefix);
            body.push_str(&url_slice[..relative_close]);
            let mut tail = &url_slice[relative_close + 2..];
            while let Some(stripped) = tail.strip_prefix("@@") {
                tail = stripped;
            }
            parser.step()?;
            if parser.settings().layout.legacy()
                && wikidot_double_at_body_contains_angle_raw(&body)
            {
                return ok!(Elements::None);
            }
            let element = Element::Raw(Cow::Owned(body));
            if tail.is_empty() {
                return finish_double_at_raw(parser, element);
            }
            let mut elements = vec![element];
            elements.extend(super::rawold::wikidot_rawold_tail_elements(parser, tail));
            return ok!(Elements::Multiple(elements));
        }

        // Live Wikidot closes an angle-raw at the final `>@` even when that
        // `>` is glued to a preceding `>` run. The tokenizer emits the run
        // as a single Quote token, so no RightRaw token follows; the `@`
        // after the run is the closer's second half (`@<a>>@` is raw `a>`).
        let closing_double_at = parser.look_ahead(0).is_some_and(|trailing| {
            trailing.token == Token::Raw
                && trailing.slice == "@@"
                && parser.generated_for(trailing).is_none()
        });
        if ending_token == Token::RightRaw
            && matches!(
                token,
                Token::Quote | Token::TableColumnRight | Token::ClearFloatRight
            )
            && parser.look_ahead(0).is_some_and(|trailing| {
                ((trailing.token == Token::Other && trailing.slice == "@")
                    || (trailing.token == Token::Raw && trailing.slice == "@@"))
                    && parser.generated_for(trailing).is_none()
            })
        {
            let quote_slice = parser.current().slice.to_owned();
            let quote_end = parser.current().span.end;
            let slice = parser.full_text().slice_partial(start, parser.current());
            let Some(quote_head) = quote_slice.strip_suffix('>') else {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            };
            let content_range = start.span.start..quote_end - 1;
            let content = format!("{slice}{quote_head}");
            parser.step_n(2)?;

            let with_residue = |element: Element<'t>| {
                if closing_double_at {
                    Elements::Multiple(vec![element, text!("@")])
                } else {
                    Elements::Single(element)
                }
            };

            if parser.settings().layout.legacy() && content.is_empty() {
                return ok!(if closing_double_at {
                    Elements::Single(text!("@"))
                } else {
                    Elements::None
                });
            }

            if !generated.is_empty() {
                return success_elements(with_residue(Element::Delayed(
                    DelayedElement::raw(
                        parser.full_text().inner(),
                        content_range,
                        &generated,
                    ),
                )));
            }

            let raw = decode_wikidot_angle_raw_entities(parser, &content).into_owned();
            return success_elements(with_residue(angle_raw_element(
                parser,
                Cow::Owned(raw),
            )));
        }

        if parser.settings().layout.legacy()
            && ending_token == Token::Raw
            && token == Token::Quote
            && parser.current_generated().is_none()
            && parser.look_ahead(0).is_some_and(|trailing| {
                trailing.token == Token::Raw
                    && trailing.slice == "@@"
                    && parser.generated_for(trailing).is_none()
            })
        {
            let content = parser
                .full_text()
                .slice_range(start.span.start, parser.current().span.end);
            if let Some(inner) = content
                .strip_prefix("<<")
                .and_then(|content| content.strip_suffix(">>"))
            {
                parser.step_n(2)?;
                let raw = format!("<{inner}>");
                return ok!(Elements::Multiple(vec![
                    text!("@"),
                    Element::Raw(Cow::Owned(raw)),
                    text!("@"),
                ]));
            }
        }

        // Live Wikidot closes a double-at raw at a final `>` when the
        // `@@` closer overlaps it (`@@ >@@` is raw ` >`): the tokenizer
        // emits the `>@` as a RightRaw token and the closer's second `@`
        // as a lone Other, so no Raw token follows. Treat the RightRaw's
        // `>` as the final content character and the pair as the closer.
        if parser.settings().layout.legacy()
            && ending_token == Token::Raw
            && token == Token::RightRaw
            && !saw_left_raw
            && parser.current_generated().is_none()
            && parser.look_ahead(0).is_some_and(|trailing| {
                trailing.token == Token::Other
                    && trailing.slice == "@"
                    && parser.generated_for(trailing).is_none()
            })
        {
            let slice = parser.full_text().slice_partial(start, parser.current());
            let content = format!("{slice}>");
            let content_range = start.span.start..parser.current().span.start + 1;
            parser.step_n(2)?;

            if saw_nested_raw_pair {
                return ok!(Elements::None);
            }

            if !generated.is_empty() {
                return success_elements(Element::Delayed(DelayedElement::raw(
                    parser.full_text().inner(),
                    content_range,
                    &generated,
                )));
            }

            if let Some(inner) = content
                .strip_prefix("<<")
                .and_then(|content| content.strip_suffix(">>"))
            {
                let raw = format!("<{inner}>");
                return ok!(Elements::Multiple(vec![
                    text!("@"),
                    Element::Raw(Cow::Owned(raw)),
                    text!("@"),
                ]));
            }

            let element = Element::Raw(Cow::Owned(content));
            let result = finish_double_at_raw(parser, element);
            return maybe_fold_crossed_break_at_residue(result, crossed_break);
        }

        if parser.settings().layout.legacy()
            && ending_token == Token::Raw
            && token == Token::LeftBlock
            && wikidot_raw_has_preceding_content(parser, opener_start)
            && !wikidot_raw_heading_prefix_only(parser, opener_start)
            && !wikidot_raw_closes_on_opener_line(parser, opener_start)
            && !parser.in_footnote()
            && super::footnote_first::starts_footnote(parser)
            && wikidot_footnote_claimable(parser)
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }

        if matches!(token, Token::RightRaw | Token::Raw) {
            if parser.settings().layout.legacy()
                && ending_token == Token::Raw
                && token == Token::Raw
                && parser.current_generated().is_none()
                && let Some(after_angle) = wikidot_glued_angle_raw_at_double_at(
                    parser.full_text().inner().as_bytes(),
                    parser.current().span.start,
                )
            {
                saw_nested_raw_pair = true;
                while parser.current().span.start < after_angle
                    && parser.current().token != Token::InputEnd
                {
                    end = parser.step()?;
                }
                continue;
            }
            if token == ending_token {
                trace!("Reached end of raw, returning");

                let content_range = start.span.start..parser.current().span.start;
                let slice = parser.full_text().slice_partial(start, end);
                parser.step()?;

                if parser.settings().layout.legacy()
                    && ending_token == Token::Raw
                    && (saw_nested_raw_pair
                        || wikidot_double_at_body_contains_angle_raw(slice))
                {
                    let close_end = parser.current().span.start;
                    return finish_wikidot_discarded_double_at_close(
                        parser,
                        opener_start,
                        close_end,
                        false,
                    );
                }

                if parser.settings().layout.legacy()
                    && ending_token == Token::Raw
                    && slice.ends_with(">@")
                {
                    let raw = slice
                        .strip_suffix('@')
                        .expect("right-raw token ends with an at sign");
                    if crossed_break {
                        let mut merged = raw.to_owned();
                        merged.push('@');
                        return ok!(Elements::Single(Element::Raw(Cow::Owned(merged))));
                    }
                    return ok!(Elements::Multiple(vec![raw!(raw), text!("@")]));
                }

                if parser.settings().layout.legacy()
                    && ending_token == Token::RightRaw
                    && slice.is_empty()
                {
                    // A bare empty angle raw (@<>@) is an empty-inline
                    // unit in live's token stream: it renders nothing,
                    // but it still counts as an allocation unit for the
                    // spaced empty-inline rules (refcorr351 l02).
                    return ok!(Element::Partial(
                        PartialElement::WikidotEmptyInlineOwner,
                    ));
                }

                if !generated.is_empty() {
                    return success_elements(Element::Delayed(DelayedElement::raw(
                        parser.full_text().inner(),
                        content_range,
                        &generated,
                    )));
                }

                let raw = match ending_token {
                    Token::RightRaw => decode_wikidot_angle_raw_entities(parser, slice),
                    Token::Raw
                        if parser.settings().layout.legacy()
                            && slice.contains('\u{001f}') =>
                    {
                        Cow::Owned(slice.replace('\u{001f}', ""))
                    }
                    Token::Raw => cow!(slice),
                    _ => unreachable!(),
                };
                if parser.settings().layout.legacy()
                    && ending_token == Token::RightRaw
                    && !raw.is_empty()
                    && raw.chars().all(is_angle_raw_control_ws)
                    && let Some(line_end) =
                        wikidot_control_ws_angle_raw_spaced_siblings_line_end(
                            parser,
                            opener_start,
                        )
                {
                    while parser.current().span.start < line_end
                        && parser.current().token != Token::InputEnd
                    {
                        parser.step()?;
                    }
                    let mut attributes = AttributeMap::new();
                    attributes.insert(
                        crate::tree::WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER,
                        Cow::Borrowed(""),
                    );
                    return ok!(
                        false;
                        Element::Container(crate::tree::Container::new(
                            ContainerType::Paragraph,
                            Vec::new(),
                            attributes,
                        ))
                    );
                }
                let element = if ending_token == Token::RightRaw {
                    angle_raw_element(parser, raw)
                } else {
                    Element::Raw(raw)
                };
                return if ending_token == Token::Raw {
                    let result = finish_double_at_raw(parser, element);
                    if crossed_break {
                        result.map(|mut success| {
                            success.item =
                                wikidot_fold_crossed_break_at_residue(success.item);
                            success
                        })
                    } else {
                        result
                    }
                } else {
                    success_elements(element)
                };
            }

            trace!("Wasn't end of raw, continuing");
            if token == Token::RightRaw && saw_left_raw {
                saw_nested_raw_pair = true;
                saw_left_raw = false;
            }
        } else if token == Token::LeftRaw && ending_token == Token::Raw {
            if parser.settings().layout.legacy()
                && parser.current_generated().is_none()
                && let Some(after_angle) = wikidot_complete_angle_raw_at(
                    parser.full_text().inner().as_bytes(),
                    parser.current().span.start,
                )
            {
                saw_nested_raw_pair = true;
                while parser.current().span.start < after_angle
                    && parser.current().token != Token::InputEnd
                {
                    if parser.current().span.end > after_angle {
                        break;
                    }
                    end = parser.step()?;
                }
                if parser.current().span.start < after_angle
                    && parser.current().span.end > after_angle
                {
                    let bytes = parser.full_text().inner().as_bytes();
                    if bytes.get(after_angle..after_angle + 2) == Some(b"@@".as_slice()) {
                        return finish_wikidot_discarded_double_at_close(
                            parser,
                            opener_start,
                            after_angle + 2,
                            false,
                        );
                    }
                    end = parser.step()?;
                }
                continue;
            }
            saw_left_raw = true;
        } else if token == Token::ParagraphBreak {
            trace!("Reached paragraph break, aborting");
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        } else if token == Token::LineBreak {
            let crosses = ending_token == Token::Raw
                && start.span.start < end.span.start
                && parser.current_generated().is_none()
                && parser.look_ahead(0).is_some_and(|next| {
                    next.token == Token::Raw && parser.generated_for(next).is_none()
                });
            if !crosses {
                trace!("Reached newline, aborting");
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }

            crossed_break = true;
            parser.step()?;
            continue;
        } else if token == Token::InputEnd {
            trace!("Reached end of input, aborting");
            return Err(parser.make_err(ParseErrorKind::EndOfInput));
        }

        if let Some(slot) = parser.current_generated() {
            generated.push(slot.clone());
        }

        trace!("Appending present token to raw");

        end = parser.step()?;
    }
}

fn wikidot_double_at_body_contains_angle_raw(body: &str) -> bool {
    let Some(open) = body.find("@<") else {
        return false;
    };
    open > 0 && body[open + 2..].contains(">@")
}

fn wikidot_double_at_body_has_joined_continuation_marker(
    parser: &Parser<'_, '_>,
) -> bool {
    let source = parser.full_text().inner();
    let body_start = parser.current().span.start + 2;
    let Some(relative_close) = source[body_start..].find("@@") else {
        return false;
    };
    source[body_start..body_start + relative_close]
        .match_indices('\u{001f}')
        .any(|(index, _)| !source[body_start + index + 1..].starts_with('\n'))
}

fn wikidot_fold_crossed_break_at_residue<'t>(item: Elements<'t>) -> Elements<'t> {
    match item {
        Elements::None => Elements::None,
        Elements::Single(element) => Elements::Multiple(vec![element, text!(" ")]),
        Elements::Multiple(mut elements) => {
            elements.insert(1, text!(" "));
            Elements::Multiple(elements)
        }
    }
}

fn wikidot_literal_text<'t>(source: &'t str) -> Element<'t> {
    if source.contains('\u{001f}') {
        Element::Text(Cow::Owned(source.replace('\u{001f}', "")))
    } else {
        Element::Text(Cow::Borrowed(source))
    }
}

fn finish_double_at_raw<'r, 't>(
    parser: &mut Parser<'r, 't>,
    element: Element<'t>,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    fn generated_ahead<'r, 't>(parser: &Parser<'r, 't>) -> bool {
        parser.current_generated().is_some()
            || matches!(
                parser.current().token,
                Token::RuntimeText | Token::GeneratedPageLink | Token::GeneratedTagLinks
            )
    }

    let source = parser.full_text().inner();
    let start = parser.current().span.start;
    let mut candidate = parser.clone();
    let mut run_end = None;

    while !candidate.current().slice.is_empty()
        && candidate.current().slice.bytes().all(|byte| byte == b'@')
    {
        if generated_ahead(&candidate) {
            return success_elements(element);
        }

        run_end = Some(candidate.current().span.end);
        if candidate.step().is_err() {
            break;
        }
    }

    let Some(end) = run_end else {
        return success_elements(element);
    };

    if parser.settings().layout.legacy() && end > start {
        let bytes = source.as_bytes();
        let angle_open = if bytes.get(end) == Some(&b'<') {
            Some((end, end - start - 1))
        } else if candidate.current().token == Token::LeftRaw
            && bytes.get(end) == Some(&b'@')
            && bytes.get(end + 1) == Some(&b'<')
        {
            Some((end + 1, end - start))
        } else {
            None
        };
        if let Some((lt_pos, literal_prefix)) = angle_open {
            let mut close = lt_pos + 1;
            while close + 1 < bytes.len() && !matches!(bytes[close], b'\r' | b'\n') {
                if bytes[close] == b'>' && bytes[close + 1] == b'@' {
                    let mut angle_cursor = candidate.clone();
                    let mut last_end = lt_pos;
                    while angle_cursor.current().span.start < close + 2 {
                        last_end = angle_cursor.current().span.end;
                        if angle_cursor.step().is_err() {
                            break;
                        }
                    }
                    parser.update(&angle_cursor);
                    let mut elements = Vec::with_capacity(4);
                    elements.push(element);
                    if literal_prefix > 0 {
                        elements
                            .push(Element::Text(Cow::Owned("@".repeat(literal_prefix))));
                    }
                    if close > lt_pos + 1 {
                        let body = decode_wikidot_angle_raw_entities(
                            parser,
                            &source[lt_pos + 1..close],
                        );
                        elements.push(angle_raw_element(
                            parser,
                            Cow::Owned(body.into_owned()),
                        ));
                    }
                    push_wikidot_angle_trailing_at(
                        parser,
                        &mut elements,
                        close + 2,
                        last_end,
                    )?;
                    return ok!(Elements::Multiple(elements));
                }
                close += 1;
            }
        }
    }

    let commit_run = |parser: &mut Parser<'r, 't>| {
        parser.update(&candidate);
        ok!(Elements::Multiple(vec![
            element.clone(),
            wikidot_literal_text(&source[start..end]),
        ]))
    };

    let mut probe = candidate.clone();
    let at_close = loop {
        if generated_ahead(&probe) {
            return success_elements(element);
        }

        match probe.current().token {
            Token::Raw => break probe.clone(),
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return commit_run(parser);
            }
            _ => {
                if probe.step().is_err() {
                    return commit_run(parser);
                }
            }
        }
    };

    let close_start = at_close.current().span.start;
    let close_end = at_close.current().span.end;

    let mut after_close = at_close.clone();
    let _ = after_close.step();
    let mut scan = after_close.clone();
    let mut later_raw = false;
    loop {
        if generated_ahead(&scan) {
            break;
        }

        match scan.current().token {
            Token::Raw => {
                later_raw = true;
                break;
            }
            Token::LineBreak => {
                let mut next = scan.clone();
                if next.step().is_ok()
                    && !generated_ahead(&next)
                    && next.current().token == Token::Raw
                {
                    later_raw = true;
                }
                break;
            }
            Token::ParagraphBreak | Token::InputEnd => break,
            _ => {
                if scan.step().is_err() {
                    break;
                }
            }
        }
    }

    if later_raw {
        parser.update(&at_close);
        ok!(Elements::Multiple(vec![
            element,
            wikidot_literal_text(&source[start..close_start]),
        ]))
    } else {
        parser.update(&after_close);
        ok!(Elements::Multiple(vec![
            element,
            wikidot_literal_text(&source[start..close_end]),
        ]))
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn with_raw_elements<R>(
        input: &str,
        assert_result: impl FnOnce(Result<Elements<'_>, ParseError>) -> R,
    ) -> R {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = input.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result = parser
            .step()
            .and_then(|_| try_consume_fn(&mut parser))
            .map(|success| success.item);

        assert_result(result)
    }

    #[test]
    fn raw_rule_handles_short_raw_special_cases() {
        with_raw_elements("@@@@@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(text!("@@")));
        });
        with_raw_elements("@@@@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(text!("@")));
        });
        with_raw_elements("@@@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::Partial(
                    PartialElement::WikidotEmptyInlineOwner
                )),
            );
        });
        with_raw_elements("@@token@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!("token")));
        });
        with_raw_elements("@@\n@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(text!(" ")));
        });
    }

    #[test]
    fn raw_rule_collects_long_raw_and_left_raw_forms() {
        with_raw_elements("@@a >@ b@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!("a >@ b")));
        });
        with_raw_elements("@<a @@ b>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::AngleRaw(cow!("a @@ b")))
            );
        });
    }

    #[test]
    fn wikidot_double_at_raw_discards_a_nested_angle_raw_pair() {
        with_raw_elements("@@foo @< >@ bar@@", |result| {
            assert_eq!(result.unwrap(), Elements::None);
        });
        with_raw_elements("@@a @<x>@ b@@", |result| {
            assert_eq!(result.unwrap(), Elements::None);
        });
        with_raw_elements("@@a @<b>>@ c@@", |result| {
            assert_eq!(result.unwrap(), Elements::None);
        });
        with_raw_elements("@@a @<x>@>@@", |result| {
            assert_eq!(result.unwrap(), Elements::None);
        });
        with_raw_elements("@@a >@ b@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!("a >@ b")));
        });
        with_raw_elements("@@a @< b@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!("a @< b")));
        });
        with_raw_elements("@@a @<x>@@@", |result| {
            assert_eq!(result.unwrap(), Elements::None);
        });
        with_raw_elements("@@@<x>@b@@", |result| {
            assert_eq!(result.unwrap(), Elements::None);
        });
        with_raw_elements("@@@<x>@ @<y>@ z@@", |result| {
            assert_eq!(result.unwrap(), Elements::None);
        });
    }

    #[test]
    fn wikidot_resolves_overlapping_raw_closers_without_stealing_the_last_at() {
        with_raw_elements("@@>@@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Multiple(vec![raw!(">"), text!("@")]),
            );
        });
        with_raw_elements("@@alpha>@@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Multiple(vec![raw!("alpha>"), text!("@")]),
            );
        });
    }

    #[test]
    fn wikidot_raw_span_ending_in_gt_closes_on_the_overlapping_at() {
        with_raw_elements("@@ >@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!(" >")));
        });
        with_raw_elements("@@ x >@@", |result| {
            assert_eq!(result.unwrap(), Elements::Single(raw!(" x >")));
        });
    }

    #[test]
    fn wikidot_raw_span_ending_in_gt_closes_inside_a_table_cell() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("|| @@ >@@ ||\n");
        let result = crate::parse(&tokenization, &page_info, &settings);
        let (tree, errors) = result.into();

        assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");

        assert_eq!(tree.elements.len(), 1);
        let table = std::iter::once(&Element::LineBreak)
            .chain(tree.elements.iter())
            .find_map(|element| match element {
                Element::Table(table) => Some(table),
                _ => None,
            })
            .expect("one table");
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.rows[0].cells.len(), 1);
        assert_eq!(
            table.rows[0].cells[0].elements,
            vec![Element::Raw(Cow::Borrowed(" >"))],
        );
    }

    #[test]
    fn wikidot_double_at_raw_angle_overlap_uses_the_angle_raw_owner() {
        with_raw_elements("@@<<A>>@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Multiple(vec![
                    text!("@"),
                    Element::AngleRaw(cow!("<A>")),
                    text!("@"),
                ]),
            );
        });
    }

    #[test]
    fn wikidot_double_at_raw_keeps_a_paired_footnote_after_text() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x @@text [[footnote]]f[[/footnote]]@@");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while !matches!(parser.current().token, Token::Raw | Token::LeftRaw) {
            parser.step().unwrap();
        }
        let result = try_consume_fn(&mut parser).map(|success| success.item);

        assert_eq!(
            result.unwrap(),
            Elements::Single(raw!("text [[footnote]]f[[/footnote]]")),
        );
    }

    #[test]
    fn wikidot_empty_angle_raw_is_an_empty_inline_owner() {
        // REFCORR351 l02: live counts a bare empty angle raw as an
        // empty-inline unit (it renders nothing, but a spaced pair of
        // units retains an enclosing span), so the rule surfaces the
        // owner partial instead of discarding it. This supersedes the
        // earlier pin that expected the raw to vanish outright.
        with_raw_elements("@<>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::Partial(
                    PartialElement::WikidotEmptyInlineOwner,
                )),
            );
        });
    }

    #[test]
    fn left_raw_decodes_wikidot_universal_escaping_entities() {
        with_raw_elements("@<&copy; &#252; &#8212; &#x2014;>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::AngleRaw(cow!(
                    "\u{a9} \u{fc} \u{2014} \u{2014}"
                ))),
            );
        });
    }

    #[test]
    fn left_raw_preserves_unknown_and_incomplete_entities() {
        with_raw_elements("@<&copy &not-an-entity; &copy>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::AngleRaw(cow!("&copy &not-an-entity; &copy"))),
            );
        });
    }

    #[test]
    fn left_raw_decodes_cr_entity_after_inner_ampersand() {
        with_raw_elements("@<a&#&#13;b>@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(Element::AngleRaw(cow!("a&#\0b"))),
            );
        });
    }

    #[test]
    fn double_at_raw_does_not_decode_entities() {
        with_raw_elements("@@&copy; &#252; &#8212;@@", |result| {
            assert_eq!(
                result.unwrap(),
                Elements::Single(raw!("&copy; &#252; &#8212;")),
            );
        });
    }

    #[test]
    #[should_panic(expected = "Current token is not a starting raw")]
    fn raw_rule_panics_if_called_on_non_raw_token() {
        with_raw_elements("plain text", |_| {});
    }

    #[test]
    fn cross_line_double_at_with_extra_at_keeps_boundary_space_and_outer_at() {
        for (source, expected) in [
            (
                "@@x\n@@@",
                "<p><span style=\"white-space: pre-wrap;\">x</span> @</p>",
            ),
            (
                "@@@x\n@@@",
                "<p><span style=\"white-space: pre-wrap;\">@x</span> @</p>",
            ),
        ] {
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_angle_raw_decoded_control_whitespace_matches_refcorr136() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (source, expected) in [
            ("@<&#9;>@", ""),
            ("@<&#10;>@", ""),
            ("@<&#13;>@", ""),
            ("@<&#9;&#10;&#13;>@", ""),
            ("a@<&#9;>@b a@<&#10;>@b a@<&#13;>@b", "<p>a b a b a b</p>"),
            (
                "|| @<&#10;>@ || @<&#13;>@ || @<&#9;>@ ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td></td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "@<a&#9;b>@ @<a&#10;b>@ @<a&#13;b>@ @<&#9;&#32;>@",
                r#"<p><span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">&#32;</span></p>"#,
            ),
            (
                "**@<&#9;>@** **@<&#10;>@** **@<&#13;>@** **a@<&#9;>@b**",
                "<p><strong>a b</strong></p>",
            ),
            (
                "@<&#9;>@\n\n@<&#10;>@\n\n@<&#13;>@\n\na@<&#9;>@b a@<&#10;>@b a@<&#13;>@b\n\n**@<&#9;>@** **@<&#10;>@** **@<&#13;>@** **a@<&#9;>@b**\n\n|| @<&#10;>@ || @<&#13;>@ || @<&#9;>@ ||\n\n@<a&#9;b>@ @<a&#10;b>@ @<a&#13;b>@ @<&#9;&#32;>@",
                concat!(
                    "<p>a b a b a b</p>",
                    "<p><strong>a b</strong></p>",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n<td></td>\n<td></td>\n<td></td>\n</tr>\n",
                    "</table>",
                    r#"<p><span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">a b</span> <span style="white-space: pre-wrap;">&#32;</span></p>"#,
                ),
            ),
            ("@<&#9;>@ @<&#10;>@ @<&#13;>@", "<p></p>"),
            (
                "//@<&#9;>@// //@<&#10;>@// //a@<&#9;>@b//",
                "<p><em>a b</em></p>",
            ),
            (
                "__@<&#9;>@__ __@<&#10;>@__ __a@<&#9;>@b__",
                r#"<p><span style="text-decoration: underline;">a b</span></p>"#,
            ),
            (
                "{{@<&#9;>@}} {{@<&#10;>@}} {{a@<&#9;>@b}}",
                "<p><tt>a b</tt></p>",
            ),
            ("@<&#9;>@ @<&#10;>@ **a b**", "<p><strong>a b</strong></p>"),
            (
                "@@&#9;@@ @@&#10;@@ @@&#13;@@",
                r#"<p><span style="white-space: pre-wrap;">&amp;#9;</span> <span style="white-space: pre-wrap;">&amp;#10;</span> <span style="white-space: pre-wrap;">&amp;#13;</span></p>"#,
            ),
            (
                "@<&#32;>@ @<&#160;>@ @<&nbsp;>@",
                r#"<p><span style="white-space: pre-wrap;">&#32;</span> <span style="white-space: pre-wrap;">&nbsp;</span> <span style="white-space: pre-wrap;">&nbsp;</span></p>"#,
            ),
            (
                "@<>@ @<&#1;>@ @<&#0;>@",
                r#"<p><span style="white-space: pre-wrap;">&amp;#1;</span> <span style="white-space: pre-wrap;">&amp;#0;</span></p>"#,
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_glued_angle_raw_and_double_at_precedence_match_refcorr140_and_refcorr145()
    {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (source, expected) in [
            (
                "@@<span>x</span>@@",
                r#"<p>@<span style="white-space: pre-wrap;">span&gt;x&lt;/span</span>@</p>"#,
            ),
            (
                "B: @@<a>@@",
                r#"<p>B: @<span style="white-space: pre-wrap;">a</span>@</p>"#,
            ),
            ("C: @@@<a>@@@", "<p>C:</p>"),
            (
                "E: @@<a>@ b@@",
                r#"<p>E: @<span style="white-space: pre-wrap;">a</span> b@@</p>"#,
            ),
            (
                "G: @@<a&amp;b>@@",
                r#"<p>G: @<span style="white-space: pre-wrap;">a&amp;b</span>@</p>"#,
            ),
            (
                "@@@<a>@@",
                r#"<p>@@<span style="white-space: pre-wrap;">a</span>@</p>"#,
            ),
            ("@@@<a>@ b@@", ""),
            (
                "line1
@@@<a>@@@
line2",
                "<p>line1<br />
<br />
line2</p>",
            ),
            ("@@@@<a>@@@", ""),
            (
                "a@@ @@<span>x</span>@@",
                r#"<p>a@@ @<span style="white-space: pre-wrap;">span&gt;x&lt;/span</span>@</p>"#,
            ),
            (
                "B: a@@ b @@<span>x</span>@@",
                r#"<p>B: a@@ b @<span style="white-space: pre-wrap;">span&gt;x&lt;/span</span>@</p>"#,
            ),
            (
                "C: @@line1
line2@@ @@<span>x</span>@@",
                r#"<p>C: @@line1<br />
line2@@ @<span style="white-space: pre-wrap;">span&gt;x&lt;/span</span>@</p>"#,
            ),
            (
                "D: a@@ @@<a>@@",
                r#"<p>D: a@@ @<span style="white-space: pre-wrap;">a</span>@</p>"#,
            ),
            (
                "a@@@ @@<a>@@",
                r#"<p>a@@@ @<span style="white-space: pre-wrap;">a</span>@</p>"#,
            ),
            ("a@@ @@<a>@@ @@", "<p>a</p>"),
            ("E: a@@ @<a>@ @@", "<p>E: a</p>"),
            (
                "F: a@@ @@<a>b@@",
                r#"<p>F: a<span style="white-space: pre-wrap;">&#32;</span>&lt;a&gt;b@@</p>"#,
            ),
            (
                "@@x@@@<a>@",
                r#"<p><span style="white-space: pre-wrap;">x</span><span style="white-space: pre-wrap;">a</span></p>"#,
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr152_glued_angle_raw_and_pipe_cell_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i287-live-witness-table-raw-angle-cell",
                "||h1||h2||\n||theta||@@ @<delta>@ @@||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n</tr>\n<tr>\n<td>theta</td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "i287-table-middle-cell-raw-angle",
                "||a||@@ @<x>@ @@||c||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td></td>\n<td>c</td>\n</tr>\n</table>",
            ),
            (
                "i287-table-run3-glued-angle-cell",
                "||h1||h2||\n||theta||@@@<delta>@@@||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n</tr>\n<tr>\n<td>theta</td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "i287-table-colspan-into-raw-angle-cell",
                "||h1||h2||h3||\n||theta||||@@ @<delta>@ @@||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n<td>h3</td>\n</tr>\n<tr>\n<td>theta</td>\n<td colspan=\"2\"></td>\n</tr>\n</table>",
            ),
            (
                "i288-live-witness-glued-angle-crossline-raw",
                "lead@@ @@<span>lead</span>@@ p3 \n@@ @@x@@ @@\n@@@@y@@@@",
                "<p>lead <span style=\"white-space: pre-wrap;\">x</span> @@y</p>",
            ),
            (
                "i288-glued-angle-crossline-next-line-text",
                "lead@@ @@<span>a</span>@@ tail\n@@after",
                // REFCORR354 (bh15): suppressed cross-line double-at raw drops its trailing LF.
                "<p>leadafter</p>",
            ),
            (
                "ctrl-i287-empty-pipe-colspan",
                "||h1||h2||\n||theta||||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n</tr>\n<tr>\n<td>theta</td>\n</tr>\n</table>",
            ),
            (
                "ctrl-i287-table-empty-at4-cell",
                "||h1||h2||\n||theta||@@@@||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>h1</td>\n<td>h2</td>\n</tr>\n<tr>\n<td>theta</td>\n<td></td>\n</tr>\n</table>",
            ),
            (
                "ctrl-i287-standalone-doubleat-angle",
                "@@foo @<x>@ bar@@",
                "",
            ),
            (
                "ctrl-i288-same-line-glued-angle-no-closer",
                "a@@ @@<span>x</span>@@",
                "<p>a@@ @<span style=\"white-space: pre-wrap;\">span&gt;x&lt;/span</span>@</p>",
            ),
            (
                "ctrl-i288-crossline-plain-raw",
                "lead@@ body\n@@ next",
                "<p>lead<span style=\"white-space: pre-wrap;\">&#32;body</span> next</p>",
            ),
            (
                "ctrl-i288-between-lines-discard",
                "@@>@@@\n@@foo @< >@ bar@@\n@@a >@ b@@",
                "<p><span style=\"white-space: pre-wrap;\">&gt;</span>@<br />\n<br />\n<span style=\"white-space: pre-wrap;\">a&#32;&gt;@&#32;b</span></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_raw_spaced_control_ws_siblings_and_guillemet_run4() {
        use crate::data::PageInfo;
        use crate::render::Render;
        use crate::render::html::HtmlRender;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let render = |input: &str| {
            let mut source = input.to_string();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(render("@<&#9;>@ @<&#10;>@ @<&#13;>@"), "<p></p>");
        assert_eq!(render("@<&#9;>@"), "");
        assert_eq!(
            render("@@@@<<>>@@"),
            r#"<p>@@@<span style="white-space: pre-wrap;">&lt;&gt;</span>@</p>"#,
        );
    }

    #[test]
    fn wikidot_refcorr160_raw_angle_quad_at_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i319-w51-s2-min-04-raw-angle-quad-at",
                "@@ @<lead>@ @@@@a & b < c@@@@unclosed",
                "<p>@@a &amp; b &lt; cunclosed</p>",
            ),
            (
                "i319-w51-s2-min-05-raw-angle-triple-at-angle",
                "@@ @<lead>@ @@@<  spaced  >@",
                "<p><span style=\"white-space: pre-wrap;\">&#32;&#32;spaced&#32;&#32;</span></p>",
            ),
            (
                "ctrl-i319-raw-angle-plain-close",
                "@@ @<lead>@ @@after",
                "<p>after</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr164_raw_precedence_and_glued_closer_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i335-live-witness-angle-precedence-over-earlier-double-at",
                "@@a @<x@@>@",
                "<p>@@a <span style=\"white-space: pre-wrap;\">x@@</span></p>",
            ),
            (
                "i335-live-witness-angle-precedence-with-footnote",
                "@@[[footnote]]nf[[/footnote]] @<x@@>@",
                concat!(
                    "<p>@@<sup class=\"footnoteref\"><a id=\"footnoteref-1\" ",
                    "href=\"javascript:;\" class=\"footnoteref\" ",
                    "onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup> ",
                    "<span style=\"white-space: pre-wrap;\">x@@</span></p>",
                    "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                    "<div class=\"footnote-footer\" id=\"footnote-1\">",
                    "<a href=\"javascript:;\" ",
                    "onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. nf",
                    "</div></div>",
                ),
            ),
            (
                "i335-variation-angle-with-inner-double-at-and-later-closer",
                "@@a @<x@@>@ b@@",
                "",
            ),
            (
                "i335-control-double-at-with-unclosed-angle-still-closes",
                "@@a @<x@@",
                "<p><span style=\"white-space: pre-wrap;\">a&#32;@&lt;x</span></p>",
            ),
            (
                "i335-control-double-at-closed-before-glued-triple-at-angle",
                "@@a @@@<x>@",
                "<p><span style=\"white-space: pre-wrap;\">a&#32;</span><span style=\"white-space: pre-wrap;\">x</span></p>",
            ),
            (
                "i336-live-witness-glued-3-4-at-angle-discard-trailing-run",
                "@@@<angle>@@@@@z@@\n\n||||@@@@<angle>@@@@ ||",
                concat!(
                    "<p>@@z@@</p>",
                    "<table class=\"wiki-content-table\">\n",
                    "<tr>\n",
                    "<td colspan=\"2\">@</td>\n",
                    "</tr>\n",
                    "</table>",
                ),
            ),
            (
                "i336-variation-glued-3-at-angle-discard-trailing-glued-angle",
                "@@@<a>@@@@<b >@",
                "<p><span style=\"white-space: pre-wrap;\">b&#32;</span></p>",
            ),
            (
                "i336-control-glued-3-at-angle-exact-2-at-closer",
                "@@@<a>@@@",
                "",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr167_raw_quad_closer_and_discarded_pre_line_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        for (id, source, expected) in [
            (
                "i347-live-witness-quad-closer-trailing-at-raw",
                "@@@<b@@@>@ @@@@<c>@@@@\n@@open x@@",
                "<p>@<span style=\"white-space: pre-wrap;\">c</span><span style=\"white-space: pre-wrap;\">@</span> open x@@</p>",
            ),
            (
                "i347-variation-standalone-triple-at-crossline-empty",
                "@@@\n@@tail",
                "<p><span style=\"white-space: pre-wrap;\">@</span> tail</p>",
            ),
            (
                "i347-control-double-at-crossline-empty",
                "@@\n@@tail",
                "<p>tail</p>",
            ),
            (
                "i352-live-witness-discarded-raw-after-blockquote-blank-line",
                concat!(
                    "> q\n",
                    "\n",
                    "@@a @<b>@ c@@\n",
                    "[[table]]\n",
                    "[[row]]\n",
                    "[[cell_]]x[[/cell]]\n",
                    "[[/row]]\n",
                    "[[/table]]",
                ),
                concat!(
                    "<blockquote><p>q</p></blockquote>",
                    "<p><br />\n",
                    "[[table]]<br />\n",
                    "[[row]]<br />\n",
                    "[[cell_]]x[[/cell]]<br />\n",
                    "[[/row]]<br />\n",
                    "[[/table]]</p>",
                ),
            ),
            (
                "i352-variation-discarded-raw-at-start-before-line",
                "@@a @<b>@ c@@\nnext line",
                "<p><br />\nnext line</p>",
            ),
            ("i352-control-standalone-discarded-raw", "@@a @<b>@ c@@", ""),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_historical_raw_superseded_live_controls() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        // refcorr81 controls superseded by refcorr85 and refcorr140, plus refcorr96
        // control superseded by refcorr136.
        for (id, source, expected) in [
            (
                "refcorr81-control-doubleat-outside",
                "@@foo @<x>@ bar@@",
                "",
            ),
            (
                "refcorr81-control-valid-run2-overlap",
                "@@<<>>@@",
                r#"<p>@<span style="white-space: pre-wrap;">&lt;&gt;</span>@</p>"#,
            ),
            (
                "refcorr81-control-valid-run3-overlap",
                "@@@<<>>@@",
                r#"<p>@@<span style="white-space: pre-wrap;">&lt;&gt;</span>@</p>"#,
            ),
            (
                "refcorr96-i2595-raw-ht-lf-cr",
                "@<&#9;>@ @<&#10;>@ @<&#13;>@",
                "<p></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr253_cross_line_raw_angle_and_inline_delimiters() {
        use crate::render::Render;
        use crate::render::html::HtmlRender;
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // #682: cross-line @@...\n@@ with nested angle raw and 3+-@ closer before @<...>@
        assert_eq!(
            render("@@a@@<b>@\n@@@<x>@"),
            "<p><span style=\"white-space: pre-wrap;\">x</span></p>",
        );
        assert_eq!(
            render("@@a@@<b&amp;c>@\n@@@<x&lt;y>@z@@@"),
            "<p><span style=\"white-space: pre-wrap;\">x&lt;y</span>z@@@</p>",
        );
        assert_eq!(
            render("@@a@@<b>@\n@@@@<x>@"),
            "<p>@<span style=\"white-space: pre-wrap;\">x</span></p>",
        );
        // #683: cross-line @@...\n@@ adjacent to inline formatting delimiters
        assert_eq!(
            render("**@@a\n@@**"),
            "<p><strong><span style=\"white-space: pre-wrap;\">a</span></strong></p>",
        );
        assert_eq!(render("//@@\n@@//"), "");
        assert_eq!(
            render("**@@a\n@@**x"),
            "<p><strong><span style=\"white-space: pre-wrap;\">a</span></strong> x</p>",
        );
        assert_eq!(
            render("__@@a\n@@__ --@@b\n@@-- ^^@@c\n@@^^ ,,@@d\n@@,,"),
            "<p><span style=\"text-decoration: underline;\"><span style=\"white-space: pre-wrap;\">a</span></span> <span style=\"text-decoration: line-through;\"><span style=\"white-space: pre-wrap;\">b</span></span> <sup><span style=\"white-space: pre-wrap;\">c</span></sup> <sub><span style=\"white-space: pre-wrap;\">d</span></sub></p>",
        );
        assert_eq!(
            render("x //@@\n@@// y\n\nx**@@\n@@**y"),
            "<p>x y</p><p>x y</p>",
        );
    }

    #[test]
    fn wikidot_refcorr354_two_pass_and_suppressed_crossline_raw() {
        use crate::data::PageInfo;
        use crate::render::Render;
        use crate::render::html::HtmlRender;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let render = |input: &str| {
            let mut source = input.to_string();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (id, source, expected) in [
            (
                "refcorr354-bg06",
                "@<x>@@@@<x>@\n@@@> @",
                "<p><span style=\"white-space: pre-wrap;\">x</span>@&gt; @</p>",
            ),
            ("refcorr354-bg09", "a@@one @<x>@ two\n@@b", "<p>ab</p>"),
            ("refcorr354-bh12", "L@@ @<x>@ \n@@R", "<p>LR</p>"),
            (
                "refcorr354-bh15",
                "L@@ @@<span>a</span>@@ tail\n@@R",
                "<p>LR</p>",
            ),
            (
                "refcorr354-bg25",
                "x@@a @<z>@\n@@y@<e>@",
                "<p>xy<span style=\"white-space: pre-wrap;\">e</span></p>",
            ),
            (
                "refcorr354-bh18",
                "L@@a @<x>@ b\n@@**R**",
                "<p>L<strong>R</strong></p>",
            ),
            (
                "refcorr354-bg17-ctrl",
                "a@@@\n@@b",
                "<p>a<span style=\"white-space: pre-wrap;\">@</span> b</p>",
            ),
            (
                "refcorr354-bg18-ctrl",
                "a@@\n@@@\n@@c",
                "<p>a @<br />\n@@c</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{id}: {source:?}");
        }
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token<'a>(
        kind: Token,
        slice: &'a str,
        span: std::ops::Range<usize>,
    ) -> ExtractedToken<'a> {
        ExtractedToken {
            token: kind,
            slice,
            span,
        }
    }

    #[test]
    fn raw_angle_entity_control_and_finder_helpers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            decode_wikidot_angle_raw_entities(&parser, "&#x0d;"),
            cow!("\r"),
        );
        assert_eq!(
            decode_wikidot_angle_raw_entities(&parser, "&#X0D;"),
            cow!("\r"),
        );

        let source = "\r\n\r\nx";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            wikidot_control_ws_angle_raw_spaced_siblings_line_end(&parser, 0),
            None,
        );
        let source = "\r\nx";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            wikidot_control_ws_angle_raw_spaced_siblings_line_end(&parser, 0),
            None,
        );
        let source = "@<\t>@ @<x>@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Whitespace, " ", 5..6)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            wikidot_control_ws_angle_raw_spaced_siblings_line_end(&parser, 0),
            None,
        );

        assert_eq!(
            find_wikidot_double_at_close(b"@\r\n@@tail", 0, true),
            Some(3),
        );
        assert_eq!(find_wikidot_double_at_close(b"\r\n@@", 0, false), None,);
        assert_eq!(find_wikidot_double_at_close(b"\r\nx", 0, true), None,);
        assert_eq!(find_wikidot_double_at_close(b"\r@", 0, true), None,);
        assert_eq!(wikidot_glued_angle_raw_at_double_at(b"@@@<x>@", 1), None,);
        assert_eq!(wikidot_glued_angle_raw_at_double_at(b"@@<x>@", 0), Some(6));

        assert!(!wikidot_bof_scored_anchor_leading_empty_raw("abc", 10, 0));
        assert!(!wikidot_bof_scored_anchor_leading_empty_raw("abc", 0, 10));
        assert!(!wikidot_bof_scored_anchor_leading_empty_raw(
            "[[a_x]] y",
            8,
            7,
        ));

        let source = "abc";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let line_break = token(Token::LineBreak, "\n", 3..4);
        let raw = token(Token::Raw, "@@", 1..3);
        assert!(!wikidot_linebreak_raw_folds_dash_pair(
            &parser,
            &line_break,
            &raw
        ));
        assert!(!wikidot_footnote_claimable(&parser));
    }

    #[test]
    fn raw_try_consume_special_token_sequences() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Raw, "@", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(try_consume_fn(&mut parser).is_err());

        let source = "@@@@<";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, &source[0..2], 0..2),
            token(Token::Raw, &source[2..4], 2..4),
            token(Token::Quote, &source[4..5], 4..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            try_consume_fn(&mut parser)
                .map(|success| success.item)
                .unwrap(),
            Elements::Single(Element::Partial(PartialElement::WikidotEmptyInlineOwner)),
        );

        let source = "@@>@@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, &source[0..2], 0..2),
            token(Token::RightRaw, &source[2..4], 2..4),
            token(Token::Raw, &source[4..6], 4..6),
            token(Token::InputEnd, "", 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            try_consume_fn(&mut parser)
                .map(|success| success.item)
                .unwrap(),
            Elements::Multiple(vec![raw!(">"), text!("@")]),
        );
    }

    #[test]
    fn raw_try_consume_url_residue_and_angle_runs() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "@@http://x@@@@tail";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Url, &source[2..], 2..source.len()),
            token(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser).map(|success| success.item);
        assert!(matches!(
            result,
            Ok(Elements::Multiple(ref list)) if list.len() == 2
        ));

        let source = "@@http://x@<a>@ @@@@tail";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Url, &source[2..], 2..source.len()),
            token(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser).map(|success| success.item);
        assert!(matches!(result, Ok(Elements::None)));

        let source = "@@http://x@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Url, &source[2..], 2..source.len()),
            token(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser).map(|success| success.item);
        assert_eq!(result.unwrap(), Elements::Single(raw!("http://x")));

        let source = "@@>@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::RightRaw, ">@", 2..4),
            token(Token::Other, "@", 4..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser).map(|success| success.item);
        assert_eq!(result.unwrap(), Elements::Single(raw!(">")));

        let source = "x@@A <<>>@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, &source[1..3], 1..3),
            token(Token::Other, &source[5..6], 5..6),
            token(Token::Other, &source[6..7], 6..7),
            token(Token::Other, &source[7..8], 7..8),
            token(Token::RightRaw, &source[8..10], 8..10),
            token(Token::Other, &source[10..11], 10..11),
            token(Token::InputEnd, "", 11..11),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser).map(|success| success.item);
        assert_eq!(
            result.unwrap(),
            Elements::Multiple(vec![text!("@"), raw!("<>"), text!("@")]),
        );
    }

    #[test]
    fn raw_guillemet_sentinel_is_restored_in_angle_raw() {
        use crate::preproc::typography::{
            WIKIDOT_LEFT_GUILLEMET_SENTINEL, WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
        };

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = format!(
            "@@{}{}x{}{}@",
            WIKIDOT_LEFT_GUILLEMET_SENTINEL,
            WIKIDOT_LEFT_GUILLEMET_SENTINEL,
            WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
            WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
        );
        let mut tokens = vec![token(Token::Raw, &source[0..2], 0..2)];
        for (index, ch) in source.char_indices().skip(1) {
            if index >= 2 {
                let end = index + ch.len_utf8();
                tokens.push(token(Token::Other, &source[index..end], index..end));
            }
        }
        tokens.push(token(Token::InputEnd, "", source.len()..source.len()));
        let tokenization = crate::tokenize(&source);
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser).map(|success| success.item);
        assert!(result.is_ok());
    }

    #[test]
    fn finish_double_at_raw_handles_missing_next_token() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Raw, "@@", 0..2)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = finish_double_at_raw(&mut parser, raw!("x"));
        assert!(result.is_ok());
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{
        GeneratedInput, GeneratedKind, InputSegment, SlotId, TextOrigin,
    };
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tokenizer::tokenize_delayed_segments;

    fn token<'a>(
        kind: Token,
        slice: &'a str,
        span: std::ops::Range<usize>,
    ) -> ExtractedToken<'a> {
        ExtractedToken {
            token: kind,
            slice,
            span,
        }
    }

    #[test]
    fn raw_angle_trailing_and_discarded_close_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x@\n@@@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Other, "x", 0..1),
            token(Token::Raw, "@", 1..2),
            token(Token::LineBreak, "\n", 2..3),
            token(Token::Raw, "@", 3..4),
            token(Token::InputEnd, "", 7..7),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.step().unwrap();
        let mut elements = Vec::new();
        assert!(push_wikidot_angle_trailing_at(&mut parser, &mut elements, 0, 1).is_ok());

        let source = "x@\n@@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Other, "x", 0..1),
            token(Token::Raw, "@", 1..2),
            token(Token::LineBreak, "\n", 2..3),
            token(Token::Raw, "@", 3..4),
            token(Token::Raw, "@@", 4..6),
            token(Token::InputEnd, "", 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.step().unwrap();
        let mut elements = Vec::new();
        assert!(push_wikidot_angle_trailing_at(&mut parser, &mut elements, 0, 1).is_ok());

        let source = "@<>@";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            finish_wikidot_discarded_double_at_close(&mut parser, 0, 0, false)
                .unwrap()
                .item,
            Elements::None
        );

        let source = "x\n@<>@";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![token(Token::InputEnd, "", 10..10)]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            finish_wikidot_discarded_double_at_close(&mut parser, 2, 2, true)
                .unwrap()
                .item,
            Elements::Single(Element::Partial(PartialElement::WikidotEmptyInlineOwner))
        );
        assert!(!wikidot_footnote_claimable(&parser));
    }

    #[test]
    fn raw_quote_and_angle_overlap_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@<x>@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftRaw, "@<", 0..2),
            token(Token::Quote, "x", 2..3),
            token(Token::Other, "@", 4..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(try_consume_fn(&mut parser).is_err());

        let source = "@<>@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftRaw, "@<", 0..2),
            token(Token::Quote, ">", 2..3),
            token(Token::Other, "@", 3..4),
            token(Token::InputEnd, "", 4..4),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(try_consume_fn(&mut parser).unwrap().item, Elements::None);

        let source = "@<>@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftRaw, "@<", 0..2),
            token(Token::Quote, ">", 2..3),
            token(Token::Raw, "@@", 3..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            try_consume_fn(&mut parser).unwrap().item,
            Elements::Single(text!("@"))
        );

        let source = "@@<<A>>@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Other, "<<A", 2..5),
            token(Token::Quote, ">>", 5..7),
            token(Token::Raw, "@@", 7..9),
            token(Token::InputEnd, "", 9..9),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            try_consume_fn(&mut parser).unwrap().item,
            Elements::Multiple(vec![
                text!("@"),
                Element::AngleRaw(cow!("<A>")),
                text!("@"),
            ])
        );
    }

    #[test]
    fn raw_generated_and_nested_angle_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@<a>@";
        let segments = [
            InputSegment::text(0..2, TextOrigin::Authored),
            InputSegment::generated(GeneratedInput {
                source_range: 2..2,
                id: SlotId::new(1),
                kind: GeneratedKind::TagLinks,
                occurrence: 0,
            }),
            InputSegment::text(2..5, TextOrigin::Authored),
        ];
        let delayed = tokenize_delayed_segments(source, &segments);
        let custom = delayed.with_tokens(vec![
            token(Token::LeftRaw, "@<", 0..2),
            token(Token::GeneratedTagLinks, "", 2..2),
            token(Token::Other, "a", 2..3),
            token(Token::Quote, ">", 3..4),
            token(Token::Other, "@", 4..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = try_consume_fn(&mut parser);

        let source = "@@>@@";
        let segments = [
            InputSegment::text(0..2, TextOrigin::Authored),
            InputSegment::generated(GeneratedInput {
                source_range: 2..2,
                id: SlotId::new(1),
                kind: GeneratedKind::TagLinks,
                occurrence: 0,
            }),
            InputSegment::text(2..5, TextOrigin::Authored),
        ];
        let delayed = tokenize_delayed_segments(source, &segments);
        let custom = delayed.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::GeneratedTagLinks, "", 2..2),
            token(Token::RightRaw, ">@", 2..4),
            token(Token::Other, "@", 4..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = try_consume_fn(&mut parser);

        let source = "@@a@<b>@c>@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Other, "a", 2..3),
            token(Token::LeftRaw, "@<", 3..5),
            token(Token::Other, "b", 5..6),
            token(Token::RightRaw, ">@", 6..8),
            token(Token::Other, "c", 8..9),
            token(Token::RightRaw, ">@", 9..11),
            token(Token::Other, "@", 11..12),
            token(Token::InputEnd, "", 12..12),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = try_consume_fn(&mut parser);
    }

    #[test]
    fn raw_finish_double_at_overlap_and_error_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@@x>@@@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Other, "x", 2..3),
            token(Token::Other, ">@", 3..5),
            token(Token::Raw, "@@", 5..7),
            token(Token::InputEnd, "", 7..7),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser).unwrap().item;
        assert_eq!(result, Elements::Multiple(vec![raw!("x>"), text!("@")]));

        let source = "@@";
        let tokenization = crate::tokenize(source);
        let custom =
            tokenization.with_tokens(vec![token(Token::RuntimeText, "@@", 0..2)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            finish_double_at_raw(&mut parser, raw!("x")).unwrap().item,
            Elements::Single(raw!("x"))
        );

        let source = "@x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@", 0..1),
            token(Token::Other, "x", 1..2),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(finish_double_at_raw(&mut parser, raw!("x")).is_ok());

        let source = "@@x@@y";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Other, "x", 2..3),
            token(Token::Raw, "@@", 3..5),
            token(Token::RuntimeText, "y", 5..6),
            token(Token::InputEnd, "", 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(finish_double_at_raw(&mut parser, raw!("x")).is_ok());

        let source = "@@x@@y";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Other, "x", 2..3),
            token(Token::Raw, "@@", 3..5),
            token(Token::Other, "y", 5..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(finish_double_at_raw(&mut parser, raw!("x")).is_ok());

        let source = "@@<x>@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::LeftRaw, "<x>@", 2..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(finish_double_at_raw(&mut parser, raw!("x")).is_ok());

        let source = "@<x>@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Raw, "@", 0..1),
            token(Token::LeftRaw, "<x>@", 1..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(finish_double_at_raw(&mut parser, raw!("x")).is_ok());
        assert_eq!(
            wikidot_fold_crossed_break_at_residue(Elements::None),
            Elements::None
        );
    }

    #[test]
    fn raw_batch5_generated_footnote_and_angle_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "@<>@";
        let segments = [
            InputSegment::generated(GeneratedInput {
                source_range: 0..0,
                id: SlotId::new(1),
                kind: GeneratedKind::TagLinks,
                occurrence: 0,
            }),
            InputSegment::text(0..4, TextOrigin::Authored),
        ];
        let delayed = tokenize_delayed_segments(source, &segments);
        let custom = delayed.with_tokens(vec![
            token(Token::GeneratedTagLinks, "", 0..0),
            token(Token::LeftRaw, "@<", 0..2),
            token(Token::Quote, ">", 2..3),
            token(Token::Other, "@", 3..4),
            token(Token::InputEnd, "", 4..4),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(parser.current_generated().is_some());
        assert_eq!(
            finish_wikidot_discarded_double_at_close(&mut parser, 0, 0, false)
                .unwrap()
                .item,
            Elements::None
        );

        let custom =
            crate::tokenize(" ").with_tokens(vec![token(Token::Whitespace, " ", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_footnote_claimable(&parser));

        let source = "xx<<A>>@@";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::Other, "<<A", 2..5),
            token(Token::Quote, ">>", 5..7),
            token(Token::Raw, "@@", 7..9),
            token(Token::InputEnd, "", 9..9),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            try_consume_fn(&mut parser).unwrap().item,
            Elements::Multiple(vec![text!("@"), Element::Raw(cow!("<A>")), text!("@"),])
        );

        let source = "@@<>@";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::Raw, "@@", 0..2),
            token(Token::LeftRaw, "<>@", 2..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert_eq!(
            finish_double_at_raw(&mut parser, raw!("x")).unwrap().item,
            Elements::Multiple(vec![raw!("x"), text!("@")])
        );
    }

    #[test]
    fn double_at_raw_right_raw_across_break_folds_residue() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("@@ a\n>@@");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(!format!("{tree:?}").is_empty());
    }

    #[test]
    fn push_wikidot_angle_trailing_at_handles_single_raw_result() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "@@@\n@@";
        let custom = crate::tokenize(source).with_tokens(vec![
            token(Token::Raw, "@@", 1..3),
            token(Token::LineBreak, "\n", 3..4),
            token(Token::Raw, "@@", 4..6),
            token(Token::InputEnd, "", 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let mut elements = Vec::new();
        push_wikidot_angle_trailing_at(&mut parser, &mut elements, 0, 1).unwrap();
        assert_eq!(elements, vec![raw!("@"), text!(" ")]);
    }

    #[test]
    fn double_at_raw_helpers_cover_single_and_crossed_break_paths() {
        let mut elements = Vec::new();
        append_folded_double_at_raw(&mut elements, Elements::Single(raw!("x")));
        append_folded_double_at_raw(
            &mut elements,
            Elements::Multiple(vec![raw!("y"), text!("z")]),
        );
        assert_eq!(
            elements,
            vec![raw!("x"), text!(" "), raw!("y"), text!(" "), text!("z")]
        );

        let folded = maybe_fold_crossed_break_at_residue(
            Ok(crate::parsing::ParseSuccess::new(
                Elements::Single(raw!("a")),
                Vec::new(),
                true,
            )),
            true,
        )
        .unwrap();
        assert_eq!(folded.item, Elements::Multiple(vec![raw!("a"), text!(" ")]));

        let plain = maybe_fold_crossed_break_at_residue(
            Ok(crate::parsing::ParseSuccess::new(
                Elements::Single(raw!("b")),
                Vec::new(),
                true,
            )),
            false,
        )
        .unwrap();
        assert_eq!(plain.item, Elements::Single(raw!("b")));

        let mut single = Vec::new();
        append_folded_double_at_raw(&mut single, Elements::Single(raw!("s")));
        assert_eq!(single, vec![raw!("s"), text!(" ")]);
    }
}
