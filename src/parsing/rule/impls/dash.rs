/*
 * parsing/rule/impls/dash.rs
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
    InlineFinishContext, InlineFormatChecks, PostCollectInlineFormat, ReachableCloseMode,
    append_wikidot_line_close_space, validate_and_clean_inline_format,
    validate_reachable_close,
};
use super::prelude::*;
use crate::tree::Container;

pub const RULE_DASH: Rule = Rule {
    name: "dash",
    position: LineRequirement::Any,
    try_consume_fn,
};

pub const RULE_DASH_RUN: Rule = Rule {
    name: "dash-run",
    position: LineRequirement::Any,
    try_consume_fn: consume_run,
};

pub(super) fn double_dash_occupies_its_line(parser: &Parser) -> bool {
    if parser.current().token != Token::DoubleDash
        || !parser.current_at_source_line_start()
    {
        return false;
    }
    for token in parser.remaining() {
        match token.token {
            Token::Whitespace => continue,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return true,
            _ => return false,
        }
    }
    true
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming token to create an em dash");

    if parser.settings().layout.legacy() {
        if double_dash_occupies_its_line(parser) {
            parser.step()?;
            while parser.current().token == Token::Whitespace {
                parser.step()?;
            }
        }
        return success_elements(text!("--"));
    }

    success_elements(text!("\u{2014}"))
}

fn consume_run<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    let current = parser.current();
    assert_eq!(current.token, Token::TripleDash);
    debug!(
        "Consuming Wikidot dash run of length {}",
        current.slice.len()
    );

    if parser.settings().layout.legacy() {
        return success_elements(text!(current.slice));
    }

    let mut elements = Vec::with_capacity(current.slice.len() / 2);
    let strike_count = current.slice.len() / 5;
    let remainder = current.slice.len() % 5;

    for _ in 0..strike_count {
        elements.push(Element::Container(Container::new(
            ContainerType::Strikethrough,
            vec![text!("-")],
            AttributeMap::new(),
        )));
    }
    for _ in 0..remainder / 2 {
        elements.push(text!("\u{2014}"));
    }
    if remainder % 2 == 1 {
        elements.push(text!("-"));
    }

    success_elements(elements)
}

pub(super) fn consume_quad_strikethrough<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let in_anchor_body = parser.in_wikidot_anchor_body();
    validate_reachable_close(
        parser,
        Token::DoubleDash,
        None,
        ReachableCloseMode::Standard,
        None,
    )?;
    assert_step(parser, Token::DoubleDash)?;
    let close = [ParseCondition::current(Token::DoubleDash)];
    let invalid = [
        ParseCondition::token_pair(Token::DoubleDash, Token::Whitespace),
        ParseCondition::token_pair(Token::Whitespace, Token::DoubleDash),
    ];
    let collected = collect_container(
        parser,
        super::strikethrough::RULE_STRIKETHROUGH_QUAD,
        ContainerType::Strikethrough,
        &close,
        &invalid,
        None,
    )?;
    let (mut elements, errors, paragraph_safe) = collected.into();
    let Elements::Single(Element::Container(container)) = &mut elements else {
        unreachable!("collect_container always returns one container");
    };
    container.elements_mut().insert(0, text!("\u{2014}"));
    let (elements, _) = match validate_and_clean_inline_format(
        parser,
        elements,
        InlineFinishContext {
            in_anchor_body,
            inside_note: false,
            body_has_control: false,
        },
        None,
        InlineFormatChecks {
            flow_block_and_note: false,
            table: true,
            keep_empty_footnote_owner: false,
        },
    )? {
        PostCollectInlineFormat::Vanished(elements) => {
            return ok!(paragraph_safe; elements, errors);
        }
        PostCollectInlineFormat::Continue(elements, leftover) => (elements, leftover),
    };
    let elements =
        super::bold::mark_format_stop_at_list(parser, in_anchor_body, elements);
    let elements =
        append_wikidot_line_close_space(elements, parser.settings().layout.legacy());
    ok!(paragraph_safe; elements, errors)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_html(input: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{input:?}: {errors:?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    fn render_html_with_errors(input: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(input);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_long_dash_runs_use_five_hyphen_strikethrough_chunks() {
        for (count, expected) in [
            (4, "<p>raw &#8212;&#8212;] tail</p>"),
            (
                5,
                "<p>raw <span style=\"text-decoration: line-through;\">-</span>] tail</p>",
            ),
            (
                9,
                "<p>raw <span style=\"text-decoration: line-through;\">-</span>&#8212;&#8212;] tail</p>",
            ),
            (
                10,
                "<p>raw <span style=\"text-decoration: line-through;\">-</span><span style=\"text-decoration: line-through;\">-</span>] tail</p>",
            ),
            (
                15,
                "<p>raw <span style=\"text-decoration: line-through;\">-</span><span style=\"text-decoration: line-through;\">-</span><span style=\"text-decoration: line-through;\">-</span>] tail</p>",
            ),
        ] {
            let source = format!("raw {}] tail", "-".repeat(count));
            assert_eq!(render_html(&source), expected, "run length {count}");
        }
    }

    #[test]
    fn wikidot_dash_pairs_inside_long_runs_keep_the_inner_text() {
        assert_eq!(
            render_html(
                "-----------------\u{00a0}----[Footage Ends]------------------------",
            ),
            concat!(
                "<p>",
                "<span style=\"text-decoration: line-through;\">-</span>",
                "<span style=\"text-decoration: line-through;\">-</span>",
                "<span style=\"text-decoration: line-through;\">-</span>",
                "<span style=\"text-decoration: line-through;\">&nbsp;</span>",
                "<span style=\"text-decoration: line-through;\">[Footage Ends]</span>",
                "<span style=\"text-decoration: line-through;\">-</span>",
                "<span style=\"text-decoration: line-through;\">-</span>",
                "<span style=\"text-decoration: line-through;\">-</span>",
                "<span style=\"text-decoration: line-through;\">-</span>",
                "&#8212;</p>",
            ),
        );
    }

    #[test]
    fn wikidot_long_dash_run_remainder_four_keeps_its_em_dashes() {
        assert_eq!(
            render_html("a --------- b"),
            "<p>a <span style=\"text-decoration: line-through;\">-</span>&#8212;&#8212; b</p>",
        );
        assert_eq!(
            render_html("a -------------- b"),
            "<p>a <span style=\"text-decoration: line-through;\">-</span><span style=\"text-decoration: line-through;\">-</span>&#8212;&#8212; b</p>",
        );
        assert_eq!(
            render_html("--------- ----"),
            "<p><span style=\"text-decoration: line-through;\">-</span><span style=\"text-decoration: line-through;\">&#8212; -</span>-</p>",
        );
        assert_eq!(
            render_html("> --------------"),
            "<blockquote><hr></blockquote>",
        );
        assert_eq!(
            render_html("|| -------------- ||"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td><span style=\"text-decoration: line-through;\">-</span><span style=\"text-decoration: line-through;\">-</span>&#8212;&#8212;</td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_four_dash_runs_can_open_a_strikethrough_pair() {
        assert_eq!(
            render_html("a ---- b ---- c"),
            "<p>a <span style=\"text-decoration: line-through;\">&#8212; b -</span>- c</p>",
        );
    }

    #[test]
    fn wikidot_four_dash_pair_handles_table_and_bracket_bodies() {
        assert_eq!(
            render_html("----[x]--"),
            "<p><span style=\"text-decoration: line-through;\">&#8212;[x]</span></p>",
        );
    }

    #[test]
    fn wikidot_quad_dash_opens_strikethrough_before_table_delimiter() {
        assert_eq!(
            render_html_with_errors("---- --a b-- || x"),
            "<p><span style=\"text-decoration: line-through;\">&#8212; &#8212;a b</span> || x</p>",
        );
        assert_eq!(
            render_html_with_errors("[[a href=\"/x\"]]---- --a b-- || x[[/a]]"),
            "<p><a href=\"/x\"><span style=\"text-decoration: line-through;\">&#8212; &#8212;a b</span> || x</a></p>",
        );
    }

    #[test]
    fn wikidot_quad_dash_line_start_close_and_paragraph_break_rejection() {
        assert_eq!(
            render_html_with_errors("---- --a b || x\n-- c--"),
            "<p><span style=\"text-decoration: line-through;\">&#8212; &#8212;a b || x<br /></span> c&#8212;</p>",
        );
        assert_eq!(
            render_html_with_errors("---- --a || x\n\nb--"),
            "<p>&#8212;&#8212; &#8212;a || x</p><p>b&#8212;</p>",
        );
    }
}

#[cfg(test)]
mod targeted_dash_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn double_dash_without_remaining_tokens_occupies_line() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let shape = crate::tokenize("--");
        let tokenization = shape.with_tokens(vec![crate::parsing::ExtractedToken {
            token: Token::DoubleDash,
            slice: "--",
            span: 0..2,
        }]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(double_dash_occupies_its_line(&parser));
    }
}
