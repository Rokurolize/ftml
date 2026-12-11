/*
 * parsing/rule/impls/superscript.rs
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

pub const RULE_SUPERSCRIPT: Rule = Rule {
    name: "superscript",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn simple_table_first_closer_is_edge_lead(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() || !parser.in_wikidot_simple_table_cell() {
        return false;
    }
    let mut crossed_column = false;
    let mut edge_pending = false;
    let mut edge_space = false;
    let tokens = parser.remaining();
    for (index, tok) in tokens.iter().enumerate() {
        if matches!(tok.token, Token::ParagraphBreak | Token::InputEnd) {
            return false;
        }
        if tok.token == Token::LineBreak {
            if !tokens
                .get(index + 1)
                .is_some_and(|next| is_table_column_token(next.token))
            {
                return false;
            }
            continue;
        }
        if is_table_column_token(tok.token) {
            crossed_column = true;
            edge_pending = true;
            edge_space = false;
            continue;
        }
        if edge_pending {
            if tok.token == Token::Whitespace {
                edge_space = true;
                continue;
            }
            if edge_space && tok.token == Token::Superscript {
                return true;
            }
            edge_pending = false;
            edge_space = false;
        }
        if tok.token == Token::Superscript {
            return false;
        }
    }
    let _ = crossed_column;
    false
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create superscript container");
    let opener_end = parser.current().span.end;
    let in_anchor_body = parser.in_wikidot_anchor_body();
    if simple_table_first_closer_is_edge_lead(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let triple = triple_run_close(parser, Token::Superscript, b'^');
    validate_reachable_close(
        parser,
        Token::Superscript,
        None,
        ReachableCloseMode::BlockBarrier,
        triple,
    )?;
    assert_unpadded_open(parser, Token::Superscript)?;
    if parser.settings().layout.legacy()
        && body_crosses_item_boundary(parser, Token::Superscript)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let close = match triple {
        Some(close) => [ParseCondition::TripleRunClose {
            token: Token::Superscript,
            open_end: close.open_end,
            run_start: close.run_start,
            close_byte: close.close_byte,
        }],
        None => [ParseCondition::current(Token::Superscript)],
    };
    let invalid = [
        ParseCondition::token_pair(Token::Superscript, Token::Whitespace),
        ParseCondition::token_pair(Token::Whitespace, Token::Superscript),
    ];
    let ctype = ContainerType::Superscript;
    let mut collected =
        collect_container(parser, RULE_SUPERSCRIPT, ctype, &close, &invalid, None)?;
    let body_has_control =
        super::inline_delimiter::format_body_is_control_only(parser, opener_end);
    if let Some(close) = triple {
        complete_triple_run_close(parser, &mut collected, close, '^')?;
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
