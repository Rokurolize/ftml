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
use crate::parsing::rule::impls::block::parser::parse_wikidot_attributes;
use crate::tree::{
    AttributeMap, StandaloneButton, StandaloneButtonAction, TagAlteration,
    is_safe_standalone_button_style,
};
use std::borrow::Cow;

const MAX_BUTTON_HEAD_BYTES: usize = 1024 * 1024;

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

    let scanned = super::scan_single_block_head(parser, |parser, _head| {
        parser.settings().layout.legacy()
    })?;
    let trailing_bracket = scanned.trailing_bracket;
    let has_generated_input = scanned.has_generated_input;
    let head = &parser.full_text().inner()[scanned.head_range.clone()];
    if has_generated_input || head.len() > MAX_BUTTON_HEAD_BYTES {
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }

    let head = scanned.resolve_text(parser);

    let legacy = parser.settings().layout.legacy();
    let element = match head {
        Cow::Borrowed(head) => match parse_button_head(head, legacy) {
            Some(ParsedButton::Active(button)) => Element::StandaloneButton(button),
            Some(ParsedButton::Unknown(action)) => unknown_button_error(action),
            Some(ParsedButton::MissingSetTagsText) => missing_set_tags_text_error(),
            None => {
                return Err(parser.make_err(ParseErrorKind::BlockMissingArguments));
            }
        },
        Cow::Owned(head) => match parse_button_head(&head, legacy) {
            Some(ParsedButton::Active(button)) => {
                Element::StandaloneButton(button.to_owned())
            }
            Some(ParsedButton::Unknown(action)) => {
                unknown_button_error(Cow::Owned(action.into_owned()))
            }
            Some(ParsedButton::MissingSetTagsText) => missing_set_tags_text_error(),
            None => {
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

fn parse_button_head(head: &str, wikidot: bool) -> Option<ParsedButton<'_>> {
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
    let action = &head[..action_end];
    if wikidot && !is_valid_wikidot_button_action(action) {
        return None;
    }
    let raw_tail = &head[action_end..];
    if wikidot && !raw_tail.is_empty() && (raw_tail.len() == 1 || raw_tail == "\r\n") {
        return None;
    }
    let tail = wikidot_trim_argument_fragment(raw_tail);
    let action = normalize_button_type(action);

    if action.as_ref() == "set-tags" {
        return Some(parse_set_tags(tail, wikidot));
    }

    let mut arguments = parse_wikidot_attributes(tail);
    let label = wikidot_truthy(
        arguments.get("text").map(|value| {
            if wikidot {
                discard_wikidot_controls(value)
            } else {
                value
            }
        }),
        wikidot,
    )
    .unwrap_or_else(|| Cow::Borrowed(default_button_label(&action).unwrap_or("")));
    let class = wikidot_truthy(arguments.get("class"), wikidot);
    let style = wikidot_truthy(arguments.get("style"), wikidot)
        .filter(|value| is_safe_standalone_button_style(value));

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

fn parse_set_tags(mut tail: &str, wikidot: bool) -> ParsedButton<'_> {
    let mut alterations = Vec::new();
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

    let mut arguments = parse_wikidot_attributes(tail);
    let label = if wikidot {
        let Some(raw_text) = arguments.get("text") else {
            return ParsedButton::MissingSetTagsText;
        };
        let cleaned = discard_wikidot_controls(raw_text);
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
    let class = wikidot_truthy(arguments.get("class"), wikidot);
    let style = wikidot_truthy(arguments.get("style"), wikidot)
        .filter(|value| is_safe_standalone_button_style(value));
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

fn unknown_button_error<'t>(action: Cow<'t, str>) -> Element<'t> {
    let emphasized = Element::Container(Container::new(
        ContainerType::Italics,
        vec![Element::Text(action)],
        AttributeMap::new(),
    ));
    error_block(vec![emphasized, text!(" is not a valid button type")])
}

fn missing_set_tags_text_error<'t>() -> Element<'t> {
    error_block(vec![text!("You need to set text for set-tags button.")])
}

fn error_block<'t>(elements: Vec<Element<'t>>) -> Element<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert("class", cow!("error-block"));
    Element::Container(Container::new(ContainerType::Div, elements, attributes))
}

#[cfg(test)]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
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
            "<p><a class=\"foo\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.siteTools(event)\" style=\"color:red\">Tools</a></p>",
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
            "<p><a class=\"foo\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.blockClick(event)\" style=\"color:red\">Lock</a></p>",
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
}
