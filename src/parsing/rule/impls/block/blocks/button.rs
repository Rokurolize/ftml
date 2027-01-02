/*
 * parsing/rule/impls/block/blocks/button.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::super::parser::wikidot_trim_argument_fragment;
use super::prelude::*;
use crate::parsing::discard_wikidot_controls;
use crate::parsing::rule::impls::block::parser::{
    parse_wikidot_attributes, try_consume_wikidot_earlier_construct,
};
use crate::tree::{
    Alignment, AttributeMap, ColorElement, StandaloneButton, StandaloneButtonAction,
    TagAlteration, WIKIDOT_BUTTON_ERROR_MARKER, is_safe_standalone_button_style,
};
use std::borrow::Cow;
use std::mem;
use std::ops::Range;

const MAX_BUTTON_HEAD_BYTES: usize = 1024 * 1024;
const WIKIDOT_TOKEN_SENTINEL: &str = "\u{E000}FTML_WIKIDOT_TOKEN\u{E000}";

pub const BLOCK_BUTTON: BlockRule = BlockRule {
    kind: BlockKind::Button,
    name: "block-button",
    accepts_names: &["button"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: false,
    parse_fn,
};

enum ParsedButton<'t> {
    Active(StandaloneButton<'t>),
    Unknown(Cow<'t, str>),
    MissingSetTagsText,
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    _opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing standalone button block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Button doesn't allow star flag");
    assert!(!flag_score, "Button doesn't allow score flag");
    assert_block_name(&BLOCK_BUTTON, name);

    parser.check_page_syntax()?;

    if !in_head {
        return Err(parser.make_err(ParseErrorKind::BlockMissingArguments));
    }

    let legacy = parser.settings().layout.legacy();
    let before_state = legacy.then(|| parser.get_mutable_state());
    let scanned = match scan_button_head(parser, legacy) {
        Ok(scanned) => scanned,
        Err(err) => {
            if let Some(state) = before_state {
                parser.reset_mutable_state(state);
            }
            return Err(err);
        }
    };
    let trailing_bracket = scanned.trailing_bracket;
    let has_generated_input = scanned.has_generated_input;
    let has_earlier_tokens = !scanned.earlier_token_ranges.is_empty();
    let head = &parser.full_text().inner()[scanned.head_range.clone()];
    if has_generated_input || head.len() > MAX_BUTTON_HEAD_BYTES {
        if let Some(state) = before_state {
            parser.reset_mutable_state(state);
        }
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }

    let head = scanned.resolve_text(parser);

    let element = match head {
        Cow::Borrowed(head) => {
            match parse_button_head(head, legacy, has_earlier_tokens) {
                Some(ParsedButton::Active(button)) => {
                    Element::StandaloneButton(Box::new(button))
                }
                Some(ParsedButton::Unknown(action)) => {
                    unknown_button_error(action, legacy)
                }
                Some(ParsedButton::MissingSetTagsText) => {
                    missing_set_tags_text_error(legacy)
                }
                None => {
                    if let Some(state) = before_state {
                        parser.reset_mutable_state(state);
                    }
                    return Err(parser.make_err(ParseErrorKind::BlockMissingArguments));
                }
            }
        }
        Cow::Owned(head) => match parse_button_head(&head, legacy, has_earlier_tokens) {
            Some(ParsedButton::Active(button)) => {
                Element::StandaloneButton(Box::new(button.to_owned()))
            }
            Some(ParsedButton::Unknown(action)) => {
                unknown_button_error(Cow::Owned(action.into_owned()), legacy)
            }
            Some(ParsedButton::MissingSetTagsText) => missing_set_tags_text_error(legacy),
            None => {
                if let Some(state) = before_state {
                    parser.reset_mutable_state(state);
                }
                return Err(parser.make_err(ParseErrorKind::BlockMissingArguments));
            }
        },
    };
    parser.step()?;

    if trailing_bracket {
        ok!(Elements::Multiple(vec![element, text!("]")]))
    } else {
        success_elements(element)
    }
}

struct ScannedButtonHead<'r, 't> {
    head_range: Range<usize>,
    trailing_bracket: bool,
    has_generated_input: bool,
    saw_seam: bool,
    earlier_token_ranges: Vec<Range<usize>>,
    head_probe: Parser<'r, 't>,
}

impl<'r, 't> ScannedButtonHead<'r, 't> {
    fn resolve_text(mut self, parser: &Parser<'r, 't>) -> Cow<'t, str> {
        let source = parser.full_text().inner();
        if self.earlier_token_ranges.is_empty() {
            let head = &source[self.head_range.clone()];
            return if self.saw_seam {
                crate::parsing::collect::collect_text_resolved_head(
                    &mut self.head_probe,
                    parser.rule(),
                    self.head_range.end,
                )
                .unwrap_or(Cow::Borrowed(head))
            } else {
                Cow::Borrowed(head)
            };
        }

        let mut out = String::with_capacity(self.head_range.len());
        let mut cursor = self.head_range.start;
        for range in self.earlier_token_ranges {
            if range.start > cursor {
                if self.saw_seam {
                    while self.head_probe.current().span_start() < cursor
                        && self.head_probe.current().token != Token::InputEnd
                    {
                        let _ = self.head_probe.step();
                    }
                    let segment = crate::parsing::collect::collect_text_resolved_head(
                        &mut self.head_probe,
                        parser.rule(),
                        range.start,
                    )
                    .unwrap_or(Cow::Borrowed(&source[cursor..range.start]));
                    out.push_str(&segment);
                } else {
                    out.push_str(&source[cursor..range.start]);
                }
            }
            out.push_str(WIKIDOT_TOKEN_SENTINEL);
            cursor = range.end;
        }
        if cursor < self.head_range.end {
            if self.saw_seam {
                while self.head_probe.current().span_start() < cursor
                    && self.head_probe.current().token != Token::InputEnd
                {
                    let _ = self.head_probe.step();
                }
                let segment = crate::parsing::collect::collect_text_resolved_head(
                    &mut self.head_probe,
                    parser.rule(),
                    self.head_range.end,
                )
                .unwrap_or(Cow::Borrowed(&source[cursor..self.head_range.end]));
                out.push_str(&segment);
            } else {
                out.push_str(&source[cursor..self.head_range.end]);
            }
        }
        Cow::Owned(out)
    }
}

fn scan_button_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    legacy: bool,
) -> Result<ScannedButtonHead<'r, 't>, ParseError> {
    let start = parser.current().span_start();
    let head_probe = parser.clone();
    let mut saw_seam = false;
    let mut fused_bracket_close = false;
    let mut has_generated_input = false;
    let mut earlier_token_ranges = Vec::new();

    loop {
        let current = parser.current();
        if current.token == Token::LeftComment {
            let mut probe = parser.clone();
            if let Ok(range) = crate::parsing::collect::consume_valid_comment(&mut probe)
            {
                saw_seam = true;
                while parser.current().span_start() < range.end
                    && parser.current().token != Token::InputEnd
                {
                    parser.step()?;
                }
                continue;
            }
        }
        if current.token == Token::LeftBlock
            && let Some(segment) = crate::parsing::collect::iftags_segment_fused(parser)
        {
            saw_seam = true;
            while parser.current().span_end() <= segment.range.end
                && parser.current().token != Token::InputEnd
            {
                if matches!(
                    parser.current().token,
                    Token::RuntimeText
                        | Token::GeneratedPageLink
                        | Token::GeneratedTagLinks
                ) {
                    has_generated_input = true;
                }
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
                                if next.token == Token::RightBracket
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
        if legacy {
            let construct_start = current.span_start();
            if try_consume_wikidot_earlier_construct(parser, false, true)? {
                earlier_token_ranges.push(construct_start..parser.current().span_start());
                continue;
            }
        }
        let fused_bracket_close = std::mem::take(&mut fused_bracket_close)
            && current.token == Token::RightBracket;
        let trailing_bracket = if fused_bracket_close {
            false
        } else {
            match current.token {
                Token::RightBlock => false,
                Token::RightLink if parser.token_slice(current) == "]]]" => true,
                Token::RuntimeText
                | Token::GeneratedPageLink
                | Token::GeneratedTagLinks => {
                    has_generated_input = true;
                    parser.step()?;
                    continue;
                }
                Token::LineBreak | Token::ParagraphBreak => {
                    if legacy {
                        parser.step()?;
                        continue;
                    }
                    return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
                }
                Token::InputEnd => {
                    return Err(parser.make_err(ParseErrorKind::EndOfInput));
                }
                _ => {
                    parser.step()?;
                    continue;
                }
            }
        };

        return Ok(ScannedButtonHead {
            head_range: start..current.span_start(),
            trailing_bracket,
            has_generated_input,
            saw_seam,
            earlier_token_ranges,
            head_probe,
        });
    }
}

fn parse_button_head(
    head: &str,
    wikidot: bool,
    has_earlier_tokens: bool,
) -> Option<ParsedButton<'_>> {
    let head = if wikidot {
        head.trim_start_matches(is_wikidot_set_tags_separator)
    } else {
        wikidot_trim_argument_fragment(head)
    };
    if head.is_empty() {
        return None;
    }

    let action_end = if wikidot {
        head.find(is_wikidot_set_tags_separator)
    } else {
        head.find([' ', '\t'])
    }
    .unwrap_or(head.len());
    let raw_action = &head[..action_end];
    if wikidot && !is_valid_wikidot_button_action(raw_action) {
        return None;
    }
    let raw_tail = &head[action_end..];
    if wikidot && !raw_tail.is_empty() && (raw_tail.len() == 1 || raw_tail == "\r\n") {
        return None;
    }
    let tail = wikidot_trim_argument_fragment(raw_tail);
    let action = normalize_button_type(raw_action);

    if action.as_ref() == "set-tags" {
        // REFCORR296 (#857): live Wikidot only parses positional `+/-` tag
        // modifiers when the raw type is hyphenated `set-tags` (case-insensitive),
        // not `set_tags`.
        let parse_modifiers = !wikidot || raw_action.eq_ignore_ascii_case("set-tags");
        return Some(parse_set_tags(
            tail,
            wikidot,
            has_earlier_tokens,
            parse_modifiers,
        ));
    }

    let mut arguments = parse_wikidot_attributes(tail);
    let label =
        wikidot_button_attr(arguments.get("text"), wikidot, has_earlier_tokens, true)
            .unwrap_or_else(|| {
                Cow::Borrowed(default_button_label(&action).unwrap_or(""))
            });
    let class =
        wikidot_button_attr(arguments.get("class"), wikidot, has_earlier_tokens, false);
    let style =
        wikidot_button_attr(arguments.get("style"), wikidot, has_earlier_tokens, false)
            .filter(|value| {
                (wikidot && has_earlier_tokens && value.is_empty())
                    || is_safe_standalone_button_style(value)
            });

    let action = match action.as_ref() {
        "edit" => StandaloneButtonAction::Edit,
        "edit-append" => StandaloneButtonAction::EditAppend,
        "edit-sections" => StandaloneButtonAction::EditSections,
        "history" => StandaloneButtonAction::History,
        "print" => StandaloneButtonAction::Print,
        "files" => StandaloneButtonAction::Files,
        "tags" => StandaloneButtonAction::Tags,
        "source" => StandaloneButtonAction::Source,
        "talk" => StandaloneButtonAction::Talk,
        "backlinks" => StandaloneButtonAction::Backlinks,
        "rename" => StandaloneButtonAction::Rename,
        "delete" => StandaloneButtonAction::Delete,
        "parent" => StandaloneButtonAction::Parent,
        "edit-meta" => StandaloneButtonAction::EditMeta,
        "watchers" => StandaloneButtonAction::Watchers,
        "site-tools" => StandaloneButtonAction::SiteTools,
        "lock-page" => StandaloneButtonAction::LockPage,
        _ => return Some(ParsedButton::Unknown(action)),
    };

    Some(ParsedButton::Active(StandaloneButton {
        action,
        label,
        class,
        style,
    }))
}

fn parse_set_tags(
    mut tail: &str,
    wikidot: bool,
    has_earlier_tokens: bool,
    parse_modifiers: bool,
) -> ParsedButton<'_> {
    let mut alterations = Vec::new();
    if parse_modifiers {
        loop {
            tail = if wikidot {
                tail.trim_start_matches(is_wikidot_set_tags_separator)
            } else {
                wikidot_trim_argument_fragment(tail)
            };
            let end = if wikidot {
                tail.find(is_wikidot_set_tags_separator)
            } else {
                tail.find([' ', '\t'])
            }
            .unwrap_or(tail.len());
            let token = &tail[..end];
            if wikidot && token.contains(['\'', '"', '=', '&', '<', '>']) {
                break;
            }
            let alteration = match token {
                "-*" => Some(TagAlteration::ClearVisible),
                "-_*" => Some(TagAlteration::ClearHidden),
                token if token.len() > 1 && token.starts_with('+') => {
                    set_tags_value(token, wikidot).map(TagAlteration::Add)
                }
                token if token.len() > 1 && token.starts_with('-') => {
                    set_tags_value(token, wikidot).map(TagAlteration::Remove)
                }
                _ => None,
            };
            let Some(alteration) = alteration else {
                break;
            };
            alterations.push(alteration);
            tail = &tail[end..];
        }
    }

    let mut arguments = parse_wikidot_attributes(tail);
    let label = if wikidot {
        let Some(raw_text) = arguments.get("text") else {
            return ParsedButton::MissingSetTagsText;
        };
        let cleaned = if has_earlier_tokens && raw_text.contains(WIKIDOT_TOKEN_SENTINEL) {
            Cow::Borrowed("")
        } else {
            discard_wikidot_controls(raw_text)
        };
        if cleaned.is_empty() || cleaned.as_ref() == "0" {
            Cow::Borrowed("")
        } else {
            cleaned
        }
    } else {
        let Some(label) = nonempty(arguments.get("text")) else {
            return ParsedButton::MissingSetTagsText;
        };
        label
    };
    let class =
        wikidot_button_attr(arguments.get("class"), wikidot, has_earlier_tokens, false);
    let style =
        wikidot_button_attr(arguments.get("style"), wikidot, has_earlier_tokens, false)
            .filter(|value| {
                (wikidot && has_earlier_tokens && value.is_empty())
                    || is_safe_standalone_button_style(value)
            });
    ParsedButton::Active(StandaloneButton {
        action: StandaloneButtonAction::SetTags(alterations),
        label,
        class,
        style,
    })
}

fn normalize_button_type(action: &str) -> Cow<'_, str> {
    if action
        .bytes()
        .all(|byte| !byte.is_ascii_uppercase() && byte != b'_')
    {
        Cow::Borrowed(action)
    } else {
        Cow::Owned(
            action
                .chars()
                .map(|character| {
                    if character == '_' {
                        '-'
                    } else {
                        character.to_ascii_lowercase()
                    }
                })
                .collect(),
        )
    }
}

fn default_button_label(action: &str) -> Option<&'static str> {
    match action {
        "edit" => Some("edit"),
        "edit-append" => Some("append"),
        "edit-sections" => Some("edit sections"),
        "history" => Some("history"),
        "print" => Some("print"),
        "files" => Some("files"),
        "tags" => Some("tags"),
        "source" => Some("view source"),
        "talk" => Some("talk"),
        "backlinks" => Some("backlinks"),
        "rename" => Some("rename"),
        "delete" => Some("delete"),
        "parent" => Some("parent"),
        "edit-meta" => Some("edit meta"),
        "watchers" => Some("watchers"),
        "site-tools" => Some("site tools"),
        "lock-page" => Some("lock page"),
        _ => None,
    }
}

fn is_valid_wikidot_button_action(action: &str) -> bool {
    !action.is_empty()
        && action
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn is_wikidot_set_tags_separator(character: char) -> bool {
    matches!(
        character,
        ' ' | '\t' | '\r' | '\n' | '\u{000b}' | '\u{000c}'
    )
}

fn set_tags_value<'t>(token: &'t str, wikidot: bool) -> Option<Cow<'t, str>> {
    let value = &token[1..];
    if wikidot && value.contains('\0') {
        let value = value.replace('\0', "");
        (!value.is_empty()).then_some(Cow::Owned(value))
    } else {
        Some(Cow::Borrowed(value))
    }
}

fn nonempty(value: Option<Cow<'_, str>>) -> Option<Cow<'_, str>> {
    value.filter(|value| !value.is_empty())
}

fn wikidot_truthy(value: Option<Cow<'_, str>>, wikidot: bool) -> Option<Cow<'_, str>> {
    nonempty(value).filter(|value| !(wikidot && value.as_ref() == "0"))
}

fn wikidot_button_attr<'t>(
    value: Option<Cow<'t, str>>,
    wikidot: bool,
    has_earlier_tokens: bool,
    discard_controls: bool,
) -> Option<Cow<'t, str>> {
    let value = value?;
    if wikidot && has_earlier_tokens && value.contains(WIKIDOT_TOKEN_SENTINEL) {
        return Some(Cow::Borrowed(""));
    }
    let value = if wikidot && discard_controls {
        discard_wikidot_controls(value)
    } else {
        value
    };
    wikidot_truthy(Some(value), wikidot)
}

fn unknown_button_error<'t>(action: Cow<'t, str>, legacy: bool) -> Element<'t> {
    let emphasized = Element::Container(Box::new(Container::new(
        ContainerType::Italics,
        vec![Element::Text(action)],
        AttributeMap::new(),
    )));
    error_block(
        vec![emphasized, text!(" is not a valid button type")],
        legacy,
    )
}

fn missing_set_tags_text_error<'t>(legacy: bool) -> Element<'t> {
    error_block(
        vec![text!("You need to set text for set-tags button.")],
        legacy,
    )
}

fn error_block<'t>(elements: Vec<Element<'t>>, legacy: bool) -> Element<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert("class", cow!("error-block"));
    if legacy {
        attributes.insert(WIKIDOT_BUTTON_ERROR_MARKER, cow!("1"));
        Element::Container(Box::new(Container::new(
            ContainerType::Hidden,
            elements,
            attributes,
        )))
    } else {
        Element::Container(Box::new(Container::new(
            ContainerType::Div,
            elements,
            attributes,
        )))
    }
}

fn is_button_error_placeholder_container(container: &Container<'_>) -> bool {
    container.ctype() == ContainerType::Hidden
        && container
            .attributes()
            .get()
            .contains_key(WIKIDOT_BUTTON_ERROR_MARKER)
}

fn is_button_error_placeholder(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container) if is_button_error_placeholder_container(container)
    )
}

fn element_contains_button_error(element: &Element<'_>) -> bool {
    if is_button_error_placeholder(element) {
        return true;
    }
    let mut found = false;
    crate::parsing::inline_scope::visit_children(element, &mut |children| {
        if !found && slice_contains_button_error(children) {
            found = true;
        }
    });
    found
}

fn slice_contains_button_error(elements: &[Element<'_>]) -> bool {
    elements.iter().any(element_contains_button_error)
}

fn is_inline_wrapper_ctype(ctype: ContainerType) -> bool {
    matches!(
        ctype,
        ContainerType::Bold
            | ContainerType::Italics
            | ContainerType::Underline
            | ContainerType::Strikethrough
            | ContainerType::Superscript
            | ContainerType::Subscript
            | ContainerType::Monospace
            | ContainerType::Span
            | ContainerType::Size
            | ContainerType::Mark
            | ContainerType::Insertion
            | ContainerType::Deletion
            | ContainerType::Invisible
            | ContainerType::Hidden
    )
}

#[derive(Clone)]
enum InlineWrapper<'t> {
    Container {
        ctype: ContainerType,
        attributes: AttributeMap<'t>,
    },
    Color {
        color: Cow<'t, str>,
        background: bool,
        attributes: AttributeMap<'t>,
    },
}

impl<'t> InlineWrapper<'t> {
    fn wrap(&self, elements: Vec<Element<'t>>) -> Element<'t> {
        match self {
            InlineWrapper::Container { ctype, attributes } => Element::Container(
                Box::new(Container::new(*ctype, elements, attributes.clone())),
            ),
            InlineWrapper::Color {
                color,
                background,
                attributes,
            } => Element::Color(Box::new(ColorElement {
                color: color.clone(),
                background: *background,
                attributes: attributes.clone(),
                elements,
            })),
        }
    }
}

struct ButtonErrorSplit<'t> {
    error_div: Container<'t>,
    tail: Vec<Element<'t>>,
    pop_innermost_tail_wrapper: bool,
}

struct SplitResult<'t> {
    head: Vec<Element<'t>>,
    splits: Vec<ButtonErrorSplit<'t>>,
}

fn trim_trailing_ascii_spaces(elements: &mut Vec<Element<'_>>) {
    while let Some(last) = elements.last_mut() {
        match last {
            Element::Text(text) => {
                let trimmed_len = text.trim_end_matches(' ').len();
                if trimmed_len == 0 {
                    elements.pop();
                } else {
                    if trimmed_len < text.len() {
                        *text = Cow::Owned(text[..trimmed_len].to_owned());
                    }
                    break;
                }
            }
            _ => break,
        }
    }
}

fn trim_leading_ascii_spaces(elements: &mut Vec<Element<'_>>) {
    while let Some(first) = elements.first_mut() {
        match first {
            Element::Text(text) => {
                let trimmed = text.trim_start_matches(' ');
                if trimmed.is_empty() {
                    elements.remove(0);
                } else {
                    if trimmed.len() < text.len() {
                        *text = Cow::Owned(trimmed.to_owned());
                    }
                    break;
                }
            }
            _ => break,
        }
    }
}

fn current_inline_mut<'a, 't>(
    head: &'a mut Vec<Element<'t>>,
    splits: &'a mut [ButtonErrorSplit<'t>],
) -> &'a mut Vec<Element<'t>> {
    match splits.last_mut() {
        Some(split) => &mut split.tail,
        None => head,
    }
}

fn split_inline_elements<'t>(
    items: Vec<Element<'t>>,
    in_italics: bool,
) -> SplitResult<'t> {
    let mut head = Vec::new();
    let mut splits: Vec<ButtonErrorSplit<'t>> = Vec::new();

    for item in items {
        let wrapped = match item {
            Element::Container(mut container)
                if is_button_error_placeholder_container(&container) =>
            {
                container
                    .attributes_mut()
                    .remove(WIKIDOT_BUTTON_ERROR_MARKER);
                let attributes = container.attributes().clone();
                let children = Vec::from(*container);
                let has_inner_italics = children.iter().any(|child| {
                    matches!(
                        child,
                        Element::Container(c) if c.ctype() == ContainerType::Italics
                    )
                });
                splits.push(ButtonErrorSplit {
                    error_div: Container::new(ContainerType::Div, children, attributes),
                    tail: Vec::new(),
                    pop_innermost_tail_wrapper: in_italics && has_inner_italics,
                });
                None
            }
            Element::Container(container)
                if is_inline_wrapper_ctype(container.ctype())
                    && slice_contains_button_error(container.elements()) =>
            {
                let ctype = container.ctype();
                let attributes = container.attributes().clone();
                let children = Vec::from(*container);
                Some((
                    InlineWrapper::Container { ctype, attributes },
                    children,
                    ctype == ContainerType::Italics,
                ))
            }
            Element::Color(color) if slice_contains_button_error(&color.elements) => {
                let ColorElement {
                    color,
                    background,
                    attributes,
                    elements,
                } = *color;
                Some((
                    InlineWrapper::Color {
                        color,
                        background,
                        attributes,
                    },
                    elements,
                    false,
                ))
            }
            other => {
                current_inline_mut(&mut head, &mut splits).push(other);
                None
            }
        };

        if let Some((wrapper, children, is_italics)) = wrapped {
            let mut child = split_inline_elements(children, in_italics || is_italics);
            trim_trailing_ascii_spaces(&mut child.head);
            if !child.head.is_empty() {
                current_inline_mut(&mut head, &mut splits).push(wrapper.wrap(child.head));
            }
            let split_count = child.splits.len();
            for (idx, mut split) in child.splits.into_iter().enumerate() {
                let inner = mem::take(split.error_div.elements_mut());
                *split.error_div.elements_mut() = vec![wrapper.wrap(inner)];
                trim_leading_ascii_spaces(&mut split.tail);
                if idx + 1 < split_count {
                    trim_trailing_ascii_spaces(&mut split.tail);
                }
                if split.pop_innermost_tail_wrapper {
                    split.pop_innermost_tail_wrapper = false;
                } else if !split.tail.is_empty() {
                    split.tail = vec![wrapper.wrap(split.tail)];
                }
                splits.push(split);
            }
        }
    }

    SplitResult { head, splits }
}

fn is_direct_inline_button_error_carrier(element: &Element<'_>) -> bool {
    if is_button_error_placeholder(element) {
        return true;
    }
    match element {
        Element::Container(container) if is_inline_wrapper_ctype(container.ctype()) => {
            slice_contains_button_error(container.elements())
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            slice_contains_button_error(elements)
        }
        _ => false,
    }
}

pub(crate) fn lower_wikidot_button_error_blocks<'t>(elements: &mut Vec<Element<'t>>) {
    if !slice_contains_button_error(elements) {
        return;
    }

    let input = mem::take(elements);
    let input_len = input.len();
    let mut output = Vec::with_capacity(input_len);
    let mut iter = input.into_iter().enumerate().peekable();

    while let Some((idx, mut element)) = iter.next() {
        if let Element::Container(container) = &mut element
            && container.ctype() == ContainerType::Paragraph
            && slice_contains_button_error(container.elements())
        {
            let attributes = container.attributes().clone();
            let children = std::mem::take(container.elements_mut());
            let mut split = split_inline_elements(children, false);
            trim_trailing_ascii_spaces(&mut split.head);
            let is_center_line = attributes
                .get()
                .get("style")
                .is_some_and(|style| style == Alignment::Center.wd_html_style());
            if !split.head.is_empty() || is_center_line {
                output.push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    split.head,
                    attributes,
                ))));
            }
            let split_count = split.splits.len();
            let mut ended_with_bare_tail = false;
            for (split_idx, mut part) in split.splits.into_iter().enumerate() {
                if !output.is_empty()
                    && !matches!(
                        output.last(),
                        Some(Element::Container(prev))
                            if prev.ctype() == ContainerType::Paragraph
                    )
                    && !matches!(output.last(), Some(Element::LineBreak))
                {
                    output.push(text!("\n"));
                }
                output.push(Element::Container(Box::new(part.error_div)));
                trim_leading_ascii_spaces(&mut part.tail);
                if split_idx + 1 < split_count {
                    trim_trailing_ascii_spaces(&mut part.tail);
                }
                if !part.tail.is_empty() {
                    output.push(text!("\n"));
                    output.extend(part.tail);
                    ended_with_bare_tail = true;
                } else {
                    ended_with_bare_tail = false;
                }
            }
            if ended_with_bare_tail && idx + 1 < input_len {
                output.push(text!("\n"));
            }
            continue;
        }

        if is_direct_inline_button_error_carrier(&element) {
            // Collect any preceding inline elements already pushed into `output`
            // that belong to this same non-paragraph inline run (e.g. inside `<li>`,
            // `<td>`, or footnotes) and split them together with this run.
            let mut run = Vec::new();
            while let Some(prev) = output.last() {
                if prev.paragraph_safe() {
                    run.push(output.pop().unwrap());
                } else {
                    break;
                }
            }
            run.reverse();
            run.push(element);
            while let Some((_, next)) = iter.peek() {
                if next.paragraph_safe() {
                    run.push(iter.next().unwrap().1);
                } else {
                    break;
                }
            }
            let mut split = split_inline_elements(run, false);
            trim_trailing_ascii_spaces(&mut split.head);
            if !split.head.is_empty() {
                output.extend(split.head);
            }
            let split_count = split.splits.len();
            for (split_idx, mut part) in split.splits.into_iter().enumerate() {
                if !output.is_empty()
                    && !matches!(output.last(), Some(Element::LineBreak))
                {
                    output.push(text!("\n"));
                }
                output.push(Element::Container(Box::new(part.error_div)));
                trim_leading_ascii_spaces(&mut part.tail);
                if split_idx + 1 < split_count {
                    trim_trailing_ascii_spaces(&mut part.tail);
                }
                if !part.tail.is_empty() {
                    output.push(text!("\n"));
                    output.extend(part.tail);
                }
            }
            continue;
        }

        crate::parsing::inline_scope::visit_children_mut(&mut element, &mut |children| {
            lower_wikidot_button_error_blocks(children);
        });
        output.push(element);
    }

    *elements = output;
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ParseErrorKind;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    }

    #[test]
    fn wikidot_button_multiline_empty_and_zero_parity() {
        assert_eq!(
            render_wikidot("[[button edit\ntext=\"Click\"]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">Click</a></p>",
        );
        assert_eq!(
            render_wikidot("[[button set-tags text=\"\"]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.updateTagsByButton(event, &#39;&#39;)\"></a></p>",
        );
        assert_eq!(
            render_wikidot("[[button edit class=\"0\" style=\"0\" text=\"0\"]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">edit</a></p>",
        );
        assert_eq!(
            render_wikidot("[[button set-tags text=\"0\"]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.updateTagsByButton(event, &#39;&#39;)\"></a></p>",
        );
    }

    fn render_wikidot_allow_errors(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    }

    #[test]
    fn wikidot_button_site_tools_lock_page_and_action_charset_parity() {
        assert_eq!(
            render_wikidot("[[button site-tools]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.siteTools(event)\">site tools</a></p>",
        );
        assert_eq!(
            render_wikidot("[[button Site_Tools]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.siteTools(event)\">site tools</a></p>",
        );
        assert_eq!(
            render_wikidot(
                "[[button site-tools text=\"Tools\" class=\"foo\" style=\"color:red\"]]"
            ),
            "<p><a class=\"foo\" style=\"color:red\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.siteTools(event)\">Tools</a></p>",
        );
        assert_eq!(
            render_wikidot("[[button lock-page]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.blockClick(event)\">lock page</a></p>",
        );
        assert_eq!(
            render_wikidot("[[button LOCK-PAGE]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.blockClick(event)\">lock page</a></p>",
        );
        assert_eq!(
            render_wikidot(
                "[[button lock-page text=\"Lock\" class=\"foo\" style=\"color:red\"]]"
            ),
            "<p><a class=\"foo\" style=\"color:red\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.blockClick(event)\">Lock</a></p>",
        );

        assert_eq!(
            render_wikidot_allow_errors("[[button é]]"),
            "<p>[[button é]]</p>"
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button edit+sections]]"),
            "<p>[[button edit+sections]]</p>",
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button edit+sections text=\"Hi\"]]"),
            "<p>[[button edit+sections text=&quot;Hi&quot;]]</p>",
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button edit+sections\ntext=\"Hi\"]]"),
            "<p>[[button edit+sections<br />\ntext=&quot;Hi&quot;]]</p>",
        );

        assert_eq!(
            render_wikidot("[[button -]]"),
            "<div class=\"error-block\"><em>-</em> is not a valid button type</div>",
        );
        assert_eq!(
            render_wikidot("[[button _]]"),
            "<div class=\"error-block\"><em>-</em> is not a valid button type</div>",
        );
        assert_eq!(
            render_wikidot("[[button 123]]"),
            "<div class=\"error-block\"><em>123</em> is not a valid button type</div>",
        );
    }

    #[test]
    fn wikidot_button_terminal_whitespace_before_closer_parity() {
        assert_eq!(
            render_wikidot_allow_errors("[[button edit\n]]"),
            "<p>[[button edit<br />\n]]</p>",
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button edit\r\n]]"),
            "<p>[[button edit<br />\n]]</p>",
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button unknown\n]]"),
            "<p>[[button unknown<br />\n]]</p>",
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button set-tags\n]]"),
            "<p>[[button set-tags<br />\n]]</p>",
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button edit ]]"),
            "<p>[[button edit ]]</p>",
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button edit\u{000b}]]"),
            "<p>[[button edit]]</p>",
        );
        assert_eq!(
            render_wikidot_allow_errors("[[button edit\u{000c}]]"),
            "<p>[[button edit]]</p>",
        );

        let edit_button = "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">edit</a></p>";
        assert_eq!(render_wikidot("[[button\nedit]]"), edit_button);
        assert_eq!(render_wikidot("[[button edit \n]]"), edit_button);
        assert_eq!(render_wikidot("[[button edit  ]]"), edit_button);
        assert_eq!(render_wikidot("[[button edit\n\n]]"), edit_button);
        assert_eq!(render_wikidot("[[button edit\n ]]"), edit_button);
        assert_eq!(
            render_wikidot("[[button edit text=\"Click\"\n]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">Click</a></p>",
        );
    }

    #[test]
    fn wikidot_button_error_inline_ownership_and_formatting_parity() {
        assert_eq!(
            render_wikidot("[[button unknown]]"),
            "<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>",
        );
        assert_eq!(
            render_wikidot("x [[button unknown]] y"),
            "<p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny",
        );
        assert_eq!(
            render_wikidot("x [[button unknown]]"),
            "<p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>",
        );
        assert_eq!(
            render_wikidot("[[button unknown]] y"),
            "<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny",
        );
        assert_eq!(
            render_wikidot("x[[button unknown]]y"),
            "<p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny",
        );
        assert_eq!(
            render_wikidot("**x [[button unknown]] y**"),
            "<p><strong>x</strong></p>\n<div class=\"error-block\"><strong><em>unknown</em> is not a valid button type</strong></div>\n<strong>y</strong>",
        );
        assert_eq!(
            render_wikidot("//x [[button unknown]] y//"),
            "<p><em>x</em></p>\n<div class=\"error-block\"><em><em>unknown</em> is not a valid button type</em></div>\ny",
        );
        assert_eq!(
            render_wikidot("//x [[button set-tags]] y//"),
            "<p><em>x</em></p>\n<div class=\"error-block\"><em>You need to set text for set-tags button.</em></div>\n<em>y</em>",
        );
        assert_eq!(
            render_wikidot("**//x [[button unknown]] y//**"),
            "<p><strong><em>x</em></strong></p>\n<div class=\"error-block\"><strong><em><em>unknown</em> is not a valid button type</em></strong></div>\n<strong>y</strong>",
        );
        assert_eq!(
            render_wikidot("//**x [[button unknown]] y**//"),
            "<p><em><strong>x</strong></em></p>\n<div class=\"error-block\"><em><strong><em>unknown</em> is not a valid button type</strong></em></div>\n<em>y</em>",
        );
        assert_eq!(
            render_wikidot("__x [[button unknown]] y__"),
            "<p><span style=\"text-decoration: underline;\">x</span></p>\n<div class=\"error-block\"><span style=\"text-decoration: underline;\"><em>unknown</em> is not a valid button type</span></div>\n<span style=\"text-decoration: underline;\">y</span>",
        );
        assert_eq!(
            render_wikidot("--x [[button unknown]] y--"),
            "<p><span style=\"text-decoration: line-through;\">x</span></p>\n<div class=\"error-block\"><span style=\"text-decoration: line-through;\"><em>unknown</em> is not a valid button type</span></div>\n<span style=\"text-decoration: line-through;\">y</span>",
        );
        assert_eq!(
            render_wikidot("^^x [[button unknown]] y^^"),
            "<p><sup>x</sup></p>\n<div class=\"error-block\"><sup><em>unknown</em> is not a valid button type</sup></div>\n<sup>y</sup>",
        );
        assert_eq!(
            render_wikidot(",,x [[button unknown]] y,,"),
            "<p><sub>x</sub></p>\n<div class=\"error-block\"><sub><em>unknown</em> is not a valid button type</sub></div>\n<sub>y</sub>",
        );
        assert_eq!(
            render_wikidot("{{x [[button unknown]] y}}"),
            "<p><tt>x</tt></p>\n<div class=\"error-block\"><tt><em>unknown</em> is not a valid button type</tt></div>\n<tt>y</tt>",
        );
        assert_eq!(
            render_wikidot("##red|x [[button unknown]] y##"),
            "<p><span style=\"color: red\">x</span></p>\n<div class=\"error-block\"><span style=\"color: red\"><em>unknown</em> is not a valid button type</span></div>\n<span style=\"color: red\">y</span>",
        );
        assert_eq!(
            render_wikidot("[[span]]x [[button unknown]] y[[/span]]"),
            "<p><span>x</span></p>\n<div class=\"error-block\"><span><em>unknown</em> is not a valid button type</span></div>\n<span>y</span>",
        );
        assert_eq!(
            render_wikidot("[[size 120%]]x [[button unknown]] y[[/size]]"),
            "<p><span style=\"font-size:120%;\">x</span></p>\n<div class=\"error-block\"><span style=\"font-size:120%;\"><em>unknown</em> is not a valid button type</span></div>\n<span style=\"font-size:120%;\">y</span>",
        );
        assert_eq!(
            render_wikidot("**x [[button unknown]]**"),
            "<p><strong>x</strong></p>\n<div class=\"error-block\"><strong><em>unknown</em> is not a valid button type</strong></div>",
        );
        assert_eq!(
            render_wikidot("**[[button unknown]] y**"),
            "<div class=\"error-block\"><strong><em>unknown</em> is not a valid button type</strong></div>\n<strong>y</strong>",
        );
        assert_eq!(
            render_wikidot("**[[button unknown]]**"),
            "<div class=\"error-block\"><strong><em>unknown</em> is not a valid button type</strong></div>",
        );
        assert_eq!(
            render_wikidot("x [[button set-tags]] y"),
            "<p>x</p>\n<div class=\"error-block\">You need to set text for set-tags button.</div>\ny",
        );
        assert_eq!(
            render_wikidot("**x [[button set-tags]] y**"),
            "<p><strong>x</strong></p>\n<div class=\"error-block\"><strong>You need to set text for set-tags button.</strong></div>\n<strong>y</strong>",
        );
        assert_eq!(
            render_wikidot("x [[button unknown]] y [[button unknown2]] z"),
            "<p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny\n<div class=\"error-block\"><em>unknown2</em> is not a valid button type</div>\nz",
        );
        assert_eq!(
            render_wikidot("**x [[button unknown]] y [[button unknown2]] z**"),
            "<p><strong>x</strong></p>\n<div class=\"error-block\"><strong><em>unknown</em> is not a valid button type</strong></div>\n<strong>y</strong>\n<div class=\"error-block\"><strong><em>unknown2</em> is not a valid button type</strong></div>\n<strong>z</strong>",
        );
        assert_eq!(
            render_wikidot("x [[button unknown]] y\nz"),
            "<p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny<br />\nz",
        );
        assert_eq!(
            render_wikidot("x [[button unknown]] y\n\nz"),
            "<p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny\n<p>z</p>",
        );
        assert_eq!(
            render_wikidot("[[button unknown]]\ny"),
            "<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\n<br />\ny",
        );
        assert_eq!(
            render_wikidot("[[button unknown]] [[button unknown2]]"),
            "<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\n<div class=\"error-block\"><em>unknown2</em> is not a valid button type</div>",
        );
        assert_eq!(
            render_wikidot("[[button unknown]]]"),
            "<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\n]",
        );
        assert_eq!(
            render_wikidot("x [[button unknown]]] y"),
            "<p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\n] y",
        );
        assert_eq!(
            render_wikidot("* x [[button unknown]] y"),
            "<ul>\n<li>x\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot("> x [[button unknown]] y"),
            "<blockquote><p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny</blockquote>",
        );
        assert_eq!(
            render_wikidot("|| x [[button unknown]] y ||"),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>x\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render_wikidot("[[div]]\nx [[button unknown]] y\n[[/div]]"),
            "<div><p>x</p>\n<div class=\"error-block\"><em>unknown</em> is not a valid button type</div>\ny</div>",
        );
    }

    #[test]
    fn wikidot_button_earlier_rule_in_quoted_attributes_parity() {
        let edit_empty = "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\"></a></p>";
        for source in [
            r#"[[button edit text="[[user alice]]"]]"#,
            r#"[[button edit text="[[*user alice]]"]]"#,
            r#"[[button edit text="[[date 1234567890]]"]]"#,
            r#"[[button edit text="[[date 1234567890 format=\"%Y\"]]"]]"#,
            r#"[[button edit text="[[iframe https://example.com]]"]]"#,
            r#"[[button edit text="[[iframe https://example.com width=\"100\"]]"]]"#,
            r#"[[button edit text="prefix [[user alice]] suffix"]]"#,
            r#"[[button edit text="prefix [[date 1234567890]] suffix"]]"#,
            r#"[[button edit text="[[span]]hi[[/span]]"]]"#,
            r#"[[button edit text="[[span style=\"color:red\"]]hi[[/span]]"]]"#,
            r#"[[button edit text="[[size 120%]]hi[[/size]]"]]"#,
            r#"[[button edit text="[[[some-page]]]"]]"#,
            r#"[[button edit text="@@foo@@"]]"#,
            r#"[[button edit text="@<foo>@"]]"#,
        ] {
            assert_eq!(render_wikidot(source), edit_empty, "{source:?}");
        }

        assert_eq!(
            render_wikidot(r#"[[button edit text="[[user alice]]" class="foo"]]"#),
            "<p><a class=\"foo\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\"></a></p>",
        );
        assert_eq!(
            render_wikidot(r#"[[button edit class="[[date 1234567890]]"]]"#),
            "<p><a class href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">edit</a></p>",
        );
        assert_eq!(
            render_wikidot(r#"[[button edit style="[[date 1234567890]]"]]"#),
            "<p><a class=\"wiki-standalone-button\" style href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">edit</a></p>",
        );
        assert_eq!(
            render_wikidot(r#"[[button set-tags text="[[user alice]]"]]"#),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.updateTagsByButton(event, &#39;&#39;)\"></a></p>",
        );
        assert_eq!(
            render_wikidot("[[button edit [[date 1234567890]] ]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">edit</a></p>",
        );
        assert_eq!(
            render_wikidot(r#"[[button edit text="[[date 1234567890]]"]]]"#),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\"></a>]</p>",
        );

        // Unclosed outer button stays literal while the inner earlier construct renders.
        let unclosed =
            render_wikidot_allow_errors(r#"[[button edit text="[[user alice]]"]"#);
        assert!(
            unclosed
                .starts_with("<p>[[button edit text=&quot;<span class=\"printuser\">"),
            "{unclosed}"
        );
        assert!(unclosed.ends_with("&quot;]</p>"), "{unclosed}");

        // Later rules ([[file]]) and invalid earlier rules ([[date abc]]) do not consume `]]`.
        for source in [
            r#"[[button edit text="[[file a.txt]]"]]"#,
            r#"[[button edit text="[[date abc]]"]]"#,
            r#"[[button edit text="[[iframe not-a-url]]"]]"#,
        ] {
            assert_eq!(
                render_wikidot_allow_errors(source),
                "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">edit</a>&quot;]]</p>",
                "{source:?}",
            );
        }
    }

    #[test]
    fn wikidot_refcorr296_set_tags_underscore_parity() {
        assert_eq!(
            render_wikidot("[[button set_tags +tag1 text=\"TagIt\"]]"),
            "<div class=\"error-block\">You need to set text for set-tags button.</div>"
        );
        assert_eq!(
            render_wikidot("[[button set_tags +a -b text=\"Multi\"]]"),
            "<div class=\"error-block\">You need to set text for set-tags button.</div>"
        );
        assert_eq!(
            render_wikidot("[[button set_tags text=\"PlainTag\"]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.updateTagsByButton(event, &#39;&#39;)\">PlainTag</a></p>"
        );
        assert_eq!(
            render_wikidot("[[button set-tags +alpha -beta text=\"Ok\"]]"),
            "<p><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.updateTagsByButton(event, &#39;+alpha -beta&#39;)\">Ok</a></p>"
        );
        assert_eq!(
            render_wikidot(
                "A: [[button SET-TAGS +up text=\"Up\"]]\nB: [[button SET_TAGS +up text=\"Up\"]]"
            ),
            "<p>A: <a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.updateTagsByButton(event, &#39;+up&#39;)\">Up</a><br />\nB:</p>\n<div class=\"error-block\">You need to set text for set-tags button.</div>"
        );
    }
    #[test]
    fn trim_leading_ascii_spaces_trims_partial_and_removes_blank_text() {
        use super::trim_leading_ascii_spaces;
        use crate::tree::Element;
        use std::borrow::Cow;

        let mut elements = vec![
            Element::Text(Cow::Borrowed("   ")),
            Element::Text(Cow::Borrowed("  y")),
            Element::Text(Cow::Borrowed("z")),
        ];
        trim_leading_ascii_spaces(&mut elements);
        assert_eq!(elements.len(), 2);
        assert!(matches!(
            elements.first(),
            Some(Element::Text(text)) if text.as_ref() == "y"
        ));

        let mut elements = vec![Element::Text(Cow::Borrowed(" "))];
        trim_leading_ascii_spaces(&mut elements);
        assert!(elements.is_empty());
    }

    #[test]
    fn oversized_wikidot_button_head_reports_malformed_arguments() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = format!(
            "[[button edit text=\"{}\"]]",
            "a".repeat(super::MAX_BUTTON_HEAD_BYTES + 1)
        );
        let tokenization = crate::tokenize(&source);
        let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::BlockMalformedArguments),
            "{errors:?}",
        );
    }

    #[test]
    fn button_owned_head_parse_failure_resets_legacy_state() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[button [[date 1234567890]]]]");
        let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::BlockMissingArguments),
            "{errors:?}",
        );
    }

    #[test]
    fn button_resolve_text_and_set_tags_style_branches() {
        for source in [
            "[[button edit[!--a--] text=\"[[user alice]]\"]]",
            "[[button edit text=\"[[user alice]][!--b--]\"]]",
            "[[button edit[!--a--] text=\"[[user alice]]\"[!--b--]]]",
            "[[button edit text=\"prefix [[user alice]] suffix[!--c--]\"]]",
            "[[button set-tags +tag text=\"[[user alice]]\" style=\"\"]]",
            "[[button set-tags +tag text=\"[[user alice]]\" class=\"\"]]",
            "[[button edit text=\"[[iftags -x]][[/iftags]]]]",
            "[[button edit [[iftags -x]][[/iftags]]]]",
            "[[button edit [[iftags +x]]a[[/iftags]]]]",
            "[[button edit [[iftags -x]][[/iftags]]]]]",
        ] {
            let _ = render_wikidot_allow_errors(source);
        }
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn button_oversized_nonlegacy_and_parse_helpers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = format!(
            "[[button edit text=\"{}\"]]",
            "a".repeat(super::MAX_BUTTON_HEAD_BYTES + 1)
        );
        let tokenization = crate::tokenize(&source);
        let (_tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();

        let head = format!(
            "set-tags +tag text=\"x\" style=\"{WIKIDOT_TOKEN_SENTINEL}\" class=\"\""
        );
        let parsed = parse_button_head(&head, true, true).expect("parsed button");
        assert!(matches!(
            parsed,
            ParsedButton::Active(crate::tree::StandaloneButton { style: Some(_), .. })
        ));

        let setting = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[iftags -x]]a[[/iftags]]x]]");
        let mut tokens = tokenization.tokens().to_vec();
        for token in &mut tokens {
            if token.slice_in("[[iftags -x]]a[[/iftags]]x]]") == "a" {
                token.token = Token::RuntimeText;
            }
        }
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &setting);
        while parser.current().token != Token::LeftBlock {
            parser.step().unwrap();
        }
        let scanned = scan_button_head(&mut parser, true).unwrap();
        assert!(scanned.has_generated_input);

        for source in [
            "[[button edit [[iftags -x]][[/iftags]]]]]]",
            "[[button edit [[iftags -x]][[/iftags]]]]]]]",
            "[[button edit [[iftags -x]]a[[/iftags]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &setting);
        }
    }

    #[test]
    fn button_resolve_text_seam_and_range_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "abcdefghij";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let scanned = ScannedButtonHead {
            head_range: 4..10,
            trailing_bracket: false,
            has_generated_input: false,
            saw_seam: true,
            earlier_token_ranges: vec![6..7, 5..6],
            head_probe: parser.clone(),
        };
        let _ = scanned.resolve_text(&parser);

        let scanned = ScannedButtonHead {
            head_range: 4..10,
            trailing_bracket: false,
            has_generated_input: false,
            saw_seam: true,
            earlier_token_ranges: std::slice::from_ref(&(6..10)).to_vec(),
            head_probe: parser.clone(),
        };
        let _ = scanned.resolve_text(&parser);

        let scanned = ScannedButtonHead {
            head_range: 4..10,
            trailing_bracket: false,
            has_generated_input: false,
            saw_seam: false,
            earlier_token_ranges: std::slice::from_ref(&(6..7)).to_vec(),
            head_probe: parser.clone(),
        };
        let _ = scanned.resolve_text(&parser);
    }
}

