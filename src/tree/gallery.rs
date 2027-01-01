/*
 * tree/gallery.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::clone::string_to_owned;
use super::embed_video::SourceSha256;
use serde::{Deserializer, Serialize};
use std::borrow::Cow;

#[derive(Serialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub struct Gallery<'t> {
    source: Cow<'t, str>,
    arguments: Vec<GalleryArgument<'t>>,
    selection: GallerySelection<'t>,
    source_sha256: SourceSha256,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub struct GalleryArgument<'t> {
    source: Cow<'t, str>,
    name: Cow<'t, str>,
    value: Cow<'t, str>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case", tag = "type", content = "entries")]
pub enum GallerySelection<'t> {
    CurrentPageFiles,
    Explicit(Vec<GalleryEntry<'t>>),
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub struct GalleryEntry<'t> {
    source: Cow<'t, str>,
    image: GalleryEntrySource<'t>,
    arguments: Vec<GalleryArgument<'t>>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case", tag = "type", content = "source")]
pub enum GalleryEntrySource<'t> {
    HttpUrl(Cow<'t, str>),
    File(Cow<'t, str>),
    Inert(Cow<'t, str>),
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct GalleryData {
    source: String,
    arguments: Vec<GalleryArgumentData>,
    selection: GallerySelectionData,
    source_sha256: SourceSha256,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct GalleryArgumentData {
    source: String,
    name: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", tag = "type", content = "entries")]
enum GallerySelectionData {
    CurrentPageFiles,
    Explicit(Vec<GalleryEntryData>),
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct GalleryEntryData {
    source: String,
    image: GalleryEntrySourceData,
    arguments: Vec<GalleryArgumentData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", tag = "type", content = "source")]
enum GalleryEntrySourceData {
    HttpUrl(String),
    File(String),
    Inert(String),
}

impl<'de, 't> serde::Deserialize<'de> for Gallery<'t> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        use serde::de::Error;

        let data = GalleryData::deserialize(deserializer)?;
        if SourceSha256::digest(&data.source) != data.source_sha256 {
            return Err(D::Error::custom(
                "gallery source does not match its SHA-256 identity",
            ));
        }
        let Some(head_end) = gallery_head_end(&data.source) else {
            return Err(D::Error::custom("gallery source has no valid opener"));
        };
        let expected_arguments =
            parse_gallery_head_arguments(&data.source[..head_end], true).ok_or_else(
                || D::Error::custom("gallery source has malformed arguments"),
            )?;
        if !argument_data_matches(&expected_arguments, &data.arguments) {
            return Err(D::Error::custom(
                "gallery arguments do not match their authored source",
            ));
        }

        let selection = match data.selection {
            GallerySelectionData::CurrentPageFiles => {
                if head_end != data.source.len() {
                    return Err(D::Error::custom(
                        "current-page gallery source contains an unexpected body",
                    ));
                }
                GallerySelection::CurrentPageFiles
            }
            GallerySelectionData::Explicit(entries) => {
                let Some(ExplicitGalleryBody {
                    entries: expected,
                    owner_end,
                    residual_close_bracket: residual,
                }) = parse_explicit_gallery_entries(&data.source, head_end)
                else {
                    return Err(D::Error::custom(
                        "explicit gallery source has no valid entry body",
                    ));
                };
                if owner_end != data.source.len()
                    || residual
                    || expected.len() != entries.len()
                {
                    return Err(D::Error::custom(
                        "explicit gallery source has mismatched ownership",
                    ));
                }
                let mut output = Vec::with_capacity(entries.len());
                for (expected, actual) in expected.into_iter().zip(entries) {
                    if expected.source() != actual.source
                        || !entry_source_data_matches(expected.image(), &actual.image)
                        || !entry_arguments_match(&expected, &actual.arguments)
                    {
                        return Err(D::Error::custom(
                            "gallery entry does not match its authored source",
                        ));
                    }
                    output.push(actual.into_gallery_entry());
                }
                GallerySelection::Explicit(output)
            }
        };

        Ok(Gallery {
            source: Cow::Owned(data.source),
            arguments: data
                .arguments
                .into_iter()
                .map(GalleryArgumentData::into_gallery_argument)
                .collect(),
            selection,
            source_sha256: data.source_sha256,
        })
    }
}

impl GalleryArgumentData {
    fn into_gallery_argument(self) -> GalleryArgument<'static> {
        GalleryArgument {
            source: Cow::Owned(self.source),
            name: Cow::Owned(self.name),
            value: Cow::Owned(self.value),
        }
    }
}

impl GalleryEntryData {
    fn into_gallery_entry(self) -> GalleryEntry<'static> {
        GalleryEntry {
            source: Cow::Owned(self.source),
            image: self.image.into_gallery_entry_source(),
            arguments: self
                .arguments
                .into_iter()
                .map(GalleryArgumentData::into_gallery_argument)
                .collect(),
        }
    }
}

impl GalleryEntrySourceData {
    fn into_gallery_entry_source(self) -> GalleryEntrySource<'static> {
        match self {
            Self::HttpUrl(source) => GalleryEntrySource::HttpUrl(Cow::Owned(source)),
            Self::File(source) => GalleryEntrySource::File(Cow::Owned(source)),
            Self::Inert(source) => GalleryEntrySource::Inert(Cow::Owned(source)),
        }
    }
}

impl<'t> Gallery<'t> {
    pub(crate) fn new_cow(
        source: Cow<'t, str>,
        arguments: Vec<GalleryArgument<'t>>,
        selection: GallerySelection<'t>,
    ) -> Self {
        let source_sha256 = SourceSha256::digest(&source);
        Self {
            source,
            arguments,
            selection,
            source_sha256,
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// Returns the last authored value for this argument.
    pub fn argument(&self, name: &str) -> Option<&str> {
        self.arguments
            .iter()
            .rev()
            .find(|argument| argument.name() == name)
            .map(GalleryArgument::value)
    }

    pub fn arguments(&self) -> &[GalleryArgument<'t>] {
        &self.arguments
    }

    pub fn selection(&self) -> &GallerySelection<'t> {
        &self.selection
    }

    pub const fn source_sha256(&self) -> SourceSha256 {
        self.source_sha256
    }

    pub fn to_owned(&self) -> Gallery<'static> {
        Gallery {
            source: string_to_owned(&self.source),
            arguments: self
                .arguments
                .iter()
                .map(GalleryArgument::to_owned)
                .collect(),
            selection: self.selection.to_owned(),
            source_sha256: self.source_sha256,
        }
    }
}

impl<'t> GalleryArgument<'t> {
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub(crate) fn to_owned(&self) -> GalleryArgument<'static> {
        GalleryArgument {
            source: string_to_owned(&self.source),
            name: string_to_owned(&self.name),
            value: string_to_owned(&self.value),
        }
    }
}

impl GallerySelection<'_> {
    fn to_owned(&self) -> GallerySelection<'static> {
        match self {
            Self::CurrentPageFiles => GallerySelection::CurrentPageFiles,
            Self::Explicit(entries) => GallerySelection::Explicit(
                entries.iter().map(GalleryEntry::to_owned).collect(),
            ),
        }
    }
}

impl<'t> GalleryEntry<'t> {
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn image(&self) -> &GalleryEntrySource<'t> {
        &self.image
    }

    /// Returns the last authored value for this argument.
    pub fn argument(&self, name: &str) -> Option<&str> {
        self.arguments
            .iter()
            .rev()
            .find(|argument| argument.name() == name)
            .map(GalleryArgument::value)
    }

    pub fn arguments(&self) -> &[GalleryArgument<'t>] {
        &self.arguments
    }

    fn to_owned(&self) -> GalleryEntry<'static> {
        GalleryEntry {
            source: string_to_owned(&self.source),
            image: self.image.to_owned(),
            arguments: self
                .arguments
                .iter()
                .map(GalleryArgument::to_owned)
                .collect(),
        }
    }
}

impl GalleryEntrySource<'_> {
    pub fn source(&self) -> &str {
        match self {
            Self::HttpUrl(source) | Self::File(source) | Self::Inert(source) => source,
        }
    }

    fn to_owned(&self) -> GalleryEntrySource<'static> {
        match self {
            Self::HttpUrl(source) => GalleryEntrySource::HttpUrl(string_to_owned(source)),
            Self::File(source) => GalleryEntrySource::File(string_to_owned(source)),
            Self::Inert(source) => GalleryEntrySource::Inert(string_to_owned(source)),
        }
    }
}

pub(crate) fn gallery_head_end(source: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    if !source.starts_with("[[") {
        return None;
    }
    let mut index = 2;
    let mut quote = None;
    while index + 1 < bytes.len() {
        match (quote, bytes[index]) {
            (Some(_), b'\\') => index = (index + 2).min(bytes.len()),
            (Some(active), byte) if byte == active => {
                quote = None;
                index += 1;
            }
            (Some(_), _) => index += 1,
            (None, byte @ (b'\'' | b'"')) => {
                quote = Some(byte);
                index += 1;
            }
            (None, b']') if bytes[index + 1] == b']' => return Some(index + 2),
            (None, _) => index += 1,
        }
    }
    None
}

pub(crate) fn gallery_head_end_wikidot(source: &str) -> Option<usize> {
    gallery_head_end(source).or_else(|| {
        let rest = source.strip_prefix("[[")?;
        let close = rest.find(']')?;
        (rest.as_bytes().get(close + 1) == Some(&b']')).then_some(2 + close + 2)
    })
}

pub(crate) fn parse_gallery_head_arguments(
    source: &str,
    recover_non_assignment: bool,
) -> Option<Vec<GalleryArgument<'_>>> {
    let head_end = if recover_non_assignment {
        gallery_head_end_wikidot(source)?
    } else {
        gallery_head_end(source)?
    };
    if head_end != source.len() {
        return None;
    }
    let inner = source
        .strip_prefix("[[")
        .and_then(|inner| inner.strip_suffix("]]"))?;
    let inner = inner.trim_start_matches([' ', '\t']);
    let name_end = inner.find([' ', '\t', '\r', '\n']).unwrap_or(inner.len());
    if !inner[..name_end].eq_ignore_ascii_case("gallery") {
        return None;
    }
    let tail = &inner[name_end..];
    parse_gallery_arguments(tail, false).or_else(|| {
        recover_non_assignment
            .then(|| parse_gallery_arguments(tail, true))
            .flatten()
    })
}

pub(crate) struct ExplicitGalleryBody<'t> {
    pub entries: Vec<GalleryEntry<'t>>,
    pub owner_end: usize,
    pub residual_close_bracket: bool,
}

#[derive(Copy, Clone)]
pub(crate) struct GallerySourceLine<'t> {
    pub start: usize,
    pub end: usize,
    pub text: &'t str,
}

#[derive(Copy, Clone)]
pub(crate) enum GalleryLineCloser {
    Normal { owner_end: usize },
    Residual { owner_end: usize },
}

pub(crate) fn gallery_body_start(source: &str, head_end: usize) -> Option<usize> {
    if source[head_end..].starts_with("\r\n") {
        Some(head_end + 2)
    } else if source[head_end..].starts_with('\n') {
        Some(head_end + 1)
    } else {
        None
    }
}

pub(crate) fn next_gallery_line(
    source: &str,
    cursor: usize,
) -> (GallerySourceLine<'_>, Option<usize>) {
    let line_end = source[cursor..]
        .find('\n')
        .map_or(source.len(), |offset| cursor + offset);
    let line = source[cursor..line_end]
        .strip_suffix('\r')
        .unwrap_or(&source[cursor..line_end]);
    let next_cursor = (line_end < source.len()).then_some(line_end + 1);
    (
        GallerySourceLine {
            start: cursor,
            end: line_end,
            text: line,
        },
        next_cursor,
    )
}

pub(crate) fn match_gallery_closer_line(
    line: GallerySourceLine<'_>,
) -> Option<GalleryLineCloser> {
    let leading = line.text.len() - line.text.trim_start_matches([' ', '\t']).len();
    let trimmed = line.text.trim_matches([' ', '\t']);
    let residual = trimmed
        .get(.."[[/gallery]]]".len())
        .is_some_and(|close| close.eq_ignore_ascii_case("[[/gallery]]]"))
        && trimmed.len() == "[[/gallery]]]".len();
    if residual {
        return Some(GalleryLineCloser::Residual {
            owner_end: line.start + line.text.len() - 1,
        });
    }
    if line.text[leading..]
        .get(.."[[/gallery]]".len())
        .is_some_and(|close| close.eq_ignore_ascii_case("[[/gallery]]"))
    {
        return Some(GalleryLineCloser::Normal {
            owner_end: line.start + leading + "[[/gallery]]".len(),
        });
    }
    None
}

pub(crate) fn parse_explicit_gallery_entries<'t>(
    source: &'t str,
    head_end: usize,
) -> Option<ExplicitGalleryBody<'t>> {
    let mut cursor = gallery_body_start(source, head_end)?;
    let mut entries = Vec::new();

    loop {
        let (line, next_cursor) = next_gallery_line(source, cursor);
        if let Some(closer) = match_gallery_closer_line(line) {
            if entries.is_empty() {
                return None;
            }
            let (owner_end, residual_close_bracket) = match closer {
                GalleryLineCloser::Normal { owner_end } => (owner_end, false),
                GalleryLineCloser::Residual { owner_end } => (owner_end, true),
            };
            return Some(ExplicitGalleryBody {
                entries,
                owner_end,
                residual_close_bracket,
            });
        }

        entries.push(parse_raw_explicit_entry(line.text)?);
        cursor = next_cursor?;
    }
}

pub(crate) fn parse_gallery_entry_owned(line: String) -> Option<GalleryEntry<'static>> {
    let entry = parse_gallery_entry(&line)?;
    let image = entry.image.to_owned();
    let arguments = entry
        .arguments
        .iter()
        .map(GalleryArgument::to_owned)
        .collect();
    Some(GalleryEntry {
        source: Cow::Owned(line),
        image,
        arguments,
    })
}

pub(crate) fn parse_gallery_entry(line: &str) -> Option<GalleryEntry<'_>> {
    parse_gallery_entry_with_tail(line, true)
}

pub(crate) fn parse_gallery_entry_strict(line: &str) -> Option<GalleryEntry<'_>> {
    parse_gallery_entry_with_tail(line, false)
}

fn parse_gallery_entry_with_tail(
    line: &str,
    entry_tail: bool,
) -> Option<GalleryEntry<'_>> {
    let tail = line.strip_prefix(": ")?.trim_start_matches([' ', '\t']);
    let (image_source, arguments_source) = split_gallery_entry_source(tail)?;
    let image = classify_gallery_entry_source(image_source);
    let arguments = parse_gallery_arguments(arguments_source, entry_tail)?;
    Some(GalleryEntry {
        source: Cow::Borrowed(line),
        image,
        arguments,
    })
}

pub(crate) fn parse_raw_explicit_entry(line: &str) -> Option<GalleryEntry<'_>> {
    let entry = parse_gallery_entry(line)?;
    if parse_gallery_entry_strict(line).is_some() {
        return Some(entry);
    }
    let seamed =
        entry.image().source().contains("[[") || entry.image().source().contains("[!--");
    (!seamed).then_some(entry)
}

pub(crate) fn split_gallery_entry_source(value: &str) -> Option<(&str, &str)> {
    let bytes = value.as_bytes();
    let first = *bytes.first()?;
    if matches!(first, b'\'' | b'"') {
        let end = bytes[1..].iter().position(|byte| *byte == first)? + 2;
        return Some((&value[..end], &value[end..]));
    }
    let mut end = 0;
    while end < bytes.len() {
        if matches!(bytes[end], b' ' | b'\t') {
            break;
        }
        if let Some(token_end) = wikidot_gallery_token_span_end(value, end) {
            end = token_end;
            continue;
        }
        end += value[end..].chars().next()?.len_utf8();
    }
    (end > 0).then_some((&value[..end], &value[end..]))
}

pub(crate) fn contains_wikidot_gallery_token(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if wikidot_gallery_token_span_end(value, idx).is_some() {
            return true;
        }
        idx += value[idx..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn wikidot_gallery_token_span_end(value: &str, start: usize) -> Option<usize> {
    let rest = &value[start..];
    if let Some(after) = rest.strip_prefix("@@") {
        let close = after.find("@@")?;
        return Some(start + 2 + close + 2);
    }
    if let Some(after) = rest.strip_prefix("@<") {
        let close = after.find(">@")?;
        return Some(start + 2 + close + 2);
    }
    if let Some(after) = rest.strip_prefix("``") {
        let close = after.find("``")?;
        return Some(start + 2 + close + 2);
    }
    if !rest.starts_with("[[") {
        return None;
    }
    let head_end = rest[2..].find("]]")? + 2;
    let head = &rest[2..head_end];
    let name_len = head
        .bytes()
        .take_while(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .count();
    let name = &head[..name_len];
    let base = name.strip_suffix('_').unwrap_or(name);
    if base.eq_ignore_ascii_case("date")
        || base.eq_ignore_ascii_case("#")
        || base.eq_ignore_ascii_case("*user")
    {
        return Some(start + head_end + 2);
    }
    let close_tag = if base.eq_ignore_ascii_case("span") {
        "[[/span]]"
    } else if base.eq_ignore_ascii_case("size") {
        "[[/size]]"
    } else if base.eq_ignore_ascii_case("a") {
        "[[/a]]"
    } else {
        return None;
    };
    let body_start = head_end + 2;
    let close = rest[body_start..].to_ascii_lowercase().find(close_tag)?;
    Some(start + body_start + close + close_tag.len())
}

fn is_wikidot_blocked_gallery_scheme(value: &str) -> bool {
    let probe = value.trim_start().to_ascii_lowercase();
    probe.starts_with("javascript:")
        || probe.starts_with("vbscript:")
        || probe.starts_with("data:")
}

fn classify_gallery_entry_source(source: &str) -> GalleryEntrySource<'_> {
    let unquoted = source
        .as_bytes()
        .first()
        .copied()
        .filter(|quote| matches!(quote, b'\'' | b'"'))
        .filter(|quote| source.as_bytes().last() == Some(quote))
        .and_then(|_| source.get(1..source.len().saturating_sub(1)))
        .unwrap_or(source);
    if is_wikidot_blocked_gallery_scheme(unquoted) {
        GalleryEntrySource::Inert(Cow::Borrowed(source))
    } else if unquoted.contains("://") {
        GalleryEntrySource::HttpUrl(Cow::Borrowed(source))
    } else if unquoted.split_once(':').is_some() || unquoted.starts_with("//") {
        GalleryEntrySource::Inert(Cow::Borrowed(source))
    } else {
        GalleryEntrySource::File(Cow::Borrowed(source))
    }
}

fn has_gallery_argument_head(tail: &str) -> bool {
    let tail = tail.trim_start_matches([' ', '\t']);
    let rest = tail.trim_start_matches(|ch: char| {
        ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')
    });
    rest.len() < tail.len() && rest.trim_start_matches([' ', '\t']).starts_with('=')
}

fn gallery_quoted_value(value: &str, quote: u8) -> Option<(Cow<'_, str>, usize)> {
    let mut fallback = None;
    let mut escaped = false;
    let mut has_escape = false;
    for (index, byte) in value.bytes().enumerate() {
        if escaped {
            escaped = false;
            if byte == quote {
                has_escape = true;
                continue;
            }
        }
        if byte == b'\\' {
            escaped = true;
        } else if byte == quote {
            let tail = &value[index + 1..];
            if tail.is_empty() || tail.starts_with([' ', '\t']) {
                fallback.get_or_insert((index, has_escape));
                if tail.trim().is_empty() || has_gallery_argument_head(tail) {
                    fallback = Some((index, has_escape));
                    break;
                }
            }
        }
    }
    let (end, has_escape) = fallback?;
    let raw = &value[..end];
    let raw = if has_escape {
        let (escaped, quote) = if quote == b'"' {
            ("\\\"", "\"")
        } else {
            ("\\'", "'")
        };
        Cow::Owned(raw.replace(escaped, quote))
    } else {
        Cow::Borrowed(raw)
    };
    Some((raw, end + 1))
}

fn parse_gallery_arguments(
    value: &str,
    entry_tail: bool,
) -> Option<Vec<GalleryArgument<'_>>> {
    parse_gallery_arguments_with(value, entry_tail, gallery_quoted_value)
}

type GalleryQuotedValue = fn(&str, u8) -> Option<(Cow<'_, str>, usize)>;

fn parse_gallery_arguments_with(
    value: &str,
    entry_tail: bool,
    quoted_value: GalleryQuotedValue,
) -> Option<Vec<GalleryArgument<'_>>> {
    let bytes = value.as_bytes();
    let mut cursor = 0;
    let mut output = Vec::new();
    macro_rules! malformed {
        () => {
            if entry_tail {
                break;
            } else {
                return None;
            }
        };
    }
    while cursor < bytes.len() {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if cursor == bytes.len() {
            break;
        }
        let start = cursor;
        while bytes.get(cursor).is_some_and(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
        }) {
            cursor += 1;
        }
        if cursor == start {
            malformed!();
        }
        let name = &value[start..cursor];
        while bytes
            .get(cursor)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'=') {
            malformed!();
        }
        cursor += 1;
        while bytes
            .get(cursor)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            cursor += 1;
        }
        let argument_value = match bytes.get(cursor).copied() {
            Some(quote @ (b'\'' | b'"')) => {
                cursor += 1;
                let Some((quoted, consumed)) = quoted_value(&value[cursor..], quote)
                else {
                    malformed!();
                };
                cursor += consumed;
                quoted
            }
            Some(_) => {
                let content_start = cursor;
                while bytes
                    .get(cursor)
                    .is_some_and(|byte| !byte.is_ascii_whitespace())
                {
                    cursor += 1;
                }
                Cow::Borrowed(&value[content_start..cursor])
            }
            None => malformed!(),
        };
        output.push(GalleryArgument {
            source: Cow::Borrowed(&value[start..cursor]),
            name: Cow::Borrowed(name),
            value: argument_value,
        });
    }
    Some(output)
}

fn argument_data_matches(
    expected: &[GalleryArgument<'_>],
    actual: &[GalleryArgumentData],
) -> bool {
    expected.len() == actual.len()
        && expected.iter().zip(actual).all(|(expected, actual)| {
            expected.source() == actual.source
                && expected.name() == actual.name
                && expected.value() == actual.value
        })
}

fn entry_arguments_match(
    expected: &GalleryEntry<'_>,
    actual: &[GalleryArgumentData],
) -> bool {
    if argument_data_matches(expected.arguments(), actual) {
        return true;
    }
    let tail = expected
        .source()
        .strip_prefix(": ")
        .unwrap()
        .trim_start_matches([' ', '\t']);
    let (_, arguments) = split_gallery_entry_source(tail).unwrap();
    parse_gallery_arguments_with(arguments, true, |value, quote| {
        let end = value.bytes().position(|byte| byte == quote)?;
        Some((Cow::Borrowed(&value[..end]), end + 1))
    })
    .is_some_and(|legacy| argument_data_matches(&legacy, actual))
}

fn entry_source_data_matches(
    expected: &GalleryEntrySource<'_>,
    actual: &GalleryEntrySourceData,
) -> bool {
    match (expected, actual) {
        (
            GalleryEntrySource::HttpUrl(expected),
            GalleryEntrySourceData::HttpUrl(actual),
        )
        | (GalleryEntrySource::File(expected), GalleryEntrySourceData::File(actual))
        | (GalleryEntrySource::Inert(expected), GalleryEntrySourceData::Inert(actual)) => {
            expected == actual
        }
        _ => false,
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;

    #[test]
    fn gallery_deserializes_legacy_entries_with_inner_quotes() {
        let source = "[[gallery]]\n: photo.png alt=\"An \"inner\" title\" link=\"/photo\"\n[[/gallery]]";
        let head_end = gallery_head_end(source).unwrap();
        let parsed = parse_explicit_gallery_entries(source, head_end).unwrap();
        let gallery = Gallery::new_cow(
            Cow::Borrowed(source),
            Vec::new(),
            GallerySelection::Explicit(parsed.entries),
        );
        let mut serialized = serde_json::to_value(&gallery).unwrap();
        let entry = &mut serialized["selection"]["entries"][0];
        entry["arguments"] =
            serde_json::json!([{"source": "alt=\"An \"", "name": "alt", "value": "An "}]);
        let restored: Gallery = serde_json::from_value(serialized.clone()).unwrap();
        assert!(
            matches!(restored.selection(), GallerySelection::Explicit(entries)
            if entries[0].argument("alt") == Some("An "))
        );
        serialized["selection"]["entries"][0]["arguments"][0]["value"] =
            serde_json::json!("forged");
        assert!(serde_json::from_value::<Gallery>(serialized).is_err());
    }

    #[test]
    fn gallery_deserialization_rejects_malformed_shapes() {
        let source = "[[gallery size=\"original\"]]\n: x.png\n[[/gallery]]";
        let valid = Gallery::new_cow(
            Cow::Borrowed(source),
            vec![GalleryArgument {
                source: Cow::Borrowed("size=\"original\""),
                name: Cow::Borrowed("size"),
                value: Cow::Borrowed("original"),
            }],
            GallerySelection::Explicit(vec![GalleryEntry {
                source: Cow::Borrowed(": x.png"),
                image: GalleryEntrySource::File(Cow::Borrowed("x.png")),
                arguments: Vec::new(),
            }]),
        );
        let serialized = serde_json::to_value(&valid).unwrap();
        let parsed: Gallery<'_> = serde_json::from_value(serialized).unwrap();
        assert_eq!(parsed, valid);
        assert_eq!(parsed.source(), source);

        let mut value = serde_json::to_value(&valid).unwrap();
        value["source"] = serde_json::json!("no opener");
        value["source-sha256"] =
            serde_json::json!(SourceSha256::digest("no opener").to_hex());
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());

        let mut value = serde_json::to_value(&valid).unwrap();
        value["source"] = serde_json::json!("[[gallery bad]]");
        value["source-sha256"] =
            serde_json::json!(SourceSha256::digest("[[gallery bad]]").to_hex());
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());

        let mut value = serde_json::to_value(&valid).unwrap();
        value["arguments"] = serde_json::json!([]);
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());

        let mut value = serde_json::to_value(&valid).unwrap();
        value["selection"] = serde_json::json!({"type": "explicit", "entries": ["bad"]});
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());

        let mut value = serde_json::to_value(&valid).unwrap();
        value["selection"] = serde_json::json!({"type": "current-page-files"});
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());

        let mut value = serde_json::to_value(&valid).unwrap();
        let bad_body = "[[gallery size=\"original\"]]\nNOPE\n[[/gallery]]";
        value["source"] = serde_json::json!(bad_body);
        value["source-sha256"] =
            serde_json::json!(SourceSha256::digest(bad_body).to_hex());
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());

        let mut value = serde_json::to_value(&valid).unwrap();
        value["selection"]["entries"][0]["image"] =
            serde_json::json!({"type": "file", "source": "other.png"});
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());
    }

    fn valid_gallery_json() -> serde_json::Value {
        let source = "[[gallery size=\"original\"]]\n: x.png\n[[/gallery]]";
        let valid = Gallery::new_cow(
            Cow::Borrowed(source),
            vec![GalleryArgument {
                source: Cow::Borrowed("size=\"original\""),
                name: Cow::Borrowed("size"),
                value: Cow::Borrowed("original"),
            }],
            GallerySelection::Explicit(vec![GalleryEntry {
                source: Cow::Borrowed(": x.png"),
                image: GalleryEntrySource::File(Cow::Borrowed("x.png")),
                arguments: Vec::new(),
            }]),
        );
        serde_json::to_value(&valid).unwrap()
    }

    #[test]
    fn gallery_deserialization_and_helpers_cover_malformed_arguments_and_ownership() {
        let mut value = valid_gallery_json();
        value["source"] = serde_json::json!("[[notgallery]]");
        value["source-sha256"] =
            serde_json::json!(SourceSha256::digest("[[notgallery]]").to_hex());
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());

        let mut value = valid_gallery_json();
        let trailing = "[[gallery size=\"original\"]]\n: x.png\n[[/gallery]]\n";
        value["source"] = serde_json::json!(trailing);
        value["source-sha256"] =
            serde_json::json!(SourceSha256::digest(trailing).to_hex());
        assert!(serde_json::from_value::<Gallery<'_>>(value).is_err());

        assert_eq!(
            GalleryEntrySourceData::Inert("javascript:alert(1)".to_owned())
                .into_gallery_entry_source(),
            GalleryEntrySource::Inert(Cow::Owned("javascript:alert(1)".to_owned())),
        );
        assert_eq!(parse_gallery_head_arguments("[[gallery]]x", false), None);
        let arguments =
            parse_gallery_head_arguments("[[gallery size =  original]]", false)
                .expect("space-padded argument should parse");
        assert_eq!(arguments.len(), 1);
        assert_eq!(arguments[0].value(), "original");
        assert!(!entry_source_data_matches(
            &GalleryEntrySource::File(Cow::Borrowed("x.png")),
            &GalleryEntrySourceData::HttpUrl("x.png".to_owned()),
        ));
    }
}
