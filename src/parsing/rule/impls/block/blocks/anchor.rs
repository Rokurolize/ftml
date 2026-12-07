/*
 * parsing/rule/impls/block/blocks/anchor.rs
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
    clear_wikidot_space_only_fused_open, follows_separator_or_line_start,
    is_ascii_separator,
};
use crate::parsing::inline_scope::{
    WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE,
};
use crate::parsing::strip_newlines;
use crate::tree::{AnchorTarget, PartialElement};

pub const BLOCK_ANCHOR: BlockRule = BlockRule {
    kind: BlockKind::Anchor,
    name: "block-anchor",
    accepts_names: &["a", "anchor"],
    accepts_star: true,
    accepts_score: true,
    accepts_newlines_outside_body: false,
    parse_fn,
};

fn anchor_closers_eaten_by_code_token(source: &str, from: usize) -> bool {
    let mut saw_closer = false;
    let mut pos = from.min(source.len());
    while let Some(rel) = source.get(pos..).and_then(|suffix| suffix.find("[[/")) {
        let start = pos + rel;
        let Some(rest) = source.get(start + 3..) else {
            break;
        };
        let Some(close_rel) = rest.find("]]") else {
            break;
        };
        let name = rest[..close_rel].trim();
        let end = start + 3 + close_rel + 2;
        if name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor") {
            saw_closer = true;
            if !wikidot_shielded_code_contains(source, start) {
                return false;
            }
        }
        pos = end;
    }
    saw_closer
}

fn wikidot_monospace_token_contains(source: &str, position: usize) -> bool {
    let mut cursor = 0;
    while let Some(rel) = source.get(cursor..).and_then(|rest| rest.find("@@")) {
        let open = cursor + rel;
        let body_start = open + 2;
        let Some(close_rel) = source.get(body_start..).and_then(|rest| rest.find("@@"))
        else {
            return false;
        };
        let close = body_start + close_rel;
        if (body_start..close).contains(&position) {
            return true;
        }
        cursor = close + 2;
    }
    false
}

fn wikidot_shielded_code_contains(source: &str, position: usize) -> bool {
    crate::parsing::rule::impls::wikidot_code_token_contains(source, position)
        || wikidot_monospace_token_contains(source, position)
}

fn wikidot_ascii_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn wikidot_ascii_case_eq(bytes: &[u8], start: usize, text: &[u8]) -> bool {
    bytes
        .get(start..start + text.len())
        .is_some_and(|slice| slice.eq_ignore_ascii_case(text))
}

fn wikidot_anchor_opener_at(source: &str, start: usize) -> Option<(usize, bool)> {
    let bytes = source.as_bytes();
    if !wikidot_ascii_case_eq(bytes, start, b"[[a") {
        return None;
    }
    let mut pos = start + 3;
    let scored = bytes.get(pos) == Some(&b'_');
    if scored {
        pos += 1;
    }
    if bytes
        .get(pos)
        .is_some_and(|byte| wikidot_ascii_whitespace(*byte))
    {
        while bytes
            .get(pos)
            .is_some_and(|byte| wikidot_ascii_whitespace(*byte))
        {
            pos += 1;
        }
        if bytes
            .get(pos)
            .is_none_or(|byte| wikidot_ascii_whitespace(*byte) || *byte == b']')
        {
            return None;
        }
        while bytes.get(pos).is_some_and(|byte| *byte != b']') {
            pos += 1;
        }
    }
    if bytes.get(pos) == Some(&b']') && bytes.get(pos + 1) == Some(&b']') {
        Some((pos + 2, scored))
    } else {
        None
    }
}

fn wikidot_anchor_opener_in_range(
    source: &str,
    from: usize,
    limit: usize,
) -> Option<(usize, usize, bool)> {
    let mut pos = from;
    while pos + 3 <= limit {
        let rel = source.get(pos..limit)?.find("[[")?;
        let start = pos + rel;
        if let Some((end, scored)) = wikidot_anchor_opener_at(source, start)
            && end <= limit
            && !wikidot_shielded_code_contains(source, start)
        {
            return Some((start, end, scored));
        }
        pos = start + 2;
    }
    None
}

fn wikidot_anchor_closer_after(source: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut pos = from.min(source.len());
    while let Some(rel) = source.get(pos..).and_then(|suffix| suffix.find("[[/")) {
        let start = pos + rel;
        if wikidot_ascii_case_eq(bytes, start, b"[[/a]]")
            && !wikidot_shielded_code_contains(source, start)
        {
            return Some((start, start + 6));
        }
        pos = start + 3;
    }
    None
}

fn wikidot_anchor_opener_is_php_active(source: &str, target: usize) -> bool {
    let mut cursor = 0;
    while cursor < source.len() {
        let Some((open, open_end, scored)) =
            wikidot_anchor_opener_in_range(source, cursor, source.len())
        else {
            return false;
        };
        if open > target {
            return false;
        }
        let Some((close, close_end)) = wikidot_anchor_closer_after(source, open_end)
        else {
            return false;
        };
        if open == target {
            return true;
        }
        if target < close_end {
            return !scored
                && wikidot_anchor_opener_in_range(source, open_end, close)
                    .is_some_and(|(inner, _, _)| inner == target);
        }
        cursor = close_end;
    }
    false
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing anchor block (name '{name}', in-head {in_head}, star {flag_star})");
    assert_block_name(&BLOCK_ANCHOR, name);
    if parser.settings().layout.legacy() && flag_star {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let arguments = parser.get_head_map_wikidot(&BLOCK_ANCHOR, in_head)?;
    let injected_footer = parser.settings().layout.legacy()
        && parser.full_text().inner()[opener_start..parser.current().span.start]
            .contains(crate::tree::WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_SENTINEL);
    if injected_footer {
        parser.set_footnote_block();
    }
    if parser.settings().layout.legacy()
        && parser.fused_name_residual().is_some()
        && clear_wikidot_space_only_fused_open(parser, opener_start, name)?
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy() && !parser.has_body_end_block(&BLOCK_ANCHOR) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if name.eq_ignore_ascii_case("a") && parser.settings().layout.legacy() {
        if !wikidot_anchor_opener_is_php_active(parser.full_text().inner(), opener_start)
        {
            return Err(
                parser.make_err(ParseErrorKind::AnchorBlockWithInsufficientClosers)
            );
        }
    } else if (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
        && !flag_score
    {
        let full = parser.full_text().inner();
        let remaining = crate::parsing::parser::wikidot_remaining_anchor_closer_markers(
            full,
            opener_start,
            parser.settings().layout.legacy(),
        );
        let depth_before = crate::parsing::parser::wikidot_anchor_block_open_depth_before(
            full,
            opener_start,
        );
        if remaining <= depth_before {
            return Err(
                parser.make_err(ParseErrorKind::AnchorBlockWithInsufficientClosers)
            );
        }
    }
    // A greedy iframe URL tail can absorb the anchor's only closer; live then
    // leaves the opener literal instead of dropping the open tag.
    if parser.settings().layout.legacy()
        && parser.wikidot_greedy_tail_eats_closers(opener_start, &["a", "anchor"])
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
        && anchor_closers_eaten_by_code_token(parser.full_text().inner(), opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let mut attributes = if parser.settings().layout.legacy() {
        arguments.to_wikidot_anchor_attribute_map(parser.settings())
    } else {
        arguments.to_attribute_map(parser.settings())
    };
    if injected_footer {
        attributes.insert_raw(
            cow!(crate::tree::WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_MARKER),
            cow!(""),
        );
    }

    let target = if flag_star {
        Some(AnchorTarget::NewTab)
    } else {
        None
    };

    let legacy = parser.settings().layout.legacy();
    let source = parser.full_text().inner();
    let body_source_start = parser.current().span.start;
    let anchor_body_start = source
        .get(..body_source_start)
        .and_then(|source| source.rfind("]]"))
        .map(|close| close + 2);

    if legacy && name.eq_ignore_ascii_case("a") {
        let mut attributes = attributes;
        if flag_score {
            attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, cow!(""));
            let starts_next_physical_line = matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            );
            if starts_next_physical_line || arguments.has_empty_key() {
                attributes.insert(WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE, cow!(""));
            }
        }
        let source = parser.full_text().inner();
        let head_start = opener_start + 2;
        let fused_surplus = parser.fused_name_residual().is_some_and(|position| {
            position == head_start + name.len() + 3
                && source.get(head_start..head_start + name.len()) == Some(name)
                && source.as_bytes().get(head_start + name.len()) == Some(&b']')
        });
        if fused_surplus {
            parser.clear_fused_name_residual();
        }
        parser.enter_wikidot_anchor_body();
        let anchor =
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, target));
        if fused_surplus {
            return ok!(Elements::Multiple(vec![anchor, text!("]")]));
        }
        if !in_head {
            let source = parser.full_text().inner();
            let leading_separator = source[..parser.current().span.start]
                .rfind("]]")
                .map(|close| close + 2)
                .is_some_and(|body_start| {
                    source[body_start..].starts_with(is_ascii_separator)
                        && !follows_separator_or_line_start(&source[..opener_start])
                });
            if leading_separator {
                return ok!(Elements::Multiple(vec![text!(" "), anchor]));
            }
        }
        return ok!(anchor);
    }

    let (mut elements, errors, paragraph_safe) =
        parser.get_body_elements(&BLOCK_ANCHOR, false)?.into();
    let fused_close = parser.wikidot_body_closed_with_fused_close(&BLOCK_ANCHOR);
    let body_source = anchor_body_start.and_then(|start| {
        let close_end = parser.current().span.start;
        let close_start = source.get(..close_end)?.rfind("[[/")?;
        source.get(start..close_start)
    });
    let body_has_content =
        body_source.is_some_and(|body| !body.trim_matches(is_ascii_separator).is_empty());
    let leading_separator = legacy
        && body_source.is_some_and(|body| body.starts_with(is_ascii_separator))
        && !follows_separator_or_line_start(&source[..opener_start]);
    let trailing_separator = legacy
        && body_has_content
        && body_source.is_some_and(|body| body.ends_with(is_ascii_separator))
        && !matches!(
            parser.current().token,
            Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
        );
    if legacy && body_source.is_some_and(|body| body.starts_with(is_ascii_separator)) {
        trim_leading_separator(&mut elements);
    }
    if legacy && body_source.is_some_and(|body| body.ends_with(is_ascii_separator)) {
        trim_trailing_separator(&mut elements);
    }
    if flag_score {
        strip_newlines(&mut elements);
        if parser.settings().layout.legacy()
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
        {
            parser.step()?;
        }
    }

    let element = Element::Anchor {
        elements,
        attributes,
        target,
    };
    let output = match (leading_separator, trailing_separator) {
        (false, false) => Elements::Single(element),
        (true, false) => Elements::Multiple(vec![text!(" "), element]),
        (false, true) => Elements::Multiple(vec![element, text!(" ")]),
        (true, true) => Elements::Multiple(vec![text!(" "), element, text!(" ")]),
    };

    let output = if fused_close {
        match output {
            Elements::Single(element) => Elements::Multiple(vec![element, text!("]")]),
            Elements::Multiple(mut elements) => {
                elements.push(text!("]"));
                Elements::Multiple(elements)
            }
            Elements::None => Elements::Multiple(vec![text!("]")]),
        }
    } else {
        output
    };

    success_elements_with_paragraph_safety(
        paragraph_safe || (flag_score && parser.settings().layout.legacy()),
        output,
        errors,
    )
}

fn trim_leading_separator(elements: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = elements.first_mut() {
        let trimmed = text.trim_start_matches(is_ascii_separator).len();
        if trimmed == text.len() {
            return;
        }
        if trimmed == 0 {
            elements.remove(0);
        } else {
            let start = text.len() - trimmed;
            text.to_mut().drain(..start);
            return;
        }
    }
}

fn trim_trailing_separator(elements: &mut Vec<Element<'_>>) {
    while let Some(Element::Text(text)) = elements.last_mut() {
        let trimmed = text.trim_end_matches(is_ascii_separator).len();
        if trimmed == text.len() {
            return;
        }
        if trimmed == 0 {
            elements.pop();
        } else {
            text.to_mut().truncate(trimmed);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_with_layout(source: &str, layout: Layout) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    fn render(source: &str) -> String {
        render_with_layout(source, Layout::Wikidot)
    }

    #[test]
    fn wikidot_scored_anchor_keeps_nested_opener_literal() {
        assert_eq!(
            render(r#"[[a_ href="/1"]]a [[span]]x[[/span]] [[a href="/2"]]b[[/a]]"#),
            r#"<a href="/1">a <span>x</span> [[a href=&quot;/2&quot;]]b</a>"#,
        );
        assert_eq!(
            render(r#"[[a_ href="/1"]]a [[a href="/2"]]b[[/a]] c[[/a]]"#),
            r#"<p><a href="/1">a [[a href=&quot;/2&quot;]]b</a> c[[/a]]</p>"#,
        );
    }

    #[test]
    fn wikidot_plain_anchor_adopts_unclosed_nested_opener() {
        assert_eq!(
            render(r#"[[a href="/A"]]x[[a href="/B"]]y[[/a]]"#),
            r#"<p><a href="/A">x</a><a href="/B">y</a></p>"#,
        );
    }

    #[test]
    fn wikidot_plain_anchor_adopts_only_first_nested_opener() {
        assert_eq!(
            render(
                r#"[[a href="/1"]]a [[a href="/2"]]b [[a href="/3"]]c[[/a]] d[[/a]] e[[/a]]"#
            ),
            r#"<p><a href="/1">a </a><a href="/2">b [[a href=&quot;/3&quot;]]c</a> d e[[/a]]</p>"#,
        );
        assert_eq!(
            render(r#"[[a href="/1"]]a [[a_ href="/2"]]b[[/a]] c[[/a]]"#),
            r#"<p><a href="/1">a </a><a href="/2">b</a> c</p>"#,
        );
    }

    #[test]
    fn wikidot_anchor_preserves_relative_href() {
        assert_eq!(
            render(r#"[[a href="some-page"]]click[[/a]]"#),
            r#"<p><a href="some-page">click</a></p>"#,
        );
    }

    #[test]
    fn wikidot_anchor_moves_authored_boundary_whitespace_outside() {
        let cases = [
            (
                "leading space inside second anchor",
                "[[a]]one[[/a]][[a]] two[[/a]]",
                "<p><a href=\"\">one</a> <a href=\"\">two</a></p>",
            ),
            (
                "leading space after text",
                "x[[a]] one[[/a]]y",
                "<p>x <a href=\"\">one</a>y</p>",
            ),
            (
                "leading space merges with authored space",
                "x [[a]]  two[[/a]]",
                "<p>x <a href=\"\">two</a></p>",
            ),
            (
                "leading space at line start is dropped",
                "[[a]] one [[/a]]",
                "<p><a href=\"\">one</a></p>",
            ),
            (
                "trailing space before text",
                "x [[a]]one [[/a]]y",
                "<p>x <a href=\"\">one</a> y</p>",
            ),
            (
                "repeated trailing whitespace collapses once",
                "x [[a]]one \t[[/a]]y",
                "<p>x <a href=\"\">one</a> y</p>",
            ),
            (
                "trailing space merges with authored space",
                "x [[a]]one [[/a]] y",
                "<p>x <a href=\"\">one</a> y</p>",
            ),
            (
                "trailing space at line end is dropped",
                "x [[a]]one [[/a]]\ny",
                "<p>x <a href=\"\">one</a><br />\ny</p>",
            ),
            (
                "adjacent anchors share one separator",
                "[[a]]x[[/a]][[a]] one [[/a]][[a]] two [[/a]]",
                "<p><a href=\"\">x</a> <a href=\"\">one</a> <a href=\"\">two</a></p>",
            ),
            (
                "space between anchors",
                "[[a]]one[[/a]] [[a]]two[[/a]]",
                "<p><a href=\"\">one</a> <a href=\"\">two</a></p>",
            ),
            (
                "truly adjacent anchors",
                "[[a]]one[[/a]][[a]]two[[/a]]",
                "<p><a href=\"\">one</a><a href=\"\">two</a></p>",
            ),
            (
                "formatting before trailing space",
                "x [[a]]**one** [[/a]]y",
                "<p>x <a href=\"\"><strong>one</strong></a> y</p>",
            ),
            (
                "nested formatting after leading space",
                "x[[a]] **two**[[/a]]",
                "<p>x <a href=\"\"><strong>two</strong></a></p>",
            ),
            (
                "CJK label after leading space",
                "x[[a]] 日本語[[/a]]",
                "<p>x <a href=\"\">日本語</a></p>",
            ),
            (
                "whitespace-only body",
                "x [[a]] [[/a]]y",
                "<p>x <a href=\"\"></a>y</p>",
            ),
            (
                "nonbreaking spaces stay inside",
                "x [[a]]\u{a0}two\u{a0}[[/a]]y",
                "<p>x <a href=\"\">&#160;two&#160;</a>y</p>",
            ),
            (
                "tab",
                "x[[a]]\ttwo\t[[/a]]y",
                "<p>x <a href=\"\">two</a> y</p>",
            ),
        ];

        for (case, source, expected) in cases {
            assert_eq!(render(source), expected, "{case}");
        }
    }

    #[test]
    fn wikidot_anchor_discards_title_attribute() {
        let source = r#"[[a href="https://example.com/" title="Label"]]Label[[/a]]"#;
        assert_eq!(
            render(source),
            r#"<p><a href="https://example.com/">Label</a></p>"#,
        );
        assert_eq!(
            render_with_layout(source, Layout::Wikijump),
            r#"<p><a class="wj-anchor" href="https://example.com/" title="Label">Label</a></p>"#,
        );
    }

    #[test]
    fn wikijump_anchor_alias_remains_active() {
        assert_eq!(
            render_with_layout(
                r#"[[anchor href="some-page"]]click[[/anchor]]"#,
                Layout::Wikijump,
            ),
            r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
        );
        assert_eq!(
            render_with_layout(
                r#"[[a href="some-page"]]click[[/anchor]]"#,
                Layout::Wikijump,
            ),
            r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
        );
        assert_eq!(
            render_with_layout(
                r#"[[anchor href="some-page"]]click[[/a]]"#,
                Layout::Wikijump,
            ),
            r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
        );
    }

    #[test]
    fn wikidot_canonical_anchor_rejects_alias_closer() {
        assert_eq!(
            render(r#"[[a href="https://example.com"]]Canonical opener[[/anchor]]"#),
            concat!(
                r#"<p>[[a href=&quot;<a href="https://example.com">https://example.com</a>"#,
                r#"&quot;]]Canonical opener[[/anchor]]</p>"#,
            ),
        );
    }

    #[test]
    fn wikidot_star_anchor_stays_literal() {
        let html = render(r#"[[*a href="some-page"]]click[[/a]]"#);
        assert!(
            html.contains("[[*a href=&quot;some-page&quot;]]click[[/a]]"),
            "{html}"
        );
    }

    #[test]
    fn wikidot_anchor_preserves_live_dangerous_href_normalization() {
        for (href, expected) in [
            ("javascript:alert(1)", "javascript:alert-1"),
            ("javascript: alert(1)", "javascript:alert-1"),
            ("javascript : alert(1)", "javascript:alert-1"),
            ("java script:alert(1)", "java-script:alert-1"),
        ] {
            assert_eq!(
                render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
                format!(r#"<p><a href="{expected}">click</a></p>"#),
            );
        }
    }

    #[test]
    fn wikidot_anchor_star_href_verbatim_opens_new_tab() {
        assert_eq!(
            render(
                r#"[[a href="*https://creativecommons.org/licenses/by-sa/3.0/deed.ja" class="cc cc-by-sa"]]@@@@[[/a]]"#,
            ),
            r#"<p><a class="cc cc-by-sa" href="https://creativecommons.org/licenses/by-sa/3.0/deed.ja" target="_blank"></a></p>"#,
        );
        for (href, expected_href) in [
            ("*#frag", "#frag"),
            ("*/some-path", "/some-path"),
            ("*mailto:someone@example.com", "mailto:someone@example.com"),
            ("*ftp://example.com/f", "ftp://example.com/f"),
        ] {
            assert_eq!(
                render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
                format!(r#"<p><a href="{expected_href}" target="_blank">click</a></p>"#),
                "{href}",
            );
        }
    }

    #[test]
    fn wikidot_anchor_star_href_non_verbatim_gets_no_target() {
        for (href, expected_href) in [
            ("*some-page", "some-page"),
            ("*javascript:alert(1)", "javascript:alert-1"),
            ("*page name with spaces", "page-name-with-spaces"),
            ("**https://example.com/", "https:example-com"),
            ("*", ""),
        ] {
            assert_eq!(
                render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
                format!(r#"<p><a href="{expected_href}">click</a></p>"#),
                "{href}",
            );
        }
    }

    #[test]
    fn wikidot_anchor_star_href_yields_to_authored_target() {
        assert_eq!(
            render(r#"[[a href="*https://example.com/" target="_self"]]click[[/a]]"#),
            r#"<p><a href="https://example.com/" target="_self">click</a></p>"#,
        );
    }

    #[test]
    fn wikidot_score_anchor_consumes_following_newlines() {
        let html = render(concat!(
            "EMPTY [[a_]][[/a]]\n",
            "BASIC [[a_ href=\"some-page\"]]\nclick\n[[/a]]\n",
            "ATTRS [[a_ href=\"https://example.com\"]]my link[[/a]]\n\n",
            "**BOTH**",
        ));
        assert_eq!(
            html,
            concat!(
                "<p>EMPTY <a href=\"\"></a>",
                "BASIC <a href=\"some-page\">click</a>",
                "ATTRS <a href=\"https://example.com\">my link</a>",
                "<strong>BOTH</strong></p>",
            ),
        );
    }
}
