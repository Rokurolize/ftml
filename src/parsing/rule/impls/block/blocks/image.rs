/*
 * parsing/rule/impls/block/blocks/image.rs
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
use crate::delayed::{
    DelayedElement, DelayedTagImage, GeneratedImageAttribute, GeneratedKind,
};
use crate::parsing::discard_wikidot_controls;
use crate::tree::{
    AnchorTarget, FileSource, FloatAlignment, ImageSize, ImageSource, LinkLocation,
};
use crate::url::is_url;
use std::borrow::Cow;

pub const BLOCK_IMAGE: BlockRule = BlockRule {
    kind: BlockKind::Image,
    name: "block-image",
    accepts_names: &[
        "image", "=image", "<image", ">image", "f<image", "f=image", "f>image",
    ],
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
    debug!("Parsing image block (name {name}, in-head {in_head})");
    assert!(!flag_star, "Image doesn't allow star flag");
    assert!(!flag_score, "Image doesn't allow score flag");
    assert_block_name(&BLOCK_IMAGE, name);

    let generated = parser.generated_until_right_block();
    if generated
        .iter()
        .any(|slot| slot.kind == GeneratedKind::PageLink)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let generated_image = match generated.as_slice() {
        [] => None,
        [slot] => {
            let (key, suffix) = delayed_image_attribute(parser.full_text().inner(), slot)
                .ok_or_else(|| parser.make_err(ParseErrorKind::RuleFailed))?;
            let attribute = match key {
                "alt" => GeneratedImageAttribute::Alt,
                "link" => GeneratedImageAttribute::Link,
                _ => return Err(parser.make_err(ParseErrorKind::RuleFailed)),
            };
            Some((slot.clone(), attribute, suffix))
        }
        _ => return Err(parser.make_err(ParseErrorKind::RuleFailed)),
    };

    let (mut source, source_prefix_is_url, mut arguments) =
        if parser.settings().layout.legacy() {
            let mut probe = parser.clone();
            match probe.get_head_field_map_wikidot(&BLOCK_IMAGE, in_head) {
                Ok((source, arguments)) => {
                    parser.update(&probe);
                    let source_prefix_is_url =
                        is_wikidot_image_source_url(source.prefix_before_first_comment());
                    (
                        split_wikidot_image_head_field(discard_wikidot_controls(
                            source.into_cow(),
                        )),
                        source_prefix_is_url,
                        arguments,
                    )
                }
                Err(error) => {
                    if !in_head || !generated.is_empty() {
                        return Err(error);
                    }
                    match raw_image_head(parser) {
                        Some((source, arguments)) => {
                            let source = discard_wikidot_controls(source);
                            let source_prefix_is_url =
                                is_wikidot_image_source_url(&source);
                            (source, source_prefix_is_url, arguments)
                        }
                        None => return Err(error),
                    }
                }
            }
        } else {
            let (source, arguments) = parser.get_head_field_map(&BLOCK_IMAGE, in_head)?;
            let source_prefix_is_url = is_url(&source);
            (source, source_prefix_is_url, arguments)
        };
    if parser.settings().layout.legacy() {
        // A complete raw inline construct anywhere in the opener head makes
        // live reject the image block, leaving the whole opener literal.
        let head_end = parser.current().span.start;
        let head_text = &parser.full_text().inner()[opener_start..head_end];
        match scan_wikidot_crossline_raws(head_text) {
            CrosslineRawScan::NonEmptyRaw => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            CrosslineRawScan::Flattened(flattened_head) => {
                if !crate::wikidot_raw_escape::raw_escapes(&flattened_head).is_empty() {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
            }
            CrosslineRawScan::Unchanged => {
                if parser
                    .raw_escapes()
                    .iter()
                    .any(|escape| escape.start >= opener_start && escape.end <= head_end)
                {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
            }
        }
        match scan_wikidot_crossline_raws(&source) {
            CrosslineRawScan::Unchanged => {}
            CrosslineRawScan::Flattened(flattened) => {
                source = Cow::Owned(flattened);
            }
            CrosslineRawScan::NonEmptyRaw => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
        }
        arguments.map_values(|value| match scan_wikidot_crossline_raws(value) {
            CrosslineRawScan::Flattened(flattened) => Some(flattened),
            CrosslineRawScan::Unchanged | CrosslineRawScan::NonEmptyRaw => None,
        });
    }
    let (link, target) = if parser.settings().layout.legacy() {
        match arguments.get("link") {
            None => (None, None),
            Some(value) => {
                let (value, target) = split_wikidot_image_link_target(value)
                    .ok_or_else(|| parser.make_err(ParseErrorKind::RuleFailed))?;
                if value.starts_with(['\r', '\n']) {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
                let value = discard_wikidot_image_link_controls_keep_vt_ff(value);
                let link = parse_wikidot_image_link_target(value)
                    .ok_or_else(|| parser.make_err(ParseErrorKind::RuleFailed))?;
                (Some(link), target)
            }
        }
    } else {
        match arguments.get_with_bare("link") {
            None => (None, None),
            Some((value, bare)) => {
                let (value, target) = split_image_link_target(value);
                let link = if bare && value == "#" {
                    None
                } else {
                    Some(LinkLocation::parse(value))
                };
                (link, target)
            }
        }
    };
    let alignment = FloatAlignment::parse(name);
    let explicit_attachment_size = if parser.settings().layout.legacy() {
        arguments
            .get("size")
            .and_then(|value| ImageSize::parse_wikidot(&value))
    } else {
        None
    };

    let (source, source_target) = if parser.settings().layout.legacy() {
        split_wikidot_image_source_target(source)
    } else {
        (source, None)
    };
    let target = target.or(source_target);
    if is_url(&source) && !source_prefix_is_url {
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }
    let source = match if parser.settings().layout.legacy() {
        parse_wikidot_image_source(source, explicit_attachment_size)
    } else {
        parse_direct_image_source(source)
    } {
        Some(source) => source,
        None => return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments)),
    };

    if let Some((slot, attribute, suffix)) = generated_image {
        match attribute {
            GeneratedImageAttribute::Alt => {
                let _ = arguments.get("alt");
            }
            GeneratedImageAttribute::Link => {
                let _ = arguments.get("link");
            }
        }
        return success_elements(Element::Delayed(DelayedElement::tag_image(
            DelayedTagImage {
                source,
                link,
                target,
                alignment,
                attributes: arguments.to_wikidot_image_attribute_map(parser.settings()),
                attribute,
                suffix: Cow::Borrowed(suffix),
                id: slot.id,
            },
        )));
    }

    let element = Element::Image(Box::new(crate::tree::ImageElement {
        source,
        link,
        alignment,
        attributes: arguments.to_wikidot_image_attribute_map(parser.settings()),
        target,
    }));

    success_elements(element)
}

enum CrosslineRawScan {
    Unchanged,
    Flattened(String),
    NonEmptyRaw,
}

fn scan_wikidot_crossline_raws(text: &str) -> CrosslineRawScan {
    if !text.contains("@@") || !text.contains('\n') {
        return CrosslineRawScan::Unchanged;
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut changed = false;
    while i < bytes.len() {
        if bytes[i] != b'@' {
            let next = text[i..].find('@').map_or(bytes.len(), |rel| i + rel);
            out.push_str(&text[i..next]);
            i = next;
            continue;
        }
        let mut j = i;
        while j < bytes.len() && bytes[j] == b'@' {
            j += 1;
        }
        let run = j - i;
        if (run == 2 || run == 3)
            && let Some(rel_close) = text[j..].find("@@")
        {
            let close = j + rel_close;
            let mut k = close;
            while k < bytes.len() && bytes[k] == b'@' {
                k += 1;
            }
            let close_run = k - close;
            let body = &text[j..close];
            if body.ends_with('\n') && body.bytes().filter(|&b| b == b'\n').count() == 1 {
                if body == "\n" {
                    out.push(' ');
                    for _ in 2..close_run {
                        out.push('@');
                    }
                    i = k;
                    changed = true;
                    continue;
                }
                return CrosslineRawScan::NonEmptyRaw;
            }
        }
        out.push_str(&text[i..j]);
        i = j;
    }
    if changed {
        CrosslineRawScan::Flattened(out)
    } else {
        CrosslineRawScan::Unchanged
    }
}

fn raw_image_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<(Cow<'t, str>, Arguments<'t>)>
where
    'r: 't,
{
    let text = parser.full_text().inner();
    let start = parser.current().span.start;
    let close = text[start..].find("]]")? + start;
    let raw_head = &text[start..close];
    if !raw_head.contains('\n') {
        return None;
    }
    let head = raw_head.trim();
    if head.is_empty() {
        return None;
    }
    while parser.current().span.start < close {
        let current = parser.current();
        if matches!(current.token, Token::LeftComment | Token::InputEnd)
            || crate::parsing::rule::impls::block::parser::wikidot_head_at_user(parser)
            || crate::parsing::rule::impls::block::parser::wikidot_head_at_earlier_construct_for_image(parser)
        {
            return None;
        }
        if parser.at_body_end_boundary() {
            return None;
        }
        if crate::parsing::rule::impls::block::parser::wikidot_image_head_at_enclosing_inline_close(parser) {
            return None;
        }
        if (current.token == Token::LeftBlock
            && parser
                .wikidot_block_pair_at_head_byte(current.span.start)
                .is_some())
            || (current.token == Token::LeftBlockEnd
                && parser
                    .wikidot_block_pair_at_closer_byte(current.span.start)
                    .is_some())
        {
            return None;
        }
        parser.step().ok()?;
    }
    if parser.current().token != Token::RightBlock || parser.current().span.start != close
    {
        return None;
    }
    parser.step().ok()?;

    let (source, attribute_text) = match head.find(' ') {
        Some(index) => (&head[..index], &head[index + 1..]),
        None => (head, ""),
    };
    let mut arguments = Arguments::new();
    parse_raw_image_attributes(attribute_text, &mut arguments);
    Some((Cow::Borrowed(source), arguments))
}

fn parse_raw_image_attributes<'t>(text: &'t str, arguments: &mut Arguments<'t>) {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let key_start = index;
        while index < bytes.len()
            && bytes[index] != b'='
            && !bytes[index].is_ascii_whitespace()
        {
            index += 1;
        }
        let key = &text[key_start..index];
        let mut probe = index;
        while probe < bytes.len() && bytes[probe].is_ascii_whitespace() {
            probe += 1;
        }
        if probe >= bytes.len() || bytes[probe] != b'=' {
            if !key.is_empty() {
                arguments.insert_bare(key, Cow::Borrowed(""));
            }
            index = probe;
            continue;
        }
        probe += 1;
        while probe < bytes.len() && bytes[probe].is_ascii_whitespace() {
            probe += 1;
        }
        if probe < bytes.len() && matches!(bytes[probe], b'"' | b'\'') {
            let quote = bytes[probe];
            let value_start = probe + 1;
            let mut value_end = value_start;
            while value_end < bytes.len() && bytes[value_end] != quote {
                value_end += 1;
            }
            if !key.is_empty() {
                let value = &text[value_start..value_end];
                arguments.insert(key, Cow::Borrowed(value));
                if value.is_empty() {
                    arguments.mark_explicit_empty(Cow::Borrowed(key));
                }
            }
            index = if value_end < bytes.len() {
                value_end + 1
            } else {
                value_end
            };
        } else {
            let value_start = probe;
            let mut value_end = value_start;
            while value_end < bytes.len() && !bytes[value_end].is_ascii_whitespace() {
                value_end += 1;
            }
            if !key.is_empty() {
                arguments.insert(key, Cow::Borrowed(&text[value_start..value_end]));
            }
            index = value_end;
        }
    }
}

/// Live takes only the first whitespace-delimited token of an image head as
/// the filename; later tokens are attribute-like. A head assembled across a
/// gate seam keeps that whitespace inside the collected field, so split it
/// here as well.
fn split_wikidot_image_head_field<'t>(source: Cow<'t, str>) -> Cow<'t, str> {
    match source.find(|ch: char| ch.is_ascii_whitespace()) {
        Some(index) if index > 0 => Cow::Owned(source[..index].to_owned()),
        _ => source,
    }
}

fn parse_wikidot_image_source<'t>(
    source: Cow<'t, str>,
    explicit_attachment_size: Option<ImageSize>,
) -> Option<ImageSource<'t>> {
    if source.is_empty() {
        return Some(ImageSource::ImplicitAttachment {
            file: source,
            page: None,
            alt: Cow::Borrowed(""),
            size: explicit_attachment_size.unwrap_or(ImageSize::Medium),
        });
    }
    if source.starts_with(":first") {
        return Some(ImageSource::FirstAttachment);
    }
    if source.contains("flickr:") {
        let photo_id = match source {
            Cow::Borrowed(text) => Cow::Borrowed(extract_wikidot_flickr_photo_id(text)),
            Cow::Owned(text) => {
                Cow::Owned(extract_wikidot_flickr_photo_id(&text).to_owned())
            }
        };
        return Some(ImageSource::Flickr { photo_id });
    }
    let quoted_inner = match source.as_bytes().first() {
        Some(b'\'') => source
            .strip_prefix('\'')
            .and_then(|inner| inner.strip_suffix('\'')),
        Some(b'"') => source
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"')),
        _ => None,
    };
    if let Some(inner) = quoted_inner {
        if is_url(inner) {
            return Some(ImageSource::Direct(FileSource::Url(source)));
        }
        let alt = source
            .rsplit('/')
            .next()
            .unwrap_or(source.as_ref())
            .to_owned();
        return Some(ImageSource::ImplicitAttachment {
            file: source,
            page: None,
            alt: Cow::Owned(alt),
            size: ImageSize::Medium,
        });
    }
    if source.starts_with("mailto:") || source.starts_with("dns:") {
        let alt = source
            .rsplit('/')
            .next()
            .unwrap_or(source.as_ref())
            .to_owned();
        return Some(ImageSource::ImplicitAttachment {
            file: source,
            page: None,
            alt: Cow::Owned(alt),
            size: ImageSize::Medium,
        });
    }
    if source.contains("&#") {
        return Some(ImageSource::Direct(match source {
            Cow::Borrowed(source) => match source.rsplit_once('/') {
                Some((page, file)) => FileSource::File2 {
                    page: Cow::Borrowed(page),
                    file: Cow::Borrowed(file),
                },
                None => FileSource::File1 {
                    file: Cow::Borrowed(source),
                },
            },
            Cow::Owned(source) => match source.rsplit_once('/') {
                Some((page, file)) => FileSource::File2 {
                    page: Cow::Owned(page.to_owned()),
                    file: Cow::Owned(file.to_owned()),
                },
                None => FileSource::File1 {
                    file: Cow::Owned(source),
                },
            },
        }));
    }
    if source
        .chars()
        .next()
        .is_some_and(|ch| !ch.is_ascii() && ch.is_whitespace())
    {
        let trimmed =
            source.trim_start_matches(|ch: char| !ch.is_ascii() && ch.is_whitespace());
        if is_url(trimmed) {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            let mut encoded = String::with_capacity(source.len() + 8);
            for byte in source.bytes() {
                if !byte.is_ascii() {
                    encoded.push('%');
                    encoded.push(char::from(HEX[usize::from(byte >> 4)]));
                    encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
                } else {
                    encoded.push(char::from(byte));
                }
            }
            return Some(ImageSource::Direct(FileSource::Url(Cow::Owned(encoded))));
        }
    }
    if source.contains("://") {
        return Some(ImageSource::Direct(FileSource::Url(source)));
    }

    match source {
        Cow::Borrowed(source) => {
            let parsed = FileSource::parse_wikidot(source)?;
            Some(classify_wikidot_image_source(
                parsed,
                Cow::Borrowed(source),
                explicit_attachment_size,
            ))
        }
        Cow::Owned(source) => {
            let parsed = FileSource::parse_wikidot(&source)?.to_owned();
            Some(classify_wikidot_image_source(
                parsed,
                Cow::Owned(source),
                explicit_attachment_size,
            ))
        }
    }
}

fn extract_wikidot_flickr_photo_id(source: &str) -> &str {
    let prefix_len = "flickr:".len();
    if source
        .get(..prefix_len)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("flickr:"))
    {
        let rest = &source[prefix_len..];
        let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        &rest[..digits_len]
    } else {
        ""
    }
}

fn classify_wikidot_image_source<'t>(
    source: FileSource<'t>,
    alt: Cow<'t, str>,
    explicit_attachment_size: Option<ImageSize>,
) -> ImageSource<'t> {
    match source {
        FileSource::File1 { file } if !file.starts_with('/') => {
            let size = explicit_attachment_size
                .or_else(|| default_wikidot_attachment_size(&file));
            match size {
                Some(size) => ImageSource::ImplicitAttachment {
                    file,
                    page: None,
                    alt,
                    size,
                },
                None => ImageSource::Direct(FileSource::File1 { file }),
            }
        }
        FileSource::File2 { page, file } => {
            let size = explicit_attachment_size
                .or_else(|| default_wikidot_attachment_size(&file));
            match size {
                Some(size) => {
                    let alt = if file.is_empty() {
                        match alt {
                            Cow::Borrowed(text) => {
                                Cow::Borrowed(last_wikidot_image_path_segment(text))
                            }
                            Cow::Owned(text) => Cow::Owned(
                                last_wikidot_image_path_segment(&text).to_owned(),
                            ),
                        }
                    } else {
                        Cow::Owned(file.as_ref().to_owned())
                    };
                    ImageSource::ImplicitAttachment {
                        alt,
                        file,
                        page: Some(page),
                        size,
                    }
                }
                None => ImageSource::Direct(FileSource::File2 { page, file }),
            }
        }
        source => ImageSource::Direct(source),
    }
}

fn last_wikidot_image_path_segment(source: &str) -> &str {
    source
        .rsplit('/')
        .find(|segment| !segment.is_empty())
        .unwrap_or("")
}

fn default_wikidot_attachment_size(file: &str) -> Option<ImageSize> {
    const ORIGINAL_DISPLAY_EXTENSIONS: [&str; 3] = ["png", "jpg", "gif"];

    let displays_original = file.rsplit_once('.').is_some_and(|(_, extension)| {
        ORIGINAL_DISPLAY_EXTENSIONS
            .iter()
            .any(|original| extension.eq_ignore_ascii_case(original))
    });
    (!displays_original).then_some(ImageSize::Medium)
}

fn parse_direct_image_source<'t>(source: Cow<'t, str>) -> Option<ImageSource<'t>> {
    match source {
        Cow::Borrowed(source) => FileSource::parse(source).map(ImageSource::Direct),
        Cow::Owned(source) => FileSource::parse(&source)
            .map(|source| source.to_owned())
            .map(ImageSource::Direct),
    }
}

fn is_wikidot_image_source_url(source: &str) -> bool {
    is_url(source.strip_prefix('*').unwrap_or(source))
}

fn split_wikidot_image_source_target<'t>(
    source: Cow<'t, str>,
) -> (Cow<'t, str>, Option<AnchorTarget>) {
    if !source.starts_with('*') {
        return (source, None);
    }
    let source = match source {
        Cow::Borrowed(text) => Cow::Borrowed(&text[1..]),
        Cow::Owned(text) => Cow::Owned(text[1..].to_owned()),
    };
    (source, Some(AnchorTarget::NewTab))
}

fn discard_wikidot_image_link_controls_keep_vt_ff<'t>(
    value: Cow<'t, str>,
) -> Cow<'t, str> {
    let needs_strip = value
        .bytes()
        .any(|b| matches!(b, 0x00..=0x08 | 0x0e..=0x1a | 0x1c..=0x1f));
    if !needs_strip {
        return value;
    }
    let filtered: String = value
        .chars()
        .filter(|&ch| {
            let cp = ch as u32;
            !matches!(cp, 0x00..=0x08 | 0x0e..=0x1a | 0x1c..=0x1f)
        })
        .collect();
    Cow::Owned(filtered)
}

fn split_wikidot_image_link_target<'t>(
    value: Cow<'t, str>,
) -> Option<(Cow<'t, str>, Option<AnchorTarget>)> {
    let starred = value.starts_with('*');
    let start = usize::from(starred);
    let target = starred.then_some(AnchorTarget::NewTab);
    if start == 0 {
        return Some((value, target));
    }
    let value = match value {
        Cow::Borrowed(text) => Cow::Borrowed(&text[start..]),
        Cow::Owned(text) => Cow::Owned(text[start..].to_owned()),
    };
    Some((value, target))
}

fn split_image_link_target(value: Cow<'_, str>) -> (Cow<'_, str>, Option<AnchorTarget>) {
    match value.strip_prefix('*') {
        Some(rest) => (
            Cow::Owned(rest.trim_start().to_owned()),
            Some(AnchorTarget::NewTab),
        ),
        None => {
            let trimmed = value.trim_start();
            if trimmed.len() == value.len() {
                (value, None)
            } else {
                (Cow::Owned(trimmed.to_owned()), None)
            }
        }
    }
}

fn collapse_wikidot_image_link_horizontal_spaces<'t>(
    value: Cow<'t, str>,
) -> Cow<'t, str> {
    if !value.bytes().any(|byte| matches!(byte, b' ' | b'\t')) {
        return value;
    }

    let mut collapsed = String::with_capacity(value.len());
    let mut in_space = false;
    for character in value.chars() {
        if matches!(character, ' ' | '\t') {
            if !in_space {
                collapsed.push(' ');
                in_space = true;
            }
        } else {
            in_space = false;
            collapsed.push(character);
        }
    }
    Cow::Owned(collapsed)
}

fn parse_wikidot_image_link_target<'t>(target: Cow<'t, str>) -> Option<LinkLocation<'t>> {
    let target = collapse_wikidot_image_link_horizontal_spaces(target);
    if target == "#" {
        return Some(LinkLocation::Url(Cow::Borrowed("javascript:;")));
    }

    if let Some((scheme, rest)) = target.split_once("://") {
        if !matches!(scheme, "http" | "https" | "ftp" | "gopher" | "news") {
            return None;
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.split_once(']').map(|(host, _)| host))
            .unwrap_or_else(|| host.split(':').next().unwrap_or_default());
        if host.is_empty() {
            return None;
        }
        return Some(LinkLocation::Url(target));
    }

    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let anchor = target.starts_with('#');
    let target = if anchor {
        target.as_ref()
    } else {
        target.trim_start_matches('/')
    };
    let mut encoded = String::with_capacity(target.len() + usize::from(!anchor));
    if !anchor {
        encoded.push('/');
    }
    for byte in target.bytes() {
        if matches!(byte, b'\x0b' | b'\x0c') {
            continue;
        }
        if matches!(byte, b' ' | b'\\') || !byte.is_ascii() {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        } else {
            encoded.push(char::from(byte));
        }
    }

    Some(LinkLocation::Url(Cow::Owned(encoded)))
}

fn delayed_image_attribute<'a>(
    source: &'a str,
    slot: &crate::delayed::GeneratedInput,
) -> Option<(&'a str, &'a str)> {
    let prefix = &source[..slot.source_range.start];
    let equals = prefix.rfind('=')?;
    if !prefix[equals + 1..]
        .chars()
        .all(|character| matches!(character, '"' | '\''))
    {
        return None;
    }
    let key_start = prefix[..equals]
        .rfind(|character: char| {
            !(character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        })
        .map_or(0, |position| position + 1);
    let key = &prefix[key_start..equals];
    let quote = *source
        .as_bytes()
        .get(slot.source_range.start.checked_sub(1)?)?;
    if !matches!(quote, b'"' | b'\'') {
        return None;
    }
    let suffix_end = source[slot.source_range.end..]
        .bytes()
        .position(|byte| byte == quote)?;
    let suffix = &source[slot.source_range.end..slot.source_range.end + suffix_end];
    (!key.is_empty()).then_some((key, suffix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_image(
        source: &str,
        layout: Layout,
    ) -> (String, Vec<crate::parsing::ParseError>) {
        render_image_with_page(source, layout, PageInfo::dummy())
    }

    fn render_image_with_page(
        source: &str,
        layout: Layout,
        page_info: PageInfo,
    ) -> (String, Vec<crate::parsing::ParseError>) {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        (html, errors)
    }

    fn render_wikidot_preview(source: &str) -> (String, Vec<crate::parsing::ParseError>) {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("scp-wiki");
        page_info.page = cow!("");
        page_info.category = None;
        render_image_with_page(source, Layout::Wikidot, page_info)
    }

    fn escape_html_attribute(value: &str) -> String {
        let mut escaped = String::with_capacity(value.len());
        for character in value.chars() {
            match character {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '\'' => escaped.push_str("&#39;"),
                '"' => escaped.push_str("&quot;"),
                _ => escaped.push(character),
            }
        }
        escaped
    }

    fn escape_html_text(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn wrap_v7_image(name: &str, image: String) -> String {
        let class = match name {
            "image" => return image,
            "=image" => "image-container aligncenter",
            "<image" => "image-container alignleft",
            ">image" => "image-container alignright",
            "f<image" => "image-container floatleft",
            "f>image" => "image-container floatright",
            _ => panic!("unexpected image spelling {name:?}"),
        };
        format!(r#"<div class="{class}">{image}</div>"#)
    }

    fn expected_v7_attachment(name: &str, file: &str, alt: &str, class: &str) -> String {
        let file = escape_html_attribute(file);
        let alt = escape_html_attribute(alt);
        let image = if class == "image" {
            format!(
                r#"<img src="/local--resized-images//{file}/medium.jpg" alt="{alt}" class="{class}">"#,
                file = file,
                class = class,
                alt = alt,
            )
        } else {
            format!(
                r#"<img src="/local--resized-images//{file}/medium.jpg" class="{class}" alt="{alt}">"#,
                file = file,
                class = class,
                alt = alt,
            )
        };
        wrap_v7_image(
            name,
            format!(
                r#"<a href="/local--files//{file}">{image}</a>"#,
                file = file,
                image = image,
            ),
        )
    }

    #[test]
    fn wikidot_v7_image_family_matches_all_84_evidence_rows() {
        let families = [
            ("image", "IMAGE"),
            ("=image", "=IMAGE"),
            ("<image", "<IMAGE"),
            (">image", ">IMAGE"),
            ("f<image", "F<IMAGE"),
            ("f>image", "F>IMAGE"),
        ];
        let mut row_count = 0;

        for (name, uppercase_name) in families {
            let literal_cases = [
                (format!("[[{name}]]"), format!("[[{name}]]")),
                (format!("[[{name}"), format!("[[{name}")),
                (
                    format!("[[{uppercase_name}]]"),
                    format!("[[{uppercase_name}]]"),
                ),
            ];
            for (source, literal) in literal_cases {
                row_count += 1;
                let (html, _) = render_wikidot_preview(&source);
                assert_eq!(
                    html,
                    format!("<p>{}</p>", escape_html_text(&literal)),
                    "{source:?}",
                );
            }

            let literal = format!("[[{name}]]");
            let boundary = format!("start-{literal}-middle\n\n{literal}");
            row_count += 1;
            let (html, _) = render_wikidot_preview(&boundary);
            let literal = escape_html_text(&literal);
            assert_eq!(
                html,
                format!("<p>start-{literal}-middle</p><p>{literal}</p>"),
                "{boundary:?}",
            );

            let attachment_cases = [
                (
                    "v7ws=\"alpha\tbeta\u{a0}gamma\"",
                    "v7ws=\"alpha",
                    "v7ws=\"alpha",
                    "image",
                ),
                (
                    "v7ser=\"serialized body\"",
                    "v7ser=\"serialized",
                    "v7ser=\"serialized",
                    "image",
                ),
                (
                    "v7text=\"visible text\"",
                    "v7text=\"visible",
                    "v7text=\"visible",
                    "image",
                ),
                (
                    "class=\"one\" class=\"two\"",
                    "class=\"one\"",
                    "class=\"one\"",
                    "two",
                ),
                ("class=\"\"", "class=\"\"", "class=\"\"", "image"),
                (
                    "v7UnknownArgument=\"x\"",
                    "v7UnknownArgument=\"x\"",
                    "v7UnknownArgument=\"x\"",
                    "image",
                ),
                (
                    "class='single quoted' data-v7=unquoted",
                    "class='single",
                    "class='single",
                    "image",
                ),
                (
                    "srcset=\"javascript:alert(1) 1x\"",
                    "srcset=\"javascript:alert(1)",
                    "srcset=\"javascript:alert(1)",
                    "image",
                ),
                (
                    r#"srcset="https:\\example.test\path""#,
                    r#"srcset="https://example.test/path""#,
                    r#"srcset="https:\\example.test\path""#,
                    "image",
                ),
            ];
            for (tail, file, alt, class) in attachment_cases {
                row_count += 1;
                let source = format!("[[{name} {tail}]]");
                let (html, errors) = render_wikidot_preview(&source);
                assert!(errors.is_empty(), "{source:?}: {errors:#?}");
                assert_eq!(
                    html,
                    expected_v7_attachment(name, file, alt, class),
                    "{source:?}",
                );
                assert!(!html.contains(r#"href="javascript:"#), "{source:?}: {html}");
                assert!(!html.contains(r#"src="javascript:"#), "{source:?}: {html}");
            }

            let percent_encoded = format!(
                r#"[[{name} srcset="https://example.test/%6a%61vascript%3aalert(1)"]]"#
            );
            row_count += 1;
            let (html, errors) = render_wikidot_preview(&percent_encoded);
            assert!(errors.is_empty(), "{percent_encoded:?}: {errors:#?}");
            let img = concat!(
                r#"<img src="srcset=&quot;https://example.test/%6a%61vascript%3aalert(1)&quot;" "#,
                r#"alt="%6a%61vascript%3aalert(1)&quot;" class="image">"#,
            )
            .to_owned();
            let expected = if name == "image" {
                img
            } else {
                wrap_v7_image(name, img)
            };
            assert_eq!(html, expected, "{percent_encoded:?}");
            assert!(!html.contains("<a "), "{percent_encoded:?}: {html}");
            assert!(!html.contains("javascript:"), "{percent_encoded:?}: {html}");
        }
        assert_eq!(row_count, 84);
    }

    #[test]
    fn wikidot_double_quoted_image_links_preserve_legacy_internal_targets() {
        for (target, expected_href) in [
            ("SCP-002", "/SCP-002"),
            ("scp-002", "/scp-002"),
            ("ScP-002", "/ScP-002"),
            ("Component:Image-Block", "/Component:Image-Block"),
            ("component:image-block", "/component:image-block"),
            ("Foo Bar", "/Foo%20Bar"),
            ("foo_bar", "/foo_bar"),
            ("日本語", "/%E6%97%A5%E6%9C%AC%E8%AA%9E"),
            ("SCP-002/noredirect/true", "/SCP-002/noredirect/true"),
            ("/SCP-002", "/SCP-002"),
            ("#Section", "#Section"),
            (".", "/."),
            ("..", "/.."),
            ("//Example.COM/Path", "/Example.COM/Path"),
            ("mailto:User@Example.COM", "/mailto:User@Example.COM"),
            ("", "/"),
        ] {
            let source =
                format!(r#"[[image https://example.com/x.png link="{target}"]]"#,);
            let (html, errors) = render_image(&source, Layout::Wikidot);

            assert!(errors.is_empty(), "{target:?}: {errors:#?}");
            assert_eq!(
                html,
                format!(
                    r#"<a href="{expected_href}"><img src="https://example.com/x.png" alt="x.png" class="image"></a>"#,
                ),
                "{target:?}",
            );
        }
    }

    #[test]
    fn wikidot_qualified_https_image_link_accepts_uppercase_host_labels() {
        let source = concat!(
            "BEGIN|[[image https://example.com/x.png ",
            r#"link="https://Example.COM/Path?Q=X#Frag"]]|END"#,
        );
        let (html, errors) = render_image(source, Layout::Wikidot);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.contains(
                r#"<a href="https://Example.COM/Path?Q=X#Frag"><img src="https://example.com/x.png""#,
            ),
            "{html}",
        );
    }

    #[test]
    fn wikidot_qualified_https_image_links_accept_host_case_variants() {
        for target in [
            "http://example.com/Path?Q=X#Frag",
            "https://example.com/Path?Q=X#Frag",
            "https://Example.com/path",
            "http://example.COM/path",
            "https://example.COM/path",
            "https://EXAMPLE.COM/path",
        ] {
            let source =
                format!(r#"[[image https://example.com/x.png link="{target}"]]"#);
            let (html, errors) = render_image(&source, Layout::Wikidot);

            assert!(errors.is_empty(), "{target}: {errors:#?}");
            assert!(
                html.contains(&format!(r#"<a href="{target}"><img "#)),
                "{target}: {html}",
            );
            assert!(!html.contains("[[image "), "{target}: {html}");
        }
    }

    #[test]
    fn wikidot_image_link_with_leading_whitespace_stays_literal() {
        for target in [" https://example.com/", "* https://example.com/"] {
            let (html, _) =
                render_wikidot_preview(&format!("[[image foo.gif link=\"{target}\"]]"));
            assert!(html.contains("[[image foo.gif"), "{html}");
            assert!(!html.contains("<img"), "{html}");
        }
        let (html, _) =
            render_wikidot_preview("[[image foo.gif link=\"*https://example.com/\"]]");
        assert!(html.contains("target=\"_blank\""), "{html}");
    }

    #[test]
    fn wikidot_single_quoted_and_bare_image_links_remain_inert() {
        for target in [
            "SCP-002",
            "scp-002",
            "ScP-002",
            "Component:Image-Block",
            "component:image-block",
            "Foo Bar",
            "foo_bar",
            "日本語",
            "/SCP-002",
            "SCP-002/noredirect/true",
            "#Section",
            ".",
            "..",
            "https://Example.COM/Path?Q=X#Frag",
            "//Example.COM/Path",
            "mailto:User@Example.COM",
            "",
        ] {
            for argument in [format!("link='{target}'"), format!("link={target}")] {
                let source = format!("[[image https://example.com/x.png {argument}]]");
                let (html, errors) = render_image(&source, Layout::Wikidot);

                assert!(errors.is_empty(), "{argument}: {errors:#?}");
                assert_eq!(
                    html,
                    r#"<img src="https://example.com/x.png" alt="x.png" class="image">"#,
                    "{argument}",
                );
            }
        }
    }

    #[test]
    fn malformed_qualified_image_link_target_stays_literal_and_inert() {
        let source = concat!(
            "[[image https://example.com/x.png ",
            r#"link="https://"]]tail"#,
        );
        let (html, errors) = render_image(source, Layout::Wikidot);

        assert!(!errors.is_empty());
        assert!(!html.contains("<img"), "{html}");
        assert!(!html.contains("<a href=\"https://\"><img"));
        assert!(html.contains("[[image "), "{html}");
        assert!(html.contains("]]tail"), "{html}");
    }

    #[test]
    fn repeated_malformed_qualified_image_links_stay_bounded_and_inert() {
        const CANDIDATE_COUNT: usize = 128;
        let candidate = concat!(
            "[[image https://example.com/x.png ",
            r#"link="https://"]]"#,
            "\n",
        );
        let source = candidate.repeat(CANDIDATE_COUNT);
        crate::reset_work();
        let (html, errors) = render_image(&source, Layout::Wikidot);

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(!errors.is_empty());
        assert_eq!(html.matches("[[image ").count(), CANDIDATE_COUNT);
        assert_eq!(html.matches("<img").count(), 0);
    }

    #[test]
    fn wikijump_image_link_behavior_is_unchanged() {
        let source = concat!(
            "[[image https://example.com/x.png ",
            r#"link="https://Example.COM/Path?Q=X#Frag"]]"#,
        );
        let (html, errors) = render_image(source, Layout::Wikijump);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains(r#"href="https://Example.COM/Path?Q=X#Frag""#));
        assert!(html.contains("<img"));
    }

    #[test]
    fn wikijump_relative_image_behavior_is_unchanged() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[=image photo.png]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        let [Element::Image(image)] = tree.elements.as_slice() else {
            panic!("expected direct image element, got {:?}", tree.elements);
        };
        assert_eq!(
            image.source,
            ImageSource::Direct(FileSource::File1 {
                file: cow!("photo.png"),
            }),
        );

        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert_eq!(
            html,
            concat!(
                r#"<div class="wj-image-container wj-align-center">"#,
                r#"<img class="wj-image" src="https://sandbox.wjfiles.com/local--files/some-page/photo.png">"#,
                "</div>",
            ),
        );
        assert!(!html.contains("local--resized-images"));
        assert!(!html.contains("<a "));
    }

    #[test]
    fn wikidot_image_accepts_multi_segment_local_source() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[image a/b/c/d.png]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let [Element::Image(image)] = tree.elements.as_slice() else {
            panic!("expected direct image element, got {:?}", tree.elements);
        };
        assert_eq!(
            image.source,
            ImageSource::Direct(FileSource::File2 {
                page: cow!("a/b/c"),
                file: cow!("d.png"),
            }),
        );
    }

    #[test]
    fn wikidot_root_file_source_has_one_path_separator() {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("sandbox");
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[image /my-picture.png]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<img src=\"/local--files/my-picture.png\" alt=\"my-picture.png\" class=\"image\">",
        );
    }

    #[test]
    fn wikidot_unsaved_preview_links_relative_images_to_medium_resizes() {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("sandbox-for-codex");
        page_info.page = cow!("");
        page_info.category = None;
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[image fog-green.svg]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<a href=\"/local--files//fog-green.svg\">",
                "<img src=\"/local--resized-images//fog-green.svg/medium.jpg\" alt=\"fog-green.svg\" class=\"image\">",
                "</a>",
            ),
        );
    }

    #[test]
    fn wikidot_local_image_size_variants_match_live_resize_boundary() {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("sandbox-for-codex");
        page_info.page = cow!("");
        page_info.category = None;
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (size, suffix) in [
            ("square", "square.jpg"),
            ("thumbnail", "thumbnail.jpg"),
            ("small", "small.jpg"),
            ("medium", "medium.jpg"),
        ] {
            for name in ["f=image", "=image"] {
                let source = format!(r#"[[{name} photo.png size="{size}"]]"#);
                let tokenization = crate::tokenize(&source);
                let (tree, errors) =
                    crate::parse(&tokenization, &page_info, &settings).into();
                let html = crate::render::html::HtmlRender
                    .render(&tree, &page_info, &settings)
                    .body;

                assert!(errors.is_empty(), "{source}: {errors:#?}");
                assert!(
                    html.contains(&format!("/local--resized-images//photo.png/{suffix}")),
                    "{source}: {html}",
                );
                assert!(
                    html.contains("href=\"/local--files//photo.png\""),
                    "{source}: {html}",
                );
            }
        }
    }

    #[test]
    fn wikidot_invalid_empty_and_unquoted_local_image_size_stay_unresized() {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("sandbox-for-codex");
        page_info.page = cow!("");
        page_info.category = None;
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for size_argument in [r#"size="bogus""#, r#"size="""#, "size=small"] {
            for name in ["f=image", "=image"] {
                let source = format!("[[{name} photo.png {size_argument}]]");
                let tokenization = crate::tokenize(&source);
                let (tree, errors) =
                    crate::parse(&tokenization, &page_info, &settings).into();
                let html = crate::render::html::HtmlRender
                    .render(&tree, &page_info, &settings)
                    .body;

                assert!(errors.is_empty(), "{source}: {errors:#?}");
                assert!(!html.contains("local--resized-images"), "{source}: {html}");
                assert!(!html.contains("<a "), "{source}: {html}");
                assert!(
                    html.contains("src=\"/local--files//photo.png\""),
                    "{source}: {html}",
                );
            }
        }
    }

    #[test]
    fn wikidot_size_lookalikes_outside_bare_pairs_keep_file_type_default() {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("sandbox-for-codex");
        page_info.page = cow!("");
        page_info.category = None;
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            r#"[[f=image photo.png alt="a size=b"]]"#,
            "[[f=image photo.png [!-- size=small --]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;

            assert!(errors.is_empty(), "{source}: {errors:#?}");
            assert!(!html.contains("local--resized-images"), "{source}: {html}");
            assert!(
                html.contains("src=\"/local--files//photo.png\""),
                "{source}: {html}",
            );
        }
    }

    #[test]
    fn wikidot_20260913_image_argument_boundaries_match_live() {
        for (source, expected_fragment, forbidden_fragment, expect_errors) in [
            (
                r#"[[f=image https://example.com/a.png width="200px"]]"#,
                r#"width="200px""#,
                "__never__",
                false,
            ),
            (
                r#"[[f=image https://example.com/a.png width="200"]]"#,
                r#"width="200""#,
                "__never__",
                false,
            ),
            (
                r#"[[f=image https://example.com/a.png width="50%"]]"#,
                r#"width="50%""#,
                "__never__",
                false,
            ),
            (
                r#"[[f=image https://example.com/a.png width=""]]"#,
                "<img",
                "width=\"200",
                false,
            ),
            (
                "[[f=image https://example.com/a.png width=200px]]",
                "<img",
                " width=",
                false,
            ),
            (
                "[[f=image https://example.com/a.png width=200]]",
                "<img",
                " width=",
                false,
            ),
            (
                "[[f<image https://example.com/a.png]]",
                "image-container floatleft",
                "__never__",
                false,
            ),
            (
                "[[f>image https://example.com/a.png]]",
                "image-container floatright",
                "__never__",
                false,
            ),
            (
                "[[ff<image https://example.com/a.png]]",
                "[[ff&lt;image ",
                "<img",
                true,
            ),
            (
                "[[f >image https://example.com/a.png]]",
                "[[f &gt;image ",
                "<img",
                true,
            ),
            (
                "[[= image https://example.com/a.png]]",
                "[[= image ",
                "<img",
                true,
            ),
            (
                "[[== image https://example.com/a.png]]",
                "[[== image ",
                "<img",
                true,
            ),
        ] {
            let (html, errors) = render_image(source, Layout::Wikidot);
            assert_eq!(!errors.is_empty(), expect_errors, "{source}: {errors:#?}");
            assert!(html.contains(expected_fragment), "{source}: {html}");
            assert!(!html.contains(forbidden_fragment), "{source}: {html}");
        }
    }

    #[test]
    fn wikidot_implicit_attachment_preserves_typed_current_page_provenance() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[=image fog-green.svg class=\"hero\"]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        let [Element::Image(image)] = tree.elements.as_slice() else {
            panic!("expected direct image element, got {:?}", tree.elements);
        };
        assert_eq!(
            image.source,
            ImageSource::ImplicitAttachment {
                file: cow!("fog-green.svg"),
                page: None,
                alt: cow!("fog-green.svg"),
                size: ImageSize::Medium,
            },
        );

        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert_eq!(
            html,
            concat!(
                "<div class=\"image-container aligncenter\">",
                "<a href=\"/local--files/some-page/fog-green.svg\">",
                "<img src=\"/local--resized-images/some-page/fog-green.svg/medium.jpg\" class=\"hero\" alt=\"fog-green.svg\">",
                "</a></div>",
            ),
        );
    }

    #[test]
    fn wikidot_page_qualified_attachment_uses_owning_page_for_resize() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[image other-page/photo.jpeg]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        let [Element::Image(image)] = tree.elements.as_slice() else {
            panic!("expected direct image element, got {:?}", tree.elements);
        };
        assert_eq!(
            image.source,
            ImageSource::ImplicitAttachment {
                file: cow!("photo.jpeg"),
                page: Some(cow!("other-page")),
                alt: cow!("photo.jpeg"),
                size: ImageSize::Medium,
            },
        );

        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert_eq!(
            html,
            concat!(
                "<a href=\"/local--files/other-page/photo.jpeg\">",
                "<img src=\"/local--resized-images/other-page/photo.jpeg/medium.jpg\" alt=\"photo.jpeg\" class=\"image\">",
                "</a>",
            ),
        );

        let (html, errors) =
            render_image("[[image other-page/photo.png]]", Layout::Wikidot);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            r#"<img src="/local--files/other-page/photo.png" alt="photo.png" class="image">"#,
        );
    }

    #[test]
    fn wikidot_non_current_page_image_sources_remain_static_controls() {
        for (source, expected) in [
            (
                "[[image other-page/photo.png]]",
                r#"<img src="/local--files/other-page/photo.png" alt="photo.png" class="image">"#,
            ),
            (
                "[[image /photo.png]]",
                r#"<img src="/local--files/photo.png" alt="photo.png" class="image">"#,
            ),
            (
                "[[image /local--files/source-page/photo.png]]",
                r#"<img src="/local--files/local--files/source-page/photo.png" alt="photo.png" class="image">"#,
            ),
            (
                "[[image https://example.com/photo.png]]",
                r#"<img src="https://example.com/photo.png" alt="photo.png" class="image">"#,
            ),
        ] {
            let (html, errors) = render_image(source, Layout::Wikidot);
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(html, expected, "{source:?}");
            assert!(
                !html.contains("local--resized-images"),
                "{source:?}: {html}"
            );
            assert!(!html.contains("<a "), "{source:?}: {html}");
        }
    }

    #[test]
    fn wikidot_explicit_image_link_overrides_implicit_attachment_link() {
        let (html, errors) = render_image(
            r#"[[image photo.jpeg link="Target Page"]]"#,
            Layout::Wikidot,
        );

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                r#"<a href="/Target%20Page">"#,
                r#"<img src="/local--resized-images/some-page/photo.jpeg/medium.jpg" alt="photo.jpeg" class="image">"#,
                "</a>",
            ),
        );
        assert_eq!(html.matches("<a ").count(), 1);
        assert!(!html.contains("local--files/some-page/photo.jpeg"));

        let (html, errors) =
            render_image(r#"[[image photo.png link="Target Page"]]"#, Layout::Wikidot);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                r#"<a href="/Target%20Page">"#,
                r#"<img src="/local--files/some-page/photo.png" alt="photo.png" class="image">"#,
                "</a>",
            ),
        );
    }

    #[test]
    fn wikidot_implicit_attachment_obeys_disabled_local_path_boundary() {
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.allow_local_paths = false;
        let tokenization = crate::tokenize("[[image private.png]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            r#"<div class="wj-error-block">No images in this context</div>"#,
        );
        assert!(!html.contains("private.png"));
    }

    #[test]
    fn malformed_implicit_attachment_candidates_stay_literal_and_inert() {
        for source in ["[[image]]", "[[=image]]"] {
            let (html, errors) = render_image(source, Layout::Wikidot);
            assert!(!errors.is_empty(), "{source:?}");
            assert!(!html.contains("<img"), "{source:?}: {html}");
            assert!(!html.contains("<a "), "{source:?}: {html}");
            assert!(html.contains("[["), "{source:?}: {html}");
        }

        let source = r#"[[f>image "../private/image.png"]]"#;
        let (html, errors) = render_image(source, Layout::Wikidot);
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("local--resized-images"), "{html}");
        assert!(html.contains("&quot;../private/image.png&quot;"), "{html}");
    }

    #[test]
    fn repeated_implicit_attachment_candidates_stay_bounded_and_inert() {
        const CANDIDATE_COUNT: usize = 512;
        let source =
            "[[=image srcset=\"javascript:alert(1) 1x\"]]\n".repeat(CANDIDATE_COUNT);
        crate::reset_work();
        let (html, errors) = render_wikidot_preview(&source);

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html.matches("local--resized-images").count(),
            CANDIDATE_COUNT
        );
        assert_eq!(html.matches("local--files").count(), CANDIDATE_COUNT);
        assert_eq!(html.matches("<img").count(), CANDIDATE_COUNT);
        assert!(!html.contains(r#"href="javascript:"#));
        assert!(!html.contains(r#"src="javascript:"#));
        assert!(!html.contains(" onerror="));
    }

    #[test]
    fn wikidot_quoted_absolute_image_sources_keep_their_quotes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            (
                r#"[[image "https://example.com/a.png"]]"#,
                r#"<img src="&quot;https://example.com/a.png&quot;" alt="a.png&quot;" class="image">"#,
            ),
            (
                "[[image 'https://example.com/a.png']]",
                r#"<img src="&#39;https://example.com/a.png&#39;" alt="a.png&#39;" class="image">"#,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;

            assert!(errors.is_empty(), "{source}: {errors:#?}");
            assert_eq!(html, expected, "{source}");
        }
    }

    #[test]
    fn wikidot_structural_quoted_local_paths_remain_typed_attachment_data() {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("sandbox-for-codex");
        page_info.page = cow!("");
        page_info.category = None;
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = r#"[[image "/local--files/source-page/image.png"]]"#;
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            matches!(tree.elements.as_slice(), [Element::Image(_)]),
            "{tree:#?}"
        );
        assert!(html.contains("local--resized-images"), "{html}");
        assert!(
            html.contains("&quot;/local--files/source-page/image.png&quot;"),
            "{html}",
        );
    }

    #[test]
    fn image_block_resolves_canonical_wikidot_local_files_path_as_page_file() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "[[image /local--files/source-page/assets/charts/image.png]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let [Element::Image(image)] = tree.elements.as_slice() else {
            panic!("expected direct image element, got {:?}", tree.elements);
        };

        assert_eq!(
            image.source,
            ImageSource::Direct(FileSource::File2 {
                page: cow!("local--files/source-page/assets/charts"),
                file: cow!("image.png"),
            }),
        );
    }

    #[test]
    fn unaligned_image_suppresses_the_contiguous_paragraph_wrapper() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("BASIC [[image /local--files/source-page/filename.png]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "\n\nBASIC <img src=\"/local--files/local--files/source-page/filename.png\" alt=\"filename.png\" class=\"image\">",
        );
    }

    #[test]
    fn blank_line_after_unaligned_image_drops_wikidot_separator() {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("sandbox");
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("BASIC [[image filename.png]]\n\nLEFT");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "\n\nBASIC <img src=\"/local--files/some-page/filename.png\" alt=\"filename.png\" class=\"image\">",
                "<p>LEFT</p>",
            ),
        );
    }

    #[test]
    fn image_breaks_a_contiguous_div_paragraph_like_wikidot() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = concat!(
            "[[div class=\"name\"]]\n",
            "NFSI\n",
            "[[image /local--files/scp-9506/NFSI.png]]\n",
            "[[span style=\"font-size:2rem\"]]National Fog Safety Initiative[[/span]]\n",
            "[[/div]]\n",
        );
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.contains("<div class=\"name\">\n\nNFSI<br />"),
            "{html}"
        );
        assert!(
            html.contains("NFSI.png\" alt=\"NFSI.png\" class=\"image\"><br />\n<span"),
            "{html}",
        );
        assert!(!html.contains("<div class=\"name\"><p>"), "{html}");
    }

    #[test]
    fn blank_line_keeps_text_paragraph_separate_from_naked_image() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = concat!(
            "[[div class=\"picture\"]]\n",
            "[[span class=\"heading2\"]]BREAKING[[/span]]\n",
            "\n",
            "[[image /local--files/scp-9506/fog.jpg]]\n",
            "[[/div]]\n",
        );
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            "<div class=\"picture\"><p><span class=\"heading2\">BREAKING</span></p><img src=\"/local--files/local--files/scp-9506/fog.jpg\" alt=\"fog.jpg\" class=\"image\"></div>",
        );
    }

    #[test]
    fn wikidot_float_center_image_uses_plain_image_container() {
        let mut page_info = PageInfo::dummy();
        page_info.site = cow!("sandbox-for-codex");
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("FLOAT CENTER [[f=image landscape.jpg]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<p>FLOAT CENTER</p>",
                "<div class=\"image-container\">",
                "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
                "</div>",
            ),
        );
    }

    #[test]
    fn wikidot_flickr_and_first_special_source_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let tokenization = crate::tokenize(input);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{input}: {errors:#?}");
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        assert_eq!(
            render("[[image flickr:51150934201_abc123 size=\"medium\"]]"),
            "<span class=\"error-inline\">Cannot fetch Flickr photo (id: 51150934201). The photo either does not exist, or is private</span>",
        );
        assert_eq!(
            render("[[=image flickr:51150934201]]"),
            "<span class=\"error-inline\">Cannot fetch Flickr photo (id: 51150934201). The photo either does not exist, or is private</span>",
        );
        assert_eq!(
            render("[[image foo/flickr:123]]"),
            "<span class=\"error-inline\">Cannot fetch Flickr photo (id: ). The photo either does not exist, or is private</span>",
        );
        assert_eq!(
            render("[[image flickr:abc]]"),
            "<span class=\"error-inline\">Cannot fetch Flickr photo (id: ). The photo either does not exist, or is private</span>",
        );
        assert!(render("[[image FLICKR:123]]").contains("/local--resized-images/"));

        assert_eq!(render("[[=image :first]]"), "");
        assert_eq!(render("[[image :first-extra]]"), "");
        assert!(render("[[image :FIRST]]").contains("/local--resized-images/"));
        assert_eq!(render("before [[image :first]] after"), "before after");
        assert_eq!(
            render(
                "[[div class=\"case-r2-22\"]]\nbefore [[image :first]] after\n[[/div]]"
            ),
            "<div class=\"case-r2-22\">before after</div>",
        );
        assert_eq!(render("[[image :first]] after"), "after");
        assert_eq!(
            render(concat!(
                "[[image *https://example.com/a.png link=\"#sec\"]]\n",
                "[[image https://example.com/b.png link=\"#\"]]\n",
                "[[image https://example.com/c.png link=\"*https://example.com/go\"]]",
            ))
            .trim_start_matches('\n'),
            concat!(
                "<a href=\"#sec\" target=\"_blank\"><img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\"></a><br />\n",
                "<a href=\"javascript:;\"><img src=\"https://example.com/b.png\" alt=\"b.png\" class=\"image\"></a><br />\n",
                "<a href=\"https://example.com/go\" target=\"_blank\"><img src=\"https://example.com/c.png\" alt=\"c.png\" class=\"image\"></a>",
            ),
        );
    }

    #[test]
    fn wikidot_image_crossline_raw_flattening_and_rejection() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let tokenization = crate::tokenize(input);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        assert_eq!(
            render("[[image http://e/\n@@\n@@]]"),
            r#"<img src="http://e/" alt=" " class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/\n@@\n@@ width=\"100\"]]"),
            r#"<img src="http://e/" width="100" alt=" " class="image">"#,
        );
        assert_eq!(
            render("[[f<image http://e/\n@@\n@@]]"),
            r#"<div class="image-container floatleft"><img src="http://e/" alt=" " class="image"></div>"#,
        );
        assert_eq!(
            render("[[image http://e/@@\n@@]]"),
            r#"<img src="http://e/" alt=" " class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/a@@\n@@b]]"),
            r#"<img src="http://e/a%20b" alt="a b" class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/\n@@\n@@@]]"),
            r#"<img src="http://e/%20@" alt=" @" class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/\n@@@\n@@]]"),
            r#"<img src="http://e/" alt=" " class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/\n@@\n@@\n@@\n@@]]"),
            r#"<img src="http://e/" alt=" " class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/a.png\n@@\n@@]]"),
            r#"<img src="http://e/a.png" alt="a.png " class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/a.png alt=\"x@@\n@@y\"]]"),
            r#"<img src="http://e/a.png" alt="x y" class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/a.png title=\"x@@\n@@y\"]]"),
            r#"<img src="http://e/a.png" title="x y" alt="a.png" class="image">"#,
        );
        assert_eq!(
            render("[[image http://e/a.png link=\"http://e/x@@\n@@y\"]]"),
            r#"<a href="http://e/x%20y"><img src="http://e/a.png" alt="a.png" class="image"></a>"#,
        );
        assert_eq!(
            render("[[image http://e/\n@@x\n@@]]"),
            "<p>[[image <a href=\"http://e/\">http://e/</a><br />\n<span style=\"white-space: pre-wrap;\">x</span> ]]</p>",
        );
        assert_eq!(
            render("[[image http://e/ @@\n@@]]"),
            r#"<img src="http://e/" alt="e" class="image">"#,
        );
    }

    /// Live-pinned in N10 (`n10_06_unclosed_img_user`, `n10_07_unclosed_img_newline`):
    /// `https://sandbox-for-codex.wikidot.com/n10-en-triage-20261208-120156-5cf1a104`,
    /// rev 0 (`revision_id=1548880178`).
    #[test]
    fn wikidot_unclosed_image_does_not_swallow_following_user_block() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            "> **Source:** [[image https://example.com/a\n> **Author:** [[*user DrDapper]]",
            "> **Source:** [[image https://example.com/a\n> **Author:** [[user DrDapper]]",
            "> **Source:** [[image https://example.com/a width=\"100px\"\n> **Author:** [[*user DrDapper]]",
            "[[image https://example.com/a [[*user DrDapper]]",
            "[[image https://example.com/a [[*user DrDapper]] ]]",
            "[[image https://example.com/a alt=\"[[*user DrDapper]]\"]]",
            "[[image https://example.com/a[[*user DrDapper]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let html = crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;
            assert!(html.contains("[[image "), "{source:?} => {html}");
            assert!(html.contains("class=\"printuser"), "{source:?} => {html}");
            assert!(!html.contains("class=\"image\""), "{source:?} => {html}");
        }

        // Negative control (live-pinned N10 `n10_07_unclosed_img_newline`, rev 0 / 1548880178):
        // a plain newline before `]]` without a user block still forms an image.
        let tokenization = crate::tokenize("[[image https://example.com/a\n]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.contains("<img src=\"https://example.com/a\""),
            "{html}",
        );
    }

    #[test]
    fn wikidot_image_rejects_earlier_rule_constructs_in_head() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        assert_eq!(
            render(r#"[[image a.jpg alt="[[date 1234567890]]"]]"#),
            r#"<p>[[image a.jpg alt=&quot;<span class="odate time_1234567890">13 Feb 2009 23:31</span>&quot;]]</p>"#,
        );
        assert_eq!(
            render(r#"[[image a.jpg title="[[date 1234567890]]"]]"#),
            r#"<p>[[image a.jpg title=&quot;<span class="odate time_1234567890">13 Feb 2009 23:31</span>&quot;]]</p>"#,
        );
        assert_eq!(
            render(r#"[[image a.jpg alt="[[date 1234567890]]" title="ok"]]"#),
            r#"<p>[[image a.jpg alt=&quot;<span class="odate time_1234567890">13 Feb 2009 23:31</span>&quot; title=&quot;ok&quot;]]</p>"#,
        );
        assert_eq!(
            render(r#"[[image a.jpg alt="[[iframe https://example.com]]"]]"#),
            r#"<p>[[image a.jpg alt=&quot;<iframe src="https://example.com" align="" frameborder="" height="" scrolling="" width="" class="" style=""></iframe>&quot;]]</p>"#,
        );
        assert_eq!(
            render(r#"[[image a.jpg alt="[[span]]hi[[/span]]"]]"#),
            r#"<p>[[image a.jpg alt=&quot;<span>hi</span>&quot;]]</p>"#,
        );
        assert_eq!(
            render(r#"[[image a.jpg alt="[[size 120%]]hi[[/size]]"]]"#),
            r#"<p>[[image a.jpg alt=&quot;<span style="font-size:120%;">hi</span>&quot;]]</p>"#,
        );
        assert_eq!(
            render(r#"[[image a.jpg alt="[[[some-page]]]"]]"#),
            r#"<p>[[image a.jpg alt=&quot;<a href="/some-page">some-page</a>&quot;]]</p>"#,
        );
        assert_eq!(
            render(r#"[[image a.jpg alt="[[button edit]]"]]"#),
            r#"<p>[[image a.jpg alt=&quot;<a class="wiki-standalone-button" href="javascript:;" onclick="WIKIDOT.page.listeners.editClick(event)">edit</a>&quot;]]</p>"#,
        );
        assert_eq!(
            render("[[image [[date 1234567890]] ]]"),
            r#"<p>[[image <span class="odate time_1234567890">13 Feb 2009 23:31</span> ]]</p>"#,
        );

        // Later rules ([[file]]) and invalid earlier rules ([[date abc]]) still allow the image.
        for source in [
            r#"[[image a.jpg alt="[[file a.txt]]"]]"#,
            r#"[[image a.jpg alt="[[date abc]]"]]"#,
            r#"[[image a.jpg alt="[[iframe not-a-url]]"]]"#,
        ] {
            let html = render(source);
            assert!(html.contains("<img src="), "{source:?} => {html}");
            assert!(html.ends_with("&quot;]]"), "{source:?} => {html}");
        }
    }

    #[test]
    fn wikidot_image_with_extra_closers_after_earlier_brackets_parses() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        assert_eq!(
            render("[[[page|[[image https://a.com/img.png]]]]]"),
            "\n\n[[[page|<img src=\"https://a.com/img.png\" alt=\"img.png\" class=\"image\">]]]",
        );
        assert_eq!(
            render("[[span]]x[[/span]] [[image https://a.com/img.png]]]"),
            "\n\n<span>x</span> <img src=\"https://a.com/img.png\" alt=\"img.png\" class=\"image\">]",
        );
        assert_eq!(
            render("[[[page|[[f<image https://a.com/img.png]]]]]"),
            "<p>[[[page|</p><div class=\"image-container floatleft\"><img src=\"https://a.com/img.png\" alt=\"img.png\" class=\"image\"></div><p>]]]</p>",
        );
        assert_eq!(
            render("[[[page|[[=image https://a.com/img.png]]]]]"),
            "<p>[[[page|</p><div class=\"image-container aligncenter\"><img src=\"https://a.com/img.png\" alt=\"img.png\" class=\"image\"></div><p>]]]</p>",
        );
    }

    #[test]
    fn wikidot_image_live_parity_for_srcset_backslash_unicode_ws_quoted_and_multiline() {
        // #2734: srcset attribute quotes are escaped instead of breaking out of src/alt.
        let (html, errors) =
            render_wikidot_preview(r#"[[image srcset="https://example.test/a.png"]]"#);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            r#"<img src="srcset=&quot;https://example.test/a.png&quot;" alt="a.png&quot;" class="image">"#,
        );

        // #2721: backslashes normalize to forward slashes in src while default alt stays raw.
        let (html, errors) =
            render_wikidot_preview(r#"[[image https://example.com/a\b.png]]"#);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            r#"<img src="https://example.com/a/b.png" alt="a\b.png" class="image">"#,
        );

        // #2727: Unicode whitespace in image URL is percent-encoded instead of truncating src.
        for (ws, encoded, alt_expected) in [
            ('\u{0085}', "%C2%85", "alt\u{0085}x"),
            ('\u{00a0}', "%C2%A0", "alt\u{00a0}x"),
            ('\u{3000}', "%E3%80%80", "alt\u{3000}x"),
        ] {
            let input =
                format!("[[image https://example.com/a{ws}b.png alt=\"alt{ws}x\"]]");
            let (html, errors) = render_wikidot_preview(&input);
            assert!(errors.is_empty(), "{input:?}: {errors:#?}");
            assert_eq!(
                html,
                format!(
                    r#"<img src="https://example.com/a{encoded}b.png" alt="{alt_expected}" class="image">"#
                ),
                "{input:?}",
            );
        }

        // #2728: quoted URL with space keeps escaped leading quote and splits on ASCII space.
        let (html, errors) =
            render_wikidot_preview(r#"[[image "https://example.com/a b.png"]]"#);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            r#"<img src="&quot;https://example.com/a" alt="a" class="image">"#,
        );

        // #2728: multiline image strips newlines in src and collapses newlines to spaces in alt.
        let (html, errors) = render_wikidot_preview(
            "[[image https://example.com/a.png\nwidth=\"100px\"\nalt=\"multi\"]]",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            html,
            r#"<img src="https://example.com/a.pngwidth=&quot;100px&quot;alt=&quot;multi&quot;" alt="a.png width=&quot;100px&quot; alt=&quot;multi&quot;" class="image">"#,
        );
    }

    #[test]
    fn wikidot_image_link_collapses_horizontal_whitespace() {
        for (source, expected) in [
            (
                r#"[[image https://example.com/a.png link="  foo"]]"#,
                r#"<a href="/%20foo"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
            ),
            (
                r#"[[image https://example.com/a.png link="foo  bar"]]"#,
                r#"<a href="/foo%20bar"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
            ),
            (
                r#"[[image https://example.com/a.png link="https://example.com/a  b"]]"#,
                r#"<a href="https://example.com/a%20b"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
            ),
            (
                r##"[[image https://example.com/a.png link="#a  b"]]"##,
                r##"<a href="#a%20b"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"##,
            ),
            (
                "[[image https://example.com/a.png link=\"foo\tbar\"]]",
                r#"<a href="/foo%20bar"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
            ),
            (
                r#"[[image https://example.com/a.png link="foo bar"]]"#,
                r#"<a href="/foo%20bar"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
            ),
            (
                "[[image https://example.com/a.png link=\"foo\nbar\"]]",
                r#"<a href="/foobar"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
            ),
        ] {
            let (html, errors) = render_wikidot_preview(source);
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_image_link_rejects_leading_newline_vt_and_ff() {
        let render = |input: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };

        assert_eq!(
            render("[[image a.jpg link=\"\rx\"]]"),
            "<p>[[image a.jpg link=&quot;<br />\nx&quot;]]</p>",
        );
        assert_eq!(
            render("[[image a.jpg link=\"\nx\"]]"),
            "<p>[[image a.jpg link=&quot;<br />\nx&quot;]]</p>",
        );
        assert_eq!(
            render("[[image a.jpg link=\"\u{000b}x\"]]"),
            "<a href=\"/x\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></a>",
        );
        assert_eq!(
            render("[[image a.jpg link=\"\u{000c}x\"]]"),
            "<a href=\"/x\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></a>",
        );
        assert_eq!(
            render("[[image p.png link=\"\u{000c}/dest\"]]"),
            "<a href=\"//dest\"><img src=\"/local--files/some-page/p.png\" alt=\"p.png\" class=\"image\"></a>",
        );
        assert_eq!(
            render("[[image p.png link=\"\u{000b}/dest\"]]"),
            "<a href=\"//dest\"><img src=\"/local--files/some-page/p.png\" alt=\"p.png\" class=\"image\"></a>",
        );
        assert_eq!(
            render("[[image p.png link=\"\u{000b}\u{000c}/dest\"]]"),
            "<a href=\"//dest\"><img src=\"/local--files/some-page/p.png\" alt=\"p.png\" class=\"image\"></a>",
        );
        assert_eq!(
            render("[[image p.png link=\"a\u{000c}b\"]]"),
            "<a href=\"/ab\"><img src=\"/local--files/some-page/p.png\" alt=\"p.png\" class=\"image\"></a>",
        );
        assert_eq!(
            render("[[image a.jpg link=\" x\"]]"),
            "<a href=\"/%20x\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></a>",
        );
    }
}
