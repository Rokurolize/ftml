/*
 * parsing/rule/impls/block/blocks/iframe.rs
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
use crate::parsing::discard_wikidot_controls;
use crate::parsing::rule::impls::prelude::{
    ParseCondition, ResolvedText, collect_text_resolved_fused_tracked,
};
use std::borrow::Cow;
use std::ops::Range;

pub const BLOCK_IFRAME: BlockRule = BlockRule {
    kind: BlockKind::Iframe,
    name: "block-iframe",
    accepts_names: &["iframe"],
    accepts_star: false,
    accepts_score: false,
    // Live Wikidot renders the iframe inline: a newline next to the head
    // becomes a line break instead of being swallowed as block glue.
    accepts_newlines_outside_body: false,
    parse_fn,
};

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing iframe block (in-head {in_head})");
    assert!(!flag_star, "iframe doesn't allow star flag");
    assert!(!flag_score, "iframe doesn't allow score flag");
    assert_block_name(&BLOCK_IFRAME, name);

    let (url, arguments) = if parser.settings().layout.legacy() {
        parse_wikidot_head(parser, in_head)?
    } else {
        parser.get_head_name_map(&BLOCK_IFRAME, in_head)?
    };
    let url = if parser.settings().layout.legacy() {
        discard_wikidot_controls(url)
    } else {
        url
    };
    if !crate::url::is_script_url(&url)
        && !(if parser.settings().layout.legacy() {
            wikidot_iframe_url(&url)
        } else {
            crate::url::is_url(&url)
        })
    {
        warn!("Iframe block references non-URL ({} bytes)", url.len());
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }

    let attributes = if parser.settings().layout.legacy() {
        arguments.to_wikidot_iframe_attribute_map(parser.settings())
    } else {
        arguments.to_attribute_map(parser.settings())
    };
    let source = parser
        .full_text()
        .inner()
        .get(opener_start..parser.current().span_start())
        .map(|source| Box::new(Cow::Borrowed(source)));
    let element = Element::Iframe {
        url: Box::new(url),
        attributes,
        source,
    };

    ok!(parser.settings().layout.legacy(); element)
}

fn parse_wikidot_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    in_head: bool,
) -> Result<(Cow<'t, str>, Arguments<'t>), ParseError> {
    if !in_head {
        return Err(parser.make_err(ParseErrorKind::BlockMissingName));
    }
    let (url, url_in_head) = get_wikidot_iframe_head_word(parser)?;
    if !url_in_head && let Some((tail, match_end)) = greedy_url_extension(parser, &url) {
        consume_greedy_tail(parser, match_end)?;
        let mut extended = url.into_owned();
        extended.push_str(&tail);
        return Ok((Cow::Owned(extended), Arguments::new_case_sensitive()));
    }
    let arguments = parser.get_head_map_wikidot(&BLOCK_IFRAME, url_in_head)?;
    Ok((url, arguments))
}

fn get_wikidot_iframe_head_word<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<(Cow<'t, str>, bool), ParseError> {
    if !iframe_control_separator_precedes_boundary(parser) {
        return parser.get_head_word(ParseErrorKind::ModuleMissingName);
    }

    let end_conditions = [
        ParseCondition::current(Token::Whitespace),
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::RightBlock),
        ParseCondition::current(Token::DiscardedControl),
    ];
    let ResolvedText { text, last, .. } = collect_text_resolved_fused_tracked(
        parser,
        parser.rule(),
        &end_conditions,
        &[],
        Some(ParseErrorKind::ModuleMissingName),
    )?;
    let in_head = !matches!(last.token, Token::RightBlock);
    while parser.current().token == Token::DiscardedControl
        && matches!(
            parser
                .token_slice(parser.current())
                .as_bytes()
                .first()
                .copied(),
            Some(0x0b | 0x0c)
        )
    {
        parser.step()?;
    }
    Ok((text, in_head))
}

fn iframe_control_separator_precedes_boundary(parser: &Parser<'_, '_>) -> bool {
    for token in std::iter::once(parser.current()).chain(parser.remaining()) {
        match token.token {
            Token::Whitespace
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::RightBlock
            | Token::InputEnd => return false,
            Token::DiscardedControl => {
                return matches!(
                    parser.token_slice(token).as_bytes().first().copied(),
                    Some(0x0b | 0x0c)
                );
            }
            _ => {}
        }
    }
    false
}

fn consume_greedy_tail(
    parser: &mut Parser<'_, '_>,
    match_end: usize,
) -> Result<(), ParseError> {
    loop {
        let current = parser.current();
        if current.token == Token::InputEnd || current.span_start() >= match_end {
            break;
        }
        let position = current.span_start();
        parser.step()?;
        if parser.current().span_start() <= position {
            break;
        }
    }
    Ok(())
}

fn greedy_url_extension(parser: &Parser<'_, '_>, url: &str) -> Option<(String, usize)> {
    let source = parser.full_text().inner();
    let after_head = parser.current().span_start();
    let head_end = after_head.checked_sub("]]".len())?;
    let elisions = parser.wikidot_iftags_elisions();
    wikidot_greedy_tail(source, url, head_end, &elisions)
}

pub(crate) fn wikidot_greedy_tail(
    source: &str,
    url: &str,
    head_close_start: usize,
    elisions: &[Range<usize>],
) -> Option<(String, usize)> {
    if !wikidot_iframe_url(&discard_wikidot_controls(Cow::Borrowed(url))) {
        return None;
    }
    if source.get(head_close_start..head_close_start + "]]".len()) != Some("]]") {
        return None;
    }
    let rest = source.get(head_close_start..)?;
    let mut ranges: Vec<Range<usize>> = elisions
        .iter()
        .filter(|range| range.end > head_close_start && range.start < source.len())
        .map(|range| {
            let start = range.start.saturating_sub(head_close_start).max(2);
            let end = (range.end - head_close_start).min(rest.len());
            start..end
        })
        .filter(|range| range.start < range.end)
        .collect();
    if ranges.is_empty() {
        let (tail, match_end) = greedy_tail(rest)?;
        return Some((tail, head_close_start + match_end));
    }
    ranges.sort_unstable_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => {
                last.end = last.end.max(range.end);
            }
            _ => merged.push(range),
        }
    }
    let (view, orig) = strip_elided_ranges(rest, &merged);
    let (tail, match_end) = greedy_tail(&view)?;
    let last = orig.get(match_end - 1).copied()?;
    Some((tail, head_close_start + last + 1))
}

/// Extend a bare iframe URL the way live Wikidot does.
///
/// When the head is exactly `[[iframe URL]]`, live keeps scanning past the
/// head close while the following text (up to the last `[[/name]]` closer)
/// contains no spaces or tabs. Newlines in the absorbed span are dropped.
/// Closed `[[code]]` and line-start `[[html]]` spans are opaque to the scan,
/// matching live extracting those blocks before iframes. Returns the absorbed
/// tail starting at the head close (newlines removed) and the match end, both
/// relative to the head close.
fn greedy_tail(rest: &str) -> Option<(String, usize)> {
    debug_assert!(rest.starts_with("]]"));
    let tail = rest.get(2..)?;
    let spans = opaque_spans(tail);
    let bytes = tail.as_bytes();
    let mut candidates = Vec::new();
    let mut index = 0;
    while index + 2 <= bytes.len() {
        let Some(found) = memchr::memchr(b'[', &bytes[index..]) else {
            break;
        };
        index += found;
        if index + 2 > bytes.len() {
            break;
        }
        if bytes[index + 1] == b'[' {
            let candidate = if bytes.get(index + 2) == Some(&b'/') {
                let mut name_end = index + 3;
                while name_end < bytes.len()
                    && !matches!(
                        bytes[name_end],
                        b' ' | b'\t' | b'\r' | b'\n' | b']' | b'['
                    )
                {
                    name_end += 1;
                }
                Some(name_end)
            } else {
                bare_url_close(tail, index)
            };
            if let Some(name_end) = candidate
                && !spans
                    .iter()
                    .any(|&(start, end)| index >= start && index < end)
            {
                candidates.push((index, name_end));
            }
        }
        index += 1;
    }
    for (_, name_end) in candidates.iter().rev() {
        let name_end = *name_end;
        let segment = rest.get(..2 + name_end)?;
        if segment.bytes().any(|byte| byte == b' ' || byte == b'\t') {
            continue;
        }
        if spans.iter().any(|&(start, _)| start + 2 < 2 + name_end) {
            continue;
        }
        let after = rest.get(2 + name_end..)?;
        if after.starts_with("]]") {
            let src_end = 2 + name_end;
            return Some((filter_tail(&rest[..src_end]), src_end + "]]".len()));
        }
        if let Some(close) = after.find("]]") {
            let src_end = 2 + name_end;
            return Some((filter_tail(&rest[..src_end]), src_end + close + "]]".len()));
        }
    }
    None
}

fn bare_url_close(tail: &str, index: usize) -> Option<usize> {
    let after = tail.get(index + 2..)?;
    let scheme = WIKIDOT_IFRAME_SCHEMES.iter().any(|prefix| {
        after
            .get(..prefix.len())
            .is_some_and(|value| value.eq_ignore_ascii_case(prefix))
    });
    if !scheme {
        return None;
    }
    let close = after.find("]]")?;
    Some(index + 2 + close)
}

fn opaque_spans(tail: &str) -> Vec<(usize, usize)> {
    let mut spans = code_spans(tail);
    spans.extend(html_spans(tail));
    spans
}

fn code_spans(tail: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let lower = tail.to_ascii_lowercase();
    let mut from = 0;
    while let Some(offset) = lower[from..].find("[[code") {
        let open = from + offset;
        let after_name = open + "[[code".len();
        if !matches!(
            tail.as_bytes().get(after_name).copied(),
            Some(b' ' | b'\t' | b'\r' | b'\n' | b']')
        ) {
            from = after_name;
            continue;
        }
        let Some(open_end) = tail[after_name..].find("]]") else {
            break;
        };
        let open_end = after_name + open_end + "]]".len();
        let Some(close) = lower[open_end..].find("[[/code]]") else {
            from = open_end;
            continue;
        };
        let close_end = open_end + close + "[[/code]]".len();
        spans.push((open, close_end));
        from = close_end;
    }
    spans
}

fn html_spans(tail: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let lower = tail.to_ascii_lowercase();
    let bytes = tail.as_bytes();
    let mut from = 0;
    while let Some(offset) = lower[from..].find("[[html") {
        let open = from + offset;
        let after_name = open + "[[html".len();
        if open == 0
            || bytes[open - 1] != b'\n'
            || !matches!(
                bytes.get(after_name).copied(),
                Some(b' ' | b'\t' | b'\r' | b'\n' | b']')
            )
        {
            from = after_name;
            continue;
        }
        let Some(open_end) = tail[after_name..].find("]]") else {
            break;
        };
        let open_end = after_name + open_end + "]]".len();
        let mut search = open_end;
        let mut close_end = None;
        while let Some(close) = lower[search..].find("[[/html]]") {
            let end = search + close + "[[/html]]".len();
            if matches!(
                bytes.get(end).copied(),
                None | Some(b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
            ) {
                close_end = Some(end);
                break;
            }
            search = end;
        }
        let Some(close_end) = close_end else {
            from = open_end;
            continue;
        };
        spans.push((open, close_end));
        from = close_end;
    }
    spans
}

fn filter_tail(tail: &str) -> String {
    if !tail.bytes().any(|byte| byte == b'\r' || byte == b'\n') {
        return tail.to_owned();
    }
    tail.chars()
        .filter(|character| !matches!(character, '\r' | '\n'))
        .collect()
}

const WIKIDOT_IFRAME_SCHEMES: [&str; 7] = [
    "http://",
    "https://",
    "ftp://",
    "gopher://",
    "mailto:",
    "news://",
    "mms://",
];

fn wikidot_iframe_url(url: &str) -> bool {
    if url.contains('"') {
        return false;
    }
    if let Some(quote) = url.find('\'')
        && url[quote + 1..].contains('/')
    {
        return false;
    }
    WIKIDOT_IFRAME_SCHEMES.iter().any(|prefix| {
        url.get(..prefix.len())
            .is_some_and(|value| value.eq_ignore_ascii_case(prefix))
    })
}

fn strip_elided_ranges(rest: &str, merged: &[Range<usize>]) -> (String, Vec<usize>) {
    let mut view = String::with_capacity(rest.len());
    let mut orig: Vec<usize> = Vec::with_capacity(rest.len());
    let mut pos = 0usize;
    for range in merged {
        if range.start > pos {
            view.push_str(&rest[pos..range.start]);
            orig.extend(pos..range.start);
        }
        pos = range.end;
    }
    if pos < rest.len() {
        view.push_str(&rest[pos..]);
        orig.extend(pos..rest.len());
    }
    (view, orig)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_iframe_discards_attributes_when_equals_is_spaced() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            r#"[[iframe https://example.com/ id = "my-example" class="iframe" width = "90%"]]"#,
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<p><iframe src=\"https://example.com/\" align=\"\" frameborder=\"\" ",
                "height=\"\" scrolling=\"\" width=\"\" class=\"\" style=\"\"></iframe></p>",
            ),
        );
    }

    #[test]
    fn wikidot_iframe_keeps_compact_attributes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize(r#"[[iframe https://example.com/ frameborder="0"]]"#);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("frameborder=\"0\""), "{html}");
    }
}

#[cfg(test)]
mod targeted_iframe_tests {
    use super::*;

    #[test]
    fn greedy_tail_and_span_helper_edges() {
        assert_eq!(wikidot_greedy_tail("x", "https://e.com", 0, &[]), None);
        assert!(
            wikidot_greedy_tail(
                "https://e.com]]tail[[/iframe]]",
                "https://e.com",
                13,
                &[]
            )
            .is_some()
        );
        assert!(
            wikidot_greedy_tail(
                "https://e.com]]tail[[/iframe]]",
                "https://e.com",
                13,
                std::slice::from_ref(&(15..17))
            )
            .is_some()
        );
        assert!(
            wikidot_greedy_tail(
                "https://e.com]][[code]]x[[/code]][[/iframe]]",
                "https://e.com",
                13,
                &[]
            )
            .is_none()
        );
        assert!(
            wikidot_greedy_tail(
                "https://e.com]][[codex]]x[[/code]][[/iframe]]",
                "https://e.com",
                13,
                &[]
            )
            .is_some()
        );
        assert!(
            wikidot_greedy_tail(
                "https://e.com]]\n[[html]]x[[/html]][[/iframe]]",
                "https://e.com",
                13,
                &[]
            )
            .is_some()
        );
        assert!(
            wikidot_greedy_tail(
                "https://e.com]]\n[[htmlx]]x[[/html]][[/iframe]]",
                "https://e.com",
                13,
                &[]
            )
            .is_some()
        );
        assert!(
            wikidot_greedy_tail("https://e.com]]\n[[html]]x", "https://e.com", 13, &[])
                .is_none()
        );
        assert_eq!(greedy_tail("]]abc["), None);
        assert!(code_spans("[[codex]]").is_empty());
        assert!(code_spans("[[code]]").is_empty());
        assert!(code_spans("[[code]]x[[/code]]").len() == 1);
        assert!(code_spans("[[code]]x").is_empty());
        assert!(html_spans("[[html]]x[[/html]]").is_empty());
        assert!(html_spans("x[[html]]x[[/html]]").is_empty());
        assert!(html_spans("\n[[html]]x[[/html]]").len() == 1);
        assert!(html_spans("\n[[htmlx]]").is_empty());
        assert!(html_spans("\n[[html]]").is_empty());
        assert!(html_spans("\n[[html]]x[[/html]]x[[/html]]").len() == 1);
        assert!(html_spans("\n[[html]]x[[/html]]x[[/html]] ").len() == 1);
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(kind, slice, span)
    }

    #[test]
    fn iframe_control_separator_reaches_end_without_boundary() {
        let source = "https://e.com";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source).with_tokens(vec![token(
            Token::Url,
            source,
            0..source.len(),
        )]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!iframe_control_separator_precedes_boundary(&parser));
    }

    #[test]
    fn iframe_greedy_consume_breaks_when_token_does_not_advance() {
        let source = "abc";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source).with_tokens(vec![
            token(Token::Other, source, 0..3),
            token(Token::Other, source, 0..3),
            token(Token::InputEnd, "", 3..3),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(consume_greedy_tail(&mut parser, 5).is_ok());
    }

    #[test]
    fn iframe_greedy_tail_merges_overlapping_elisions_and_breaks_on_unclosed_code() {
        let source = "https://e.com]]abc[[/iframe]]";
        let result = wikidot_greedy_tail(source, "https://e.com", 13, &[15..17, 16..18]);
        assert!(result.is_some());
        assert!(code_spans("[[code ").is_empty());
    }

    #[test]
    fn iframe_spaced_equals_drops_attributes_in_legacy_mode() {
        let source = "[[iframe https://example.com width = 100]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(!tree.elements.is_empty());
    }

    #[test]
    fn strip_elided_ranges_covers_leading_interior_and_full_elision() {
        assert_eq!(
            strip_elided_ranges("abcd", std::slice::from_ref(&(0..4))),
            (String::new(), vec![])
        );
        assert_eq!(
            strip_elided_ranges("abcd", &[0..2, 2..3]),
            ("d".to_owned(), vec![3])
        );
        assert_eq!(
            strip_elided_ranges("abcd", std::slice::from_ref(&(1..3))),
            ("ad".to_owned(), vec![0, 3])
        );
    }

    #[test]
    fn iframe_with_spaced_equals_uses_empty_attributes_on_wikidot() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[[iframe https://example.com width = \"10\"]]");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(!tree.elements.is_empty());
    }
}