#[cfg(test)]
mod targeted_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(kind, slice, span.start..end)
    }

    #[test]
    fn button_borrowed_empty_head_resets_legacy_state() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}button]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 8 {
            parser.step().unwrap();
        }
        let error = parse_fn(&mut parser, "button", 0, false, false, true)
            .expect_err("empty button head");
        assert_eq!(error.kind(), ParseErrorKind::BlockMissingArguments);

        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = "\u{5b}\u{5b}button [!--c--] ]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &modern);
        while parser.current().token != Token::LeftComment
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        let error = parse_fn(&mut parser, "button", 0, false, false, true)
            .expect_err("commented empty button head");
        assert_eq!(error.kind(), ParseErrorKind::BlockMissingArguments);
    }

    #[test]
    fn button_resolve_text_advances_head_probe_before_tail() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "abc]]efgh";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            token(Token::Identifier, "ab", 0..2),
            token(Token::Identifier, "c", 2..3),
            token(Token::RightBlock, "]]", 3..5),
            token(Token::Identifier, "efg", 4..8),
            token(Token::Identifier, "h", 8..8),
            token(Token::InputEnd, "", 8..8),
        ]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let scanned = ScannedButtonHead {
            head_range: 2..8,
            trailing_bracket: false,
            has_generated_input: false,
            saw_seam: true,
            earlier_token_ranges: std::slice::from_ref(&(3..5)).to_vec(),
            head_probe: parser.clone(),
        };
        let text = scanned.resolve_text(&parser);
        assert!(text.contains(WIKIDOT_TOKEN_SENTINEL));
    }

    #[test]
    fn button_scan_iftags_fused_closer_consumes_extra_bracket() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, trailing) in [
            ("\u{5b}\u{5b}iftags -x]]\u{5b}\u{5b}/iftags]]]]", false),
            ("\u{5b}\u{5b}iftags -x]]\u{5b}\u{5b}/iftags]]]", true),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlock
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let scanned = scan_button_head(&mut parser, true).expect("scanned head");
            assert_eq!(scanned.trailing_bracket, trailing, "{source:?}");
        }
    }

    #[test]
    fn button_set_tags_keeps_safe_nonempty_style() {
        let parsed = parse_button_head(
            "set-tags +tag text=\"x\" style=\"color:red\"",
            true,
            false,
        )
        .expect("parsed button");
        assert!(matches!(
            parsed,
            ParsedButton::Active(crate::tree::StandaloneButton { style: Some(ref style), .. })
                if style.as_ref() == "color:red"
        ));
    }
}
