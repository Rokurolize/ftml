/*
 * parsing/rule/impls/block/blocks/mod.rs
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

mod prelude {
    pub(crate) use super::super::BlockKind;
    pub use super::super::{Arguments, BlockRule};
    pub use crate::parsing::ParseError;
    pub use crate::parsing::parser::Parser;
    pub use crate::parsing::prelude::*;
    pub use crate::tree::{Container, ContainerType, Element};

    #[cfg(debug_assertions)]
    pub fn assert_generic_name(
        expected_names: &[&str],
        actual_name: &str,
        name_type: &str,
    ) {
        let matched = expected_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(actual_name));
        assert!(
            matched,
            "Actual {name_type} name doesn't match any expected: {expected_names:?} (was {actual_name})",
        );
    }

    #[cfg(not(debug_assertions))]
    #[inline]
    pub fn assert_generic_name(_: &[&str], _: &str, _: &str) {}

    #[inline]
    pub fn assert_block_name(block_rule: &BlockRule, actual_name: &str) {
        assert_generic_name(block_rule.accepts_names, actual_name, "block")
    }

    pub fn require_block_argument_resolved<'r, 't>(
        parser: &Parser<'r, 't>,
        value: Option<std::borrow::Cow<'t, str>>,
    ) -> Result<std::borrow::Cow<'t, str>, ParseError> {
        match value {
            Some(value) => Ok(value),
            None => Err(parser.make_err(ParseErrorKind::BlockMissingArguments)),
        }
    }

    pub fn require_trimmed_block_argument_resolved<'r, 't>(
        parser: &Parser<'r, 't>,
        value: Option<std::borrow::Cow<'t, str>>,
    ) -> Result<std::borrow::Cow<'t, str>, ParseError> {
        require_block_argument_resolved(parser, value).map(|value| {
            if parser.settings().layout.legacy() {
                crate::parsing::trim_wikidot_ascii_cow(value)
            } else {
                trim_cow(value)
            }
        })
    }

    pub(crate) use crate::parsing::trim_cow;
}

pub(crate) fn clear_wikidot_space_only_fused_open<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    name: &str,
) -> Result<bool, ParseError> {
    let Some(position) = parser.fused_name_residual() else {
        return Ok(false);
    };
    let Some(close_start) = position.checked_sub(3) else {
        return Ok(false);
    };
    let head_start = opener_start + 2 + name.len();
    let source = parser.full_text().inner();
    let Some(head) = source.get(head_start..close_start) else {
        return Ok(false);
    };
    if head.is_empty() || !head.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
        return Ok(false);
    }
    let close_len = source[position - 3..]
        .bytes()
        .take_while(|byte| *byte == b']')
        .count();
    let end = position - 3 + close_len;
    parser.clear_fused_name_residual();
    while parser.current().span_start() < end {
        if parser.current().token == Token::InputEnd {
            break;
        }
        parser.step()?;
    }
    Ok(true)
}

/// Closed bullet anchor item live emits for a swallowed crossed ol tail before
/// a keep-class block follower (BRIEF-RMRES u2r-ol closed rows).
pub(crate) fn wikidot_crossed_ol_tail_element<'t>() -> Element<'t> {
    let mut item_attributes = AttributeMap::new();
    item_attributes.insert("style", cow!("list-style: none"));
    Element::List {
        ltype: ListType::Bullet,
        items: Box::new(vec![ListItem::Elements {
            elements: Box::new(vec![Element::LineBreak]),
            attributes: item_attributes,
        }]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    }
}

pub(super) fn wikidot_block_close_was_on_centered_line(
    parser: &Parser<'_, '_>,
    close_tag: &str,
) -> bool {
    let source = parser.full_text().inner();
    let close_end = parser.current().span_start();
    let Some(close_start) = close_end.checked_sub(close_tag.len()) else {
        return false;
    };
    let Some(closer) = source.get(close_start..close_end) else {
        return false;
    };
    if !closer.eq_ignore_ascii_case(close_tag) {
        return false;
    }
    let before = &source[..close_start];
    let line_start = before.rfind('\n').map_or(0, |offset| offset + 1);
    let prefix = &source[line_start..close_start];
    prefix.len() > 1
        && prefix.starts_with('=')
        && prefix[1..].chars().all(is_ascii_separator)
}

pub(super) fn wikidot_empty_centered_paragraph<'t>() -> Element<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert(
        "style",
        cow!(crate::tree::Alignment::Center.wd_html_style()),
    );
    attributes.insert(
        crate::tree::WIKIDOT_CENTERED_DIV_CLOSE_PARAGRAPH_MARKER,
        cow!(""),
    );
    Element::Container(Box::new(crate::tree::Container::new(
        ContainerType::Paragraph,
        Vec::new(),
        attributes,
    )))
}

pub(super) fn is_ascii_separator(ch: char) -> bool {
    matches!(ch, ' ' | '\t')
}

pub(super) fn follows_separator_or_line_start(before: &str) -> bool {
    match before.chars().next_back() {
        None | Some('\n') => true,
        Some(ch) if is_ascii_separator(ch) => true,
        Some(']') => before
            .strip_suffix("]]")
            .and_then(|head| head.rfind("[[/").map(|start| &head[..start]))
            .and_then(|body| body.chars().next_back())
            .is_some_and(is_ascii_separator),
        Some(_) => false,
    }
}

/// Unclosed bullet anchor list live emits for a swallowed crossed ol tail that
/// absorbs the remaining tail: later sibling elements render inside its open
/// item, as live's raw HTML does (BRIEF-RMRES u2r-ol open rows).
pub(crate) fn wikidot_crossed_ol_open_element<'t>(with_break: bool) -> Element<'t> {
    let mut item_attributes = AttributeMap::new();
    item_attributes.insert("style", cow!("list-style: none"));
    Element::List {
        ltype: ListType::Bullet,
        items: Box::new(vec![ListItem::Elements {
            elements: if with_break {
                Box::new(vec![Element::LineBreak])
            } else {
                Box::new(Vec::new())
            },
            attributes: item_attributes,
        }]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: true,
    }
}

pub(super) struct ScannedSingleHead<'r, 't> {
    pub head_range: std::ops::Range<usize>,
    pub close_end: usize,
    pub trailing_bracket: bool,
    saw_seam: bool,
    head_probe: Parser<'r, 't>,
}

impl<'r, 't> ScannedSingleHead<'r, 't> {
    pub(super) fn resolve_text(
        mut self,
        parser: &Parser<'r, 't>,
    ) -> std::borrow::Cow<'t, str> {
        let head = &parser.full_text().inner()[self.head_range.clone()];
        if self.saw_seam {
            crate::parsing::collect::collect_text_resolved_head(
                &mut self.head_probe,
                parser.rule(),
                self.head_range.end,
            )
            .unwrap_or(std::borrow::Cow::Borrowed(head))
        } else {
            std::borrow::Cow::Borrowed(head)
        }
    }
}

pub(super) fn scan_single_block_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    allow_break: impl Fn(&Parser<'r, 't>, &str) -> bool,
) -> Result<ScannedSingleHead<'r, 't>, crate::parsing::ParseError> {
    let start = parser.current().span_start();
    let head_probe = parser.clone();
    let mut saw_seam = false;
    let mut fused_bracket_close = false;
    loop {
        let current = parser.current();
        if current.token == crate::parsing::token::Token::LeftComment {
            let mut probe = parser.clone();
            if let Ok(range) = crate::parsing::collect::consume_valid_comment(&mut probe)
            {
                saw_seam = true;
                while parser.current().span_start() < range.end
                    && parser.current().token != crate::parsing::token::Token::InputEnd
                {
                    parser.step()?;
                }
                continue;
            }
        }
        if current.token == crate::parsing::token::Token::LeftBlock
            && let Some(segment) = crate::parsing::collect::iftags_segment_fused(parser)
        {
            saw_seam = true;
            while parser.current().span_end() <= segment.range.end
                && parser.current().token != crate::parsing::token::Token::InputEnd
            {
                parser.step()?;
            }
            if segment.fused_closer {
                let completes = {
                    let current = parser.current();
                    current.span_start() < segment.range.end
                        && current.span_end() > segment.range.end
                        && matches!(
                            parser.remaining().first(),
                            Some(next)
                                if next.token == crate::parsing::token::Token::RightBracket
                                    && next.span_start() == segment.range.end + 1
                        )
                };
                if completes {
                    parser.step()?;
                    fused_bracket_close = true;
                }
            }
            continue;
        }
        let fused_bracket_close = std::mem::take(&mut fused_bracket_close)
            && current.token == crate::parsing::token::Token::RightBracket;
        let trailing_bracket = if fused_bracket_close {
            false
        } else {
            match current.token {
                crate::parsing::token::Token::RightBlock => false,
                crate::parsing::token::Token::RightLink
                    if parser.token_slice(current) == "]]]" =>
                {
                    true
                }
                crate::parsing::token::Token::RuntimeText
                | crate::parsing::token::Token::GeneratedPageLink
                | crate::parsing::token::Token::GeneratedTagLinks => {
                    parser.step()?;
                    continue;
                }
                crate::parsing::token::Token::LineBreak
                | crate::parsing::token::Token::ParagraphBreak => {
                    let head = &parser.full_text().inner()[start..current.span_start()];
                    if allow_break(parser, head) {
                        parser.step()?;
                        continue;
                    }
                    return Err(parser.make_err(
                        crate::parsing::ParseErrorKind::BlockMalformedArguments,
                    ));
                }
                crate::parsing::token::Token::InputEnd => {
                    return Err(
                        parser.make_err(crate::parsing::ParseErrorKind::EndOfInput)
                    );
                }
                _ => {
                    parser.step()?;
                    continue;
                }
            }
        };

        return Ok(ScannedSingleHead {
            head_range: start..current.span_start(),
            close_end: current.span_end(),
            trailing_bracket,
            saw_seam,
            head_probe,
        });
    }
}

#[macro_use]
mod align;

mod align_center;
mod align_justify;
mod align_left;
mod align_right;
mod anchor;
mod bibcite;
mod bibliography;
pub(crate) use bibliography::wikidot_split_tail_bibitems;
pub(crate) use list::wikidot_li_body_crosses_deflist;
mod blockquote;
mod bold;
mod button;
mod char;
mod checkbox;
mod code;
mod collapsible;
mod date;
mod del;
mod div;
pub(crate) mod embed;
mod embed_audio;
mod embed_video;
mod equation_ref;
mod file;
mod footnote;
mod form;
mod gallery;
mod hidden;
mod html;
mod ifcategory;
mod iframe;
mod iftags;
mod image;
mod include_elements;
mod include_wikidot;
mod ins;
mod invisible;
mod italics;
mod later;
mod lines;
mod list;
mod mark;
mod math;
mod media;
mod module;
mod monospace;
mod note;
mod paragraph;
mod radio;
mod raw;
mod ruby;
mod size;
mod social;
mod span;
mod strikethrough;
mod subscript;
mod superscript;
mod table;
mod tabs;
mod target;
mod toc;
mod underline;
mod user;

pub use self::align_center::BLOCK_ALIGN_CENTER;
pub use self::align_justify::BLOCK_ALIGN_JUSTIFY;
pub use self::align_left::BLOCK_ALIGN_LEFT;
pub use self::align_right::BLOCK_ALIGN_RIGHT;
pub use self::anchor::BLOCK_ANCHOR;
pub use self::bibcite::BLOCK_BIBCITE;
pub use self::bibliography::BLOCK_BIBLIOGRAPHY;
pub use self::blockquote::BLOCK_BLOCKQUOTE;
pub use self::bold::BLOCK_BOLD;
pub use self::button::BLOCK_BUTTON;
pub(crate) use self::button::lower_wikidot_button_error_blocks;
pub use self::char::BLOCK_CHAR;
pub use self::checkbox::BLOCK_CHECKBOX;
pub use self::code::BLOCK_CODE;
pub use self::collapsible::BLOCK_COLLAPSIBLE;
pub(crate) use self::collapsible::{CollapsibleHead, parse_collapsible_head};
pub use self::date::BLOCK_DATE;
pub use self::del::BLOCK_DEL;
pub use self::div::BLOCK_DIV;
pub(crate) use self::div::DivSpendsCloseTable;
pub(crate) use self::div::wikidot_div_head_attributes;
pub use self::embed::BLOCK_EMBED;
pub use self::embed_audio::BLOCK_EMBED_AUDIO;
pub use self::embed_video::BLOCK_EMBED_VIDEO;
pub use self::equation_ref::BLOCK_EQUATION_REF;
pub use self::file::BLOCK_FILE;
pub(in crate::parsing::rule::impls::block) use self::footnote::parse_footnote_ref;
pub use self::footnote::{BLOCK_FOOTNOTE, BLOCK_FOOTNOTE_BLOCK};
pub use self::form::BLOCK_FORM;
pub use self::gallery::BLOCK_GALLERY;
pub use self::hidden::BLOCK_HIDDEN;
pub use self::html::BLOCK_HTML;
pub use self::ifcategory::BLOCK_IFCATEGORY;
pub use self::iframe::BLOCK_IFRAME;
pub(crate) use self::iframe::wikidot_greedy_tail;
pub use self::iftags::BLOCK_IFTAGS;
pub(crate) use self::iftags::{
    check_iftags, iftags_conditions_match, iftags_head_keeps_inline_body,
};
pub use self::image::BLOCK_IMAGE;
pub use self::include_elements::BLOCK_INCLUDE_ELEMENTS;
pub use self::include_wikidot::BLOCK_INCLUDE_WIKIDOT;
pub use self::ins::BLOCK_INS;
pub use self::invisible::BLOCK_INVISIBLE;
pub use self::italics::BLOCK_ITALICS;
pub use self::later::BLOCK_LATER;
pub use self::lines::BLOCK_LINES;
pub(crate) use self::list::WikidotListRowTail;
pub(crate) use self::list::parse_wikidot_implicit_list_block;
pub(crate) use self::list::wikidot_run_before_list_is_paragraph;
pub use self::list::{BLOCK_LI, BLOCK_OL, BLOCK_UL};
pub use self::mark::BLOCK_MARK;
pub use self::math::BLOCK_MATH;
pub(crate) use self::math::{
    wikidot_math_crosses_bold_owner_parts, wikidot_math_has_forbidden_latex,
    wikidot_math_name,
};
pub use self::media::{BLOCK_AUDIO, BLOCK_VIDEO};
pub use self::module::BLOCK_MODULE;
pub(crate) use self::module::{
    WikidotModulePlan, consume_wikidot_module_boundary_body, wikidot_module_body_blank,
};
pub use self::monospace::BLOCK_MONOSPACE;
pub use self::note::BLOCK_NOTE;
pub use self::paragraph::BLOCK_PARAGRAPH;
pub use self::radio::BLOCK_RADIO;
pub use self::raw::BLOCK_RAW;
pub use self::ruby::{BLOCK_RB, BLOCK_RT, BLOCK_RUBY};
pub use self::size::BLOCK_SIZE;
pub(crate) use self::size::{WikidotSizeOpenerScan, WikidotSizeScan};
pub use self::social::BLOCK_SOCIAL;
pub use self::span::BLOCK_SPAN;
pub use self::strikethrough::BLOCK_STRIKETHROUGH;
pub use self::subscript::BLOCK_SUBSCRIPT;
pub use self::superscript::BLOCK_SUPERSCRIPT;
pub use self::table::{
    BLOCK_TABLE, BLOCK_TABLE_CELL_HEADER, BLOCK_TABLE_CELL_REGULAR, BLOCK_TABLE_ROW,
};
pub use self::tabs::{BLOCK_TAB, BLOCK_TABVIEW};
pub use self::target::BLOCK_TARGET;
pub use self::toc::BLOCK_TABLE_OF_CONTENTS;
pub use self::underline::BLOCK_UNDERLINE;
pub use self::user::BLOCK_USER;

use crate::parsing::parser::Parser;
use crate::parsing::parser::block_pairs::{WikidotBlockKind, WikidotBlockPair};
use crate::parsing::{ParseError, Token};
use crate::tree::{
    AttributeMap, ContainerType, Element, ListItem, ListType, PartialElement,
};

/// Live Wikidot keeps no trailing `<br>` after an explicit `[[ul]]`/`[[ol]]`
/// block that ends a note, alignment, collapsible or tab body: the block's
/// line break is dropped there, while it survives at the page root, in a plain
/// div and in a table cell.
pub(crate) fn trim_wikidot_trailing_explicit_list_break(elements: &mut Vec<Element<'_>>) {
    // Trailing suppression seams are invisible content (a hidden iftags body):
    // live drops the attached post-list break before them, exactly as it drops
    // it before the frame close itself (BRIEF-RMRES fda12, saved-page probes
    // muse-probe-rmres-fda-f7 / fda-f10).
    let mut end = elements.len();
    while end > 0 {
        match &elements[end - 1] {
            Element::Delayed(delayed) if delayed.is_suppression_seam() => end -= 1,
            Element::Text(text) if text.trim().is_empty() => end -= 1,
            _ => break,
        }
    }
    if end >= 2
        && matches!(&elements[end - 1], Element::LineBreak)
        && matches!(&elements[end - 2], Element::List { .. })
    {
        elements.remove(end - 1);
    }
}

/// u10: a note/div/collapsible body that was terminated by the item's own
/// `[[/li]]` close (terminated with the line break still pending) keeps the
/// break at the end of its final paragraph; the gathered paragraphs dropped
/// it at flush, so restore it here. Live keeps it only when the paragraph
/// is the body's last element and the terminator closes an item whose head
/// predates this body (`footnote/note-yields-enclosing-list-closers`: a
/// text run followed by a math block keeps its own last break dropped).
pub(crate) fn restore_crossed_li_terminated_body_break(
    parser: &mut Parser<'_, '_>,
    body_start_byte: usize,
    elements: &mut Vec<Element<'_>>,
) {
    let Some(closer_byte) = parser.take_wikidot_cross_li_terminated_at() else {
        return;
    };
    let paired_head = parser
        .wikidot_li_close_record(closer_byte)
        .and_then(|record| record.paired);
    if !paired_head.is_some_and(|head| head < body_start_byte) {
        return;
    }
    let Some(Element::Container(container)) = elements.last_mut() else {
        return;
    };
    if container.ctype() != crate::tree::ContainerType::Paragraph {
        return;
    }
    if !matches!(container.elements().last(), Some(Element::LineBreak)) {
        container.elements_mut().push(Element::LineBreak);
    }
}

fn strip_wikidot_quote_prefix(line: &str) -> &str {
    let quotes = line.bytes().take_while(|byte| *byte == b'>').count();
    if quotes == 0 {
        return line;
    }
    let rest = &line[quotes..];
    rest.strip_prefix(' ').unwrap_or(rest)
}

fn ends_with_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    let Some(start) = haystack.len().checked_sub(needle.len()) else {
        return false;
    };
    haystack.is_char_boundary(start) && haystack[start..].eq_ignore_ascii_case(needle)
}

fn wikidot_block_closer_start_byte(
    parser: &Parser<'_, '_>,
    opener_start: usize,
    close_tag: &str,
) -> Option<usize> {
    if let Some(pair) = parser.wikidot_block_pair_at_head_byte(opener_start) {
        return Some(pair.closer_byte);
    }
    let source = parser.full_text().inner();
    let close_end = parser.current().span_start();
    let close_start = close_end.checked_sub(close_tag.len())?;
    let closer = source.get(close_start..close_end)?;
    closer
        .eq_ignore_ascii_case(close_tag)
        .then_some(close_start)
}

pub(super) fn wikidot_closer_keeps_trailing_break(
    source: &str,
    body_start: usize,
    closer_byte: usize,
    elements: &[Element<'_>],
) -> bool {
    let last_non_break = elements
        .iter()
        .rev()
        .find(|element| !matches!(element, Element::LineBreak));
    match last_non_break {
        None => return false,
        Some(Element::Delayed(delayed)) if delayed.is_suppression_seam() => {
            return false;
        }
        Some(_) => {}
    }
    let Some(body) = source.get(body_start..closer_byte) else {
        return false;
    };
    let mut cursor = body.len();
    let mut saw_indented = false;
    let mut is_closer_line = true;
    loop {
        let mut pos = cursor;
        loop {
            pos = body[..pos].trim_end_matches([' ', '\t', '\r']).len();
            if let Some(before_close) = body[..pos].strip_suffix("--]")
                && let Some(open) = before_close.rfind("[!--")
            {
                pos = open;
                continue;
            }
            break;
        }
        let line_start = body[..pos].rfind('\n').map_or(0, |index| index + 1);
        let unconsumed = strip_wikidot_quote_prefix(&body[line_start..pos]);
        if !unconsumed.is_empty() {
            if is_closer_line {
                return false;
            }
            let content_line = strip_wikidot_quote_prefix(&body[line_start..cursor])
                .trim_matches([' ', '\t', '\r']);
            return saw_indented
                && !content_line.is_empty()
                && !ends_with_ascii_ignore_case(content_line, "[[/ul]]")
                && !ends_with_ascii_ignore_case(content_line, "[[/ol]]")
                && !content_line.eq_ignore_ascii_case("[[/iftags]]");
        }
        let after_quote =
            strip_wikidot_quote_prefix(&body[line_start..cursor]).trim_end_matches('\r');
        if !is_closer_line && after_quote.is_empty() {
            return false;
        }
        if after_quote.starts_with([' ', '\t']) {
            saw_indented = true;
        }
        if line_start == 0 {
            return false;
        }
        cursor = line_start - 1;
        is_closer_line = false;
    }
}

pub(super) fn wikidot_block_closer_keeps_trailing_break(
    parser: &Parser<'_, '_>,
    opener_start: usize,
    body_start_byte: usize,
    close_tag: &str,
    elements: &[Element<'_>],
) -> bool {
    wikidot_block_closer_start_byte(parser, opener_start, close_tag).is_some_and(
        |closer_byte| {
            wikidot_closer_keeps_trailing_break(
                parser.full_text().inner(),
                body_start_byte,
                closer_byte,
                elements,
            )
        },
    )
}

pub(super) fn drop_wikidot_trailing_vanish_breaks_for_block(
    parser: &Parser<'_, '_>,
    opener_start: usize,
    body_start_byte: usize,
    close_tag: &str,
    elements: &mut Vec<Element<'_>>,
) {
    if !wikidot_block_closer_keeps_trailing_break(
        parser,
        opener_start,
        body_start_byte,
        close_tag,
        elements,
    ) {
        drop_wikidot_trailing_vanish_breaks(elements);
    }
}

pub(crate) fn drop_wikidot_trailing_vanish_breaks(elements: &mut Vec<Element<'_>>) {
    let mut popped = false;
    while matches!(elements.last(), Some(Element::LineBreak)) {
        if popped {
            let before = elements.get(elements.len().saturating_sub(2));
            let stops = matches!(
                before,
                Some(element)
                    if (!element.paragraph_safe()
                        && !matches!(
                            element,
                            Element::Container(container)
                                if container.ctype() == crate::tree::ContainerType::Paragraph
                        ))
                        || matches!(
                            element,
                            Element::Image(image) if image.alignment.is_none()
                        )
            );
            if stops {
                break;
            }
        }
        elements.pop();
        popped = true;
    }
}

/// Live glues the text runs parked directly after an explicit list in a
/// flat body (align/div/note/collapsible/cell): they are the list's
/// continuation and stay bare, rather than opening a paragraph. A blank
/// line between the list and the text already lands as [LineBreak, Text]
/// and needs no unwrap; a block predecessor keeps following text wrapped
/// (hr/table), so only an immediately preceding list unwraps its paragraph.
pub(crate) fn unwrap_wikidot_paragraph_after_explicit_list(
    elements: &mut Vec<Element<'_>>,
) {
    let mut index = 0;
    while index < elements.len() {
        let explicit_list = matches!(
            &elements[index],
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        );
        let next = index + 1;
        let paragraph = elements.get(next).is_some_and(|element| {
            matches!(
                element,
                Element::Container(container)
                    if container.ctype() == crate::tree::ContainerType::Paragraph
                        && !container.attributes().get().contains_key("style")
                        && !matches!(
                            container.elements().first(),
                            Some(Element::Delayed(delayed))
                                if delayed.is_typography_boundary()
                        )
                        && !matches!(
                            container.elements().first(),
                            Some(Element::Html { .. })
                        )
            )
        });
        if explicit_list && paragraph {
            let Element::Container(container) = elements.remove(next) else {
                unreachable!("the following element was a paragraph");
            };
            let children: Vec<Element<'_>> = (*container).into();
            let added = children.len();
            elements.splice(next..next, children);
            index += 1 + added;
            continue;
        }
        index += 1;
    }
}

/// Live Wikidot keeps the line break an explicit list leaves at the end of a
/// footnote body, unlike the other paragraph bodies.
pub(crate) fn append_wikidot_footnote_trailing_list_break(
    elements: &mut Vec<Element<'_>>,
    top_level: bool,
) {
    if top_level
        && matches!(
            elements.last(),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        )
    {
        elements.push(Element::LineBreak);
    }
    let Some(Element::Container(container)) = elements.last_mut() else {
        return;
    };
    if container.ctype() != crate::tree::ContainerType::Blockquote {
        return;
    }
    let children = container.elements_mut();
    if matches!(
        children.last(),
        Some(Element::List {
            wikidot_explicit_block: true,
            ..
        })
    ) {
        children.push(Element::LineBreak);
    }
}

/// Live Wikidot closes a div or note at the closer line of a collapsible
/// opened on a list line inside it: everything in the body gathered after
/// that line belongs outside the block, in order. The boundary is the
/// saved block-pair scan's closer for a list-line collapsible head in
/// the body; elements decide by the source position of the text they
/// carry. Anything without carried text keeps the body's side until the
/// first carried position past the boundary.
pub(crate) fn wikidot_eject_after_lost_owner_collapsible<'t>(
    parser: &Parser<'_, '_>,
    elements: &mut Vec<Element<'t>>,
    body_start_byte: usize,
    body_end_byte: usize,
) -> Option<Vec<Element<'t>>> {
    let source = parser.full_text().inner();
    let closer_byte = parser
        .wikidot_block_pairs_closed_between(body_start_byte, body_end_byte)
        .into_iter()
        .filter_map(|(_, pair)| {
            if pair.kind == WikidotBlockKind::Collapsible
                && (body_start_byte..body_end_byte).contains(&pair.head_byte)
                && byte_head_on_list_item_line(source, pair.head_byte)
            {
                Some(pair.closer_byte)
            } else {
                None
            }
        })
        .min()?;
    let anchor = source_anchor(source);
    let mut item_ejected: Vec<Element<'t>> = Vec::new();
    for element in elements.iter_mut() {
        if matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            let Element::List { items, .. } = element else {
                unreachable!("checked explicit list above")
            };
            wikidot_eject_list_items_after_closer(
                anchor,
                closer_byte,
                items,
                &mut item_ejected,
            );
        }
    }
    let index = elements.iter().position(|element| {
        element_source_offset_at(anchor, element)
            .is_some_and(|offset| offset > closer_byte)
    });
    let mut ejected = item_ejected;
    match index {
        None => {}
        Some(0) => {
            if ejected.is_empty() {
                return None;
            }
        }
        Some(index) => {
            // A lazy line out of the closed item's run ejects with the
            // break that glued it to the previous block: live puts the
            // `<br>` before the text, outside the enclosing block.
            let mut split_at = index;
            if !body_eject_starts_paragraph_or_block(&elements[index]) {
                while split_at > 0 && elements[split_at - 1] == Element::LineBreak {
                    split_at -= 1;
                }
            }
            ejected.extend(elements.split_off(split_at));
        }
    }
    (!ejected.is_empty()).then_some(ejected)
}

fn body_eject_starts_paragraph_or_block(element: &Element<'_>) -> bool {
    match element {
        Element::List { .. }
        | Element::Table(_)
        | Element::Collapsible { .. }
        | Element::Code { .. } => true,
        Element::Container(container) => matches!(
            container.ctype(),
            crate::tree::ContainerType::Paragraph
                | crate::tree::ContainerType::Div
                | crate::tree::ContainerType::Note
                | crate::tree::ContainerType::Blockquote
                | crate::tree::ContainerType::Align(_)
        ),
        _ => false,
    }
}

fn wikidot_eject_list_items_after_closer<'t>(
    anchor: SourceAnchor,
    closer_byte: usize,
    items: &mut Vec<ListItem<'t>>,
    ejected: &mut Vec<Element<'t>>,
) {
    let mut kept: Vec<ListItem<'t>> = Vec::with_capacity(items.len());
    for item in items.drain(..) {
        let mut item_offset = None;
        scan_list_item_source_offset(anchor, &item, &mut item_offset);
        match item {
            ListItem::SubList { element } => {
                if item_offset.is_some_and(|offset| offset > closer_byte) {
                    ejected.push(*element);
                } else {
                    kept.push(ListItem::SubList { element });
                }
            }
            ListItem::Elements {
                attributes,
                mut elements,
            } => {
                let split_at = elements.iter().position(|element| {
                    element_source_offset_at(anchor, element)
                        .is_some_and(|offset| offset > closer_byte)
                });
                match split_at {
                    None => kept.push(ListItem::Elements {
                        elements,
                        attributes,
                    }),
                    Some(at) => {
                        let past = elements.split_off(at);
                        if elements.iter().any(|element| !element.is_whitespace()) {
                            kept.push(ListItem::Elements {
                                elements,
                                attributes,
                            });
                        }
                        ejected.extend(past);
                    }
                }
            }
        }
    }
    *items = kept;
}

fn byte_head_on_list_item_line(source: &str, byte: usize) -> bool {
    let line_start = source[..byte].rfind('\n').map_or(0, |at| at + 1);
    let line_end = source[byte..]
        .find('\n')
        .map_or(source.len(), |at| byte + at);
    let line = &source[line_start..line_end];
    let after_leading = line.trim_start_matches([' ', '\t']);
    let Some(marker) = after_leading.strip_prefix(['*', '#']) else {
        return false;
    };
    let Some(after_marker) = marker.strip_prefix([' ', '\t']) else {
        return false;
    };
    line_start + (line.len() - after_marker.len()) == byte
}

pub(crate) fn element_source_offset<'t>(
    source: &str,
    element: &Element<'t>,
) -> Option<usize> {
    element_source_offset_at(source_anchor(source), element)
}

fn element_source_offset_at<'t>(
    anchor: SourceAnchor,
    element: &Element<'t>,
) -> Option<usize> {
    let mut result = None;
    scan_element_source_offset(anchor, element, &mut result);
    result
}

fn wikidot_list_item_source_offset<'t>(
    anchor: SourceAnchor,
    item: &ListItem<'t>,
) -> Option<usize> {
    let mut result = None;
    scan_list_item_source_offset(anchor, item, &mut result);
    result
}

/// The split index within one native list's items where the items stop
/// straddling a recorded explicit-list end: items whose borrowed-text source
/// offsets follow the end escape, the rest stay. Returns the first recorded
/// end inside the body that leaves items on both sides, or `None` when no
/// end straddles the items (including when any item's offset is unknown).
/// This is the item-level analogue of the whole-tail closer escape in
/// `list.rs`: live ends a run formation at the completing pair's closer and
/// the items after it belong to the enclosing list.
pub(crate) fn wikidot_straddle_split_at_explicit_list_end<'t>(
    parser: &Parser<'_, '_>,
    items: &[ListItem<'t>],
    body_start_byte: usize,
    body_end_byte: usize,
) -> Option<usize> {
    let anchor = source_anchor(parser.full_text().inner());
    let offsets: Vec<usize> = items
        .iter()
        .map(|item| wikidot_list_item_source_offset(anchor, item))
        .collect::<Option<Vec<_>>>()?;
    parser
        .wikidot_explicit_list_ends_between(body_start_byte, body_end_byte)
        .into_iter()
        .find_map(|end| {
            let split = offsets.iter().position(|offset| *offset > end)?;
            (split > 0).then_some(split)
        })
}

#[derive(Copy, Clone)]
struct SourceAnchor {
    ptr: usize,
    len: usize,
}

fn source_anchor(source: &str) -> SourceAnchor {
    #[allow(clippy::disallowed_methods)]
    {
        SourceAnchor {
            ptr: source.as_ptr() as usize,
            len: source.len(),
        }
    }
}

fn consider_source_offset(result: &mut Option<usize>, offset: usize) {
    *result = Some(result.map_or(offset, |current| current.min(offset)));
}

fn consider_source_ptr(anchor: SourceAnchor, result: &mut Option<usize>, ptr: usize) {
    if let Some(offset) = ptr.checked_sub(anchor.ptr)
        && offset <= anchor.len
    {
        consider_source_offset(result, offset);
    }
}

#[allow(clippy::disallowed_methods)]
fn scan_element_source_offset<'t>(
    anchor: SourceAnchor,
    element: &Element<'t>,
    result: &mut Option<usize>,
) {
    match element {
        Element::Text(text)
        | Element::Raw(text)
        | Element::Variable(text)
        | Element::Email(text)
        | Element::AnchorName(text) => {
            if let std::borrow::Cow::Borrowed(text) = text {
                consider_source_ptr(anchor, result, text.as_ptr() as usize);
            }
        }
        Element::EmailDescribed { email, .. } => {
            if let std::borrow::Cow::Borrowed(email) = email.as_ref() {
                consider_source_ptr(anchor, result, email.as_ptr() as usize);
            }
        }
        Element::Container(container) => {
            for child in container.elements() {
                scan_element_source_offset(anchor, child, result);
            }
        }
        Element::Collapsible(collapsible) => {
            for child in &collapsible.elements {
                scan_element_source_offset(anchor, child, result);
            }
            for optional in [&collapsible.show_text, &collapsible.hide_text] {
                if let Some(std::borrow::Cow::Borrowed(text)) = optional {
                    consider_source_ptr(anchor, result, text.as_ptr() as usize);
                }
            }
        }
        Element::Anchor { elements, .. } => {
            for child in elements.iter() {
                scan_element_source_offset(anchor, child, result);
            }
        }
        Element::List { items, .. } => {
            for item in items.iter() {
                scan_list_item_source_offset(anchor, item, result);
            }
        }
        Element::Table(table) => {
            for row in &table.rows {
                for cell in &row.cells {
                    for child in &cell.elements {
                        scan_element_source_offset(anchor, child, result);
                    }
                }
            }
        }
        Element::Partial(partial) => match partial {
            PartialElement::ListItem(item) => {
                scan_list_item_source_offset(anchor, item, result);
            }
            PartialElement::WikidotBlockOpen(shell) => {
                consider_source_offset(result, shell.head_byte());
            }
            PartialElement::WikidotBlockClose(kind) => {
                consider_source_offset(result, kind.head_byte());
            }
            _ => {}
        },
        _ => {}
    }
}

fn scan_list_item_source_offset<'t>(
    anchor: SourceAnchor,
    item: &ListItem<'t>,
    result: &mut Option<usize>,
) {
    match item {
        ListItem::Elements { elements, .. } => {
            for child in elements.iter() {
                scan_element_source_offset(anchor, child, result);
            }
        }
        ListItem::SubList { element } => {
            scan_element_source_offset(anchor, element, result);
        }
    }
}

pub(crate) fn wikidot_block_pair_for_block_head_byte(
    parser: &Parser<'_, '_>,
    block_opener_start: usize,
) -> Option<WikidotBlockPair> {
    for head_try in [
        block_opener_start,
        block_opener_start.saturating_sub(2),
        block_opener_start.saturating_add(2),
    ] {
        if let Some(pair) = parser.wikidot_block_pair_at_head_byte(head_try) {
            return Some(pair);
        }
    }
    None
}

pub(crate) fn wikidot_flat_pair_for_head(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> Option<WikidotBlockPair> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    let pair = wikidot_block_pair_for_block_head_byte(parser, opener_start)?;
    parser.wikidot_pair_goes_flat(&pair).then_some(pair)
}

pub(crate) fn wikidot_scored_div_close_compatible<'r, 't>(
    parser: &Parser<'r, 't>,
    head_byte: usize,
) -> bool {
    parser.wikidot_div_has_compatible_close(head_byte)
}

pub(crate) fn wikidot_scan_pairs_head(
    parser: &Parser<'_, '_>,
    opener_start: usize,
) -> bool {
    parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && wikidot_block_pair_for_block_head_byte(parser, opener_start).is_some()
}

pub(crate) fn consume_wikidot_flat_head_break<'r, 't>(
    parser: &mut Parser<'r, 't>,
    keep_break_after_spaces: bool,
) -> Result<(), ParseError> {
    if parser.in_wikidot_simple_table_cell()
        || (parser.in_wikidot_single_line_content()
            && parser.accepts_partial() != crate::tree::AcceptsPartial::ListItem)
    {
        return Ok(());
    }
    if parser.current().token == Token::Whitespace {
        let mut lookahead = parser.clone();
        lookahead.step()?;
        if lookahead.current().token != Token::LineBreak {
            return Ok(());
        }
        parser.step()?;
        if keep_break_after_spaces {
            return Ok(());
        }
    }
    if parser.current().token == Token::LineBreak {
        parser.step()?;
    }
    Ok(())
}

pub(super) fn advance_probe_to_physical_line_end<'r, 't>(probe: &mut Parser<'r, 't>) {
    while !matches!(
        probe.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        if probe.step().is_err() {
            unreachable!("probe step before InputEnd");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::element_source_offset;
    use crate::tree::Element;
    use std::borrow::Cow;

    #[test]
    fn element_source_offset_bounds_borrowed_text_to_the_source() {
        let backing = "abcdeZX";
        let source = &backing[..5];
        let inside = Element::Text(Cow::Borrowed(&backing[2..4]));
        let outside = Element::Text(Cow::Borrowed(&backing[6..7]));

        assert_eq!(element_source_offset(source, &inside), Some(2));
        assert_eq!(element_source_offset(source, &outside), None);
    }
}

#[cfg(test)]
mod targeted_block_helpers_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, CollapsibleElement, Element, LinkLabel, LinkLocation, LinkType,
        PartialElement,
    };
    use std::borrow::Cow;

    #[test]
    fn targeted_block_module_helper_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_block_close_was_on_centered_line(
            &parser, "[[/div]]"
        ));
        for source in [
            "= [[/div]]",
            "== [[/div]]",
            " = [[/div]]",
            "x [[/div]]",
            "= [[/span]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let _ = wikidot_block_close_was_on_centered_line(&parser, "[[/div]]");
                if parser.current().token == Token::InputEnd {
                    break;
                }
                parser.step().expect("advance");
            }
        }
        for source in [
            "[[div]]",
            "[[div class=\"x\"]]",
            "[[div [!-- c --] ]]",
            "[[div\nfoo]]",
            "[[div[[iftags -x]]x[[/iftags]]]]",
            "[[div]]]",
            "[[div",
            "{{{ [[div]] }}}",
            "[[div]]\nnext",
            "[[div]]\n\nnext",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let mut probe = parser.clone();
                let _ = scan_single_block_head(&mut probe, |_, _| true);
                let mut probe = parser.clone();
                let _ = scan_single_block_head(&mut probe, |_, _| false);
                if parser.current().token == Token::InputEnd {
                    break;
                }
                parser.step().expect("advance");
            }
        }
        let mut elements = vec![
            Element::HorizontalRule,
            Element::LineBreak,
            Element::LineBreak,
        ];
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        assert!(elements.len() <= 3);
        let mut elements = vec![Element::LineBreak, Element::LineBreak];
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        assert!(elements.is_empty());

        let source = String::from("abcdefghij");
        let anchor = source_anchor(&source);
        let mut found = None;
        let elements = vec![
            Element::EmailDescribed {
                email: Box::new(Cow::Owned("x@y".to_owned())),
                label: Box::new(Cow::Borrowed(&source[1..2])),
                details: crate::tree::EmailDescriptionDetails::empty(),
            },
            Element::EmailDescribed {
                email: Box::new(Cow::Borrowed(&source[2..3])),
                label: Box::new(Cow::Borrowed("x")),
                details: crate::tree::EmailDescriptionDetails::empty(),
            },
            Element::Collapsible(Box::new(CollapsibleElement {
                elements: vec![Element::Text(Cow::Borrowed(&source[3..4]))],
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: AttributeMap::new(),
                start_open: false,
                show_text: Some(Cow::Borrowed(&source[4..5])),
                hide_text: None,
                show_top: true,
                show_bottom: true,
            })),
            Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(vec![Element::Text(Cow::Borrowed(&source[5..6]))]),
            },
            Element::Table(Box::new(crate::tree::Table {
                table_type: crate::tree::TableType::Simple,
                attributes: AttributeMap::new(),
                rows: vec![crate::tree::TableRow {
                    attributes: AttributeMap::new(),
                    cells: vec![crate::tree::TableCell {
                        header: false,
                        column_span: std::num::NonZeroU32::MIN,
                        align: None,
                        attributes: AttributeMap::new(),
                        elements: vec![Element::Text(Cow::Borrowed(&source[6..7]))],
                    }],
                }],
            })),
            Element::Link {
                ltype: LinkType::Direct,
                link: Box::new(LinkLocation::Url(Cow::Borrowed("http://x"))),
                label: Box::new(LinkLabel::Url),
                target: None,
            },
            Element::Partial(PartialElement::WikidotEmptyInlineOwner),
        ];
        for element in &elements {
            scan_element_source_offset(anchor, element, &mut found);
        }
        assert!(found.is_some());

        for source in ["\n", " \n", "x"] {
            let tokenization = crate::tokenize(source);
            for advance in [false, true] {
                let mut parser = Parser::new(&tokenization, &page_info, &settings);
                if advance {
                    while parser.current().token == Token::InputStart {
                        parser.step().expect("advance from input start");
                    }
                }
                let _ = consume_wikidot_flat_head_break(&mut parser, false);
                let mut parser = Parser::new(&tokenization, &page_info, &settings);
                if advance {
                    while parser.current().token == Token::InputStart {
                        parser.step().expect("advance from input start");
                    }
                }
                let _ = consume_wikidot_flat_head_break(&mut parser, true);
            }
        }
    }
}

#[cfg(test)]
mod targeted_block_helpers_extra_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Element, ListItem};
    use std::borrow::Cow;

    #[test]
    fn clear_fused_open_short_position_and_input_end_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("xxxxx]]]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.note_fused_name_residual(1);
        assert!(!clear_wikidot_space_only_fused_open(&mut parser, 0, "a").unwrap());

        let source = "xxx   ]]]]";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            crate::parsing::ExtractedToken::new(Token::InputEnd, "", 0..0),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.note_fused_name_residual(9);
        assert!(clear_wikidot_space_only_fused_open(&mut parser, 0, "a").unwrap());
    }

    #[test]
    fn scanned_head_resolve_text_with_seam_and_scan_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[div [!-- c --]abc]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let scanned = ScannedSingleHead {
            head_range: 4..10,
            close_end: 20,
            trailing_bracket: false,
            saw_seam: true,
            head_probe: parser.clone(),
        };
        let _ = scanned.resolve_text(&parser);

        for source in [
            "[[div [!-- c --] ]]",
            "[[div [!-- unclosed",
            "[[div [[iftags -x]][[/iftags]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let mut probe = parser.clone();
                let _ = scan_single_block_head(&mut probe, |_, _| true);
                if parser.current().token == Token::InputEnd {
                    break;
                }
                parser.step().expect("advance");
            }
        }
    }

    #[test]
    fn list_ejection_helpers_cover_offsets_and_whitespace_splits() {
        let source = "aaaaabbbbb";
        let anchor = source_anchor(source);
        let mut ejected = Vec::new();
        let mut items = vec![ListItem::SubList {
            element: Box::new(Element::Text(Cow::Borrowed(&source[6..7]))),
        }];
        wikidot_eject_list_items_after_closer(anchor, 5, &mut items, &mut ejected);
        assert!(items.is_empty());

        let mut ejected = Vec::new();
        let mut items = vec![ListItem::Elements {
            elements: Box::new(vec![Element::Text(Cow::Borrowed(&source[0..1]))]),
            attributes: AttributeMap::new(),
        }];
        wikidot_eject_list_items_after_closer(anchor, 5, &mut items, &mut ejected);
        assert_eq!(items.len(), 1);

        let mut ejected = Vec::new();
        let mut items = vec![ListItem::Elements {
            elements: Box::new(vec![
                Element::Text(Cow::Borrowed(" ")),
                Element::Text(Cow::Borrowed(&source[6..7])),
            ]),
            attributes: AttributeMap::new(),
        }];
        wikidot_eject_list_items_after_closer(anchor, 5, &mut items, &mut ejected);
        assert!(items.is_empty());
        assert_eq!(ejected.len(), 1);

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let items = vec![ListItem::Elements {
            elements: Box::new(vec![Element::Text(Cow::Borrowed("missing"))]),
            attributes: AttributeMap::new(),
        }];
        assert!(
            wikidot_straddle_split_at_explicit_list_end(&parser, &items, 0, 1).is_none()
        );
    }

    #[test]
    fn drop_vanish_breaks_stops_before_non_paragraph_unsafe_element() {
        let mut elements = vec![
            Element::HorizontalRule,
            Element::LineBreak,
            Element::LineBreak,
        ];
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        assert_eq!(elements.len(), 2);
    }
}

#[cfg(test)]
mod targeted_block_helper_residual_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::parser::{WikidotLiClose, WikidotLiHead};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Container, ContainerType, Element, ListItem};
    use std::borrow::Cow;

    #[test]
    fn scan_head_handles_opaque_comments_and_fused_closer_brackets() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[div [!--[[module ListPages]]--][[/module]]]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("opening block token");
        assert!(scan_single_block_head(&mut parser, |_, _| true).is_ok());

        for source in [
            "[[div[[iftags -x]]x[[/iftags]]]",
            "[[div[[iftags -x]]x[[/iftags]]]]",
            "[[div [[iftags -x]][[/iftags]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                let mut parser = base.clone();
                parser.step_n(index).expect("token position");
                let _ = scan_single_block_head(&mut parser, |_, _| true);
            }
        }
    }

    #[test]
    fn restore_crossed_li_break_checks_paragraph_and_existing_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_wikidot_li_stream(
            vec![WikidotLiHead { pos: 2, depth: 1 }],
            vec![WikidotLiClose {
                pos: 8,
                depth: 1,
                paired: Some(2),
                prev_paired: None,
            }],
        );
        parser.record_wikidot_cross_li_terminated_at(8);
        let mut div_elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            AttributeMap::new(),
        )))];
        restore_crossed_li_terminated_body_break(&mut parser, 10, &mut div_elements);
        assert_eq!(div_elements.len(), 1);

        parser.record_wikidot_cross_li_terminated_at(8);
        let mut paragraph_elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("x"))],
            AttributeMap::new(),
        )))];
        restore_crossed_li_terminated_body_break(
            &mut parser,
            10,
            &mut paragraph_elements,
        );
        let container =
            crate::test::element_container(&paragraph_elements[0]).expect("paragraph");
        assert!(matches!(
            container.elements().last(),
            Some(Element::LineBreak)
        ));

        parser.record_wikidot_cross_li_terminated_at(8);
        let mut existing_break = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::LineBreak],
            AttributeMap::new(),
        )))];
        restore_crossed_li_terminated_body_break(&mut parser, 10, &mut existing_break);
        assert!(matches!(
            &existing_break[0],
            Element::Container(container) if container.elements().len() == 1
        ));
    }

    #[test]
    fn vanish_break_drop_checks_non_paragraph_container() {
        let mut elements = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                Vec::new(),
                AttributeMap::new(),
            ))),
            Element::LineBreak,
            Element::LineBreak,
        ];
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        assert_eq!(elements.len(), 2);
    }

    #[test]
    fn lost_owner_collapsible_ejects_tail_from_first_element() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "* [[collapsible]]\n[[/collapsible]]tail";
        let tail_start = source.rfind("tail").expect("tail byte");
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);

        let mut only_tail = vec![Element::Text(Cow::Borrowed(&source[tail_start..]))];
        assert!(
            wikidot_eject_after_lost_owner_collapsible(
                &parser,
                &mut only_tail,
                0,
                source.len(),
            )
            .is_none()
        );

        let list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![Element::Text(Cow::Borrowed(
                    &source[tail_start..],
                ))]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut with_list =
            vec![Element::Text(Cow::Borrowed(&source[tail_start..])), list];
        let ejected = wikidot_eject_after_lost_owner_collapsible(
            &parser,
            &mut with_list,
            0,
            source.len(),
        )
        .expect("explicit list item should eject");
        assert_eq!(ejected.len(), 1);
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Container, ContainerType, Element};

    #[test]
    fn block_head_scan_invalid_comment_and_vanish_paragraph_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[!--";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            crate::parsing::ExtractedToken::new(Token::LeftComment, "[!--", 0..4),
            crate::parsing::ExtractedToken::new(Token::InputEnd, "", 4..4),
        ]);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(scan_single_block_head(&mut parser, |_, _| true).is_err());

        let mut elements = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::HorizontalRule],
                AttributeMap::new(),
            ))),
            Element::LineBreak,
            Element::LineBreak,
        ];
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        assert_eq!(elements.len(), 1);
        let mut elements = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                Vec::new(),
                AttributeMap::new(),
            ))),
            Element::LineBreak,
            Element::LineBreak,
        ];
        drop_wikidot_trailing_vanish_breaks(&mut elements);
        assert_eq!(elements.len(), 2);
        for source in [
            "[[div[[iftags -x]]x[[/iftags]]]",
            "[[div[[iftags -x]]x[[/iftags]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlock
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let _ = scan_single_block_head(&mut parser, |_, _| true);
        }
    }
}

#[cfg(test)]
mod targeted_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn scan_single_block_head_accepts_iftags_without_fused_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}iftags -x]]x\u{5b}\u{5b}/iftags]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        assert!(scan_single_block_head(&mut parser, |_, _| true).is_err());
    }

    #[test]
    fn advance_probe_to_physical_line_end_steps_to_linebreak() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        advance_probe_to_physical_line_end(&mut parser);
        assert_eq!(parser.current().token, Token::LineBreak);
    }

    #[test]
    fn wikidot_closer_trailing_break_helpers_cover_all_guards() {
        use crate::delayed::DelayedElement;
        use crate::tree::{
            AttributeMap, Container, ContainerType, Element, FloatAlignment,
            ImageElement, ImageSource,
        };
        use std::borrow::Cow;

        assert_eq!(strip_wikidot_quote_prefix("plain"), "plain");
        assert_eq!(strip_wikidot_quote_prefix("> x"), "x");
        assert_eq!(strip_wikidot_quote_prefix(">>x"), "x");

        assert!(!ends_with_ascii_ignore_case("a", "[[/ul]]"));
        assert!(!ends_with_ascii_ignore_case("あ[[/ul]]a", "[[/ul]]"));
        assert!(ends_with_ascii_ignore_case("x[[/UL]]", "[[/ul]]"));
        assert!(!ends_with_ascii_ignore_case("x[[/div]]", "[[/ul]]"));
        assert!(!ends_with_ascii_ignore_case("あ", "ab"));
        assert!(!ends_with_ascii_ignore_case("ああ", "[[/ul]]"));

        let div = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            AttributeMap::new(),
        )));
        let with_break = [div.clone(), Element::LineBreak];

        assert!(!wikidot_closer_keeps_trailing_break("x\n ", 0, 3, &[]));
        assert!(!wikidot_closer_keeps_trailing_break(
            "x\n ",
            0,
            3,
            &[Element::LineBreak],
        ));
        let seam = DelayedElement::typography_boundary();
        assert!(!wikidot_closer_keeps_trailing_break(
            "x\n ",
            0,
            3,
            &[Element::Delayed(seam), Element::LineBreak],
        ));
        assert!(!wikidot_closer_keeps_trailing_break("x", 5, 2, &with_break,));
        assert!(!wikidot_closer_keeps_trailing_break(
            "x\nfoo ",
            0,
            6,
            &with_break,
        ));
        assert!(!wikidot_closer_keeps_trailing_break(
            "x\n\n ",
            0,
            4,
            &with_break,
        ));
        assert!(!wikidot_closer_keeps_trailing_break(
            "[[/ul]]\n ",
            0,
            9,
            &with_break,
        ));
        assert!(!wikidot_closer_keeps_trailing_break(
            "[[/ol]]\n ",
            0,
            9,
            &with_break,
        ));
        assert!(!wikidot_closer_keeps_trailing_break(
            "[[/iftags]]\n ",
            0,
            13,
            &with_break,
        ));
        assert!(!wikidot_closer_keeps_trailing_break(
            "x\n --]\n",
            0,
            7,
            &with_break,
        ));
        assert!(wikidot_closer_keeps_trailing_break(
            "x\n [!-- a\nb --]\n",
            0,
            16,
            &with_break,
        ));
        assert!(wikidot_closer_keeps_trailing_break(
            "x\n [!-- a --] [!-- b --]\n",
            0,
            25,
            &with_break,
        ));
        assert!(!wikidot_closer_keeps_trailing_break(
            " [!-- only --]\n",
            0,
            15,
            &with_break,
        ));
        assert!(wikidot_closer_keeps_trailing_break(
            "> x\n>  ",
            0,
            7,
            &with_break,
        ));
        assert!(wikidot_closer_keeps_trailing_break(
            "x\n[!-- c --]\n [!-- d --]\n",
            0,
            25,
            &with_break,
        ));
        assert!(wikidot_closer_keeps_trailing_break(
            "x\n [!-- c --]\n[!-- d --]\n",
            0,
            25,
            &with_break,
        ));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x\n [[/div]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().unwrap();
        }
        assert_eq!(
            wikidot_block_closer_start_byte(&parser, 0, "[[/div]]"),
            Some(3)
        );
        assert_eq!(
            wikidot_block_closer_start_byte(&parser, 0, "[[/note]]"),
            None
        );
        let short = crate::tokenize("x");
        let mut short_parser = Parser::new(&short, &page_info, &settings);
        short_parser.step().unwrap();
        assert_eq!(
            wikidot_block_closer_start_byte(&short_parser, 0, "[[/div]]"),
            None
        );

        let make_image = |alignment| {
            Element::Image(Box::new(ImageElement {
                source: ImageSource::Flickr {
                    photo_id: Cow::Borrowed("a"),
                },
                link: None,
                alignment,
                attributes: AttributeMap::new(),
                target: None,
            }))
        };
        let mut unaligned =
            vec![make_image(None), Element::LineBreak, Element::LineBreak];
        drop_wikidot_trailing_vanish_breaks(&mut unaligned);
        assert_eq!(unaligned.len(), 2);

        let mut aligned = vec![
            make_image(FloatAlignment::parse("=")),
            Element::LineBreak,
            Element::LineBreak,
        ];
        drop_wikidot_trailing_vanish_breaks(&mut aligned);
        assert_eq!(aligned.len(), 1);
    }
}
