/*
 * parsing/rule/impls/link_triple.rs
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

use super::link_triple_transliteration::transliterate_character;
use super::prelude::*;
use super::{is_wikidot_only_autolink_url, starts_wikidot_only_scheme_url};
use crate::data::PageRef;
use crate::parsing::collect::{
    collect_comment_elided_keep_forbidding_raw, collect_text_resolved_fused,
    complete_fused_bracket_close, consume_iftags_segment_fused, consume_valid_comment,
    iftags_segment_fused,
};
use crate::parsing::{
    discard_wikidot_controls, is_discarded_control, trim_cow, trim_wikidot_ascii_cow,
};
use crate::tree::{AnchorTarget, LinkLabel, LinkLocation, LinkType};
use crate::url::{is_freelink_url, is_url};
use std::borrow::Cow;

pub const RULE_LINK_TRIPLE: Rule = Rule {
    name: "link-triple",
    position: LineRequirement::Any,
    try_consume_fn: link,
};

pub const RULE_LINK_TRIPLE_NEW_TAB: Rule = Rule {
    name: "link-triple-new-tab",
    position: LineRequirement::Any,
    try_consume_fn: link_new_tab,
};

fn link<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    if parser.settings().layout.legacy()
        && let Some(elements) = super::block::wikidot_extra_bracket_single_link(parser)
    {
        return success_elements(elements);
    }
    let source_start = parser.current().span.start;
    assert_step(parser, Token::LeftLink)?;
    if parser.settings().layout.legacy()
        && super::block::wikidot_extra_bracket_block_opener(parser)
    {
        let mut attempt = parser.clone();
        if let Ok(mut parsed) = super::block::RULE_BLOCK.try_consume(&mut attempt) {
            let mut elements = vec![text!("[")];
            elements.extend(parsed.item);
            parsed.item = Elements::Multiple(elements);
            parser.update(&attempt);
            return Ok(parsed);
        }
    }
    if parser.settings().layout.legacy()
        && parser.current().token == Token::NumberedItem
        && parser.current().slice == "#"
        && !parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::Whitespace)
    {
        let mut anchor = parser.clone();
        if let Ok(mut parsed) =
            super::link_anchor::try_consume_wikidot_bracket_anchor(&mut anchor)
        {
            let mut elements = vec![text!("[[")];
            elements.extend(parsed.item);
            parsed.item = Elements::Multiple(elements);
            parser.update(&anchor);
            return Ok(parsed);
        }
    }
    try_consume_link(parser, RULE_LINK_TRIPLE, None, source_start)
}

fn link_new_tab<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let source_start = parser.current().span.start;
    assert_step(parser, Token::LeftLinkStar)?;
    try_consume_link(
        parser,
        RULE_LINK_TRIPLE_NEW_TAB,
        Some(AnchorTarget::NewTab),
        source_start,
    )
}

fn try_consume_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    target: Option<AnchorTarget>,
    source_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    let legacy_url_close = [
        ParseCondition::current(Token::Pipe),
        ParseCondition::current(Token::RightLink),
        ParseCondition::current(Token::TableColumn),
    ];
    let native_url_close = [
        ParseCondition::current(Token::Pipe),
        ParseCondition::current(Token::RightLink),
    ];
    let url_close = if parser.settings().layout.legacy() {
        &legacy_url_close[..]
    } else {
        &native_url_close[..]
    };
    let native_url_invalid = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let url_invalid = if parser.settings().layout.legacy() {
        &[][..]
    } else {
        &native_url_invalid[..]
    };
    let (url, last, authored, label_source, authored_empty) =
        if parser.settings().layout.legacy() {
            if parser.link_target_reaches_input_end(parser.current().span.start, true) {
                return Err(parser.make_end_of_input_err());
            }
            if link_holds_raw_pair(parser) {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            let (url, last) = collect_comment_elided_keep_forbidding_raw(
                parser,
                url_close,
                url_invalid,
                None,
            )?;
            let prefix = url.prefix_before_first_comment().trim_start();
            let authored = AuthoredUrlFlags {
                is_url: is_url(prefix),
                is_freelink: is_freelink_url(prefix),
            };
            let authored_empty = url.elide_range(url.span()).is_empty();
            let folded = fold_slug_characters(url.into_cow(), authored);
            (
                folded.target,
                last,
                authored,
                Some(folded.label),
                authored_empty,
            )
        } else {
            let (url, last) = collect_text_resolved_fused(
                parser,
                rule,
                url_close,
                url_invalid,
                None,
                false,
            )?;
            let prefix = url.trim_start();
            let authored = AuthoredUrlFlags {
                is_url: is_url(prefix),
                is_freelink: is_freelink_url(prefix),
            };
            let authored_empty = url.is_empty();
            (url, last, authored, None, authored_empty)
        };

    let collected_empty = url.is_empty();
    let leading_space = url.trim_start_matches([' ', '\t']).len() != url.len();
    let trailing_space = url.ends_with([' ', '\t']);
    let url = trim_wikidot_ascii_cow(url);
    let url = if parser.settings().layout.legacy() && trailing_space {
        drop_lone_underscore_name(url)
    } else {
        url
    };
    let label_source = label_source.map(trim_wikidot_ascii_cow);

    if url.is_empty()
        && parser.settings().layout.legacy()
        && last.token == Token::Pipe
        && (target.is_some() || !collected_empty)
    {
        return build_separate(
            parser,
            rule,
            Cow::Borrowed(""),
            false,
            AuthoredUrlFlags {
                is_url: false,
                is_freelink: false,
            },
            SeparateLinkContext {
                target,
                source_start,
                double_pipe_separator: false,
            },
        );
    }
    if url.is_empty() && (!parser.settings().layout.legacy() || authored_empty) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let mut spare_openers = 0usize;
    let (url, label_source) = if parser.settings().layout.legacy() {
        let stripped = url.trim_start_matches('[');
        spare_openers = url.len() - stripped.len();
        if spare_openers > 0 {
            (
                Cow::Owned(stripped.to_owned()),
                label_source
                    .map(|label| Cow::Owned(label.trim_start_matches('[').to_owned())),
            )
        } else {
            (url, label_source)
        }
    } else {
        (url, label_source)
    };

    if parser.settings().layout.legacy()
        && url.bytes().any(|byte| byte == b'[' || byte == b']')
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    // snapshot-108 (ftml-batch-verify-20261207-085913-a1a102d6 rev 0): every
    // leading-hash triple target stays literal so the inner `[[# ...]]`
    // resolves as an anchor.
    if parser.settings().layout.legacy()
        && target.is_none()
        && !leading_space
        && url.starts_with('#')
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let result = match last.token {
        Token::RightLink => {
            build_same(parser, url, label_source, leading_space, authored, target)
        }

        Token::Pipe | Token::TableColumn => build_separate(
            parser,
            rule,
            url,
            leading_space,
            authored,
            SeparateLinkContext {
                target,
                source_start,
                double_pipe_separator: last.token == Token::TableColumn,
            },
        ),

        _ => unreachable!(),
    };

    if spare_openers == 0 {
        return result;
    }
    let mut success = result?;
    let built = std::mem::replace(&mut success.item, Elements::None);
    success.item = prepend_spare_openers(spare_openers, built);
    Ok(success)
}

fn link_holds_raw_pair(parser: &Parser<'_, '_>) -> bool {
    let rest = &parser.full_text().inner()[parser.current().span.start..];
    let body = &rest[..rest.find("]]]").unwrap_or(rest.len())];
    let mut segments = body.split("[!--");
    let before_comments = segments.next().unwrap_or_default();
    let after_comments =
        segments.map(|segment| segment.split_once("--]").map_or("", |(_, after)| after));
    std::iter::once(before_comments)
        .chain(after_comments)
        .any(|text| {
            text.split_once("``")
                .and_then(|(_, after)| after.split_once("``"))
                .is_some_and(|(raw, _)| !raw.is_empty() && !raw.contains('\''))
        })
}

fn drop_lone_underscore_name(url: Cow<'_, str>) -> Cow<'_, str> {
    let category = match url.strip_suffix('_') {
        Some("") => Some(""),
        Some(category) => category.strip_suffix(':'),
        None => None,
    };
    match category {
        Some(category) => Cow::Owned(category.to_owned()),
        None => url,
    }
}

#[derive(Copy, Clone)]
struct AuthoredUrlFlags {
    is_url: bool,
    is_freelink: bool,
}

#[derive(Copy, Clone)]
struct SeparateLinkContext {
    target: Option<AnchorTarget>,
    source_start: usize,
    double_pipe_separator: bool,
}

fn is_freelink_target(
    url: &str,
    leading_space: bool,
    authored: AuthoredUrlFlags,
) -> bool {
    !leading_space && authored.is_freelink && is_freelink_url(url)
}

fn build_same<'r, 't>(
    parser: &mut Parser<'r, 't>,
    url: Cow<'t, str>,
    label_source: Option<Cow<'t, str>>,
    leading_space: bool,
    authored: AuthoredUrlFlags,
    target: Option<AnchorTarget>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let freelink = parser.settings().layout.legacy()
        && is_freelink_target(&url, leading_space, authored);
    let label_source = label_source.unwrap_or_else(|| url.clone());
    let label = match label_source {
        Cow::Borrowed(url) => Cow::Borrowed(if freelink {
            strip_fragment(url)
        } else {
            same_link_label(parser, url)
        }),
        Cow::Owned(url) => Cow::Owned(if freelink {
            strip_fragment(&url).to_owned()
        } else {
            same_link_label(parser, &url).to_owned()
        }),
    };
    let label = if parser.settings().layout.legacy() && url.starts_with('#') {
        Cow::Borrowed("")
    } else {
        label
    };
    let label = if parser.settings().layout.legacy()
        && target.is_some()
        && !is_freelink_url(&url)
        && (leading_space || !url.starts_with('/'))
        && !freelink
    {
        match strip_category(&url) {
            Some(stripped) => Cow::Owned(stripped.to_owned()),
            None => Cow::Owned(format!("*{label}")),
        }
    } else {
        label
    };

    let parsed_link =
        parse_link_location(parser, url, leading_space, target.is_some(), authored);
    let Some((link, ltype)) = parsed_link else {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };

    let label =
        if parser.settings().layout.legacy() && matches!(link, LinkLocation::Page(_)) {
            Cow::Owned(
                collapse_whitespace_runs(&label)
                    .trim_matches(' ')
                    .to_owned(),
            )
        } else {
            label
        };

    let element = Element::Link {
        ltype,
        target: wikidot_target(parser, target, &link),
        link,
        label: LinkLabel::Slug(label),
    };

    success_elements(element)
}

fn same_link_label<'t>(parser: &Parser<'_, '_>, url: &'t str) -> &'t str {
    if !parser.settings().layout.legacy() {
        return match strip_category_native(url) {
            Some(stripped) => stripped,
            None => url,
        };
    }

    let base = if url.starts_with(':') || url.starts_with('/') {
        url
    } else {
        match strip_category(url) {
            Some(stripped) => stripped,
            None => url,
        }
    };
    strip_fragment(base)
}

fn strip_fragment(target: &str) -> &str {
    match target.split_once('#') {
        Some((page, _)) => page,
        None => target,
    }
}

fn build_separate<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    url: Cow<'t, str>,
    leading_space: bool,
    authored: AuthoredUrlFlags,
    context: SeparateLinkContext,
) -> ParseResult<'r, 't, Elements<'t>> {
    let label_close = [ParseCondition::current(Token::RightLink)];
    let legacy = parser.settings().layout.legacy();
    let label_invalid = [ParseCondition::current(Token::ParagraphBreak)];
    let native_label_invalid = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let label_invalid = if legacy {
        &label_invalid[..]
    } else {
        &native_label_invalid[..]
    };
    let label = if legacy {
        match collect_wikidot_separate_label(parser, context.source_start)? {
            WikidotLabelCandidate::Label(label) => label,
            WikidotLabelCandidate::PreserveSource(source) => {
                return ok!(Element::Text(source));
            }
        }
    } else {
        if native_label_raw_forbids_link(parser)? {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let label = collect_text_resolved_fused(
            parser,
            rule,
            &label_close,
            label_invalid,
            None,
            false,
        )?
        .0;
        if label.contains("[!--") {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        label
    };

    let label = if context.double_pipe_separator {
        Cow::Owned(format!("|{label}"))
    } else {
        label
    };
    let label = if legacy {
        trim_wikidot_ascii_cow(discard_wikidot_controls(label))
    } else {
        trim_cow(label)
    };

    let parsed_link = parse_link_location(
        parser,
        url.clone(),
        leading_space,
        context.target.is_some(),
        authored,
    );
    let Some((link, ltype)) = parsed_link else {
        if legacy && (url.contains("###") || url.contains("/##/")) {
            return ok!(Element::Text(Cow::Owned(format!("[[[{url}|{label}]]]"))));
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };

    let label = if label.is_empty() && legacy {
        let page = strip_fragment(url.as_ref());
        let transliterated = transliterate_triple_target(page);
        let normalized = normalize_triple_slug(&transliterated);
        match link {
            LinkLocation::Page(_) => LinkLabel::Title(Cow::Owned(normalized)),
            LinkLocation::Url(_) => LinkLabel::Text(Cow::Owned(normalized)),
        }
    } else if label.is_empty() {
        LinkLabel::Page
    } else if legacy {
        LinkLabel::Text(Cow::Owned(
            collapse_whitespace_runs(&label)
                .trim_matches(' ')
                .to_owned(),
        ))
    } else {
        LinkLabel::Text(label)
    };

    let element = Element::Link {
        ltype,
        target: wikidot_target(parser, context.target, &link),
        link,
        label,
    };

    success_elements(element)
}

fn native_label_raw_forbids_link<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Result<bool, ParseError>
where
    'r: 't,
{
    use super::raw::RULE_RAW;

    let mut probe = parser.clone();
    let mut no_raw_close = false;
    let mut no_alt_raw_close = false;

    loop {
        match probe.current().token {
            Token::RightLink => return Ok(false),

            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return Ok(false);
            }

            Token::LeftBlock if iftags_segment_fused(&probe).is_some() => {
                consume_iftags_segment_fused(&mut probe)?;
            }

            Token::LeftComment => {
                let mut comment_probe = probe.clone();
                if consume_valid_comment(&mut comment_probe).is_err() {
                    return Ok(false);
                }
                probe.update(&comment_probe);
            }

            Token::Raw | Token::LeftRaw => {
                let alternate = probe.current().token == Token::LeftRaw;
                let known_unclosed = if alternate {
                    no_alt_raw_close
                } else {
                    no_raw_close
                };
                if known_unclosed {
                    probe.step()?;
                    continue;
                }

                let terminator = if alternate {
                    Token::RightRaw
                } else {
                    Token::Raw
                };
                let mut close_probe = probe.clone();
                close_probe.step()?;
                let mut has_close = false;
                loop {
                    match close_probe.current().token {
                        token if token == terminator => {
                            has_close = true;
                            break;
                        }
                        Token::RightLink
                        | Token::LineBreak
                        | Token::ParagraphBreak
                        | Token::InputEnd => break,
                        _ => {
                            close_probe.step()?;
                        }
                    }
                }
                if !has_close {
                    if alternate {
                        no_alt_raw_close = true;
                    } else {
                        no_raw_close = true;
                    }
                    probe.step()?;
                    continue;
                }

                let mut raw_probe = probe.clone();
                if RULE_RAW.try_consume(&mut raw_probe).is_ok() {
                    return Ok(true);
                }
                probe.step()?;
            }

            _ => {
                probe.step()?;
            }
        }
    }
}

fn collect_wikidot_separate_label<'r, 't>(
    parser: &mut Parser<'r, 't>,
    source_start: usize,
) -> Result<WikidotLabelCandidate<'t>, ParseError>
where
    'r: 't,
{
    use super::raw::RULE_RAW;

    const BRACKET_OWNERS: &[Token] = &[
        Token::LeftBracket,
        Token::LeftBracketAnchor,
        Token::LeftBracketStar,
        Token::RightBracket,
        Token::LeftBlock,
        Token::LeftBlockEnd,
        Token::LeftBlockAnchor,
        Token::LeftBlockStar,
        Token::LeftMath,
        Token::RightBlock,
        Token::RightMath,
        Token::LeftLink,
        Token::LeftLinkStar,
    ];

    let source = parser.full_text().inner();
    let start = parser.current().span.start;
    let mut segment_start = start;
    let mut visible_label = None::<String>;
    let mut preserve_source = false;
    let mut no_raw_close = false;
    let mut no_alt_raw_close = false;

    loop {
        match parser.current().token {
            Token::RightLink => {
                let end = parser.current().span.start;
                let source_end = parser.current().span.end;
                parser.step()?;
                if preserve_source {
                    if parser
                        .fused_name_residual()
                        .is_some_and(|position| position > source_start)
                    {
                        parser.clear_fused_name_residual();
                    }
                    let literal = &source[source_start..source_end];
                    if literal.contains("@@") || literal.contains("@<") {
                        return Err(parser.make_err(ParseErrorKind::RuleFailed));
                    }
                    return Ok(WikidotLabelCandidate::PreserveSource(
                        wikidot_literal_link_source(literal),
                    ));
                }
                return match visible_label {
                    Some(mut label) => {
                        label.push_str(source.get(segment_start..end).unwrap_or(""));
                        Ok(WikidotLabelCandidate::Label(Cow::Owned(label)))
                    }
                    None => Ok(WikidotLabelCandidate::Label(Cow::Borrowed(
                        &source[start..end],
                    ))),
                };
            }

            Token::LineBreak if preserve_source => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }

            _ if preserve_source => {
                parser.step()?;
            }

            Token::LeftComment => {
                let comment_start = parser.current().span.start;
                let mut comment_parser = parser.clone();
                if consume_valid_comment(&mut comment_parser).is_err() {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }

                visible_label
                    .get_or_insert_with(String::new)
                    .push_str(&source[segment_start..comment_start]);
                segment_start = comment_parser.current().span.start;
                parser.update(&comment_parser);

                if parser.current().token == Token::RightBlock {
                    parser.step()?;
                    return Ok(WikidotLabelCandidate::Label(Cow::Owned(
                        visible_label.unwrap_or_default(),
                    )));
                }
            }

            Token::Raw | Token::LeftRaw => {
                let alternate = parser.current().token == Token::LeftRaw;
                let known_unclosed = if alternate {
                    no_alt_raw_close
                } else {
                    no_raw_close
                };
                if known_unclosed {
                    parser.step()?;
                    continue;
                }

                let terminator = if alternate {
                    Token::RightRaw
                } else {
                    Token::Raw
                };
                let mut close_probe = parser.clone();
                close_probe.step()?;
                let mut has_close = false;
                let mut crossed_line_break = false;
                loop {
                    match close_probe.current().token {
                        token if token == terminator => {
                            has_close = true;
                            break;
                        }
                        // A raw body may hold exactly one line feed when
                        // the closer immediately follows it (the Raw
                        // rule's own shape, and refcorr354 bh07's label);
                        // the probe must cross that one feed or it
                        // misreads the pair as unclosed.
                        Token::LineBreak if !crossed_line_break => {
                            let mut after_break = close_probe.clone();
                            after_break.step()?;
                            if after_break.current().token != terminator {
                                break;
                            }
                            crossed_line_break = true;
                            close_probe.step()?;
                        }
                        Token::RightLink
                        | Token::LineBreak
                        | Token::ParagraphBreak
                        | Token::InputEnd => break,
                        _ => {
                            close_probe.step()?;
                        }
                    }
                }
                if !has_close {
                    let opener_start = parser.current().span.start;
                    has_close =
                        crate::wikidot_raw_escape::raw_escapes(&source[opener_start..])
                            .iter()
                            .any(|escape| escape.start == 0);
                }
                if !has_close {
                    if alternate {
                        no_alt_raw_close = true;
                    } else {
                        no_raw_close = true;
                    }
                    parser.step()?;
                    continue;
                }

                let mut raw_parser = parser.clone();
                if RULE_RAW.try_consume(&mut raw_parser).is_ok() {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                parser.step()?;
            }

            Token::ParagraphBreak | Token::InputEnd => {
                let kind = if parser.current().token == Token::InputEnd {
                    ParseErrorKind::EndOfInput
                } else {
                    ParseErrorKind::RuleFailed
                };
                return Err(parser.make_err(kind));
            }

            Token::GeneratedPageLink | Token::GeneratedTagLinks | Token::RuntimeText => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }

            Token::LeftBlock if iftags_segment_fused(parser).is_some() => {
                let segment = consume_iftags_segment_fused(parser)?
                    .expect("iftags segment presence was just checked");
                let label = visible_label.get_or_insert_with(String::new);
                label.push_str(&source[segment_start..segment.range.start]);
                if segment.include_body {
                    label.push_str(&source[segment.body.clone()]);
                }
                segment_start = segment.range.end;

                if segment.fused_closer {
                    match complete_fused_bracket_close(parser, "]]]") {
                        Some(_) => {
                            return Ok(WikidotLabelCandidate::Label(Cow::Owned(
                                visible_label.unwrap_or_default(),
                            )));
                        }
                        None => {
                            let only_brackets_left = std::iter::once(parser.current())
                                .chain(parser.remaining())
                                .all(|token| {
                                    matches!(
                                        token.token,
                                        Token::RightBracket
                                            | Token::RightBlock
                                            | Token::RightLink
                                            | Token::InputEnd
                                    )
                                });
                            if only_brackets_left {
                                return Ok(WikidotLabelCandidate::Label(Cow::Owned(
                                    visible_label.unwrap_or_default(),
                                )));
                            }
                        }
                    }
                }
            }

            Token::LeftBlock => {
                if wikidot_label_block_executes(parser) {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                preserve_source = true;
                parser.step()?;
            }

            token if BRACKET_OWNERS.contains(&token) => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }

            _ => {
                parser.step()?;
            }
        }
    }
}

fn wikidot_literal_link_source(source: &str) -> Cow<'_, str> {
    let visible = super::block::blocks::strip_wikidot_comments(source);
    if visible.contains("  ") {
        Cow::Owned(collapse_whitespace_runs(&visible))
    } else {
        visible
    }
}

enum WikidotLabelCandidate<'t> {
    Label(Cow<'t, str>),
    PreserveSource(Cow<'t, str>),
}

fn wikidot_label_block_executes<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut block = parser.clone();
    let Ok(crate::parsing::rule::impls::block::BlockHeadName {
        name,
        had_segment: segment,
        ..
    }) = block.get_block_name(false)
    else {
        return false;
    };

    [
        "span", "size", "image", "=image", "<image", ">image", "f<image", "f=image",
        "f>image", "footnote", "iframe", "a", "anchor",
    ]
    .iter()
    .any(|owner| name.eq_ignore_ascii_case(owner))
        && block.head_word_is_actionable(&name, matches!(name, Cow::Borrowed(_)), segment)
}

fn wikidot_target(
    parser: &Parser<'_, '_>,
    target: Option<AnchorTarget>,
    link: &LinkLocation<'_>,
) -> Option<AnchorTarget> {
    match (parser.settings().layout.legacy(), link) {
        (true, LinkLocation::Url(_)) | (false, _) => target,
        (true, LinkLocation::Page(_)) => None,
    }
}

fn transliterate_triple_target(url: &str) -> String {
    let mut transliterated = String::with_capacity(url.len());

    for character in url.chars() {
        if character.is_ascii() {
            transliterated.push(character);
        } else if let Some(latin) = transliterate_character(character) {
            transliterated.push_str(latin);
        } else {
            transliterated.push(' ');
        }
    }

    transliterated
}

struct FoldedSlug<'a> {
    target: Cow<'a, str>,
    label: Cow<'a, str>,
}

fn fold_slug_characters(url: Cow<'_, str>, authored: AuthoredUrlFlags) -> FoldedSlug<'_> {
    if !url.chars().any(|character| {
        is_discarded_control(character)
            || matches!(
                character,
                '\u{2019}' | crate::preproc::typography::WIKIDOT_LITERAL_RSQUO_SENTINEL
            )
    }) {
        return FoldedSlug {
            target: url.clone(),
            label: url,
        };
    }

    if authored.is_url || authored.is_freelink || url.starts_with('/') {
        let target = discard_wikidot_controls(url);
        return FoldedSlug {
            label: target.clone(),
            target,
        };
    }

    let mut folded = String::with_capacity(url.len());
    let mut label = String::with_capacity(url.len());
    let mut in_fragment = false;
    for character in url.chars() {
        if character == '#' {
            in_fragment = true;
        }
        if in_fragment {
            if !is_discarded_control(character) {
                folded.push(character);
                label.push(character);
            }
        } else if is_discarded_control(character) {
            folded.push('-');
            label.push('-');
        } else if matches!(
            character,
            '\u{2019}' | crate::preproc::typography::WIKIDOT_LITERAL_RSQUO_SENTINEL
        ) {
            label.push(character);
        } else {
            folded.push(character);
            label.push(character);
        }
    }
    FoldedSlug {
        target: Cow::Owned(folded),
        label: Cow::Owned(label),
    }
}

/// Normalizes a transliterated triple-link slug the way live Wikidot's
/// `WDStringUtils::toUnixName` does (REFCORR275 #768). Multi-category targets
/// follow their own derived rule (`normalize_triple_slug_multi`).
fn normalize_triple_slug(text: &str) -> String {
    normalize_triple_slug_inner(text, false)
}

fn normalize_triple_slug_inner(text: &str, had_leading_colon: bool) -> String {
    let stripped = text.trim_start_matches('\u{1b}');
    let text = if stripped.len() != text.len()
        && stripped
            .get(..9)
            .is_some_and(|prefix| prefix == "_default:")
    {
        stripped
    } else {
        text
    };
    if text.matches(':').count() > 1 {
        return truncate_triple_slug(normalize_triple_slug_multi(text));
    }

    let starts_with_default = !had_leading_colon
        && text
            .get(..9)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("_default:"));
    let text = collapse_colon_runs(text);
    let mut slug = to_unix_name_slug(&text);
    // REFCORR279 (#783): when leading colons, punctuation, or non-ASCII before
    // `_default:` are stripped by `to_unix_name_slug`, live Wikidot collapses
    // an exposed `_default:_` to `_default` rather than `_`.
    if let Some(tail) = slug.strip_prefix("_default:") {
        if !starts_with_default && (tail.is_empty() || tail == "_") {
            slug.truncate("_default".len());
        } else {
            slug.replace_range(..9, "");
        }
    }
    truncate_triple_slug(slug)
}

/// Ports Wikidot's `WDStringUtils::toUnixName` (REFCORR275 #768) for an
/// already-transliterated slug: preserves a lone `_` or trailing `:_` after a
/// non-empty, non-underscore prefix, strips `_` without a following ASCII
/// alphanumeric when surrounded by `-`, extra `_`, or `:`, and collapses
/// leading or colon-prefixed `[-]*_+[-_:]*` before `[a-z0-9]` into a single `_`.
fn to_unix_name_slug(text: &str) -> String {
    let purified: String = text
        .chars()
        .map(|character| {
            let lowered = character.to_ascii_lowercase();
            if lowered.is_ascii_alphanumeric() || matches!(lowered, '-' | ':' | '_') {
                lowered
            } else {
                '-'
            }
        })
        .collect();

    if purified == "_" {
        return purified;
    }
    // REFCORR277 (#775): chained trailing `:_` segments collapse rather than
    // recursively preserving each `:_`.
    if let Some(prefix_raw) = purified.strip_suffix(":_")
        && !prefix_raw.is_empty()
        && prefix_raw != "_"
        && !prefix_raw.ends_with(":_")
    {
        let prefix = to_unix_name_slug(prefix_raw);
        if !prefix.is_empty() && prefix != "_" && !prefix.ends_with(":_") {
            return format!("{prefix}:_");
        }
    }

    // `/(^|:)_+:/` -> `$1_`
    let mut text = collapse_underscore_colon_runs(&purified);
    text = collapse_char_runs(&text, ':');
    text = collapse_char_runs(&text, '-');
    text = text.replace(":-", ":").replace("-:", ":");
    // `/(^|:)[\-]*_+[\-_:]*(?=[a-z0-9])/` -> `$1_`
    text = collapse_leading_underscore_runs(&text);
    // `/(?<!^)(?<!:)_/` -> `-`
    text = replace_non_leading_underscores(&text);
    // `/_(?![a-z0-9])/` -> `-`
    text = replace_non_alnum_followed_underscores(&text);
    text = collapse_char_runs(&text, '-');
    text = collapse_char_runs(&text, ':');
    text = text.replace(":-", ":").replace("-:", ":");
    text.trim_matches('-').trim_matches(':').to_owned()
}

fn collapse_underscore_colon_runs(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if i == 0 && bytes[0] == b'_' {
            let mut j = 0;
            while j < bytes.len() && bytes[j] == b'_' {
                j += 1;
            }
            if bytes.get(j) == Some(&b':') {
                out.push('_');
                i = j + 1;
                continue;
            }
        } else if bytes[i] == b':' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] == b'_' {
                j += 1;
            }
            if j > i + 1 && bytes.get(j) == Some(&b':') {
                out.push(':');
                out.push('_');
                i = j + 1;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn collapse_leading_underscore_runs(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if i == 0
            && let Some(end) = match_underscore_run_before_alnum(bytes, 0)
        {
            out.push('_');
            i = end;
            continue;
        }
        if bytes[i] == b':'
            && let Some(end) = match_underscore_run_before_alnum(bytes, i + 1)
        {
            out.push(':');
            out.push('_');
            i = end;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn match_underscore_run_before_alnum(bytes: &[u8], start: usize) -> Option<usize> {
    let mut j = start;
    while j < bytes.len() && bytes[j] == b'-' {
        j += 1;
    }
    let under_start = j;
    while j < bytes.len() && bytes[j] == b'_' {
        j += 1;
    }
    if j == under_start {
        return None;
    }
    while j < bytes.len() && matches!(bytes[j], b'-' | b'_' | b':') {
        j += 1;
    }
    bytes
        .get(j)
        .is_some_and(u8::is_ascii_alphanumeric)
        .then_some(j)
}

fn replace_non_leading_underscores(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == b'_' && i > 0 && bytes[i - 1] != b':' {
            out.push('-');
        } else {
            out.push(byte as char);
        }
    }
    out
}

fn replace_non_alnum_followed_underscores(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == b'_' && !bytes.get(i + 1).is_some_and(u8::is_ascii_alphanumeric) {
            out.push('-');
        } else {
            out.push(byte as char);
        }
    }
    out
}

fn truncate_triple_slug(mut slug: String) -> String {
    const MAX_UNIX_NAME_LEN: usize = 60;
    if slug.len() > MAX_UNIX_NAME_LEN {
        let cutoff = slug.floor_char_boundary(MAX_UNIX_NAME_LEN);
        slug.truncate(cutoff);
        let trimmed_len = slug.trim_end_matches(['-', ':']).len();
        slug.truncate(trimmed_len);
    }
    slug
}

fn normalize_triple_slug_multi(text: &str) -> String {
    let mut folded = slug_fold(slug_trailing_trim(text));
    if folded.len() >= 9 && folded.as_bytes()[..9].eq_ignore_ascii_case(b"_default:") {
        folded = folded[9..].to_owned();
    }
    let mut folded = slug_collapse_start(&folded);
    if let Some((category, name)) = folded.split_once(':') {
        folded = format!("{category}:{}", slug_collapse_start(name));
    }
    if !folded.bytes().any(|byte| byte.is_ascii_alphanumeric()) {
        return String::new();
    }
    folded
}

fn slug_trailing_trim(raw: &str) -> &str {
    let mut end = raw.len();
    for (index, character) in raw.char_indices().rev() {
        if matches!(character, ':' | '_' | '-') {
            end = index;
        } else {
            break;
        }
    }
    let run = &raw[end..];
    if run.is_empty() || raw == "_" {
        return raw;
    }
    if run == ":_" {
        let first = raw.find(":_").expect("raw ends with :_");
        if first == end {
            return raw;
        }
        let after = raw[first + 2..].chars().next();
        if after.is_some_and(|character| character.is_alphanumeric()) {
            return raw;
        }
        return &raw[..end];
    }
    &raw[..end]
}

fn slug_fold(text: &str) -> String {
    let lowered = text.trim().to_lowercase();
    let mut folded: String = lowered
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | ':' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect();
    folded = collapse_char_runs(&folded, ':');
    folded = collapse_char_runs(&folded, '-');
    folded = replace_slug_pairs(&folded, [(':', '-'), ('-', ':')], ':');
    folded = replace_slug_pairs(&folded, [('_', '-'), ('-', '_')], '_');
    if let Some(rest) = folded.strip_prefix('_') {
        folded = format!(":_{rest}");
    }
    let mut underscored = String::with_capacity(folded.len());
    let mut previous = None;
    for character in folded.chars() {
        if character == '_' && previous != Some(':') {
            underscored.push('-');
        } else {
            underscored.push(character);
        }
        previous = Some(character);
    }
    folded = underscored.trim_matches('-').to_owned();
    folded = collapse_char_runs(&folded, '-');
    folded = collapse_char_runs(&folded, ':');
    folded = replace_slug_pairs(&folded, [(':', '-'), ('-', ':')], ':');
    folded = replace_slug_pairs(&folded, [('_', '-'), ('-', '_')], '_');
    folded.trim_matches(':').to_owned()
}

fn slug_collapse_start(text: &str) -> String {
    let run_len: usize = text
        .chars()
        .take_while(|character| matches!(character, ':' | '_' | '-'))
        .map(char::len_utf8)
        .sum();
    if run_len == 0 {
        return text.to_owned();
    }
    let (run, rest) = text.split_at(run_len);
    if run.contains('_') {
        format!("_{rest}")
    } else {
        text.to_owned()
    }
}

fn collapse_char_runs(text: &str, needle: char) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut previous = None;
    for character in text.chars() {
        if character == needle && previous == Some(needle) {
            continue;
        }
        previous = Some(character);
        collapsed.push(character);
    }
    collapsed
}

fn replace_slug_pairs(text: &str, pairs: [(char, char); 2], replacement: char) -> String {
    let mut text = text.to_owned();
    loop {
        let chars: Vec<char> = text.chars().collect();
        let hit = chars
            .windows(2)
            .position(|window| pairs.contains(&(window[0], window[1])));
        match hit {
            Some(index) => {
                let mut next: String = chars[..index].iter().collect();
                next.push(replacement);
                next.extend(chars[index + 2..].iter());
                text = next;
            }
            None => return text,
        }
    }
}

fn collapse_whitespace_runs(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut in_whitespace = false;
    for character in text.chars() {
        if matches!(character, ' ' | '\t' | '\n' | '\r') {
            if !in_whitespace {
                collapsed.push(' ');
                in_whitespace = true;
            }
        } else {
            collapsed.push(character);
            in_whitespace = false;
        }
    }
    collapsed
}

/// Builds the local page reference for a transliterated triple-link target.
/// Leading colons are dropped (`::a` becomes `a`) and the `#` fragment stays
/// raw for later percent-encoding; it is never transliterated. Spaces in the
/// fragment are percent-encoded up front, matching live triple-link hrefs.
fn triple_page_ref(target: &str) -> PageRef {
    let trimmed = target.trim_start_matches(':');
    let had_leading_colon = trimmed.len() != target.len();
    let (page, extra) = match trimmed.split_once('#') {
        Some((page, anchor)) => (
            page,
            Some(format!(
                "#{}",
                collapse_whitespace_runs(anchor).replace(' ', "%20")
            )),
        ),
        None => (trimmed, None),
    };
    PageRef {
        site: None,
        page: normalize_triple_slug_inner(page, had_leading_colon),
        extra,
    }
}

/// Turns `/` in the page portion into `-`, leaving the `#` fragment raw:
/// live triple-link fragments keep every character and are percent-encoded
/// later, so `a#b/c` is `/a#b/c` while `a/b#c` is `/a-b#c`.
fn replace_page_slashes(target: &str) -> String {
    match target.split_once('#') {
        Some((page, anchor)) => format!("{}#{anchor}", page.replace('/', "-")),
        None => target.replace('/', "-"),
    }
}

fn collapse_colon_runs(text: &str) -> String {
    if !text.contains("::") {
        return str!(text);
    }

    let mut collapsed = String::with_capacity(text.len());
    let mut prev_colon = false;
    for character in text.chars() {
        if character == ':' {
            if prev_colon {
                continue;
            }
            prev_colon = true;
            collapsed.push(':');
        } else {
            prev_colon = false;
            collapsed.push(character);
        }
    }
    collapsed
}

fn parse_link_location<'r, 't>(
    parser: &Parser<'r, 't>,
    mut url: Cow<'t, str>,
    leading_space: bool,
    starred: bool,
    authored: AuthoredUrlFlags,
) -> Option<(LinkLocation<'t>, LinkType)> {
    if !parser.settings().layout.legacy() {
        return LinkLocation::parse_with_interwiki(url, parser.settings());
    }

    if url.contains("###") || url.contains("/##/") {
        return None;
    }

    if url.matches('#').count() >= 2 {
        return None;
    }

    if url.is_empty() {
        return Some((LinkLocation::Page(PageRef::page_only("")), LinkType::Page));
    }

    if matches!(url.as_ref(), "." | "..") {
        return Some((LinkLocation::Page(PageRef::page_only("")), LinkType::Page));
    }

    if let Some(interwiki) = url.strip_prefix('!') {
        let local = interwiki.strip_prefix(':').unwrap_or(interwiki);
        let (page_part, anchor_part) = match local.split_once('#') {
            Some((page, anchor)) => (page, Some(anchor)),
            None => (local, None),
        };
        let mut target = transliterate_triple_target(page_part);
        if let Some(anchor) = anchor_part {
            target.push('#');
            target.push_str(anchor);
        }
        return Some((
            LinkLocation::Page(triple_page_ref(&replace_page_slashes(&target))),
            LinkType::Page,
        ));
    }

    if leading_space && is_freelink_url(&url) && authored.is_freelink {
        if let Some((page, extra)) = url.split_once("/#/") {
            let mut page_ref = triple_page_ref(&replace_page_slashes(page));
            page_ref.extra = Some(format!(
                "#/{}",
                collapse_whitespace_runs(extra).replace(' ', "%20")
            ));
            return Some((LinkLocation::Page(page_ref), LinkType::Page));
        }
        let page = url.replace("://", ":");
        let page = page.trim_end_matches('/');
        return Some((LinkLocation::Page(PageRef::page_only(page)), LinkType::Page));
    }

    if !url.is_ascii() {
        let trimmed = url.trim_start();
        if !is_freelink_url(trimmed)
            && (leading_space || !trimmed.starts_with('/'))
            && !is_freelink_target(&url, leading_space, authored)
        {
            let (page_part, anchor_part) = match url.split_once('#') {
                Some((page, anchor)) => (page.to_owned(), Some(anchor.to_owned())),
                None => (url.as_ref().to_owned(), None),
            };
            let mut transliterated = transliterate_triple_target(&page_part);
            if let Some(anchor) = anchor_part {
                transliterated.push('#');
                transliterated.push_str(&anchor);
            }
            url = Cow::Owned(transliterated);
        }
    }

    if url.starts_with(':') {
        return Some((
            LinkLocation::Page(triple_page_ref(url.as_ref())),
            LinkType::Page,
        ));
    }

    if is_freelink_target(&url, leading_space, authored) {
        let empty_bracket_host = is_wikidot_only_autolink_url(&url)
            && url.find("://").is_some_and(|scheme| {
                let host = scheme + 3;
                matches!(url[host..].chars().next(), Some('[') | Some(']'))
                    && !starts_wikidot_only_scheme_url(&url, 0)
            });
        if empty_bracket_host {
            return None;
        }
        if url.bytes().any(|byte| matches!(byte, b' ' | b'\t')) {
            url = Cow::Owned(collapse_whitespace_runs(&url).replace(' ', "%20"));
        }
        return Some((LinkLocation::Url(url), LinkType::Freelink));
    }

    let _ = starred;

    if let Some((page, extra)) = url.split_once("/#/")
        && (leading_space || !page.starts_with('/'))
    {
        let mut page_ref = triple_page_ref(page);
        page_ref.extra = Some(format!("#/{extra}"));
        return Some((LinkLocation::Page(page_ref), LinkType::Page));
    }

    if url.contains('/')
        && (leading_space || !url.starts_with('/'))
        && (!is_freelink_url(&url) || !authored.is_freelink)
    {
        return Some((
            LinkLocation::Page(triple_page_ref(&replace_page_slashes(&url))),
            LinkType::Page,
        ));
    }

    if is_freelink_url(&url) && !authored.is_freelink {
        return Some((LinkLocation::Page(PageRef::page_only(&url)), LinkType::Page));
    }

    if url.starts_with('#') {
        let mut page_ref = triple_page_ref(url.as_ref());
        page_ref.extra = Some(url.as_ref().to_owned());
        return Some((LinkLocation::Page(page_ref), LinkType::Page));
    }

    if (!leading_space && url.starts_with('/')) || is_freelink_url(&url) {
        if url.bytes().any(|byte| matches!(byte, b' ' | b'\t')) {
            url = Cow::Owned(collapse_whitespace_runs(&url).replace(' ', "%20"));
        }
        return LinkLocation::parse_with_interwiki(url, parser.settings());
    }

    Some((
        LinkLocation::Page(triple_page_ref(url.as_ref())),
        LinkType::Page,
    ))
}

fn strip_category(url: &str) -> Option<&str> {
    if is_freelink_url(url) {
        return None;
    }
    let page = strip_fragment(url);
    page.find(':').map(|idx| page[idx + 1..].trim_start())
}

fn strip_category_native(url: &str) -> Option<&str> {
    if is_url(url) {
        return None;
    }
    match url.find(':') {
        Some(0) => {
            let url = &url[1..];

            url.find(':').map(|idx| {
                let url = url[idx + 1..].trim_start();

                strip_category_native(url).unwrap_or(url)
            })
        }

        Some(idx) => Some(url[idx + 1..].trim_start()),

        None => None,
    }
}

#[test]
fn test_strip_category() {
    macro_rules! test {
        ($input:expr, $expected:expr $(,)?) => {{
            let actual = strip_category($input);

            assert_eq!(
                actual, $expected,
                "Actual stripped URL label doesn't match expected",
            );
        }};
    }

    test!("", None);
    test!("scp-001", None);
    test!("Guide Hub", None);
    test!("theme:just-girly-things", Some("just-girly-things"));
    test!("theme: just-girly-things", Some("just-girly-things"));
    test!("theme: Just Girly Things", Some("Just Girly Things"));
    test!("component:fancy-sidebar", Some("fancy-sidebar"));
    test!("component:Fancy Sidebar", Some("Fancy Sidebar"));
    test!("component: Fancy Sidebar", Some("Fancy Sidebar"));
    test!(
        "multiple:categories:here:test",
        Some("categories:here:test"),
    );
    test!(
        "multiple: categories: here: test",
        Some("categories: here: test"),
    );
    test!(":scp-wiki:scp-001", Some("scp-wiki:scp-001"));
    test!(":scp-wiki : SCP-001", Some("scp-wiki : SCP-001"));
    test!(
        ":scp-wiki:system:recent-changes",
        Some("scp-wiki:system:recent-changes"),
    );
    test!(
        ":scp-wiki : system : Recent Changes",
        Some("scp-wiki : system : Recent Changes"),
    );
    test!(": snippets : redirect", Some("snippets : redirect"));
    test!(":", Some(""));
    test!("a:b#c", Some("b"));
    test!("a#b:c", None);
}

#[test]
fn test_transliterate_triple_target() {
    macro_rules! test {
        ($input:expr, $expected:expr $(,)?) => {{
            let actual = transliterate_triple_target($input);

            assert_eq!(
                actual, $expected,
                "Transliterated triple-link target doesn't match expected",
            );
        }};
    }

    test!("документ", "dokument");
    test!("café", "cafe");

    test!("ДОКУМЕНТ", "dokument");
    test!("CAFÉ", "CAFe");

    test!("й", "j");
    test!("ё", "e");
    test!("Ä", "ae");
    test!("ß", "ss");
    test!("Σ", "s");
    test!("я", "a");

    test!("日本語", "   ");
    test!("документ日本語", "dokument   ");
    test!("ａ", " ");
    test!("ﬁ", " ");

    test!("pa\u{200b}ge", "pa ge");
    test!("\u{200b}page", " page");
    test!("page\u{200b}", "page ");
    test!("pa\u{200c}ge", "pa ge");
    test!("pa\u{feff}ge", "pa ge");
    test!("pa\u{ad}ge", "pa ge");
    test!("pa\u{2060}ge", "pa ge");
}

fn prepend_spare_openers<'t>(spare_openers: usize, built: Elements<'t>) -> Elements<'t> {
    let mut elements = vec![Element::Text(Cow::Owned("[".repeat(spare_openers)))];
    match built {
        Elements::None => {}
        Elements::Single(element) => elements.push(element),
        Elements::Multiple(mut rest) => elements.append(&mut rest),
    }
    Elements::Multiple(elements)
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
    fn slug_and_colon_helpers_cover_edge_branches() {
        assert_eq!(collapse_underscore_colon_runs(":__:x"), ":_x");
        assert_eq!(collapse_underscore_colon_runs("_:x"), "_x");
        assert_eq!(normalize_triple_slug_multi("..."), "");
        assert_eq!(slug_trailing_trim(":_"), ":_");
        assert_eq!(slug_trailing_trim(":_!:_"), ":_!");
        assert_eq!(slug_collapse_start("::abc"), "::abc");
        assert_eq!(slug_collapse_start("_abc"), "_abc");
        assert_eq!(collapse_colon_runs("a:b"), "a:b");
        assert_eq!(collapse_colon_runs("a:::b::c"), "a:b:c");
    }

    #[test]
    fn native_label_raw_scan_covers_invalid_comments_and_known_raws() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "[!--";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftComment, source, 0..4),
            token(Token::InputEnd, "", 4..4),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!native_label_raw_forbids_link(&parser).unwrap());

        let source = "@<@<";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftRaw, &source[0..2], 0..2),
            token(Token::LeftRaw, &source[2..4], 2..4),
            token(Token::InputEnd, "", 4..4),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!native_label_raw_forbids_link(&parser).unwrap());

        let source = "@<\u{1f}>@";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::LeftRaw, &source[0..2], 0..2),
            token(Token::DiscardedControl, &source[2..3], 2..3),
            token(Token::RightRaw, &source[3..5], 3..5),
            token(Token::InputEnd, "", 5..5),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!native_label_raw_forbids_link(&parser).unwrap());
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(collect_wikidot_separate_label(&mut parser, 0).is_err());
    }

    #[test]
    fn separate_label_comment_and_iftags_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "label[!--c--]]]",
            "label[!--c--]]]]",
            "label[[iftags +x]]body[[/iftags]] ]]]",
            "label[[iftags +x]]body[[/iftags]]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            let result = collect_wikidot_separate_label(&mut parser, 0);
            let _ = result;
        }
    }

    #[test]
    fn parse_link_location_covers_empty_host_and_mailto_page_fallback() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let authored = AuthoredUrlFlags {
            is_url: true,
            is_freelink: true,
        };
        assert!(
            parse_link_location(
                &parser,
                Cow::Borrowed("gopher://["),
                false,
                false,
                authored,
            )
            .is_none()
        );
        let plain = AuthoredUrlFlags {
            is_url: false,
            is_freelink: false,
        };
        assert!(matches!(
            parse_link_location(
                &parser,
                Cow::Borrowed("mailto:foo"),
                false,
                false,
                plain,
            ),
            Some((LinkLocation::Page(_), LinkType::Page))
        ));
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
    fn separate_label_iftags_with_tags_and_fused_closer() {
        let mut page_info = PageInfo::dummy();
        page_info.tags = vec![cow!("x")];
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "label[[iftags +x]]body[[/iftags]] ]]]",
            "label[[iftags +x]]body[[/iftags]]]]]",
            "label[[iftags +x]]body[[/iftags]]",
            "label[[iftags -x]]body[[/iftags]] ]]]",
            "label[[iftags -x]]body[[/iftags]]]]]",
            "[[table]]x[[/table]]label[[iftags +x]]body[[/iftags]]]]]",
            "label[[iftags +x]]body[[/iftags]]]x",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            let _ = collect_wikidot_separate_label(&mut parser, 0);
        }
    }

    #[test]
    fn separate_label_fused_iftags_closer_with_only_brackets_left() {
        let mut page_info = PageInfo::dummy();
        page_info.tags = vec![cow!("x")];
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "label\u{5b}\u{5b}iftags +x]]body\u{5b}\u{5b}/iftags]]]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let label = collect_wikidot_separate_label(&mut parser, 0)
            .expect("fused closer with trailing bracket parses");
        assert!(
            matches!(label, WikidotLabelCandidate::Label(ref text) if text == "labelbody")
        );
    }

    #[test]
    fn slug_trailing_trim_non_alnum_after_interior_colon_underscore() {
        assert_eq!(slug_trailing_trim("foo:_!:_"), "foo:_!");
    }

    #[test]
    fn prepend_spare_openers_covers_all_elements_variants() {
        assert!(matches!(
            prepend_spare_openers(2, Elements::None),
            Elements::Multiple(items) if items.len() == 1
        ));
        assert!(matches!(
            prepend_spare_openers(1, Elements::Single(text!("a"))),
            Elements::Multiple(items) if items.len() == 2
        ));
        assert!(matches!(
            prepend_spare_openers(1, Elements::Multiple(vec![text!("a"), text!("b")])),
            Elements::Multiple(items) if items.len() == 3
        ));
    }
}
