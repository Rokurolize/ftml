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
    RULE_BLOCKQUOTE, RULE_CENTER, RULE_CLEAR_FLOAT, RULE_COMMENT, RULE_DEFINITION_LIST,
    RULE_HEADER, RULE_HORIZONTAL_RULE, RULE_LIST, RULE_SECTION_MARKER, RULE_TABLE,
};
use crate::tree::AcceptsPartial;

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
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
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
    if !parser
        .look_ahead(0)
        .is_some_and(|token| fuse_own_line_kind(token.token))
    {
        return None;
    }
    let snapshot = parser.clone();
    let mutable_state = parser.get_mutable_state();
    let result = try_fuse_own_line_attempt(parser);
    if result.is_none() || parser.get_mutable_state() != mutable_state {
        parser.reset_mutable_state(mutable_state);
        *parser = snapshot;
        return None;
    }
    result
}

fn try_fuse_own_line_attempt<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    parser.step().ok()?;
    let token = parser.current().token;
    if token == Token::Whitespace || !fuse_own_line_kind(token) {
        return None;
    }
    if let Some(barrier) = parser.wikidot_heading_barrier()
        && parser.current().span_start() >= barrier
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
                ensure_own_line_attempt_progress(parser, attempt_start)?;
                return Some(Ok(success));
            }
            Err(_) => {
                parser.truncate_footnotes(footnote_count);
            }
        }
    }
    None
}

