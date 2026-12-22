/*
 * tree/button.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::clone::{option_string_to_owned, string_to_owned};
use std::borrow::Cow;

const MAX_STANDALONE_BUTTON_STYLE_BYTES: usize = 64 * 1024;

/// A standalone button whose behavior must be supplied by the renderer's caller.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub struct StandaloneButton<'t> {
    pub action: StandaloneButtonAction<'t>,
    pub label: Cow<'t, str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<Cow<'t, str>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Cow<'t, str>>,
}

impl StandaloneButton<'_> {
    pub fn to_owned(&self) -> StandaloneButton<'static> {
        StandaloneButton {
            action: self.action.to_owned(),
            label: string_to_owned(&self.label),
            class: option_string_to_owned(&self.class),
            style: option_string_to_owned(&self.style),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case", tag = "type", content = "data")]
pub enum StandaloneButtonAction<'t> {
    Edit,
    EditAppend,
    EditSections,
    History,
    Print,
    Files,
    Tags,
    Source,
    Talk,
    Backlinks,
    Rename,
    Delete,
    Parent,
    EditMeta,
    Watchers,
    SiteTools,
    LockPage,
    SetTags(Vec<TagAlteration<'t>>),
}

impl StandaloneButtonAction<'_> {
    pub fn to_owned(&self) -> StandaloneButtonAction<'static> {
        match self {
            Self::Edit => StandaloneButtonAction::Edit,
            Self::EditAppend => StandaloneButtonAction::EditAppend,
            Self::EditSections => StandaloneButtonAction::EditSections,
            Self::History => StandaloneButtonAction::History,
            Self::Print => StandaloneButtonAction::Print,
            Self::Files => StandaloneButtonAction::Files,
            Self::Tags => StandaloneButtonAction::Tags,
            Self::Source => StandaloneButtonAction::Source,
            Self::Talk => StandaloneButtonAction::Talk,
            Self::Backlinks => StandaloneButtonAction::Backlinks,
            Self::Rename => StandaloneButtonAction::Rename,
            Self::Delete => StandaloneButtonAction::Delete,
            Self::Parent => StandaloneButtonAction::Parent,
            Self::EditMeta => StandaloneButtonAction::EditMeta,
            Self::Watchers => StandaloneButtonAction::Watchers,
            Self::SiteTools => StandaloneButtonAction::SiteTools,
            Self::LockPage => StandaloneButtonAction::LockPage,
            Self::SetTags(alterations) => StandaloneButtonAction::SetTags(
                alterations.iter().map(TagAlteration::to_owned).collect(),
            ),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case", tag = "operation", content = "tag")]
pub enum TagAlteration<'t> {
    Add(Cow<'t, str>),
    Remove(Cow<'t, str>),
    ClearVisible,
    ClearHidden,
}

impl TagAlteration<'_> {
    pub fn to_owned(&self) -> TagAlteration<'static> {
        match self {
            Self::Add(tag) => TagAlteration::Add(string_to_owned(tag)),
            Self::Remove(tag) => TagAlteration::Remove(string_to_owned(tag)),
            Self::ClearVisible => TagAlteration::ClearVisible,
            Self::ClearHidden => TagAlteration::ClearHidden,
        }
    }
}

pub(crate) fn is_safe_standalone_button_style(style: &str) -> bool {
    if style.len() > MAX_STANDALONE_BUTTON_STYLE_BYTES
        || style
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\\' | '"' | '\''))
    {
        return false;
    }
    let normalized = style.to_ascii_lowercase();
    if [
        "expression(",
        "javascript:",
        "vbscript:",
        "data:",
        "@import",
        "behavior:",
        "-moz-binding",
    ]
    .iter()
    .any(|dangerous| normalized.contains(dangerous))
    {
        return false;
    }

    let mut saw_declaration = false;
    for declaration in style
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
    {
        let Some((property, value)) = declaration.split_once(':') else {
            return declaration.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b' ')
            });
        };
        let property = property.trim();
        let value = value.trim();
        if value.is_empty() {
            return false;
        }
        let property_lower = property.to_ascii_lowercase();
        let valid = match property_lower.as_str() {
            "background-image" => safe_http_background(value),
            "background-repeat" => value
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic() || byte == b'-'),
            "background-position"
            | "padding"
            | "padding-left"
            | "padding-right"
            | "padding-top"
            | "padding-bottom"
            | "margin"
            | "margin-left"
            | "margin-right"
            | "margin-top"
            | "margin-bottom"
            | "width"
            | "min-width"
            | "max-width"
            | "height"
            | "min-height"
            | "max-height"
            | "line-height"
            | "font-size"
            | "border-radius"
            | "border-width"
            | "letter-spacing"
            | "opacity"
            | "z-index"
            | "top"
            | "right"
            | "bottom"
            | "left" => safe_numeric_css(value),
            "font-weight" | "font-style" | "text-decoration" | "text-align"
            | "text-transform" | "white-space" | "display" | "float" | "clear"
            | "vertical-align" | "visibility" | "overflow" | "cursor" | "position"
            | "box-sizing" => safe_keyword_css(value),
            "color" | "background-color" | "border-color" | "border" | "border-top"
            | "border-right" | "border-bottom" | "border-left" | "outline"
            | "font-family" | "box-shadow" | "text-shadow" => safe_value_css(value),
            "background" => safe_value_css(value) || safe_http_background(value),
            _ => false,
        };
        if !valid {
            return false;
        }
        saw_declaration = true;
    }
    saw_declaration
}

fn safe_http_background(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    (lower.starts_with("url(http://") || lower.starts_with("url(https://"))
        && lower.ends_with(')')
        && value.bytes().all(|byte| {
            byte.is_ascii_graphic() && !matches!(byte, b'"' | b'\'' | b'\\' | b';')
        })
}

fn safe_numeric_css(value: &str) -> bool {
    value.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'.' | b'%' | b'+' | b'-')
    })
}

fn safe_keyword_css(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'-'))
}

fn safe_value_css(value: &str) -> bool {
    !value.to_ascii_lowercase().contains("url(")
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b' ' | b'#' | b'(' | b')' | b',' | b'.' | b'%' | b'+' | b'-' | b'/'
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_allowlist_accepts_evidence_and_rejects_script_urls() {
        assert!(is_safe_standalone_button_style("color:red"));
        assert!(is_safe_standalone_button_style("x"));
        assert!(is_safe_standalone_button_style(
            "background-image:url(http://www.scp-wiki.net/local--files/component:theme/black.png); background-repeat:no-repeat; background-position:100% 50%; padding-right:20px"
        ));
        assert!(!is_safe_standalone_button_style(
            "background:url(javascript:alert(1))"
        ));
        assert!(!is_safe_standalone_button_style(
            "color:expression(alert(1))"
        ));
        assert!(!is_safe_standalone_button_style("behavior:url(x.htc)"));
        assert!(is_safe_standalone_button_style(
            "color:red; font-weight:bold;"
        ));
        assert!(is_safe_standalone_button_style(
            "background-color: #f0f0f0; padding: 4px 8px; margin: 2px; border: 1px solid #ccc; border-radius: 3px; font-size: 90%; display: inline-block; text-decoration: none"
        ));
        assert!(is_safe_standalone_button_style(
            "font-family: Arial, sans-serif; line-height: 1.5; height: 24px"
        ));
        assert!(!is_safe_standalone_button_style(
            "background:url(data:text/html,foo)"
        ));
        assert!(!is_safe_standalone_button_style(
            "background:url(relative.png)"
        ));
        assert!(!is_safe_standalone_button_style(
            "-moz-binding:url(http://evil/x.xml#y)"
        ));
    }

    #[test]
    fn style_allowlist_rejects_empty_values_and_unknown_properties() {
        assert!(!is_safe_standalone_button_style("color: "));
        assert!(!is_safe_standalone_button_style("unknown-property: value"));
    }
}
