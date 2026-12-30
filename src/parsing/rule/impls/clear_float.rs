/*
 * parsing/rule/impls/clear_float.rs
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
use crate::tree::ClearFloat;

pub const RULE_CLEAR_FLOAT: Rule = Rule {
    name: "clear-float",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let current = parser.current();
    debug!("Consuming token to create a clear float");

    if parser.wikidot_footnote_zone_blocks(current.span_start()) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let continued = source
        .get(current.span_end()..)
        .is_some_and(|rest| rest.starts_with("\\\n") || rest.starts_with("\\\r\n"))
        || parser.look_ahead(0).is_some_and(|token| {
            matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
                && (parser.token_slice(token).starts_with("\\\n")
                    || parser.token_slice(token).starts_with("\\\r\n"))
        });
    if continued {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy() {
        let starts_line = current.span_start() == 0
            || source.as_bytes().get(current.span_start() - 1) == Some(&b'\n');
        let boundary = parser.look_ahead(0).map(|token| token.token);
        if !(starts_line
            || (parser.in_native_blockquote_line() && parser.start_of_line()))
            || !matches!(
                boundary,
                Some(Token::LineBreak | Token::ParagraphBreak | Token::InputEnd)
            )
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    } else {
        let starts_line = current.span_start() == 0
            || source.as_bytes().get(current.span_start() - 1) == Some(&b'\n');
        if !(parser.start_of_line() || starts_line) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }

    let clear_float = match current.token {
        Token::ClearFloatBoth => ClearFloat::Both,
        Token::ClearFloatLeft => ClearFloat::Left,
        Token::ClearFloatRight => ClearFloat::Right,
        _ => return Err(parser.make_err(ParseErrorKind::RuleFailed)),
    };

    parser.get_optional_line_break()?;

    ok!(Element::ClearFloat(clear_float))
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
        let mut text = source.to_string();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn clear_float_rejects_non_clear_float_token() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("text");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_rule(RULE_CLEAR_FLOAT);

        let error = RULE_CLEAR_FLOAT
            .try_consume(&mut parser)
            .expect_err("non-clear-float token should fail");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn wikidot_clear_float_rejects_line_continuation() {
        assert_eq!(
            render_wikidot("~~~~>\nx"),
            "<div style=\"clear:right; height: 0px; font-size: 1px\"></div><p>x</p>",
        );
        assert_eq!(render_wikidot("~~~~>\\\nx"), "<p>~~~~&gt;x</p>",);
        assert_eq!(
            render_wikidot(
                "[[div]]\n~~~~>\\\n[[div]]\n[[a_ href=\"https://example.com\"]]\n##red|col## alpha\n[[/a]]\n[[/div]]",
            ),
            "<div><p>~~~~&gt;[[div]]<a href=\"https://example.com\"><span style=\"color: red\">col</span> alpha</a></p></div>",
        );
    }
}

#[cfg(test)]
mod targeted_clear_float_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn clear_float_rejects_non_float_token_after_line_boundary() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("text\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("text token");
        parser.set_rule(RULE_CLEAR_FLOAT);
        let error = RULE_CLEAR_FLOAT
            .try_consume(&mut parser)
            .expect_err("non-clear-float token should fail");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn clear_float_requires_line_start_in_wikijump_layout() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("x~~~~>");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::ClearFloatRight {
            parser.step().expect("advance to clear float");
        }
        parser.set_rule(RULE_CLEAR_FLOAT);
        let error = RULE_CLEAR_FLOAT
            .try_consume(&mut parser)
            .expect_err("mid-line clear float should fail");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }
}