fn ensure_own_line_attempt_progress<'r, 't>(
    parser: &mut Parser<'r, 't>,
    attempt_start: &'r [ExtractedToken],
) -> Option<()> {
    if parser.same_pointer(attempt_start) {
        parser.step().ok()?;
    }
    Some(())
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
    let newline_start = current.span_start();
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

fn line_break_candidate_may_start_own_line(parser: &Parser<'_, '_>) -> bool {
    if parser.quote_body_cursor().is_some() {
        return true;
    }
    let mut offset = 0;
    while parser
        .look_ahead(offset)
        .is_some_and(|token| token.token == Token::Whitespace)
    {
        offset += 1;
    }
    let Some(token) = parser.look_ahead(offset) else {
        return false;
    };
    (parser.settings().layout.legacy() && token.token == Token::LeftComment)
        || !own_line_rules(token.token).is_empty()
}

pub(crate) fn line_break_skipped_for_own_line_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> bool {
    if !line_break_candidate_may_start_own_line(parser) {
        return false;
    }
    let quote_aware = parser.quote_body_cursor().is_some();
    let spaced_empty_quote_row = parser
        .quote_body_empty_line_spaces()
        .is_some_and(|spaces| spaces > 1);
    let mutable_state = parser.get_mutable_state();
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

        // An indented list marker inside a quoted block only forms a
        // nested item when it directly follows a list line; after prose
        // it stays literal in live, so the break before it is content,
        // like the padded plain-text shape above. Quote preparation
        // consumed the indent, so classify from the source line.
        if quote_aware
            && matches!(
                parser.current().token,
                Token::BulletItem | Token::NumberedItem
            )
            && parser
                .wikidot_quoted_list_line_indent(parser.current().span_start())
                .is_some_and(|indent| indent >= 1)
            && !parser
                .wikidot_previous_content_line_is_list(parser.current().span_start())
        {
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
            && (parser.wikidot_li_inside_item_body() || spaced_empty_quote_row)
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
                .wikidot_block_pair_at_head_byte(parser.current().span_start())
                .is_none()
            && parser.current().token == Token::LeftBlock
            && parser
                .block_head_name_here()
                .is_some_and(|name| name == "div")
        {
            return Ok(false);
        }
        if quote_aware && parser.settings().layout.legacy() {
            let in_list = parser.wikidot_li_inside_item_body()
                || parser.accepts_partial() == AcceptsPartial::ListItem;
            if parser
                .block_head_name_here()
                .is_some_and(|name| name == "div" || in_list && name == "collapsible")
            {
                return Ok(true);
            }
            if !in_list && parser.current().token == Token::Colon {
                return Ok(RULE_DEFINITION_LIST.try_consume(parser).is_ok());
            }
        }
        let rules = own_line_rules(parser.current().token);
        Ok(rules.iter().any(|rule| rule.try_consume(parser).is_ok()))
    });
    parser.reset_mutable_state(mutable_state);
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
    fn own_line_candidate_without_following_token_is_rejected() {
        use super::line_break_skipped_for_own_line_block;
        use crate::parsing::{Parser, Token};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let original = crate::tokenize("\n");
        let input_start = original.tokens()[0].clone();
        let line_break = original
            .tokens()
            .iter()
            .find(|token| token.token == Token::LineBreak)
            .cloned()
            .expect("line break token should exist");
        let truncated = original.with_tokens(vec![input_start, line_break]);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step().expect("line break");
        assert_eq!(parser.current().token, Token::LineBreak);
        assert!(!line_break_skipped_for_own_line_block(&mut parser));
    }

    #[test]
    fn own_line_attempt_progress_advances_an_unconsumed_marker() {
        use super::ensure_own_line_attempt_progress;
        use crate::parsing::{Parser, Token};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("* item");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::BulletItem {
            parser.step().expect("list marker should exist");
        }
        let attempt_start = parser.remaining();

        ensure_own_line_attempt_progress(&mut parser, attempt_start)
            .expect("the input end token follows the list marker");

        assert_eq!(parser.current().token, Token::Whitespace);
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
    fn wikidot_g3_3458_unterminated_comment_follower_stays_opaque() {
        // G3 follow-up (#3458): a comment with no terminator cannot be
        // seen through (the comment rule fails on it), so the follower
        // keeps the ordinary line-break path and renders literally.
        assert_eq!(render_wikidot("x\n[!-- c"), "<p>x<br />\n[!&#8212; c</p>");
        assert_eq!(
            render_wikidot("[[div]]\nx\n[[/div]]\n[!-- c"),
            "<div><p>x</p></div><br />\n[!&#8212; c"
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n[!-- c"),
            "<ul>\n<li>x</li>\n</ul>\n[!&#8212; c"
        );
    }

    #[test]
    fn wikidot_g3_3458_comment_run_before_block_head_classifies_by_head() {
        // G3 follow-up (#3458): a vanishing comment run (with a space
        // after the comment, or two comments in a row) glued to a block
        // head after a block close classifies by the head itself.
        assert_eq!(
            render_wikidot("[[div]]\nx\n[[/div]]\n[!-- c --] [[div]]\ny\n[[/div]]"),
            "<div><p>x</p></div>\n\n<div><p>y</p></div>"
        );
        assert_eq!(
            render_wikidot(
                "[[div]]\nx\n[[/div]]\n[!-- c --][!-- d --][[div]]\ny\n[[/div]]"
            ),
            "<div><p>x</p></div>\n\n<div><p>y</p></div>"
        );
        assert_eq!(
            render_wikidot("x\n[!-- c --]\n|| a || b ||"),
            "x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>"
        );
        assert_eq!(
            render_wikidot(
                "[[div]]\nx\n[[/div]]\n\n[!-- c --][!-- d --][[div]]\ny\n[[/div]]"
            ),
            "<div><p>x</p></div><div><p>y</p></div>"
        );
        assert_eq!(
            render_wikidot("x\n[!-- c --][!-- d --]+ Heading"),
            "<p>x+ Heading</p>"
        );
    }

    #[test]
    fn wikidot_g3_3458_own_line_eval_unterminated_comment_keeps_break() {
        use super::line_break_skipped_for_own_line_block;
        use crate::parsing::{Parser, Token};

        // G3 follow-up (#3458): with the comment's closer not
        // token-visible (truncated stream, the boundary modelled in
        // the parser predicate test), the comment rule fails inside
        // the own-line evaluation, so the break is not skipped.
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let original = crate::tokenize("x\n[!-- c --]y");
        let mut token_vec = original.tokens().to_vec();
        let comment_index = token_vec
            .iter()
            .position(|token| token.token == Token::LeftComment)
            .expect("comment token should exist");
        let input_end = token_vec
            .last()
            .cloned()
            .expect("input end token should exist");
        token_vec.truncate(comment_index + 2);
        token_vec.push(input_end);
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(2).unwrap();
        assert_eq!(parser.current().token, Token::LineBreak);
        assert!(!line_break_skipped_for_own_line_block(&mut parser));
    }

    #[test]
    fn wikidot_g3_3458_own_line_eval_indented_comment_is_not_transparent() {
        use super::line_break_skipped_for_own_line_block;
        use crate::parsing::{Parser, Token};

        // G3 follow-up (#3458): an indented comment before a table
        // makes the comment rule yield a bare break instead of
        // vanishing, so the own-line evaluation must not see through
        // it and the break stays.
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("|| a || b ||\n  [!-- c --]\n|| c || d ||");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while !(parser.current().token == Token::LineBreak
            && parser.look_ahead(0).map(|token| token.token) == Some(Token::Whitespace)
            && parser.look_ahead(1).map(|token| token.token) == Some(Token::LeftComment))
        {
            parser.step().unwrap();
        }
        assert!(!line_break_skipped_for_own_line_block(&mut parser));
    }

    #[test]
    fn wikidot_g3_3458_own_line_eval_comment_run_iterates() {
        use super::line_break_skipped_for_own_line_block;
        use crate::parsing::{Parser, Token};

        // G3 follow-up (#3458): two vanishing comments in a row glued
        // to an own-line head are both consumed by the evaluation
        // loop before the head classifies the break as skipped.
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x\n[!-- c --][!-- d --]+ Heading");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(2).unwrap();
        assert_eq!(parser.current().token, Token::LineBreak);
        assert!(line_break_skipped_for_own_line_block(&mut parser));
    }

    #[test]
    fn wikidot_g3_3458_indented_comment_before_table_or_deflist_is_not_seen_through() {
        // G3 follow-up (#3458): an indented comment line before a table
        // or definition list makes the comment rule yield a bare break
        // instead of vanishing, so the own-line evaluation must not treat
        // the comment as transparent; the separator break stays.
        assert_eq!(
            render_wikidot("|| a || b ||\n  [!-- c --]\n|| c || d ||"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>"
        );
        assert_eq!(
            render_wikidot(": t1 : d1\n  [!-- c --]\n: t2 : d2"),
            "<dl>\n<dt>t1</dt>\n<dd>d1</dd>\n</dl>\n<br />\n<dl>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n"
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
