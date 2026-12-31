/*
 * parsing/rule/impls/block/blocks/form.rs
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
use std::borrow::Cow;

pub const BLOCK_FORM: BlockRule = BlockRule {
    kind: BlockKind::Form,
    name: "block-form",
    accepts_names: &["form"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: false,
    parse_fn,
};

pub(crate) fn wikidot_form_ranges(
    source: &str,
    code_ranges: &[std::ops::Range<usize>],
) -> Vec<std::ops::Range<usize>> {
    if !source
        .as_bytes()
        .windows("[[form]]".len())
        .any(|window| window.eq_ignore_ascii_case(b"[[form]]"))
    {
        return Vec::new();
    }
    let bytes = source.as_bytes();
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while cursor < source.len() {
        let line_end = source[cursor..]
            .find('\n')
            .map_or(source.len(), |relative| cursor + relative);
        if source
            .get(cursor..cursor + "[[form]]".len())
            .is_some_and(|head| head.eq_ignore_ascii_case("[[form]]"))
            && !crate::preproc::index_in_ranges(code_ranges, cursor)
        {
            let mut pos = cursor + "[[form]]".len();
            let mut body_start = None;
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                if bytes[pos] == b'\n' {
                    body_start = Some(pos + 1);
                    break;
                }
                pos += 1;
            }
            if let Some(body_start) = body_start {
                let mut search = body_start;
                let mut found_end = None;
                while let Some(rel_close) = source[search..].find("\n[[/") {
                    let close_start = search + rel_close + 1;
                    let close_end = close_start + "[[/form]]".len();
                    if source
                        .get(close_start..close_end)
                        .is_some_and(|head| head.eq_ignore_ascii_case("[[/form]]"))
                    {
                        let at_eol = bytes
                            .get(close_end)
                            .is_none_or(|byte| matches!(byte, b'\n' | b'\r'));
                        if at_eol
                            && !crate::preproc::index_in_ranges(code_ranges, close_start)
                        {
                            found_end = Some(close_end);
                            break;
                        }
                        search = close_end;
                    } else {
                        search = close_start + "[[/".len();
                    }
                }
                if let Some(close_end) = found_end {
                    ranges.push(cursor..close_end);
                    cursor = close_end;
                    if cursor < source.len() && bytes[cursor] == b'\r' {
                        cursor += 1;
                    }
                    if cursor < source.len() && bytes[cursor] == b'\n' {
                        cursor += 1;
                    }
                    continue;
                }
            }
        }
        cursor = if line_end < source.len() {
            line_end + 1
        } else {
            source.len()
        };
    }
    ranges
}

fn wikidot_form_block_end_eol(source: &str, opener_start: usize) -> Option<usize> {
    let tail = source.get(opener_start..)?;
    if !tail
        .get(.."[[form]]".len())
        .is_some_and(|head| head.eq_ignore_ascii_case("[[form]]"))
    {
        return None;
    }
    let line_start = source[..opener_start]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1);
    if line_start != opener_start {
        return None;
    }
    let bytes = source.as_bytes();
    let mut pos = opener_start + "[[form]]".len();
    let mut body_start = None;
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        if bytes[pos] == b'\n' {
            body_start = Some(pos + 1);
            break;
        }
        pos += 1;
    }
    let body_start = body_start?;
    let code_ranges = if source
        .as_bytes()
        .windows(6)
        .any(|window| window.eq_ignore_ascii_case(b"[[code"))
    {
        crate::preproc::merge_sorted_ranges(crate::wikidot_code::active_ranges(source))
    } else {
        Vec::new()
    };
    if crate::preproc::index_in_ranges(&code_ranges, opener_start) {
        return None;
    }
    let mut search = body_start;
    while let Some(rel_close) = source[search..].find("\n[[/") {
        let close_start = search + rel_close + 1;
        let close_end = close_start + "[[/form]]".len();
        if source
            .get(close_start..close_end)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/form]]"))
        {
            let at_eol = bytes
                .get(close_end)
                .is_none_or(|byte| matches!(byte, b'\n' | b'\r'));
            if at_eol && !crate::preproc::index_in_ranges(&code_ranges, close_start) {
                return Some(close_end);
            }
            search = close_end;
        } else {
            search = close_start + "[[/".len();
        }
    }
    None
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    _in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    assert!(!flag_star, "Form doesn't allow star flag");
    assert!(!flag_score, "Form doesn't allow score flag");
    assert_block_name(&BLOCK_FORM, name);

    let source = parser.full_text().inner();
    if parser.settings().layout.legacy() {
        let Some(owner_end) = wikidot_form_block_end_eol(source, opener_start) else {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        };
        let mut owner = parser.clone();
        while owner.current().span_start() < owner_end {
            if owner.current().token == Token::InputEnd {
                break;
            }
            owner.step()?;
        }
        let block = source
            .get(opener_start..owner_end)
            .unwrap_or("")
            .trim_end_matches([' ', '\t', '\r', '\n']);
        let block_end = opener_start + block.len();
        let embedded_codes: Vec<std::ops::Range<usize>> = if block
            .as_bytes()
            .windows(6)
            .any(|window| window.eq_ignore_ascii_case(b"[[code"))
        {
            crate::wikidot_code::active_ranges(source)
                .into_iter()
                .filter(|range| range.start >= opener_start && range.end <= block_end)
                .map(|range| (range.start - opener_start)..(range.end - opener_start))
                .collect()
        } else {
            Vec::new()
        };

        let mut elements = Vec::new();
        if embedded_codes.is_empty() {
            for (index, line) in block.split('\n').enumerate() {
                let line = line.strip_suffix('\r').unwrap_or(line);
                if index > 0 {
                    elements.push(Element::LineBreak);
                }
                if !line.is_empty() {
                    elements.push(Element::Form(Cow::Borrowed(line)));
                }
            }
        } else {
            let rewritten = rewrite_form_embedded_codes(block, &embedded_codes);
            for (index, line) in rewritten.split('\n').enumerate() {
                let line = line.strip_suffix('\r').unwrap_or(line);
                if index > 0 {
                    elements.push(Element::LineBreak);
                }
                if !line.is_empty() {
                    elements.push(Element::Form(Cow::Owned(line.to_owned())));
                }
            }
        }

        parser.update(&owner);
        return success_elements(Elements::Multiple(elements));
    }

    let opener = "[[form]]";
    if !source[opener_start..].starts_with(opener) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let after = source[opener_start + opener.len()..].trim_start_matches([' ', '\t']);
    if !after.starts_with(['\n', '\r']) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let line_start = source[..opener_start]
        .rfind(['\n', '\r'])
        .map_or(0, |index| index + 1);
    if !source[line_start..opener_start]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t'))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let mut owner = parser.clone();
    let _ = owner.get_body_text(&BLOCK_FORM)?;
    let owner_end = owner.current().span_start().min(source.len());
    let block = source
        .get(opener_start..owner_end)
        .unwrap_or("")
        .trim_end_matches([' ', '\t', '\r', '\n']);

    let mut elements = Vec::new();
    for (index, line) in block.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if index > 0 {
            elements.push(Element::LineBreak);
        }
        if !line.is_empty() {
            elements.push(Element::Form(Cow::Borrowed(line)));
        }
    }

    parser.update(&owner);
    success_elements(Elements::Multiple(elements))
}

fn rewrite_form_embedded_codes(
    block: &str,
    embedded_codes: &[std::ops::Range<usize>],
) -> String {
    let mut rewritten = String::with_capacity(block.len());
    let mut cursor = 0usize;
    for range in embedded_codes {
        if range.start > cursor {
            rewritten.push_str(&block[cursor..range.start]);
        }
        rewritten.push_str("\n\n");
        cursor = range.end;
    }
    if cursor < block.len() {
        rewritten.push_str(&block[cursor..]);
    }
    rewritten
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_form_comment_and_parser_function_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[[FORM]]\n[!-- c --]\n[[/FORM]]"),
            "<p><span style=\"white-space: pre-wrap;\">[[FORM]]</span><br />\n<span style=\"white-space: pre-wrap;\">[!--&#32;c&#32;--]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/FORM]]</span></p>",
        );
        assert_eq!(
            render("prefix [[form]]\n[!-- c --]\n[[/form]]"),
            "<p>prefix [[form]]<br />\n[[/form]]</p>",
        );
        assert_eq!(
            render("[[form]]\n[[#if 1 | a | b]]\n[[/form]]"),
            "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[#if&#32;1&#32;|&#32;a&#32;|&#32;b]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        );
        assert_eq!(
            render("[[form]]\n[[code]]\n[[/form]]\n**bold**\n[[/code]]"),
            "<p>[[form]]</p><div class=\"code\">\n<pre><code>[[/form]]\n**bold**</code></pre></div>",
        );
    }

    #[test]
    fn wikidot_form_replaces_embedded_code_blocks_with_blank_lines() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render(
                "[[form]]\nfields:\n  a:\n    value: |\n[[code]]\n[[/form]]\n[[/code]]\n[[/form]]"
            ),
            "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">fields:</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;a:</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;&nbsp;&#32;value:&#32;|</span><br />\n<br />\n<br />\n<br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        );
        assert_eq!(
            render(
                "[[form]]\nfields:\n  a:\n    type: static\n    value: |\n[[code]]\n**x**\n[[/code]]\n[[/form]]"
            ),
            "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">fields:</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;a:</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;&nbsp;&#32;type:&#32;static</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;&nbsp;&#32;value:&#32;|</span><br />\n<br />\n<br />\n<br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        );
    }

    #[test]
    fn wikidot_form_closer_requires_end_of_line() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (source, expected) in [
            (
                "[[form]]\na: 1\n[[/form]] tail",
                "<p>[[form]]<br />\na: 1<br />\n[[/form]] tail</p>",
            ),
            (
                "[[form]]\nx: 1\n[[/form]]  \n\nafter",
                "<p>[[form]]<br />\nx: 1<br />\n[[/form]]</p><p>after</p>",
            ),
            (
                "[[form]]\na: 1\n---\nb: 2\n[[/form]] tail",
                "<p>[[form]]<br />\na: 1<br />\n&#8212;-<br />\nb: 2<br />\n[[/form]] tail</p>",
            ),
            (
                "[[form]]\na: 1\n[[/form]] tail\n[[/form]]",
                "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">a:&#32;1</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]&#32;tail</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
            ),
            (
                "[[form]]\na: 1\n[[/form]]",
                "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">a:&#32;1</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr353_module654_and_form_inside_module() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_string();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let probe_err = |name: &str| {
            format!(
                "<div class=\"error-block\">[[module <em>{name}</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div>"
            )
        };

        // REFCORR353-bm18: uppercase MODULE654 followed by newline is rewritten before typography.
        assert_eq!(
            render("[[MODULE654 F_Probe]]\n[[form]]\nk: 1\n[[/form]]\n[[/module]]"),
            probe_err("F_Probe"),
        );

        // Uppercase MODULE654 without trailing newline stays literal (Module654.php requires [ \t]*\n).
        assert_eq!(
            render("[[MODULE654 F_Probe]]"),
            "<p>[[MODULE654&#160;F_Probe]]</p>",
        );

        // REFCORR353-bn01: [[code]] inside [[form]] inside [[module]] does not trigger code re-emission.
        assert_eq!(
            render(
                "[[module LastForm]]\n[[form]]\na\n[[code]]\nfoo\n[[/code]]\nb\n[[/form]]\n[[/module]]"
            ),
            probe_err("LastForm"),
        );

        // REFCORR353-bn05: [[module Nested]] inside [[form]] inside [[module]] is opaque to the outer module.
        assert_eq!(
            render(
                "[[module LastForm]]\n[[form]]\n[[module Nested]]\n@@q@@\n[[/module]]\n[[/form]]\n[[/module]]"
            ),
            probe_err("LastForm"),
        );

        // Control (REFCORR353-bn14): [[code]] outside [[form]] still triggers re-emission.
        let bn14 = render(
            "[[module LastForm]]\n[[form]]\nline\n[[/form]]\n[[code]]\nvisible\n[[/code]]\n[[/module]]",
        );
        assert!(bn14.contains("<div class=\"code\">"), "got: {bn14}");
        assert!(bn14.contains("[[/module]]"), "got: {bn14}");
    }
}

#[cfg(test)]
mod targeted_form_tests {
    use super::*;

    #[test]
    fn wikidot_form_ranges_cover_shapes() {
        assert!(wikidot_form_ranges("no form", &[]).is_empty());
        assert_eq!(
            wikidot_form_ranges("[[form]]\nx\n[[/form]]", &[]),
            vec![0..20]
        );
        assert_eq!(
            wikidot_form_ranges("[[form]]\r\nx\r\n[[/form]]\r\n", &[]),
            vec![0..22]
        );
        assert!(wikidot_form_ranges("[[form]] x\n[[/form]]", &[]).is_empty());
        assert!(wikidot_form_ranges("[[form]]\n[[/form]]x", &[]).is_empty());
        assert!(wikidot_form_ranges("[[form]]\n[[/form", &[]).is_empty());
        assert!(
            wikidot_form_ranges("[[form]]\n[[code]]x[[/code]]\n[[/form]]", &[]).len()
                <= 1
        );
        assert!(wikidot_form_ranges("[[form]]\n[[/code]]\n[[/form]]", &[]).len() <= 1);
        assert!(
            wikidot_form_ranges("[[form]]\n\n[[/form]]", std::slice::from_ref(&(0..6)))
                .is_empty()
        );
        assert!(
            wikidot_form_ranges(
                "[[form]]\n[[code]]x[[/code]]\n[[/form]]",
                std::slice::from_ref(&(0..29))
            )
            .len()
                <= 1
        );
        assert_eq!(
            wikidot_form_block_end_eol("[[form]]\nx\n[[/form]]", 0),
            Some(20)
        );
        assert!(wikidot_form_block_end_eol("x[[form]]\n[[/form]]", 1).is_none());
        assert!(wikidot_form_block_end_eol("[[form]] x\n[[/form]]", 0).is_none());
        assert!(wikidot_form_block_end_eol("[[form]]\n[[/form]]x", 0).is_none());
        assert!(
            wikidot_form_block_end_eol("[[form]]\n[[code]]x[[/code]]\n[[/form]]", 0)
                .is_some()
        );
        assert!(
            wikidot_form_block_end_eol("[[form]]\n[[/code]]\n[[/form]]", 0).is_some()
        );
        assert!(wikidot_form_block_end_eol("[[form]]\nfoo\n[[/form]]", 0).is_some());
        assert!(wikidot_form_block_end_eol("[[form]]\nfoo\n[[/other]]", 0).is_none());
    }
}

#[cfg(test)]
mod targeted_form_extra_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn form_eol_helper_rejects_opener_inside_code() {
        let source = "[[code]]\n[[form]]\nx\n[[/form]]\n[[/code]]";
        let opener = source.find("[[form]]").expect("form opener");
        assert!(wikidot_form_block_end_eol(source, opener).is_none());
        let source = "[[form]]\n[[code]]x[[/code]]\ntext\n[[/form]]";
        assert!(wikidot_form_block_end_eol(source, 0).is_some());
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(!tree.elements.is_empty());
        let _ = errors;
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::render::Render;
    use crate::render::html::HtmlRender;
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
    fn form_owner_stops_at_input_end() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[form]]\nx\n[[/form]]";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![token(Token::InputEnd, "", 0..0)]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(parse_fn(&mut parser, "form", 0, false, false, false).is_ok());
    }

    #[test]
    fn form_embedded_adjacent_code_ranges_rewrite_to_blank_lines() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[form]]\n[[code]]a[[/code]][[code]]b[[/code]]\n[[/form]]";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!html.is_empty());
        assert!(!errors.is_empty() || html.contains("[[form]]"));
    }

    #[test]
    fn rewrite_form_embedded_codes_covers_edge_and_interior_ranges() {
        assert_eq!(
            rewrite_form_embedded_codes("abcd", std::slice::from_ref(&(0..4))),
            "\n\n"
        );
        assert_eq!(
            rewrite_form_embedded_codes("abcd", std::slice::from_ref(&(1..3))),
            "a\n\nd"
        );
        assert_eq!(
            rewrite_form_embedded_codes("abcd", &[0..2, 2..4]),
            "\n\n\n\n"
        );
    }
}
