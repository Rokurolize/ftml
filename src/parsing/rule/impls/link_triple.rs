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
    let url_invalid = [ParseCondition::current(Token::ParagraphBreak)];
    let native_url_invalid = [
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::LineBreak),
    ];
    let url_invalid = if parser.settings().layout.legacy() {
        &url_invalid[..]
    } else {
        &native_url_invalid[..]
    };
    let (url, last, authored, label_source, authored_empty) =
        if parser.settings().layout.legacy() {
            if parser.link_target_reaches_input_end(parser.current().span.start, true) {
                return Err(parser.make_end_of_input_err());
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
    let url = trim_wikidot_ascii_cow(url);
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
    let mut elements = vec![Element::Text(Cow::Owned("[".repeat(spare_openers)))];
    match built {
        Elements::None => {}
        Elements::Single(element) => elements.push(element),
        Elements::Multiple(mut rest) => elements.append(&mut rest),
    }
    success.item = Elements::Multiple(elements);
    Ok(success)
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
                    return Ok(WikidotLabelCandidate::PreserveSource(Cow::Borrowed(
                        &source[source_start..source_end],
                    )));
                }
                return match visible_label {
                    Some(mut label) => {
                        if end >= segment_start {
                            label.push_str(&source[segment_start..end]);
                        }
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
                        Some(last) => {
                            if preserve_source {
                                return Ok(WikidotLabelCandidate::PreserveSource(
                                    Cow::Borrowed(&source[source_start..last.span.end]),
                                ));
                            }
                            return Ok(WikidotLabelCandidate::Label(Cow::Owned(
                                visible_label.unwrap_or_default(),
                            )));
                        }
                        None if preserve_source => {
                            return Err(parser.make_err(ParseErrorKind::RuleFailed));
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
        if let Some(first) = raw.find(":_") {
            if first == end {
                return raw;
            }
            let after = raw[first + 2..].chars().next();
            if after.is_some_and(|character| character.is_alphanumeric()) {
                return raw;
            }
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

#[cfg(test)]
mod wikidot_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::html::HtmlRender;
    use crate::render::{PageExistenceResolver, Render};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn star_is_label_syntax_not_new_tab_in_wikidot() {
        let html = render("[[[*SCP-001]]] [[[*some-page|Label]]]");
        assert!(html.contains(r#"href="/scp-001">*SCP-001</a>"#), "{html}");
        assert!(html.contains(r#"href="/some-page">Label</a>"#), "{html}");
        assert!(!html.contains("target="), "{html}");
    }

    #[test]
    fn wikidot_star_external_triple_links_open_a_new_tab() {
        let html = render(concat!(
            "[[[*http://ja.scp-wiki.net/scp-040-jp |ねこでした。]]] ",
            "[[[http://ja.scp-wiki.net/scp-040-jp |ordinary]]]",
        ));

        assert!(
            html.contains(
                r#"<a target="_blank" href="http://ja.scp-wiki.net/scp-040-jp">ねこでした。</a>"#,
            ),
            "{html}",
        );
        assert!(
            html.contains(r#"<a href="http://ja.scp-wiki.net/scp-040-jp">ordinary</a>"#,),
            "{html}",
        );
    }

    #[test]
    fn wikidot_unlabeled_external_triple_links_keep_the_scheme_in_the_label() {
        let html = render(concat!(
            "[[[http://sandbox-for-codex.wikidot.com/example]]] ",
            "[[[*http://sandbox-for-codex.wikidot.com/new-tab]]]",
        ));

        assert!(
            html.contains(concat!(
                r#"<a href="http://sandbox-for-codex.wikidot.com/example">"#,
                "http://sandbox-for-codex.wikidot.com/example</a>",
            )),
            "{html}",
        );
        assert!(
            html.contains(concat!(
                r#"<a target="_blank" href="http://sandbox-for-codex.wikidot.com/new-tab">"#,
                "http://sandbox-for-codex.wikidot.com/new-tab</a>",
            )),
            "{html}",
        );
    }

    #[test]
    fn empty_label_uses_normalized_slug_in_wikidot() {
        let html = render("[[[some-page|]]] [[[:scp-wiki:scp-series|]]]");
        assert!(html.contains(">some-page</a>"), "{html}");
        assert!(html.contains(">scp-wiki:scp-series</a>"), "{html}");
        assert!(!html.contains("<page-title"), "{html}");
    }

    #[test]
    fn wikidot_cross_site_and_subpath_forms_are_local_slugs() {
        let html = render(concat!(
            "[[[:scp-wiki:component:theme|Sigma-9 Theme]]] ",
            "[[[:scp-wiki : system : Recent Changes]]] ",
            "[[[MAIN/#/page|Hash routing]]] ",
            "[[[example/edit|Edit page]]]",
        ));
        assert!(
            html.contains(r#"href="/scp-wiki:component:theme">Sigma-9 Theme</a>"#),
            "{html}",
        );
        assert!(
            html.contains(
                r#"href="/scp-wiki:system:recent-changes">:scp-wiki : system : Recent Changes</a>"#
            ),
            "{html}",
        );
        assert!(
            html.contains(r#"href="/main#/page">Hash routing</a>"#),
            "{html}"
        );
        assert!(
            html.contains(r#"href="/example-edit">Edit page</a>"#),
            "{html}"
        );
    }

    #[test]
    fn wikidot_rejects_malformed_hash_routes_and_treats_spaced_url_as_slug() {
        let html = render(concat!(
            "[[[home###|Home]]] ",
            "[[[MAIN/##/page#toc1|Hash routing]]] ",
            "[[[ https://example.com/ | Example ]]]",
        ));
        assert!(html.contains("[[[home###|Home]]]"), "{html}");
        assert!(
            html.contains("[[[MAIN/##/page#toc1|Hash routing]]]"),
            "{html}"
        );
        assert!(
            html.contains(r#"href="/https:example-com">Example</a>"#),
            "{html}"
        );
    }

    #[test]
    fn wikidot_only_treats_leading_space_before_url_as_slug() {
        let html = render(concat!(
            "[[[https://example.com | Trailing]]] ",
            "[[[ https://example.com|Leading]]] ",
            "[[[ https://example.com | Both]]]",
        ));
        assert!(
            html.contains(r#"href="https://example.com">Trailing</a>"#),
            "{html}"
        );
        assert!(
            html.contains(r#"href="/https:example-com">Leading</a>"#),
            "{html}"
        );
        assert!(
            html.contains(r#"href="/https:example-com">Both</a>"#),
            "{html}"
        );
    }

    #[test]
    fn wikidot_accepts_line_break_before_triple_link_label() {
        let html = render("[[[some-page |\nLabel]]]");
        assert!(html.contains(r#"href="/some-page">Label</a>"#), "{html}");
    }

    #[test]
    fn wikidot_star_with_empty_destination_links_to_root() {
        let html = render("[[[|some-page]]] [[[*|some-page]]]");
        assert!(html.contains("[[[|some-page]]]"), "{html}");
        assert!(
            html.contains(r#"class="newpage" href="/">some-page</a>"#),
            "{html}"
        );
    }

    struct CallerExistence(bool);

    impl PageExistenceResolver for CallerExistence {
        fn page_exists(&self, _site: &str, _page: &str) -> bool {
            self.0
        }
    }

    fn render_with_existence(source: &str, exists: bool) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender
            .render_with_page_existence(
                &tree,
                &page_info,
                &settings,
                &CallerExistence(exists),
            )
            .body
    }

    #[test]
    fn wikidot_triple_links_carry_newpage_only_when_caller_marks_target_missing() {
        for source in [
            "[[[!banana:Missing provider]]]",
            "[[[!:missing|Label]]]",
            "[[[scp-055|object]]]",
        ] {
            let missing = render_with_existence(source, false);
            assert!(
                missing.contains(r#"class="newpage""#),
                "{source}: {missing}"
            );
            let present = render_with_existence(source, true);
            assert!(!present.contains("newpage"), "{source}: {present}");
        }

        assert_eq!(
            render_with_existence("[[[!banana:Missing provider]]]", false),
            r#"<p><a class="newpage" href="/banana:missing-provider">Missing provider</a></p>"#,
        );
        assert_eq!(
            render_with_existence("[[[!banana:Missing provider]]]", true),
            r#"<p><a href="/banana:missing-provider">Missing provider</a></p>"#,
        );
        assert_eq!(
            render_with_existence("[[[!:missing|Label]]]", false),
            r#"<p><a class="newpage" href="/missing">Label</a></p>"#,
        );
        assert_eq!(
            render_with_existence("[[[scp-055|object]]]", false),
            r#"<p><a class="newpage" href="/scp-055">object</a></p>"#,
        );
    }

    #[test]
    fn wikidot_uppercase_opaque_scheme_triple_links_carry_newpage() {
        for (source, expected) in [
            (
                "[[[MAILTO:a@b.com]]]",
                r#"<p><a class="newpage" href="/mailto:a-b-com">a@b.com</a></p>"#,
            ),
            (
                "[[[MAILTO:Boss@Example.com]]]",
                r#"<p><a class="newpage" href="/mailto:boss-example-com">Boss@Example.com</a></p>"#,
            ),
            (
                "[[[MAILTO:a@b.com|Email Us]]]",
                r#"<p><a class="newpage" href="/mailto:a-b-com">Email Us</a></p>"#,
            ),
            (
                "[[[Tel:12345]]]",
                r#"<p><a class="newpage" href="/tel:12345">12345</a></p>"#,
            ),
            (
                "[[[NEWS:comp.lang.rust]]]",
                r#"<p><a class="newpage" href="/news:comp-lang-rust">comp.lang.rust</a></p>"#,
            ),
            (
                "[[[SMS:+1234567890]]]",
                r#"<p><a class="newpage" href="/sms:1234567890">+1234567890</a></p>"#,
            ),
            (
                "[[[mailto:a@b.com]]]",
                r#"<p><a href="mailto:a@b.com">mailto:a@b.com</a></p>"#,
            ),
            (
                "[[[foo:bar]]]",
                r#"<p><a class="newpage" href="/foo:bar">bar</a></p>"#,
            ),
            (
                "[[[ MAILTO:a@b.com]]]",
                r#"<p><a class="newpage" href="/mailto:a-b-com">a@b.com</a></p>"#,
            ),
            (
                "[[[*MAILTO:a@b.com]]]",
                r#"<p><a class="newpage" href="/mailto:a-b-com">a@b.com</a></p>"#,
            ),
            (
                "[[[*MAILTO:a@b.com|Email Us]]]",
                r#"<p><a class="newpage" href="/mailto:a-b-com">Email Us</a></p>"#,
            ),
            (
                "[[[ MAILTO:a@b.com|Email Us]]]",
                r#"<p><a class="newpage" href="/mailto:a-b-com">Email Us</a></p>"#,
            ),
        ] {
            assert_eq!(render_with_existence(source, false), expected, "{source}");
        }
    }

    #[test]
    fn wikidot_accepts_line_break_before_triple_link_closer() {
        let html = render("[[[some-page\n]]]some-page");
        assert!(
            html.contains(r#"href="/some-page">some-page</a>some-page"#),
            "{html}"
        );
    }

    #[test]
    fn unclosed_triple_links_keep_the_end_of_input_failure() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[[ x ".repeat(8);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(html.contains("[[[ x "), "{html}");
        let triple_errors: Vec<_> = errors
            .iter()
            .filter(|error| {
                error.kind() == crate::parsing::ParseErrorKind::EndOfInput
                    && error.rule() == "link-triple"
            })
            .collect();
        assert_eq!(triple_errors.len(), 8, "{errors:#?}");
        for error in triple_errors {
            assert_eq!(error.span(), source.len()..source.len(), "{error:#?}");
        }
    }

    #[test]
    fn wikidot_freelink_live_parity_for_fragment_backslash_and_embedded_newlines() {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        // #2721: backslashes in freelink fragments normalize to forward slashes.
        assert_eq!(
            render(r#"[[[page#a\b]]]"#),
            r#"<p><a href="/page#a/b">page</a></p>"#,
        );

        // #2724: embedded newlines in freelink page name and custom label collapse to spaces.
        assert_eq!(
            render("[[[page\nname]]]"),
            r#"<p><a href="/page-name">page name</a></p>"#,
        );
        assert_eq!(
            render("[[[page | line1\nline2]]]"),
            r#"<p><a href="/page">line1 line2</a></p>"#,
        );
    }

    #[test]
    fn wikidot_refcorr126_and_refcorr133_triple_link_parity() {
        for (source, expected) in [
            // REFCORR126 #199: exact 13 lowercase external URL schemes
            (
                "[[[HTTP://example.com]]]",
                r#"<p><a class="newpage" href="/http:example-com">//example.com</a></p>"#,
            ),
            (
                "[[[HTTPS://example.com]]]",
                r#"<p><a class="newpage" href="/https:example-com">//example.com</a></p>"#,
            ),
            (
                "[[[svn://example.com]]]",
                r#"<p><a href="svn://example.com">svn://example.com</a></p>"#,
            ),
            (
                "[[[file://foo]]]",
                r#"<p><a class="newpage" href="/file:foo">//foo</a></p>"#,
            ),
            (
                "[[[irc://example.com]]]",
                r#"<p><a class="newpage" href="/irc:example-com">//example.com</a></p>"#,
            ),
            (
                "[[[tel:123]]]",
                r#"<p><a class="newpage" href="/tel:123">123</a></p>"#,
            ),
            (
                "[[[mms:foo]]]",
                r#"<p><a class="newpage" href="/mms:foo">foo</a></p>"#,
            ),
            (
                "[[[news:comp.test]]]",
                r#"<p><a class="newpage" href="/news:comp-test">comp.test</a></p>"#,
            ),
            (
                "[[[http://example.com]]]",
                r#"<p><a href="http://example.com">http://example.com</a></p>"#,
            ),
            (
                "[[[mailto:a@b.com]]]",
                r#"<p><a href="mailto:a@b.com">mailto:a@b.com</a></p>"#,
            ),
            (
                "[[[mms://example.com]]]",
                r#"<p><a href="mms://example.com">mms://example.com</a></p>"#,
            ),
            (
                "[[[news://example.com]]]",
                r#"<p><a href="news://example.com">news://example.com</a></p>"#,
            ),
            // REFCORR126 #200: uppercase/mixed opaque schemes carry class="newpage"
            (
                "[[[FEED:http://example.com]]]",
                r#"<p><a class="newpage" href="/feed:http:example-com">http://example.com</a></p>"#,
            ),
            // REFCORR133 #231: uppercase Ç transliterates to c
            (
                "[[[Çalışma]]]",
                r#"<p><a class="newpage" href="/calisma">Çalışma</a></p>"#,
            ),
            ("[[[Ç]]]", r#"<p><a class="newpage" href="/c">Ç</a></p>"#),
            (
                "[[[çalışma]]]",
                r#"<p><a class="newpage" href="/calisma">çalışma</a></p>"#,
            ),
            (
                "[[[Calisma]]]",
                r#"<p><a class="newpage" href="/calisma">Calisma</a></p>"#,
            ),
            // REFCORR133 #232: leading whitespace before /path normalizes as local page slug
            (
                "[[[  /some-path | label]]]",
                r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
            ),
            (
                "[[[  /Some_Path | label]]]",
                r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
            ),
            (
                "[[[  /some path | label]]]",
                r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
            ),
            (
                "[[[\t/some-path | label]]]",
                r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
            ),
            (
                "[[[  /some-path]]]",
                r#"<p><a class="newpage" href="/some-path">/some-path</a></p>"#,
            ),
            (
                "[[[ */some-path | label]]]",
                r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
            ),
            (
                "[[[/Some_Path | label]]]",
                r#"<p><a href="/Some_Path">label</a></p>"#,
            ),
            (
                "[[[/some path | label]]]",
                r#"<p><a href="/some%20path">label</a></p>"#,
            ),
            (
                "[[[*/some-path | label]]]",
                r#"<p><a href="/some-path" target="_blank">label</a></p>"#,
            ),
        ] {
            assert_eq!(render_with_existence(source, false), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_triple_link_multiline_block_head_label_falls_back_to_line_breaks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (source, expected) in [
            (
                "[[[page|[[=]]\na\n]]]",
                "<p>[[[page|[[=]]<br />\na<br />\n]]]</p>",
            ),
            (
                "[[[page|[[=]]\n**a**\n]]]",
                "<p>[[[page|[[=]]<br />\n<strong>a</strong><br />\n]]]</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr275_to_unix_name_underscore_and_non_ascii_parity() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (source, expected) in [
            (
                "[[[日本語_ページ-テスト]]]",
                r#"<p><a class="newpage" href="/">日本語_ページ-テスト</a></p>"#,
            ),
            (
                "[[[日本語_abc]]]",
                r#"<p><a href="/_abc">日本語_abc</a></p>"#,
            ),
            (
                "[[[_日本語]]]",
                r#"<p><a class="newpage" href="/">_日本語</a></p>"#,
            ),
            (
                "[[[ _日本語]]]",
                r#"<p><a class="newpage" href="/">_日本語</a></p>"#,
            ),
            ("[[[  _abc]]]", r#"<p><a href="/_abc">_abc</a></p>"#),
            (
                "[[[cat:日本語_ページ]]]",
                r#"<p><a href="/cat">日本語_ページ</a></p>"#,
            ),
            ("[[[cat:_ページ]]]", r#"<p><a href="/cat">_ページ</a></p>"#),
            ("[[[cat: _abc]]]", r#"<p><a href="/cat:_abc">_abc</a></p>"#),
            (
                "[[[日本語:ページ]]]",
                r#"<p><a class="newpage" href="/">ページ</a></p>"#,
            ),
            (
                "[[[日本語:_ページ]]]",
                r#"<p><a class="newpage" href="/">_ページ</a></p>"#,
            ),
            ("[[[---_abc]]]", r#"<p><a href="/_abc">---_abc</a></p>"#),
            (
                "[[[日本語---_abc]]]",
                r#"<p><a href="/_abc">日本語---_abc</a></p>"#,
            ),
            ("[[[!!!_abc]]]", r#"<p><a href="/_abc">!!!_abc</a></p>"#),
            (
                "[[[日本語_]]]",
                r#"<p><a class="newpage" href="/">日本語_</a></p>"#,
            ),
            ("[[[_]]]", r#"<p><a href="/_">_</a></p>"#),
            ("[[[abc_def]]]", r#"<p><a href="/abc-def">abc_def</a></p>"#),
            // `_default:` stripping runs after `toUnixName`, preserving `/_default` when the tail collapses.
            (
                "[[[_default:日本語_ページ]]]",
                r#"<p><a href="/_default">日本語_ページ</a></p>"#,
            ),
            (
                "[[[_default:---]]]",
                r#"<p><a href="/_default">---</a></p>"#,
            ),
            ("[[[_default:   ]]]", r#"<p><a href="/_default"></a></p>"#),
            (
                "[[[ _DEFAULT:日本語]]]",
                r#"<p><a href="/_default">日本語</a></p>"#,
            ),
            ("[[[_default:_]]]", r#"<p><a href="/_">_</a></p>"#),
            (
                "[[[_default:_hidden]]]",
                r#"<p><a href="/_hidden">_hidden</a></p>"#,
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_refcorr277_and_refcorr279_transliteration_and_leading_colon_default_parity()
     {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (source, expected) in [
            // REFCORR277 (#773): Cyrillic hard/soft signs delete to empty string.
            (
                "[[[объект-день-семья]]]",
                r#"<p><a href="/obekt-den-sema">объект-день-семья</a></p>"#,
            ),
            (
                "[[[ёжщъьяхїє]]]",
                r#"<p><a href="/ezsahie">ёжщъьяхїє</a></p>"#,
            ),
            (
                "[[[ОБЪЕКТ-ДЕНЬ-СЕМЬЯ]]]",
                r#"<p><a href="/obekt-den-sema">ОБЪЕКТ-ДЕНЬ-СЕМЬЯ</a></p>"#,
            ),
            (
                "[[[ъьЪЬ]]]",
                r#"<p><a class="newpage" href="/">ъьЪЬ</a></p>"#,
            ),
            // REFCORR277 (#775): chained trailing `:_` segments collapse.
            ("[[[a:_:_]]]", r#"<p><a href="/a">_:_</a></p>"#),
            ("[[[a:b:_:_]]]", r#"<p><a href="/a:b">b:_:_</a></p>"#),
            // REFCORR279 (#783): leading colon/punctuation before `_default:`.
            (
                "[[[:_default:a]]]",
                r#"<p><a href="/a">:_default:a</a></p>"#,
            ),
            (
                "[[[::_default:a]]]",
                r#"<p><a href="/a">::_default:a</a></p>"#,
            ),
            ("[[[-_default:a]]]", r#"<p><a href="/a">a</a></p>"#),
            ("[[[日本語_default:a]]]", r#"<p><a href="/a">a</a></p>"#),
            (
                "[[[日本語:_default:a]]]",
                r#"<p><a href="/a">_default:a</a></p>"#,
            ),
            (
                "[[[:_default:_]]]",
                r#"<p><a href="/_default">:_default:_</a></p>"#,
            ),
            ("[[[-_default:_]]]", r#"<p><a href="/_default">_</a></p>"#),
            (
                "[[[:_default:_hidden]]]",
                r#"<p><a href="/_hidden">:_default:_hidden</a></p>"#,
            ),
            ("[[[_default:_]]]", r#"<p><a href="/_">_</a></p>"#),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }
}
