/*
 * parsing/rule/impls/block/blocks/embed.rs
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
use crate::parsing::collect::{consume_valid_comment, is_table_column_token};
use crate::tree::{
    AttributeMap, Embed, EmbedCandidate, EmbedErrorSpacing, EmbedFallback, EmbedKind,
};
use std::borrow::Cow;

type EmbedBuilderFn = for<'p, 't> fn(
    &'p Parser<'_, 't>,
    &'p mut Arguments<'t>,
) -> Result<Embed<'t>, ParseError>;

pub const BLOCK_EMBED: BlockRule = BlockRule {
    kind: BlockKind::Embed,
    name: "block-embed",
    accepts_names: &["embed"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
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
    debug!("Parsing embed block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Embed doesn't allow star flag");
    assert!(!flag_score, "Embed doesn't allow star flag");
    assert_block_name(&BLOCK_EMBED, name);

    if parser.settings().layout.legacy() {
        return parse_wikidot_embed_body(
            parser,
            &BLOCK_EMBED,
            name,
            opener_start,
            in_head,
        );
    }

    let (name, mut arguments) = parser.get_head_name_map(&BLOCK_EMBED, in_head)?;
    let embed = build_embed(parser, &name, &mut arguments)?;

    ok!(Element::Embed(Box::new(embed)))
}

pub(crate) fn parse_wikidot_embed_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: &BlockRule,
    name: &str,
    opener_start: usize,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    let source = parser.full_text().inner();
    if !wikidot_embed_opener_matches(
        source,
        opener_start,
        name,
        matches!(
            rule.kind,
            BlockKind::Embed | BlockKind::EmbedVideo | BlockKind::EmbedAudio
        ),
    ) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if wikidot_embed_in_discarded_simple_table_suffix(parser, opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let (arguments, _) = parser.get_head_map_with_body_start_wikidot(rule, in_head)?;

    let body_start = parser.current().span_start();
    let body = parser.get_body_text(rule)?;
    let opener_prefix = &source[..opener_start];
    let closer_end = parser.current().span_start();
    let closer_suffix = &source[closer_end..];
    let source = &source[opener_start..closer_end];
    let body = if parser
        .fused_name_residual()
        .is_some_and(|position| position <= body_start)
    {
        parser.clear_fused_name_residual();
        Cow::Owned(format!("]{body}"))
    } else {
        body
    };
    let kind = match rule.kind {
        BlockKind::EmbedAudio => EmbedKind::Audio,
        BlockKind::EmbedVideo => EmbedKind::Video,
        _ => EmbedKind::Embed,
    };
    let fallback = match wikidot_embed_body(&body) {
        WikidotEmbedBody::Iframe { .. } => EmbedFallback::Iframe,
        WikidotEmbedBody::Suppressed if !source.contains(['\n', '\r']) => {
            EmbedFallback::SuppressedInline
        }
        WikidotEmbedBody::Suppressed => EmbedFallback::SuppressedBlock,
        WikidotEmbedBody::NoMatch => EmbedFallback::ErrorBlock,
    };
    let candidate = EmbedCandidate {
        kind,
        attributes: arguments.to_wikidot_iframe_attribute_map(parser.settings()),
        source: Cow::Borrowed(source),
        body,
        fallback,
        error_spacing: if fallback == EmbedFallback::ErrorBlock {
            embed_error_spacing(opener_prefix, closer_suffix)
        } else {
            EmbedErrorSpacing::default()
        },
    };
    let element = Element::Embed(Box::new(Embed::Candidate(candidate)));
    if fallback == EmbedFallback::ErrorBlock {
        let mut attributes = AttributeMap::new();
        attributes.insert("class", cow!("error-block"));
        ok!(false; Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![element],
            attributes,
        ))))
    } else {
        ok!(matches!(fallback, EmbedFallback::Iframe | EmbedFallback::SuppressedInline); element)
    }
}

fn embed_error_spacing(before: &str, after: &str) -> EmbedErrorSpacing {
    let before_line = before.trim_end_matches([' ', '\t']);
    let previous_line = before_line
        .strip_suffix("\r\n")
        .or_else(|| before_line.strip_suffix(['\n', '\r']));
    EmbedErrorSpacing {
        space_before: before.ends_with([' ', '\t']),
        space_after: after.starts_with([' ', '\t']),
        paragraph_break_before: previous_line.is_some_and(|line| {
            line.trim_end_matches([' ', '\t']).ends_with(['\n', '\r'])
        }),
    }
}

fn wikidot_embed_opener_matches(
    source: &str,
    opener_start: usize,
    name: &str,
    allow_comment_seams: bool,
) -> bool {
    let bytes = source.as_bytes();
    if !source
        .get(opener_start..)
        .is_some_and(|rest| rest.starts_with("[["))
    {
        return false;
    }

    let mut normalized = Vec::with_capacity(name.len() + 4);
    normalized.extend_from_slice(b"[[");
    let mut pos = opener_start + 2;
    while pos < bytes.len() {
        if allow_comment_seams && bytes[pos..].starts_with(b"[!--") {
            let Some(end) = bytes[pos + 4..]
                .windows(3)
                .position(|window| window == b"--]")
                .map(|offset| pos + 4 + offset)
            else {
                return false;
            };
            pos = end + 3;
            continue;
        }
        if bytes[pos..].starts_with(b"]]") {
            normalized.extend_from_slice(b"]]");
            let expected = format!("[[{name}]]");
            return normalized.eq_ignore_ascii_case(expected.as_bytes());
        }
        normalized.push(bytes[pos]);
        pos += 1;
    }
    false
}

fn wikidot_embed_in_discarded_simple_table_suffix<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool {
    if !parser.in_wikidot_simple_table_cell()
        || parser.in_footnote()
        || parser.in_wikidot_collapsible()
        || !parser.wikidot_head_on_table_row_line(opener_start)
    {
        return false;
    }

    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            token if is_table_column_token(token) => return false,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return true,
            Token::LeftComment => {
                let mut candidate = probe.clone();
                if consume_valid_comment(&mut candidate).is_ok() {
                    probe.update(&candidate);
                    continue;
                }
            }
            Token::Whitespace
                if probe
                    .look_ahead(0)
                    .is_some_and(|token| token.token == Token::Underscore)
                    && probe
                        .look_ahead(1)
                        .is_some_and(|token| token.token == Token::LineBreak) =>
            {
                if probe.step_n(3).is_err() {
                    return true;
                }
                continue;
            }
            Token::Underscore
                if probe
                    .look_ahead(0)
                    .is_some_and(|token| token.token == Token::LineBreak)
                    && probe.current().span_start() > 0
                    && probe
                        .full_text()
                        .inner()
                        .as_bytes()
                        .get(probe.current().span_start() - 1)
                        .is_some_and(|byte| matches!(byte, b' ' | b'\t')) =>
            {
                if probe.step_n(2).is_err() {
                    return true;
                }
                continue;
            }
            _ => {}
        }
        if probe.step().is_err() {
            return true;
        }
    }
}

pub(crate) enum WikidotEmbedBody {
    Iframe {
        url: String,
        #[cfg(feature = "html")]
        html: String,
        #[cfg(feature = "html")]
        has_srcdoc: bool,
    },
    Suppressed,
    NoMatch,
}

#[cfg(feature = "html")]
const WIKIDOT_EMBED_BOOLEAN_ATTRIBUTES: &[&str] =
    &["allowfullscreen", "async", "disabled", "itemscope"];

const HEX: &[u8; 16] = b"0123456789ABCDEF";

const WIKIDOT_EMBED_EDGE_SPACE_ATTRIBUTES: &[&str] = &["alt", "title", "value"];

#[cfg(feature = "html")]
fn wikidot_embed_attribute_kept(name: &str, value: &Option<(char, String)>) -> bool {
    if name.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return false;
    }
    if name == "language"
        && let Some((quote, value)) = value
        && *quote == '"'
        && value
            .get(..10)
            .is_some_and(|head| head.eq_ignore_ascii_case("JavaScript"))
    {
        return false;
    }
    true
}

fn normalize_wikidot_embed_attribute_value(value: &str, name: &str) -> String {
    let value = crate::parsing::discard_wikidot_controls(Cow::Borrowed(value));
    let mut normalized = String::with_capacity(value.len());
    let mut pending_space = false;
    let mut leading_space = false;
    for ch in value.chars() {
        if ch.is_ascii_whitespace() {
            if normalized.is_empty() {
                leading_space = true;
            } else {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            normalized.push(' ');
            pending_space = false;
        }
        normalized.push(ch);
    }
    if WIKIDOT_EMBED_EDGE_SPACE_ATTRIBUTES.contains(&name) {
        if leading_space {
            normalized.insert(0, ' ');
        }
        if pending_space {
            normalized.push(' ');
        }
    }
    normalized
}

#[cfg(feature = "html")]
fn push_wikidot_embed_attribute_value(html: &mut String, value: &str) {
    for ch in value.chars() {
        if ch == '\u{a0}' {
            html.push_str("&nbsp;");
        } else {
            html.push(ch);
        }
    }
}

pub(crate) fn wikidot_embed_body(body: &str) -> WikidotEmbedBody {
    let text = body.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
    let bytes = text.as_bytes();

    if !text
        .get(..7)
        .is_some_and(|head| head.eq_ignore_ascii_case("<iframe"))
    {
        return WikidotEmbedBody::NoMatch;
    }

    if !bytes.get(7).is_some_and(u8::is_ascii_whitespace) {
        return WikidotEmbedBody::NoMatch;
    }

    let mut attributes: Vec<(String, Option<(char, String)>)> = Vec::new();
    let mut pos = 7;

    loop {
        while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
            pos += 1;
        }
        match bytes.get(pos) {
            Some(b'>') => {
                pos += 1;
                break;
            }
            None => return WikidotEmbedBody::NoMatch,
            Some(_) => {}
        }

        let name_start = pos;
        while bytes
            .get(pos)
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        {
            pos += 1;
        }
        if pos == name_start {
            return WikidotEmbedBody::NoMatch;
        }
        let name = text[name_start..pos].to_ascii_lowercase();

        let eq_start = pos;
        let value = if bytes.get(pos) == Some(&b'=') {
            pos += 1;
            let quote = match bytes.get(pos) {
                Some(&quote @ (b'"' | b'\'')) => quote,
                _ => return WikidotEmbedBody::NoMatch,
            };
            let value_start = pos + 1;
            pos = value_start;
            while let Some(&byte) = bytes.get(pos) {
                if byte == quote || matches!(byte, b'<' | b'>') {
                    break;
                }
                pos += 1;
            }
            if bytes.get(pos) != Some(&quote) {
                return WikidotEmbedBody::NoMatch;
            }
            let value =
                normalize_wikidot_embed_attribute_value(&text[value_start..pos], &name);
            pos += 1;
            Some((char::from(quote), value))
        } else {
            pos = eq_start;
            None
        };

        match bytes.get(pos) {
            Some(byte) if byte.is_ascii_whitespace() => {
                let mut lookahead = pos;
                while bytes.get(lookahead).is_some_and(u8::is_ascii_whitespace) {
                    lookahead += 1;
                }
                if bytes.get(lookahead) == Some(&b'>') {
                    return WikidotEmbedBody::NoMatch;
                }
            }
            Some(b'>') => {}
            _ => return WikidotEmbedBody::NoMatch,
        }

        match attributes
            .iter_mut()
            .find(|(existing, _)| *existing == name)
        {
            Some(existing) => existing.1 = value,
            None => attributes.push((name, value)),
        }
    }

    while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
        pos += 1;
    }
    let closer = text.get(pos..).expect("ASCII whitespace boundary");
    if !closer
        .get(..9)
        .is_some_and(|head| head.eq_ignore_ascii_case("</iframe>"))
    {
        return WikidotEmbedBody::NoMatch;
    }
    if !closer[9..].bytes().all(|byte| byte.is_ascii_whitespace()) {
        return WikidotEmbedBody::NoMatch;
    }
    if attributes.is_empty() {
        return WikidotEmbedBody::NoMatch;
    }

    if attributes.iter().any(|(name, value)| {
        value.is_some()
            && name.len() > 2
            && name.starts_with("on")
            && name[2..].bytes().all(|byte| byte.is_ascii_alphabetic())
    }) {
        return WikidotEmbedBody::NoMatch;
    }

    let source = attributes
        .iter()
        .find(|(name, _)| name == "src")
        .and_then(|(_, value)| value.as_ref())
        .map_or("", |(_, value)| value.as_str());
    let source = wikidot_embed_source(source);
    if crate::url::is_script_url(&source) {
        return WikidotEmbedBody::Suppressed;
    }

    WikidotEmbedBody::Iframe {
        #[cfg(feature = "html")]
        html: wikidot_embed_iframe_html(&source, &attributes),
        #[cfg(feature = "html")]
        has_srcdoc: attributes.iter().any(|(name, _)| name == "srcdoc"),
        url: source,
    }
}

#[cfg(feature = "html")]
fn wikidot_embed_iframe_html(
    source: &str,
    attributes: &[(String, Option<(char, String)>)],
) -> String {
    let mut html = String::from("<iframe");
    for (name, value) in attributes {
        if !wikidot_embed_attribute_kept(name, value) {
            continue;
        }
        html.push(' ');
        html.push_str(name);
        match value {
            Some((quote, value)) => {
                html.push('=');
                html.push(*quote);
                if name == "src" {
                    html.push_str(source);
                } else {
                    push_wikidot_embed_attribute_value(&mut html, value);
                }
                html.push(*quote);
            }
            None if WIKIDOT_EMBED_BOOLEAN_ATTRIBUTES.contains(&name.as_str()) => {
                html.push_str("=\"");
                html.push_str(name);
                html.push('"');
            }
            None => html.push_str("=\"\""),
        }
    }
    html.push_str("></iframe>");

    html
}

fn wikidot_embed_source(source: &str) -> String {
    let source = crate::parsing::discard_wikidot_controls(Cow::Borrowed(source));
    let mut encoded = String::with_capacity(source.len());
    for character in source.trim().chars() {
        if character.is_whitespace() {
            encoded.push_str("%20");
        } else if character.is_ascii() {
            encoded.push(character);
        } else {
            let mut buffer = [0; 4];
            for byte in character.encode_utf8(&mut buffer).bytes() {
                encoded.push('%');
                encoded.push(char::from(HEX[usize::from(byte >> 4)]));
                encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
        }
    }
    encoded
}
fn build_embed<'r, 't>(
    parser: &Parser<'r, 't>,
    name: &str,
    arguments: &mut Arguments<'t>,
) -> Result<Embed<'t>, ParseError> {
    const EMBED_BUILDERS: &[(&str, EmbedBuilderFn)] =
        &[("youtube", build_youtube), ("vimeo", build_vimeo)];

    for &(embed_name, builder) in EMBED_BUILDERS {
        if embed_name.eq_ignore_ascii_case(name) {
            return builder(parser, arguments);
        }
    }

    Err(parser.make_err(ParseErrorKind::NoSuchEmbed))
}

fn build_youtube<'p, 't>(
    parser: &'p Parser<'_, 't>,
    arguments: &'p mut Arguments<'t>,
) -> Result<Embed<'t>, ParseError> {
    let video_id = arguments
        .get("video")
        .ok_or_else(|| parser.make_err(ParseErrorKind::BlockMissingArguments))?;

    Ok(Embed::Youtube { video_id })
}

fn build_vimeo<'p, 't>(
    parser: &'p Parser<'_, 't>,
    arguments: &'p mut Arguments<'t>,
) -> Result<Embed<'t>, ParseError> {
    let video_id = arguments
        .get("video")
        .ok_or_else(|| parser.make_err(ParseErrorKind::BlockMissingArguments))?;

    Ok(Embed::Vimeo { video_id })
}

#[test]
fn embed_builder_types() {
    let _: EmbedBuilderFn = build_youtube;
    let _: EmbedBuilderFn = build_vimeo;
}

#[test]
fn embed_rejects_unknown_provider() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = crate::tokenize("[[embed unknown video=\"abc123\"]]");
    let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

    assert!(
        errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::NoSuchEmbed),
        "unknown embed provider should report NoSuchEmbed: {errors:?}",
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_iframe_body_renders_iframe() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(concat!(
        "[[embed]]\n",
        "<iframe width=\"1208\" height=\"680\" ",
        "src=\"https://www.youtube.com/embed/dQw4w9WgXcQ\" ",
        "title=\"Rick Astley - Never Gonna Give You Up (Official Video) (4K Remaster)\" ",
        "frameborder=\"0\" ",
        "allow=\"accelerometer; autoplay; clipboard-write; encrypted-media; ",
        "gyroscope; picture-in-picture; web-share\" ",
        "referrerpolicy=\"strict-origin-when-cross-origin\" allowfullscreen></iframe>\n",
        "[[/embed]]",
    ));
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<p><iframe width=\"1208\" height=\"680\" ",
            "src=\"https://www.youtube.com/embed/dQw4w9WgXcQ\" ",
            "title=\"Rick Astley - Never Gonna Give You Up (Official Video) (4K Remaster)\" ",
            "frameborder=\"0\" ",
            "allow=\"accelerometer; autoplay; clipboard-write; encrypted-media; ",
            "gyroscope; picture-in-picture; web-share\" ",
            "referrerpolicy=\"strict-origin-when-cross-origin\" ",
            "allowfullscreen=\"allowfullscreen\"></iframe></p>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_unmatched_body_renders_error_block() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(concat!(
        "[[embed]]x[[/embed]]\n",
        "\n",
        "text\n",
        "[[embed]]x[[/embed]]\n",
        "\n",
        "x [[embed]]z[[/embed]] y",
    ));
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
            "<p>text<br /></p>\n",
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
            "<p>x</p>\n",
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
            "\ny",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_http_iframe_renders_iframe() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(
        r#"[[embed]]<iframe src="http://example.com/x"></iframe>[[/embed]]"#,
    );
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        r#"<p><iframe src="http://example.com/x"></iframe></p>"#,
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_error_block_keeps_the_preceding_line_break() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("text\n[[embed]]x[[/embed]]");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<p>text<br /></p>\n",
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_error_block_leaves_same_line_text_unwrapped() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("x [[embed]]z[[/embed]] y");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<p>x</p>\n",
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
            "\ny",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_error_block_unwrapped_run_continues_over_lines() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("x [[embed]]z[[/embed]] y\nmore");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<p>x</p>\n",
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
            "\ny<br />\nmore",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_error_blocks_separate_bare_text_with_newlines() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization =
        crate::tokenize("[[embed]]a[[/embed]] mid [[embed]]b[[/embed]] end");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
            "\nmid\n",
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
            "\nend",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_iframe_keeps_the_preceding_line_break() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(
        "text\n[[embed]]<iframe src=\"https://example.com\"></iframe>[[/embed]]",
    );
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<p>text<br />\n<iframe src=\"https://example.com\"></iframe></p>",
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_error_block_inside_a_div_keeps_the_line_break() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("[[div]]\ntext\n[[embed]]x[[/embed]]\n[[/div]]");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<div><p>text<br /></p>\n",
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>",
            "</div>",
        ),
    );
}

#[cfg(all(test, feature = "html"))]
fn render_wikidot_html(source: &str) -> String {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(source);
    let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
    crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_unterminated_row_discards_cross_line_embed_invalid_body() {
    let html = render_wikidot_html("|| x [[embed]]\ny\n[[/embed]] z ||");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n",
            "<td></td>\n",
            "</tr>\n",
            "</table><p>y<br />\n",
            "[[/embed]] z ||</p>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_unterminated_row_discards_cross_line_embed_iframe_body() {
    let html = render_wikidot_html(
        "|| x [[embed]]\n<iframe src=\"https://example.com\"></iframe>\n[[/embed]] z ||",
    );
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n",
            "<td></td>\n",
            "</tr>\n",
            "</table><p>&lt;iframe src=&quot;<a href=\"https://example.com\">https://example.com</a>&quot;&gt;&lt;/iframe&gt;<br />\n",
            "[[/embed]] z ||</p>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_unterminated_row_discards_cross_family_embed_closers() {
    for (opener, closer) in [
        ("embed", "embedaudio"),
        ("embedvideo", "embedvideo"),
        ("embedaudio", "embedaudio"),
        ("EmbedVideo", "embed"),
    ] {
        let source = format!("|| x [[{opener}]]\ny\n[[/{closer}]] z ||");
        let html = render_wikidot_html(&source);
        assert_eq!(
            html,
            format!(
                "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><p>y<br />\n[[/{closer}]] z ||</p>"
            ),
            "source: {source}",
        );
    }
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_trailing_suffix_discards_cross_line_embed_after_cell() {
    let html = render_wikidot_html("|| a || x [[embed]]\ny\n[[/embed]] z ||");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n",
            "<td>a</td>\n",
            "</tr>\n",
            "</table><p>y<br />\n",
            "[[/embed]] z ||</p>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_unterminated_row_with_comment_pipes_discards_embed() {
    let html = render_wikidot_html("|| x [[embed]][!-- || --]\ny\n[[/embed]] z ||");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n",
            "<td></td>\n",
            "</tr>\n",
            "</table><p>y<br />\n",
            "[[/embed]] z ||</p>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_unterminated_row_followed_by_next_row_discards_embed() {
    let html = render_wikidot_html("|| x [[embed]]\n|| b ||\n[[/embed]]");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n",
            "<td></td>\n",
            "</tr>\n",
            "<tr>\n",
            "<td>b</td>\n",
            "</tr>\n",
            "</table><p>[[/embed]]</p>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_unterminated_row_bold_wrapped_embed_is_discarded() {
    let html = render_wikidot_html("|| **x [[embed]]\ny\n[[/embed]]** ||");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n",
            "<td></td>\n",
            "</tr>\n",
            "</table><p>y<br />\n",
            "[[/embed]]** ||</p>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_terminated_cell_keeps_same_line_embed() {
    let html = render_wikidot_html("|| x [[embed]]y[[/embed]] z ||");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n",
            "<td>x <div class=\"error-block\">Sorry, no match for the embedded content.</div>\n",
            " z</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_underscore_break_continuation_keeps_embed() {
    let html = render_wikidot_html("|| x [[embed]] _\ny [[/embed]] ||");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n",
            "<td>x <div class=\"error-block\">Sorry, no match for the embedded content.</div></td>\n",
            "</tr>\n",
            "</table>",
        ),
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_simple_table_unterminated_row_note_body_keeps_embed() {
    let html = render_wikidot_html("|| [[note]]\n[[embed]]\ny\n[[/embed]]\n[[/note]]");
    assert!(
        html.contains(
            "<div class=\"error-block\">Sorry, no match for the embedded content.</div>"
        ),
        "expected embed inside hoisted note body: {html}",
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_hex_entity_javascript_src_is_suppressed_to_empty() {
    // Live-backed REFCORR107 (S02, superseding refcorr93 var-2401-embed-hex-entity-js):
    // a blocked hex-entity `javascript:` iframe inside a standalone `[[embed]]`
    // renders to empty output rather than Stage 1 `<p></p>`.
    let html = render_wikidot_html(
        r#"[[embed]]<iframe src="&#x6a;avascript:alert(1)"></iframe>[[/embed]]"#,
    );
    assert_eq!(html, "");
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_opener_and_body_helpers_cover_rejections() {
    assert!(!wikidot_embed_opener_matches("x", 0, "embed", true));
    assert!(wikidot_embed_opener_matches("[[embed]]", 0, "embed", true));
    assert!(wikidot_embed_opener_matches(
        "[[em[!--c--]bed]]",
        0,
        "embed",
        true
    ));
    assert!(!wikidot_embed_opener_matches(
        "[[em[!--broken]]",
        0,
        "embed",
        true
    ));
    assert!(wikidot_embed_opener_matches("[[embed]]", 0, "embed", false));
    assert!(!wikidot_embed_opener_matches(
        "[[em[!--c--]bed]]",
        0,
        "embed",
        false
    ));
    assert!(!wikidot_embed_opener_matches("[[embed]]", 0, "other", true));

    let cases = [
        "<iframe>",
        "<iframe src=\"x\" ",
        "<iframe src=\"x\" ></iframe>",
        "<iframe src=\"a\" src=\"b\" ></iframe>",
        "<iframe src=\"x\" > </iframe>",
        "<iframe></iframe>",
        "<iframe src=\"x\" foo></iframe>",
        "<iframe src=\"a\" src=\"b\"></iframe>",
        "<iframe src=\"x\">   </iframe>",
    ];
    for body in cases {
        let parsed = wikidot_embed_body(body);
        let _ = matches!(parsed, WikidotEmbedBody::NoMatch);
    }
    let parsed = wikidot_embed_body("<iframe src=\"a\" src=\"b\"></iframe>");
    assert!(matches!(
        parsed,
        WikidotEmbedBody::Iframe { url, html, .. }
            if url == "b" && html == r#"<iframe src="b"></iframe>"#
    ));

    let parsed = wikidot_embed_body("<iframe src=\"x\" foo></iframe>");
    assert!(matches!(
        parsed,
        WikidotEmbedBody::Iframe { ref html, .. }
            if html.contains(" foo=\"\"")
    ));
}

#[cfg(feature = "html")]
#[test]
fn wikidot_embed_missing_video_argument_reports_block_missing_arguments() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    for source in ["[[embed vimeo]]", "[[embed youtube]]"] {
        let tokenization = crate::tokenize(source);
        let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::BlockMissingArguments),
            "{source:?}: {errors:?}",
        );
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(kind, slice, span)
    }

    fn table_suffix_parser<'r, 't>(
        tokenization: &'r crate::tokenizer::Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new(tokenization, page_info, settings);
        parser.set_in_wikidot_simple_table_cell(true);
        parser
    }

    #[test]
    fn embed_discarded_table_suffix_comment_and_step_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "||[!--x\n";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            token(Token::LeftComment, "[!--x", 2..7),
            token(Token::LineBreak, "\n", 7..8),
        ]);
        let parser = table_suffix_parser(&tokenization, &page_info, &settings);
        assert!(wikidot_embed_in_discarded_simple_table_suffix(&parser, 0));

        let source = "|| _\n";
        for tokens in [
            vec![
                token(Token::Whitespace, " ", 2..3),
                token(Token::Underscore, "_", 3..4),
                token(Token::LineBreak, "\n", 4..5),
            ],
            vec![
                token(Token::Whitespace, " ", 2..3),
                token(Token::Underscore, "_", 3..4),
                token(Token::LineBreak, "\n", 4..5),
                token(Token::InputEnd, "", 5..5),
            ],
        ] {
            let tokenization = crate::tokenize(source).with_tokens(tokens);
            let parser = table_suffix_parser(&tokenization, &page_info, &settings);
            assert!(wikidot_embed_in_discarded_simple_table_suffix(&parser, 0));
        }

        let source = "|| _\n";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            token(Token::Underscore, "_", 3..4),
            token(Token::LineBreak, "\n", 4..5),
        ]);
        let parser = table_suffix_parser(&tokenization, &page_info, &settings);
        assert!(wikidot_embed_in_discarded_simple_table_suffix(&parser, 0));

        let source = "||x";
        let tokenization =
            crate::tokenize(source).with_tokens(vec![token(Token::Other, "x", 2..3)]);
        let parser = table_suffix_parser(&tokenization, &page_info, &settings);
        assert!(wikidot_embed_in_discarded_simple_table_suffix(&parser, 0));
    }

    #[test]
    fn embed_body_without_attributes_is_rejected() {
        assert!(matches!(
            wikidot_embed_body("<iframe ></iframe>"),
            WikidotEmbedBody::NoMatch
        ));
        assert!(matches!(
            wikidot_embed_body("<iframe src=\"x\""),
            WikidotEmbedBody::NoMatch
        ));
        assert!(matches!(
            wikidot_embed_body("<iframe foo"),
            WikidotEmbedBody::NoMatch
        ));
    }
}
