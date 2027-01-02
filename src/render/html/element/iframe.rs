/*
 * render/html/element/iframe.rs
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

use super::embed::EmbedOutput;
use super::prelude::*;
use crate::render::{
    DirectIframe, EmbedPolicyOutcome, HtmlBlockOutput, HtmlBlockResource, IframeResource,
};
use crate::tree::{AttributeMap, Element};
use crate::url::normalize_href;
use std::borrow::Cow;
use std::num::NonZeroUsize;

pub(super) fn iframe_resource<'a>(
    url: &'a Cow<'a, str>,
    source: Option<&'a Cow<'a, str>>,
    attributes: &'a AttributeMap<'a>,
) -> IframeResource<'a> {
    IframeResource {
        url,
        source: source.map(AsRef::as_ref),
        attributes,
    }
}

pub(super) fn iframe_disposition(
    ctx: &HtmlContext,
    iframe: IframeResource<'_>,
) -> EmbedPolicyOutcome {
    match ctx
        .resource_policy()
        .resolve_iframe(iframe, ctx.info(), ctx.settings())
    {
        EmbedPolicyOutcome::Default if crate::url::is_script_url(iframe.url) => {
            let Some(source) = iframe.source else {
                return if ctx.layout().legacy() {
                    EmbedPolicyOutcome::Suppress
                } else {
                    EmbedPolicyOutcome::Default
                };
            };
            let mut escaped = String::new();
            if ctx.layout().legacy() {
                crate::render::html::escape::escape_wikidot_text_content(
                    &mut escaped,
                    source,
                );
            } else {
                crate::render::html::escape::escape(&mut escaped, source);
            }
            EmbedPolicyOutcome::AllowHtml(escaped)
        }
        outcome => outcome,
    }
}

pub fn render_iframe<'a>(
    ctx: &mut HtmlContext,
    url: &'a Cow<'a, str>,
    source: Option<&'a Cow<'a, str>>,
    attributes: &'a AttributeMap<'a>,
) {
    let iframe = iframe_resource(url, source, attributes);
    resolve_iframe_output(ctx, iframe).render(ctx, false);
}

pub(super) fn resolve_iframe_output<'a>(
    ctx: &HtmlContext,
    iframe: IframeResource<'a>,
) -> EmbedOutput<'a> {
    EmbedOutput::from_override(iframe_disposition(ctx, iframe))
        .unwrap_or(EmbedOutput::Iframe(iframe))
}

pub(super) fn write_iframe(ctx: &mut HtmlContext, iframe: IframeResource<'_>) {
    if ctx.layout().legacy() {
        write_legacy_iframe(ctx, iframe, false, &[]);
    } else {
        let src = if crate::url::is_script_url(iframe.url) {
            Cow::Borrowed("#invalid-url")
        } else {
            normalize_href(iframe.url, None)
        };
        ctx.html().iframe().attr(attr!(
            "src" => &src,
            "crossorigin";;
            iframe.attributes
        ));
    }
}

pub(super) fn render_legacy_iframe(
    ctx: &mut HtmlContext,
    frame: IframeResource<'_>,
    tail: &[Element],
) {
    match resolve_iframe_output(ctx, frame) {
        EmbedOutput::Iframe(iframe) => write_legacy_iframe(ctx, iframe, false, tail),
        output => {
            output.render(ctx, true);
            render_elements(ctx, tail);
        }
    }
}

pub(super) fn write_legacy_iframe(
    ctx: &mut HtmlContext,
    frame: IframeResource<'_>,
    omit_close: bool,
    tail: &[Element],
) {
    let src = crate::url::percent_encode_non_ascii(frame.url);
    let src = if src.contains('\\') {
        let (body, terminal) = match src.strip_suffix('\\') {
            Some(body) => (body, "\\"),
            None => (src.as_ref(), ""),
        };
        Cow::Owned(format!("{}{terminal}", body.replace('\\', "/")))
    } else {
        src
    };
    let get = |name| {
        frame
            .attributes
            .get()
            .get(name)
            .map_or("", std::convert::AsRef::as_ref)
    };
    let mut iframe = ctx.html().iframe();
    iframe.attr_wikidot_attribute("src", src.as_ref());
    iframe.attr_iframe_single_quoted("align", &[get("align")]);
    iframe.attr_iframe_single_quoted("frameborder", &[get("frameborder")]);
    iframe.attr_iframe_single_quoted("height", &[get("height")]);
    iframe.attr_iframe_single_quoted("scrolling", &[get("scrolling")]);
    iframe.attr_iframe_single_quoted("width", &[get("width")]);
    iframe.attr_iframe_single_quoted("class", &[get("class")]);
    iframe.attr_iframe_single_quoted("style", &[get("style")]);
    if omit_close {
        iframe.omit_close();
    } else if !tail.is_empty() {
        iframe.contents(tail);
    }
}

pub(super) fn render_wikidot_heading_contents(
    ctx: &mut HtmlContext,
    elements: &[Element],
) {
    let first_iframe =
        elements
            .iter()
            .enumerate()
            .find_map(|(index, element)| match element {
                Element::Iframe {
                    url,
                    attributes,
                    source,
                } => Some((index, iframe_resource(url, source.as_deref(), attributes))),
                _ => None,
            });
    if let Some((index, iframe)) = first_iframe {
        let prefix_start = ctx.buffer().len();
        render_elements(ctx, &elements[..index]);
        let tail = &elements[index + 1..];
        if ctx.buffer()[prefix_start..].contains("<span") {
            render_elements(ctx, &elements[index..]);
        } else {
            render_legacy_iframe(ctx, iframe, tail);
        }
    } else {
        render_elements(ctx, elements);
    }
}

pub fn render_html<'a>(
    ctx: &mut HtmlContext,
    contents: &'a str,
    attributes: &'a AttributeMap<'a>,
    index: Option<NonZeroUsize>,
) {
    render_html_with_tail(ctx, contents, attributes, index, &[]);
}

pub fn render_wikidot_inline_html_run(ctx: &mut HtmlContext, elements: &[Element]) {
    let mut index = 0usize;
    while index < elements.len() {
        match &elements[index] {
            Element::Html {
                contents,
                attributes,
                index: block_index,
            } => {
                let rest = &elements[index + 1..];
                let next_html = rest
                    .iter()
                    .position(|element| matches!(element, Element::Html { .. }))
                    .unwrap_or(rest.len());
                render_html_with_tail(
                    ctx,
                    contents,
                    attributes,
                    *block_index,
                    &rest[..next_html],
                );
                index += 1 + next_html;
            }
            _ => {
                render_element(ctx, &elements[index]);
                index += 1;
            }
        }
    }
}

pub(super) enum HtmlFrame {
    Hosted(String),
    Isolated { srcdoc: String },
    Direct(DirectIframe),
}

pub(super) fn html_frame<'a>(
    ctx: &HtmlContext,
    contents: &'a str,
    attributes: &'a AttributeMap<'a>,
    index: Option<NonZeroUsize>,
) -> Option<HtmlFrame> {
    let placeholder_offsets: Vec<usize> = if ctx.layout().legacy() {
        attributes
            .get()
            .get(crate::tree::WIKIDOT_HTML_CODE_PLACEHOLDER_MARKER)
            .map(|offsets| {
                offsets
                    .split(',')
                    .filter_map(|offset| offset.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let resource = HtmlBlockResource {
        index,
        contents,
        attributes,
        code_placeholder_offsets: &placeholder_offsets,
    };
    match ctx
        .resource_policy()
        .resolve_html_block(resource, ctx.info(), ctx.settings())
    {
        HtmlBlockOutput::Default => {
            let url = if ctx.layout().legacy() {
                ctx.handle()
                    .post_html_wikidot(ctx.info(), contents, &placeholder_offsets)
            } else {
                ctx.handle().post_html(ctx.info(), contents)
            };
            Some(HtmlFrame::Hosted(url))
        }
        HtmlBlockOutput::Hosted(url) => Some(HtmlFrame::Hosted(url)),
        HtmlBlockOutput::Isolated { srcdoc } => Some(HtmlFrame::Isolated { srcdoc }),
        HtmlBlockOutput::Direct(frame) => Some(HtmlFrame::Direct(frame)),
        HtmlBlockOutput::Suppress => None,
    }
}

fn write_html_block_iframe_attributes(
    iframe: &mut super::super::builder::HtmlBuilderTag<'_, '_, '_, '_, '_>,
    key: &str,
    value: &str,
    attributes: &AttributeMap,
) {
    iframe.attr_quoted(key, value);
    let wikidot_attributes = attributes.get();
    let user_class: &str = wikidot_attributes.get("class").map_or("", AsRef::as_ref);
    let user_style: &str = wikidot_attributes.get("style").map_or("", AsRef::as_ref);
    let class = if user_class.is_empty() {
        Cow::Borrowed("html-block-iframe")
    } else {
        Cow::Owned(format!("{user_class} html-block-iframe"))
    };
    // Wikidot emits the class attribute before the style attribute when a
    // user class is supplied, but after it when only the fixed class is
    // present. Both orders are pinned by the saved-page captures.
    if user_class.is_empty() {
        iframe.attr(attr!(
            "allowtransparency" => "true",
            "frameborder" => "0",
            "style" => &user_style; if !user_style.is_empty(),
            "class" => &class,
        ));
    } else {
        iframe.attr(attr!(
            "allowtransparency" => "true",
            "frameborder" => "0",
            "class" => &class,
            "style" => &user_style; if !user_style.is_empty(),
        ));
    }
}

fn render_html_with_tail<'a>(
    ctx: &mut HtmlContext,
    contents: &'a str,
    attributes: &'a AttributeMap<'a>,
    index: Option<NonZeroUsize>,
    tail: &[Element],
) {
    let Some(output) = html_frame(ctx, contents, attributes, index) else {
        render_wikidot_iframe_tail(ctx, tail);
        return;
    };
    let legacy = ctx.layout().legacy();
    let mut iframe = ctx.html().iframe();
    write_html_frame(&mut iframe, &output, attributes, legacy);
    if legacy && !tail.is_empty() {
        iframe.inner(|ctx| render_wikidot_iframe_tail(ctx, tail));
    }
}

fn write_html_frame(
    iframe: &mut super::super::builder::HtmlBuilderTag<'_, '_, '_, '_, '_>,
    output: &HtmlFrame,
    attributes: &AttributeMap,
    legacy: bool,
) {
    let (key, value) = match output {
        HtmlFrame::Hosted(src) => {
            let src = normalize_href(src, None);
            if legacy {
                write_html_block_iframe_attributes(iframe, "src", &src, attributes);
            } else {
                iframe.attr(attr!("src" => &src, "crossorigin";; attributes));
            }
            return;
        }
        HtmlFrame::Isolated { srcdoc } => {
            iframe.attr_quoted("sandbox", "");
            ("srcdoc", srcdoc.as_str())
        }
        HtmlFrame::Direct(frame) => {
            if let Some(src) = &frame.src {
                iframe.attr_quoted("src", src);
            }
            for (name, value) in &frame.attributes {
                if !name.is_empty()
                    && name.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':')
                    })
                {
                    match value {
                        Some(value) => {
                            iframe.attr_quoted(name, value);
                        }
                        None => {
                            iframe.attr_single(name, &[]);
                        }
                    }
                }
            }
            return;
        }
    };
    if legacy {
        write_html_block_iframe_attributes(iframe, key, value, attributes);
    } else {
        iframe.attr_quoted(key, value);
        iframe.attr(attr!("crossorigin";; attributes));
    }
}

pub(super) fn render_html_iframe_open(
    ctx: &mut HtmlContext,
    output: &HtmlFrame,
    attributes: &AttributeMap,
) {
    let mut iframe = ctx.html().iframe();
    write_html_frame(&mut iframe, output, attributes, true);
    iframe.omit_close();
}

pub(super) fn render_wikidot_iframe_tail(ctx: &mut HtmlContext, tail: &[Element]) {
    fn render_tail_elements(ctx: &mut HtmlContext, elements: &[Element]) {
        for element in elements {
            if let Element::Text(text) = element
                && let Some(artifact) =
                    text.strip_prefix(crate::tree::WIKIDOT_HTML_SCOPE_ARTIFACT_MARKER)
            {
                ctx.push_raw_str(artifact);
            } else {
                render_element(ctx, element);
            }
        }
    }
    match tail.split_last() {
        Some((Element::LineBreak, rest)) => {
            render_tail_elements(ctx, rest);
            ctx.html().br();
        }
        _ => render_tail_elements(ctx, tail),
    }
}
