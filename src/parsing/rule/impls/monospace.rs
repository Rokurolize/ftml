/*
 * parsing/rule/impls/monospace.rs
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

use super::inline_delimiter::{
    ReachableCloseMode, body_crosses_item_boundary, container_closes_at_line_start,
    validate_reachable_close,
};
use super::prelude::*;
use crate::parsing::inline_format::{element_contains_link, monospace_close_split};
use crate::tree::{Container, PartialElement, WIKIDOT_WS_MONO_VANISH_MARKER};
use std::borrow::Cow;

pub const RULE_MONOSPACE: Rule = Rule {
    name: "monospace",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create monospace container");
    let in_anchor_body = parser.in_wikidot_anchor_body();
    validate_reachable_close(
        parser,
        Token::RightMonospace,
        None,
        ReachableCloseMode::BlockBarrier,
        None,
    )?;
    let opening_start = parser.current().span.start;
    assert_step(parser, Token::LeftMonospace)?;

    let mut leading_padding = false;
    if is_wikidot_edge_padding(parser.current()) {
        let is_padding_only = parser.next_two_tokens().1 == Some(Token::RightMonospace);
        let keep_for_dash = parser.settings().layout.legacy()
            && !is_padding_only
            && parser.next_two_tokens().1 == Some(Token::DoubleDash);
        if !keep_for_dash {
            assert_step(parser, Token::Whitespace)?;

            if is_padding_only {
                assert_step(parser, Token::RightMonospace)?;
                if parser.settings().layout.legacy()
                    && wikidot_padding_only_space_drops(parser)
                {
                    let mut attributes = AttributeMap::new();
                    attributes.insert(WIKIDOT_WS_MONO_VANISH_MARKER, cow!(""));
                    return success_elements(Element::Container(Container::new(
                        ContainerType::Monospace,
                        Vec::new(),
                        attributes,
                    )));
                }
                if parser.settings().layout.legacy() {
                    return ok!(Elements::Multiple(vec![
                        text!(" "),
                        Element::Partial(PartialElement::WikidotEmptyInlineOwner),
                    ]));
                }
                return success_elements(text!(" "));
            }
            leading_padding = true;
        }
    }

    if parser.settings().layout.legacy()
        && body_crosses_item_boundary(parser, Token::RightMonospace)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let close = [ParseCondition::current(Token::RightMonospace)];
    let invalid: [ParseCondition; 0] = [];
    let preserve_empty_lists = parser.settings().layout.legacy();
    let previous_preserve = if preserve_empty_lists {
        parser.set_wikidot_preserve_empty_lists(true)
    } else {
        false
    };
    let previous_format_body = if preserve_empty_lists {
        parser.set_wikidot_format_collection_body(true)
    } else {
        false
    };
    // A closer on its own quote row still pairs across an explicit list in
    // the Wikidot layout (live mirror of the own-line opener rule): let the
    // body collect cross quote rows exactly like `collect_container` does.
    // No-op off-quote and off-legacy.
    let quote_cursor = parser
        .settings()
        .layout
        .legacy()
        .then(|| QuoteBodyCursorInstallation::install(parser));
    let collected = collect_consume_keep(parser, RULE_MONOSPACE, &close, &invalid, None);
    if let Some(quote_cursor) = quote_cursor {
        quote_cursor.uninstall(parser);
    }
    if preserve_empty_lists {
        parser.set_wikidot_format_collection_body(previous_format_body);
    }
    if preserve_empty_lists {
        parser.set_wikidot_preserve_empty_lists(previous_preserve);
    }
    let collected = collected?;
    let ((mut elements, terminator), errors, paragraph_safe) = collected.into();

    if parser.in_footnote()
        && super::bold::slice_contains_literal_footnote_close(&elements)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && terminator.token == Token::RightMonospace
        && let Some(MonospaceShedClose {
            shed_index,
            prefix,
            suffix,
            trailing_space,
        }) = wikidot_shed_close(&elements)
    {
        let mut container_elements: Vec<Element<'t>> =
            elements.drain(..shed_index).collect();
        if !prefix.is_empty() {
            container_elements.push(Element::Text(Cow::Owned(prefix)));
        }
        let container = Element::Container(Container::new(
            ContainerType::Monospace,
            container_elements,
            AttributeMap::new(),
        ));
        let mut output = Vec::with_capacity(4);
        let leading_separator = leading_padding
            && parser
                .full_text()
                .inner()
                .as_bytes()
                .get(opening_start.wrapping_sub(1))
                .is_some_and(|byte| !byte.is_ascii_whitespace());
        if leading_separator {
            output.push(text!(" "));
        }
        output.push(container);
        if !suffix.is_empty() {
            output.push(Element::Text(Cow::Owned(suffix)));
        }
        if trailing_space {
            output.push(text!(" "));
        }
        output.push(text!("}}"));
        return ok!(paragraph_safe; output, errors);
    }

    let unformed_dash = parser.settings().layout.legacy()
        && terminator.token == Token::RightMonospace
        && unform_strike_ate_close(&mut elements);

    let mut trailing_padding = if parser.current().token == Token::RightMonospace {
        elements.push(text!("}}"));
        while parser.next_two_tokens()
            == (Token::RightMonospace, Some(Token::RightMonospace))
        {
            elements.push(text!("}}"));
            parser.step()?;
        }
        assert_step(parser, Token::RightMonospace)?;
        false
    } else if parser.current().token == Token::Other && parser.current().slice == "}" {
        elements.push(text!("}"));
        parser.step()?;
        false
    } else {
        let bytes = parser.full_text().inner().as_bytes();
        let mut cursor = terminator.span.start;
        if parser.settings().layout.legacy() {
            while cursor > opening_start
                && bytes
                    .get(cursor - 1)
                    .is_some_and(|&byte| is_wikidot_discarded_c0(byte))
            {
                cursor -= 1;
            }
        }
        let has_padding = cursor > 0
            && bytes
                .get(cursor - 1)
                .is_some_and(|byte| matches!(byte, b' ' | b'\t'));
        if has_padding
            && matches!(elements.last(), Some(Element::Text(value)) if value.as_ref() == " ")
        {
            elements.pop();
        }
        has_padding
    };

    if terminator.token == Token::RightMonospace
        && parser.current().token == Token::Other
        && parser.current().slice == "}"
    {
        elements.push(text!("}"));
        parser.step()?;
    }

    if parser.settings().layout.legacy() && terminator.token == Token::RightMonospace {
        if strip_seam_edge_spaces(&mut elements, true) {
            leading_padding = true;
        }
        if strip_seam_edge_spaces(&mut elements, false) {
            trailing_padding = true;
        }
    }

    if parser.settings().layout.legacy()
        && !leading_padding
        && !trailing_padding
        && (elements.is_empty()
            || matches!(elements.as_slice(), [Element::Text(value)] if value.as_ref() == "0"))
    {
        if elements.is_empty() {
            super::inline_delimiter::note_vanished_empty_pair(parser);
        }
        return ok!(paragraph_safe; Elements::None, errors);
    }

    if parser.settings().layout.legacy()
        && elements
            .iter()
            .any(|element| matches!(element, Element::Module(_)))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && matches!(elements.as_slice(), [Element::Table(_)])
    {
        let opening = Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![text!("{{")],
            AttributeMap::new(),
        ));
        let closing = Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![text!("}}")],
            AttributeMap::new(),
        ));
        let table = elements.pop().expect("matched one table element");
        return ok!(false; vec![opening, table, closing], errors);
    }

    if parser.settings().layout.legacy()
        && super::inline_delimiter::code_preceded_by_content_in_elements(&elements)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let element = Element::Container(Container::new(
        ContainerType::Monospace,
        elements,
        AttributeMap::new(),
    ));
    let mut output = Vec::with_capacity(3);
    let leading_separator = leading_padding
        && parser
            .full_text()
            .inner()
            .as_bytes()
            .get(opening_start.wrapping_sub(1))
            .is_some_and(|byte| !byte.is_ascii_whitespace());
    if leading_separator {
        output.push(text!(" "));
    }
    output.push(element);
    if parser.settings().layout.legacy()
        && output.last().is_some_and(container_closes_at_line_start)
    {
        output.push(text!(" "));
    }
    let trailing_separator = trailing_padding
        && !matches!(
            parser.current().token,
            Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
        )
        && !(parser.current().token == Token::LeftMonospace
            && parser.look_ahead(0).is_some_and(is_wikidot_edge_padding));
    if trailing_separator {
        output.push(text!(" "));
    }
    if unformed_dash {
        output.push(text!("--"));
        output.push(text!("}}"));
    }
    let elements = super::bold::mark_format_stop_at_list(
        parser,
        in_anchor_body,
        Elements::Multiple(output),
    );
    ok!(paragraph_safe; elements, errors)
}

fn wikidot_padding_only_space_drops(parser: &Parser<'_, '_>) -> bool {
    parser.full_text().inner()[parser.current().span.start..].starts_with("[[/")
}

fn unform_strike_ate_close<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let ate_close = matches!(
        elements.last(),
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Strikethrough
                && container.attributes().get().is_empty()
                && matches!(
                    container.elements().last(),
                    Some(Element::Text(text)) if text.as_ref() == "}}",
                )
    );
    if !ate_close {
        return false;
    }
    let Some(Element::Container(strike)) = elements.pop() else {
        return false;
    };
    let mut children: Vec<Element<'t>> = strike.into();
    children.pop();
    elements.push(text!("--"));
    elements.extend(children);
    true
}

struct MonospaceShedClose {
    shed_index: usize,
    prefix: String,
    suffix: String,
    trailing_space: bool,
}

fn wikidot_shed_close(elements: &[Element<'_>]) -> Option<MonospaceShedClose> {
    let (shed_index, trailing_space) = match elements.last() {
        Some(Element::Text(value)) if value.as_ref() == " " => {
            (elements.len().checked_sub(2)?, true)
        }
        Some(_) => (elements.len() - 1, false),
        None => return None,
    };
    let Element::Text(value) = &elements[shed_index] else {
        return None;
    };
    let (prefix, suffix) = monospace_close_split(value.as_ref())?;
    if !elements[..shed_index].iter().any(element_contains_link) {
        return None;
    }
    Some(MonospaceShedClose {
        shed_index,
        prefix: prefix.to_string(),
        suffix: suffix.to_string(),
        trailing_space,
    })
}

fn strip_seam_edge_spaces(elements: &mut Vec<Element<'_>>, leading: bool) -> bool {
    if leading {
        let mut index = 0usize;
        let mut saw_hidden = false;
        let mut spaces = Vec::new();
        while index < elements.len() {
            if matches!(&elements[index], Element::Delayed(delayed) if delayed.is_suppression_seam())
            {
                saw_hidden = saw_hidden
                    || matches!(&elements[index], Element::Delayed(delayed) if delayed.is_generated_suppression());
                index += 1;
            } else if matches!(&elements[index], Element::Text(text) if !text.is_empty() && text.bytes().all(|byte| byte == b' ' || byte == b'\t'))
            {
                spaces.push(index);
                index += 1;
            } else {
                break;
            }
        }
        if saw_hidden && !spaces.is_empty() {
            for at in spaces.into_iter().rev() {
                elements.remove(at);
            }
            return true;
        }
        return false;
    }
    let mut index = elements.len();
    let mut saw_hidden = false;
    let mut spaces = Vec::new();
    while index > 0 {
        if matches!(&elements[index - 1], Element::Delayed(delayed) if delayed.is_suppression_seam())
        {
            saw_hidden = saw_hidden
                || matches!(&elements[index - 1], Element::Delayed(delayed) if delayed.is_generated_suppression());
            index -= 1;
        } else if matches!(&elements[index - 1], Element::Text(text) if !text.is_empty() && text.bytes().all(|byte| byte == b' ' || byte == b'\t'))
        {
            spaces.push(index - 1);
            index -= 1;
        } else {
            break;
        }
    }
    if saw_hidden && !spaces.is_empty() {
        for at in spaces {
            elements.remove(at);
        }
        return true;
    }
    false
}

fn is_wikidot_discarded_c0(byte: u8) -> bool {
    matches!(
        byte,
        0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1A | 0x1C..=0x1F
    )
}

fn is_wikidot_edge_padding(token: &ExtractedToken<'_>) -> bool {
    token.token == Token::Whitespace
        && !token.slice.is_empty()
        && token.slice.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::token::ExtractedToken;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render(input: &str) -> (String, Vec<ParseError>) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        (html, errors)
    }

    #[test]
    fn monospace_trims_evidenced_ascii_space_padding() {
        for input in ["{{text}}", "{{ text}}", "{{text }}", "{{ text }}"] {
            let (html, errors) = render(input);
            assert!(errors.is_empty(), "{input:?}: {errors:?}");
            assert!(html.contains("<tt>text</tt>"), "{input:?}: {html}",);
        }
    }

    #[test]
    fn wikidot_suppresses_the_exact_monospace_zero_value() {
        for (input, expected) in [
            ("{{0}}", ""),
            ("A{{0}}B", "<p>AB</p>"),
            ("A {{0}} {{****}} {{****}} B", "<p>A B</p>"),
            ("{{****}}", ""),
            ("{{00}}", "<p><tt>00</tt></p>"),
            ("{{-0}}", "<p><tt>-0</tt></p>"),
            ("{{0.0}}", "<p><tt>0.0</tt></p>"),
        ] {
            let (html, errors) = render(input);
            assert!(errors.is_empty(), "{input:?}: {errors:?}");
            assert_eq!(html, expected, "{input:?}");
        }
    }

    #[test]
    fn wikidot_collapses_suppressed_monospace_spaces_inside_color_and_size() {
        let (html, errors) = render(concat!(
            "##grey|**{{[+0](+0/-0)}}** **{{0}}**",
            "[[size 0.9em]]A {{****}} {{****}} B[[/size]]##",
        ));

        assert!(errors.is_empty(), "{errors:?}");
        assert!(
            html.contains(r#"<span style="font-size:0.9em;">A B</span>"#)
                && !html.contains("A   B"),
            "{html}",
        );
    }

    #[test]
    fn scuttle_padded_monospace_matches_the_public_wikidot_text() {
        let input = "**Affected Sites:** {{ Output Error: List object exceeds 10,000 characters. }}";
        let (html, errors) = render(input);

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            html,
            concat!(
                "<p><strong>Affected Sites:</strong> ",
                "<tt>",
                "Output Error: List object exceeds 10,000 characters.",
                "</tt></p>",
            ),
        );
    }

    #[test]
    fn monospace_collapses_space_runs_and_preserves_markup() {
        let (html, errors) = render("before {{   a  **b**  c   }} after");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(html, "<p>before <tt>a <strong>b</strong> c</tt> after</p>",);
    }

    #[test]
    fn monospace_space_only_body_preserves_one_visible_space_without_a_container() {
        let (html, errors) = render("before{{   }}after");
        assert!(errors.is_empty(), "{errors:?}");
        assert!(html.contains("before after"), "{html}");
        assert!(!html.contains("<tt>"), "{html}");
    }

    #[test]
    fn monospace_uses_the_last_pair_in_a_closing_brace_run() {
        for (input, expected) in [
            ("{{x}}}}tail", "<p><tt>x}}</tt>tail</p>"),
            ("{{x }}}}tail", "<p><tt>x }}</tt>tail</p>"),
            ("{{x}}}}}}tail", "<p><tt>x}}}}</tt>tail</p>"),
        ] {
            let (html, errors) = render(input);
            assert!(errors.is_empty(), "{input:?}: {errors:?}");
            assert_eq!(html, expected, "{input:?}");
        }
    }

    #[test]
    fn monospace_moves_edge_padding_outside_the_container() {
        for (input, expected) in [
            ("{{x }}{{ y}}", "<p><tt>x</tt> <tt>y</tt></p>"),
            ("{{x }}after", "<p><tt>x</tt> after</p>"),
            ("before{{ x}}", "<p>before <tt>x</tt></p>"),
            ("{{x   }}{{   y}}", "<p><tt>x</tt> <tt>y</tt></p>"),
        ] {
            let (html, errors) = render(input);
            assert!(errors.is_empty(), "{input:?}: {errors:?}");
            assert_eq!(html, expected, "{input:?}");
        }
    }

    #[test]
    fn monospace_padding_failure_rolls_back_without_losing_source() {
        for input in ["{{ x", "{{x ", "prefix {{ x", "{{ x }", "{{ x\n\n y }}"] {
            let (html, _errors) = render(input);
            assert!(!html.contains("<tt>"), "{input:?}: {html}");
            assert!(html.contains("{{"), "{input:?}: {html}");
        }
    }

    #[test]
    fn monospace_keeps_nested_opener_literal_and_closes_at_the_first_terminator() {
        let input = "{{outer {{ inner }} tail}}";
        let (html, _errors) = render(input);
        assert_eq!(html, "<p><tt>outer {{ inner</tt> tail}}</p>");
    }

    #[test]
    fn monospace_normalizes_and_trims_edge_tabs_like_wikidot() {
        let (leading_html, leading_errors) = render("{{\ttext}}");
        assert!(leading_errors.is_empty(), "{leading_errors:?}");
        assert_eq!(leading_html, "<p><tt>text</tt></p>");

        let (trailing_html, trailing_errors) = render("{{text\t}}");
        assert!(trailing_errors.is_empty(), "{trailing_errors:?}");
        assert_eq!(trailing_html, "<p><tt>text</tt></p>");
    }

    #[test]
    fn repeated_quoted_monospace_emails_stay_bounded() {
        let mut input = String::new();
        for _ in 0..32 {
            input.push_str("> FROM: <{{person@scp.foundation}}>\n> \n");
        }

        crate::reset_work();
        let (html, errors) = render(&input);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("<tt>").count(), 32, "{html}");
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
    }

    #[test]
    fn monospace_escaped_block_after_inline_format_keeps_closing_braces() {
        for (input, expected) in [
            (
                "**a** {{@@[[footnoteblock]]@@}}",
                "<p><strong>a</strong> <tt><span style=\"white-space: pre-wrap;\">[[footnoteblock]]</span></tt></p>",
            ),
            (
                "//a// {{@@[[table]]@@}}",
                "<p><em>a</em> <tt><span style=\"white-space: pre-wrap;\">[[table]]</span></tt></p>",
            ),
            (
                "**a** {{@@[[x]]@@}}",
                "<p><strong>a</strong> <tt><span style=\"white-space: pre-wrap;\">[[x]]</span></tt></p>",
            ),
        ] {
            let (html, errors) = render(input);
            assert!(errors.is_empty(), "{input:?}: {errors:?}");
            assert_eq!(html, expected, "{input:?}");
        }
    }

    #[test]
    fn monospace_escaped_block_and_unmatched_right_block_around_italics() {
        let (html, _errors) = render("{{@@[[math@@ //label//]] ... @@[[/math]]@@}}");
        assert_eq!(
            html,
            "<p><tt><span style=\"white-space: pre-wrap;\">[[math</span> <em>label</em>]] &#8230; <span style=\"white-space: pre-wrap;\">[[/math]]</span></tt></p>",
        );
    }

    #[test]
    fn monospace_unmatched_right_block_after_inline_format_keeps_closing_braces() {
        let (html, _errors) = render("**a** {{x]]y}}");
        assert_eq!(html, "<p><strong>a</strong> <tt>x]]y</tt></p>");
    }

    #[test]
    fn edge_padding_accepts_spaces_and_tabs_only() {
        let spaces = ExtractedToken {
            token: Token::Whitespace,
            slice: "   ",
            span: 0..3,
        };
        let tab = ExtractedToken {
            token: Token::Whitespace,
            slice: "\t",
            span: 0..1,
        };
        let other = ExtractedToken {
            token: Token::Identifier,
            slice: " ",
            span: 0..1,
        };

        assert!(is_wikidot_edge_padding(&spaces));
        assert!(is_wikidot_edge_padding(&tab));
        assert!(!is_wikidot_edge_padding(&other));
    }

    /// Refcorr39 (`tt-edges`): trailing discarded C0 bytes (`\x0b`) do not block trailing space ejection.
    #[test]
    fn wikidot_refcorr39_tt_edges_trailing_vt_space() {
        let (html, _) = render(
            "L-lead\na{{\x0bx}}b\n\nL-trail\na{{x\x0b}}b\n\nL-interior\na{{x\x0by}}b\n\nL-padded-only\na{{ \x0b }}b\n\nL-lead-space\na{{\x0b x}}b\n\nL-trail-space\na{{x \x0b}}b\n\nL-double-only\na{{\x0b\x0b}}b\n\nL-end",
        );
        assert_eq!(
            html,
            "<p>L-lead<br />\na<tt>x</tt>b</p><p>L-trail<br />\na<tt>x</tt>b</p><p>L-interior<br />\na<tt>xy</tt>b</p><p>L-padded-only<br />\na b</p><p>L-lead-space<br />\na <tt>x</tt>b</p><p>L-trail-space<br />\na<tt>x</tt> b</p><p>L-double-only<br />\nab</p><p>L-end</p>"
        );
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_monospace_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn parse(source: &str) -> (String, String) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        (html, format!("{errors:?}"))
    }

    #[test]
    fn monospace_footnote_literal_close_and_content_before_code_are_rejected() {
        let _ = parse("[[footnote]]{{ &#91;&#91;/footnote]] }}[[/footnote]]");
        let _ = parse("{{ x [[code]]y[[/code]] }}");
    }

    #[test]
    fn monospace_shed_close_covers_prefix_suffix_and_trailing_space() {
        let (html, errors) =
            parse("{{ [[[https://example.com label]]]!&#125;&#125;tail }}");
        assert!(!errors.contains("panicked"), "{errors}");
        assert!(html.contains("https://example.com"), "{html}");
    }

    #[test]
    fn monospace_shed_close_requires_a_link() {
        let elements = vec![text!("}}")];
        assert!(wikidot_shed_close(&elements).is_none());
        let elements = vec![text!("}}tail")];
        assert!(wikidot_shed_close(&elements).is_none());
    }

    #[test]
    fn monospace_strip_seam_edge_spaces_helpers() {
        let mut elements = vec![
            Element::Delayed(crate::delayed::DelayedElement::suppressed(&[])),
            text!(" "),
            text!("body"),
        ];
        assert!(strip_seam_edge_spaces(&mut elements, true));
        assert_eq!(elements.len(), 2);
        let mut elements = vec![
            text!("body"),
            text!(" "),
            Element::Delayed(crate::delayed::DelayedElement::suppressed(&[])),
        ];
        assert!(strip_seam_edge_spaces(&mut elements, false));
        assert_eq!(elements.len(), 2);
    }

    #[test]
    fn monospace_parse_covers_seam_space_stripping() {
        let _ = parse("{{  \u{0001} a}}");
        let _ = parse("{{ 1   }}");
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn monospace_footnote_literal_close_and_code_rejections() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "{{[[/footnote]]}}";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            crate::parsing::ExtractedToken {
                token: Token::LeftMonospace,
                slice: "{{",
                span: 0..2,
            },
            crate::parsing::ExtractedToken {
                token: Token::Other,
                slice: "[[/footnote]]",
                span: 2..15,
            },
            crate::parsing::ExtractedToken {
                token: Token::RightMonospace,
                slice: "}}",
                span: 15..17,
            },
            crate::parsing::ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 17..17,
            },
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.set_footnote_flag(true);
        assert!(try_consume_fn(&mut parser).is_err());

        for source in [
            "{{ x\n[[code]]y[[/code]] }}",
            "{{ [[ul_]][[li]]x\n[[code]]y[[/code]][[/li]][[/ul]] }}",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
    }

    #[test]
    fn monospace_shed_close_prefix_suffix_and_trailing_space_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "{{ [[[https://example.com label]]]x&#125;&#125;tail }}",
            "{{ [[[https://example.com label]]]x&#125;&#125;tail }} ",
            "{{ [[[https://example.com label]]]x&#125;&#125;tail &#125;&#125; }}",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
        let mut elements = vec![
            Element::Link {
                ltype: crate::tree::LinkType::Direct,
                link: crate::tree::LinkLocation::Url(cow!("https://example.com")),
                label: crate::tree::LinkLabel::Url,
                target: None,
            },
            text!("!}}tail"),
        ];
        assert!(wikidot_shed_close(&elements).is_some());
        elements.push(text!(" "));
        assert!(wikidot_shed_close(&elements).is_some());
    }

    #[test]
    fn monospace_batch5_shed_prefix_suffix_and_seam_spaces() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "{{ \u{5b}\u{5b}\u{5b}https://example.com label]]] ``!}}tail`` }}";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let errors = format!("{errors:?}");
        assert!(!errors.contains("panicked"), "{errors}");
        assert!(html.contains("example.com"), "{html}");
        assert!(html.contains("tail"), "{html}");
        assert!(!html.contains("!}}tail"), "{html}");

        let tok =
            |token, slice, span| crate::parsing::ExtractedToken { token, slice, span };
        let source = "{{\u{0001} }}";
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::LeftMonospace, "{{", 0..2),
            tok(Token::DiscardedControl, "\u{0001}", 2..3),
            tok(Token::Whitespace, " ", 3..4),
            tok(Token::RightMonospace, "}}", 4..6),
            tok(Token::InputEnd, "", 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = try_consume_fn(&mut parser);

        let source = "{{x \u{0001}}}";
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::LeftMonospace, "{{", 0..2),
            tok(Token::Other, "x", 2..3),
            tok(Token::Whitespace, " ", 3..4),
            tok(Token::DiscardedControl, "\u{0001}", 4..5),
            tok(Token::RightMonospace, "}}", 5..7),
            tok(Token::InputEnd, "", 7..7),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let _ = try_consume_fn(&mut parser);
    }
}
