/*
 * parsing/rule/impls/email.rs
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

pub const RULE_EMAIL: Rule = Rule {
    name: "email",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Consuming token as an email");
    ok!(Element::Email(cow!(parser.token_slice(parser.current()))))
}

#[cfg(test)]
mod targeted_email_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn email_rule_consumes_email_token() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("abc@example.com");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("email token");
        parser.set_rule(RULE_EMAIL);
        let elements = RULE_EMAIL
            .try_consume(&mut parser)
            .expect("email rule should consume")
            .item;
        assert_eq!(
            elements,
            Elements::Single(Element::Email(cow!("abc@example.com")))
        );
    }
}
