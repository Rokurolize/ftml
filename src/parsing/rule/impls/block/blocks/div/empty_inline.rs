/*
 * parsing/rule/impls/block/blocks/div/empty_inline.rs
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

use super::{BLOCK_DIV, wikidot_div_body_end_ahead, wikidot_div_head_attributes};
use crate::parsing::rule::impls::block::Arguments;
use crate::parsing::wikidot_scan::SourceCursor;
use crate::parsing::wikidot_visibility::wikidot_element_has_no_visible_output;
use crate::parsing::{Parser, Token};
use crate::tree::{Container, ContainerType, Element};
use crate::wikidot_raw_escape::RawSpanKind;

pub(super) fn try_parse_wikidot_nested_empty_inline_div<'r, 't>(
    parser: &mut Parser<'r, 't>,
    arguments: &mut Arguments<'t>,
    opener_start: usize,
) -> Option<Element<'t>> {
    if !parser
        .wikidot_block_pair_at_head_byte(opener_start)
        .is_some_and(|pair| {
            !pair.exhibited && pair.closer_byte == parser.current().span_start()
        })
    {
        return None;
    }
    let mut close = parser.clone();
    if !close
        .get_end_block()
        .is_ok_and(|name| name.eq_ignore_ascii_case("div"))
    {
        return None;
    }
    let mut after = close.clone();
    let _ = after.get_optional_space();
    if !matches!(
        after.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) || !wikidot_div_body_end_ahead(&close, &BLOCK_DIV)
    {
        return None;
    }
    parser.update(&close);
    let mut attributes = wikidot_div_head_attributes(parser, arguments);
    arguments.insert_explicit_empty_marker(&mut attributes);
    Some(Element::Container(Box::new(Container::new(
        ContainerType::Div,
        Vec::new(),
        attributes,
    ))))
}

fn wikidot_parse_standalone_empty_inline_at<'t>(
    line: &'t str,
    pos: usize,
) -> Option<(SourceCursor<'t>, bool)> {
    let rest = line.get(pos..)?;
    let cursor = SourceCursor::new(line, pos)?;
    if cursor.starts_with_ci("@<>@") {
        return Some((SourceCursor::new(line, pos + 4)?, false));
    }
    if cursor.starts_with_ci("@@@@") {
        return Some((SourceCursor::new(line, pos + 4)?, false));
    }
    let close_tag = if cursor.starts_with_ci("[[span")
        && matches!(rest.as_bytes().get(6), Some(b']' | b' ' | b'\t' | b'_'))
    {
        "[[/span]]"
    } else if cursor.starts_with_ci("[[size")
        && matches!(rest.as_bytes().get(6), Some(b']' | b' ' | b'\t'))
    {
        "[[/size]]"
    } else {
        return None;
    };
    let open_end = rest.find("]]")? + 2;
    // The body may hold nested empty-inline units (refcorr351 h07): scan
    // units and spaces until the matching close tag.
    let mut next = pos + open_end;
    let mut internal_ws = false;
    loop {
        let inner = SourceCursor::new(line, next)?;
        if inner.starts_with_ci(close_tag) {
            return Some((
                SourceCursor::new(line, next + close_tag.len())?,
                internal_ws,
            ));
        }
        let mut ws_cursor = SourceCursor::new(line, next)?;
        if ws_cursor.skip_inline_ws() > 0 {
            internal_ws = true;
            next = ws_cursor.pos();
            continue;
        }
        let (unit_end, unit_ws) = wikidot_parse_standalone_empty_inline_at(line, next)?;
        internal_ws |= unit_ws;
        next = unit_end.pos();
    }
}

fn wikidot_line_has_spaced_empty_inlines(line: &str) -> bool {
    let mut cursor = SourceCursor::from_start(line);
    cursor.skip_inline_ws();
    if cursor.is_eof() {
        return false;
    }
    let mut count = 0usize;
    let mut saw_space_between = false;
    let mut last_had_internal_ws = false;
    while !cursor.is_eof() {
        let Some((next_cursor, internal_ws)) =
            wikidot_parse_standalone_empty_inline_at(line, cursor.pos())
        else {
            return false;
        };
        count += 1;
        last_had_internal_ws = internal_ws;
        cursor = next_cursor;
        if cursor.skip_inline_ws() > 0 && !cursor.is_eof() {
            saw_space_between = true;
        }
    }
    // REFCORR351 (live captures h01): two or more empty inlines keep the
    // paragraph when a space sits between them or inside the last one; a
    // space inside an earlier unit alone does not (h01 segment 3).
    count >= 2 && (saw_space_between || last_had_internal_ws)
}

pub(super) fn wikidot_div_preserves_spaced_empty_inline_paragraph(
    raw_body: &str,
) -> bool {
    let mut saw_any_non_blank = false;
    for raw_line in raw_body.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            continue;
        }
        saw_any_non_blank = true;
        if !wikidot_line_has_spaced_empty_inlines(line) {
            return wikidot_body_is_only_empty_raw_spans(raw_body);
        }
    }
    saw_any_non_blank
}

pub(super) fn wikidot_is_control_only_empty_paragraph(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if container.ctype() != ContainerType::Paragraph {
        return false;
    }
    let attrs = container.attributes().get();
    attrs.len() == 1
        && attrs.contains_key(crate::tree::WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER)
        && container
            .elements()
            .iter()
            .all(wikidot_element_has_no_visible_output)
}

pub(super) fn wikidot_div_swallowed_inline_closer_prefix(raw_body: &str) -> Option<&str> {
    let trimmed_end = raw_body.trim_end_matches([' ', '\t', '\r', '\n']);
    let open_rel = SourceCursor::from_start(trimmed_end).find_ci("[[div")?;
    let after_open = trimmed_end.get(open_rel + 5..)?;
    if !after_open
        .as_bytes()
        .first()
        .is_some_and(|b| matches!(b, b' ' | b'\t'))
    {
        return None;
    }
    if !after_open.ends_with("]]") {
        return None;
    }
    let tail = after_open.strip_suffix("]]")?;
    let close_rel = SourceCursor::from_start(tail).find_ci("[[/div]]")?;
    // Must swallow `[[/div]]` before any `]]` (unclosed nested opener prefix)
    // and carry no `="` attribute pair so Pass 2 vanishes the swallowed div.
    if tail[..close_rel].contains("]]") || tail.contains("=\"") {
        return None;
    }
    // Must end with a newline before the outer `[[/div]]`.
    let after_close_brackets = raw_body.get(open_rel + 5 + after_open.len()..)?;
    if !after_close_brackets.contains('\n') {
        return None;
    }
    Some(raw_body[..open_rel].trim_end_matches([' ', '\t']))
}

/// Whether a div body holds nothing but blank raw spans yet still renders a
/// space, which keeps the otherwise empty paragraph alive on live Wikidot.
fn wikidot_body_is_only_empty_raw_spans(raw_body: &str) -> bool {
    fn is_blank(text: &str) -> bool {
        text.bytes().all(|byte| byte.is_ascii_whitespace())
    }
    let mut cursor = 0;
    let mut renders_space = false;
    for (index, span) in crate::wikidot_raw_escape::raw_spans(raw_body, &[])
        .into_iter()
        .enumerate()
    {
        let gap = &raw_body[cursor..span.start];
        let body = &raw_body[span.start + 2..span.end - 2];
        let suppressed = span.kind == RawSpanKind::DoubledAt { nests_angle: true };
        if !is_blank(gap) || !(suppressed || is_blank(body)) {
            return false;
        }
        renders_space |= (index > 0 && gap.contains([' ', '\t']))
            || (!suppressed && body.contains([' ', '\t']));
        cursor = span.end;
    }
    renders_space && is_blank(&raw_body[cursor..])
}

#[cfg(test)]
mod tests {
    use super::wikidot_body_is_only_empty_raw_spans;

    #[test]
    fn body_of_empty_raw_spans_is_recognized() {
        assert!(wikidot_body_is_only_empty_raw_spans("\n@@\n@@ @@\n@@\n"));
        assert!(!wikidot_body_is_only_empty_raw_spans("@@@@"));
        assert!(wikidot_body_is_only_empty_raw_spans("@@@@ @@@@"));
        assert!(wikidot_body_is_only_empty_raw_spans("@<>@ @@@@"));
        assert!(wikidot_body_is_only_empty_raw_spans("@< >@ @@\n@@"));
        assert!(!wikidot_body_is_only_empty_raw_spans("@@@< >@@@"));
        assert!(!wikidot_body_is_only_empty_raw_spans("\n@@\n@@"));
    }

    #[test]
    fn body_with_content_is_rejected() {
        assert!(!wikidot_body_is_only_empty_raw_spans("@<x>@ @@@@"));
        assert!(!wikidot_body_is_only_empty_raw_spans("@@a\nb@@"));
        assert!(!wikidot_body_is_only_empty_raw_spans("@@x@@"));
        assert!(!wikidot_body_is_only_empty_raw_spans("x @@@@"));
        assert!(!wikidot_body_is_only_empty_raw_spans("@@\n@@ tail"));
        assert!(!wikidot_body_is_only_empty_raw_spans("@@unclosed"));
        assert!(!wikidot_body_is_only_empty_raw_spans("@<\n>@ @@@@"));
        assert!(!wikidot_body_is_only_empty_raw_spans("plain text"));
        assert!(!wikidot_body_is_only_empty_raw_spans(""));
    }
}

#[cfg(test)]
mod targeted_empty_inline_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn nested_empty_inline_div_rejects_mismatched_and_non_line_end_closers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[span]][[/span]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("closer token exists");
        }
        let mut arguments = Arguments::new();
        assert!(
            try_parse_wikidot_nested_empty_inline_div(&mut parser, &mut arguments, 0)
                .is_none()
        );

        let tokenization = crate::tokenize("[[div]][[/div]]x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("closer token exists");
        }
        let mut arguments = Arguments::new();
        assert!(
            try_parse_wikidot_nested_empty_inline_div(&mut parser, &mut arguments, 0)
                .is_none()
        );
    }

    #[test]
    fn spaced_empty_inline_line_helpers_cover_blank_and_plain_lines() {
        assert!(!wikidot_line_has_spaced_empty_inlines("   "));
        assert!(!wikidot_line_has_spaced_empty_inlines("text"));
        assert!(wikidot_line_has_spaced_empty_inlines("@@@@ @@@@"));
        assert!(wikidot_line_has_spaced_empty_inlines("@<>@ @@@@"));
        assert!(!wikidot_line_has_spaced_empty_inlines("@@@@"));
        assert!(!wikidot_div_preserves_spaced_empty_inline_paragraph("   "));
        assert!(wikidot_div_preserves_spaced_empty_inline_paragraph(
            "  \n@@@@ @@@@\n"
        ));
        assert!(!wikidot_div_preserves_spaced_empty_inline_paragraph(
            "plain"
        ));
    }

    #[test]
    fn swallowed_inline_closer_prefix_requires_trailing_newline() {
        assert_eq!(
            wikidot_div_swallowed_inline_closer_prefix("[[div x [[/div]] y]]"),
            None
        );
        assert_eq!(
            wikidot_div_swallowed_inline_closer_prefix("[[div x [[/div]] y]]\n"),
            Some("")
        );
    }

    #[test]
    fn nested_empty_inline_div_rejects_bad_closer_names_and_trailing_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[div]][[/div ]]",
            "[[div]][[/div ]]x",
            "[[div]][[/span]]",
            "[[div]]\n[[div]][[/div]]x\n[[/div]]",
            "[[div]]\n[[div]][[/div ]]x\n[[/div]]",
            "[[div]]\n[[div]][[/div]]\n[[/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
        }
        let tokenization = crate::tokenize("[[div]][[/div ]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("closer token exists");
        }
        let mut arguments = Arguments::new();
        assert!(
            try_parse_wikidot_nested_empty_inline_div(&mut parser, &mut arguments, 0)
                .is_none()
        );
    }

    #[test]
    fn nested_empty_inline_div_rejects_spaced_closer_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}/div ]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}/div_]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlockEnd {
                parser.step().expect("closer token exists");
            }
            let mut arguments = Arguments::new();
            assert!(
                try_parse_wikidot_nested_empty_inline_div(&mut parser, &mut arguments, 0)
                    .is_none()
            );
        }
    }
}
