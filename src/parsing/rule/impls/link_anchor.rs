/*
 * parsing/rule/impls/link_anchor.rs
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

use super::RULE_COMMENT;
use super::link_single::{
    collapse_wikidot_described_label_whitespace, single_link_raw_forbids_link,
};
use super::prelude::*;
use crate::id_prefix::isolate_ids;
use crate::parsing::ParseSuccess;
use crate::parsing::collect::{
    collect_text_resolved_fused, consume_iftags_segment, consume_iftags_segment_fused,
};
use crate::parsing::{discard_wikidot_controls, trim_cow, trim_wikidot_ascii_cow};
use crate::tree::{AnchorTarget, LinkLabel, LinkLocation, LinkType};
use std::borrow::Cow;
use wikidot_normalize::normalize;

#[derive(Debug)]
struct WikidotAnchorLabel<'t> {
    text: Cow<'t, str>,
    delayed: Vec<Element<'t>>,
    residual_brackets: usize,
}

pub const RULE_LINK_ANCHOR: Rule = Rule {
    name: "link-anchor",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    assert_step(parser, Token::LeftBracketAnchor)?;
    try_consume_anchor(parser, None)
}

pub(super) fn try_consume_wikidot_star_anchor<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    if parser.current().token != Token::NumberedItem
        || parser.token_slice(parser.current()) != "#"
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    parser.step()?;
    try_consume_anchor(parser, Some(AnchorTarget::NewTab))
}

pub(super) fn try_consume_wikidot_bracket_anchor<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    if parser.current().token != Token::NumberedItem
        || parser.token_slice(parser.current()) != "#"
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    parser.step()?;
    try_consume_anchor(parser, None)
}

fn try_consume_anchor<'r, 't>(
    parser: &mut Parser<'r, 't>,
    target: Option<AnchorTarget>,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let before_name = &parser.full_text().inner()[..parser.current().span_start()];
    let follows_text = before_name
        .rsplit_once('[')
        .is_some_and(|(before, _)| before.ends_with(|ch: char| !ch.is_whitespace()));

    if parser.settings().layout.legacy() && single_link_raw_forbids_link(parser)? {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let url_close = [ParseCondition::current(Token::Whitespace)];
    let url_invalid = [
        ParseCondition::current(Token::RightBracket),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let mut separator_width = 0usize;
    let url = if parser.settings().layout.legacy() {
        let (name, width) = collect_wikidot_anchor_name(parser)?;
        separator_width = width;
        name
    } else {
        collect_text_resolved_fused(
            parser,
            RULE_LINK_ANCHOR,
            &url_close,
            &url_invalid,
            None,
            false,
        )?
        .0
    };

    if parser.settings().layout.legacy()
        && !url.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'%')
        })
    {
        return Err(parser.make_err(ParseErrorKind::InvalidUrl));
    }

    let url = if url.is_empty() {
        Cow::Borrowed("javascript:;")
    } else {
        let mut url = str!(url);
        if !parser.settings().layout.legacy() {
            normalize(&mut url);
            if parser.settings().isolate_user_ids {
                url = isolate_ids(&url);
            }
        }
        url.insert(0, '#');

        Cow::Owned(url)
    };

    let label_close = [ParseCondition::current(Token::RightBracket)];
    let label_invalid = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let WikidotAnchorLabel {
        text: label,
        delayed,
        residual_brackets,
    } = if parser.settings().layout.legacy() {
        collect_wikidot_anchor_label(parser)?
    } else {
        WikidotAnchorLabel {
            text: collect_anchor_text(parser, &label_close, &label_invalid)?,
            delayed: Vec::new(),
            residual_brackets: 0,
        }
    };

    if parser.settings().layout.legacy() && label.contains("[[$") {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let trailing_space = parser.settings().layout.legacy()
        && label.trim_end_matches([' ', '\t']).len() != label.len()
        && !label.trim().is_empty();
    let label = if parser.settings().layout.legacy() {
        collapse_wikidot_described_label_whitespace(trim_wikidot_ascii_cow(
            discard_wikidot_controls(label),
        ))
    } else {
        trim_cow(label)
    };
    if parser.settings().layout.legacy() && label.is_empty() && separator_width <= 1 {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let element = Element::Link {
        ltype: LinkType::Anchor,
        link: LinkLocation::Url(url),
        label: LinkLabel::Text(label),
        target,
    };
    let mut output = Vec::with_capacity(4 + delayed.len());
    if separator_width > 1 && follows_text {
        output.push(text!(" "));
    }
    output.push(element);
    if trailing_space {
        output.push(text!(" "));
    }
    if residual_brackets > 0 {
        output.push(Element::Text(Cow::Owned("]".repeat(residual_brackets))));
    }
    output.extend(delayed);
    let elements: Elements = output.into();
    let paragraph_safe = elements.paragraph_safe();
    Ok(ParseSuccess::new(elements, Vec::new(), paragraph_safe))
}

fn collect_wikidot_anchor_name<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<(Cow<'t, str>, usize), ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let mut copied_until = start;
    let mut without_segments = None::<String>;

    macro_rules! finish {
        ($end:expr) => {
            match without_segments {
                Some(mut output) => {
                    output.push_str(&source[copied_until..$end]);
                    Cow::Owned(output)
                }
                None => Cow::Borrowed(&source[start..$end]),
            }
        };
    }

    loop {
        match parser.current().token {
            Token::Whitespace => {
                let end = parser.current().span_start();
                let separator_width = parser
                    .token_slice(parser.current())
                    .replace('\t', "    ")
                    .len();
                parser.step()?;
                return Ok((finish!(end), separator_width));
            }
            Token::RightBracket | Token::LineBreak | Token::ParagraphBreak => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::GeneratedPageLink | Token::GeneratedTagLinks => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::InputEnd => return Err(parser.make_err(ParseErrorKind::EndOfInput)),
            Token::LeftBlock => match consume_iftags_segment(parser)? {
                Some(segment) => {
                    let output = without_segments.get_or_insert_with(String::new);
                    output.push_str(&source[copied_until..segment.range.start]);
                    if segment.include_body {
                        output.push_str(&source[segment.body.clone()]);
                    }
                    copied_until = segment.range.end;
                }
                None => {
                    parser.step()?;
                }
            },
            _ => {
                parser.step()?;
            }
        }
    }
}

fn collect_wikidot_anchor_label<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<WikidotAnchorLabel<'t>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let start = parser.current().span_start();

    if parser.anchor_label_reaches_input_end(start) {
        parser.jump_to_input_end();
        return Err(parser.make_err(ParseErrorKind::EndOfInput));
    }
    if super::link_single::wikidot_label_has_complete_owner(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let mut copied_until = start;
    let mut without_comments = None::<String>;
    let mut delayed = Vec::<Element<'t>>::new();

    loop {
        match parser.current().token {
            Token::RightBracket | Token::RightBlock | Token::RightLink => {
                let end = parser.current().span_start();
                let residual_brackets = parser.token_slice(parser.current()).len() - 1;
                if let Some(output) = without_comments.as_mut() {
                    output.push_str(&source[copied_until..end]);
                }
                parser.step()?;
                return Ok(WikidotAnchorLabel {
                    text: match without_comments {
                        Some(output) => Cow::Owned(output),
                        None => Cow::Borrowed(&source[start..end]),
                    },
                    delayed,
                    residual_brackets,
                });
            }
            Token::LeftComment => {
                let comment_start = parser.current().span_start();
                let output = without_comments
                    .get_or_insert_with(|| String::with_capacity(comment_start - start));
                output.push_str(&source[copied_until..comment_start]);

                let mut comment_parser = parser.clone_with_rule(RULE_COMMENT);
                let comment = RULE_COMMENT.try_consume(&mut comment_parser)?;
                delayed.extend(comment.item);
                parser.update(&comment_parser);
                copied_until = parser.current().span_start();
            }
            Token::LeftBlock => match consume_iftags_segment_fused(parser)? {
                Some(segment) => {
                    {
                        let output = without_comments.get_or_insert_with(|| {
                            String::with_capacity(segment.range.start - start)
                        });
                        output.push_str(&source[copied_until..segment.range.start]);
                        if segment.include_body {
                            output.push_str(&source[segment.body.clone()]);
                        }
                    }
                    copied_until = segment.range.end;

                    if segment.fused_closer {
                        return Ok(WikidotAnchorLabel {
                            text: Cow::Owned(without_comments.take().unwrap()),
                            delayed,
                            residual_brackets: 0,
                        });
                    }
                }
                None => {
                    parser.step()?;
                }
            },
            Token::LineBreak | Token::ParagraphBreak => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::GeneratedPageLink | Token::GeneratedTagLinks => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            Token::InputEnd => return Err(parser.make_err(ParseErrorKind::EndOfInput)),
            _ => {
                parser.step()?;
            }
        }
    }
}

fn collect_anchor_text<'r, 't>(
    parser: &mut Parser<'r, 't>,
    close: &[ParseCondition],
    invalid: &[ParseCondition],
) -> Result<Cow<'t, str>, ParseError>
where
    'r: 't,
{
    Ok(collect_text_resolved_fused(
        parser,
        RULE_LINK_ANCHOR,
        close,
        invalid,
        None,
        false,
    )?
    .0)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_anchor_links_keep_the_live_fragment_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[#Patrick Jump]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, r##"<p><a href="#Patrick">Jump</a></p>"##);
    }

    #[test]
    fn wikidot_anchor_links_accept_the_live_name_characters() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{errors:#?}");
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[#my-anchor Label]"),
            "<p><a href=\"#my-anchor\">Label</a></p>",
        );
        assert_eq!(
            render("[#my_anchor Label]"),
            "<p><a href=\"#my_anchor\">Label</a></p>",
        );
        assert_eq!(render("[#a%b Label]"), "<p><a href=\"#a%b\">Label</a></p>",);
        assert_eq!(
            render("[#my-anchor Label text]"),
            "<p><a href=\"#my-anchor\">Label text</a></p>",
        );
    }

    #[test]
    fn unclosed_anchor_labels_keep_the_end_of_input_failure() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[# x ".repeat(8);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(html.contains("[# x "), "{html}");
        let anchor_errors: Vec<_> = errors
            .iter()
            .filter(|error| {
                error.kind() == crate::parsing::ParseErrorKind::EndOfInput
                    && error.rule() == "link-anchor"
            })
            .collect();
        assert_eq!(anchor_errors.len(), 8, "{errors:#?}");
        for error in anchor_errors {
            assert_eq!(error.span(), source.len()..source.len(), "{error:#?}");
        }
    }

    #[test]
    fn wikidot_anchor_links_reject_names_outside_the_live_characters() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(render("[#my.anchor Label]"), "<p>[#my.anchor Label]</p>");
        assert_eq!(render("[#a:b Label]"), "<p>[#a:b Label]</p>");
        assert_eq!(render("[#a+b Label]"), "<p>[#a+b Label]</p>");
        assert_eq!(render("[#my-anchor]"), "<p>[#my-anchor]</p>");
    }

    #[test]
    fn wikidot_anchor_links_yield_on_earlier_rule_owners_and_math_openers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[#anchor pre [[$x post]"),
            "<p>[#anchor pre [[$x post]</p>",
        );
        assert_eq!(
            render("[*#anchor pre [[$x post]"),
            "<p>[*#anchor pre [[$x post]</p>",
        );
        assert_eq!(
            render("[#anchor pre [[date 0]] post]"),
            "<p>[#anchor pre <span class=\"odate time_0\">01 Jan 1970 00:00</span> post]</p>",
        );
        assert_eq!(
            render("[#anchor pre [[span]]x[[/span]] post]"),
            "<p>[#anchor pre <span>x</span> post]</p>",
        );
    }

    #[test]
    fn wikidot_anchor_link_labels_collapse_ascii_whitespace_runs() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut source = source.to_owned();
            crate::preprocess(&mut source);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let cases = [
            (
                "nexus-double-space",
                "[#atlantic-city Nx-36 |  USA]",
                r##"<p><a href="#atlantic-city">Nx-36 | USA</a></p>"##,
            ),
            (
                "triple-space",
                "[#x a   b]",
                r##"<p><a href="#x">a b</a></p>"##,
            ),
            (
                "tab-separator",
                "[#x a	b]",
                r##"<p><a href="#x">a b</a></p>"##,
            ),
            (
                "new-tab-anchor-double-space",
                "[*#x a  b]",
                r##"<p><a href="#x" target="_blank">a b</a></p>"##,
            ),
        ];

        for (case_id, input, expected) in cases {
            assert_eq!(render(input), expected, "case {case_id}");
        }
    }
}

#[cfg(test)]
mod targeted_tests {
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
    fn anchor_bracket_and_star_helpers_reject_non_anchor_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![token(Token::Identifier, "x", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(try_consume_wikidot_bracket_anchor(&mut parser).is_err());
        assert!(try_consume_wikidot_star_anchor(&mut parser).is_err());
    }

    #[test]
    fn anchor_label_math_source_is_rejected_after_collection() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x [[$label]";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Identifier, &source[0..1], 0..1),
            token(Token::Whitespace, &source[1..2], 1..2),
            token(Token::Identifier, &source[2..10], 2..10),
            token(Token::RightBracket, &source[10..11], 10..11),
            token(Token::InputEnd, "", 11..11),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_anchor(&mut parser, None);
        assert!(matches!(
            result,
            Err(error) if error.kind() == ParseErrorKind::RuleFailed
        ));
    }

    #[test]
    fn anchor_iftags_segments_cover_name_and_label_paths() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (tags, source) in [
            (Vec::new(), "[#pre[[iftags +x]]body[[/iftags]]post Label]"),
            (
                vec![cow!("x")],
                "[#pre[[iftags +x]]body[[/iftags]]post Label]",
            ),
            (Vec::new(), "[#anchor Label [[iftags +x]]body[[/iftags]]]"),
            (
                vec![cow!("x")],
                "[#anchor Label [[iftags +x]]body[[/iftags]]]",
            ),
        ] {
            let mut page_info = PageInfo::dummy();
            page_info.tags = tags;
            let tokenization = crate::tokenize(source);
            let outcome = crate::parse(&tokenization, &page_info, &settings);
            let (_tree, errors) = outcome.into();
            assert!(errors.is_empty(), "{source}: {errors:?}");
        }
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn anchor_name_and_label_consume_iftags_segments_directly() {
        let mut page_info = PageInfo::dummy();
        page_info.tags = vec![cow!("x")];
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "pre[[iftags +x]]body[[/iftags]]post Label",
            "[[iftags +x]]body[[/iftags]] Label",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let result = collect_wikidot_anchor_name(&mut parser);
            assert!(result.is_ok(), "{source}");
        }
        for (source, expected_body) in [
            ("[[iftags +x]]body[[/iftags]]]", "body"),
            ("pre[[iftags +x]]body[[/iftags]]]", "body"),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let result = collect_wikidot_anchor_label(&mut parser);
            let label = result.expect("label parses");
            assert!(
                label.text.contains(expected_body) || label.text.contains("pre"),
                "{source}: {}",
                label.text
            );
        }
        for source in [
            "\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]]]]",
            "\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]]]",
            "pre\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            let _ = collect_wikidot_anchor_label(&mut parser);
        }
    }

    #[test]
    fn anchor_name_and_label_skip_excluded_iftags_with_plain_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "pre\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]]post Label";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let (name, _) = collect_wikidot_anchor_name(&mut parser).expect("name parses");
        assert_eq!(name, "prepost");

        let source = "\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]] tail]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let label = collect_wikidot_anchor_label(&mut parser).expect("label parses");
        assert_eq!(label.text, " tail");
    }
}
