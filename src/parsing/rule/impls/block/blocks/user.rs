/*
 * parsing/rule/impls/block/blocks/user.rs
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

pub const BLOCK_USER: BlockRule = BlockRule {
    kind: BlockKind::User,
    name: "block-user",
    accepts_names: &["user"],
    accepts_star: true,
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
    debug!("Parsing user block (name '{name}', in-head {in_head})");
    assert!(!flag_score, "User doesn't allow score flag");
    assert_block_name(&BLOCK_USER, name);

    if parser.settings().layout.legacy()
        && parser.current().token != Token::Whitespace
        && !matches!(
            parser
                .full_text()
                .inner()
                .as_bytes()
                .get(parser.current().span_start().saturating_sub(1)),
            Some(b' ' | b'\t')
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let block = &BLOCK_USER;
    let block_name = name;
    let name =
        parser.get_head_value_resolved_multiline(block, in_head, |parser, value| {
            let name = require_trimmed_block_argument_resolved(parser, value)?;
            if name.contains(']') {
                return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
            }
            Ok(name)
        })?;

    if parser.settings().layout.legacy() && name.is_empty() {
        let after_name = opener_start + 2 + usize::from(flag_star) + block_name.len();
        let head_end = parser.current().span_start();
        let body_end = head_end.saturating_sub(2);
        let raw_body = parser.full_text().inner().get(after_name..body_end);
        if raw_body.is_some_and(|body| body.len() <= 1) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }

    let element = Element::User {
        name: Box::new(name),
        show_avatar: flag_star,
    };

    success_elements(element)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_user_requires_space_or_tab_after_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            ("[[user\nalice]]", "<p>[[user<br />\nalice]]</p>"),
            ("[[*user\nalice]]", "<p>[[*user<br />\nalice]]</p>"),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source:?}");
        }

        for source in ["[[user alice]]", "[[user\talice]]"] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert!(html.contains("class=\"printuser\""), "{source:?}: {html}");
        }
    }

    #[test]
    fn wikidot_user_triple_close_bracket_emits_trailing_bracket() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, suffix) in [
            ("[[*user Alice]]]", "</span>]</p>"),
            ("[[user Alice]]]", "</span>]</p>"),
            ("[[*user Alice]]]]", "</span>]]</p>"),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(html.contains("class=\"printuser"), "{source:?}: {html}");
            assert!(html.ends_with(suffix), "{source:?}: {html}");
        }
    }

    #[test]
    fn wikidot_multiline_user_normalizes_fallback_display_name_to_slug() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[div]]\n[[*user Lt Flops\n[[/div]]";
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains(r#"alt="lt-flops-div""#), "{html}");
        assert!(html.contains(">lt-flops-div</a>"), "{html}");
        assert!(!html.contains("[[/div"), "{html}");
    }

    #[test]
    fn wikidot_whitespace_only_user_blocks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            ("[[*user ]]", "<p>[[*user ]]</p>"),
            ("[[user ]]", "<p>[[user ]]</p>"),
            (
                "[[user   ]]",
                r#"<p><span class="error-inline">does not match any existing user name</span></p>"#,
            ),
            (
                "[[*user   ]]",
                r#"<p><span class="error-inline">does not match any existing user name</span></p>"#,
            ),
            (
                "[[user  ]]",
                r#"<p><span class="error-inline">does not match any existing user name</span></p>"#,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source:?}");
        }
    }
}
