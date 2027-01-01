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
use crate::parsing::rule::impls::block::parser::{
    wikidot_stripslashes, wikidot_trim_argument_fragment,
};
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
        let head_end = parser.current().span_start();
        let head_text = &parser.full_text().inner()[opener_start..head_end];
        if image_head_is_cut_by_lines(parser.full_text().inner(), opener_start, head_end)
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        if head_text.contains("\n>")
            && quote_owned_line(parser.full_text().inner(), opener_start)
        {
            arguments.map_values(|value| {
                value.contains("\n>").then(|| strip_quote_marks(value))
            });
        }
        match scan_wikidot_crossline_raws(head_text) {
            CrosslineRawScan::NonEmptyRaw | CrosslineRawScan::Flattened(_) => {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            CrosslineRawScan::Unchanged => {
                if wikidot_head_contains_complete_raw(head_text)
                    || parser.raw_escapes().iter().any(|escape| {
                        escape.start >= opener_start && escape.end <= head_end
                    })
                {
                    return Err(parser.make_err(ParseErrorKind::RuleFailed));
                }
            }
        }
        let scan = scan_wikidot_crossline_raws(&source);
        if !apply_crossline_raw_scan(&mut source, scan) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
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
                let (value, target) = split_wikidot_image_link_target(value);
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
    let source = match if parser.settings().layout.legacy() {
        if is_url(&source) && !source_prefix_is_url {
            local_image_source(source, explicit_attachment_size)
        } else {
            parse_wikidot_image_source(source, explicit_attachment_size)
        }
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

fn apply_crossline_raw_scan(source: &mut Cow<'_, str>, scan: CrosslineRawScan) -> bool {
    match scan {
        CrosslineRawScan::Unchanged => true,
        CrosslineRawScan::Flattened(flattened) => {
            *source = Cow::Owned(flattened);
            true
        }
        CrosslineRawScan::NonEmptyRaw => false,
    }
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

fn wikidot_head_contains_complete_raw(text: &str) -> bool {
    !crate::wikidot_raw_escape::raw_escapes(text).is_empty() || text.contains("@@@@")
}

fn raw_image_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<(Cow<'t, str>, Arguments<'t>)> {
    let text = parser.full_text().inner();
    let start = parser.current().span_start();
    let close = text[start..].find("]]")? + start;
    let raw_head = &text[start..close];
    if !raw_head.contains('\n') {
        return None;
    }
    if raw_head.trim().is_empty() {
        return None;
    }
    while parser.current().span_start() < close {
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
        if (current.token == Token::LeftBlock
            && parser
                .wikidot_block_pair_at_head_byte(current.span_start())
                .is_some())
            || (current.token == Token::LeftBlockEnd
                && parser
                    .wikidot_block_pair_at_closer_byte(current.span_start())
                    .is_some())
        {
            return None;
        }
        parser.step().ok()?;
    }
    if parser.current().token != Token::RightBlock
        || parser.current().span_start() != close
    {
        return None;
    }
    parser.step().ok()?;

    let lead = match quote_owned_line(text, start) {
        true => Cow::Owned(strip_quote_marks(raw_head.trim_start())),
        false => Cow::Borrowed(raw_head.trim_start()),
    };
    let (source, attribute_text) = match lead {
        Cow::Borrowed(lead) => {
            let (source, attributes) = split_image_head(lead);
            (Cow::Borrowed(source), Cow::Borrowed(attributes))
        }
        Cow::Owned(lead) => {
            let (source, attributes) = split_image_head(&lead);
            (
                Cow::Owned(source.to_owned()),
                Cow::Owned(attributes.to_owned()),
            )
        }
    };
    let mut arguments = Arguments::new();
    parse_raw_image_attributes(&attribute_text, &mut arguments);
    Some((source, arguments))
}

fn split_image_head(head: &str) -> (&str, &str) {
    head.split_once([' ', '\t']).unwrap_or((head, ""))
}

fn parse_raw_image_attributes(text: &str, arguments: &mut Arguments<'_>) {
    let mut sections = wikidot_trim_argument_fragment(text).split("=\"");
    let mut key = wikidot_trim_argument_fragment(sections.next().unwrap_or_default());
    for section in sections {
        let (value, next_key) = section.rsplit_once('"').unwrap_or(("", section));
        if !key.is_empty() {
            arguments.insert_cow(
                Cow::Owned(key.to_owned()),
                Cow::Owned(wikidot_stripslashes(Cow::Borrowed(value)).into_owned()),
            );
            if value.is_empty() {
                arguments.mark_explicit_empty(Cow::Owned(key.to_owned()));
            }
        }
        key = wikidot_trim_argument_fragment(next_key);
    }
}

fn quote_owned_line(text: &str, byte: usize) -> bool {
    quote_row_body(&text[owned_line_start(text, byte)..byte]).is_some()
}

fn quote_row_body(line: &str) -> Option<&str> {
    let body = line.trim_start_matches('>');
    (body.len() < line.len())
        .then(|| body.strip_prefix(' '))
        .flatten()
}

fn strip_quote_marks(head: &str) -> String {
    head.split('\n')
        .enumerate()
        .map(|(index, line)| match index {
            0 => line,
            _ => quote_row_body(line).unwrap_or(line),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn owned_line_start(text: &str, byte: usize) -> usize {
    let mut start = text[..byte].rfind('\n').map_or(0, |index| index + 1);
    while start > 0 && text[..start - 1].ends_with(" _") {
        start = text[..start - 1].rfind('\n').map_or(0, |index| index + 1);
    }
    start
}

fn line_marker_owns(line: &str, markers: &[&str]) -> bool {
    markers.iter().any(|marker| line.starts_with(marker))
}

fn heading_owns(line: &str) -> bool {
    let body = line.trim_start_matches('+');
    (1..=6).contains(&(line.len() - body.len()))
        && body
            .strip_prefix('*')
            .unwrap_or(body)
            .starts_with([' ', '\t'])
}

fn list_owns(text: &str, line_start: usize) -> bool {
    let mut start = line_start;
    loop {
        let line = &text[start..];
        let body = line.trim_start_matches(' ');
        if !line_marker_owns(body, &["* ", "# "]) {
            return false;
        }
        if body.len() == line.len() {
            return true;
        }
        if start == 0 {
            return false;
        }
        start = text[..start - 1].rfind('\n').map_or(0, |index| index + 1);
    }
}

fn line_starts_structure(line: &str) -> bool {
    line_marker_owns(line, &["* ", "# ", ": ", "||"])
        || heading_owns(line)
        || line.len() >= 4
            && (line.bytes().all(|byte| byte == b'-')
                || line
                    .trim_end_matches(['<', '>', '='])
                    .bytes()
                    .all(|byte| byte == b'~'))
}

fn image_head_is_cut_by_lines(text: &str, opener: usize, head_end: usize) -> bool {
    let head = &text[opener..head_end];
    let line_start = owned_line_start(text, opener);
    let line = &text[line_start..opener];
    let quoted = quote_row_body(line);
    let owned = quoted.unwrap_or(line);
    if owned.starts_with("||") && head.contains("||") {
        return true;
    }
    if !head.contains('\n') {
        return false;
    }
    if line_marker_owns(owned, &["* ", "# ", ": ", "||"])
        || heading_owns(owned)
        || quoted.is_none() && list_owns(text, line_start)
        || head.contains(" _\n")
    {
        return true;
    }
    let tail_end = text[head_end..]
        .find('\n')
        .map_or(text.len(), |index| head_end + index);
    text[opener..tail_end].split('\n').skip(1).any(|line| {
        match (quoted, quote_row_body(line)) {
            (Some(_), Some(body)) => line_starts_structure(body),
            (None, None) => line_starts_structure(line),
            _ => true,
        }
    })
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
        return Some(ImageSource::FirstAttachment {
            size: explicit_attachment_size,
        });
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
        return local_image_source(source, explicit_attachment_size);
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

fn local_image_source<'t>(
    source: Cow<'t, str>,
    explicit_attachment_size: Option<ImageSize>,
) -> Option<ImageSource<'t>> {
    let parsed = match source.rsplit_once('/') {
        Some((page, file)) => FileSource::File2 {
            page: Cow::Owned(page.to_owned()),
            file: Cow::Owned(file.to_owned()),
        },
        None => FileSource::File1 {
            file: source.clone(),
        },
    };
    Some(classify_wikidot_image_source(
        parsed,
        source,
        explicit_attachment_size,
    ))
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
                .or_else(|| ImageSize::wikidot_attachment_default(&file));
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
                .or_else(|| ImageSize::wikidot_attachment_default(&file));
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
) -> (Cow<'t, str>, Option<AnchorTarget>) {
    let starred = value.starts_with('*');
    let start = usize::from(starred);
    let target = starred.then_some(AnchorTarget::NewTab);
    if start == 0 {
        return (value, target);
    }
    let value = match value {
        Cow::Borrowed(text) => Cow::Borrowed(&text[start..]),
        Cow::Owned(text) => Cow::Owned(text[start..].to_owned()),
    };
    (value, target)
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
    let target = match collapse_wikidot_image_link_horizontal_spaces(target) {
        Cow::Borrowed(target) => Cow::Borrowed(target.trim_end_matches(' ')),
        Cow::Owned(target) => Cow::Owned(target.trim_end_matches(' ').to_owned()),
    };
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
    let mailto = crate::url::is_mailto_url(&target);
    let target = if anchor {
        target.as_ref()
    } else {
        target.trim_start_matches('/')
    };
    let mut encoded = String::with_capacity(target.len() + usize::from(!anchor));
    if !anchor && !mailto {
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
mod targeted_image_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{
        DelayedInput, GeneratedInput, GeneratedKind, InputSegment, SlotId, TextOrigin,
        parse_delayed_list,
    };
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::FileSource;

    fn slot(range: std::ops::Range<usize>) -> GeneratedInput {
        GeneratedInput {
            source_range: range,
            id: SlotId::new(1),
            kind: GeneratedKind::PageLink,
            occurrence: 0,
        }
    }

    #[test]
    fn raw_image_attributes_need_double_quoted_values() {
        let mut arguments = Arguments::new();
        parse_raw_image_attributes(
            " alt=\"quoted\" empty=\"\" bare  link=value key='single' open=\"end",
            &mut arguments,
        );
        assert_eq!(arguments.get("alt").as_deref(), Some("quoted"));
        assert_eq!(arguments.get("empty").as_deref(), Some(""));
        assert_eq!(arguments.get("link").as_deref(), None);
        assert_eq!(
            arguments
                .get("bare  link=value key='single' open")
                .as_deref(),
            Some("")
        );

        for text in ["   ", " =value =", "=\"value\""] {
            let mut arguments = Arguments::new();
            parse_raw_image_attributes(text, &mut arguments);
            assert!(arguments.is_empty(), "{text}");
        }
    }

    #[test]
    fn image_head_lines_are_cut_by_structure() {
        let cut = |source: &str| {
            let opener = source.find("[[image").expect("opener");
            let end = source.find("]]").expect("closer") + 2;
            image_head_is_cut_by_lines(source, opener, end)
        };
        for source in [
            "|| [[image a || b ]] ||",
            "* x\n  * [[image a\n]]",
            "* a _\n[[image b\n]]",
            "++ [[image a\n]]",
            "[[image a _\nb]]",
            "[[image a\n: b\n]]",
            "[[image a\n----\n]]",
            "[[image a\n~~~~<\n]]",
            "> [[image a\n]]",
            "> [[image a\n> * b\n]]",
            "[[image a\n> b]]",
        ] {
            assert!(cut(source), "{source}");
        }
        for source in [
            "[[image a || b]]",
            "* [[image a]]",
            "  * [[image a\n]]",
            "\n  * [[image a\n]]",
            "[[image a\nb\n]] c",
            "> [[image a\n> b]]",
            "+++++++ [[image a\n]]",
        ] {
            assert!(!cut(source), "{source}");
        }
    }

    #[test]
    fn wikidot_image_source_handles_owned_flickr_and_entity_paths() {
        let owned_flickr =
            parse_wikidot_image_source(Cow::Owned("flickr:12345rest".to_owned()), None);
        assert!(matches!(
            owned_flickr,
            Some(ImageSource::Flickr { photo_id }) if photo_id == "12345"
        ));

        let borrowed_entity =
            parse_wikidot_image_source(Cow::Borrowed("img&#1.png"), None);
        assert!(matches!(
            borrowed_entity,
            Some(ImageSource::Direct(FileSource::File1 { file }))
                if file == "img&#1.png"
        ));
        let owned_entity =
            parse_wikidot_image_source(Cow::Owned("page/img&#1.png".to_owned()), None);
        assert!(matches!(
            owned_entity,
            Some(ImageSource::Direct(FileSource::File2 { page, file }))
                if page == "page" && file == "img&#1.png"
        ));
        let owned_entity_plain =
            parse_wikidot_image_source(Cow::Owned("img&#2.png".to_owned()), None);
        assert!(matches!(
            owned_entity_plain,
            Some(ImageSource::Direct(FileSource::File1 { file }))
                if file == "img&#2.png"
        ));
    }

    #[test]
    fn classify_wikidot_image_source_uses_owned_alt_path_segment() {
        let classified = classify_wikidot_image_source(
            FileSource::File2 {
                page: Cow::Borrowed("page"),
                file: Cow::Borrowed(""),
            },
            Cow::Owned("dir/name.png".to_owned()),
            Some(ImageSize::Small),
        );
        assert!(matches!(
            classified,
            ImageSource::ImplicitAttachment { alt, size, .. }
                if alt == "name.png" && size == ImageSize::Small
        ));
    }

    #[test]
    fn delayed_image_attribute_rejects_bad_prefix_and_quote() {
        let bad_prefix = "alt=plain";
        assert_eq!(delayed_image_attribute(bad_prefix, &slot(7..7)), None);
        let missing_quote = "alt=";
        assert_eq!(delayed_image_attribute(missing_quote, &slot(4..4)), None);
        let valid = "alt=\"value\"";
        assert_eq!(
            delayed_image_attribute(valid, &slot(5..10)),
            Some(("alt", ""))
        );
    }

    #[test]
    fn image_parse_rejects_malformed_link_and_raw_sources() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[image foo link=\"http://\"]]",
            "[[image foo@@\n@@bar]]",
            "[[image foo alt=\"@@\n@@x\"]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!errors.is_empty(), "{source}");
        }
        let tokenization = crate::tokenize("[[image foo alt=\"@@\n@@\"]]");
        let (_tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
    }

    #[test]
    fn delayed_image_head_rejects_invalid_generated_attributes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
        for (source, marker) in [
            ("[[image foo alt=%%g%%]]", "%%g%%"),
            ("[[image foo class=\"%%g%%\"]]", "%%g%%"),
        ] {
            let start = source.find(marker).expect("marker present");
            let end = start + marker.len();
            let input = DelayedInput::new(
                source,
                vec![
                    InputSegment::text(0..start, TextOrigin::Authored),
                    InputSegment::generated(GeneratedInput {
                        source_range: start..end,
                        id: SlotId::new(1),
                        kind: GeneratedKind::PageLink,
                        occurrence: 0,
                    }),
                    InputSegment::text(end..source.len(), TextOrigin::Authored),
                ],
            )
            .expect("valid delayed input");
            let parsed = parse_delayed_list(&input, &page_info, &settings);
            assert!(parsed.is_ok(), "{source}");
        }

        let source = "[[image foo alt=\"%%a%%%%b%%\"]]";
        let first = source.find("%%a%%").expect("first marker");
        let second = source.find("%%b%%").expect("second marker");
        let input = DelayedInput::new(
            source,
            vec![
                InputSegment::text(0..first, TextOrigin::Authored),
                InputSegment::generated(GeneratedInput {
                    source_range: first..first + 5,
                    id: SlotId::new(1),
                    kind: GeneratedKind::PageLink,
                    occurrence: 0,
                }),
                InputSegment::generated(GeneratedInput {
                    source_range: second..second + 5,
                    id: SlotId::new(2),
                    kind: GeneratedKind::PageLink,
                    occurrence: 0,
                }),
                InputSegment::text(second + 5..source.len(), TextOrigin::Authored),
            ],
        )
        .expect("valid delayed input");
        let parsed = parse_delayed_list(&input, &page_info, &settings);
        assert!(parsed.is_ok());
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{
        DelayedInput, GeneratedInput, GeneratedKind, InputSegment, SlotId, TextOrigin,
        parse_delayed_list,
    };
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tag_links_source(source: &str, markers: &[&str]) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
        let mut segments = Vec::new();
        let mut cursor = 0usize;
        for (index, marker) in markers.iter().enumerate() {
            let start = source.find(marker).unwrap();
            let end = start + marker.len();
            if cursor < start {
                segments.push(InputSegment::text(cursor..start, TextOrigin::Authored));
            }
            segments.push(InputSegment::generated(GeneratedInput {
                source_range: start..end,
                id: SlotId::new(index as u32 + 1),
                kind: GeneratedKind::TagLinks,
                occurrence: 0,
            }));
            cursor = end;
        }
        if cursor < source.len() {
            segments.push(InputSegment::text(
                cursor..source.len(),
                TextOrigin::Authored,
            ));
        }
        let input = DelayedInput::new(source, segments).expect("valid delayed input");
        let parsed = parse_delayed_list(&input, &page_info, &settings);
        assert!(parsed.is_ok(), "{source}");
    }

    #[test]
    fn image_generated_tag_links_attribute_rejections() {
        tag_links_source("[[image foo alt=%%g%%]]", &["%%g%%"]);
        tag_links_source("[[image foo class=\"%%g%%\"]]", &["%%g%%"]);
        tag_links_source("[[image foo alt=\"%%a%%%%b%%\"]]", &["%%a%%", "%%b%%"]);
        tag_links_source("%%g%%", &["%%g%%"]);
    }

    #[test]
    fn image_crossline_raw_scan_after_comment_elision() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[image foo@[!--c--]@\n@@bar]]",
            "[[image foo@[!--c--]@x\n@@bar]]",
            "[[image foo@\x01@x\n@@bar]]",
            "[[image foo alt=\"@[!--c--]@\n@@\"]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (_tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
        }
    }

    #[test]
    fn raw_image_head_rejects_enclosing_inline_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "foo\n[[/span]]\n]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.enter_wikidot_span_body(false);
        assert!(raw_image_head(&mut parser).is_none());
    }

    #[test]
    fn apply_crossline_raw_scan_covers_all_variants() {
        let mut source = Cow::Borrowed("orig");
        assert!(apply_crossline_raw_scan(
            &mut source,
            CrosslineRawScan::Unchanged
        ));
        assert_eq!(source, "orig");
        assert!(apply_crossline_raw_scan(
            &mut source,
            CrosslineRawScan::Flattened("flat".to_owned()),
        ));
        assert_eq!(source, "flat");
        assert!(!apply_crossline_raw_scan(
            &mut source,
            CrosslineRawScan::NonEmptyRaw
        ));
    }
}
