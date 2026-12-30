/*
 * parsing/rule/impls/line_break.rs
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
    RULE_BLOCKQUOTE, RULE_CENTER, RULE_CLEAR_FLOAT, RULE_COMMENT, RULE_HEADER,
    RULE_HORIZONTAL_RULE, RULE_LIST, RULE_SECTION_MARKER, RULE_TABLE,
};

pub const RULE_LINE_BREAK: Rule = Rule {
    name: "line-break",
    position: LineRequirement::Any,
    try_consume_fn: line_break,
};

pub const RULE_LINE_BREAK_PARAGRAPH: Rule = Rule {
    name: "line-break-paragraph",
    position: LineRequirement::Any,
    try_consume_fn: line_break,
};

const START_OF_LINE_RULE_TOKENS: &[Token] = &[
    Token::Quote,
    Token::BulletItem,
    Token::NumberedItem,
    Token::Heading,
    Token::Equals,
    Token::TripleDash,
    Token::ClearFloatLeft,
    Token::ClearFloatRight,
    Token::ClearFloatBoth,
    Token::TableColumn,
    Token::TableColumnRight,
    Token::TableColumnCenter,
    Token::TableColumnTitle,
];

pub(crate) fn starts_own_line_rule(token: Token) -> bool {
    START_OF_LINE_RULE_TOKENS.contains(&token)
}

pub(crate) fn own_line_rules(token: Token) -> &'static [Rule] {
    match token {
        Token::Quote => &[RULE_BLOCKQUOTE],
        Token::BulletItem | Token::NumberedItem => &[RULE_LIST],
        Token::Heading => &[RULE_HEADER],
        Token::Equals => &[RULE_SECTION_MARKER, RULE_CENTER],
        Token::TripleDash => &[RULE_HORIZONTAL_RULE],
        Token::ClearFloatLeft | Token::ClearFloatRight | Token::ClearFloatBoth => {
            &[RULE_CLEAR_FLOAT]
        }
        Token::TableColumn
        | Token::TableColumnRight
        | Token::TableColumnCenter
        | Token::TableColumnTitle => &[RULE_TABLE],
        _ => &[],
    }
}

fn fuse_own_line_kind(token: Token) -> bool {
    matches!(token, Token::BulletItem | Token::NumberedItem)
}

pub(crate) fn try_fuse_own_line_consume<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>>
where
    'r: 't,
{
    if parser.quote_body_cursor().is_some()
        || parser.in_wikidot_bibliography_body()
        || parser.discarding_hidden_body()
    {
        return None;
    }
    if parser.current().token == Token::LineBreak
        && wikidot_injected_footnote_block_break(parser)
    {
        return None;
    }
    let snapshot = parser.clone();
    let registries = parser.snapshot_shared_registries();
    let result = try_fuse_own_line_attempt(parser);
    if result.is_none() || parser.shared_registries_differ(&registries) {
        parser.restore_shared_registries(registries);
        *parser = snapshot;
        return None;
    }
    result
}

fn try_fuse_own_line_attempt<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>>
where
    'r: 't,
{
    parser.step().ok()?;
    let token = parser.current().token;
    if token == Token::Whitespace || !fuse_own_line_kind(token) {
        return None;
    }
    if let Some(barrier) = parser.wikidot_heading_barrier()
        && parser.current().span.start >= barrier
    {
        return None;
    }
    if parser.wikidot_iftags_body_end().is_some() {
        return None;
    }
    let rules = own_line_rules(token);
    for rule in rules {
        let footnote_count = parser.footnote_count();
        let attempt_start = parser.remaining();
        match rule.try_consume(parser) {
            Ok(success) => {
                if parser.same_pointer(attempt_start) && parser.step().is_err() {
                    unreachable!();
                }
                return Some(Ok(success));
            }
            Err(_) => {
                parser.truncate_footnotes(footnote_count);
            }
        }
    }
    None
}

fn line_break<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming newline token as line break");

    if wikidot_injected_footnote_block_break(parser) {
        return ok!(Element::LineBreak);
    }

    if let Some(result) = try_fuse_own_line_consume(parser) {
        return result;
    }

    if line_break_skipped_for_own_line_block(parser) {
        debug!("Skipping line break element because of upcoming token");
        return ok!(Elements::None);
    }

    ok!(Element::LineBreak)
}

/// The preprocessor splits a footnoteblock authored on a definition-list or
/// table line onto its own line. Live's injection leaves one newline between
/// the footer and the fragment after the marker, and that newline stays a
/// break in front of the following line, unlike an ordinary block-starting
/// line.
fn wikidot_injected_footnote_block_break(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let current = parser.current();
    if current.token != Token::LineBreak {
        return false;
    }
    let source = parser.full_text().inner();
    let newline_start = current.span.start;
    let previous_start = source[..newline_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let previous_line =
        source[previous_start..newline_start].trim_end_matches([' ', '\t', '\r']);
    let Some(before_sentinel) = previous_line
        .strip_suffix(crate::preproc::WIKIDOT_TABLE_SPLIT_FOOTNOTEBLOCK_SENTINEL)
    else {
        return false;
    };
    let lowercase = before_sentinel.to_ascii_lowercase();
    lowercase.starts_with("[[footnoteblock") && lowercase.ends_with("]]")
}

pub(crate) fn line_break_skipped_for_own_line_block<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool
where
    'r: 't,
{
    let quote_aware = parser.quote_body_cursor().is_some();
    let snapshot = parser.snapshot_shared_registries();
    let result = parser.evaluate_fn(|parser| {
        parser.step()?;
        let padded = parser.current().token == Token::Whitespace;
        parser.get_optional_space()?;
        if quote_aware {
            parser.prepare_quote_body_line()?;
        }

        // G3: the reference deletes a comment before line classification,
        // so a comment glued to an own-line head must not keep the break:
        // consume the comment run (each comment must vanish) and classify
        // by the head that follows it.
        if parser.settings().layout.legacy()
            && parser.current().token == Token::LeftComment
        {
            loop {
                let comment = match RULE_COMMENT.try_consume(parser) {
                    Ok(comment) => comment,
                    Err(_) => return Ok(false),
                };
                if !matches!(comment.item, Elements::None) {
                    return Ok(false);
                }
                parser.get_optional_space()?;
                if parser.current().token != Token::LeftComment {
                    break;
                }
            }
        }

        if parser.settings().layout.legacy()
            && padded
            && matches!(
                parser.current().token,
                Token::Equals
                    | Token::Heading
                    | Token::TableColumn
                    | Token::TableColumnRight
                    | Token::TableColumnCenter
                    | Token::TableColumnTitle
            )
        {
            return Ok(false);
        }

        if quote_aware && !parser.start_of_line() {
            return Ok(false);
        }

        if parser.current().token == Token::Heading
            && parser.look_ahead(0).map(|token| token.token) != Some(Token::Whitespace)
        {
            return Ok(false);
        }

        // L85 scope-5: live keeps the break before a table in item bodies
        // (li-table-contained); the top-level path keeps it too.
        if parser.settings().layout.legacy()
            && parser.wikidot_li_inside_item_body()
            && matches!(
                parser.current().token,
                Token::TableColumn
                    | Token::TableColumnRight
                    | Token::TableColumnCenter
                    | Token::TableColumnTitle
            )
        {
            return Ok(false);
        }
        if (parser.wikidot_format_collection_body() || parser.in_wikidot_anchor_body())
            && parser
                .wikidot_block_pair_at_head_byte(parser.current().span.start)
                .is_none()
            && parser.current().token == Token::LeftBlock
            && parser
                .block_head_name_here()
                .is_some_and(|name| name == "div")
        {
            return Ok(false);
        }
        if quote_aware
            && parser.in_wikidot_div_body()
            && parser.current().token == Token::LeftBlock
            && parser
                .block_head_name_here()
                .is_some_and(|name| name == "div")
        {
            return Ok(true);
        }
        let rules = own_line_rules(parser.current().token);
        Ok(rules.iter().any(|rule| rule.try_consume(parser).is_ok()))
    });
    parser.restore_shared_registries(snapshot);
    result
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(input: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = input.to_string();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokens = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn fuse_helpers_balance_injected_footnote_and_heading_barrier() {
        use super::{try_fuse_own_line_consume, wikidot_injected_footnote_block_break};
        use crate::parsing::{Parser, Token};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = format!(
            "[[footnoteblock]]{}\nx",
            crate::preproc::WIKIDOT_TABLE_SPLIT_FOOTNOTEBLOCK_SENTINEL
        );
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let found = loop {
            if parser.current().token == Token::LineBreak
                && wikidot_injected_footnote_block_break(&parser)
            {
                break true;
            }
            parser.step().expect("advance");
        };
        assert!(found);
        assert!(try_fuse_own_line_consume(&mut parser).is_none());

        let tokenization = crate::tokenize("\n* item");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("line break");
        parser.set_wikidot_heading_barrier(Some(0));
        assert!(try_fuse_own_line_consume(&mut parser).is_none());
    }

    #[test]
    fn wikidot_padded_heading_and_table_lines_keep_line_break() {
        assert_eq!(
            render_wikidot(" + leaded\n  ++ leaded2"),
            "<p>+ leaded<br />\n++ leaded2</p>"
        );
        assert_eq!(
            render_wikidot("a\n || x || y ||"),
            "<p>a<br />\n|| x || y ||</p>"
        );
    }

    #[test]
    fn wikidot_invalid_size_opener_does_not_block_end_block_link() {
        assert_eq!(
            render_wikidot("[[size bad]]a[[/size]] [[size foo]]b[[/size]]"),
            "<p>[[size bad]]a[<a href=\"/size]]\">[[size foo</a>]b[[/size]]</p>"
        );
        assert_eq!(
            render_wikidot("[[size]]a[[/size]] [[size foo]]b[[/size]]"),
            "<p>[[size]]a[<a href=\"/size]]\">[[size foo</a>]b[[/size]]</p>"
        );
    }

    #[test]
    fn wikidot_comment_glued_block_follower_drops_residue_break() {
        // G3: the reference deletes a comment before line classification,
        // so a comment glued to the follower block's head after a blank
        // line leaves no residue break (the no-comment shape renders the
        // same way).
        assert_eq!(
            render_wikidot(
                "[[div class=\"article\"]]\nx\n[[/div]]\n\n[!-- c --][[div class=\"article\"]]\nz\n[[/div]]"
            ),
            "<div class=\"article\"><p>x</p></div><div class=\"article\"><p>z</p></div>"
        );
        assert_eq!(
            render_wikidot(
                "[[div class=\"article\"]]\nx\n[[/div]]\n\n[!-- c --]+ Heading"
            ),
            "<div class=\"article\"><p>x</p></div><h1 id=\"toc0\"><span>Heading</span></h1>"
        );
    }

    #[test]
    fn wikidot_comment_glued_follower_after_list_keeps_break() {
        // G3 mirror: after a list the same comment-glued follower keeps
        // the break the reference keeps; the comment must not classify
        // the follower line as same-paragraph content.
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n[!-- c --][[div class=\"article\"]]\nz\n[[/div]]"
            ),
            "<ul>\n<li>x</li>\n</ul><br />\n<div class=\"article\"><p>z</p></div>"
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n[!-- c --]+ Heading"),
            "<ul>\n<li>x</li>\n</ul><br />\n<h1 id=\"toc0\"><span>Heading</span></h1>"
        );
    }

    #[test]
    fn wikidot_literal_unicode_punctuation_stays_literal() {
        assert_eq!(
            render_wikidot("先生……と…… and ‘a’ “b” „c” —"),
            "<p>先生……と…… and ‘a’ “b” „c” —</p>"
        );
        assert_eq!(
            render_wikidot("a... ``b'' --"),
            "<p>a&#8230; &#8220;b&#8221; &#8212;</p>"
        );
        assert_eq!(
            render_wikidot("[[code]]\na—b…c\n[[/code]]"),
            "<div class=\"code\">\n<pre><code>a—b…c</code></pre></div>"
        );
    }
}
