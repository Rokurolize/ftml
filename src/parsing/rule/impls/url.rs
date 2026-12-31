/*
 * parsing/rule/impls/url.rs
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
use crate::parsing::collect::{
    CommentElidedText, consume_valid_comment, is_table_column_token,
};
use crate::parsing::{discard_wikidot_controls, is_discarded_control};
use crate::tree::{AnchorTarget, LinkLabel, LinkLocation, LinkType};
use std::borrow::Cow;

pub const RULE_URL: Rule = Rule {
    name: "url",
    position: LineRequirement::Any,
    try_consume_fn,
};

pub const RULE_WIKIDOT_SCHEME_URL: Rule = Rule {
    name: "wikidot-scheme-url",
    position: LineRequirement::Any,
    try_consume_fn: wikidot_scheme_url,
};

const WIKIDOT_ONLY_AUTOLINK_SCHEMES: [&str; 9] = [
    "gopher://",
    "news://",
    "mms://",
    "ssh://",
    "git://",
    "sftp://",
    "svn://",
    "telnet://",
    "cvs://",
];

const WIKIDOT_URL_TERMINAL_CLASS: [char; 7] = ['+', '\\', '@', '(', '[', '<', '$'];

pub(crate) fn is_wikidot_only_autolink_url(url: &str) -> bool {
    WIKIDOT_ONLY_AUTOLINK_SCHEMES
        .iter()
        .any(|scheme| url.starts_with(scheme))
}

pub(crate) fn starts_wikidot_only_scheme_url(source: &str, start: usize) -> bool {
    WIKIDOT_ONLY_AUTOLINK_SCHEMES.iter().any(|scheme| {
        if !source[start..].starts_with(scheme) {
            return false;
        }
        let host = start + scheme.len();
        if source[host..]
            .chars()
            .next()
            .is_some_and(is_discarded_control)
        {
            let scan_from = host + 1;
            return wikidot_automatic_url_end(
                source,
                scan_from,
                source.len(),
                false,
                false,
                false,
            ) > scan_from;
        }
        crate::parsing::token::scan_url_body_with_leading_host(source.as_bytes(), host)
            .is_some()
    })
}

pub(crate) fn url_elements<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Elements<'t>, ParseError>
where
    'r: 't,
{
    if parser.settings().layout.legacy() {
        return wikidot_url_elements(parser);
    }

    let token = parser.current();
    let source = parser.full_text().inner();
    let start = token.span_start();
    let starred = token.token == Token::UrlStar;
    let url_start = start + usize::from(starred);
    let mut advanced = false;
    let mut url_end = token.span_end();
    if let Some(extended) = crate::parsing::token::wikidot_dash_split_bold_pair_end(
        source.as_bytes(),
        url_end,
    )
    .or_else(|| native_trailing_format_pair_end(source, url_end))
    {
        let mut probe = parser.clone();
        while probe.current().span_start() < extended
            && probe.current().token != Token::InputEnd
        {
            probe.step()?;
        }
        url_end = extended;
        parser.update(&probe);
        advanced = true;
    }
    let url = if !advanced
        && parser.look_ahead(0).is_some_and(|next| {
            next.token == Token::LeftComment && next.span_start() == token.span_end()
        }) {
        match strict_url_past_comments(parser, source, url_start, token.span_end()) {
            Some((url, probe)) => {
                parser.update(&probe);
                advanced = true;
                url
            }
            None => Cow::Borrowed(&source[url_start..url_end]),
        }
    } else {
        Cow::Borrowed(&source[url_start..url_end])
    };

    let link = Element::Link {
        ltype: LinkType::Direct,
        link: LinkLocation::Url(url),
        label: LinkLabel::Url,
        target: None,
    };

    if !advanced {
        parser.step()?;
    }
    if starred {
        return Ok(Elements::Multiple(vec![text!("*"), link]));
    }
    Ok(Elements::Single(link))
}

fn native_trailing_format_pair_end(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if source[start..].starts_with("**")
        && bytes[start + 2..]
            .windows(2)
            .position(|window| window == b"**")
            .is_some_and(|relative_close| {
                let inner = &bytes[start + 2..start + 2 + relative_close];
                inner.windows(2).any(|window| window == b"--")
                    || inner.windows(3).any(|window| window == b"...")
            })
    {
        return None;
    }
    if !crate::parsing::token::wikidot_trailing_format_pair(bytes, start) {
        return None;
    }
    let mut end = start;
    while let Some(character) = source[end..].chars().next() {
        if matches!(
            character,
            '\n' | '\r' | ' ' | '\t' | '"' | '\'' | '|' | '[' | ']'
        ) || source[end..].starts_with("[[")
            || source[end..].starts_with("]]")
            || source[end..].starts_with("@@")
            || source[end..].starts_with(">@")
        {
            break;
        }
        end += character.len_utf8();
    }
    Some(end)
}

fn strict_url_past_comments<'r, 't>(
    parser: &Parser<'r, 't>,
    source: &'t str,
    url_start: usize,
    first_end: usize,
) -> Option<(Cow<'t, str>, Parser<'r, 't>)>
where
    'r: 't,
{
    let mut probe = parser.clone();
    probe.step().ok()?;

    let mut comments = Vec::new();
    let mut pending_comments = Vec::new();
    let mut end = first_end;
    let mut scan_pos = first_end;
    let mut last_char = source[..first_end].chars().next_back();
    let mut committed_probe = probe.clone();

    loop {
        let current = probe.current();
        if probe.current_generated().is_some() {
            break;
        }
        if current.token == Token::LeftComment && current.span_start() == scan_pos {
            let mut candidate = probe.clone();
            match consume_valid_comment(&mut candidate) {
                Ok(range) => {
                    probe = candidate;
                    scan_pos = range.end;
                    pending_comments.push(range);
                    continue;
                }
                Err(_) => break,
            }
        }
        if current.span_start() != scan_pos
            || current.token == Token::InputEnd
            || !strict_url_token_continues(source, current.span.clone(), last_char)
        {
            break;
        }
        comments.append(&mut pending_comments);
        end = current.span_end();
        scan_pos = end;
        last_char = current.slice.chars().next_back();
        probe.step().ok()?;
        committed_probe = probe.clone();
    }

    if comments.is_empty() || end == first_end {
        return None;
    }
    let field = CommentElidedText::new(source, url_start..end, comments);
    Some((field.into_cow(), committed_probe))
}

fn strict_url_token_continues(
    source: &str,
    span: std::ops::Range<usize>,
    last_char: Option<char>,
) -> bool {
    let first = source[span.clone()].chars().next();
    if matches!(
        (last_char, first),
        (Some('>'), Some('@')) | (Some('@'), Some('@'))
    ) {
        return false;
    }
    let bytes = source.as_bytes();
    let mut pos = span.start;
    while pos < span.end {
        let byte = bytes[pos];
        let character = source[pos..]
            .chars()
            .next()
            .expect("token slice is valid UTF-8");
        if matches!(
            byte,
            b'\n' | b'\r' | b' ' | b'\t' | b'"' | b'\'' | b'|' | b'[' | b']'
        ) || character.is_whitespace()
            || matches!(
                byte,
                0x00..=0x08 | 0x0b..=0x0c | 0x0e..=0x1a | 0x1c..=0x1f
            )
            || source[pos..].starts_with(">@")
            || source[pos..].starts_with("@@")
        {
            return false;
        }
        pos += character.len_utf8();
    }
    true
}

fn wikidot_url_has_host(url: &str) -> bool {
    if let Some(rest) = url.strip_prefix("mailto:") {
        return !rest.is_empty();
    }
    url.split_once("://")
        .is_some_and(|(_, rest)| !rest.is_empty())
}

fn wikidot_url_elements<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Elements<'t>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let starred = parser.current().token == Token::UrlStar;
    let url_start = start + usize::from(starred);
    let end = parser.current().span_end();
    let slice = &source[url_start..end];
    if let Some(code_start) = slice.bytes().enumerate().find_map(|(offset, byte)| {
        (byte == b'`' && super::rawold::wikidot_code_token_at(slice, offset))
            .then_some(offset)
    }) {
        let body_end = super::rawold::wikidot_code_token_body_end(slice, code_start)
            .expect("code token gate found a closing pair");
        let body = &slice[code_start + 2..body_end];
        let tail = &slice[body_end + 2..];
        let mut url = Cow::Borrowed(&slice[..code_start]);
        let mut trailing = Vec::new();
        strip_wikidot_url_punctuation(&mut url, &mut trailing);
        let literal_star =
            starred && start > 0 && source.as_bytes()[start - 1].is_ascii_alphabetic();
        parser.step()?;
        let mut elements = Vec::new();
        if wikidot_url_has_host(&url) {
            if literal_star {
                elements.push(text!("*"));
            }
            let (link, label) = wikidot_url_link_location_and_label(url);
            elements.push(Element::Link {
                ltype: LinkType::Direct,
                link,
                label,
                target: (starred && !literal_star).then_some(AnchorTarget::NewTab),
            });
            let mut after = String::with_capacity(trailing.len() + body.len());
            for character in trailing.into_iter().rev() {
                after.push(character);
            }
            after.push_str(body);
            elements
                .extend((!after.is_empty()).then_some(Element::Text(Cow::Owned(after))));
        } else {
            let mut literal = String::with_capacity(end - start);
            literal.push_str(&source[start..url_start + code_start]);
            literal.push_str(body);
            elements.push(Element::Text(Cow::Owned(literal)));
        }
        if !tail.is_empty() {
            elements.extend(super::rawold::wikidot_rawold_tail_elements(parser, tail));
        }
        if elements.len() == 1 {
            return Ok(Elements::Single(elements.pop().expect("len checked")));
        }
        return Ok(Elements::Multiple(elements));
    }
    let literal_star =
        starred && start > 0 && source.as_bytes()[start - 1].is_ascii_alphabetic();
    let comments = Vec::new();
    parser.step()?;

    let rest = wikidot_url_elements_rest(
        parser,
        source,
        if literal_star { url_start } else { start },
        url_start,
        end,
        starred && !literal_star,
        comments,
    )?;
    if !literal_star {
        return Ok(rest);
    }
    let mut elements = vec![text!("*")];
    match rest {
        Elements::None => unreachable!("wikidot_url_elements_rest never returns None"),
        Elements::Single(element) => elements.push(element),
        Elements::Multiple(mut rest) => elements.append(&mut rest),
    }
    Ok(Elements::Multiple(elements))
}

pub(super) fn wikidot_star_link_fallback<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseResult<'r, 't, Elements<'t>>> {
    if parser.current().token != Token::Url {
        return None;
    }
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let end = parser.current().span_end();
    parser.step().ok()?;
    let rest =
        wikidot_url_elements_rest(parser, source, start, start, end, true, Vec::new())
            .ok()?;
    let mut elements = vec![text!("[")];
    match rest {
        Elements::None => unreachable!("wikidot_url_elements_rest never returns None"),
        Elements::Single(element) => elements.push(element),
        Elements::Multiple(mut rest) => elements.append(&mut rest),
    }
    Some(ok!(Elements::Multiple(elements)))
}

fn wikidot_scheme_url<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming identifier as a Wikidot-only scheme URL");
    if !parser.settings().layout.legacy() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let end = parser.current().span_end();
    if starts_wikidot_only_scheme_url(source, start) {
        let comments = Vec::new();
        parser.step()?;

        return ok!(wikidot_url_elements_rest(
            parser, source, start, start, end, false, comments
        )?);
    }

    let Some(url_start) = glued_scheme_url_start(source, start, end) else {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };
    let comments = Vec::new();
    parser.step()?;

    let rest = wikidot_url_elements_rest(
        parser, source, start, url_start, end, false, comments,
    )?;
    let mut elements = vec![text!(&source[start..url_start])];
    match rest {
        Elements::None => unreachable!("wikidot_url_elements_rest never returns None"),
        Elements::Single(element) => elements.push(element),
        Elements::Multiple(mut rest) => elements.append(&mut rest),
    }
    ok!(Elements::Multiple(elements))
}

const GLUED_SCHEME_NAMES: [(&str, &str); 13] = [
    ("https", "https://"),
    ("http", "http://"),
    ("ftp", "ftp://"),
    ("mailto", "mailto:"),
    ("gopher", "gopher://"),
    ("news", "news://"),
    ("mms", "mms://"),
    ("ssh", "ssh://"),
    ("git", "git://"),
    ("sftp", "sftp://"),
    ("svn", "svn://"),
    ("telnet", "telnet://"),
    ("cvs", "cvs://"),
];

pub(crate) fn identifier_may_start_wikidot_url(slice: &str) -> bool {
    GLUED_SCHEME_NAMES.iter().any(|(name, _)| {
        slice == *name
            || slice.strip_suffix(name).is_some_and(|prefix| {
                prefix
                    .bytes()
                    .last()
                    .is_some_and(|byte| byte.is_ascii_digit())
            })
    })
}

pub(crate) fn glued_scheme_url_start(
    source: &str,
    start: usize,
    end: usize,
) -> Option<usize> {
    if source.as_bytes().get(end) != Some(&b':') {
        return None;
    }
    let text = &source[start..end];
    for (name, prefix) in GLUED_SCHEME_NAMES {
        let Some(head) = text.strip_suffix(name) else {
            continue;
        };
        if !head
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_digit())
        {
            continue;
        }
        let url_start = end - name.len();
        if !source[url_start..].starts_with(prefix) {
            continue;
        }
        return Some(url_start);
    }
    None
}

fn wikidot_url_elements_rest<'r, 't>(
    parser: &mut Parser<'r, 't>,
    source: &'t str,
    start: usize,
    url_start: usize,
    mut end: usize,
    starred: bool,
    mut comments: Vec<std::ops::Range<usize>>,
) -> Result<Elements<'t>, ParseError>
where
    'r: 't,
{
    let preceded_by_left_bracket = start
        .checked_sub(1)
        .and_then(|index| source.as_bytes().get(index).copied())
        == Some(b'[');
    let mut bracket_fallback = false;
    let mut non_ascii_space_boundary = false;
    let mut stopped_before_inline_link = false;
    let mut stopped_before_rawold = false;
    let mut stopped_before_closing_bold = false;
    loop {
        if parser.at_body_end_boundary() {
            break;
        }
        if parser.in_wikidot_simple_table_cell()
            && is_table_column_token(parser.current().token)
        {
            break;
        }
        if parser.current().token == Token::Pipe
            && parser.look_ahead(0).is_some_and(|token| {
                token.token == Token::EscapedDoubleQuote
                    && token.span_start() == parser.current().span_end()
            })
        {
            break;
        }
        if preceded_by_left_bracket
            && parser.current().token == Token::Pipe
            && wikidot_pipe_precedes_raw(parser)
        {
            break;
        }
        if parser.current_generated().is_some()
            || matches!(
                parser.current().token,
                Token::GeneratedPageLink | Token::GeneratedTagLinks | Token::RuntimeText
            )
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        if parser.current().token == Token::LeftComment
            && parser.current().span_start() == end
        {
            comments.push(consume_valid_comment(parser)?);
            end = parser.current().span_start();
            continue;
        }
        if parser.current().token == Token::DiscardedControl
            && parser.current().span_start() == end
        {
            if parser.settings().layout.legacy()
                && matches!(
                    parser.token_slice(parser.current()),
                    "\u{000b}" | "\u{000c}"
                )
                && source[parser.current().span_end()..]
                    .strip_prefix("-----")
                    .is_some()
            {
                break;
            }
            end = parser.current().span_end();
            parser.step()?;
            continue;
        }
        if parser.current().token == Token::InputEnd {
            break;
        }
        if parser.current().token == Token::Bold
            && parser.current().span_start() == end
            && let Some(extended) =
                crate::parsing::token::wikidot_scan_url_body_past_bold_dash_tail(
                    source.as_bytes(),
                    end,
                )
            && extended > end
        {
            let mut probe = parser.clone();
            while probe.current().span_start() < extended
                && probe.current().token != Token::InputEnd
            {
                probe.step()?;
            }
            parser.update(&probe);
            end = extended;
            break;
        }
        if !preceded_by_left_bracket
            && parser.current().span_start() == end
            && source[end..].starts_with("]]")
            && let Some(absorb_end) =
                crate::parsing::token::wikidot_scan_url_body_with_bracket_run(
                    source.as_bytes(),
                    end,
                )
            && !source[end..absorb_end].contains("[!--")
        {
            let mut probe = parser.clone();
            while probe.current().span_start() < absorb_end
                && probe.current().token != Token::InputEnd
            {
                probe.step()?;
            }
            parser.update(&probe);
            end = absorb_end;
            break;
        }
        if preceded_by_left_bracket
            && !bracket_fallback
            && parser.current().span_start() == end
            && source[parser.current().span_start()..].starts_with("]]")
        {
            bracket_fallback = true;
        }
        if preceded_by_left_bracket
            && parser.current().span_start() == end
            && source[end..].starts_with(']')
            && !source[end..].starts_with("]]")
            && source
                .get(end + 1..)
                .is_some_and(|tail| tail.starts_with("**"))
        {
            break;
        }
        if matches!(parser.current().token, Token::Raw | Token::LeftRaw) {
            let mut raw_probe = parser.clone();
            if super::raw::RULE_RAW.try_consume(&mut raw_probe).is_ok() {
                break;
            }
        }
        if source[parser.current().span_start()..].starts_with("``")
            && super::rawold::wikidot_code_token_at(source, parser.current().span_start())
        {
            stopped_before_rawold = true;
            break;
        }
        if parser.current().token == Token::Bold
            && !source[url_start..end].contains('|')
            && wikidot_url_bold_pair_closes(parser)
        {
            break;
        }
        if !source[url_start..end].contains('|')
            && crate::parsing::token::wikidot_trailing_format_pair(source.as_bytes(), end)
        {
            break;
        }
        if parser.current().token == Token::Bold
            && parser.current().span_start() == end
            && !crate::parsing::token::wikidot_url_terminal_follows(source, end)
        {
            stopped_before_closing_bold = true;
            break;
        }
        if parser.current().span_start() == end
            && matches!(
                parser.current().token,
                Token::LeftBracket | Token::LeftBracketAnchor | Token::LeftBracketStar
            )
            && let Some(link_class) =
                super::link_single::wikidot_single_link_class(parser)
        {
            match link_class {
                // Described references are claimed before the inline URL
                // pass in live, so the URL ends here.
                super::link_single::WikidotSingleLinkClass::Described => {
                    stopped_before_inline_link = true;
                    break;
                }
                // Any other bracket form is claimed only by later rules:
                // live's inline URL match absorbs the bracket run, so the
                // URL continues over it instead of stopping.
                super::link_single::WikidotSingleLinkClass::Other => {
                    if let Some(absorb_end) =
                        crate::parsing::token::wikidot_scan_url_body_with_bracket_run(
                            source.as_bytes(),
                            end,
                        )
                        && !source[end..absorb_end].contains("[!--")
                    {
                        let mut probe = parser.clone();
                        while probe.current().span_start() < absorb_end
                            && probe.current().token != Token::InputEnd
                        {
                            probe.step()?;
                        }
                        parser.update(&probe);
                        end = absorb_end;
                        break;
                    }
                }
            }
        }

        let token = parser.current();
        let token_text = &source[token.span.clone()];
        let first_character = token_text.chars().next();
        if first_character.is_some_and(|character| {
            character.is_whitespace() && !character.is_ascii_whitespace()
        }) {
            let zs_boundary = first_character.is_some_and(is_wikidot_zs_url_boundary);
            if preceded_by_left_bracket
                && bracketed_unlabeled_terminates_before_close(source, token.span_start())
            {
                break;
            }
            let next_start = token.span_end();
            let Some(next_character) = source[next_start..].chars().next() else {
                non_ascii_space_boundary = zs_boundary;
                break;
            };
            let next_end = next_start + next_character.len_utf8();
            if wikidot_automatic_url_end(
                source,
                next_start,
                next_end,
                bracket_fallback,
                false,
                parser.in_wikidot_simple_table_cell(),
            ) == next_start
            {
                non_ascii_space_boundary = zs_boundary;
                break;
            }
            end = token.span_end();
            parser.step()?;
            continue;
        }
        if !bracket_fallback
            && (wikidot_literal_scored_closer_at(parser, source, token.span_start())
                || wikidot_literal_unmatched_double_bracket_at(
                    parser,
                    source,
                    token.span_start(),
                ))
        {
            end = token.span_end();
            parser.step()?;
            continue;
        }
        let bracket_pair_follows = !preceded_by_left_bracket
            && parser.current().span_start() == end
            && wikidot_url_bracket_bold_pair_follows(parser);
        let fragment_end = wikidot_automatic_url_end(
            source,
            token.span_start(),
            token.span_end(),
            bracket_fallback,
            bracket_pair_follows,
            parser.in_wikidot_simple_table_cell(),
        );
        if fragment_end != token.span_end() {
            break;
        }
        end = token.span_end();
        parser.step()?;
    }

    let following_block = if parser.current().token == Token::LeftBlock
        && parser.current().span_start() == end
    {
        wikidot_following_block(parser)
    } else {
        WikidotFollowingBlock::None
    };
    let following_block_opens = following_block != WikidotFollowingBlock::None;
    let angle_run_absorbed =
        !following_block_opens && wikidot_angle_run_absorbed(parser, source, end);
    let mut adjacent_residue = None;
    if !bracket_fallback && source[end..].starts_with("[[") {
        let inner_start = end + 2;
        if let Some(offset) = source[inner_start..].find("]]") {
            let inner = &source[inner_start..inner_start + offset];
            let scheme = ["http://", "https://", "ftp://", "mailto:"]
                .iter()
                .any(|prefix| inner.starts_with(prefix))
                || is_wikidot_only_autolink_url(inner);
            if scheme && !inner.chars().any(char::is_whitespace) {
                let span_end = inner_start + offset + 2;
                let mut probe = parser.clone();
                while probe.current().span_start() < span_end
                    && probe.current().token != Token::InputEnd
                {
                    probe.step()?;
                }
                parser.update(&probe);
                adjacent_residue = Some(&source[end..span_end]);
            }
        }
    }

    let field = CommentElidedText::new(source, url_start..end, comments);
    let mut url = url_with_leading_host_control(field.into_cow());
    let previous = start
        .checked_sub(1)
        .and_then(|index| source.as_bytes().get(index));
    let suffix = match (previous, url.as_bytes().last()) {
        (Some(b'('), Some(b')')) => Some(")"),
        (Some(b'['), Some(b']')) => Some("]"),
        _ => None,
    };
    if suffix.is_some() {
        url = without_last_character(url);
    }

    let declined_triple_link = source
        .get(..start)
        .is_some_and(|before| before.ends_with("[[[]"))
        && parser.current().token == Token::RightLink
        && parser.current().span_start() == end;
    let at_sentence_boundary = matches!(
        parser.current().token,
        Token::Whitespace
            | Token::InputEnd
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::RightBlock
            | Token::RightLink
    ) || is_table_column_token(parser.current().token)
        || suffix.is_some()
        || declined_triple_link
        || following_block == WikidotFollowingBlock::Boundary
        || stopped_before_inline_link
        || stopped_before_rawold
        || stopped_before_closing_bold
        || wikidot_bibcite_starts_here(source, end)
        || wikidot_wrapper_final_body_close(parser, source, end)
        || parser.at_body_end_boundary()
        || non_ascii_space_boundary
        || (parser.current().token == Token::LeftLink
            && parser.current().span_start() == end
            && wikidot_closed_wikilink_at(source, end))
        || crate::parsing::token::wikidot_trailing_format_pair(source.as_bytes(), end);
    let mut trailing = Vec::new();
    if parser.settings().layout.legacy()
        && source[end..].starts_with("[[$")
        && url.ends_with('|')
    {
        trailing.push('|');
        url = without_last_character(url);
    }
    let quote_follows = matches!(source[end..].chars().next(), Some('\'') | Some('"'));
    if url.ends_with('|') && quote_follows {
        trailing.push('|');
        url = without_last_character(url);
    }
    if url.ends_with(']') && quote_follows {
        trailing.push(']');
        url = without_last_character(url);
    }
    if at_sentence_boundary {
        strip_wikidot_url_punctuation(&mut url, &mut trailing);
    } else if quote_follows {
        let mut candidate_url = url.clone();
        let mut candidate_trailing = trailing.clone();
        strip_wikidot_url_punctuation(&mut candidate_url, &mut candidate_trailing);
        let stripped = &candidate_trailing[trailing.len()..];
        if !(stripped == [')'] && candidate_url.contains('(')) {
            url = candidate_url;
            trailing = candidate_trailing;
        }
    }
    if stopped_before_rawold && !wikidot_url_has_host(&url) {
        let literal = if starred {
            Cow::Owned(format!("*{url}"))
        } else {
            url
        };
        return Ok(Elements::Single(Element::Text(literal)));
    }
    let mut pipe_backslash_cut = None;
    let mut position = url.len();
    for character in url.chars().rev() {
        if matches!(
            character,
            'A'..='Z' | 'a'..='z' | '0'..='9' | '%' | '/' | '?' | '=' | '&' | '~' | '_'
        ) {
            break;
        }
        position -= character.len_utf8();
        if character == '\\' && position > 0 && url.as_bytes()[position - 1] == b'|' {
            pipe_backslash_cut = Some(position - 1);
            break;
        }
    }
    if let Some(cut) = pipe_backslash_cut {
        let tail: Vec<char> = url[cut + 1..].chars().rev().collect();
        let removed_characters = url[cut..].chars().count();
        trailing.extend(tail);
        trailing.push('|');
        for _ in 0..removed_characters {
            url = without_last_character(url);
        }
    }
    let mut peeled_terminal = String::new();
    while let Some(last) = url.chars().next_back() {
        if !WIKIDOT_URL_TERMINAL_CLASS.contains(&last)
            || (last == '<' && angle_run_absorbed)
        {
            break;
        }
        peeled_terminal.push(last);
        url = without_last_character(url);
    }
    if peeled_terminal.contains('<') {
        let forward: String = peeled_terminal.chars().rev().collect();
        let substituted = substitute_left_angle_pairs(&forward);
        trailing.extend(substituted.chars().rev());
        strip_wikidot_url_punctuation(&mut url, &mut trailing);
    } else {
        trailing.extend(peeled_terminal.chars());
    }
    if parser.in_wikidot_bibliography_body()
        && wikidot_bibliography_close_at(source, end)
        && let Some(marker) = wikidot_bibliography_marker_suffix(&url)
    {
        for character in marker.chars() {
            trailing.push(character);
        }
        for _ in marker.chars() {
            url = without_last_character(url);
        }
    }
    let mut trailing: String = trailing.iter().rev().collect();
    if let Some(residue) = adjacent_residue {
        trailing.push_str(residue);
    }

    let (link, label) = wikidot_url_link_location_and_label(url);
    let link = Element::Link {
        ltype: LinkType::Direct,
        link,
        label,
        target: starred.then_some(AnchorTarget::NewTab),
    };
    let mut elements = vec![link];
    if !trailing.is_empty() {
        elements.push(Element::Text(Cow::Owned(trailing)));
    }
    if let Some(suffix) = suffix {
        elements.push(text!(suffix));
    }

    Ok(if elements.len() == 1 {
        Elements::Single(elements.pop().unwrap())
    } else {
        Elements::Multiple(elements)
    })
}

fn wikidot_url_link_location_and_label<'t>(
    url: Cow<'t, str>,
) -> (LinkLocation<'t>, LinkLabel<'t>) {
    if url.contains('\u{1b}') {
        let href = Cow::Owned(url.replace('\u{1b}', "%1B"));
        (LinkLocation::Url(href), LinkLabel::Text(url))
    } else {
        (LinkLocation::Url(url), LinkLabel::Url)
    }
}

fn without_last_character(value: Cow<'_, str>) -> Cow<'_, str> {
    match value {
        Cow::Borrowed(value) => {
            let last = value
                .chars()
                .next_back()
                .expect("automatic URL suffix removal requires a non-empty value");
            Cow::Borrowed(
                value
                    .strip_suffix(last)
                    .expect("last character must be a suffix"),
            )
        }
        Cow::Owned(mut value) => {
            value.pop();
            Cow::Owned(value)
        }
    }
}

fn is_wikidot_zs_url_boundary(character: char) -> bool {
    matches!(
        character,
        '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

fn wikidot_bibliography_close_at(source: &str, start: usize) -> bool {
    const CLOSER: &str = "[[/bibliography]]";
    source
        .get(start..start + CLOSER.len())
        .is_some_and(|slice| slice.eq_ignore_ascii_case(CLOSER))
}

fn wikidot_bibliography_marker_suffix(url: &str) -> Option<&'static str> {
    ["...", "**", "--", "..", ",,", "{{", "*", "^"]
        .into_iter()
        .find(|marker| url.ends_with(marker))
}

#[inline(never)]
fn wikidot_closed_wikilink_at(source: &str, start: usize) -> bool {
    let Some(rest) = source
        .get(start..)
        .and_then(|tail| tail.strip_prefix("[[["))
    else {
        return false;
    };
    let line = rest.split(['\r', '\n']).next().unwrap_or("");
    line.find("]]]").is_some_and(|close| close > 0)
}

fn strip_wikidot_url_punctuation(url: &mut Cow<'_, str>, trailing: &mut Vec<char>) {
    while let Some(last) = url.chars().next_back() {
        if !matches!(
            last,
            ',' | '*'
                | '-'
                | '}'
                | '{'
                | '.'
                | ';'
                | ':'
                | '!'
                | ')'
                | ']'
                | '>'
                | '^'
                | '`'
                | '|'
                | '#'
                | '\u{1b}'
                | '\u{7f}'
        ) && (last.is_ascii()
            || (last.is_whitespace()
                && !trailing.iter().any(|c| !c.is_ascii() && !c.is_whitespace())))
        {
            break;
        }
        trailing.push(last);
        let current = std::mem::take(url);
        *url = without_last_character(current);
    }
}

fn substitute_left_angle_pairs(value: &str) -> Cow<'_, str> {
    if !value.contains("<<") {
        return Cow::Borrowed(value);
    }
    let mut output = String::with_capacity(value.len());
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '<' && characters.peek() == Some(&'<') {
            characters.next();
            output.push(crate::preproc::typography::WIKIDOT_LEFT_GUILLEMET_SENTINEL);
        } else {
            output.push(character);
        }
    }
    Cow::Owned(output)
}

fn wikidot_angle_run_absorbed<'r, 't>(
    parser: &mut Parser<'r, 't>,
    source: &str,
    end: usize,
) -> bool
where
    'r: 't,
{
    if !source[end..].starts_with("[[")
        || !source[end + 2..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
    {
        return false;
    }
    parser.current().token == Token::LeftBlock && parser.current().span_start() == end
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum WikidotFollowingBlock {
    None,
    SuppressedInline,
    Boundary,
}

fn wikidot_following_block<'r, 't>(parser: &mut Parser<'r, 't>) -> WikidotFollowingBlock
where
    'r: 't,
{
    let state = parser.get_mutable_state();
    let mut probe = parser.clone();
    let outcome = match super::block::RULE_BLOCK.try_consume(&mut probe) {
        Ok(result) => {
            let suppressed = match &result.item {
                Elements::None => true,
                Elements::Single(element) => matches!(element, Element::Delayed(_)),
                Elements::Multiple(elements) => elements
                    .iter()
                    .all(|element| matches!(element, Element::Delayed(_))),
            };
            let boundary_after = matches!(
                probe.current().token,
                Token::Whitespace
                    | Token::InputEnd
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::RightBlock
                    | Token::RightLink
            );
            if suppressed && !boundary_after {
                WikidotFollowingBlock::SuppressedInline
            } else {
                WikidotFollowingBlock::Boundary
            }
        }
        Err(_) => WikidotFollowingBlock::None,
    };
    drop(probe);
    parser.reset_mutable_state(state);
    outcome
}

fn url_with_leading_host_control<'t>(raw: Cow<'t, str>) -> Cow<'t, str> {
    let Some(colon) = raw.find(':') else {
        return discard_wikidot_controls(raw);
    };
    let host = colon
        + 1
        + if raw[colon + 1..].starts_with("//") {
            2
        } else {
            0
        };
    let Some(control) = raw[host..]
        .chars()
        .next()
        .filter(|&ch| is_discarded_control(ch))
    else {
        return discard_wikidot_controls(raw);
    };
    let stripped = discard_wikidot_controls(raw.clone());
    let mut restored = String::with_capacity(stripped.len() + control.len_utf8());
    restored.push_str(&raw[..host]);
    restored.push(control);
    restored.push_str(&stripped[host..]);
    Cow::Owned(restored)
}

fn wikidot_pipe_precedes_raw<'r, 't>(parser: &mut Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let mut probe = parser.clone();
    if probe.step().is_err() {
        return false;
    }
    if !matches!(probe.current().token, Token::Raw | Token::LeftRaw) {
        return false;
    }
    super::raw::RULE_RAW.try_consume(&mut probe).is_ok()
}

fn bracketed_unlabeled_terminates_before_close(source: &str, start: usize) -> bool {
    let mut end = start;
    while let Some(character) = source[end..].chars().next() {
        if !matches!(character, '\u{0085}' | '\u{00a0}') {
            break;
        }
        end += character.len_utf8();
    }
    end > start && source[end..].starts_with(']') && !source[end..].starts_with("]]")
}

fn wikidot_wrapper_final_body_close(
    parser: &Parser<'_, '_>,
    source: &str,
    end: usize,
) -> bool {
    if !parser.settings().layout.legacy()
        || parser.current().token != Token::LeftBlockEnd
        || parser.current().span_start() != end
    {
        return false;
    }
    let Some(name) = source[end..].strip_prefix("[[/") else {
        return false;
    };
    let name = name.split(']').next().unwrap_or("").trim();
    (parser.in_wikidot_span_body() && name.eq_ignore_ascii_case("span"))
        || (parser.in_wikidot_anchor_body() && name.eq_ignore_ascii_case("a"))
        || (parser.in_wikidot_size_body() && name.eq_ignore_ascii_case("size"))
}

fn wikidot_literal_scored_closer_at<'r, 't>(
    parser: &Parser<'r, 't>,
    source: &str,
    end: usize,
) -> bool
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.current().token != Token::LeftBlockEnd
        || parser.current().span_start() != end
        || parser.at_body_end_boundary()
        || wikidot_wrapper_final_body_close(parser, source, end)
    {
        return false;
    }
    let Some(rest) = source[end..].strip_prefix("[[/") else {
        return false;
    };
    let Some((name, _)) = rest.split_once("]]") else {
        return false;
    };
    name.len() > 1
        && name.ends_with('_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[inline(never)]
fn wikidot_literal_unmatched_double_bracket_at<'r, 't>(
    parser: &mut Parser<'r, 't>,
    _source: &str,
    end: usize,
) -> bool
where
    'r: 't,
{
    if !parser.settings().layout.legacy()
        || parser.current().span_start() != end
        || parser.current().token != Token::LeftLink
    {
        return false;
    }
    let state = parser.get_mutable_state();
    let mut probe = parser.clone();
    let valid = super::link_triple::RULE_LINK_TRIPLE
        .try_consume(&mut probe)
        .is_ok();
    drop(probe);
    parser.reset_mutable_state(state);
    !valid
}

fn wikidot_url_bold_pair_closes(parser: &Parser<'_, '_>) -> bool {
    let mut probe = parser.clone();
    while probe.step().is_ok()
        && !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        )
    {
        if probe.current().token == Token::Bold {
            return true;
        }
    }
    false
}

fn wikidot_url_bracket_bold_pair_follows(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token != Token::RightBracket {
        return false;
    }
    let mut probe = parser.clone();
    probe.step().is_ok()
        && probe.current().token == Token::Bold
        && wikidot_url_bold_pair_closes(&probe)
}

fn wikidot_automatic_url_end(
    source: &str,
    mut end: usize,
    limit: usize,
    bracket_fallback: bool,
    bracket_pair_follows: bool,
    in_simple_table_cell: bool,
) -> usize {
    let bytes = source.as_bytes();
    while end < limit {
        let character = source[end..].chars().next().unwrap();
        if matches!(bytes[end], b'\n' | b'\r' | b' ' | b'\t' | b'"' | b'\'')
            || matches!(
                bytes[end],
                0x00..=0x08 | 0x0b..=0x0c | 0x0e..=0x1a | 0x1c..=0x1f
            )
            || crate::parsing::token::is_url_terminal_backslash(bytes, end)
            || (in_simple_table_cell && source[end..].starts_with("||"))
            || (!bracket_fallback
                && (source[end..].starts_with("[[")
                    || source[end..].starts_with("]]")
                    || wikidot_bibcite_starts_here(source, end)
                    || (source[end..].starts_with("||")
                        && !wikidot_pipe_run_continues(source, end))))
            || (bracket_pair_follows
                && source[end..].starts_with(']')
                && !source[end..].starts_with("]]"))
        {
            break;
        }
        end += character.len_utf8();
    }
    end
}

fn wikidot_bibcite_starts_here(source: &str, start: usize) -> bool {
    let rest = &source[start..];
    let Some(after_prefix) = rest.strip_prefix("((bibcite") else {
        return false;
    };
    let Some(first) = after_prefix.as_bytes().first() else {
        return false;
    };
    if !matches!(first, b' ' | b'\t') {
        return false;
    }
    let line_end = after_prefix
        .find(['\r', '\n'])
        .unwrap_or(after_prefix.len());
    let line = &after_prefix[..line_end];
    line.find("))")
        .is_some_and(|close| !line[..close].trim().is_empty())
}

fn wikidot_pipe_run_continues(source: &str, start: usize) -> bool {
    let bytes = source.as_bytes();
    let mut end = start;
    while bytes.get(end) == Some(&b'|') {
        end += 1;
    }
    let mut rest = source[end..].chars();
    let Some(character) = rest.next() else {
        return false;
    };
    if matches!(
        character,
        'A'..='Z' | 'a'..='z' | '0'..='9' | '%' | '/' | '?' | '=' | '&' | '~' | '_'
    ) || (character.is_whitespace() && !character.is_ascii_whitespace())
    {
        return true;
    }
    character == '-'
        && rest
            .next()
            .is_some_and(|next| next.is_whitespace() && !next.is_ascii_whitespace())
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming token as a URL");
    ok!(url_elements(parser)?)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn assert_url_rule(source: &str, layout: Layout, expected: Elements<'static>) {
        let tokenization = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("URL token should follow input start");
        let actual = RULE_URL
            .try_consume(&mut parser)
            .expect("URL rule should consume the URL")
            .item;
        assert_eq!(actual, expected);
    }

    #[test]
    fn wikidot_url_rule_fallthrough_when_bracket_run_cannot_be_absorbed() {
        // A bracket run with no URL-terminal byte is not absorbed: the
        // URL ends before it and the bracket stays as text, as the
        // reference renders it.
        assert_url_rule(
            "https://example.com/a[--- x]",
            Layout::Wikidot,
            Elements::Multiple(vec![link("https://example.com/a"), text!("[---")]),
        );
        // A comment inside the bracket run blocks the absorb scan, so the
        // rule falls through to token-by-token handling and the URL ends
        // at the comment, matching the reference render.
        assert_url_rule(
            "https://example.com/a[wikipedia:Test[!--x--] label]",
            Layout::Wikidot,
            link("https://example.com/a[wikipedia:Test").into(),
        );
    }

    fn link(url: &'static str) -> Element<'static> {
        Element::Link {
            ltype: LinkType::Direct,
            link: LinkLocation::Url(cow!(url)),
            label: LinkLabel::Url,
            target: None,
        }
    }

    #[test]
    fn wikidot_url_rule_splits_terminal_period_at_text_boundaries() {
        let expected =
            Elements::Multiple(vec![link("https://example.com/test"), text!(".")]);
        assert_url_rule(
            "https://example.com/test. next",
            Layout::Wikidot,
            expected.clone(),
        );
        assert_url_rule("https://example.com/test.", Layout::Wikidot, expected);
    }

    #[test]
    fn wikidot_url_rule_splits_terminal_period_before_line_break() {
        let expected = Elements::Multiple(vec![
            link("https://snippets.wikidot.com/code:collapsible-block-unleashed"),
            text!("."),
        ]);
        assert_url_rule(
            "https://snippets.wikidot.com/code:collapsible-block-unleashed.\n",
            Layout::Wikidot,
            expected,
        );
    }

    #[test]
    fn url_rule_keeps_other_periods_and_wikijump_behavior() {
        assert_url_rule(
            "https://example.com/a.b/c next",
            Layout::Wikidot,
            link("https://example.com/a.b/c").into(),
        );
        assert_url_rule(
            "https://example.com/test. next",
            Layout::Wikijump,
            link("https://example.com/test.").into(),
        );
    }

    #[test]
    fn wikidot_url_rule_extends_live_punctuation_and_stops_at_block_syntax() {
        assert_url_rule(
            "http://example.com/path|END next",
            Layout::Wikidot,
            link("http://example.com/path|END").into(),
        );
        assert_url_rule(
            "mailto:User@example.com|END next",
            Layout::Wikidot,
            link("mailto:User@example.com|END").into(),
        );

        let source = "https://example.com/video[[/embedvideo]]";
        let tokenization = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("URL token should follow input start");
        let actual = RULE_URL
            .try_consume(&mut parser)
            .expect("URL rule should stop before block syntax")
            .item;

        assert_eq!(actual, link("https://example.com/video").into());
        assert_eq!(parser.current().token, Token::LeftBlockEnd);
    }

    #[test]
    fn wikidot_url_rule_keeps_nbsp_inside_the_automatic_url() {
        assert_url_rule(
            "https://example.com/a.png\u{00a0}width= next",
            Layout::Wikidot,
            link("https://example.com/a.png\u{00a0}width=").into(),
        );
        assert_url_rule(
            "https://example.com/a.png\u{00a0}width= next",
            Layout::Wikijump,
            link("https://example.com/a.png").into(),
        );
        assert_url_rule(
            "https://example.com\u{00a0}]]",
            Layout::Wikidot,
            link("https://example.com").into(),
        );
    }

    #[test]
    fn wikidot_url_rule_keeps_live_unicode_spaces_inside_the_automatic_url() {
        for whitespace in [
            '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}',
            '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200a}',
            '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}',
        ] {
            let source = format!("https://example.com/a{whitespace}b next");
            let expected = format!("https://example.com/a{whitespace}b");
            let tokenization = crate::tokenize(&source);
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().expect("URL token should follow input start");
            let actual = RULE_URL
                .try_consume(&mut parser)
                .expect("URL rule should consume live Unicode URL whitespace")
                .item;
            assert_eq!(
                actual,
                Element::Link {
                    ltype: LinkType::Direct,
                    link: LinkLocation::Url(Cow::Owned(expected)),
                    label: LinkLabel::Url,
                    target: None,
                }
                .into(),
                "U+{:04X}",
                whitespace as u32,
            );
        }
    }

    #[test]
    fn wikidot_url_rule_stops_before_a_token_that_contains_a_url_delimiter() {
        let source = "https://example.com/\u{000b}\\\" next";
        let tokenization = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("URL token should follow input start");

        let actual = RULE_URL
            .try_consume(&mut parser)
            .expect("URL rule should stop before the escaped quote token")
            .item;

        assert_eq!(actual, link("https://example.com/").into());
        assert_eq!(parser.current().token, Token::EscapedDoubleQuote);
    }

    fn star_link(url: &'static str) -> Element<'static> {
        Element::Link {
            ltype: LinkType::Direct,
            link: LinkLocation::Url(cow!(url)),
            label: LinkLabel::Url,
            target: Some(AnchorTarget::NewTab),
        }
    }

    #[test]
    fn wikidot_url_rule_star_prefix_opens_in_a_new_tab() {
        assert_url_rule(
            "*https://example.com/new-tab-target",
            Layout::Wikidot,
            star_link("https://example.com/new-tab-target").into(),
        );
        assert_url_rule(
            "*https://example.com/new-tab-target",
            Layout::Wikijump,
            Elements::Multiple(vec![
                text!("*"),
                link("https://example.com/new-tab-target"),
            ]),
        );
    }

    #[test]
    fn wikidot_url_rule_splits_trailing_comma_and_stars() {
        assert_url_rule(
            "http://example.com/page, mid",
            Layout::Wikidot,
            Elements::Multiple(vec![link("http://example.com/page"), text!(",")]),
        );
        assert_url_rule(
            "http://example.com/b** end",
            Layout::Wikidot,
            Elements::Multiple(vec![link("http://example.com/b"), text!("**")]),
        );
        assert_url_rule(
            "http://example.com/a,b next",
            Layout::Wikidot,
            link("http://example.com/a,b").into(),
        );
    }

    #[test]
    fn wikidot_url_rule_stops_at_non_ascii_text() {
        assert_url_rule(
            "http://example.com/pg」 quoted",
            Layout::Wikidot,
            Elements::Multiple(vec![link("http://example.com/pg"), text!("」")]),
        );
        assert_url_rule(
            "http://example.com/pageです",
            Layout::Wikidot,
            Elements::Multiple(vec![link("http://example.com/page"), text!("です")]),
        );
    }

    #[test]
    fn wikidot_autolink_star_and_boundaries_render_like_live() {
        use crate::render::Render;

        let source = "star mid *http://example.com/star-mid x\n\nbold **http://example.com/b** end\n\nnot-a-link abchttp://example.com/pg here";
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(
            html.contains(
                "star mid <a href=\"http://example.com/star-mid\" target=\"_blank\">http://example.com/star-mid</a> x"
            ),
            "{html}",
        );
        assert!(
            html.contains(
                "bold *<a href=\"http://example.com/b\" target=\"_blank\">http://example.com/b</a>** end"
            ),
            "{html}",
        );
        assert!(
            html.contains("<p>not-a-link abchttp://example.com/pg here</p>"),
            "{html}",
        );
    }

    #[test]
    fn wikidot_url_rule_splits_trailing_dash_and_brace_runs() {
        assert_url_rule(
            "http://example.com/a-- next",
            Layout::Wikidot,
            Elements::Multiple(vec![link("http://example.com/a"), text!("--")]),
        );
        assert_url_rule(
            "http://example.com/a}}",
            Layout::Wikidot,
            Elements::Multiple(vec![link("http://example.com/a"), text!("}}")]),
        );
        assert_url_rule(
            "http://example.com/a-",
            Layout::Wikidot,
            Elements::Multiple(vec![link("http://example.com/a"), text!("-")]),
        );
        assert_url_rule(
            "http://example.com/a--b",
            Layout::Wikidot,
            link("http://example.com/a--b").into(),
        );
        assert_url_rule(
            "http://example.com/a-- next",
            Layout::Wikijump,
            link("http://example.com/a--").into(),
        );
        assert_url_rule(
            "http://example.com/a}}",
            Layout::Wikijump,
            link("http://example.com/a}}").into(),
        );
    }

    #[test]
    fn wikidot_autolink_recognizes_live_schemes() {
        use crate::render::Render;

        let source = "more-schemes gopher://example.com/g news://example.com/n mms://example.com/m end\n\ndescribed [gopher://example.com/g G] [news://example.com/n N] [mms://example.com/m M] end\n\nstar *gopher://example.com/g mid **news://example.com/n end";
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        for expected in [
            "<a href=\"gopher://example.com/g\">gopher://example.com/g</a>",
            "<a href=\"news://example.com/n\">news://example.com/n</a>",
            "<a href=\"mms://example.com/m\">mms://example.com/m</a>",
            "<a href=\"gopher://example.com/g\">G</a>",
            "<a href=\"news://example.com/n\">N</a>",
            "<a href=\"mms://example.com/m\">M</a>",
            "<a href=\"gopher://example.com/g\" target=\"_blank\">gopher://example.com/g</a>",
            "*<a href=\"news://example.com/n\" target=\"_blank\">news://example.com/n</a>",
        ] {
            assert!(html.contains(expected), "{expected} missing from {html}");
        }
    }

    #[test]
    fn wikidot_autolink_schemes_stay_literal_in_wikijump_layout() {
        use crate::render::Render;

        let source = "more-schemes gopher://example.com/g news://example.com/n mms://example.com/m end";
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert_eq!(
            html,
            "<p>more-schemes gopher:<em>example.com/g news:</em>example.com/n mms://example.com/m end</p>",
        );
    }

    #[test]
    fn wikidot_containers_close_over_urls_like_live() {
        use crate::render::Render;

        let source = "mono {{http://example.com/m}} end\n\nstrike --http://example.com/s-- end\n\nmono-text {{see http://example.com/m}} end\n\nstrike-text --see http://example.com/s-- end\n\nrun {{http://example.com/m}}}} end\n\ninternal --http://example.com/a--b-- end\n\nnoclose --http://example.com/a--b end\n\nbare http://example.com/a-- http://example.com/a}} http://example.com/a- end\n\nglued --http://example.com/s--tail {{http://example.com/m}}tail end";
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        for expected in [
            "<tt><a href=\"http://example.com/m\">http://example.com/m</a></tt>",
            "<span style=\"text-decoration: line-through;\"><a href=\"http://example.com/s\">http://example.com/s</a></span>",
            "<tt>see <a href=\"http://example.com/m\">http://example.com/m</a></tt>",
            "<span style=\"text-decoration: line-through;\">see <a href=\"http://example.com/s\">http://example.com/s</a></span>",
            "<tt><a href=\"http://example.com/m\">http://example.com/m</a>}}</tt>",
            "<span style=\"text-decoration: line-through;\"><a href=\"http://example.com/a--b\">http://example.com/a--b</a></span>",
            "&#8212;<a href=\"http://example.com/a--b\">http://example.com/a--b</a>",
            "<a href=\"http://example.com/a\">http://example.com/a</a>&#8212;",
            "<a href=\"http://example.com/a\">http://example.com/a</a>}}",
            "<a href=\"http://example.com/a\">http://example.com/a</a>-",
            "&#8212;<a href=\"http://example.com/s--tail\">http://example.com/s--tail</a>",
            "{{<a href=\"http://example.com/m}}tail\">http://example.com/m}}tail</a>",
        ] {
            assert!(html.contains(expected), "{expected} missing from {html}");
        }
    }

    #[test]
    fn wikidot_superscript_subscript_close_over_urls_like_live() {
        use crate::render::Render;

        let source = "sup ^^http://example.com/s^^ end\n\nsub ,,http://example.com/s,, end\n\ninternal ,,http://example.com/a,,b,, end\n\nrun ^^http://example.com/s^^^ end\n\nsplit ^^note http://example.com/s^^ tail^^ end\n\nperiod ^^http://example.com/s^^. end\n\nbefore ^^http://example.com/s.^^ end\n\nnoclose ^^http://example.com/s^^tail end\n\nmismatch ^^http://example.com/s,, end";
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        for expected in [
            "<sup><a href=\"http://example.com/s\">http://example.com/s</a></sup>",
            "<sub><a href=\"http://example.com/s\">http://example.com/s</a></sub>",
            "<sub><a href=\"http://example.com/a,,b\">http://example.com/a,,b</a></sub>",
            "<sup><a href=\"http://example.com/s\">http://example.com/s</a></sup>^",
            "<sup>note <a href=\"http://example.com/s\">http://example.com/s</a></sup> tail^^",
            "<sup><a href=\"http://example.com/s\">http://example.com/s</a></sup>.",
            "<sup><a href=\"http://example.com/s\">http://example.com/s</a>.</sup>",
            "^^<a href=\"http://example.com/s^^tail\">http://example.com/s^^tail</a>",
            "^^<a href=\"http://example.com/s\">http://example.com/s</a>,,",
        ] {
            assert!(html.contains(expected), "{expected} missing from {html}");
        }
    }

    #[test]
    fn wikidot_monospace_close_over_url_sheds_like_live() {
        use crate::render::Render;

        let source = "shed {{https://example.com/a}}. end\n\nsplit {{note https://example.com/a}} tail}} end\n\nbefore {{https://example.com/a.}} end\n\nrun {{https://example.com/a}}}} end\n\ndouble {{https://example.com/a}}!}} end\n\nspaced {{note https://example.com/a}} }} end\n\nnoclose {{https://example.com/a}. end";
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        for expected in [
            "<tt><a href=\"https://example.com/a\">https://example.com/a</a></tt>.",
            "<tt>note <a href=\"https://example.com/a\">https://example.com/a</a></tt> tail}}",
            "<tt><a href=\"https://example.com/a\">https://example.com/a</a>.</tt>",
            "<tt><a href=\"https://example.com/a\">https://example.com/a</a>}}</tt>",
            "<tt><a href=\"https://example.com/a\">https://example.com/a</a></tt>!}}",
            "<tt>note <a href=\"https://example.com/a\">https://example.com/a</a></tt> }}",
            "{{<a href=\"https://example.com/a\">https://example.com/a</a>}.",
        ] {
            assert!(html.contains(expected), "{expected} missing from {html}");
        }
    }

    #[test]
    fn wikidot_strikethrough_close_over_url_sheds_like_live() {
        use crate::render::Render;

        let source = "shed --https://example.com/a--. end\n\nbefore --https://example.com/a.-- end\n\nrun --https://example.com/a---. end\n\ndouble --https://example.com/a--.-- end\n\nopen ---https://example.com/a--. end\n\nsplit --note https://example.com/a-- tail-- end\n\nsplit-suffix --note https://example.com/a--. tail-- end\n\nsecond --https://example.com/a--. and --b-- end\n\nnoclose --https://example.com/a--tail end\n\npadded -- https://example.com/a--. end";
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        for expected in [
            "<span style=\"text-decoration: line-through;\"><a href=\"https://example.com/a\">https://example.com/a</a></span>.",
            "<span style=\"text-decoration: line-through;\"><a href=\"https://example.com/a\">https://example.com/a</a>.</span>",
            "<span style=\"text-decoration: line-through;\">note <a href=\"https://example.com/a\">https://example.com/a</a></span> tail&#8212;",
            "<span style=\"text-decoration: line-through;\">note <a href=\"https://example.com/a\">https://example.com/a</a></span>. tail&#8212;",
            "<span style=\"text-decoration: line-through;\">b</span>",
            "&#8212;<a href=\"https://example.com/a--tail\">https://example.com/a--tail</a>",
            "&#8212; <a href=\"https://example.com/a\">https://example.com/a</a>&#8212;.",
        ] {
            assert!(html.contains(expected), "{expected} missing from {html}");
        }

        assert!(
            html.contains(
                "<span style=\"text-decoration: line-through;\"><a href=\"https://example.com/a\">https://example.com/a</a></span>.&#8212;"
            ),
            "double-shed paragraph missing from {html}"
        );
        assert!(
            html.contains(
                "<span style=\"text-decoration: line-through;\">-<a href=\"https://example.com/a\">https://example.com/a</a></span>."
            ),
            "open-run paragraph missing from {html}"
        );
        assert!(
            html.contains(
                "<span style=\"text-decoration: line-through;\"><a href=\"https://example.com/a\">https://example.com/a</a></span>-."
            ),
            "run-suffix paragraph missing from {html}"
        );
    }

    #[test]
    fn wikidot_url_before_suppressed_inline_iftags_keeps_trailing_dash() {
        use crate::render::Render;

        let mut page_info = PageInfo::dummy();
        page_info.tags = vec![cow!("present")];
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let render_case = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{input:?}: {errors:#?}");
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        assert_eq!(
            render_case(
                "https://example.com/a-[[iftags +missing]]\nhidden\n[[/iftags]]-tail"
            ),
            "<p><a href=\"https://example.com/a--tail\">https://example.com/a--tail</a></p>",
        );
        assert_eq!(
            render_case("https://example.com/a-[[iftags +missing]]\nhidden\n[[/iftags]]"),
            "<p><a href=\"https://example.com/a\">https://example.com/a</a>-</p>",
        );
        let visible = render_case(
            "https://example.com/a-[[iftags +present]]\nvisible\n[[/iftags]]-tail",
        );
        assert!(
            visible
                .contains("<a href=\"https://example.com/a\">https://example.com/a</a>-"),
            "{visible}",
        );
        let footnote =
            render_case("http://example.com/a.png,[[footnote]]hi[[/footnote]]");
        assert!(
            footnote.contains(
                "<a href=\"http://example.com/a.png\">http://example.com/a.png</a>,<sup"
            ),
            "{footnote}",
        );
    }

    #[test]
    fn wikidot_simple_table_urls_stop_at_cell_separators() {
        use crate::render::Render;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let render_case = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        for (input, expected) in [
            (
                "||http://example.com/a||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a></td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "|| http://example.com/a||b ||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a></td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a||||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a></td>\n<td colspan=\"2\">b</td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a|b||c||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a|b\">http://example.com/a|b</a></td>\n<td>c</td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a|||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a></td>\n<td>|b</td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a></td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a||http://example.com/b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a></td>\n<td><a href=\"http://example.com/b\">http://example.com/b</a></td>\n</tr>\n</table>",
            ),
            (
                "||~ http://example.com/a||~ b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th><a href=\"http://example.com/a\">http://example.com/a</a></th>\n<th>b</th>\n</tr>\n</table>",
            ),
            (
                "||*http://example.com/a||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\" target=\"_blank\">http://example.com/a</a></td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a.||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a>.</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a.||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a>.</td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a\u{00a0}||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a>&nbsp;</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "||**http://example.com/a**||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>*<a href=\"http://example.com/a\" target=\"_blank\">http://example.com/a</a>**</td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "||http://example.com/a||b",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a></td>\n</tr>\n</table>",
            ),
            (
                "||gopher://example.com/a||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"gopher://example.com/a\">gopher://example.com/a</a></td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "||mailto:a@example.com||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"mailto:a@example.com\">mailto:a@example.com</a></td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "> ||http://example.com/a||b||",
                "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">http://example.com/a</a></td>\n<td>b</td>\n</tr>\n</table></blockquote>",
            ),
            (
                "http://example.com/a||b",
                "<p><a href=\"http://example.com/a||b\">http://example.com/a||b</a></p>",
            ),
            (
                "http://example.com/a|b",
                "<p><a href=\"http://example.com/a|b\">http://example.com/a|b</a></p>",
            ),
            (
                "http://example.com/a||",
                "<p><a href=\"http://example.com/a\">http://example.com/a</a>||</p>",
            ),
            (
                "http://example.com/a.||",
                "<p><a href=\"http://example.com/a\">http://example.com/a</a>.||</p>",
            ),
            (
                "[[table]]\n[[row]]\n[[cell]]\nhttp://example.com/a||b\n[[/cell]]\n[[/row]]\n[[/table]]",
                "<table>\n<tr>\n<td><a href=\"http://example.com/a||b\">http://example.com/a||b</a></td>\n</tr>\n</table>",
            ),
            (
                "||[http://example.com/a link]||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a\">link</a></td>\n<td>b</td>\n</tr>\n</table>",
            ),
            (
                "||[http://example.com/a|b link]||c||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"http://example.com/a|b\">link</a></td>\n<td>c</td>\n</tr>\n</table>",
            ),
            (
                "||[http://example.com/a||b link]||c||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>[<a href=\"http://example.com/a\">http://example.com/a</a></td>\n<td>b link]</td>\n<td>c</td>\n</tr>\n</table>",
            ),
            (
                "||[*http://example.com/a||b link]||c||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>[<a href=\"http://example.com/a\" target=\"_blank\">http://example.com/a</a></td>\n<td>b link]</td>\n<td>c</td>\n</tr>\n</table>",
            ),
            (
                "||[http://example.com/a]]||b||",
                "<table class=\"wiki-content-table\">\n<tr>\n<td>[<a href=\"http://example.com/a\">http://example.com/a</a>]]</td>\n<td>b</td>\n</tr>\n</table>",
            ),
        ] {
            assert_eq!(render_case(input), expected, "{input:?}");
        }
    }

    #[test]
    fn wikidot_autolink_inside_quoted_css_url_stops_before_closing_paren_and_semicolon() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source =
            r#"[[div style="background-image: url(https://example.com/a.png);"]]x[[/div]]"#
                .to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        use crate::render::Render;
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert_eq!(
            html,
            r#"<p>[[div style=&quot;background-image: url(<a href="https://example.com/a.png">https://example.com/a.png</a>);&quot;]]x[[/div]]</p>"#,
        );
    }

    #[test]
    fn wikidot_bare_url_preserves_mid_esc_and_percent_encodes_href() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        assert_eq!(
            render("http://example.com/a\u{1b}b"),
            "<p><a href=\"http://example.com/a%1Bb\">http://example.com/a\u{1b}b</a></p>",
        );
        assert_eq!(
            render("*http://example.com/a\u{1b}b"),
            "<p><a href=\"http://example.com/a%1Bb\" target=\"_blank\">http://example.com/a\u{1b}b</a></p>",
        );
        assert_eq!(
            render("http://example.com/a\u{1b}"),
            "<p><a href=\"http://example.com/a\">http://example.com/a</a>\u{1b}</p>",
        );
        assert_eq!(
            render("http://example.com/a\u{7f}b"),
            "<p><a href=\"http://example.com/a%7Fb\">http://example.com/a\u{7f}b</a></p>",
        );
        assert_eq!(
            render("http://example.com/ab"),
            "<p><a href=\"http://example.com/ab\">http://example.com/ab</a></p>",
        );
    }

    #[test]
    fn wikidot_bare_url_absorbs_unmatched_scored_closer_and_stops_at_real_closers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        for (name, source, expected) in [
            (
                "refcorr108::ak-061",
                "@<--http://x.com[[/SPAN_]]--",
                "<p>@&lt;<span style=\"text-decoration: line-through;\"><a href=\"http://x.com[[/SPAN_\">http://x.com[[/SPAN_</a>]]</span></p>",
            ),
            (
                "unmatched-scored-div-closer",
                "http://x.com[[/div_]]",
                "<p><a href=\"http://x.com[[/div_\">http://x.com[[/div_</a>]]</p>",
            ),
            (
                "control-real-span-closer",
                "[[span]]http://x.com[[/span]]",
                "<p><span><a href=\"http://x.com\">http://x.com</a></span></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_bare_url_stops_before_bibcite_and_trims_non_ascii() {
        use crate::render::Render;
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = "https://example.com/p\\\n日本語((bibcite k1))……".to_owned();
        crate::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert!(
            html.contains(r#"<a href="https://example.com/p">https://example.com/p</a>日本語<span class="error-inline">"#),
            "bare URL should stop before bibcite and trim trailing CJK: {html}"
        );
    }

    #[test]
    fn wikidot_bare_url_scans_unmatched_double_and_triple_brackets() {
        use crate::render::Render;
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };
        for (source, expected) in [
            (
                "(https://example.com/a)[[[#anc|lbl]]]",
                "<p>(<a href=\"https://example.com/a)[[[#anc|lbl\">https://example.com/a)[[[#anc|lbl</a>]]]</p>",
            ),
            (
                "https://example.com/a[[[#anc|lbl]]]",
                "<p><a href=\"https://example.com/a[[[#anc|lbl\">https://example.com/a[[[#anc|lbl</a>]]]</p>",
            ),
            (
                "https://example.com[[[|lbl]]]",
                "<p><a href=\"https://example.com[[[|lbl\">https://example.com[[[|lbl</a>]]]</p>",
            ),
            (
                "https://example.com[[[page]]]",
                "<p><a href=\"https://example.com\">https://example.com</a><a href=\"/page\">page</a></p>",
            ),
            (
                "(https://example.com/a)[[[page]]]",
                "<p>(<a href=\"https://example.com/a\">https://example.com/a</a>)<a href=\"/page\">page</a></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_url_strips_non_ascii_ws_and_sheds_before_closed_wikilink() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokenization = crate::tokenize(&text);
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
            render("https://example.com/a;--全角\u{3000}スペース"),
            "<p><a href=\"https://example.com/a\">https://example.com/a</a>;&#8212;全角\u{3000}スペース</p>"
        );
        assert_eq!(
            render("https://example.com/a(b)--[[[cat:page|Label]]]"),
            "<p><a href=\"https://example.com/a(b\">https://example.com/a(b</a>)&#8212;<a href=\"/cat:page\">Label</a></p>"
        );
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{GeneratedInput, GeneratedKind, InputSegment, SlotId};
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
    fn strict_url_helpers_cover_generated_comments_and_delimiters() {
        assert!(!strict_url_token_continues(">@", 0..2, Some('>')));
        assert!(!strict_url_token_continues("@@", 0..2, Some('@')));
        assert!(strict_url_token_continues("abc", 0..3, None));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x";
        let inputs = [InputSegment::generated(GeneratedInput {
            source_range: 0..0,
            id: SlotId::new(1),
            kind: GeneratedKind::TagLinks,
            occurrence: 0,
        })];
        let tokenization = crate::tokenizer::tokenize_delayed_segments(source, &inputs);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(strict_url_past_comments(&parser, source, 0, 0).is_none());

        let source = "http://x[!--";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Url, &source[0..8], 0..8),
            token(Token::LeftComment, &source[8..12], 8..12),
            token(Token::InputEnd, "", 12..12),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(strict_url_past_comments(&parser, source, 0, 8).is_none());

        assert!(wikidot_url_has_host("mailto:a@example.com"));
        assert!(!wikidot_url_has_host("mailto:"));
        assert!(wikidot_url_has_host("https://example.com"));
    }

    #[test]
    fn wikidot_scheme_helpers_cover_glued_and_wrapper_branches() {
        assert_eq!(glued_scheme_url_start("1http:/x", 0, 5), None);
        assert_eq!(glued_scheme_url_start("1http://x", 0, 5), Some(1));

        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let native = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("foo");
        let mut native_parser = Parser::new(&tokenization, &page_info, &native);
        native_parser.step().unwrap();
        assert!(wikidot_scheme_url(&mut native_parser).is_err());
        let mut legacy_parser = Parser::new(&tokenization, &page_info, &legacy);
        legacy_parser.step().unwrap();
        assert!(wikidot_scheme_url(&mut legacy_parser).is_err());

        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom =
            tokenization.with_tokens(vec![token(Token::GeneratedPageLink, "x", 0..1)]);
        let mut parser = Parser::new(&custom, &page_info, &legacy);
        assert!(
            wikidot_url_elements_rest(&mut parser, source, 0, 0, 1, false, Vec::new())
                .is_err()
        );
    }

    #[test]
    fn wikidot_url_elements_handle_code_tokens_and_rawold_stops() {
        let page_info = PageInfo::dummy();
        let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "a*http://x/``a``.";
        let end = source.len();
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::UrlStar, &source[1..end], 1..end),
            token(Token::InputEnd, &source[end..end], end..end),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &legacy);
        let elements = wikidot_url_elements(&mut parser)
            .expect("url with embedded code token should consume");
        assert!(matches!(elements, Elements::Multiple(list) if list.len() >= 3));

        let source = "``a``";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Other, "`", 0..1),
            token(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &legacy);
        let elements =
            wikidot_url_elements_rest(&mut parser, source, 0, 0, 0, true, Vec::new())
                .expect("starred rawold stop should return literal text");
        assert_eq!(elements, Elements::Single(text!("*")));
    }

    #[test]
    fn wikidot_url_strips_bibliography_markers_before_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "http://example.com/a...[[/bibliography]]";
        let url_end = source.find("[[/bibliography]]").unwrap();
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(
                Token::LeftBlockEnd,
                &source[url_end..],
                url_end..source.len(),
            ),
            token(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        parser.enter_wikidot_bibliography_body();
        let elements = wikidot_url_elements_rest(
            &mut parser,
            source,
            0,
            0,
            url_end,
            false,
            Vec::new(),
        )
        .expect("bibliography URL should consume");
        assert!(matches!(
            elements,
            Elements::Multiple(ref list)
                if matches!(list.first(), Some(Element::Link { .. }))
        ));
    }

    #[test]
    fn wikidot_url_helpers_cover_guards_and_terminal_control_restoration() {
        assert!(!wikidot_closed_wikilink_at("abc", 0));
        assert!(!wikidot_closed_wikilink_at("[[[]]", 0));
        assert!(wikidot_closed_wikilink_at("[[[x]]]", 0));

        assert_eq!(
            url_with_leading_host_control(cow!("abc\u{0001}")),
            cow!("abc"),
        );
        assert_eq!(
            url_with_leading_host_control(cow!("http://\u{0001}x")),
            cow!("http://\u{0001}x"),
        );

        assert!(!wikidot_bibcite_starts_here("((bibcite", 0));
        assert!(!wikidot_bibcite_starts_here("((bibcitex))", 0));
        assert!(wikidot_bibcite_starts_here("((bibcite x))", 0));
        assert!(!wikidot_bibcite_starts_here("plain", 0));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(!wikidot_pipe_precedes_raw(&mut parser));

        let source = "x";
        let tokenization = crate::tokenize(source);
        let custom =
            tokenization.with_tokens(vec![token(Token::LeftBlockEnd, "x", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!wikidot_wrapper_final_body_close(&parser, source, 0));
        assert!(!wikidot_literal_scored_closer_at(&parser, source, 0));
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
    fn url_elements_propagates_error_and_expands_star_and_scheme_multiple() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "http://x";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Url, source, 0..source.len()),
            token(Token::GeneratedPageLink, "", source.len()..source.len()),
            token(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        assert!(wikidot_url_elements(&mut parser).is_err());

        let source = "a*http://example.com/.";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::UrlStar, &source[1..], 1..source.len()),
            token(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let elements = wikidot_url_elements(&mut parser).unwrap();
        assert!(matches!(elements, Elements::Multiple(_)));

        let source = "http://x/.";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Url, source, 0..source.len()),
            token(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let fallback = wikidot_star_link_fallback(&mut parser)
            .expect("url fallback")
            .unwrap();
        assert!(matches!(fallback.item, Elements::Multiple(_)));

        for source in [
            "1http://example.com/.",
            "1http://example.com/--",
            "https://example.com/...",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = tree;
        }
    }

    #[test]
    fn url_href_tail_helpers_and_scheme_multiple_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "1http://x/.";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            token(Token::Identifier, &source[..5], 0..5),
            token(Token::Other, &source[5..], 5..source.len()),
            token(Token::InputEnd, "", source.len()..source.len()),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result = wikidot_scheme_url(&mut parser);
        assert!(result.is_ok());

        for source in [
            "href=\"https://example.com/a...\"",
            "href=\"https://example.com/a--\"",
            "https://example.com/a````",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = tree;
        }

        for source in [
            "href=\"https://example.com/a...\"",
            "href=\"https://example.com/a--\"",
        ] {
            let url_start = 6;
            let end = source.len() - 1;
            let tokenization = crate::tokenize(source).with_tokens(vec![
                token(Token::Other, &source[..url_start], 0..url_start),
                token(Token::Url, &source[url_start..end], url_start..end),
                token(Token::Other, &source[end..], end..source.len()),
                token(Token::InputEnd, "", source.len()..source.len()),
            ]);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < end {
                parser.step().unwrap();
            }
            let res = wikidot_url_elements_rest(
                &mut parser,
                source,
                url_start,
                url_start,
                end,
                false,
                Vec::new(),
            );
            assert!(res.is_ok(), "{source}: {res:?}");
        }
    }
}
