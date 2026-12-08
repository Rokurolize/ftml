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
        if !body.is_empty()
            && !body
                .chars()
                .any(|c| matches!(c, '\'' | '\u{2018}' | '\u{2019}'))
            && !body.ends_with('`')
        {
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

    wikidot_code_token_at(parser.full_text().inner(), parser.current().span.start)
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if !backtick_starts_rawold(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let body_start = parser.current().span.start + 2;
    let body_end = wikidot_code_token_body_end(source, parser.current().span.start)
        .expect("rawold opener check found a closing token");
    let body = &source[body_start..body_end];
    let end = body_end + 2;
    while parser.current().span.start < end {
        if parser.current().token == Token::InputEnd {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.step()?;
    }
    if body.trim().is_empty() {
        return ok!(Elements::None);
    }
    if !crate::wikidot_raw_escape::raw_escapes(body).is_empty() {
        return ok!(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
    }
    let opaque_body = matches!(body, "**" | "//" | "__" | "^^" | ",," | "{{")
        || (!body.is_empty() && body.bytes().all(|byte| byte == b'-'))
        || body.contains("...")
        || body.contains(". . .")
        || !crate::preproc::typography::wikidot_nbsp_space_positions(body).is_empty();
    let text = Cow::Owned(body.to_owned());
    ok!(if opaque_body {
        Element::LiteralText(text)
    } else {
        Element::Text(text)
    })
}

#[cfg(test)]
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
}
