/*
 * parsing/rule/impls/rawold.rs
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
use crate::tree::PartialElement;
use std::borrow::Cow;

pub const RULE_RAWOLD: Rule = Rule {
    name: "rawold",
    position: LineRequirement::Any,
    try_consume_fn,
};

pub(crate) fn wikidot_code_token_body_end(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if start > 0 && bytes.get(start - 1) == Some(&b'`') {
        return None;
    }
    if bytes.get(start + 1) != Some(&b'`') {
        return None;
    }

    let raw_escapes = if source.contains("@<") || source.contains("@@") {
        crate::wikidot_raw_escape::raw_escapes(source)
    } else {
        Vec::new()
    };
    let in_raw_escape = |pos: usize| {
        raw_escapes
            .iter()
            .any(|range| pos >= range.start && pos < range.end)
    };
    if in_raw_escape(start) || in_raw_escape(start + 1) {
        return None;
    }

    let body_start = start + 2;
    let mut cursor = body_start;
    while let Some(offset) = source.get(cursor..).and_then(|rest| rest.find("``")) {
        let body_end = cursor + offset;
        if in_raw_escape(body_end) || in_raw_escape(body_end + 1) {
            cursor = body_end + 1;
            continue;
        }
        let body = &source[body_start..body_end];
        let body_prefix = body
            .char_indices()
            .next_back()
            .map_or("", |(idx, _)| &body[..idx]);
        if body_prefix
            .chars()
            .any(|c| matches!(c, '\'' | '\u{2018}' | '\u{2019}'))
            || (source[..start].ends_with('\u{201c}') && body.contains('\u{201d}'))
        {
            return None;
        }
        if !body.is_empty() && !body.ends_with('`') {
            return Some(body_end);
        }
        cursor = body_end + 1;
    }
    None
}

pub(crate) fn wikidot_code_token_at(source: &str, start: usize) -> bool {
    wikidot_code_token_body_end(source, start).is_some()
}

pub(crate) fn wikidot_code_token_end(source: &str, start: usize) -> Option<usize> {
    wikidot_code_token_body_end(source, start).map(|body_end| body_end + 2)
}

pub(crate) fn wikidot_code_token_contains(source: &str, position: usize) -> bool {
    let bytes = source.as_bytes();
    (0..source.len().min(position)).any(|start| {
        bytes[start] == b'`'
            && wikidot_code_token_body_end(source, start)
                .is_some_and(|body_end| position < body_end + 2)
    })
}

pub(crate) fn contains_wikidot_code_token(value: &str) -> bool {
    let bytes = value.as_bytes();
    (0..bytes.len())
        .any(|start| bytes[start] == b'`' && wikidot_code_token_at(value, start))
}

pub(crate) fn backtick_starts_rawold(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }

    wikidot_code_token_at(parser.full_text().inner(), parser.current().span_start())
}

pub(crate) fn wikidot_rawold_tail_elements<'r, 't>(
    parser: &Parser<'r, 't>,
    tail: &'t str,
) -> Vec<Element<'t>>
where
    'r: 't,
{
    let tokenization = crate::tokenize(tail);
    let (tree, _errors) =
        crate::parse(&tokenization, parser.page_info(), parser.settings()).into();
    let owned = tree.to_owned();
    let mut elements = Vec::new();
    for element in owned.elements {
        match element {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                elements.extend(Vec::<Element<'static>>::from(container));
            }
            other => elements.push(other),
        }
    }
    elements
}

fn wikidot_rawold_body_without_code_blocks(body: &str) -> Option<String> {
    if !body.contains("[[") {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut output = String::with_capacity(body.len());
    let mut cursor = 0;
    let mut removed = false;
    while let Some(relative) = lower[cursor..].find("\n[[code") {
        let newline = cursor + relative;
        let code_start = newline + 1;
        let after_name = code_start + 6;
        if !matches!(bytes.get(after_name), Some(b']' | b' ' | b'\t')) {
            output.push_str(&body[cursor..after_name]);
            cursor = after_name;
            continue;
        }
        let Some(head_relative) = lower[after_name..].find("]]") else {
            break;
        };
        let head_end = after_name + head_relative + 2;
        let Some(close_relative) = lower[head_end..].find("\n[[/code") else {
            break;
        };
        let close_newline = head_end + close_relative;
        let close_name_end = close_newline + 1 + 7;
        if !matches!(bytes.get(close_name_end), Some(b']' | b' ' | b'\t')) {
            output.push_str(&body[cursor..close_name_end]);
            cursor = close_name_end;
            continue;
        }
        let Some(close_head_relative) = lower[close_name_end..].find("]]") else {
            break;
        };
        let close_end = close_name_end + close_head_relative + 2;
        output.push_str(&body[cursor..newline]);
        cursor = close_end;
        removed = true;
    }
    if !removed {
        return None;
    }
    output.push_str(&body[cursor..]);
    Some(output)
}

fn normalize_wikidot_rawold_newlines(body: &str) -> Cow<'_, str> {
    if !body.contains(['\n', '\r']) {
        return Cow::Borrowed(body);
    }
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        if matches!(ch, ' ' | '\t' | '\r' | '\n') {
            let mut run = String::new();
            let mut has_newline = matches!(ch, '\r' | '\n');
            run.push(ch);
            while let Some(&next) = chars.peek() {
                if matches!(next, ' ' | '\t' | '\r' | '\n') {
                    if matches!(next, '\r' | '\n') {
                        has_newline = true;
                    }
                    run.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if has_newline {
                out.push(' ');
            } else {
                out.push_str(&run);
            }
        } else {
            out.push(ch);
        }
    }
    Cow::Owned(out)
}

fn trim_at_wikidot_line_item_edges<'a>(
    parser: &Parser<'_, '_>,
    body: &'a str,
    opener: usize,
    end: usize,
) -> &'a str {
    if !parser.in_wikidot_single_line_content() {
        return body;
    }
    let source = parser.full_text().inner();
    let marker = &source[parser.source_line_start_at(opener)..opener];
    let after = source[end..].trim_start_matches(' ');
    let body = if marker
        .bytes()
        .all(|byte| matches!(byte, b'>' | b' ' | b'*' | b'#' | b'+'))
    {
        body.trim_start_matches(' ')
    } else {
        body
    };
    if after.is_empty() || after.starts_with('\n') {
        body.trim_end_matches(' ')
    } else {
        body
    }
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if !backtick_starts_rawold(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let opener = parser.current().span_start();
    let body_start = opener + 2;
    let body_end = wikidot_code_token_body_end(source, opener)
        .expect("rawold opener check found a closing token");
    let body = &source[body_start..body_end];
    let end = body_end + 2;
    let mut tail_elements: Vec<Element<'t>> = Vec::new();
    while parser.current().span_start() < end {
        if parser.current().token == Token::InputEnd {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let current = parser.current().clone();
        if current.span_start() < end && end < current.span_end() {
            let tail = &source[end..current.span_end()];
            let straddling_token = current.token;
            parser.step()?;
            if matches!(straddling_token, Token::Url | Token::UrlStar) {
                tail_elements = wikidot_rawold_tail_elements(parser, tail);
            } else {
                tail_elements.extend(
                    (!tail.is_empty())
                        .then(|| Element::Text(Cow::Owned(tail.to_owned()))),
                );
            }
            break;
        }
        parser.step()?;
    }
    let filtered_body;
    let body: &str = match wikidot_rawold_body_without_code_blocks(body) {
        Some(filtered) => {
            filtered_body = filtered;
            &filtered_body
        }
        None => body,
    };
    if body.trim().is_empty() {
        return ok!(Elements::None);
    }
    if !crate::wikidot_raw_escape::raw_escapes(body).is_empty() {
        return ok!(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
    }
    let normalized = normalize_wikidot_rawold_newlines(body);
    let normalized = trim_at_wikidot_line_item_edges(parser, &normalized, opener, end);
    let trimmed = normalized.trim_end_matches(' ');
    let trailing_spaces = normalized.len() - trimmed.len();
    let opaque_body = matches!(trimmed, "**" | "//" | "__" | "^^" | ",," | "{{")
        || (!trimmed.is_empty() && trimmed.bytes().all(|byte| byte == b'-'))
        || trimmed.contains("...")
        || trimmed.contains(". . .")
        || trimmed.contains('\u{a0}')
        || !crate::preproc::typography::wikidot_nbsp_space_positions(trimmed).is_empty();
    let text = Cow::Owned(trimmed.to_owned());
    let main_element = if opaque_body {
        Element::LiteralText(text)
    } else {
        Element::Text(text)
    };
    if trailing_spaces == 0 && tail_elements.is_empty() {
        ok!(main_element)
    } else {
        let mut elements = Vec::with_capacity(1 + trailing_spaces + tail_elements.len());
        elements.push(main_element);
        for _ in 0..trailing_spaces {
            elements.push(Element::Text(Cow::Borrowed(" ")));
        }
        elements.extend(tail_elements);
        ok!(Elements::Multiple(elements))
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn raw_escapes_take_precedence_over_rawold_and_whitespace_body_renders_empty() {
        assert_eq!(wikidot_code_token_body_end("``@<``>@", 0), None);
        assert_eq!(wikidot_code_token_body_end("``@@``@@", 0), None);
        assert_eq!(
            render_wikidot("``@<``>@"),
            "<p>``<span style=\"white-space: pre-wrap;\">``</span></p>"
        );
        assert_eq!(
            render_wikidot("``@@``@@"),
            "<p>``<span style=\"white-space: pre-wrap;\">``</span></p>"
        );
        assert_eq!(render_wikidot("`` ``"), "");
        assert_eq!(render_wikidot("``  ``"), "");
    }

    /// Live-pinned against P5 (`p5-opaque-audit-20261208-135353-b3e40dfd`, rev 0 / 1548881482):
    /// `p28_rawold_triple_multiline`, `p29_rawold_nbsp_edge`, and `p30_rawold_basic_apos`.
    #[test]
    fn rawold_matches_p5_live_pins_for_smart_quotes_nbsp_trailing_space_and_newline() {
        assert_eq!(
            render_wikidot(
                "``**not bold** <tag> & \"q\"`` and ``it's **bold**`` and ````"
            ),
            "<p>**not bold** &lt;tag&gt; &amp; &quot;q&quot; and &#8216;`it&#8217;s <strong>bold</strong> and ``</p>",
        );
        assert_eq!(
            render_wikidot("``a & b &amp; c\u{a0}d`` and ``a` ``"),
            "<p>a &amp; b &amp;amp; c&nbsp;d and a`</p>",
        );
        assert_eq!(render_wikidot("``a` ``tail"), "<p>a` tail</p>",);
        assert_eq!(
            render_wikidot("```**triple**``` and ``line1\nline2``"),
            "<p>`**triple**` and line1 line2</p>",
        );
    }
}

#[cfg(test)]
mod targeted_rawold_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn rawold_tail_and_code_block_filter_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("`x`");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let tail = wikidot_rawold_tail_elements(&parser, "[[div]]x[[/div]]");
        assert!(!tail.is_empty());
        let tail = wikidot_rawold_tail_elements(&parser, "x **bold**");
        assert!(!tail.is_empty());
        assert_eq!(wikidot_rawold_body_without_code_blocks("plain"), None);
        assert_eq!(
            wikidot_rawold_body_without_code_blocks("[[code]]x[[/code]]"),
            None
        );
        assert_eq!(
            wikidot_rawold_body_without_code_blocks("a\n[[code]]x\n[[/code]]\nb"),
            Some("a\nb".to_owned())
        );
        assert_eq!(
            wikidot_rawold_body_without_code_blocks(
                "a\n[[codex]]b\n[[/codex]]\nc\n[[code]]x\n[[/code]]\n"
            ),
            Some("a\n[[codex]]b\n[[/codex]]\nc\n".to_owned())
        );
        assert_eq!(
            wikidot_rawold_body_without_code_blocks("a\n[[code]]x\n[[/codex]]\n"),
            None
        );
        assert_eq!(
            wikidot_rawold_body_without_code_blocks("a\n[[code]]x\n[[/code"),
            None
        );
        let tokenization = crate::tokenize("``x``tail");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let result = RULE_RAWOLD.try_consume(&mut parser);
        assert!(result.is_ok());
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
    fn rawold_body_filter_covers_invalid_code_names_and_missing_heads() {
        assert_eq!(
            wikidot_rawold_body_without_code_blocks("\n[[codex]]body"),
            None,
        );
        assert_eq!(
            wikidot_rawold_body_without_code_blocks("\n[[code]]x\n[[/codex]]"),
            None,
        );
        assert_eq!(
            wikidot_rawold_body_without_code_blocks("\n[[code]]x\n[[/code "),
            None,
        );
        assert_eq!(
            wikidot_rawold_body_without_code_blocks("\n[[code]]x\n[[/code]]\n"),
            Some("\n".to_owned()),
        );
    }

    #[test]
    fn rawold_tail_elements_keep_non_paragraph_elements() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("tail");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let elements = wikidot_rawold_tail_elements(&parser, "tail");
        assert_eq!(elements, vec![Element::Text(cow!("tail"))]);
    }

    #[test]
    fn rawold_try_consume_handles_input_end_and_straddling_tail_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "``abc``";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![
            token(Token::Other, &source[0..2], 0..2),
            token(Token::InputEnd, &source[6..6], 6..6),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_fn(&mut parser);
        assert!(matches!(
            result,
            Err(error) if error.kind() == ParseErrorKind::RuleFailed
        ));

        let source = "``abc``tail";
        for kind in [Token::Other, Token::Url] {
            let tokenization = crate::tokenize(source);
            let custom = tokenization.with_tokens(vec![
                token(Token::Other, &source[0..2], 0..2),
                token(kind, &source[2..11], 2..11),
                token(Token::InputEnd, &source[11..11], 11..11),
            ]);
            let mut parser = Parser::new(&custom, &page_info, &settings);
            let result = try_consume_fn(&mut parser).map(|success| success.item);
            assert_eq!(
                result.expect("rawold should consume straddling token"),
                Elements::Multiple(vec![text!("abc"), text!("tail")]),
            );
        }
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn rawold_tail_elements_keep_non_paragraph_block_elements() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let elements = wikidot_rawold_tail_elements(&parser, "----");
        assert!(matches!(elements.as_slice(), [Element::HorizontalRule]));
    }
}
