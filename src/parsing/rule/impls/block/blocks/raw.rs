/*
 * parsing/rule/impls/block/blocks/raw.rs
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
use super::span::wikidot_literal_with_empty_scored_spans_elided;
use crate::delayed::DelayedElement;
use std::borrow::Cow;

pub const BLOCK_RAW: BlockRule = BlockRule {
    kind: BlockKind::Raw,
    name: "block-raw",
    accepts_names: &["raw"],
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
    trace!("Parsing raw block (name '{name}', in-head {in_head}, score {flag_score})");
    assert!(!flag_star, "Raw doesn't allow star flag");
    assert!(!flag_score, "Raw doesn't allow score flag");

    assert_block_name(&BLOCK_RAW, name);

    if parser.native_blockquote_depth().is_some() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy() && !parser.discarding_hidden_body() {
        let source = parser.full_text().inner();
        let mut owner = parser.clone();
        if in_head {
            while !matches!(owner.current().token, Token::RightBlock | Token::InputEnd) {
                owner.step()?;
            }
            owner.get_token(
                Token::RightBlock,
                ParseErrorKind::BlockMissingCloseBrackets,
            )?;
        }
        let _ = owner.get_body_text(&BLOCK_RAW)?;
        let owner_end = owner.current().span_start();
        let generated = owner.generated_in_range(opener_start..owner_end);
        if generated.is_empty() {
            let has_runtime = std::iter::once(parser.current())
                .chain(parser.remaining())
                .take_while(|token| token.span_start() < owner_end)
                .any(|token| token.token == Token::RuntimeText);
            if !has_runtime
                && let Some(mut elements) = wikidot_literal_with_empty_scored_spans_elided(
                    &source[opener_start..owner_end],
                )
            {
                strip_internal_sentinel(&mut elements);
                parser.update(&owner);
                return success_elements(elements);
            }
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.update(&owner);
        return success_elements(Element::Delayed(DelayedElement::shell(
            source,
            opener_start..owner_end,
            &generated,
        )));
    }

    let content = trim_raw_block_newlines(parser.get_body_text(&BLOCK_RAW)?);

    let element = Element::Raw(content);
    success_elements(element)
}

fn trim_raw_block_newlines(content: Cow<'_, str>) -> Cow<'_, str> {
    if content == "\n" {
        Cow::Borrowed("")
    } else if content.starts_with('\n') && content.ends_with('\n') {
        match content {
            Cow::Borrowed(content) => {
                Cow::Borrowed(content.trim_start_matches('\n').trim_end_matches('\n'))
            }
            Cow::Owned(content) => Cow::Owned(
                content
                    .trim_start_matches('\n')
                    .trim_end_matches('\n')
                    .to_owned(),
            ),
        }
    } else {
        content
    }
}

fn strip_internal_sentinel(elements: &mut Elements<'_>) {
    match elements {
        Elements::None => {}
        Elements::Single(Element::Text(text)) if text.contains('\u{1}') => {
            *text = Cow::Owned(text.replace('\u{1}', ""));
        }
        Elements::Single(_) => {}
        Elements::Multiple(items) => {
            for item in items {
                if let Element::Text(text) = item
                    && text.contains('\u{1}')
                {
                    *text = Cow::Owned(text.replace('\u{1}', ""));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn raw_block_preserves_unparsed_multiline_text_without_outer_newlines_in_wikijump() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[raw]]\n**not bold**\n[[/raw]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert!(matches!(
            tree.elements.as_slice(),
            [Element::Container(paragraph)] if paragraph.ctype() == ContainerType::Paragraph
        ));
        let paragraph = crate::test::element_container(&tree.elements[0])
            .expect("paragraph container");
        assert!(matches!(
            paragraph.elements(),
            [Element::Raw(text)] if text.as_ref() == "**not bold**"
        ));
    }

    #[test]
    fn raw_block_markers_remain_literal_in_wikidot() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[raw]]\n**bold**\n[[/raw]]");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(!format!("{tree:?}").contains("Raw("), "{tree:#?}");
    }

    #[test]
    fn quoted_raw_markers_remain_literal_like_wikidot() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for input in [
            ">> [[raw]]\n>> ALPHA_RAW_DEPTH_TWO\n>> [[/raw]]",
            "> > [[raw]]\n> > ALPHA_RAW_SPACED_LITERAL\n> > [[/raw]]",
            ">> [[raw]]\n>> OMEGA_RAW_SHALLOW_CLOSE\n> [[/raw]]\n> OMEGA_AFTER_SHALLOW",
            "> [[raw]]\n> OMEGA_RAW_DEEP_CLOSE\n>> [[/raw]]\n> OMEGA_AFTER_DEEP",
            concat!(
                "> [[collapsible]]\n",
                "> [[raw]]\n",
                "> raw body\n",
                "> [[/raw]]\n",
                "> [[/collapsible]]\n",
            ),
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            let rendered = format!("{tree:?}");
            assert!(!rendered.contains("Raw("), "{input:?}: {rendered}");
            assert!(rendered.contains("Text(\"raw\")"), "{input:?}: {rendered}");
        }
    }
}

#[cfg(test)]
mod targeted_raw_block_tests {
    use super::*;

    #[test]
    fn strip_internal_sentinel_handles_none_single_and_multiple() {
        let mut none = Elements::None;
        strip_internal_sentinel(&mut none);
        let mut single = Elements::Single(Element::Text(Cow::Borrowed("a\u{1}b")));
        strip_internal_sentinel(&mut single);
        assert!(matches!(
            single,
            Elements::Single(Element::Text(ref text)) if text.as_ref() == "ab"
        ));
        let mut plain = Elements::Single(Element::Text(Cow::Borrowed("plain")));
        strip_internal_sentinel(&mut plain);
        let mut line = Elements::Single(Element::LineBreak);
        strip_internal_sentinel(&mut line);
        let mut multiple = Elements::Multiple(vec![
            Element::Text(Cow::Borrowed("x\u{1}")),
            Element::Text(Cow::Borrowed("y")),
            Element::LineBreak,
        ]);
        strip_internal_sentinel(&mut multiple);
        assert!(matches!(
            multiple,
            Elements::Multiple(ref items)
                if matches!(&items[0], Element::Text(text) if text.as_ref() == "x")
        ));
    }

    #[test]
    fn ftml_raw_block_trims_newlines_for_crlf_body() {
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikijump,
        );
        for input in ["[[raw]]\nhello\n[[/raw]]", "[[raw]]\r\nhello\r\n[[/raw]]"] {
            let tokenization = crate::tokenize(input);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(format!("{tree:?}").contains("Raw("), "{input:?}: {tree:#?}");
        }
    }

    #[test]
    fn trim_raw_block_newlines_handles_borrowed_and_owned() {
        assert_eq!(trim_raw_block_newlines(Cow::Borrowed("\n")), "");
        assert_eq!(trim_raw_block_newlines(Cow::Borrowed("\nhi\n")), "hi");
        assert_eq!(
            trim_raw_block_newlines(Cow::Owned("\n\nhi\n\n".to_owned())),
            "hi"
        );
        assert_eq!(trim_raw_block_newlines(Cow::Borrowed("hi")), "hi");
    }
}
