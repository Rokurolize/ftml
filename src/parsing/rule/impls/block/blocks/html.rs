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

use super::clear_wikidot_space_only_fused_open;
use super::gallery::authored_gallery_line_offset;
use super::prelude::*;
use super::span::wikidot_literal_with_empty_scored_spans_elided;
use crate::parsing::rule::impls::block::parser::BlockBodyStart;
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
    let crossed_html_pair = parser.settings().layout.legacy()
        && crate::parsing::wikidot_block_shapes::wikidot_crossed_html_pair(
            parser.full_text().inner(),
            opener_start,
        );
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
            if !after_footnote_close && !crossed_html_pair {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
        }
    }

    let (arguments, body_start) =
        parser.get_head_map_with_body_start_wikidot(&BLOCK_HTML, in_head)?;
    if parser.settings().layout.legacy() {
        clear_wikidot_space_only_fused_open(parser, opener_start, name)?;
    }
    if !parser.settings().enable_html_blocks {
        if parser.native_blockquote_depth().is_some() {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let source = parser.full_text().inner();
        let mut owner = parser.clone();
        let _ = owner.get_body_text(&BLOCK_HTML)?;
        let owner_end = owner.current().span.start;
        let generated = owner.generated_in_range(opener_start..owner_end);
        let has_runtime = std::iter::once(parser.current())
            .chain(parser.remaining())
            .take_while(|token| token.span.start < owner_end)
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

    let body_content_start = parser.current().span.start;
    let html = parser.get_body_text(&BLOCK_HTML)?;
    let fused_residual = parser.settings().layout.legacy()
        && parser
            .fused_name_residual()
            .is_some_and(|position| position <= body_content_start);
    let html = if fused_residual {
        parser.clear_fused_name_residual();
        Cow::Owned(format!("]{html}"))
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
            substitute_wikidot_code_in_html(parser, body_content_start, html)
        }
        _ => (html, Vec::new()),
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
            || wikidot_preceding_line_opens_inline_scope(source, opener_start)
            || parser.wikidot_break_join_head(opener_start)
            || after_continued_line);
    if inline_boundary {
        attributes.insert_raw(
            Cow::Borrowed(crate::tree::WIKIDOT_HTML_LINE_BOUNDARY_MARKER),
            Cow::Borrowed(""),
        );
    }
    if crossed_html_pair {
        attributes.insert_raw(
            Cow::Borrowed(crate::tree::WIKIDOT_HTML_CROSSED_INLINE_MARKER),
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
    let element = Element::Html {
        contents: stored_html.clone(),
        attributes,
    };
    parser.push_html_block(stored_html);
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

fn substitute_wikidot_code_in_html<'t>(
    parser: &mut Parser<'_, 't>,
    body_start: usize,
    html: &'t str,
) -> (Cow<'t, str>, Vec<usize>) {
    let body_end = body_start + html.len();
    let source = parser.full_text().inner();
    let candidates = crate::wikidot_code::candidates(source);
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
        return (Cow::Borrowed(html), Vec::new());
    }

    let base = parser.code_block_count();
    let mut output = String::with_capacity(html.len());
    let mut offsets = Vec::new();
    let mut cursor = body_start;
    let mut blocks = Vec::with_capacity(selected.len());
    for (opener, body, owner_end) in selected {
        output.push_str(&source[cursor..opener]);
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
    }
    output.push_str(&source[cursor..body_end]);

    for block in blocks {
        parser.push_code_block(block);
    }
    (Cow::Owned(output), offsets)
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

fn wikidot_preceding_line_opens_inline_scope(source: &str, opener_start: usize) -> bool {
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

    bold || italics || underline || strikethrough || superscript || subscript || anchor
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

#[cfg(test)]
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
        ] {
            let source = format!("{prefix}[[html]]");
            let opener_start = source.len() - "[[html]]".len();
            assert_eq!(
                wikidot_preceding_line_opens_inline_scope(&source, opener_start),
                expected,
                "{source:?}",
            );
        }
    }

    #[test]
    fn html_block_tracks_body_and_element_contents_in_wikijump() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[html]]\n<strong>raw</strong>\n[[/html]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let [
            Element::Html {
                contents,
                attributes,
            },
        ] = tree.elements.as_slice()
        else {
            panic!("expected one HTML block element, got {:?}", tree.elements);
        };
        let [tracked_html] = tree.html_blocks.as_slice() else {
            panic!(
                "expected one tracked HTML block, got {:?}",
                tree.html_blocks
            );
        };

        assert_eq!(contents, "<strong>raw</strong>");
        assert!(attributes.get().is_empty());
        assert_eq!(tracked_html, "<strong>raw</strong>");
    }

    #[test]
    fn wikidot_html_block_tracks_body_for_hosted_iframe() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[[html]]\n<strong>isolated</strong>\n[[/html]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.html_blocks, ["\n<strong>isolated</strong>\n"]);

        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert_eq!(
            html,
            r#"<p><iframe src="/some-page/html/192f738832220fb9e781e19eaf16cab317921431-192722171301703714" allowtransparency="true" frameborder="0" class="html-block-iframe"></iframe></p>"#,
        );
    }

    #[test]
    fn wikidot_inline_html_block_does_not_gain_boundary_newlines() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[html]]<strong>inline</strong>[[/html]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.html_blocks, ["<strong>inline</strong>"]);
    }

    #[test]
    fn wikidot_html_block_captures_raw_body_boundaries() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected_blocks) in [
            (r#"[[html]]   [[/html]]"#, vec!["   "]),
            (r#"[[html]] y [[/html]]"#, vec![" y "]),
            (r#"[[html]]y [[/html]]"#, vec!["y "]),
            ("[[html]] \n [[/html]]", vec![" \n "]),
            ("[[html]]\n\n[[/html]]", vec!["\n\n"]),
            (r#"[[html]]a [[/html]] b[[/html]]"#, vec!["a "]),
            (r#"[[html]]x[[/html]][[/html]]"#, vec!["x[[/html]]"]),
            (r#"[[html]]x[[/html]]y[[/html]]"#, vec!["x[[/html]]y"]),
            (r#"[[html]]x[[/html]] y[[/html]]"#, vec!["x"]),
            ("[[html]]x[[/html]]\n[[/html]]", vec!["x"]),
            (r#"[[html]]a[[html]]b[[/html]]"#, vec!["a[[html]]b"]),
            (
                r#"[[html]]x[[/html]][[/html]][[/html]]"#,
                vec!["x[[/html]][[/html]]"],
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert_eq!(tree.html_blocks, expected_blocks, "{source:?}: {errors:?}");
        }

        for (source, expected_html) in [
            (r#"[[html]]x[[/html]]y"#, "<p>[[html]]x[[/html]]y</p>"),
            (
                r#"[[html]]x[[/html]][[/html]]y"#,
                "<p>[[html]]x[[/html]][[/html]]y</p>",
            ),
            (r#"[[html]]x[[/html]]]"#, "<p>[[html]]x[[/html]]]</p>"),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(tree.html_blocks.is_empty(), "{source:?}: {tree:#?}");
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;
            assert_eq!(html, expected_html, "{source:?}");
        }
    }

    #[test]
    fn wikidot_html_block_with_head_arguments_renders_styled_iframe() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, body, expected_attributes) in [
            (r#"[[html]]y[[/html]]"#, "y", r#"class="html-block-iframe""#),
            (
                r#"[[html class="c"]]y[[/html]]"#,
                "y",
                r#"class="c html-block-iframe""#,
            ),
            (
                r#"[[html class="a b"]]y[[/html]]"#,
                "y",
                r#"class="a b html-block-iframe""#,
            ),
            (
                r#"[[html style="color:red"]]y[[/html]]"#,
                "y",
                r#"style="color:red" class="html-block-iframe""#,
            ),
            (
                r#"[[html class="c" style="color:red"]]y[[/html]]"#,
                "y",
                r#"class="c html-block-iframe" style="color:red""#,
            ),
            (
                r#"[[html style="color:red" class="c"]]y[[/html]]"#,
                "y",
                r#"class="c html-block-iframe" style="color:red""#,
            ),
            (
                r#"[[html class="" style="color:red"]]y[[/html]]"#,
                "y",
                r#"style="color:red" class="html-block-iframe""#,
            ),
            (
                r#"[[html class="c" style=""]]y[[/html]]"#,
                "y",
                r#"class="c html-block-iframe""#,
            ),
            (
                r#"[[html id="i"]]y[[/html]]"#,
                "y",
                r#"class="html-block-iframe""#,
            ),
            (
                r#"[[html width="100" height="50"]]y[[/html]]"#,
                "y",
                r#"class="html-block-iframe""#,
            ),
            (
                r#"[[html align="left" scrolling="no" frameborder="1"]]y[[/html]]"#,
                "y",
                r#"class="html-block-iframe""#,
            ),
            (
                r#"[[html ]]x[[/html]]"#,
                "x",
                r#"class="html-block-iframe""#,
            ),
            ("[[html\n]]x[[/html]]", "x", r#"class="html-block-iframe""#),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;

            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            assert_eq!(tree.html_blocks, [body], "{source:?}: {tree:#?}");
            let src = match body {
                "y" => {
                    "/some-page/html/95cb0bfd2977c761298d9624e4b4d4c72a39974a-729528453485121528"
                }
                "x" => {
                    "/some-page/html/11f6ad8ec52a2984abaafd7c3b516503785c2072-204651429991967492"
                }
                _ => unreachable!("fixture bodies are y or x"),
            };
            assert_eq!(
                html,
                format!(
                    r#"<p><iframe src="{src}" allowtransparency="true" frameborder="0" {expected_attributes}></iframe></p>"#,
                ),
                "{source:?}",
            );
        }
    }

    #[test]
    fn wikidot_html_blocks_can_be_kept_literal_by_the_caller() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = false;
        let tokenization =
            crate::tokenize("[[html]]\n<strong>isolated</strong>\n[[/html]]");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(tree.html_blocks.is_empty(), "{tree:#?}");
        assert_eq!(
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body,
            "<p>[[html]]<br />\n&lt;strong&gt;isolated&lt;/strong&gt;<br />\n[[/html]]</p>",
        );
    }

    #[test]
    fn disabled_wikidot_html_blocks_keep_preview_shapes_literal() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = false;

        for (source, expected) in [
            (
                "[[html]]<b>X</b>[[/html]]",
                "<p>[[html]]&lt;b&gt;X&lt;/b&gt;[[/html]]</p>",
            ),
            (
                "BEFORE|[[html]]\n<b>X</b>\n[[/html]]|AFTER",
                "<p>BEFORE|[[html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]|AFTER</p>",
            ),
            (
                " [[html]]\n<b>X</b>\n[[/html]]",
                "<p>[[html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]</p>",
            ),
            (
                "> [[html]]\n> <b>X</b>\n> [[/html]]",
                "<blockquote><p>[[html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]</p></blockquote>",
            ),
            (
                "[[html class=\"probe\"]]\n<b>X</b>\n[[/html]]",
                "<p>[[html class=&quot;probe&quot;]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]</p>",
            ),
            (
                "[[html]]\n<b>unclosed</b>",
                "<p>[[html]]<br />\n&lt;b&gt;unclosed&lt;/b&gt;</p>",
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;

            assert!(tree.html_blocks.is_empty(), "{source:?}: {tree:#?}");
            assert_eq!(html, expected, "{source:?}");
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
    fn disabled_wikidot_html_blocks_keep_nested_modules_literal() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = false;
        let source = concat!(
            "[[html]]\n",
            "[[module ListPages]]\n",
            "%%title%%\n",
            "[[/module]]\n",
            "[[/html]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(tree.html_blocks.is_empty(), "{tree:#?}");
        assert_eq!(
            html,
            "<p>[[html]]<br />\n[[module ListPages]]<br />\n%%title%%<br />\n[[/module]]<br />\n[[/html]]</p>",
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
    fn wikidot_midline_html_markers_stay_literal_inside_span() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("prefix [[span]] [[html]] [[/span]] [[/html]]");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(tree.html_blocks.is_empty(), "{tree:#?}");
        assert_eq!(
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body,
            "<p>prefix <span>[[html]]</span> [[/html]]</p>",
        );
    }

    #[test]
    fn wikidot_midline_html_markers_stay_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            (
                "prefix [[html]] [[/html]]",
                "<p>prefix [[html]] [[/html]]</p>",
            ),
            (
                "prefix [[html]]x[[/html]] tail",
                "<p>prefix [[html]]x[[/html]] tail</p>",
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;

            assert!(tree.html_blocks.is_empty(), "{source:?}: {tree:#?}");
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_saved_page_html_tails() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let iframe = |url: &str| {
            format!(
                r#"<iframe src="{url}" allowtransparency="true" frameborder="0" class="html-block-iframe">"#
            )
        };
        let iframe_a = iframe(
            "/some-page/html/4e2bb450073e5cddf13bcad8adb4f14eb0f3eefd-786350679917290310",
        );
        let iframe_b = iframe(
            "/some-page/html/dfbf60ae0d2ecd5d1e852640888486cffc573c04-799851863001845757",
        );
        let iframe_c = iframe(
            "/some-page/html/395df8f7c51f007019cb30201c49e884b46b92fa-402198165203817234",
        );

        let cases = [
            (
                "[[html]]\n[[bibliography]]\n: a : A\n[[/bibliography]]\n[[/html]]\nafter",
                vec!["\n[[bibliography]]\n: a : A\n[[/bibliography]]\n"],
                format!("<p>{iframe_a}</iframe><br />\nafter</p>"),
            ),
            (
                "[[html]]\n[[bibliography]]\nu0\n[[/html]]\nafter",
                vec!["\n[[bibliography]]\nu0\n"],
                format!("<p>{iframe_b}</iframe><br />\nafter</p>"),
            ),
            (
                "[[html]]\n[[bibliography]]\nu0\n[[/html]]\n: a : A\n[[/bibliography]]\nafter",
                vec!["\n[[bibliography]]\nu0\n"],
                format!(
                    "{iframe_b}</iframe><br />\n<dl>\n<dt>a</dt>\n<dd>A</dd>\n</dl>\n<p>[[/bibliography]]<br />\nafter</p>"
                ),
            ),
            (
                "[[size 120%]]\n[[html]]z[[/html]]\n[[/size]]",
                vec!["z"],
                format!(
                    "<p><span style=\"font-size:120%;\">{iframe_c}<br /></iframe></span></p>"
                ),
            ),
            (
                "[[size 120%]]\n[[html]]z[[/html]]\nafter\n[[/size]]",
                vec!["z"],
                format!(
                    "<p><span style=\"font-size:120%;\">{iframe_c}<br />\nafter<br /></iframe></span></p>"
                ),
            ),
            (
                "[[span]]\n[[html]]z[[/html]]\n[[/span]]",
                vec!["z"],
                format!("<p><span>{iframe_c}<br /></iframe></span></p>"),
            ),
            (
                "[[size 120%]]\nbefore\n[[html]]z[[/html]]\nafter\n[[/size]]",
                vec!["z"],
                format!(
                    "<p><span style=\"font-size:120%;\"><br />\nbefore</span></p><p><span style=\"font-size:120%;\">{iframe_c}<br />\nafter<br /></iframe></span></p>"
                ),
            ),
        ];

        for (source, expected_blocks, expected_html) in cases {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;
            assert_eq!(tree.html_blocks, expected_blocks, "{source:?}\n{html}");
            assert_eq!(html, expected_html, "{source:?}: {errors:?}");
        }

        for (source, expected_body) in [
            ("[[html]]\ty\t[[/html]]", "    y    "),
            ("[[html]]\t[[/html]]", "    "),
            ("[[html]] \t [[/html]]", "      "),
        ] {
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert_eq!(
                tree.html_blocks,
                [expected_body],
                "{source:?} preprocessed {text:?}: {errors:?}"
            );
        }
    }

    #[test]
    fn wikidot_html_block_at_line_start_after_text_still_parses() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("prefix\n[[html]]\nx\n[[/html]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.html_blocks.len(), 1, "{tree:#?}");
        assert!(
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
                .contains("html-block-iframe"),
        );
    }

    #[test]
    fn wikidot_html_crossing_earlier_code_and_form_blocks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            (
                tree.html_blocks.len(),
                crate::render::html::HtmlRender
                    .render(&tree, &page_info, &settings)
                    .body,
            )
        };

        let (blocks, html) = render("[[html]]\n[[code]]\n[[/html]]\n**bold**\n[[/code]]");
        assert_eq!(blocks, 0, "{html}");
        assert_eq!(
            html,
            "<p>[[html]]</p><div class=\"code\">\n<pre><code>[[/html]]\n**bold**</code></pre></div>",
        );

        let (blocks, html) = render("[[html]]\n[[form]]\n[[/html]]\n**bold**\n[[/form]]");
        assert_eq!(blocks, 0, "{html}");
        assert_eq!(
            html,
            "<p>[[html]]<br />\n<span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/html]]</span><br />\n<span style=\"white-space: pre-wrap;\">**bold**</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        );

        let (blocks, html) = render("[[html]]\n[[FORM]]\n[[/html]]\n**bold**\n[[/FORM]]");
        assert_eq!(blocks, 0, "{html}");
        assert_eq!(
            html,
            "<p>[[html]]<br />\n<span style=\"white-space: pre-wrap;\">[[FORM]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/html]]</span><br />\n<span style=\"white-space: pre-wrap;\">**bold**</span><br />\n<span style=\"white-space: pre-wrap;\">[[/FORM]]</span></p>",
        );

        let (blocks, html) =
            render("[[html]]\n[[form]]\n[[code]]\n[[/form]]\n[[/html]]\n[[/code]]");
        assert_eq!(blocks, 0, "{html}");
        assert_eq!(
            html,
            "<p>[[html]]<br />\n[[form]]</p><div class=\"code\">\n<pre><code>[[/form]]\n[[/html]]</code></pre></div>",
        );

        let (blocks, html) =
            render("[[html]]\n[[code]]\n[[/html]]\n**bold**\n[[/code]]\n[[/html]]");
        assert_eq!(blocks, 1, "{html}");
        assert!(!html.contains("<strong>"), "{html}");
        assert!(!html.contains("[[/code]]"), "{html}");

        let (blocks, html) = render("[[html]]\n[[code]]\n[[/html]]\n**bold**");
        assert_eq!(blocks, 1, "{html}");
        assert!(html.contains("<strong>bold</strong>"), "{html}");

        let (blocks, html) = render("[[html]]\n[[form]]\n[[/html]]\n**bold**");
        assert_eq!(blocks, 1, "{html}");
        assert!(html.contains("<strong>bold</strong>"), "{html}");
    }

    #[test]
    fn wikidot_html_refcorr51_head_arg_rejection_and_controls() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        // REFCORR51: malformed leading token contaminates key, uppercase attribute names ignored.
        for source in [
            r#"[[html stray class="a"]]y[[/html]]"#,
            r#"[[html style=color:red class="a"]]y[[/html]]"#,
            r#"[[html CLASS="a"]]y[[/html]]"#,
            r#"[[html STYLE="color:red"]]y[[/html]]"#,
            r#"[[html style='color:red' class="a"]]y[[/html]]"#,
        ] {
            let html = render(source);
            assert!(
                html.contains(r#"class="html-block-iframe""#),
                "{source}: {html}"
            );
            assert!(
                !html.contains(r#"class="a html-block-iframe""#),
                "{source}: {html}"
            );
            assert!(!html.contains(r#"style="color:red""#), "{source}: {html}");
        }

        // Controls: valid leading class/style, trailing malformed tokens, last-wins duplicates,
        // and inline comments inside valid attribute values still work.
        for (source, expected_attr) in [
            (
                r#"[[html class="a"]]y[[/html]]"#,
                r#"class="a html-block-iframe""#,
            ),
            (
                r#"[[html class="a" stray]]y[[/html]]"#,
                r#"class="a html-block-iframe""#,
            ),
            (
                r#"[[html class="a" style=color:red]]y[[/html]]"#,
                r#"class="a html-block-iframe""#,
            ),
            (
                r#"[[html data-x="a" class="c"]]y[[/html]]"#,
                r#"class="c html-block-iframe""#,
            ),
            (
                r#"[[html class="a" class="b"]][[/html]]"#,
                r#"class="b html-block-iframe""#,
            ),
            (
                r#"[[html class="a[!--x--]b"]]y[[/html]]"#,
                r#"class="ab html-block-iframe""#,
            ),
        ] {
            let html = render(source);
            assert!(html.contains(expected_attr), "{source}: {html}");
        }
    }

    /// Refcorr113 (`an2_p2_html_block_cross_hide`): `[[/iftags]]` inside `[[html]]` does not trigger inline boundary.
    #[test]
    fn wikidot_refcorr113_html_block_cross_iftags_splits_paragraph() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut text = source.to_owned();
            crate::preprocess(&mut text);
            let tokens = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };
        let html =
            render("[[iftags +missing]]pre\n[[html]]\nin1[[/iftags]]in2\n[[/html]]");
        assert!(
            html.starts_with("<p>[[iftags +missing]]pre</p><p><iframe "),
            "{html}",
        );
        let ctrl = render("[[div]]\n[[html]][[/div]][[/html]]");
        assert!(ctrl.starts_with("<p>[[div]]<br />\n<iframe "), "{ctrl}");
    }

    #[test]
    fn wikidot_html_block_after_line_continuation_and_underscore_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokens = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };
        let cont = render("foo \\\n[[html]]\n<b>h</b>\n[[/html]]");
        assert!(
            cont.starts_with("<p>foo<br />\n<iframe "),
            "line continuation before [[html]] keeps single <br /> in paragraph: {cont}"
        );
        let und = render("foo _\n[[html]]\n<b>h</b>\n[[/html]]");
        assert!(
            und.starts_with("<p>foo<br />\n<br />\n<iframe "),
            "underscore break before [[html]] emits double <br /> in paragraph: {und}"
        );
    }
}
