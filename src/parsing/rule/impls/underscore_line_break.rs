/*
 * parsing/rule/impls/underscore_line_break.rs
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
use std::num::NonZeroU32;

pub const RULE_UNDERSCORE_LINE_BREAK: Rule = Rule {
    name: "underscore-line-break",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to parse underscore line break");

    if parser.settings().layout.legacy() && wikidot_heading_owns_underscore(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let start_pos = parser.current().span_start();
    let at_bof_ws_only = parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_none()
        && parser.full_text().inner()[..start_pos]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0));
    let mut after_consumed_block_space = false;
    match parser.next_two_tokens() {
        (Token::Whitespace, Some(Token::Underscore)) => {
            parser.step()?;
        }
        (Token::Underscore, Some(_))
            if parser.start_of_line() && !parser.settings().layout.legacy() => {}
        (Token::Underscore, Some(_))
            if parser.settings().layout.legacy()
                && crate::parsing::consume::wikidot_underscore_after_consumed_block_space(
                    parser,
                ) =>
        {
            after_consumed_block_space = true;
        }
        (Token::Underscore, Some(_))
            if crate::parsing::consume::wikidot_underscore_after_stripped_lead(
                parser,
            ) => {}
        _ => return Err(parser.make_err(ParseErrorKind::RuleFailed)),
    }

    let single_line_context = parser.settings().layout.legacy()
        && (parser.in_wikidot_single_line_content()
            || parser.in_wikidot_definition_list_line()
            || parser.in_wikidot_center_line())
        && !parser.in_wikidot_heading_line();
    let (current, next) = parser.next_two_tokens();
    let terminal = parser.settings().layout.legacy()
        && current == Token::Underscore
        && next == Some(Token::InputEnd);
    if terminal {
        parser.step()?;
        if single_line_context {
            return ok!(Element::LineBreak);
        }
        return ok!(Element::LineBreaks(NonZeroU32::new(2).unwrap()));
    }
    let paragraph_break =
        current == Token::Underscore && next == Some(Token::ParagraphBreak);
    let has_line_break = current == Token::Underscore
        && matches!(next, Some(Token::LineBreak | Token::ParagraphBreak));
    if !has_line_break {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if single_line_context && paragraph_break {
        parser.step()?;
        return ok!(Element::LineBreak);
    }

    if paragraph_break && scored_span_closes_after_break(parser) {
        parser.step_n(2)?;
        return ok!(Element::LineBreak);
    }

    if parser.settings().layout.legacy()
        && paragraph_break
        && parser.native_blockquote_depth().is_some()
    {
        parser.step()?;
        return ok!(Element::LineBreaks(NonZeroU32::new(2).unwrap()));
    }

    if single_line_context
        && parser.native_blockquote_depth().is_none()
        && next == Some(Token::LineBreak)
        && pre_break_line_rule_at_next_line(parser)
    {
        parser.step()?;
        return ok!(Element::LineBreak);
    }

    let break_only_quote_row = parser.native_blockquote_depth().is_some() && {
        let source = parser.full_text().inner();
        let row = &source[parser.source_line_start_at(start_pos)..start_pos];
        row.bytes().all(|byte| matches!(byte, b'>' | b' ' | b'\t'))
    };

    parser.step_n(2)?;

    let mut strip_outcome = QuotePrefixStrip::None;
    let quoted_list_continuation =
        single_line_context && parser.current().token == Token::Quote;
    if parser.settings().layout.legacy() && !quoted_list_continuation {
        strip_outcome = strip_same_depth_quote_prefix(parser)?;
        let stripped_quote = strip_outcome == QuotePrefixStrip::Stripped;
        let exited_quote = parser.native_blockquote_depth().is_some()
            && strip_outcome == QuotePrefixStrip::None
            && parser.current().token != Token::Quote;
        let quote_kept_sol = exited_quote
            || matches!(
                strip_outcome,
                QuotePrefixStrip::ReachedEnd
                    | QuotePrefixStrip::BeforeUnwrappedPreBreak
                    | QuotePrefixStrip::BeforeClearFloat
            );
        if exited_quote && !paragraph_break && break_only_quote_row {
            return ok!(Element::LineBreaks(NonZeroU32::new(2).unwrap()));
        }
        let line_start = parser.source_line_start_at(parser.current().span_start());
        if !paragraph_break {
            parser.mark_wikidot_break_join_head(line_start);
        }
        if !stripped_quote && !quote_kept_sol && !paragraph_break {
            if pre_break_line_rule_at_current(parser) {
                parser.mark_wikidot_underscore_break_before_pre_break_line();
            } else {
                parser.clear_start_of_line();
            }
        }
    }

    let consumed_block_space_before_pre_break = parser.settings().layout.legacy()
        && after_consumed_block_space
        && !paragraph_break
        && pre_break_line_rule_at_current(parser);

    let next_is_bibliography = parser.settings().layout.legacy()
        && !paragraph_break
        && !single_line_context
        && wikidot_next_is_bibliography_block(parser);

    let bof_or_empty_fnb_before_bib = next_is_bibliography
        && !after_consumed_block_space
        && !paragraph_break
        && !single_line_context
        && (at_bof_ws_only
            || wikidot_preceded_only_by_empty_footnoteblock(parser, start_pos));

    let bof_before_pre_break = at_bof_ws_only
        && !after_consumed_block_space
        && !paragraph_break
        && !single_line_context
        && (parser.current().token == Token::Quote
            || wikidot_current_is_valid_heading(parser)
            || wikidot_current_is_valid_hr(parser));

    let bof_before_separator = at_bof_ws_only
        && !paragraph_break
        && parser.current().token == Token::Equals
        && pre_break_line_rule_at_current(parser);

    if bof_before_separator {
        ok!(Element::LineBreaks(NonZeroU32::new(3).unwrap()))
    } else if bof_before_pre_break || bof_or_empty_fnb_before_bib {
        ok!(false; Element::LineBreaks(NonZeroU32::new(2).unwrap()))
    } else if parser.settings().layout.legacy()
        && ((paragraph_break && !wikidot_paragraph_break_followed_by_block(parser))
            || consumed_block_space_before_pre_break
            || next_is_bibliography
            || matches!(
                strip_outcome,
                QuotePrefixStrip::ReachedEnd | QuotePrefixStrip::BeforeUnwrappedPreBreak
            ))
    {
        ok!(Element::LineBreaks(NonZeroU32::new(2).unwrap()))
    } else if parser.settings().layout.legacy()
        && (strip_outcome == QuotePrefixStrip::BeforeClearFloat
            || after_consumed_block_space
            || (!single_line_context && wikidot_next_is_aligned_image_block(parser))
            || (!single_line_context && wikidot_next_is_block_closer(parser))
            || (paragraph_break && wikidot_next_is_align_block(parser)))
    {
        ok!(Element::LineBreaks(NonZeroU32::new(1).unwrap()))
    } else {
        ok!(Element::LineBreak)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum QuotePrefixStrip {
    None,
    Stripped,
    ReachedEnd,
    BeforeUnwrappedPreBreak,
    BeforeClearFloat,
}

fn wikidot_paragraph_break_followed_by_block<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    match parser.current().token {
        Token::TripleDash => {
            parser.token_slice(parser.current()).len() >= 4
                && parser.look_ahead(0).is_some_and(|token| {
                    matches!(
                        token.token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    )
                })
        }
        Token::Heading
        | Token::Quote
        | Token::BulletItem
        | Token::NumberedItem
        | Token::ClearFloatLeft
        | Token::ClearFloatRight
        | Token::ClearFloatBoth => true,
        Token::LeftBlock => {
            let mut probe = parser.clone();
            probe.get_block_name(false).is_ok_and(|head| {
                is_wikidot_block_level_tag(&head.name)
                    && (!needs_wikidot_closer(&head.name)
                        || parser
                            .wikidot_block_pair_at_head_byte(
                                parser.current().span_start(),
                            )
                            .is_some())
            })
        }
        Token::LeftBlockEnd => {
            let mut probe = parser.clone();
            probe.step().is_ok()
                && probe.get_block_name_after_end_marker().is_ok_and(|head| {
                    is_wikidot_block_level_close_tag(&head.name)
                        && (!needs_wikidot_opener(&head.name)
                            || parser
                                .wikidot_block_pair_at_closer_byte(
                                    parser.current().span_start(),
                                )
                                .is_some())
                })
        }
        Token::Equals => {
            parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::Whitespace)
                && parser
                    .look_ahead(1)
                    .is_some_and(|token| token.token != Token::InputEnd)
        }
        _ => false,
    }
}

fn needs_wikidot_closer(name: &str) -> bool {
    let base = name.strip_suffix('_').unwrap_or(name);
    base.eq_ignore_ascii_case("div")
        || base.eq_ignore_ascii_case("collapsible")
        || matches!(base, "=" | "<" | ">" | "==")
}

fn scored_span_closes_after_break<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut probe = parser.clone();
    parser.in_wikidot_scored_span_body()
        && probe.step_n(2).is_ok()
        && probe.current().token == Token::LeftBlockEnd
        && probe.step().is_ok()
        && probe
            .get_block_name_after_end_marker()
            .is_ok_and(|head| head.name.eq_ignore_ascii_case("span"))
}

fn needs_wikidot_opener(name: &str) -> bool {
    needs_wikidot_closer(name)
        || name.eq_ignore_ascii_case("ul")
        || name.eq_ignore_ascii_case("ol")
}

fn wikidot_next_is_align_block<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut probe = parser.clone();
    parser.current().token == Token::LeftBlock
        && probe
            .get_block_name(false)
            .is_ok_and(|head| matches!(head.name.as_ref(), "=" | "<" | ">" | "=="))
}

fn wikidot_next_is_block_closer<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    parser.current().token == Token::LeftBlockEnd
        && wikidot_paragraph_break_followed_by_block(parser)
}

fn is_wikidot_block_level_tag(name: &str) -> bool {
    let base = name.strip_suffix('_').unwrap_or(name);
    base.eq_ignore_ascii_case("module")
        || base.eq_ignore_ascii_case("div")
        || base.eq_ignore_ascii_case("collapsible")
        || base.eq_ignore_ascii_case("code")
        || base.eq_ignore_ascii_case("tabview")
        || base.eq_ignore_ascii_case("table")
        || base.eq_ignore_ascii_case("note")
        || base.eq_ignore_ascii_case("bibliography")
        || base.eq_ignore_ascii_case("math")
        || base.eq_ignore_ascii_case("html")
        || base.eq_ignore_ascii_case("toc")
        || base.eq_ignore_ascii_case("f<toc")
        || base.eq_ignore_ascii_case("f>toc")
        || base.eq_ignore_ascii_case("embed")
        || base.eq_ignore_ascii_case("ul")
        || base.eq_ignore_ascii_case("ol")
        || base.eq_ignore_ascii_case("gallery")
        || base.eq_ignore_ascii_case("iframe")
        || base.eq_ignore_ascii_case("footnoteblock")
        || is_wikidot_aligned_image_tag(base)
        || matches!(base, "=" | "<" | ">" | "==")
}

fn is_wikidot_aligned_image_tag(name: &str) -> bool {
    name.eq_ignore_ascii_case("=image")
        || name.eq_ignore_ascii_case("<image")
        || name.eq_ignore_ascii_case(">image")
        || name.eq_ignore_ascii_case("f<image")
        || name.eq_ignore_ascii_case("f=image")
        || name.eq_ignore_ascii_case("f>image")
}

fn wikidot_next_is_aligned_image_block<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if parser.current().token != Token::LeftBlock {
        return false;
    }
    let mut probe = parser.clone();
    probe
        .get_block_name(false)
        .is_ok_and(|head| is_wikidot_aligned_image_tag(&head.name))
}

#[inline(never)]
fn wikidot_next_is_bibliography_block<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if parser.current().token != Token::LeftBlock {
        return false;
    }
    let mut probe = parser.clone();
    probe
        .get_block_name(false)
        .is_ok_and(|head| head.name.eq_ignore_ascii_case("bibliography"))
}

fn is_wikidot_block_level_close_tag(name: &str) -> bool {
    let base = name.strip_suffix('_').unwrap_or(name);
    is_wikidot_block_level_tag(name)
        || base.eq_ignore_ascii_case("tab")
        || base.eq_ignore_ascii_case("cell")
        || base.eq_ignore_ascii_case("row")
        || base.eq_ignore_ascii_case("li")
        || base.eq_ignore_ascii_case("blockquote")
        || base.eq_ignore_ascii_case("form")
}

fn strip_same_depth_quote_prefix<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<QuotePrefixStrip, ParseError> {
    let Some(active_depth) = parser.native_blockquote_depth() else {
        return Ok(QuotePrefixStrip::None);
    };
    let mut skipped_bare_empty = false;
    while parser.current().token == Token::Quote
        && parser.token_slice(parser.current()).len() == active_depth
    {
        if let Some(outcome) = quoted_pre_break_line_rule(parser) {
            return Ok(outcome);
        }
        match parser.look_ahead(0).map(|token| token.token) {
            Some(Token::LineBreak) => {
                parser.step_n(2)?;
                skipped_bare_empty = true;
            }
            Some(Token::ParagraphBreak | Token::InputEnd) | None => {
                parser.step()?;
                return Ok(QuotePrefixStrip::ReachedEnd);
            }
            _ => {
                parser.step()?;
                parser.get_optional_space()?;
                parser.clear_start_of_line();
                parser.mark_quote_body_prepared_at_current_line();
                return Ok(QuotePrefixStrip::Stripped);
            }
        }
    }
    if skipped_bare_empty
        && matches!(
            parser.current().token,
            Token::ParagraphBreak | Token::InputEnd
        )
    {
        return Ok(QuotePrefixStrip::ReachedEnd);
    }
    Ok(QuotePrefixStrip::None)
}

fn quoted_pre_break_line_rule(parser: &Parser<'_, '_>) -> Option<QuotePrefixStrip> {
    let space = parser.look_ahead(0)?;
    if space.token != Token::Whitespace || space.slice != " " {
        return None;
    }
    let marker = parser.look_ahead(1)?;
    let after_marker = parser.look_ahead(2).map(|token| token.token);
    match marker.token {
        Token::Heading if after_marker == Some(Token::Whitespace) => {
            Some(QuotePrefixStrip::BeforeUnwrappedPreBreak)
        }
        Token::TripleDash
            if matches!(
                after_marker,
                Some(Token::LineBreak | Token::ParagraphBreak | Token::InputEnd)
            ) =>
        {
            Some(QuotePrefixStrip::BeforeUnwrappedPreBreak)
        }
        Token::ClearFloatBoth | Token::ClearFloatLeft | Token::ClearFloatRight
            if matches!(
                after_marker,
                Some(Token::LineBreak | Token::ParagraphBreak | Token::InputEnd)
            ) =>
        {
            Some(QuotePrefixStrip::BeforeClearFloat)
        }
        _ => None,
    }
}

#[inline(never)]
fn wikidot_preceded_only_by_empty_footnoteblock(
    parser: &Parser<'_, '_>,
    start_pos: usize,
) -> bool {
    if parser.native_blockquote_depth().is_some() || parser.footnote_count() > 0 {
        return false;
    }
    let trimmed = parser.full_text().inner()[..start_pos].trim();
    let Some(rest) = trimmed.strip_prefix("[[") else {
        return false;
    };
    let Some(inner) = rest.strip_suffix("]]") else {
        return false;
    };
    !inner.contains("]]")
        && inner
            .get(.."footnoteblock".len())
            .is_some_and(|head| head.eq_ignore_ascii_case("footnoteblock"))
        && inner
            .as_bytes()
            .get("footnoteblock".len())
            .is_none_or(|byte| matches!(byte, b' ' | b'\t'))
}

#[inline(never)]
fn wikidot_current_is_valid_heading(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token != Token::Heading {
        return false;
    }
    let source = parser.full_text().inner();
    let rest = &source[parser.current().span_start()..];
    let pluses = rest.bytes().take_while(|byte| *byte == b'+').count();
    if !(1..=6).contains(&pluses) {
        return false;
    }
    let suffix = &rest[pluses..];
    let suffix = suffix.strip_prefix('*').unwrap_or(suffix);
    suffix.starts_with([' ', '\t'])
}

#[inline(never)]
fn wikidot_current_is_valid_hr(parser: &Parser<'_, '_>) -> bool {
    parser.current().token == Token::TripleDash
        && parser.token_slice(parser.current()).len() >= 4
        && parser.look_ahead(0).is_some_and(|token| {
            matches!(
                token.token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        })
}

fn pre_break_line_rule_at_current(parser: &Parser<'_, '_>) -> bool {
    pre_break_line_rule_starts_with(parser.current().token, |offset| {
        parser.look_ahead(offset).map(|token| token.token)
    })
}

fn pre_break_line_rule_at_next_line(parser: &Parser<'_, '_>) -> bool {
    parser.look_ahead(1).is_some_and(|first| {
        pre_break_line_rule_starts_with(first.token, |offset| {
            parser.look_ahead(offset + 2).map(|token| token.token)
        })
    })
}

fn pre_break_line_rule_starts_with(
    first: Token,
    following: impl Fn(usize) -> Option<Token>,
) -> bool {
    let ends_line = |offset| {
        matches!(
            following(offset),
            Some(Token::LineBreak | Token::ParagraphBreak | Token::InputEnd)
        )
    };
    match first {
        Token::Quote | Token::Heading | Token::TripleDash => true,
        Token::ClearFloatBoth | Token::ClearFloatLeft | Token::ClearFloatRight => {
            ends_line(0)
        }
        Token::Equals => {
            let run = (0..)
                .take_while(|&offset| following(offset) == Some(Token::Equals))
                .count();
            run >= 3 && ends_line(run)
        }
        _ => false,
    }
}

fn wikidot_heading_owns_underscore(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let underscore = if parser.current().token == Token::Whitespace {
        parser
            .look_ahead(0)
            .filter(|token| token.token == Token::Underscore)
            .map(|token| token.span_start())
    } else if parser.current().token == Token::Underscore {
        Some(parser.current().span_start())
    } else {
        None
    };
    let Some(underscore) = underscore else {
        return false;
    };
    let line_start = source[..underscore]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let (_, prefix) =
        crate::preproc::quote_depth_and_body(&source[line_start..underscore]);
    let pluses = prefix.bytes().take_while(|byte| *byte == b'+').count();
    if !(1..=6).contains(&pluses) {
        return false;
    }
    let suffix = &prefix[pluses..];
    let suffix = suffix.strip_prefix('*').unwrap_or(suffix);
    suffix.starts_with([' ', '\t'])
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
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_heading_keeps_a_trailing_underscore_literal() {
        assert_eq!(
            render("+ A _\nB"),
            "<h1 id=\"toc0\"><span>A _</span></h1><p>B</p>",
        );
    }

    #[test]
    fn wikidot_underscore_break_paragraph_boundaries() {
        assert_eq!(render("[[div]]\n _\n[[/div]]"), "<div><p><br /></p></div>",);
        assert_eq!(
            render("[[div]]\n _\n[[div]]\n[[/div]]\n[[/div]]"),
            "<div><br />\n</div>",
        );
        assert_eq!(
            render(" _\n\n> x"),
            "<p><br /></p><blockquote><p>x</p></blockquote>",
        );
        assert_eq!(
            render("[[div]]\n[[/div]]\n\n _\n**a**"),
            "<p><br />\n<strong>a</strong></p>",
        );
        assert_eq!(
            render("x\n\n _\n**a**"),
            "<p>x</p><p><br />\n<strong>a</strong></p>",
        );
        assert_eq!(
            render("[[div]]\n _\nx\n[[/div]]"),
            "<div><p><br />\nx</p></div>"
        );
        assert_eq!(
            render("A _\n\n* item"),
            "<p>A<br /></p><ul>\n<li>item</li>\n</ul>",
        );
        assert_eq!(
            render("A _\n\n[[div]]\nx\n[[/div]]"),
            "<p>A<br /></p><div><p>x</p></div>",
        );
    }

    #[test]
    fn wikidot_underscore_break_kept_shapes_are_preserved() {
        assert_eq!(render(" _\n\nB"), "<p><br />\n<br />\nB</p>");
        assert_eq!(
            render("[[div]]\n[[/div]]\n _\n**a**"),
            "<br />\n<br />\n<strong>a</strong>",
        );
        assert_eq!(
            render("A _\n\n||a||"),
            "A<br />\n<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        );
    }

    #[test]
    fn wikidot_paragraph_break_after_underscore_emits_two_breaks() {
        assert_eq!(render("A _\n\nB"), "<p>A<br />\n<br />\nB</p>");
        assert_eq!(render("A _\nB"), "<p>A<br />\nB</p>");
    }

    #[test]
    fn wikidot_trailing_underscore_break_in_native_and_definition_lists() {
        assert_eq!(
            render("* a _\n\n* b"),
            "<ul>\n<li>a<br /></li>\n<li>b</li>\n</ul>",
        );
        assert_eq!(
            render("* a _\n\n * b"),
            "<ul>\n<li>a<br />\n\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ul>",
        );
        assert_eq!(
            render("* a\n * b _\n\n* c"),
            "<ul>\n<li>a\n<ul>\n<li>b<br /></li>\n</ul>\n</li>\n<li>c</li>\n</ul>",
        );
        assert_eq!(
            render("# a _\n\n# b"),
            "<ol>\n<li>a<br /></li>\n<li>b</li>\n</ol>",
        );
        assert_eq!(
            render("* a _\n\n\n* b"),
            "<ul>\n<li>a<br /></li>\n<li>b</li>\n</ul>",
        );
        assert_eq!(
            render("* a _\n\n\n * b"),
            "<ul>\n<li>a<br />\n\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ul>",
        );
        assert_eq!(
            render("* a _\n\nb"),
            "<ul>\n<li>a<br /></li>\n</ul><p>b</p>",
        );
        assert_eq!(
            render("* a _\n\n# b"),
            "<ul>\n<li>a<br /></li>\n</ul><ol>\n<li>b</li>\n</ol>",
        );
        assert_eq!(
            render("* a\n\n* b"),
            "<ul>\n<li>a</li>\n</ul><ul>\n<li>b</li>\n</ul>",
        );
        assert_eq!(
            render(": t1 : d1 _\n\n: t2 : d2"),
            "<dl>\n<dt>t1</dt>\n<dd>d1<br />\n</dd>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : d1 _\n\n\n: t2 : d2"),
            "<dl>\n<dt>t1</dt>\n<dd>d1<br />\n</dd>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : d1 _\n\nb"),
            "<dl>\n<dt>t1</dt>\n<dd>d1<br />\n</dd>\n</dl>\n<p>b</p>",
        );
        assert_eq!(
            render(": t1 : d1 _"),
            "<dl>\n<dt>t1</dt>\n<dd>d1<br />\n</dd>\n</dl>\n",
        );
        assert_eq!(
            render(": t1 : d1 _\nb"),
            "<dl>\n<dt>t1</dt>\n<dd>d1<br />\nb</dd>\n</dl>\n",
        );
    }

    #[test]
    fn wikidot_trailing_underscore_break_in_blockquotes() {
        assert_eq!(
            render("> a _\n\n> b"),
            "<blockquote>a<br />\n<br /></blockquote><blockquote><p>b</p></blockquote>",
        );
        assert_eq!(
            render("> x\n> a _\n\n> b"),
            "<blockquote>x<br />\na<br />\n<br /></blockquote><blockquote><p>b</p></blockquote>",
        );
        assert_eq!(
            render("> p1\n> \n> a _\n\n> b"),
            "<blockquote><p>p1</p>\na<br />\n<br /></blockquote><blockquote><p>b</p></blockquote>",
        );
        assert_eq!(
            render("> p1\n> \n> a _\n\nb"),
            "<blockquote><p>p1</p>\na<br />\n<br /></blockquote><p>b</p>",
        );
        assert_eq!(render("> a _"), "<blockquote>a<br />\n<br /></blockquote>",);
        assert_eq!(
            render(">> a _"),
            "<blockquote><blockquote>a<br />\n<br /></blockquote></blockquote>",
        );
        assert_eq!(
            render("> p1\n> \n> a _"),
            "<blockquote><p>p1</p>\na<br />\n<br /></blockquote>",
        );
        assert_eq!(
            render(">> a _\n> b"),
            "<blockquote><blockquote><p>a<br /></p></blockquote><p>b</p></blockquote>",
        );
        assert_eq!(
            render(">>> a _\n> b"),
            "<blockquote><blockquote><blockquote><p>a<br /></p></blockquote></blockquote><p>b</p></blockquote>",
        );
        assert_eq!(
            render(">> x\n>> a _\n> b"),
            "<blockquote><blockquote><p>x<br />\na<br /></p></blockquote><p>b</p></blockquote>",
        );
        assert_eq!(
            render("> a _\n>> b"),
            "<blockquote>a<br />\n<br />\n<blockquote><p>b</p></blockquote></blockquote>",
        );
        assert_eq!(
            render("> a _\n>>> b"),
            "<blockquote>a<br />\n<br />\n<blockquote><blockquote><p>b</p></blockquote></blockquote></blockquote>",
        );
        assert_eq!(
            render("> p1\n> \n> a _\n>> b"),
            "<blockquote><p>p1</p>\na<br />\n<br />\n<blockquote><p>b</p></blockquote></blockquote>",
        );
        assert_eq!(
            render("> a _\n>> b\n> c"),
            "<blockquote>a<br />\n<br />\n<blockquote><p>b</p></blockquote><p>c</p></blockquote>",
        );
        assert_eq!(
            render("> a _\n>\n> b"),
            "<blockquote><p>a<br />\nb</p></blockquote>",
        );
        assert_eq!(
            render("> a _\n>\n>\n> b"),
            "<blockquote><p>a<br />\nb</p></blockquote>",
        );
        assert_eq!(
            render("> a _\n>"),
            "<blockquote>a<br />\n<br /></blockquote>",
        );
        assert_eq!(
            render("> a _\n>\n>> b"),
            "<blockquote>a<br />\n<br />\n<blockquote><p>b</p></blockquote></blockquote>",
        );
        assert_eq!(
            render("> a _\n> \n>> b"),
            "<blockquote><p>a<br /></p><blockquote><p>b</p></blockquote></blockquote>",
        );
        assert_eq!(
            render("> a _\n> \n> b"),
            "<blockquote><p>a<br />\n<br />\nb</p></blockquote>",
        );
        assert_eq!(
            render("> a _\n> "),
            "<blockquote><p>a<br /></p></blockquote>",
        );
        assert_eq!(
            render("> a _\n> b"),
            "<blockquote><p>a<br />\nb</p></blockquote>",
        );
        assert_eq!(
            render("> a _\n> b\n\nc"),
            "<blockquote><p>a<br />\nb</p></blockquote><p>c</p>",
        );
    }

    /// Live-pinned against sandbox-for-codex/ftml-2414-underscore-20261208-115400-e793bcd1
    /// (rev 0 / 1548880125).
    #[test]
    fn wikidot_underscore_before_blank_and_block_emits_single_break() {
        assert_eq!(render("a\n\n _\n\n----"), "<p>a</p><p><br /></p><hr>");
        assert_eq!(render("a _\n\n----"), "<p>a<br /></p><hr>");
        assert_eq!(render(" _\n\n----"), "<p><br /></p><hr>");
        assert_eq!(render("a\n\n _\n\n\n----"), "<p>a</p><p><br /></p><hr>");
        assert_eq!(
            render(
                "a\n\n _\n\n[[module CSS]]\n.probe-2414-a { display: block; }\n[[/module]]\n\nb"
            ),
            "<p>a</p><p><br /></p><p>b</p>",
        );
        assert_eq!(
            render(
                "a _\n\n[[module CSS]]\n.probe-2414-b { display: block; }\n[[/module]]\n\nb"
            ),
            "<p>a<br /></p><p>b</p>",
        );
        assert_eq!(
            render("a\n\n _\n\n[[div]]\nx\n[[/div]]"),
            "<p>a</p><p><br /></p><div><p>x</p></div>",
        );
        assert_eq!(
            render("a\n\n _\n\n+ h"),
            "<p>a</p><p><br /></p><h1 id=\"toc0\"><span>h</span></h1>",
        );
        assert_eq!(
            render("a\n\n _\n\n> q"),
            "<p>a</p><p><br /></p><blockquote><p>q</p></blockquote>",
        );
        assert_eq!(
            render("a\n\n _\n\n* item"),
            "<p>a</p><p><br /></p><ul>\n<li>item</li>\n</ul>",
        );
        assert_eq!(
            render("a\n\n _\n\n[[code]]\nx\n[[/code]]"),
            "<p>a</p><p><br /></p><div class=\"code\">\n<pre><code>x</code></pre></div>",
        );
        assert_eq!(
            render("[[div]]\na\n\n _\n\n[[/div]]"),
            "<div><p>a</p><p><br /></p></div>",
        );
        // Simple table control: live keeps two bare breaks before ||c||.
        assert_eq!(
            render("a\n\n _\n\n||c||"),
            "<p>a</p><br />\n<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n</tr>\n</table>",
        );
    }

    /// Live-pinned against sandbox-for-codex/ftml-2414-underscore-20261208-115400-e793bcd1
    /// (rev 0 / 1548880125).
    #[test]
    fn wikidot_consecutive_standalone_underscore_lines_keep_all_breaks() {
        assert_eq!(render("a\n\n _\nb"), "<p>a</p><p><br />\nb</p>");
        assert_eq!(render("a\n\n _\n _\nb"), "<p>a</p><p><br />\n<br />\nb</p>");
        assert_eq!(render("a\n\n _\n\nb"), "<p>a</p><p><br />\n<br />\nb</p>");
        assert_eq!(
            render("a\n\n _\n _\n\nb"),
            "<p>a</p><p><br />\n<br />\n<br />\nb</p>",
        );
        assert_eq!(
            render("a\n\n _\n _\n _\n\nb"),
            "<p>a</p><p><br />\n<br />\n<br />\n<br />\nb</p>",
        );
        assert_eq!(
            render("a\n\n _\n _\n\n----"),
            "<p>a</p><p><br />\n<br /></p><hr>",
        );
        assert_eq!(render(" _\nb"), "<p><br />\nb</p>");
    }

    #[test]
    fn wikidot_underscore_break_preserves_clear_float_start_of_line() {
        assert_eq!(
            render("alpha _\n~~~~"),
            "<p>alpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render("alpha _\n~~~~<"),
            "<p>alpha<br /></p><div style=\"clear:left; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render("alpha _\n~~~~>"),
            "<p>alpha<br /></p><div style=\"clear:right; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render("alpha _\n~~~~~"),
            "<p>alpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render("alpha _\n~~~~\nbeta"),
            "<p>alpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>beta</p>",
        );
        assert_eq!(
            render(" _\n~~~~"),
            "<p><br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render("alpha _\n~~~~ trailing"),
            "<p>alpha<br />\n~~~~ trailing</p>",
        );
        assert_eq!(render("alpha _\n~~~~ "), "<p>alpha<br />\n~~~~</p>");
        assert_eq!(
            render("* alpha _\n~~~~"),
            "<ul>\n<li>alpha<br /></li>\n</ul><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render("* alpha _\n~~~~<"),
            "<ul>\n<li>alpha<br /></li>\n</ul><div style=\"clear:left; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render("* alpha _\n~~~~>"),
            "<ul>\n<li>alpha<br /></li>\n</ul><div style=\"clear:right; height: 0px; font-size: 1px\"></div>",
        );
        assert_eq!(
            render("* alpha _\n~~~~ trailing"),
            "<ul>\n<li>alpha<br />\n~~~~ trailing</li>\n</ul>",
        );
    }

    #[test]
    fn wikidot_underscore_break_preserves_quoted_pre_break_block_markers() {
        assert_eq!(
            render("> alpha _\n> + Heading"),
            "<blockquote>alpha<br />\n<br />\n<h1 id=\"toc0\"><span>Heading</span></h1></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> ----"),
            "<blockquote>alpha<br />\n<br />\n<hr></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> ~~~~"),
            "<blockquote><p>alpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> ~~~~<"),
            "<blockquote><p>alpha<br /></p><div style=\"clear:left; height: 0px; font-size: 1px\"></div></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> ~~~~>"),
            "<blockquote><p>alpha<br /></p><div style=\"clear:right; height: 0px; font-size: 1px\"></div></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> + Heading\n> beta"),
            "<blockquote>alpha<br />\n<br />\n<h1 id=\"toc0\"><span>Heading</span></h1><p>beta</p></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> ----\n> beta"),
            "<blockquote>alpha<br />\n<br />\n<hr><p>beta</p></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> ~~~~\n> beta"),
            "<blockquote><p>alpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>beta</p></blockquote>",
        );
        assert_eq!(
            render("> line1\n> alpha _\n> + Heading"),
            "<blockquote>line1<br />\nalpha<br />\n<br />\n<h1 id=\"toc0\"><span>Heading</span></h1></blockquote>",
        );
        assert_eq!(
            render("> line1\n> alpha _\n> ~~~~"),
            "<blockquote><p>line1<br />\nalpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div></blockquote>",
        );
        assert_eq!(
            render("> p1\n> \n> alpha _\n> + Heading"),
            "<blockquote><p>p1</p>\nalpha<br />\n<br />\n<h1 id=\"toc0\"><span>Heading</span></h1></blockquote>",
        );
        assert_eq!(
            render("> p1\n> \n> alpha _\n> ----"),
            "<blockquote><p>p1</p>\nalpha<br />\n<br />\n<hr></blockquote>",
        );
        assert_eq!(
            render("> p1\n> \n> alpha _\n> ~~~~"),
            "<blockquote><p>p1</p><p>alpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div></blockquote>",
        );
        assert_eq!(
            render(">> alpha _\n>> + Heading"),
            "<blockquote><blockquote>alpha<br />\n<br />\n<h1 id=\"toc0\"><span>Heading</span></h1></blockquote></blockquote>",
        );
        assert_eq!(
            render(">> alpha _\n>> ----"),
            "<blockquote><blockquote>alpha<br />\n<br />\n<hr></blockquote></blockquote>",
        );
        assert_eq!(
            render(">> alpha _\n>> ~~~~"),
            "<blockquote><blockquote><p>alpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div></blockquote></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n>\n> + Heading"),
            "<blockquote>alpha<br />\n<br />\n<h1 id=\"toc0\"><span>Heading</span></h1></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n>\n> ----"),
            "<blockquote>alpha<br />\n<br />\n<hr></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n>\n> ~~~~"),
            "<blockquote><p>alpha<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n>  + Heading"),
            "<blockquote><p>alpha<br />\n+ Heading</p></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n>  ----"),
            "<blockquote><p>alpha<br />\n&#8212;&#8212;</p></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n>  ~~~~"),
            "<blockquote><p>alpha<br />\n~~~~</p></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> ~~~~ trailing"),
            "<blockquote><p>alpha<br />\n~~~~ trailing</p></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n> ---- trailing"),
            "<blockquote><p>alpha<br />\n&#8212;&#8212; trailing</p></blockquote>",
        );
        assert_eq!(
            render("> alpha _\n>\t+ Heading"),
            "<blockquote><p>alpha<br />\n+ Heading</p></blockquote>",
        );
    }

    #[test]
    fn wikidot_seven_plus_lines_do_not_own_underscore_and_quote_exit_keeps_sol() {
        assert_eq!(
            render("+++++++ x _\nhello"),
            "<p>+++++++ x<br />\nhello</p>",
        );
        assert_eq!(
            render("+++++++* x _\nhello"),
            "<p>+++++++* x<br />\nhello</p>",
        );
        assert_eq!(
            render("+++++++ x _\n: k : v"),
            "<p>+++++++ x<br />\n: k : v</p>",
        );
        assert_eq!(
            render("> x _\n: k : v"),
            "<blockquote>x<br />\n<br /></blockquote><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n",
        );
        assert_eq!(
            render("> x _\n|| a ||"),
            "<blockquote>x<br />\n<br /></blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render("> x _\n* item"),
            "<blockquote>x<br />\n<br /></blockquote><ul>\n<li>item</li>\n</ul>",
        );
        assert_eq!(
            render("> x _\n# item"),
            "<blockquote>x<br />\n<br /></blockquote><ol>\n<li>item</li>\n</ol>",
        );
    }

    #[test]
    fn wikidot_underscore_break_after_toc_or_footnoteblock_space() {
        let toc_out = render("[[toc]] _\na");
        assert!(
            toc_out.contains("</table><p><br />\na</p>"),
            "toc trailing space + underscore break should preserve leading <br />: {toc_out}"
        );
        let ftoc_out = render("[[f>toc]] _\na");
        assert!(
            ftoc_out.ends_with("<p><br />\na</p>"),
            "f>toc trailing space + underscore break should preserve leading <br />: {ftoc_out}"
        );
    }

    #[test]
    fn wikidot_math_closer_consumes_single_space_before_underscore_break() {
        let html = render("[[math]]\nx=1\n[[/math]] _\nafter");
        assert!(
            html.ends_with("<p>_<br />\nafter</p>"),
            "single space after [[/math]] is consumed by math closer: {html}"
        );

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut src =
            "+ Head1 [[math]]\na+b\n[[/math]] _\n[[=image https://example.com/a.png]]"
                .to_owned();
        crate::preprocess_for_layout(&mut src, settings.layout);
        let tokenization = crate::tokenize(&src);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let literal_math = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(
            literal_math.contains(
                "[[/math]]<br /></p><div class=\"image-container aligncenter\">"
            ),
            "literal [[/math]] should still allow underscore break before aligned image: {literal_math}"
        );
    }

    #[test]
    fn wikidot_underscore_break_before_aligned_image_preserves_single_br() {
        let single = render("a _\n[[=image https://example.com/a.png]]");
        assert!(
            single
                .starts_with("<p>a<br /></p><div class=\"image-container aligncenter\">"),
            "single newline underscore break before aligned image keeps <br />: {single}"
        );
        let blank = render("a _\n\n[[=image https://example.com/a.png]]");
        assert!(
            blank
                .starts_with("<p>a<br /></p><div class=\"image-container aligncenter\">"),
            "blank line after underscore break before aligned image emits single <br />: {blank}"
        );
    }

    #[test]
    fn wikidot_toc_and_footnoteblock_underscore_before_pre_break_blocks() {
        let toc_head = render("[[f>toc]] _\n+ Head");
        assert!(
            toc_head.contains("</div><br />\n<br />\n<h1"),
            "f>toc underscore break before heading should emit two breaks: {toc_head}"
        );
        let toc_hr = render("[[toc]] _\n----");
        assert!(
            toc_hr.contains("</table><br />\n<br />\n<hr"),
            "toc underscore break before hr should emit two breaks: {toc_hr}"
        );
        let fb_head =
            render("a[[footnote]]f[[/footnote]]\n\n[[footnoteblock]] _\n+ Head");
        assert!(
            fb_head.contains("</div><br />\n<br />\n<br />\n<h1"),
            "footnoteblock underscore break before heading should emit three breaks: {fb_head}"
        );
    }

    #[test]
    fn wikidot_bof_underscore_break_before_pre_break_blocks() {
        assert_eq!(render(" _\n----"), "<br />\n<br />\n<hr>");
        assert_eq!(render("[[footnoteblock]] _\n----"), "<br />\n<br />\n<hr>");
        assert_eq!(
            render(" _\n+ H1"),
            "<br />\n<br />\n<h1 id=\"toc0\"><span>H1</span></h1>"
        );
        assert_eq!(
            render("[[footnoteblock]] _\n> quote"),
            "<br />\n<br />\n<blockquote><p>quote</p></blockquote>"
        );
        assert_eq!(render(" _\nhello"), "<p><br />\nhello</p>");
    }

    #[test]
    fn wikidot_underscore_break_before_bibliography() {
        let bof = render(" _\n[[bibliography]]\n: a : A\n[[/bibliography]]");
        assert!(
            bof.starts_with("<br />\n<br />\n<div class=\"bibitems\">"),
            "BOF underscore break before bibliography should emit two bare breaks: {bof}"
        );
        let bibcite =
            render("((bibcite a)) _\n[[bibliography]]\n: a : A\n[[/bibliography]]");
        assert!(
            bibcite.contains("</a><br />\n<br /></p><div class=\"bibitems\">"),
            "bibcite underscore break before bibliography should emit two breaks: {bibcite}"
        );
    }

    #[test]
    fn wikidot_bof_underscore_break_validates_heading_hr_and_empty_footnoteblock_bib() {
        let render_any = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        assert_eq!(
            render_any(" _\n+** bold**\n---"),
            "<p><br />\n+** bold**<br />\n&#8212;-</p>"
        );
        assert_eq!(render(" _\n----x"), "<p><br />\n&#8212;&#8212;x</p>");
        let fnb_bib =
            render("[[footnoteblock]]\n _\n[[bibliography]]\n: a : A\n[[/bibliography]]");
        assert!(
            fnb_bib.starts_with("<br />\n<br />\n<div class=\"bibitems\">"),
            "empty footnoteblock + underscore break before bibliography should be bare: {fnb_bib}"
        );
    }
}

#[cfg(test)]
mod targeted_underscore_break_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(
        token: Token,
        slice: &str,
        span: std::ops::Range<usize>,
    ) -> ExtractedToken<'_> {
        ExtractedToken { token, slice, span }
    }

    #[test]
    fn underscore_break_helper_edge_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let shape = crate::tokenize(">\n\n");
        let tokenization = shape.with_tokens(vec![
            token(Token::Quote, ">", 0..1),
            token(Token::LineBreak, "\n", 1..2),
            token(Token::ParagraphBreak, "\n", 2..3),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_native_blockquote_depth(Some(1));
        assert_eq!(
            strip_same_depth_quote_prefix(&mut parser).unwrap(),
            QuotePrefixStrip::ReachedEnd
        );
        assert!(!wikidot_preceded_only_by_empty_footnoteblock(&parser, 1));

        let shape = crate::tokenize("x");
        let tokenization = shape.with_tokens(vec![
            token(Token::LineBreak, "\n", 0..1),
            token(Token::Underscore, "_", 1..2),
        ]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!pre_break_line_rule_at_next_line(&parser));

        let source = "[[footnoteblock ]] _";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let start_pos = source.find('_').unwrap();
        assert!(wikidot_preceded_only_by_empty_footnoteblock(
            &parser, start_pos
        ));

        let shape = crate::tokenize("x");
        let tokenization = shape.with_tokens(vec![
            token(Token::Heading, "x", 0..1),
            token(Token::Other, "x", 0..1),
        ]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_current_is_valid_heading(&parser));
        assert!(!wikidot_heading_owns_underscore(&parser));
    }
}
