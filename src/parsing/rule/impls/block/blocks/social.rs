/*
 * parsing/rule/impls/block/blocks/social.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::prelude::*;
use crate::delayed::DelayedElement;
use crate::tree::SocialButtons;

pub const BLOCK_SOCIAL: BlockRule = BlockRule {
    kind: BlockKind::Social,
    name: "block-social",
    accepts_names: &["social"],
    accepts_star: false,
    accepts_score: false,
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
    debug!("Parsing social block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Social doesn't allow star flag");
    assert!(!flag_score, "Social doesn't allow score flag");
    assert_block_name(&BLOCK_SOCIAL, name);
    parser.check_page_syntax()?;
    if !parser.settings().layout.legacy() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let source = parser.full_text().inner();
    let name_start = opener_start
        + 2
        + source[opener_start + 2..]
            .bytes()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();

    if in_head && matches!(parser.current().token, Token::RightBlock | Token::RightLink) {
        let name_end = name_start + name.len();
        if &source[name_end..parser.current().span_start()] == " " {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }

    if !in_head {
        return success_elements(Element::SocialButtons(SocialButtons::parse("")));
    }

    let scanned = super::scan_single_block_head(parser, |_, _| false)?;
    let trailing_bracket = scanned.trailing_bracket;
    let owner_end = scanned.close_end;
    if parser.has_runtime_scalar_in_range(scanned.head_range.clone()) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.has_generated_in_range(scanned.head_range.clone()) {
        let generated = parser.generated_in_range(opener_start..owner_end);
        parser.step()?;
        return success_elements(Element::Delayed(DelayedElement::shell(
            source,
            opener_start..owner_end,
            &generated,
        )));
    }
    let head = scanned.resolve_text(parser);
    let social = Element::SocialButtons(SocialButtons::parse(&head));
    parser.step()?;
    if trailing_bracket {
        ok!(Elements::Multiple(vec![social, text!("]")]))
    } else {
        success_elements(social)
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ParseErrorKind;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, SocialSelection, SocialService};

    fn parse_social_optional(input: &str) -> Option<Element<'static>> {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokens = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokens, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(tree.elements.len(), 1, "{:#?}", tree.elements);
        let container = crate::test::element_container(&tree.elements[0])?;
        if let [Element::SocialButtons(social)] = container.elements() {
            Some(Element::SocialButtons(social.clone()))
        } else {
            None
        }
    }

    fn parse_social(input: &str) -> Element<'static> {
        parse_social_optional(input).expect("social block")
    }

    #[test]
    fn wikidot_social_selection_matches_live_token_boundaries() {
        assert!(parse_social_optional("plain text").is_none());
        let element = parse_social("[[social]]");
        assert!(
            matches!(element, Element::SocialButtons(default) if default.selection().is_none())
        );

        let element = parse_social("[[social reddit, not-a-service,facebook]]");
        assert!(matches!(
            element,
            Element::SocialButtons(selected)
                if selected.selection()
                    == Some(
                        &[
                            SocialSelection::Service(SocialService::Reddit),
                            SocialSelection::Service(SocialService::Facebook),
                        ][..]
                    )
        ));

        let element = parse_social("[[social Reddit,FACEBOOK]]");
        assert!(matches!(
            element,
            Element::SocialButtons(invalid)
                if invalid.selection()
                    == Some(&[SocialSelection::Empty, SocialSelection::Empty][..])
        ));
    }

    #[test]
    fn wikidot_social_space_only_head_stays_literal_but_tab_only_head_is_active() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokens = crate::tokenize("[[social ]]");
        let (tree, errors) = crate::parse(&tokens, &page_info, &settings).into();
        assert!(
            errors.iter().any(|error| {
                error.rule() == "block-social"
                    && error.kind() == ParseErrorKind::RuleFailed
            }),
            "{errors:#?}",
        );
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            "<p>[[social ]]</p>"
        );

        let element = parse_social("[[social\t]]");
        assert!(
            matches!(element, Element::SocialButtons(tab_only) if tab_only.selection().is_none())
        );
    }
}
