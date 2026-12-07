/*
 * parsing/rule/impls/block/blocks/size.rs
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
use crate::parsing::trim_wikidot_ascii;
use crate::tree::AttributeMap;
use crate::tree::PartialElement;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

pub const BLOCK_SIZE: BlockRule = BlockRule {
    kind: BlockKind::Size,
    name: "block-size",
    accepts_names: &["size"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: false,
    parse_fn,
};

fn parse_size_argument<'r, 't>(
    parser: &Parser<'r, 't>,
    value: Option<Cow<'t, str>>,
) -> Result<String, ParseError> {
    match value.as_deref() {
        Some(size)
            if parser.settings().layout.legacy()
                && wikidot_size_value(size).is_none() =>
        {
            Err(parser.make_err(ParseErrorKind::BlockMalformedArguments))
        }
        Some(size) if parser.settings().layout.legacy() => {
            Ok(format!("font-size:{};", wikidot_size_value(size).unwrap()))
        }
        Some(size) => Ok(format!("font-size: {};", safe_size_value(size))),
        None => Err(parser.make_err(ParseErrorKind::BlockMissingArguments)),
    }
}

fn wikidot_size_value(size: &str) -> Option<&str> {
    let size = trim_wikidot_ascii(size);
    if matches!(
        size,
        "xx-small"
            | "x-small"
            | "small"
            | "medium"
            | "large"
            | "x-large"
            | "xx-large"
            | "smaller"
            | "larger"
    ) {
        return Some(size);
    }
    for suffix in ["%", "px", "em"] {
        if let Some(number) = size.strip_suffix(suffix)
            && !number.is_empty()
            && number.len() <= 5
            && number
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.')
        {
            return Some(size);
        }
    }
    None
}

fn safe_size_value(size: &str) -> &str {
    let size = size.trim();
    if !size.is_empty() && crate::parsing::rule::impls::color::is_safe_color(size) {
        size
    } else {
        "inherit"
    }
}

fn wikidot_ascii_case_eq(bytes: &[u8], start: usize, text: &[u8]) -> bool {
    bytes
        .get(start..start + text.len())
        .is_some_and(|slice| slice.eq_ignore_ascii_case(text))
}

fn wikidot_size_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn wikidot_size_opener_at(source: &str, start: usize) -> Option<(usize, usize, usize)> {
    let bytes = source.as_bytes();
    if !wikidot_ascii_case_eq(bytes, start, b"[[size") {
        return None;
    }
    let mut pos = start + 6;
    if !bytes
        .get(pos)
        .is_some_and(|byte| wikidot_size_whitespace(*byte))
    {
        return None;
    }
    pos += 1;
    let argument_start = pos;
    while bytes.get(pos).is_some_and(|byte| *byte != b']') {
        pos += 1;
    }
    let argument_end = pos;
    if argument_end == argument_start {
        return None;
    }
    if bytes.get(pos) == Some(&b']') && bytes.get(pos + 1) == Some(&b']') {
        Some((argument_start, argument_end, pos + 2))
    } else {
        None
    }
}

fn wikidot_size_closer_at(source: &str, start: usize) -> Option<usize> {
    wikidot_ascii_case_eq(source.as_bytes(), start, b"[[/size]]").then_some(start + 9)
}

type WikidotSizeScan = Option<(usize, usize, BTreeSet<usize>)>;

#[derive(Default)]
struct WikidotSizeScanMemo {
    blocks: HashMap<usize, WikidotSizeScan>,
    bodies: HashMap<usize, WikidotSizeScan>,
}

thread_local! {
    static WIKIDOT_SIZE_SCAN_CACHE: RefCell<Option<(String, WikidotSizeScanMemo)>> =
        const { RefCell::new(None) };
}

fn wikidot_size_with_memo<R>(
    source: &str,
    f: impl FnOnce(&mut WikidotSizeScanMemo) -> R,
) -> R {
    WIKIDOT_SIZE_SCAN_CACHE.with(|cache| {
        let hit = cache
            .borrow()
            .as_ref()
            .is_some_and(|(cached, _)| cached == source);
        if !hit {
            cache.replace(Some((source.to_owned(), WikidotSizeScanMemo::default())));
        }
        let mut cache = cache.borrow_mut();
        let (_, memo) = cache.as_mut().expect("size scan cache initialized");
        f(memo)
    })
}

fn wikidot_size_block_scan_at(
    source: &str,
    start: usize,
    memo: &mut WikidotSizeScanMemo,
) -> WikidotSizeScan {
    if let Some(result) = memo.blocks.get(&start) {
        return result.clone();
    }
    let result = match wikidot_size_opener_at(source, start) {
        Some((_, _, body_start)) => wikidot_size_body_scan_at(source, body_start, memo),
        None => None,
    };
    memo.blocks.insert(start, result.clone());
    result
}

fn wikidot_size_body_scan_at(
    source: &str,
    pos: usize,
    memo: &mut WikidotSizeScanMemo,
) -> WikidotSizeScan {
    if let Some(result) = memo.bodies.get(&pos) {
        return result.clone();
    }
    let result = if let Some(close_end) = wikidot_size_closer_at(source, pos) {
        Some((pos, close_end, BTreeSet::new()))
    } else {
        let mut result = None;
        if wikidot_size_opener_at(source, pos).is_some()
            && let Some((_, nested_end, nested_openers)) =
                wikidot_size_block_scan_at(source, pos, memo)
            && let Some((close, end, rest_openers)) =
                wikidot_size_body_scan_at(source, nested_end, memo)
        {
            let mut openers = BTreeSet::new();
            openers.insert(pos);
            openers.extend(nested_openers);
            openers.extend(rest_openers);
            result = Some((close, end, openers));
        }
        if result.is_none() {
            result = source
                .get(pos + 1..)
                .and_then(|rest| rest.find("[["))
                .and_then(|offset| {
                    wikidot_size_body_scan_at(source, pos + 1 + offset, memo)
                });
        }
        result
    };
    memo.bodies.insert(pos, result.clone());
    result
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum WikidotSizeShadowStatus {
    OutsideInvalid,
    InsideOperative,
    InsideDemoted,
}

fn wikidot_size_shadow_status_with_memo(
    source: &str,
    opener_start: usize,
    memo: &mut WikidotSizeScanMemo,
) -> WikidotSizeShadowStatus {
    let target_complete =
        wikidot_size_block_scan_at(source, opener_start, memo).is_some();
    let mut pos = 0;
    let mut contained = false;
    while pos + 6 < source.len() {
        let Some(rel) = source.get(pos..).and_then(|rest| rest.find("[[")) else {
            break;
        };
        let start = pos + rel;
        if let Some((argument_start, argument_end, _)) =
            wikidot_size_opener_at(source, start)
            && wikidot_size_value(&source[argument_start..argument_end]).is_none()
            && let Some((_, end, openers)) =
                wikidot_size_block_scan_at(source, start, memo)
            && start < opener_start
            && opener_start < end
        {
            if target_complete && openers.contains(&opener_start) {
                return WikidotSizeShadowStatus::InsideOperative;
            }
            contained = true;
        }
        pos = start + 2;
    }
    if contained {
        WikidotSizeShadowStatus::InsideDemoted
    } else {
        WikidotSizeShadowStatus::OutsideInvalid
    }
}

fn wikidot_size_shadow_status(
    source: &str,
    opener_start: usize,
) -> WikidotSizeShadowStatus {
    wikidot_size_with_memo(source, |memo| {
        wikidot_size_shadow_status_with_memo(source, opener_start, memo)
    })
}

fn wikidot_shadow_size_open_elements<'t>(head_source: Cow<'t, str>) -> Elements<'t> {
    let mut elements = vec![Element::Text(head_source)];
    for _ in 0..2 {
        elements.push(Element::Partial(PartialElement::InlineSizeOpen(
            Cow::Borrowed(""),
            Cow::Borrowed(""),
        )));
        elements.push(Element::Partial(PartialElement::InlineSizeClose(
            Cow::Borrowed(""),
        )));
    }
    Elements::Multiple(elements)
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing size block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Size doesn't allow star flag");
    assert!(!flag_score, "Size doesn't allow score flag");
    assert_block_name(&BLOCK_SIZE, name);

    let size_result =
        parser.get_head_value_resolved(&BLOCK_SIZE, in_head, parse_size_argument);
    let head_source = super::span::wikidot_head_source(parser, opener_start);

    if parser.settings().layout.legacy() {
        let source = parser.full_text().inner();
        let structurally_closed = wikidot_size_with_memo(source, |memo| {
            wikidot_size_block_scan_at(source, opener_start, memo).is_some()
        });
        let malformed = matches!(
            &size_result,
            Err(error) if error.kind() == ParseErrorKind::BlockMalformedArguments
        );
        let shadow_status = wikidot_size_shadow_status(source, opener_start);
        if shadow_status == WikidotSizeShadowStatus::InsideDemoted && !malformed {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        let shadowed = match shadow_status {
            WikidotSizeShadowStatus::InsideOperative => true,
            WikidotSizeShadowStatus::InsideDemoted => false,
            WikidotSizeShadowStatus::OutsideInvalid => malformed,
        };
        if structurally_closed && shadowed {
            return ok!(wikidot_shadow_size_open_elements(head_source));
        }
    }

    let size = size_result?;

    if parser.settings().layout.legacy() {
        if !parser.has_body_end_block(&BLOCK_SIZE) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.enter_wikidot_size_body();
        return ok!(Element::Partial(PartialElement::InlineSizeOpen(
            Cow::Owned(size),
            head_source,
        )));
    }

    let body = parser.get_body_element_segments(&BLOCK_SIZE)?;
    let (segments, errors, paragraph_safe) = body.into();

    let mut attributes = AttributeMap::new();
    attributes.insert("style", Cow::Owned(size));

    let (elements, paragraph_split) = parser.wrap_body_segments(
        segments,
        ContainerType::Size,
        attributes,
        paragraph_safe,
    );

    let mut result =
        success_elements_with_paragraph_safety(paragraph_safe, elements, errors);
    if let Ok(success) = result.as_mut() {
        success.paragraph_split = paragraph_split;
    }
    result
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
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_size_space_before_final_close_is_dropped() {
        assert_eq!(
            render_wikidot("[[size 120%]]x [[/size]]"),
            "<p><span style=\"font-size:120%;\">x</span></p>"
        );
    }

    #[test]
    fn size_block_requires_size_argument() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[size]]text[[/size]]");
        let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::BlockMissingArguments)
        );
    }

    #[test]
    fn size_block_wraps_body_with_style_attribute() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[size 80%]]small[[/size]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let [Element::Container(paragraph)] = tree.elements.as_slice() else {
            panic!("expected paragraph, got {:?}", tree.elements);
        };
        let [Element::Container(size)] = paragraph.elements() else {
            panic!("expected size container, got {:?}", paragraph.elements());
        };

        assert_eq!(size.ctype(), ContainerType::Size);
        assert_eq!(
            size.attributes()
                .get()
                .get("style")
                .map(|value| value.as_ref()),
            Some("font-size:80%;"),
        );
        assert_eq!(size.elements(), &[text!("small")]);
    }

    #[test]
    fn wikidot_size_scope_crosses_structural_blocks_without_wrapping_them() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = concat!(
            "[[size larger]]\n",
            "[[div class=\"outer\"]]\n",
            "header\n",
            "[[div class=\"links\"]]\n",
            "[https://example.com/a A][https://example.com/b B]\n",
            "[[/div]]\n",
            "[[div class=\"content\"]]\n",
            "[[/size]]\n",
            "body\n",
            "[[/div]]\n",
            "[[/div]]\n",
        );
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("<div class=\"outer\">"), "{html}");
        assert!(
            html.contains("<span style=\"font-size:larger;\">header</span>"),
            "{html}"
        );
        assert!(
            html.contains("<div class=\"links\"><p><span style=\"font-size:larger;\"><a"),
            "{html}"
        );
        assert!(
            html.contains("<div class=\"content\"><p><br />\nbody</p>"),
            "{html}"
        );
        assert!(!html.contains("font-size:larger;\">body"), "{html}");
        assert!(
            !html.contains("<span style=\"font-size: larger;\"><div"),
            "{html}"
        );
    }

    #[test]
    fn unmatched_wikidot_size_scope_remains_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[size larger]]text");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert_eq!(html, "<p>[[size larger]]text</p>");
    }

    #[test]
    fn rejected_wikidot_size_preserves_literal_closer_spelling() {
        for (source, expected) in [
            (
                "[[SIZE]]v7 body[[/SIZE]]",
                "<p>[[SIZE]]v7 body[[/SIZE]]</p>",
            ),
            (
                "[[SiZe]]mixed case[[/sIzE]]",
                "<p>[[SiZe]]mixed case[[/sIzE]]</p>",
            ),
            (
                "[[ SIZE ]]spaced opener[[/ SIZE ]]",
                "<p>[[ SIZE ]]spaced opener[<a href=\"/\">SIZE</a>]</p>",
            ),
            (
                "[[SIZE_]]scored variant[[/SIZE_]]",
                "<p>[[SIZE_]]scored variant[[/SIZE_]]</p>",
            ),
            (
                r"[[SIZE bad\ value]]escaped head[[/SiZe]]",
                r"<p>[[SIZE bad\ value]]escaped head[[/SiZe]]</p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
    }

    #[test]
    fn rejected_size_candidates_do_not_rewrite_later_valid_closers() {
        let source = concat!(
            "[[SIZE]]outer ",
            "[[size 80%]]valid[[/size]]",
            " tail[[/SIZE]] ",
            "[[size 90%]]later[[/size]]",
        );
        assert_eq!(
            render_wikidot(source),
            concat!(
                "<p>[[SIZE]]outer ",
                "<span style=\"font-size:80%;\">valid</span>",
                " tail[[/SIZE]] ",
                "<span style=\"font-size:90%;\">later</span>",
                "</p>",
            ),
        );
    }

    #[test]
    fn rejected_size_closer_preservation_stays_bounded() {
        const ROW_COUNT: usize = 2_048;
        let source = "[[SIZE]]body[[/SiZe]]\n".repeat(ROW_COUNT);
        crate::reset_work();
        let html = render_wikidot(&source);
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert_eq!(html.matches("[[SIZE]]body[[/SiZe]]").count(), ROW_COUNT);
    }

    #[test]
    fn invalid_wikidot_size_scopes_claim_their_closers() {
        for (source, expected) in [
            (
                "[[size bad]]outer [[size 120%]]inner[[/size]]",
                "<p>[[size bad]]outer [[size 120%]]inner[[/size]]</p>",
            ),
            (
                "[[size 120%]]a [[size bad]]b [[size 150%]]c[[/size]]d[[/size]]e[[/size]]",
                "<p><span style=\"font-size:120%;\">a [[size bad]]b [[size 150%]]c[[/size]]d[[/size]]e</span></p>",
            ),
            (
                "[[size bad]]outer **bold** [[size 120%]]inner[[/size]]",
                "<p>[[size bad]]outer <strong>bold</strong> [[size 120%]]inner[[/size]]</p>",
            ),
            (
                "[[size bad]]x[[/size]] [[size 120%]]y[[/size]]",
                "<p>[[size bad]]x[[/size]] <span style=\"font-size:120%;\">y</span></p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
    }
}
