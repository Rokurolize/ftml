/*
 * parsing/collect/consume.rs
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

use super::generic::collect_before;
use super::prelude::*;
use crate::parsing::{ParagraphSplitEntry, ParagraphSplitKind};

fn delimiter_inert_block_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
) -> Option<Element<'t>> {
    if parser.settings().layout.legacy() || !matches!(rule.name(), "bold" | "italics") {
        return None;
    }
    let name = parser.block_head_name_here()?;
    if !matches!(name.as_str(), "div" | "blockquote" | "code") {
        return None;
    }
    parser.take_block_head_text().ok()?
}

pub fn collect_consume<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> ParseResult<'r, 't, Vec<Element<'t>>> {
    let success = collect_consume_keep(parser, rule, closes, invalids, kind)?;
    Ok(success.map(|(elements, _)| elements))
}

pub fn collect_consume_keep<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> ParseResult<'r, 't, (Vec<Element<'t>>, &'r ExtractedToken<'t>)> {
    let mut all_elements = Vec::new();

    let mut comment_line_break_pending = false;
    let collection = collect(parser, rule, closes, invalids, kind, |parser| {
        if is_list_crossing_format_rule(rule)
            && parser.current().token == Token::ParagraphBreak
        {
            if !parser.settings().layout.legacy() {
                return Err(parser.make_err(kind.unwrap_or(ParseErrorKind::RuleFailed)));
            }
            if parser.in_wikidot_span_body()
                || parser.in_wikidot_size_body()
                || parser.in_wikidot_anchor_body()
            {
                return Err(parser.make_err(kind.unwrap_or(ParseErrorKind::RuleFailed)));
            }
            return wikidot_format_body_post_list_blank(parser, &mut all_elements, kind);
        }
        let in_triple_run_preamble = closes.iter().any(|condition| {
            matches!(
                condition,
                ParseCondition::TripleRunClose {
                    token,
                    run_start,
                    close_byte,
                    ..
                } if parser.current().token == *token
                    && parser.current().span_start() >= *run_start
                    && parser.current().span_end() <= *close_byte
            )
        });
        let drop_line_break = comment_line_break_pending;
        comment_line_break_pending = false;
        let comment_line = parser.settings().layout.legacy()
            && parser.current().token == Token::LeftComment
            && parser.start_of_line();
        let success = if in_triple_run_preamble {
            let slice = parser.token_slice(parser.current());
            parser.step()?;
            if let Some(Element::Text(last)) = all_elements.last_mut() {
                let mut merged = last.to_string();
                merged.push_str(slice);
                *last = std::borrow::Cow::Owned(merged);
                ParseSuccess::new(Elements::None, Vec::new(), true)
            } else {
                ParseSuccess::new(Elements::Single(text!(slice)), Vec::new(), true)
            }
        } else {
            match delimiter_inert_block_head(parser, rule) {
                Some(element) => {
                    ParseSuccess::new(Elements::Single(element), Vec::new(), true)
                }
                None => consume(parser)?,
            }
        };
        if comment_line
            && matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            )
        {
            comment_line_break_pending = true;
        }
        Ok(success.map(|elements| {
            if !(drop_line_break
                && matches!(elements, Elements::Single(Element::LineBreak))
                && matches!(all_elements.last(), Some(Element::LineBreak)))
            {
                append_elements(&mut all_elements, elements);
            }
        }))
    })?;
    let split_close_leftover = collection.split_close_leftover.clone();
    let (last, errors, paragraph_safe) = collection.into();
    if parser.settings().layout.legacy() {
        collapse_adjacent_ascii_spaces(&mut all_elements);
        collapse_post_list_break_pair(&mut all_elements);
    }

    let item = (all_elements, last);
    let mut success = ParseSuccess::new(item, errors, paragraph_safe);
    success.split_close_leftover = split_close_leftover;
    Ok(success)
}

pub struct CollectSplitSegment<'t> {
    pub elements: Vec<Element<'t>>,
    pub paragraph_safe: bool,
    pub kind: ParagraphSplitKind,
}

pub struct SplitEscapeLayout<'t> {
    pub elements: Vec<Element<'t>>,
    pub entries: Vec<ParagraphSplitEntry>,
    pub paragraph_safe: bool,
}

pub struct CollectSplitEscape<'t> {
    pub segments: Vec<CollectSplitSegment<'t>>,
}

impl<'t> CollectSplitEscape<'t> {
    pub fn into_layout(self) -> SplitEscapeLayout<'t> {
        let mut flat = Vec::new();
        let mut entries = Vec::new();
        let mut safe = true;
        let last_index = self.segments.len() - 1;
        for (index, segment) in self.segments.into_iter().enumerate() {
            safe &= segment.paragraph_safe;
            let mut count = segment.elements.len();
            let ends_with_break =
                matches!(segment.elements.last(), Some(Element::LineBreak));
            flat.extend(segment.elements);
            if index < last_index && !ends_with_break {
                flat.push(Element::LineBreak);
                count += 1;
            }
            entries.push((count, segment.paragraph_safe, segment.kind));
        }
        SplitEscapeLayout {
            elements: flat,
            entries,
            paragraph_safe: safe,
        }
    }
}

pub fn collect_consume_keep_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> ParseResult<
    'r,
    't,
    (
        Vec<Element<'t>>,
        &'r ExtractedToken<'t>,
        Option<CollectSplitEscape<'t>>,
    ),
> {
    collect_consume_keep_split_with_terminator(parser, rule, closes, invalids, kind, true)
}

pub(crate) fn collect_consume_before_keep_split<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> ParseResult<
    'r,
    't,
    (
        Vec<Element<'t>>,
        &'r ExtractedToken<'t>,
        Option<CollectSplitEscape<'t>>,
    ),
> {
    collect_consume_keep_split_with_terminator(
        parser, rule, closes, invalids, kind, false,
    )
}

fn collect_consume_keep_split_with_terminator<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
    consume_terminator: bool,
) -> ParseResult<
    'r,
    't,
    (
        Vec<Element<'t>>,
        &'r ExtractedToken<'t>,
        Option<CollectSplitEscape<'t>>,
    ),
> {
    let mut item_elements = Vec::new();
    let mut escape: Option<Vec<CollectSplitSegment<'t>>> = None;

    let mut comment_line_break_pending = false;
    let collection = {
        let step = |parser: &mut Parser<'r, 't>| {
            // A list marker that begins its source line is a block boundary: live
            // closes an open inline span/size scope there and reopens it for the
            // next item (saved pages muse-probe-cop-b22-*). A gate consumed by
            // this list-item or definition-list value collect therefore joins
            // its body item lines into the surrounding run even while an inline
            // scope is open.
            parser.set_gate_items_allowed(true);
            let drop_line_break = comment_line_break_pending;
            comment_line_break_pending = false;
            let comment_line = parser.settings().layout.legacy()
                && parser.current().token == Token::LeftComment
                && parser.start_of_line();
            let success = match delimiter_inert_block_head(parser, rule) {
                Some(element) => {
                    ParseSuccess::new(Elements::Single(element), Vec::new(), true)
                }
                None => consume(parser)?,
            };
            if comment_line
                && matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                )
            {
                comment_line_break_pending = true;
            }
            let ParseSuccess {
                item: elements,
                errors,
                paragraph_safe: step_safe,
                paragraph_split,
                ..
            } = success;
            let single_line_break =
                matches!(elements, Elements::Single(Element::LineBreak));
            match &mut escape {
                Some(segments) => {
                    let tail = segments.last_mut().expect("escape has a last segment");
                    tail.paragraph_safe &= step_safe;
                    if !(drop_line_break
                        && single_line_break
                        && matches!(tail.elements.last(), Some(Element::LineBreak)))
                    {
                        append_elements(&mut tail.elements, elements);
                    }
                }
                None => {
                    let split = paragraph_split.filter(|split| {
                        split.len() >= 2
                            && split.iter().map(|(count, _, _)| count).sum::<usize>()
                                == elements.len()
                    });
                    match split {
                        Some(split) => {
                            let flat = elements_into_vec(elements);
                            let mut iter = flat.into_iter();
                            let mut segments = Vec::new();
                            for (index, (count, segment_safe, kind)) in
                                split.into_iter().enumerate()
                            {
                                let mut segment: Vec<Element<'t>> =
                                    iter.by_ref().take(count).collect();
                                if index == 0 {
                                    while matches!(
                                        segment.last(),
                                        Some(Element::LineBreak)
                                    ) {
                                        segment.pop();
                                    }
                                    item_elements.append(&mut segment);
                                } else {
                                    segments.push(CollectSplitSegment {
                                        elements: segment,
                                        paragraph_safe: segment_safe,
                                        kind,
                                    });
                                }
                            }
                            escape = Some(segments);
                        }
                        None => {
                            let break_at = {
                                let flat: &[Element<'t>] = elements.as_ref();
                                flat.iter()
                                    .position(|element| {
                                        matches!(element, Element::LineBreak)
                                    })
                                    .filter(|&index| {
                                        flat[index + 1..].iter().any(|element| {
                                            !matches!(element, Element::Delayed(_))
                                        })
                                    })
                            };
                            match break_at {
                                Some(index) => {
                                    let flat = elements_into_vec(elements);
                                    let mut iter = flat.into_iter();
                                    item_elements.extend(iter.by_ref().take(index));
                                    let rest: Vec<Element<'t>> = iter.skip(1).collect();
                                    escape = Some(vec![CollectSplitSegment {
                                        elements: rest,
                                        paragraph_safe: step_safe,
                                        kind: ParagraphSplitKind::Paragraph,
                                    }]);
                                }
                                None => {
                                    if !(drop_line_break
                                        && single_line_break
                                        && matches!(
                                            item_elements.last(),
                                            Some(Element::LineBreak)
                                        ))
                                    {
                                        item_elements.extend(elements);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(ParseSuccess::new((), errors, step_safe))
        };
        if consume_terminator {
            collect(parser, rule, closes, invalids, kind, step)?
        } else {
            super::generic::collect_before(parser, rule, closes, invalids, kind, step)?
        }
    };
    let split_close_leftover = collection.split_close_leftover.clone();
    let (last, errors, paragraph_safe) = collection.into();
    if parser.settings().layout.legacy() {
        collapse_adjacent_ascii_spaces(&mut item_elements);
        if let Some(segments) = &mut escape {
            for segment in segments.iter_mut() {
                collapse_adjacent_ascii_spaces(&mut segment.elements);
            }
        }
    }

    let item = (
        item_elements,
        last,
        escape.map(|segments| CollectSplitEscape { segments }),
    );
    let mut success = ParseSuccess::new(item, errors, paragraph_safe);
    success.split_close_leftover = split_close_leftover;
    Ok(success)
}

pub fn collect_consume_before<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    closes: &[ParseCondition],
    invalids: &[ParseCondition],
    kind: Option<ParseErrorKind>,
) -> ParseResult<'r, 't, (Vec<Element<'t>>, &'r ExtractedToken<'t>)> {
    let mut all_elements = Vec::new();

    let collection = collect_before(parser, rule, closes, invalids, kind, |parser| {
        consume(parser)?.map_ok(|elements| append_elements(&mut all_elements, elements))
    })?;
    let split_close_leftover = collection.split_close_leftover.clone();
    let (last, errors, paragraph_safe) = collection.into();
    if parser.settings().layout.legacy() {
        collapse_adjacent_ascii_spaces(&mut all_elements);
    }

    let mut success = ParseSuccess::new((all_elements, last), errors, paragraph_safe);
    success.split_close_leftover = split_close_leftover;
    Ok(success)
}

fn collapse_adjacent_ascii_spaces(elements: &mut Vec<Element<'_>>) {
    let mut previous_was_space = false;
    elements.retain(|element| {
        let is_space = matches!(element, Element::Text(text) if text.as_ref() == " ");
        let keep = !is_space || !previous_was_space;
        previous_was_space = is_space;
        keep
    });
}

fn is_list_crossing_format_rule(rule: Rule) -> bool {
    matches!(
        rule.name(),
        "bold"
            | "italics"
            | "underline"
            | "strikethrough-dash"
            | "strikethrough-tilde"
            | "superscript"
            | "subscript"
            | "monospace"
    )
}

fn wikidot_format_body_post_list_blank<'r, 't>(
    parser: &mut Parser<'r, 't>,
    all_elements: &mut Vec<Element<'t>>,
    kind: Option<ParseErrorKind>,
) -> ParseResult<'r, 't, ()> {
    let last = all_elements
        .iter_mut()
        .rev()
        .find(|element| !matches!(element, Element::LineBreak | Element::LineBreaks(_)));
    let Some(Element::List {
        wikidot_explicit_block: true,
        attributes,
        ..
    }) = last
    else {
        return Err(parser.make_err(kind.unwrap_or(ParseErrorKind::RuleFailed)));
    };
    attributes.insert(
        crate::tree::WIKIDOT_LIST_POST_BLANK_GAP_MARKER,
        std::borrow::Cow::Borrowed(""),
    );
    parser.step()?;
    all_elements.push(Element::LineBreak);
    Ok(ParseSuccess::new((), Vec::new(), true))
}

fn collapse_post_list_break_pair(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index + 2 < elements.len() {
        if matches!(
            &elements[index],
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && elements[index + 1] == Element::LineBreak
            && elements[index + 2] == Element::LineBreak
        {
            let marked = match &elements[index] {
                Element::List { attributes, .. } => attributes
                    .get()
                    .contains_key(crate::tree::WIKIDOT_LIST_POST_BLANK_GAP_MARKER),
                _ => unreachable!(),
            };
            if marked {
                elements.remove(index + 2);
            } else {
                elements.remove(index + 2);
                elements.remove(index + 1);
            }
        } else {
            index += 1;
        }
    }
}

fn elements_into_vec<'t>(elements: Elements<'t>) -> Vec<Element<'t>> {
    match elements {
        Elements::Multiple(elements) => elements,
        Elements::Single(element) => vec![element],
        Elements::None => Vec::new(),
    }
}

fn append_elements<'t>(all_elements: &mut Vec<Element<'t>>, elements: Elements<'t>) {
    match elements {
        Elements::None => all_elements.reserve(0),
        Elements::Single(element) => all_elements.push(element),
        Elements::Multiple(mut elements) => {
            if all_elements.is_empty() {
                *all_elements = elements;
            } else {
                all_elements.append(&mut elements);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::rule::impls::RULE_TEXT;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn append_elements_adopts_first_multiple_vector() {
        let mut all_elements = Vec::new();
        append_elements(&mut all_elements, Elements::None);
        assert!(all_elements.is_empty());

        append_elements(
            &mut all_elements,
            Elements::Multiple(vec![text!("a"), text!("b")]),
        );

        let capacity = all_elements.capacity();

        append_elements(&mut all_elements, Elements::Single(text!("c")));
        append_elements(&mut all_elements, Elements::Multiple(vec![text!("d")]));

        assert_eq!(
            all_elements,
            vec![text!("a"), text!("b"), text!("c"), text!("d")],
        );
        assert!(all_elements.capacity() >= capacity);
    }

    #[test]
    fn collect_before_leaves_the_owner_terminator_unconsumed() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("alpha]]tail");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier follows input start");

        let success = collect_consume_before(
            &mut parser,
            RULE_TEXT,
            &[ParseCondition::current(Token::RightBlock)],
            &[],
            None,
        )
        .expect("collection stops before the owner terminator");
        let ((elements, terminator), errors, paragraph_safe) = success.into();

        assert_eq!(elements, vec![text!("alpha")]);
        assert_eq!(terminator.token, Token::RightBlock);
        assert_eq!(parser.current().token, Token::RightBlock);
        assert!(errors.is_empty());
        assert!(paragraph_safe);
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::parsing::rule::impls::{RULE_BOLD, RULE_LIST, RULE_TEXT};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn triple_run_preamble_merges_into_existing_text_and_starts_new_text() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("x*");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("identifier should follow input start");
        let close = ParseCondition::TripleRunClose {
            token: Token::BulletItem,
            open_end: 1,
            run_start: 1,
            close_byte: 2,
        };
        let error = collect_consume_keep(&mut parser, RULE_TEXT, &[close], &[], None)
            .expect_err("collection should end at input end");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);

        let tokenization = crate::tokenize("*");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("bullet token should follow input start");
        let close = ParseCondition::TripleRunClose {
            token: Token::BulletItem,
            open_end: 0,
            run_start: 0,
            close_byte: 1,
        };
        let error = collect_consume_keep(&mut parser, RULE_TEXT, &[close], &[], None)
            .expect_err("collection should end at input end");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);
    }

    #[test]
    fn split_collect_uses_inert_block_head_and_tracks_comment_line() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("[[div]]x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("block opener should follow input start");
        let error = collect_consume_keep_split(&mut parser, RULE_BOLD, &[], &[], None)
            .err()
            .expect("collection should reach input end");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);

        let tokenization = crate::tokenize("[!--c--]\n\nx");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("comment should follow input start");
        let error = collect_consume_keep_split(&mut parser, RULE_BOLD, &[], &[], None)
            .err()
            .expect("collection should reach input end");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);

        let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[div]]x");
        let mut parser = Parser::new(&tokenization, &page_info, &wikijump);
        parser
            .step()
            .expect("block opener should follow input start");
        let result = collect_consume_keep_split(
            &mut parser,
            RULE_BOLD,
            &[ParseCondition::current(Token::InputEnd)],
            &[],
            None,
        );
        assert!(result.is_ok());
    }

    #[test]
    fn split_collect_drops_comment_line_breaks_in_escape_and_item_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("\n+ H\nplain\n[!--c--]\nX");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("line break should follow input start");
        parser.enter_wikidot_span_body(false);
        parser.push_body_end_boundary(&["li"], false);
        let result = collect_consume_keep_split(&mut parser, RULE_LIST, &[], &[], None);
        assert!(result.is_err());

        let tokenization = crate::tokenize("\n[!--c--]\nX");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("line break should follow input start");
        let result = collect_consume_keep_split(&mut parser, RULE_LIST, &[], &[], None);
        assert!(result.is_err());
    }

    #[test]
    fn elements_into_vec_handles_none() {
        assert!(elements_into_vec(Elements::None).is_empty());
        assert_eq!(
            elements_into_vec(Elements::Single(text!("a"))),
            vec![text!("a")]
        );
        assert_eq!(
            elements_into_vec(Elements::Multiple(vec![text!("a"), text!("b")])),
            vec![text!("a"), text!("b")]
        );
    }
}
