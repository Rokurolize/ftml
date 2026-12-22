/*
 * parsing/rule/impls/subscript.rs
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
    append_wikidot_line_close_space, assert_unpadded_open, body_crosses_item_boundary,
    complete_triple_run_close, triple_run_close, validate_and_clean_inline_format,
    validate_reachable_close,
};
use super::prelude::*;
use crate::parsing::collect::is_table_column_token;

pub const RULE_SUBSCRIPT: Rule = Rule {
    name: "subscript",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn simple_table_has_following_triple_comma(parser: &Parser<'_, '_>) -> bool {
    let tokens = parser.remaining();
    let mut edge_pending = false;
    let mut edge_space = false;
    let mut result = false;
    for (index, tok) in tokens.iter().enumerate() {
        if matches!(tok.token, Token::ParagraphBreak | Token::InputEnd) {
            break;
        }
        if tok.token == Token::LineBreak {
            if !tokens
                .get(index + 1)
                .is_some_and(|next| is_table_column_token(next.token))
            {
                break;
            }
            continue;
        }
        if is_table_column_token(tok.token) {
            edge_pending = true;
            edge_space = false;
            continue;
        }
        if tok.token == Token::Other
            && tok.slice.len() >= 3
            && tok.slice.bytes().all(|byte| byte == b',')
        {
            result = true;
            break;
        }
        if edge_pending {
            if tok.token == Token::Whitespace {
                edge_space = true;
                continue;
            }
            if edge_space && tok.token == Token::Subscript {
                break;
            }
            edge_pending = false;
            edge_space = false;
        }
        if tok.token == Token::Subscript {
            break;
        }
    }
    result
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create subscript container");
    if parser.settings().layout.legacy()
        && parser.in_wikidot_simple_table_cell()
        && parser
            .look_ahead(0)
            .is_some_and(|next| is_table_column_token(next.token))
        && simple_table_has_following_triple_comma(parser)
    {
        assert_step(parser, Token::Subscript)?;
        parser.mark_wikidot_simple_table_crossed_closer(Token::Subscript);
        return ok!(Elements::None);
    }
    let opener_end = parser.current().span.end;
    let in_anchor_body = parser.in_wikidot_anchor_body();
    let triple = triple_run_close(parser, Token::Subscript, b',');
    validate_reachable_close(
        parser,
        Token::Subscript,
        None,
        ReachableCloseMode::BlockBarrier,
        triple,
    )?;
    assert_unpadded_open(parser, Token::Subscript)?;
    if parser.settings().layout.legacy()
        && body_crosses_item_boundary(parser, Token::Subscript)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let close = match triple {
        Some(close) => vec![
            ParseCondition::current(Token::Subscript),
            ParseCondition::AtSourceByte(close.run_start),
        ],
        None => vec![ParseCondition::current(Token::Subscript)],
    };
    let invalid = [
        ParseCondition::token_pair(Token::Subscript, Token::Whitespace),
        ParseCondition::token_pair(Token::Whitespace, Token::Subscript),
    ];
    let ctype = ContainerType::Subscript;
    let mut collected =
        collect_container(parser, RULE_SUBSCRIPT, ctype, &close, &invalid, None)?;
    let body_has_control =
        super::inline_delimiter::format_body_is_control_only(parser, opener_end);
    if let Some(close) = triple {
        complete_triple_run_close(parser, &mut collected, close, ',')?;
    }
    let (elements, errors, paragraph_safe) = collected.into();
    let (elements, _) = match validate_and_clean_inline_format(
        parser,
        elements,
        InlineFinishContext {
            in_anchor_body,
            inside_note: false,
            body_has_control,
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
        append_wikidot_line_close_space(elements, parser.settings().layout.legacy());
    let elements =
        super::bold::mark_format_stop_at_list(parser, in_anchor_body, elements);
    let elements =
        super::bold::mark_span_list_close_tail(parser, in_anchor_body, elements);
    ok!(paragraph_safe; elements, errors)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    fn render_lenient(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_line_started_subscript_and_superscript_closers_add_space() {
        assert_eq!(render("a,,x\n,,.b"), "<p>a<sub>x<br /></sub> .b</p>");
        assert_eq!(render("a^^x\n^^.b"), "<p>a<sup>x<br /></sup> .b</p>");
        assert_eq!(render("a,,x,,.b"), "<p>a<sub>x</sub>.b</p>");
    }

    #[test]
    fn subscript_simple_table_linebreak_edge_falls_through() {
        let _ = render_lenient("|| ,,||\nfoo ||");
        let _ = render_lenient("|| ,,|| ,,, ||");
    }

    #[test]
    fn wikidot_subscript_interior_comma_runs_re_pair() {
        let cases = [
            (",,a,,,b,,", "<p><sub>a</sub>,b,,</p>"),
            (",,a,,,,b,,", "<p><sub>a</sub><sub>b</sub></p>"),
            (",,a,,,,,b,,", "<p><sub>a</sub><sub>,b</sub></p>"),
            (",,a,,,,,,b,,", "<p><sub>a</sub>b,,</p>"),
            (",,a,,,,,,,b,,", "<p><sub>a</sub>,b,,</p>"),
            (",,a,,,,,,,,b,,", "<p><sub>a</sub><sub>b</sub></p>"),
            (",,a,,,,,,,,,b,,", "<p><sub>a</sub><sub>,b</sub></p>"),
            (
                ",,a,,,,,b,,,,,c,,",
                "<p><sub>a</sub><sub>,b</sub><sub>,c</sub></p>",
            ),
            (
                ",,a,,,,b,,,,c,,",
                "<p><sub>a</sub><sub>b</sub><sub>c</sub></p>",
            ),
            (",,a,,,,, b,,", "<p><sub>a</sub><sub>, b</sub></p>"),
            (",,a,,,, b,,", "<p><sub>a</sub>,, b,,</p>"),
            (",,a,,,,, b ,,", "<p><sub>a</sub>,,, b ,,</p>"),
            (",,a,,,,,b", "<p><sub>a</sub>,,,b</p>"),
            (",,a,,,,b", "<p><sub>a</sub>,,b</p>"),
            (",,,a,,,,,b,,", "<p><sub>,a</sub><sub>,b</sub></p>"),
            (",,a,,,,,b,,,", "<p><sub>a</sub><sub>,b</sub>,</p>"),
            (",,,b,,", "<p><sub>,b</sub></p>"),
        ];
        for (source, expected) in cases {
            assert_eq!(render_lenient(source), expected, "source: {source:?}");
        }
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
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
    fn simple_table_triple_comma_scans_linebreak_and_column() {
        let source = "x\n||,,,";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source).with_tokens(vec![
            token(Token::Other, &source[0..1], 0..1),
            token(Token::LineBreak, &source[1..2], 1..2),
            token(Token::TableColumn, &source[2..4], 2..4),
            token(Token::Other, &source[4..7], 4..7),
            token(Token::InputEnd, "", 7..7),
        ]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(simple_table_has_following_triple_comma(&parser));
    }
}
