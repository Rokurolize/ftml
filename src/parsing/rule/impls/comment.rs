/*
 * parsing/rule/impls/comment.rs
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
use crate::delayed::{DelayedElement, GeneratedInput};
use crate::parsing::collect::{TokenWindow, comment_closer_token_count_at};

pub const RULE_COMMENT: Rule = Rule {
    name: "comment",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming tokens until end of comment");

    let opener_at_line_start = parser.start_of_line();
    let opener_start = parser.current().span_start();
    let indented_comment_only_lead = !opener_at_line_start && {
        let source = parser.full_text().inner();
        let line_start = source[..opener_start]
            .rfind('\n')
            .map_or(0, |newline| newline + 1);
        opener_start > line_start
            && source[line_start..opener_start]
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t'))
    };
    assert_step(parser, Token::LeftComment)?;
    let mut generated = Vec::<GeneratedInput>::new();
    let mut pending_iftags_swallows = Vec::<usize>::new();

    loop {
        if parser.settings().layout.legacy()
            && parser.discarding_hidden_body()
            && parser.at_hidden_body_boundary()
        {
            return Err(parser.make_err(ParseErrorKind::BlockExpectedEnd));
        }

        if parser.discarding_hidden_body()
            && parser
                .wikidot_iftags_body_end()
                .is_some_and(|designated| parser.at_designated_iftags_end(designated))
        {
            return Err(parser.make_err(ParseErrorKind::BlockExpectedEnd));
        }

        if parser.settings().layout.legacy()
            && !parser.discarding_hidden_body()
            && parser
                .wikidot_iftags_body_end()
                .is_some_and(|designated| parser.at_designated_iftags_end(designated))
        {
            if parser.current().token == Token::LineBreak {
                parser.step()?;
            }
            if parser.get_end_block().is_err() {
                parser.step()?;
            }
            continue;
        }

        let token = parser.current().token;
        if parser.settings().layout.legacy()
            && token == Token::LeftBlock
            && let Some(matched) = match_wikidot_iftags_in_comment(parser)
        {
            if matched.include_body {
                while parser.current().span_start() < matched.head_end
                    && parser.current().token != Token::InputEnd
                {
                    parser.step()?;
                }
                pending_iftags_swallows.push(matched.closer_start);
            } else {
                while parser.current().span_start() < matched.closer_end
                    && parser.current().token != Token::InputEnd
                {
                    parser.step()?;
                }
            }
            continue;
        }
        if let Some(slot) = parser.current_generated().cloned() {
            generated.push(slot);
        }

        trace!("Received token '{}' inside comment", token.name());

        match token {
            _ if let Some(token_count) = comment_closer_token_count(parser) => {
                trace!("Reached Wikidot comment closer, returning");
                parser.step_n(token_count)?;
                let close_end = parser.current().span_start();
                if close_end >= "--]".len()
                    && parser.comment_literal_region_contains(close_end - "--]".len())
                {
                    continue;
                }
                if opener_at_line_start && parser.settings().layout.legacy() {
                    swallow_comment_followed_block_head(parser, close_end);
                }
                // A colon after a line-start comment keeps the line-start
                // classification the deleted comment hid, except at the
                // very start of the input, where no preceding break was
                // deleted and the reference keeps the line literal.
                if opener_at_line_start
                    && (parser.current().token != Token::Colon || opener_start > 0)
                    && matches!(
                        parser.current().token,
                        Token::BulletItem
                            | Token::NumberedItem
                            | Token::Heading
                            | Token::LeftComment
                            | Token::Colon
                    )
                {
                    parser.mark_virtual_start_of_line();
                }
                if opener_at_line_start
                    && parser.settings().layout.legacy()
                    && parser.current().token == Token::Whitespace
                {
                    parser.mark_virtual_start_of_line();
                }
                for closer_start in pending_iftags_swallows {
                    if closer_start >= close_end {
                        parser.push_pending_iftags_end_swallow(closer_start);
                    }
                }
                if generated.is_empty()
                    && parser.settings().layout.legacy()
                    && indented_comment_only_lead
                    && indented_comment_followed_by_table_or_deflist(parser)
                {
                    if parser.current().token == Token::Whitespace {
                        parser.step()?;
                    }
                    debug_assert_eq!(parser.current().token, Token::LineBreak);
                    parser.step()?;
                    return ok!(false; Element::LineBreak);
                }
                return if generated.is_empty() && parser.settings().layout.legacy() {
                    ok!(Elements::None)
                } else {
                    success_elements(Element::Delayed(DelayedElement::suppressed(
                        &generated,
                    )))
                };
            }

            Token::InputEnd => {
                trace!("Reached end of input, aborting");
                return Err(parser.make_err(ParseErrorKind::EndOfInput));
            }

            _ => {
                trace!("Token inside comment received. Discarding.");
                parser.step()?;
            }
        }
    }
}

/// Live Wikidot swallows an alignment or tabview head that directly abuts
/// a line-start comment: the head yields no output and no block forms, so
/// the following lines parse as ordinary paragraph text and any closer
/// stays literal. Saved live pin:
/// ftml-batch-verify-20261208-145131-34b23a92 (revision 1548882406).
fn swallow_comment_followed_block_head(parser: &mut Parser<'_, '_>, close_end: usize) {
    if parser.current().token != Token::LeftBlock
        || parser.current().span_start() != close_end
    {
        return;
    }
    let source = parser.full_text().inner();
    let Some(head_relative_end) = source[close_end..].find("]]") else {
        return;
    };
    let head_end = close_end + head_relative_end + "]]".len();
    let head = &source[close_end..head_end];
    if !matches!(head, "[[=]]" | "[[<]]" | "[[>]]")
        && !head.eq_ignore_ascii_case("[[tabview]]")
    {
        return;
    }
    if !matches!(
        source.as_bytes().get(head_end).copied(),
        Some(b'\n' | b'\r')
    ) {
        return;
    }
    while parser.current().span_start() < head_end
        && parser.current().token != Token::InputEnd
        && parser.step().is_ok()
    {}
}

pub(crate) fn comment_closer_token_count(parser: &Parser<'_, '_>) -> Option<usize> {
    comment_closer_token_count_at(TokenWindow::at(parser), 0)
}

struct WikidotIftagsInComment {
    head_end: usize,
    closer_start: usize,
    closer_end: usize,
    include_body: bool,
}

fn match_wikidot_iftags_in_comment<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<WikidotIftagsInComment>
where
    'r: 't,
{
    if parser.wikidot_iftags_resolved() {
        return None;
    }
    let mut probe = parser.clone();
    if probe.current().token != Token::LeftBlock {
        return None;
    }
    probe.step().ok()?;
    if probe.current().token == Token::Whitespace {
        probe.step().ok()?;
    }
    let name_token = probe.current();
    if name_token.token != Token::Identifier
        || !probe.token_slice(name_token).eq_ignore_ascii_case("iftags")
    {
        return None;
    }
    let spec_start = name_token.span_end();
    probe.step().ok()?;

    let spec_end = loop {
        match probe.current().token {
            Token::RightBlock | Token::RightLink => break probe.current().span_start(),
            Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
            | Token::LeftBlock
            | Token::LeftBlockEnd => return None,
            _ => {
                probe.step().ok()?;
            }
        }
    };

    let spec = &parser.full_text().inner()[spec_start..spec_end];
    if spec.trim_start().starts_with('*') || spec.contains("[!--") || spec.contains("[[")
    {
        return None;
    }
    let trimmed = spec.trim();
    let conditions = if trimmed.is_empty() {
        Vec::new()
    } else {
        crate::parsing::ElementCondition::parse_with_commas(trimmed)
    };
    let include_body =
        crate::parsing::rule::impls::block::blocks::iftags_conditions_match(
            &conditions,
            &parser.page_info().tags,
        );

    probe.step().ok()?;
    let head_end = probe.current().span_start();
    let closer_start = probe.wikidot_iftags_pairing_end().0?;
    while probe.current().span_start() < closer_start
        && probe.current().token != Token::InputEnd
    {
        probe.step().ok()?;
    }
    if probe.current().span_start() != closer_start
        || probe.current().token != Token::LeftBlockEnd
    {
        unreachable!("iftags closer matched by pairing scan");
    }
    probe.step().ok()?;
    let closer_end = loop {
        match probe.current().token {
            Token::RightBlock | Token::RightLink => {
                let token_end = probe.current().span_end();
                break match probe.step() {
                    Ok(_) => probe.current().span_start(),
                    Err(_) => token_end,
                };
            }
            Token::InputEnd => unreachable!("iftags closer terminated by pairing scan"),
            _ => {
                probe.step().ok()?;
            }
        }
    };

    Some(WikidotIftagsInComment {
        head_end,
        closer_start,
        closer_end,
        include_body,
    })
}

fn indented_comment_followed_by_table_or_deflist(parser: &Parser<'_, '_>) -> bool {
    let mut probe = parser.clone();
    if probe.current().token == Token::Whitespace && probe.step().is_err() {
        return false;
    }
    if probe.current().token != Token::LineBreak {
        return false;
    }
    if probe.step().is_err() {
        return false;
    }
    let source = probe.full_text().inner();
    let next_start = probe.current().span_start();
    let rest = &source[next_start..];
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let next_line = &rest[..line_end];
    if next_line.starts_with("||") {
        return true;
    }
    if let Some(after_colon) = next_line.strip_prefix(": ") {
        return after_colon.contains(" : ");
    }
    false
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn unterminated_comment_candidate_is_tokenized_as_ordinary_syntax() {
        let tokenization = crate::tokenize("[!-- unfinished");

        assert!(
            tokenization
                .tokens()
                .iter()
                .all(|token| token.token != Token::LeftComment),
        );
        assert!(
            tokenization
                .tokens()
                .iter()
                .any(|token| token.token == Token::DoubleDash),
        );
    }

    #[test]
    fn wikidot_unterminated_comment_opener_falls_back_with_typographic_dash() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = "[!-- unfinished".to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(html, "<p>[!&#8212; unfinished</p>");
    }

    #[test]
    fn wikidot_unmatched_comment_closer_falls_back_with_typographic_dash() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = "raw-comment --]".to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(html, "<p>raw-comment &#8212;]</p>");
    }

    #[test]
    fn wikidot_unmatched_extended_comment_closers_remain_ordinary_dashes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            ("raw ---]", "<p>raw &#8212;-]</p>"),
            ("raw ----]", "<p>raw &#8212;&#8212;]</p>"),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_comment_closer_accepts_extra_leading_hyphens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            "[!-- hidden ---]\nvisible",
            "[!----\nhidden module-shaped text\n---]\nvisible",
            "[!-- hidden ----]\nvisible",
            "[!-- hidden -----]\nvisible",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(errors.is_empty(), "{source:?}: {errors:?}");
            assert_eq!(html, "<p>visible</p>", "{source:?}");
        }
    }

    #[test]
    fn wikidot_comment_and_iftags_regression_cases() {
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
            render("[[iftags +a]]\n[!--\n[[/iftags]]\nhidden\n--]\nafter"),
            "<p>hidden<br />\n&#8212;]<br />\nafter</p>",
        );
        assert_eq!(
            render("[!--\n[[iftags +a]]\n--]\nvisible\n[[/iftags]]"),
            "<p>[!&#8212;</p>",
        );
        assert_eq!(
            render("[[iftags -missing]]\n[!--\n[[/iftags]]\nbody\n--]\nafter"),
            "<p>after</p>",
        );
        assert_eq!(
            render("[[iftags +a]]\n[!--\nhidden\n[[/iftags]]\n--]\nvisible"),
            "<p>&#8212;]<br />\nvisible</p>",
        );
        assert_eq!(
            render("[!--\n[[iftags -missing]]\n--]\nvisible\n[[/iftags]]"),
            "<p>visible</p>",
        );
        assert_eq!(
            render("[!--\n[[iftags -missing]]\n--]\nvisible\n[[/iftags]]\nafter"),
            "<p>visible</p><p>after</p>",
        );
        assert_eq!(
            render(
                "[[iftags -missing]]\n[!-- a --]\n[[/iftags]]\n[!-- b --]\n[[iftags +a]]\n[!-- c\n[[/iftags]]\n--]\ndone",
            ),
            "<p>&#8212;]<br />\ndone</p>",
        );
        assert_eq!(
            render("[[iftags -missing]]\n[!--\n[[/iftags]]\n--]\nvisible"),
            "<p>visible</p>",
        );
    }

    #[test]
    fn wikidot_tabview_and_heading_collapsible_regression_cases() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let tabview_div = render(
            "[[div class=\"a\"]]\n[[tabview]]\n[[tab t1]]\nhello\n[[/div]]\n[[/tab]]\n[[/tabview]]\noutside",
        );
        assert!(tabview_div.starts_with("<div class=\"a\"><div id=\"wiki-tabview-"));
        assert!(tabview_div.ends_with("</div></div></div></div><br />\noutside"));

        let h2_close = render("++ [[collapsible]]alpha\n++ [[/collapsible]]\nafter");
        assert!(
            h2_close.ends_with("<h2 id=\"toc1\"></h2><p>after</p>"),
            "{h2_close}"
        );

        let cross_size_inside =
            render("+ [[size 120%]][[collapsible]]x\ny[[/collapsible]][[/size]]");
        assert!(
            !cross_size_inside.contains("font-size:120%")
                && cross_size_inside.ends_with("<p><span>x</span></p><p>y</p>"),
            "{cross_size_inside}",
        );

        let cross_size_outside =
            render("[[size 120%]]+ [[collapsible]]x\ny[[/collapsible]][[/size]]");
        assert!(
            cross_size_outside.contains(
                "<span style=\"font-size:120%;\"><a class=\"collapsible-block-link\""
            ),
            "{cross_size_outside}",
        );

        let inline_tags =
            render("+ [[collapsible]]**bold** [[span]]s[[/span]]\nz\n[[/collapsible]]");
        assert!(
            inline_tags
                .contains("<h1 id=\"toc0\"><strong>bold</strong> <span>s</span></h1>")
                && inline_tags.ends_with("<p>z</p>"),
            "{inline_tags}",
        );
    }

    #[test]
    fn line_start_comment_swallows_alignment_and_tabview_heads() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // Saved live pin: sandbox-for-codex page ftml-batch-verify-20261208-145131-34b23a92, revision 1548882406. Live swallows the head directly abutting a line-start comment; the body is plain paragraph text and the closer stays literal.
        assert_eq!(
            render("[!-- c --][[=]]\nhi\n[[/=]]"),
            "<p>hi<br />\n[[/=]]</p>"
        );
        assert_eq!(
            render("[!-- c --][[<]]\nhi\n[[/<]]"),
            "<p>hi<br />\n[[/&lt;]]</p>"
        );
        assert_eq!(
            render("[!-- c --][[>]]\nhi\n[[/>]]"),
            "<p>hi<br />\n[[/&gt;]]</p>"
        );
        assert_eq!(
            render("[!-- c --][[tabview]]\n[[tab T1]]\nhi\n[[/tab]]\n[[/tabview]]"),
            "<p>[[tab T1]]<br />\nhi<br />\n[[/tab]]<br />\n[[/tabview]]</p>",
        );

        // The swallow is narrow: other blocks after a line-start comment still form, and a bare alignment head still forms.
        assert_eq!(
            render("[!-- c --][[div]]\nhi\n[[/div]]"),
            "<div><p>hi</p></div>"
        );
        assert_eq!(
            render("[!-- c --][[note]]\nhi\n[[/note]]"),
            "<div class=\"wiki-note\"><p>hi</p></div>",
        );
        assert_eq!(
            render("[[=]]\nhi\n[[/=]]"),
            "<div style=\"text-align: center;\"><p>hi</p></div>",
        );
    }

    #[test]
    fn wikidot_indented_comment_separates_tables_and_deflists_with_bare_break() {
        let render = |input: &str| {
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, crate::layout::Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        assert_eq!(
            render("|| a || b ||\n  [!-- c --]\n|| c || d ||"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render(": t1 : d1\n  [!-- c --]\n: t2 : d2"),
            "<dl>\n<dt>t1</dt>\n<dd>d1</dd>\n</dl>\n<br />\n<dl>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n",
        );
        assert_eq!(
            render("line1\n  [!-- c --]\nline2"),
            "<p>line1<br />\n<br />\nline2</p>",
        );
        assert_eq!(render("  [!-- c --]\nhello"), "<p><br />\nhello</p>",);
        assert_eq!(
            render("|| a || b ||\n[!-- c --]\n|| c || d ||"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>",
        );
    }
}

#[cfg(test)]
mod targeted_comment_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn targeted_comment_helper_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "[[div]]",
            "[[ iftags -x]]body[[/iftags]]",
            "[[iftags -x]]body[[/iftags]]",
            "[[iftags +x]]body[[/iftags]]",
            "[[iftags *x]]body[[/iftags]]",
            "[[iftags x[!--y--]]]body[[/iftags]]",
            "[[iftags x[[y]]]]body[[/iftags]]",
            "[[iftags -x]]body",
            "[[iftags -x]]body[[/iftags]] tail",
            "[[iftags -x]]body\n[[/iftags]]",
            "[[iftags -x]]body[[/div]]",
            "[[iftags -x]]body[[/iftags",
            "[!-- c --]\n|| a ||\n",
            "  [!-- c --]\n: a : b\n",
            " [!-- c --]\n|| a ||",
            "x [!-- c --]",
            " ",
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let _ = match_wikidot_iftags_in_comment(&parser);
                let _ = comment_closer_token_count(&parser);
                let _ = indented_comment_followed_by_table_or_deflist(&parser);
                if parser.current().token == Token::LeftComment {
                    let mut probe = parser.clone();
                    let _ = RULE_COMMENT.try_consume(&mut probe);
                }
                let mut probe = parser.clone();
                swallow_comment_followed_block_head(
                    &mut probe,
                    parser.current().span_end(),
                );
                if parser.current().token == Token::InputEnd {
                    break;
                }
                parser.step().expect("advance");
            }
        }
        let tokenization = crate::tokenize("[[iftags -x]]body[[/iftags]][!--c--]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().unwrap();
        }
        let inner = parser.clone();
        let matched = match_wikidot_iftags_in_comment(&inner);
        assert!(matched.is_some());
        while parser.current().token != Token::LeftComment
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        assert_eq!(parser.current().token, Token::LeftComment);
        let _ = RULE_COMMENT.try_consume(&mut parser);
        let tokenization = crate::tokenize("[!-- [[iftags -x]]body[[/iftags]] --]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("comment token");
        assert_eq!(parser.current().token, Token::LeftComment);
        let _ = RULE_COMMENT.try_consume(&mut parser);
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_comment_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn parser_at_comment<'r, 't>(
        tokenization: &'r crate::Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new(tokenization, page_info, settings);
        while parser.current().token != Token::LeftComment {
            assert_ne!(parser.current().token, Token::InputEnd);
            parser.step().expect("left comment token");
        }
        parser
    }

    #[test]
    fn comment_hidden_body_boundary_and_designated_iftags_end() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("[!--\n\u{5b}\u{5b}/div]]\n--]");
        let mut parser = parser_at_comment(&tokenization, &page_info, &settings);
        parser.set_discarding_hidden_body(true);
        parser.push_hidden_body_boundary(&["div"], true);
        let err = RULE_COMMENT.try_consume(&mut parser).expect_err("boundary");
        assert_eq!(err.kind(), ParseErrorKind::BlockExpectedEnd);
        parser.pop_hidden_body_boundary();
        parser.set_discarding_hidden_body(false);

        let tokenization = crate::tokenize("[!--\n\u{5b}\u{5b}/iftags]]\n--]");
        let mut parser = parser_at_comment(&tokenization, &page_info, &settings);
        let designated = tokenization
            .tokens()
            .iter()
            .find(|token| token.token == Token::LeftBlockEnd)
            .expect("left block end")
            .span_start();
        parser.set_wikidot_iftags_body_end(Some(designated));
        let result = RULE_COMMENT.try_consume(&mut parser);
        assert!(result.is_ok(), "{result:?}");
        parser.set_wikidot_iftags_body_end(None);

        let tokenization =
            crate::tokenize("[!-- \u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]] --]");
        let mut parser = parser_at_comment(&tokenization, &page_info, &settings);
        let result = RULE_COMMENT.try_consume(&mut parser).expect("comment");
        assert!(matches!(result.item, Elements::None));
    }

    #[test]
    fn comment_swallows_iftags_closer_and_indented_table_separator() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[!-- \u{5b}\u{5b}iftags -x]] --] \u{5b}\u{5b}/iftags]]");
        let mut parser = parser_at_comment(&tokenization, &page_info, &settings);
        let mut inner = parser.clone();
        while inner.current().token != Token::LeftBlock {
            assert_ne!(inner.current().token, Token::InputEnd);
            inner.step().expect("advance inside comment");
        }
        let matched = match_wikidot_iftags_in_comment(&inner);
        assert!(matched.is_some());
        let result = RULE_COMMENT.try_consume(&mut parser);
        assert!(result.is_ok(), "{result:?}");
        let closer = tokenization
            .tokens()
            .iter()
            .find(|token| token.token == Token::LeftBlockEnd)
            .expect("closer")
            .span_start();
        assert!(parser.has_pending_iftags_end_swallow(closer));

        let mut source = "  [!-- c --] \n|| a ||".to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(errors.is_empty(), "{errors:?}");
        assert!(html.contains("<table"), "{html}");
    }
}

#[cfg(test)]
mod targeted_comment_batch4_more_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(token, slice, span.start..end)
    }

    #[test]
    fn comment_batch4_designated_end_and_indented_table_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            "[!--\n\u{5b}\u{5b}/iftags\n--]",
            "[!-- \u{5b}\u{5b}iftags -x]]body\u{5b}\u{5b}/iftags --]",
            "[!-- \u{5b}\u{5b}iftags -x]]body\u{5b}\u{5b}/iftags] --]",
            "[!-- \u{5b}\u{5b}iftags -x]]body\u{5b}\u{5b}/iftags]] --]",
            "[!-- plain --]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftComment {
                assert_ne!(parser.current().token, Token::InputEnd);
                parser.step().expect("left comment");
            }
            if let Some(closer) = tokenization
                .tokens()
                .iter()
                .find(|token| token.token == Token::LeftBlockEnd)
            {
                parser.set_wikidot_iftags_body_end(Some(closer.span_start()));
                let _ = RULE_COMMENT.try_consume(&mut parser);
                parser.set_wikidot_iftags_body_end(None);
            }
        }

        for source in ["  [!-- c --] \n|| a ||", "  [!-- c --] \n: a : b"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftComment {
                assert_ne!(parser.current().token, Token::InputEnd);
                parser.step().expect("left comment");
            }
            let result = RULE_COMMENT.try_consume(&mut parser).expect("comment");
            assert!(matches!(result.item, Elements::Single(Element::LineBreak)));
        }
    }

    #[test]
    fn comment_batch4_indented_helper_synthetic_terminal_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let base = crate::tokenize(" ");
        let custom = base.with_tokens(vec![tok(Token::Whitespace, " ", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!indented_comment_followed_by_table_or_deflist(&parser));

        let base = crate::tokenize("\n");
        let custom = base.with_tokens(vec![tok(Token::LineBreak, "\n", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!indented_comment_followed_by_table_or_deflist(&parser));

        let source = "\u{5b}\u{5b}iftags -x]]body\u{5b}\u{5b}/iftags]]";
        let base = crate::tokenize(source);
        let close_block = base
            .tokens()
            .iter()
            .position(|token| token.token == Token::LeftBlockEnd)
            .expect("closer left block end");
        let head_start = base
            .tokens()
            .iter()
            .position(|token| token.token == Token::LeftBlock)
            .expect("head left block");
        let head_end = base
            .tokens()
            .iter()
            .position(|token| token.token == Token::RightBlock)
            .expect("head right block");
        let closer_right = base.tokens()[close_block..]
            .iter()
            .position(|token| matches!(token.token, Token::RightBlock | Token::RightLink))
            .map(|offset| close_block + offset)
            .expect("closer right block");
        for tokens in [
            base.tokens()[head_start..=head_end].to_vec(),
            base.tokens()[head_start..=closer_right].to_vec(),
            {
                let mut truncated = base.tokens()[head_start..close_block].to_vec();
                truncated.push(tok(Token::InputEnd, "", source.len()..source.len()));
                truncated
            },
            {
                let mut wrong_closer = base.tokens()[head_start..=closer_right].to_vec();
                let rel = close_block - head_start;
                let span = wrong_closer[rel].span();
                wrong_closer[rel] = tok(Token::Other, "x", span);
                wrong_closer
            },
            {
                let mut unclosed_closer =
                    base.tokens()[head_start..closer_right].to_vec();
                unclosed_closer.push(tok(
                    Token::InputEnd,
                    "",
                    source.len()..source.len(),
                ));
                unclosed_closer
            },
        ] {
            let custom = base.with_tokens(tokens);
            let parser = Parser::new(&custom, &page_info, &settings);
            let _ = match_wikidot_iftags_in_comment(&parser);
        }
    }

    #[test]
    fn comment_batch5_swallow_head_without_newline() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[!--c--]\u{5b}\u{5b}=]]x";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            assert_ne!(parser.current().token, Token::InputEnd);
            parser.step().expect("left block");
        }
        let close_end = parser.current().span_start();
        swallow_comment_followed_block_head(&mut parser, close_end);
        assert_eq!(parser.current().token, Token::LeftBlock);
    }
}
