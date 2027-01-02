/*
 * parsing/rule/impls/text.rs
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

pub const RULE_TEXT: Rule = Rule {
    name: "text",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming token as plain text element");
    let token = &parser.current().token;
    let slice = &parser.current_slice();
    if *token == Token::DiscardedControl {
        if matches!(*slice, "\u{000b}" | "\u{000c}") || !parser.settings().layout.legacy()
        {
            return ok!(Elements::None);
        }
        return ok!(Element::Delayed(
            crate::delayed::DelayedElement::discarded_control_boundary(),
        ));
    }
    if let Some(fragment) = parser.current_host_fragment() {
        return ok!(fragment.into_element());
    }
    if *token == Token::RuntimeText {
        return ok!(Element::Delayed(
            crate::delayed::DelayedElement::runtime_text(slice),
        ));
    }
    if *token == Token::Whitespace {
        if parser.start_of_line() {
            if parser.settings().layout.legacy()
                && matches!(
                    parser.look_ahead(0).map(|next| next.token),
                    Some(
                        Token::Bold
                            | Token::Italics
                            | Token::Underline
                            | Token::DoubleDash
                            | Token::Superscript
                            | Token::Subscript
                    )
                )
            {
                return ok!(Element::Delayed(
                    crate::delayed::DelayedElement::wikidot_line_leading_space(),
                ));
            }
            return ok!(Elements::None);
        }
        if matches!(
            parser.look_ahead(0).map(|next| next.token),
            Some(Token::LineBreak | Token::ParagraphBreak | Token::InputEnd)
        ) {
            return ok!(Elements::None);
        }
        if crate::parsing::consume::wikidot_multispace_needs_typography_boundary(parser) {
            return ok!(Elements::Multiple(vec![
                Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
                text!(" "),
            ]));
        }
        return ok!(text!(" "));
    }
    ok!(text!(slice))
}

#[cfg(feature = "html")]
#[test]
fn wikidot_plain_text_collapses_and_trims_ascii_space_runs() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = "A  B  \n  C".to_owned();
    crate::preprocess(&mut source);
    let tokenization = crate::tokenize(&source);
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");

    let output = HtmlRender.render(&tree, &page_info, &settings);
    assert_eq!(output.body, "<p>A B<br />\nC</p>");
}

#[cfg(test)]
mod targeted_text_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn text_rule_discarded_controls_and_whitespace_tail() {
        let page_info = PageInfo::dummy();
        let wikidot = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

        let tokenization =
            crate::tokenize("\u{000b}").with_tokens(vec![ExtractedToken::new(
                Token::DiscardedControl,
                "\u{000b}",
                0..1,
            )]);
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.set_rule(RULE_TEXT);
        assert!(matches!(
            RULE_TEXT.try_consume(&mut parser).expect("text").item,
            Elements::None
        ));

        let tokenization =
            crate::tokenize("\u{0001}").with_tokens(vec![ExtractedToken::new(
                Token::DiscardedControl,
                "\u{0001}",
                0..1,
            )]);
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.set_rule(RULE_TEXT);
        assert!(matches!(
            RULE_TEXT.try_consume(&mut parser).expect("text").item,
            Elements::Single(Element::Delayed(_))
        ));

        let tokenization =
            crate::tokenize("\u{0001}").with_tokens(vec![ExtractedToken::new(
                Token::DiscardedControl,
                "\u{0001}",
                0..1,
            )]);
        let mut parser = Parser::new(&tokenization, &page_info, &wikijump);
        parser.set_rule(RULE_TEXT);
        assert!(matches!(
            RULE_TEXT.try_consume(&mut parser).expect("text").item,
            Elements::None
        ));

        let tokenization = crate::tokenize("x \n").with_tokens(vec![
            ExtractedToken::new(Token::Other, "x", 0..1),
            ExtractedToken::new(Token::Whitespace, " ", 1..2),
            ExtractedToken::new(Token::LineBreak, "\n", 2..3),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("whitespace");
        parser.set_rule(RULE_TEXT);
        assert!(matches!(
            RULE_TEXT.try_consume(&mut parser).expect("text").item,
            Elements::None
        ));
    }
}
