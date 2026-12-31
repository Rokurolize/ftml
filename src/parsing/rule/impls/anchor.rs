/*
 * parsing/rule/impls/anchor.rs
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
use crate::id_prefix::isolate_ids;
use crate::parsing::discard_wikidot_controls;
use crate::tree::{LinkLabel, LinkLocation, LinkType};
use std::borrow::Cow;

pub const RULE_ANCHOR: Rule = Rule {
    name: "anchor",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create a named anchor");
    let source_start = parser.current().span_start();
    assert_step(parser, Token::LeftBlockAnchor)?;

    let whitespace = parser.get_token(Token::Whitespace, ParseErrorKind::RuleFailed)?;
    let surplus = if parser.settings().layout.legacy() {
        let expanded = whitespace.replace('\t', "    ");
        expanded
            .chars()
            .next()
            .map_or_else(String::new, |first| expanded[first.len_utf8()..].to_owned())
    } else {
        String::new()
    };

    try_consume_anchor_body(parser, source_start, &surplus)
}

fn try_consume_anchor_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    source_start: usize,
    surplus: &str,
) -> ParseResult<'r, 't, Elements<'t>> {
    let close: &[ParseCondition] = if parser.settings().layout.legacy() {
        &[
            ParseCondition::current(Token::RightBracket),
            ParseCondition::current(Token::RightBlock),
            ParseCondition::current(Token::RightLink),
        ]
    } else {
        &[
            ParseCondition::current(Token::RightBlock),
            ParseCondition::current(Token::RightLink),
        ]
    };
    let invalid = if parser.settings().layout.legacy() {
        vec![
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::RuntimeText),
        ]
    } else {
        vec![
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::RuntimeText),
        ]
    };
    let (name, closer) =
        collect_text_resolved_fused(parser, RULE_ANCHOR, close, &invalid, None, false)?;
    let name = if parser.settings().layout.legacy() && name.contains('\t') {
        Cow::Owned(name.replace('\t', "    "))
    } else {
        name
    };
    let name = if surplus.is_empty() {
        name
    } else {
        Cow::Owned(format!("{surplus}{name}"))
    };
    let single_bracket_closer = closer.token == Token::RightBracket;
    let residual_closer = closer.token == Token::RightLink;
    let valid_wikidot_name = name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || "-_.%".contains(character));
    if residual_closer && (!parser.settings().layout.legacy() || name.is_empty()) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if name.is_empty() {
        let source = parser.full_text().inner();
        return ok!(text!(&source[source_start..closer.span_end()]));
    }

    if parser.settings().layout.legacy() && (single_bracket_closer || !valid_wikidot_name)
    {
        // REFCORR281 (#792): Anchor.php leaves invalid-name `[[# ...]]` literal at
        // pass 32, so earlier/later inline rules (`[[span]]`, `[[a]]`, `[[size]]`,
        // `@@raw@@`, etc.) inside the body still parse in pass order instead of
        // being swallowed into a `[<a href="javascript:;">...</a>]` fallback.
        let raw_body = &parser.full_text().inner()[source_start + 3..closer.span_start()];
        if wikidot_invalid_anchor_yields_to_inner_markup(raw_body) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let without_leading = name.trim_start_matches([' ', '\t', '\r', '\n']);
        let has_leading = without_leading.len() != name.len();
        let label = without_leading.trim_end_matches([' ', '\t', '\r', '\n']);
        let has_trailing = label.len() != without_leading.len();
        let mut elements = vec![text!("[")];
        if has_leading {
            elements.push(text!(" "));
        }
        let label = discard_wikidot_controls(Cow::Borrowed(label));
        elements.push(Element::Link {
            ltype: LinkType::Anchor,
            link: Box::new(LinkLocation::Url(Cow::Borrowed("javascript:;"))),
            label: Box::new(LinkLabel::Text(Cow::Owned(collapse_horizontal_spaces(
                &label,
            )))),
            target: None,
        });
        if has_trailing {
            elements.push(text!(" "));
        }
        if !single_bracket_closer {
            elements.push(text!("]"));
        }
        if residual_closer {
            elements.push(text!("]"));
        }
        return ok!(Elements::Multiple(elements));
    }

    let name = if parser.settings().isolate_user_ids && !parser.settings().layout.legacy()
    {
        Cow::Owned(isolate_ids(&name))
    } else {
        name
    };

    let anchor = Element::AnchorName(name);
    if residual_closer {
        ok!(Elements::Multiple(vec![anchor, text!("]")]))
    } else {
        ok!(anchor)
    }
}

fn wikidot_invalid_anchor_yields_to_inner_markup(raw_body: &str) -> bool {
    if let Some(first_raw) = raw_body.find("@@")
        && raw_body[first_raw + 2..].contains("@@")
    {
        return true;
    }
    let bytes = raw_body.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' && bytes[i + 2].is_ascii_alphabetic()
        {
            let start = i + 2;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
                end += 1;
            }
            let tag = &raw_body[start..end];
            if matches!(
                tag.to_ascii_lowercase().as_str(),
                "span"
                    | "a"
                    | "size"
                    | "footnote"
                    | "image"
                    | "user"
                    | "button"
                    | "bibcite"
                    | "eref"
            ) && matches!(bytes.get(end), None | Some(b']' | b' ' | b'\t' | b'_'))
            {
                return true;
            }
            i = end;
            continue;
        }
        i += 1;
    }
    false
}

fn collapse_horizontal_spaces(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut previous_space = false;
    for character in text.chars() {
        if matches!(character, ' ' | '\t') {
            if !previous_space {
                collapsed.push(' ');
                previous_space = true;
            }
        } else {
            collapsed.push(character);
            previous_space = false;
        }
    }
    collapsed
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_named_anchor_keeps_the_live_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[# apple]] X");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p><a name=\"apple\"></a> X</p>");
    }

    #[test]
    fn wikidot_named_anchor_with_dots_keeps_the_live_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[# abc.def]] X");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p><a name=\"abc.def\"></a> X</p>");
    }

    #[test]
    fn wikidot_named_anchor_with_mixed_dots_keeps_the_live_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[# a_b-c.d]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p><a name=\"a_b-c.d\"></a></p>");
    }

    #[test]
    fn wikidot_named_anchor_with_percent_keeps_the_live_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[# a%b]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p><a name=\"a%b\"></a></p>");
    }

    #[test]
    fn wikidot_named_anchor_with_spaces_becomes_a_fake_link() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[# apple banana-cherry]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<p>[<a href=\"javascript:;\">apple banana-cherry</a>]</p>",
        );
    }

    #[test]
    fn wikidot_named_anchor_with_symbols_becomes_a_fake_link() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[# symbol$%_foo]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p>[<a href=\"javascript:;\">symbol$%_foo</a>]</p>",);
    }

    // Live pin: https://sandbox-for-codex.wikidot.com/p4-link-typo-audit-20261208-135258-e80dd7fb
    // (page_id 1470238813, rev 0, revision_id 1548881473, case a02).
    #[test]
    fn wikidot_named_anchor_invalid_trailing_spaces_collapse_to_single_space() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[# invalid name!]] [[#  spaced  ]] [[# ]]";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<p>[<a href=\"javascript:;\">invalid name!</a>] [ <a href=\"javascript:;\">spaced</a> ] [[# ]]</p>",
        );
    }

    #[test]
    fn wikidot_named_anchor_interior_right_bracket_stops_single_link_fallback() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            ("[[# a]b]]", "<p>[<a href=\"javascript:;\">a</a>b]]</p>"),
            ("[[# a[b]c]]", "<p>[<a href=\"javascript:;\">a[b</a>c]]</p>"),
            ("[[# a]b]]]", "<p>[<a href=\"javascript:;\">a</a>b]]]</p>"),
            ("[[[# a]b]]]", "<p>[[<a href=\"javascript:;\">a</a>b]]]</p>"),
            ("[[# ]a]]", "<p>[[# ]a]]</p>"),
            (
                "[[# a]b[[# c]]",
                "<p>[<a href=\"javascript:;\">a</a>b<a name=\"c\"></a></p>",
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source}");
        }
    }

    #[test]
    fn wikidot_named_anchor_tab_and_whitespace_fallback_collapse_spaces() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            (
                "[[#\tmy-anchor]]",
                "<p>[ <a href=\"javascript:;\">my-anchor</a>]</p>",
            ),
            (
                "[[# \tmy-anchor]]",
                "<p>[ <a href=\"javascript:;\">my-anchor</a>]</p>",
            ),
            ("[[# a\tb]]", "<p>[<a href=\"javascript:;\">a b</a>]</p>"),
            ("[[#\t]]", "<p>[ <a href=\"javascript:;\"></a>]</p>"),
            ("[[#  ]]", "<p>[ <a href=\"javascript:;\"></a>]</p>"),
            ("[[#\t]]]", "<p>[ <a href=\"javascript:;\"></a>]]</p>"),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(errors.is_empty(), "{source}: {errors:#?}");
            assert_eq!(html, expected, "{source}");
        }
    }

    #[test]
    fn wikidot_triple_bracket_hash_anchor_matches_live_refcorr85() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(render("[[[# valid]]]"), "<p>[<a name=\"valid\"></a>]</p>");
        assert_eq!(
            render("[[[# bad name]]]"),
            "<p>[[<a href=\"javascript:;\">bad name</a>]]</p>",
        );
        assert_eq!(render("[[[#a]]]"), "<p>[[[#a]]]</p>");
        assert_eq!(render("[[[#a|L]]]"), "<p>[[[#a|L]]]</p>");
        assert_eq!(render("[[# valid]]]"), "<p><a name=\"valid\"></a>]</p>");
    }

    #[test]
    fn wikidot_refcorr249_665_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (id, source, expected) in [
            (
                "rc249-01",
                "[[# a b]]]",
                "<p>[<a href=\"javascript:;\">a b</a>]]</p>",
            ),
            (
                "rc249-02",
                "x[[# a b]]]y",
                "<p>x[<a href=\"javascript:;\">a b</a>]]y</p>",
            ),
            (
                "rc249-03",
                "[[[# a b]]]",
                "<p>[[<a href=\"javascript:;\">a b</a>]]</p>",
            ),
            (
                "rc249-04",
                "[[#  spaced  ]]]",
                "<p>[ <a href=\"javascript:;\">spaced</a> ]]</p>",
            ),
            (
                "rc249-05",
                "[[# valid-name]]]",
                "<p><a name=\"valid-name\"></a>]</p>",
            ),
            (
                "rc249-06",
                "[[# a b]]]]",
                "<p>[<a href=\"javascript:;\">a b</a>]]]</p>",
            ),
            (
                "rc249-07",
                "[[# !@#]]]",
                "<p>[<a href=\"javascript:;\">!@#</a>]]</p>",
            ),
            (
                "rc249-08",
                ": [[# a : b]]] : def",
                "<dl>\n<dt>[[# a</dt>\n<dd>b]]] : def</dd>\n</dl>\n",
            ),
        ] {
            assert_eq!(render(source), expected, "case {id}");
        }
    }

    #[test]
    fn wikidot_refcorr281_invalid_named_anchor_yields_to_inline_markup_and_close_bridge()
    {
        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess(&mut source);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (id, source, expected) in [
            (
                "rc281-01-span",
                "[[# [[span]]x[[/span]]]]",
                "<p>[[# <span>x</span>]]</p>",
            ),
            (
                "rc281-03-dangling-span-close-bridge",
                "[[/span]] | [[# a b]]",
                "<p>[<a href=\"/span]]\">| [[# a b</a>]</p>",
            ),
            (
                "rc281-05-anchor",
                "[[# [[a href=\"/x\"]]link[[/a]]]]",
                "<p>[[# <a href=\"/x\">link</a>]]</p>",
            ),
            (
                "rc281-06-size",
                "[[# [[size 120%]]big[[/size]]]]",
                "<p>[[# <span style=\"font-size:120%;\">big</span>]]</p>",
            ),
            (
                "rc281-08-mixed-raw-and-comment",
                "[[# **bold**]] | [[# @@raw@@]] | [[# [!-- c --] a]]",
                "<p>[<a href=\"javascript:;\">**bold**</a>] | [[# <span style=\"white-space: pre-wrap;\">raw</span>]] | [ <a href=\"javascript:;\">a</a>]</p>",
            ),
            (
                "rc281-13-zwsp-utf8-bridge",
                "[[span\u{200b}]]x[[/span]] | [[# a\u{200b}b]]",
                "<p>[[span\u{200b}]]x[<a href=\"/span]]\">| [[# a\u{200b}b</a>]</p>",
            ),
            (
                "rc281-14-div-stays-url-fallback",
                "[[# [[div]]inner[[/div]]]]",
                "<p>[<a href=\"javascript:;\">[[div</a>]inner[[/div]]]]</p>",
            ),
        ] {
            assert_eq!(render(source), expected, "case {id}");
        }
    }
}
