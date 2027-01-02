/*
 * parsing/rule/impls/block/blocks/html.rs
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

use super::gallery::authored_gallery_line_offset;
use super::prelude::*;
use super::span::wikidot_literal_with_empty_scored_spans_elided;
use crate::parsing::rule::impls::block::parser::BlockBodyStart;
use crate::preproc::typography::restore_wikidot_literal_typography_sentinels;
use std::borrow::Cow;

pub const BLOCK_HTML: BlockRule = BlockRule {
    kind: BlockKind::Html,
    name: "block-html",
    accepts_names: &["html"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn,
};

type HtmlCodeSubstitution<'t> = (
    Cow<'t, str>,
    Vec<usize>,
    Vec<(std::ops::Range<usize>, usize)>,
);

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing HTML block (in-head {in_head})");
    assert!(!flag_star, "HTML doesn't allow star flag");
    assert!(!flag_score, "HTML doesn't allow score flag");
    assert_block_name(&BLOCK_HTML, name);

    let mut after_footnote_close = false;
    if parser.settings().layout.legacy() && !parser.discarding_hidden_body() {
        let source = parser.full_text().inner();
        if opener_start > 0 && !source[..opener_start].ends_with('\n') {
            let before = source[..opener_start].trim_end_matches([' ', '\t']);
            after_footnote_close = before.rfind("[[").is_some_and(|open| {
                let token = &before[open..];
                token.len() >= "[[/footnote]]".len()
                    && token.starts_with("[[/footnote")
                    && token.ends_with("]]")
            });
            if !after_footnote_close {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
        }
    }

    let (arguments, body_start) =
        parser.get_head_map_with_body_start_wikidot(&BLOCK_HTML, in_head)?;
    if parser.settings().layout.legacy() {
        let head = &parser.full_text().inner()[opener_start..];
        if head
            .find(']')
            .is_some_and(|end| !head[end..].starts_with("]]"))
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }
    if !parser.settings().enable_html_blocks {
        if parser.native_blockquote_depth().is_some() {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let source = parser.full_text().inner();
        let mut owner = parser.clone();
        let _ = owner.get_body_text(&BLOCK_HTML)?;
        let owner_end = owner.current().span_start();
        let generated = owner.generated_in_range(opener_start..owner_end);
        let has_runtime = std::iter::once(parser.current())
            .chain(parser.remaining())
            .take_while(|token| token.span_start() < owner_end)
            .any(|token| token.token == Token::RuntimeText);
        if generated.is_empty()
            && !has_runtime
            && authored_gallery_line_offset(
                &source[opener_start..owner_end],
                parser.settings().layout.legacy(),
            )
            .is_some()
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let mut elements = if generated.is_empty() && !has_runtime {
            wikidot_literal_with_empty_scored_spans_elided(
                &source[opener_start..owner_end],
            )
            .unwrap_or_else(|| literal_elements(&source[opener_start..owner_end]))
        } else {
            literal_elements(&source[opener_start..owner_end])
        };
        parser.update(&owner);
        if parser
            .fused_name_residual()
            .is_some_and(|position| position > opener_start && position <= owner_end)
        {
            parser.clear_fused_name_residual();
        }
        if source[..opener_start].ends_with('\n')
            && let Elements::Multiple(elements) = &mut elements
        {
            elements.insert(0, Element::LineBreak);
        }
        return success_elements(elements);
    }

    let body_content_start = parser.current().span_start();
    let (html, runtime_text_ranges) =
        parser.get_body_text_with_runtime_text_ranges(&BLOCK_HTML)?;
    let mut runtime_text_ranges = runtime_text_ranges;
    let mut fused_prefix_len = 0;
    let fused_residual = parser.settings().layout.legacy()
        && parser
            .fused_name_residual()
            .is_some_and(|position| position <= body_content_start);
    let html = if fused_residual {
        parser.clear_fused_name_residual();
        let head_break =
            if parser.full_text().inner()[..body_content_start].ends_with('\n') {
                "\n"
            } else {
                ""
            };
        fused_prefix_len = 1 + head_break.len();
        Cow::Owned(format!("]{head_break}{html}"))
    } else {
        html
    };
    let html_started_with_newline = html.starts_with('\n');
    let html_was_borrowed = matches!(html, Cow::Borrowed(_));
    let source_body_len = html.len();
    let (html, mut code_placeholder_offsets) = match &html {
        Cow::Borrowed(html)
            if parser.settings().layout.legacy()
                && html.to_ascii_lowercase().contains("[[code") =>
        {
            let (html, offsets, replacements) =
                substitute_wikidot_code_in_html(parser, body_content_start, html);
            runtime_text_ranges = remap_runtime_text_ranges(
                &runtime_text_ranges,
                fused_prefix_len,
                &replacements,
            );
            (html, offsets)
        }
        _ => {
            runtime_text_ranges =
                remap_runtime_text_ranges(&runtime_text_ranges, fused_prefix_len, &[]);
            (html, Vec::new())
        }
    };
    code_placeholder_offsets = remap_code_placeholder_offsets_after_runtime_escape(
        &html,
        &code_placeholder_offsets,
        &runtime_text_ranges,
    );
    let html = escape_runtime_text(html, 0, &runtime_text_ranges);
    let html = if parser.settings().layout.legacy() {
        match restore_wikidot_literal_typography_sentinels(&html) {
            Cow::Borrowed(_) => html.clone(),
            Cow::Owned(restored) => Cow::Owned(restored),
        }
    } else {
        html
    };
    let (stored_html, leading_newline) = if parser.settings().layout.legacy() {
        let leading_newline = !fused_residual
            && body_start == BlockBodyStart::NextPhysicalLine
            && !html_started_with_newline;
        let trailing_newline = html_was_borrowed
            && !html.ends_with('\n')
            && parser.full_text().inner()[body_content_start + source_body_len..]
                .starts_with('\n');
        let stored = if leading_newline || trailing_newline {
            let mut stored = String::with_capacity(
                html.len() + usize::from(leading_newline) + usize::from(trailing_newline),
            );
            if leading_newline {
                stored.push('\n');
            }
            stored.push_str(&html);
            if trailing_newline {
                stored.push('\n');
            }
            Cow::Owned(stored)
        } else {
            html.clone()
        };
        (stored, leading_newline)
    } else {
        (html.clone(), false)
    };
    if leading_newline {
        for offset in &mut code_placeholder_offsets {
            *offset += 1;
        }
    }
    let mut attributes = arguments.to_attribute_map(parser.settings());
    if parser.settings().layout.legacy() {
        for key in ["class", "style"] {
            if let Some(value) = attributes.get().get(key)
                && value.contains("[!--")
            {
                let stripped = strip_wikidot_html_attribute_comments(value).into_owned();
                if !attributes.insert(key, Cow::Owned(stripped)) {
                    attributes.remove(key);
                }
            }
        }
    }
    let source = parser.full_text().inner();
    let legacy_own_line = parser.settings().layout.legacy()
        && opener_start > 0
        && source[..opener_start].ends_with('\n');
    let after_continued_line =
        legacy_own_line && source[..opener_start].ends_with("\u{001f}\n");
    let inline_boundary = legacy_own_line
        && !html.is_empty()
        && (wikidot_html_contains_non_iftags_closer(&html)
            || wikidot_preceding_line_opens_inline_scope(
                source,
                opener_start,
                parser.current().span_start(),
            )
            || parser.wikidot_break_join_head(opener_start)
            || after_continued_line);
    if inline_boundary {
        attributes.insert_raw(
            Cow::Borrowed(crate::tree::WIKIDOT_HTML_LINE_BOUNDARY_MARKER),
            Cow::Borrowed(""),
        );
    }
    if !code_placeholder_offsets.is_empty() {
        let offsets = code_placeholder_offsets
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        attributes.insert_raw(
            Cow::Borrowed(crate::tree::WIKIDOT_HTML_CODE_PLACEHOLDER_MARKER),
            Cow::Owned(offsets),
        );
    }
    let index = parser.push_html_block(stored_html.clone());
    let element = Element::Html {
        contents: Box::new(stored_html),
        attributes,
        index: Some(index),
    };
    if parser.settings().layout.legacy() && opener_start > 0 {
        let source = parser.full_text().inner();
        let prev_line_ends_footnote = source[..opener_start]
            .strip_suffix('\n')
            .map(|before| before.trim_end_matches([' ', '\t', '\r']))
            .is_some_and(|before| {
                before.rfind("[[").is_some_and(|open| {
                    let token = &before[open..];
                    token.len() >= "[[/footnote]]".len()
                        && token.starts_with("[[/footnote")
                        && token.ends_with("]]")
                })
            });
        if source[..opener_start].ends_with('\n')
            && (inline_boundary || (html.is_empty() && prev_line_ends_footnote))
        {
            if parser.wikidot_break_join_head(opener_start) || after_continued_line {
                return success_elements_with_paragraph_safety(
                    true,
                    vec![
                        Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap()),
                        element,
                    ],
                    Vec::new(),
                );
            }
            return success_elements_with_paragraph_safety(
                true,
                vec![Element::LineBreak, element],
                Vec::new(),
            );
        }
        if html.is_empty() && after_footnote_close {
            return success_elements_with_paragraph_safety(true, element, Vec::new());
        }
    }
    ok!(parser.settings().layout.legacy(); element)
}

fn escape_runtime_text<'a>(
    html: Cow<'a, str>,
    source_start: usize,
    ranges: &[std::ops::Range<usize>],
) -> Cow<'a, str> {
    if ranges.is_empty() {
        return html;
    }
    let mut escaped = String::with_capacity(html.len());
    let mut cursor = 0;
    for range in ranges {
        let start = range.start - source_start;
        let end = range.end - source_start;
        escaped.push_str(&html[cursor..start]);
        for character in html[start..end].chars() {
            match character {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '"' => escaped.push_str("&quot;"),
                '\'' => escaped.push_str("&#39;"),
                '[' => escaped.push_str("&#91;"),
                ']' => escaped.push_str("&#93;"),
                other => escaped.push(other),
            }
        }
        cursor = end;
    }
    escaped.push_str(&html[cursor..]);
    Cow::Owned(escaped)
}

fn remap_runtime_text_ranges(
    ranges: &[std::ops::Range<usize>],
    prefix_len: usize,
    replacements: &[(std::ops::Range<usize>, usize)],
) -> Vec<std::ops::Range<usize>> {
    ranges
        .iter()
        .filter_map(|range| {
            let mut shift = prefix_len as isize;
            for (replaced, replacement_len) in replacements {
                if replaced.start <= range.start && range.end <= replaced.end {
                    return None;
                }
                if replaced.end <= range.start {
                    shift += *replacement_len as isize - replaced.len() as isize;
                }
            }
            let start = range.start as isize + shift;
            let end = range.end as isize + shift;
            Some(start as usize..end as usize)
        })
        .collect()
}

fn remap_code_placeholder_offsets_after_runtime_escape(
    html: &str,
    offsets: &[usize],
    ranges: &[std::ops::Range<usize>],
) -> Vec<usize> {
    offsets
        .iter()
        .map(|offset| {
            let growth = ranges
                .iter()
                .take_while(|range| range.end <= *offset)
                .map(|range| runtime_text_escape_growth(&html[range.clone()]))
                .sum::<usize>();
            offset + growth
        })
        .collect()
}

fn runtime_text_escape_growth(text: &str) -> usize {
    text.chars()
        .map(|character| match character {
            '&' => 4,
            '<' | '>' => 3,
            '"' => 5,
            '\'' | '[' | ']' => 4,
            _ => 0,
        })
        .sum()
}

fn substitute_wikidot_code_in_html<'t>(
    parser: &mut Parser<'_, 't>,
    body_start: usize,
    html: &'t str,
) -> HtmlCodeSubstitution<'t> {
    let body_end = body_start + html.len();
    let source = parser.full_text().inner();
    let mut masked_source = String::with_capacity(source.len());
    let mut source_cursor = 0;
    for range in parser.runtime_text_ranges(0..source.len()) {
        masked_source.push_str(&source[source_cursor..range.start]);
        masked_source.extend(std::iter::repeat_n('\u{1}', range.len()));
        source_cursor = range.end;
    }
    masked_source.push_str(&source[source_cursor..]);
    let candidates = crate::wikidot_code::candidates(&masked_source);
    let mut selected: Vec<(usize, std::ops::Range<usize>, usize)> = Vec::new();
    for (&opener, candidate) in &candidates {
        if opener >= body_start
            && candidate.owner_end <= body_end
            && selected.last().is_none_or(|(_, _, end)| opener >= *end)
        {
            selected.push((opener, candidate.body.clone(), candidate.owner_end));
        }
    }
    if selected.is_empty() {
        return (Cow::Borrowed(html), Vec::new(), Vec::new());
    }

    let base = parser.code_block_count();
    let mut output = String::with_capacity(html.len());
    let mut offsets = Vec::new();
    let mut replacements = Vec::new();
    let mut cursor = body_start;
    let mut blocks = Vec::with_capacity(selected.len());
    for (opener, body, owner_end) in selected {
        output.push_str(&source[cursor..opener]);
        let replacement_start = output.len();
        let index = base + blocks.len() + 1;
        let digits = index.to_string();
        output.push_str("\n\n");
        offsets.push(output.len());
        output.push('\u{fffd}');
        output.push_str(&digits);
        offsets.push(output.len());
        output.push('\u{fffd}');
        output.push('\n');
        blocks.push(crate::tree::CodeBlock {
            contents: Cow::Borrowed(&source[body]),
            language: None,
            name: None,
            show_lines: None,
            show_link: None,
            wikidot_block_open_elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_code_format_wrappers: Vec::new(),
        });
        cursor = owner_end;
        if cursor < body_end && source.as_bytes().get(cursor) == Some(&b'\n') {
            cursor += 1;
        }
        replacements.push((
            opener - body_start..cursor - body_start,
            output.len() - replacement_start,
        ));
    }
    output.push_str(&source[cursor..body_end]);

    for block in blocks {
        parser.push_code_block(block);
    }
    (Cow::Owned(output), offsets, replacements)
}

fn wikidot_html_contains_non_iftags_closer(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(pos) = rest.find("[[/") {
        let after = &rest[pos + 3..];
        if !after.starts_with("iftags") {
            return true;
        }
        rest = after;
    }
    false
}

fn wikidot_preceding_line_opens_inline_scope(
    source: &str,
    opener_start: usize,
    block_end: usize,
) -> bool {
    let prefix = &source[..opener_start];
    let chunk_start = prefix.rfind("\n\n").map_or(0, |index| index + 2);
    let lower = prefix[chunk_start..].to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut index = 0usize;
    let mut bold = false;
    let mut italics = false;
    let mut underline = false;
    let mut strikethrough = false;
    let mut superscript = false;
    let mut subscript = false;
    let mut anchor = false;

    fn inline_block_open(rest: &str, name: &str) -> Option<usize> {
        let opener = ["[[", name].concat();
        if !rest.starts_with(&opener) {
            return None;
        }
        let head_end = rest.find("]]")? + 2;
        let head = &rest[2..head_end - 2];
        let first = head.split_ascii_whitespace().next()?;
        (first == name).then_some(head_end)
    }

    while index < bytes.len() {
        let rest = &lower[index..];
        if rest.starts_with("[[/a]]") {
            anchor = false;
            index += "[[/a]]".len();
        } else if let Some(length) = inline_block_open(rest, "a") {
            anchor = true;
            index += length;
        } else if rest.starts_with("**") {
            bold = !bold;
            index += 2;
        } else if rest.starts_with("//") && (index == 0 || bytes[index - 1] != b':') {
            italics = !italics;
            index += 2;
        } else if rest.starts_with("__") {
            underline = !underline;
            index += 2;
        } else if rest.starts_with("--]") {
            index += 3;
        } else if rest.starts_with("--") {
            strikethrough = !strikethrough;
            index += 2;
        } else if rest.starts_with("^^") {
            superscript = !superscript;
            index += 2;
        } else if rest.starts_with(",,") {
            subscript = !subscript;
            index += 2;
        } else {
            index += rest.chars().next().map_or(1, char::len_utf8);
        }
    }

    let after = source[block_end..].to_ascii_lowercase();
    [
        (bold, "**"),
        (italics, "//"),
        (underline, "__"),
        (strikethrough, "--"),
        (superscript, "^^"),
        (subscript, ",,"),
        (anchor, "[[/a]]"),
    ]
    .into_iter()
    .any(|(open, closer)| open && after.contains(closer))
}

fn strip_wikidot_html_attribute_comments<'t>(value: &'t str) -> Cow<'t, str> {
    if !value.contains("[!--") {
        return Cow::Borrowed(value);
    }
    let mut stripped = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("[!--") {
        stripped.push_str(&rest[..start]);
        let after_start = &rest[start + 4..];
        match after_start.find("--]") {
            Some(end) => rest = &after_start[end + 3..],
            None => {
                stripped.push_str(&rest[start..]);
                rest = "";
                break;
            }
        }
    }
    stripped.push_str(rest);
    Cow::Owned(stripped)
}

fn literal_elements<'t>(source: &'t str) -> Elements<'t> {
    let mut elements = Vec::new();
    for chunk in source.split_inclusive('\n') {
        let has_newline = chunk.ends_with('\n');
        let line = chunk;
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.is_empty() {
            elements.push(text!(line));
        }
        if has_newline {
            elements.push(Element::LineBreak);
        }
    }
    if elements.is_empty() {
        elements.push(text!(source));
    }
    Elements::Multiple(elements)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn preceding_inline_scope_scan_skips_multibyte_text() {
        for (prefix, expected) in [
            ("🐝\n", false),
            ("████\n", false),
            ("well……they\n", false),
            ("🐝 **bold\n", true),
            ("é //italic\n", true),
            ("🐝 **bold**\n", false),
            ("x __underline\n", false),
        ] {
            let source = format!("{prefix}[[html]]__[[/html]]** //");
            let opener_start = prefix.len();
            let block_end = source.len() - "** //".len();
            assert_eq!(
                wikidot_preceding_line_opens_inline_scope(
                    &source,
                    opener_start,
                    block_end,
                ),
                expected,
                "{source:?}",
            );
        }
    }

    #[test]
    fn disabled_wikidot_html_blocks_with_unicode_spacing_remain_literal() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = false;

        for spacing in ["\u{a0}", "\u{2003}", "\u{3000}", "\u{a0}\u{2003}\u{3000}"] {
            let source = format!("[[{spacing}html]]x[[/html]]");
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(tree.html_blocks.is_empty(), "{source:?}: {tree:#?}");
            assert!(
                errors.iter().all(|error| error.rule() != BLOCK_HTML.name),
                "{source:?}: {errors:#?}",
            );
            assert_eq!(
                crate::render::html::HtmlRender
                    .render(&tree, &page_info, &settings)
                    .body,
                format!("<p>{}</p>", source.replace('\u{a0}', "&nbsp;")),
                "{source:?}",
            );
        }
    }

    #[test]
    fn disabled_unicode_spaced_html_blocks_keep_crlf_and_later_blocks_independent() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = false;
        let source = concat!(
            "prefix [[ unrelated\r\n",
            "[[\u{2003}html]]\r\n",
            "<b>X</b>\r\n",
            "[[/html]]\r\n",
            "[[div class=\"later\"]]\r\n",
            "Y\r\n",
            "[[/div]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(tree.html_blocks.is_empty(), "{tree:#?}");
        assert!(
            errors.iter().all(|error| error.rule() != BLOCK_HTML.name),
            "{errors:#?}",
        );
        assert!(
            html.contains(
                "[[\u{2003}html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]"
            ),
            "{html}",
        );
        assert!(
            html.contains(r#"<div class="later"><p>Y</p></div>"#),
            "{html}",
        );
    }

    #[test]
    fn disabled_wikidot_html_block_keeps_the_preceding_line_break() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = false;
        let tokenization = crate::tokenize("before\n[[html]]\n<b>X</b>\n[[/html]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(tree.html_blocks.is_empty(), "{tree:#?}");
        assert!(
            errors.iter().all(|error| error.rule() != BLOCK_HTML.name),
            "{errors:#?}",
        );
        assert_eq!(
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body,
            "<p>before<br />\n[[html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]</p>",
        );
    }

    #[test]
    fn preprocessed_adjacent_html_blocks_stay_one_paragraph_when_disabled() {
        let page_info = PageInfo::dummy();
        let source = concat!(
            "[[html]]\n<b>X</b>\n[[/html]]\n",
            "[[html]]\n<i>Y</i>\n[[/html]]",
        );
        for enable_html_blocks in [false, true] {
            let mut settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            settings.enable_html_blocks = enable_html_blocks;
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout_with_html_blocks(
                &mut preprocessed,
                Layout::Wikidot,
                enable_html_blocks,
            );
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let body = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;
            if enable_html_blocks {
                assert_eq!(tree.html_blocks.len(), 2, "{body}");
            } else {
                assert!(tree.html_blocks.is_empty(), "{tree:#?}");
                assert_eq!(
                    body,
                    concat!(
                        "<p>[[html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n",
                        "[[/html]]<br />\n[[html]]<br />\n&lt;i&gt;Y&lt;/i&gt;<br />\n",
                        "[[/html]]</p>",
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod targeted_html_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn html_attribute_comment_and_literal_edges() {
        assert_eq!(
            strip_wikidot_html_attribute_comments("x"),
            Cow::<str>::Borrowed("x")
        );
        assert_eq!(
            strip_wikidot_html_attribute_comments("a[!--x--]b[!--y--]c"),
            Cow::<str>::Owned("abc".to_owned())
        );
        assert_eq!(
            strip_wikidot_html_attribute_comments("a[!--x"),
            Cow::<str>::Owned("a[!--x".to_owned())
        );
        assert!(matches!(literal_elements(""), Elements::Multiple(_)));
        assert!(matches!(literal_elements("a\nb"), Elements::Multiple(_)));
        let page_info = PageInfo::dummy();
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            for source in [
                "[[html]]x[[/html]]",
                "[[html <b>x</b>]]\n[[/html]]",
                "+ [[html <b>x</b>]]",
                "[[html class=\"c[!--x--]\"]]\n[[/html]]",
                "[[html <nowiki>{{code}}</nowiki>]]\n[[/html]]",
                "[[html]]\n[[code]]x[[/code]]\n[[/html]]",
                "[[html]]unclosed",
                "[[html]]x[[/html]]]",
            ] {
                let mut settings =
                    WikitextSettings::from_mode(WikitextMode::Page, layout);
                settings.enable_html_blocks = true;
                let tokenization = crate::tokenize(source);
                let _ = crate::parse(&tokenization, &page_info, &settings);
                settings.enable_html_blocks = false;
                let tokenization = crate::tokenize(source);
                let _ = crate::parse(&tokenization, &page_info, &settings);
            }
        }
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_html_extra_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{InputSegment, TextOrigin};
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::ops::Range;

    fn tokenization_with_runtime_ranges<'t>(
        source: &'t str,
        ranges: &[Range<usize>],
    ) -> crate::Tokenization<'t> {
        let mut segments = Vec::new();
        let mut cursor = 0;
        for range in ranges {
            if cursor < range.start {
                let authored =
                    InputSegment::text(cursor..range.start, TextOrigin::Authored);
                segments.push(authored);
            }
            segments.push(InputSegment::text(range.clone(), TextOrigin::RuntimeScalar));
            cursor = range.end;
        }
        if cursor < source.len() {
            let authored = InputSegment::text(cursor..source.len(), TextOrigin::Authored);
            segments.push(authored);
        }
        crate::tokenizer::tokenize_delayed_segments(source, &segments)
    }

    fn runtime_range(source: &str, value: &str, occurrence: usize) -> Range<usize> {
        let start = source.match_indices(value).nth(occurrence).unwrap().0;
        start..start + value.len()
    }

    fn find_html_element<'a, 't>(
        elements: &'a [Element<'t>],
    ) -> Option<(&'a str, &'a crate::tree::AttributeMap<'t>)> {
        for element in elements {
            if let Element::Html {
                contents,
                attributes,
                ..
            } = element
            {
                return Some((contents, attributes));
            }
            let mut found = None;
            element.visit_child_slices(|children| {
                if found.is_none() {
                    found = find_html_element(children);
                }
            });
            if found.is_some() {
                return found;
            }
        }
        None
    }

    fn parse(source: &str, enable_html_blocks: bool, layout: Layout) {
        let page_info = PageInfo::dummy();
        let mut settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        settings.enable_html_blocks = enable_html_blocks;
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = format!("{tree:?}");
    }

    #[test]
    fn literal_elements_handles_blank_lines() {
        let elements = literal_elements("a\n\nb\n");
        assert!(matches!(elements, Elements::Multiple(items) if items.len() == 5));
    }

    #[test]
    fn html_literal_and_fused_edges() {
        for source in [
            "[[html]]]x[[/html]]",
            "[[html]]]<b>x</b>[[/html]]",
            "[[html class=\"[!--c--]0\"]]x[[/html]]",
            "[[html]][[code]]x[[/code]][[/html]]",
            "> [[html]]\n> <b>x</b>\n> [[/html]]",
        ] {
            parse(source, true, Layout::Wikidot);
            parse(source, false, Layout::Wikidot);
            parse(source, false, Layout::Wikijump);
        }
    }

    #[test]
    fn html_attribute_comment_strip_removes_rejected_value() {
        parse(
            "[[html class=\"[!--c--]0\"]]x[[/html]]",
            true,
            Layout::Wikidot,
        );
    }

    #[test]
    fn wikijump_html_runtime_ranges_follow_dequoted_quote_body() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        settings.enable_html_blocks = true;

        for (value, escaped) in [
            (
                "<img src=x onerror=alert(1)>",
                "&lt;img src=x onerror=alert(1)&gt;",
            ),
            (
                "漢字<img src=x onerror=alert(1)>",
                "漢字&lt;img src=x onerror=alert(1)&gt;",
            ),
        ] {
            let source =
                format!("> [[html]]\n> {value}\n> <p>second line</p>\n> [[/html]]");
            let tokenization = tokenization_with_runtime_ranges(
                &source,
                &[runtime_range(&source, value, 0)],
            );
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(tree.html_blocks.len(), 1, "{source:?}");
            assert!(
                tree.html_blocks[0].contains(escaped),
                "{:?}",
                tree.html_blocks[0]
            );
            assert!(
                tree.html_blocks[0].contains("<p>second line</p>"),
                "{:?}",
                tree.html_blocks[0]
            );
            assert!(!tree.html_blocks[0].contains("<img src=x"));
        }
    }

    #[test]
    fn wikidot_html_code_scan_ignores_runtime_text_candidates() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = true;
        for value in [
            "a\n[[code]]\nlong text\n[[/code]]\nb",
            "[[code]]x[[/code]] tail",
        ] {
            let source = format!("[[html]]\n{value}\n[[/html]]");
            let tokenization = tokenization_with_runtime_ranges(
                &source,
                &[runtime_range(&source, value, 0)],
            );
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(tree.code_blocks.len(), 0, "{source:?}");
            assert_eq!(tree.html_blocks.len(), 1, "{source:?}");
            assert!(tree.html_blocks[0].contains("&#91;&#91;code&#93;&#93;"));
            assert!(tree.html_blocks[0].contains("&#91;&#91;/code&#93;&#93;"));
        }
    }

    #[test]
    fn wikidot_html_runtime_closer_stays_inside_authored_code() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = true;
        let value = "[[/code]]";
        let source =
            format!("[[html]]\n[[code]]before\n{value}\nafter[[/code]]\n[[/html]]");
        let tokenization = tokenization_with_runtime_ranges(
            &source,
            &[runtime_range(&source, value, 0)],
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.code_blocks.len(), 1);
        assert_eq!(tree.code_blocks[0].contents, "before\n[[/code]]\nafter");
        assert_eq!(tree.html_blocks.len(), 1);
    }

    #[test]
    fn wikidot_html_runtime_escapes_shift_code_placeholder_offsets() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = true;
        let value = "&<>\"'[]\u{fffd}";
        let source = format!("[[html]]\n{value}\n[[code]]authored[[/code]]\n[[/html]]");
        let tokenization = tokenization_with_runtime_ranges(
            &source,
            &[runtime_range(&source, value, 0)],
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.code_blocks.len(), 1);
        assert_eq!(tree.html_blocks.len(), 1);
        let (contents, attributes) = find_html_element(&tree.elements).unwrap();
        assert!(contents.contains("&amp;&lt;&gt;&quot;&#39;&#91;&#93;\u{fffd}"));
        let placeholder_offsets = attributes
            .get()
            .get(crate::tree::WIKIDOT_HTML_CODE_PLACEHOLDER_MARKER)
            .unwrap()
            .split(',')
            .map(|offset| offset.parse::<usize>().unwrap())
            .collect::<Vec<_>>();
        let placeholder_positions = contents
            .match_indices('\u{fffd}')
            .map(|(offset, _)| offset)
            .collect::<Vec<_>>();
        assert_eq!(placeholder_positions.len(), 3);
        assert_eq!(placeholder_offsets, placeholder_positions[1..]);
    }

    #[test]
    fn find_html_element_searches_nested_children_and_handles_empty_slices() {
        let first_html = Element::Html {
            contents: Box::new(std::borrow::Cow::Borrowed("<p>first</p>")),
            attributes: crate::tree::AttributeMap::new(),
            index: None,
        };
        let second_html = Element::Html {
            contents: Box::new(std::borrow::Cow::Borrowed("<p>second</p>")),
            attributes: crate::tree::AttributeMap::new(),
            index: None,
        };
        let container = Element::Container(Box::new(crate::tree::Container::new(
            crate::tree::ContainerType::Div,
            vec![first_html.clone()],
            crate::tree::AttributeMap::new(),
        )));
        let empty_container = Element::Container(Box::new(crate::tree::Container::new(
            crate::tree::ContainerType::Div,
            vec![Element::Text(std::borrow::Cow::Borrowed("plain"))],
            crate::tree::AttributeMap::new(),
        )));
        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: crate::tree::TableType::Simple,
            attributes: crate::tree::AttributeMap::new(),
            rows: vec![crate::tree::TableRow {
                attributes: crate::tree::AttributeMap::new(),
                cells: vec![
                    crate::tree::TableCell {
                        header: false,
                        column_span: std::num::NonZeroU32::new(1).unwrap(),
                        align: None,
                        attributes: crate::tree::AttributeMap::new(),
                        elements: vec![first_html],
                    },
                    crate::tree::TableCell {
                        header: false,
                        column_span: std::num::NonZeroU32::new(1).unwrap(),
                        align: None,
                        attributes: crate::tree::AttributeMap::new(),
                        elements: vec![second_html],
                    },
                ],
            }],
        }));

        assert_eq!(find_html_element(&[container]).unwrap().0, "<p>first</p>");
        assert!(find_html_element(&[empty_container]).is_none());
        assert_eq!(find_html_element(&[table]).unwrap().0, "<p>first</p>");
        assert!(find_html_element(&[]).is_none());
    }

    #[test]
    fn tokenization_with_runtime_ranges_handles_full_span_without_authored_gaps() {
        let tokenization =
            tokenization_with_runtime_ranges("runtime", std::slice::from_ref(&(0..7)));
        assert!(!tokenization.tokens().is_empty());
    }

    #[test]
    fn wikidot_html_runtime_closers_cannot_close_authored_code() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = true;
        let source = concat!(
            "[[html]]\n",
            "[[/code]]\n",
            "[[code]]\n",
            "before\n",
            "[[/code]]\n",
            "after\n",
            "[[/code]]\n",
            "&after\n",
            "[[/html]]",
        );
        let mut runtime_ranges = source
            .match_indices("[[/code]]")
            .take(2)
            .map(|(start, value)| start..start + value.len())
            .collect::<Vec<_>>();
        let after_start = source.find("&after").unwrap();
        runtime_ranges.push(after_start..after_start + "&after".len());
        let tokenization = tokenization_with_runtime_ranges(source, &runtime_ranges);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.code_blocks.len(), 1);
        assert!(tree.code_blocks[0].contents.contains("[[/code]]"));
        assert_eq!(tree.html_blocks.len(), 1);
        assert!(tree.html_blocks[0].contains("&#91;&#91;/code&#93;&#93;"));
        assert!(tree.html_blocks[0].contains("&amp;after"));
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn disabled_html_rejects_blockquote_and_keeps_runtime_tokens_literal() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = false;
        let source = "[[html]]x[[/html]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 6 {
            parser.step().unwrap();
        }
        parser.set_native_blockquote_depth(Some(1));
        assert!(
            parse_fn(&mut parser, "html", 0, false, false, false)
                .err()
                .is_some_and(|error| error.kind() == ParseErrorKind::RuleFailed)
        );

        let mut tokens = tokenization.tokens().to_vec();
        for token in &mut tokens {
            if token.span_start() == 8 && token.span_end() == 9 {
                token.token = Token::RuntimeText;
            }
        }
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 6 {
            parser.step().unwrap();
        }
        let result = parse_fn(&mut parser, "html", 0, false, false, false);
        assert!(!result.unwrap().item.is_empty());
    }

    #[test]
    fn html_code_substitution_skips_candidates_outside_body() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = true;
        let source = "[[code]]a[[/code]]\n[[html]]\n[[code]]b[[/code]]\n[[/html]]";
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(!tree.html_blocks.is_empty());
    }

    #[test]
    fn remap_runtime_text_ranges_accounts_for_preceding_replacements() {
        let ranges = std::iter::once(10..12).collect::<Vec<_>>();
        assert_eq!(
            remap_runtime_text_ranges(&ranges, 0, &[(0..3, 1)]),
            vec![8..10]
        );
        let following_range = std::iter::once(0..1).collect::<Vec<_>>();
        assert_eq!(
            remap_runtime_text_ranges(&following_range, 0, &[(10..12, 1)]),
            vec![0..1]
        );
    }
}
