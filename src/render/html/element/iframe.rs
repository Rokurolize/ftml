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

use super::prelude::*;
use crate::tree::{AttributeMap, Element};
use crate::url::normalize_href;
use std::borrow::Cow;

pub fn render_iframe(ctx: &mut HtmlContext, url: &str, attributes: &AttributeMap) {
    debug!("Rendering iframe block (url '{url}')");
    if ctx.layout().legacy() {
        render_legacy_iframe(ctx, url, attributes, false, &[]);
    } else {
        let src = normalize_href(url, None);
        ctx.html().iframe().attr(attr!(
            "src" => &src,
            "crossorigin";;
            attributes
        ));
    }
}

pub(super) fn render_legacy_iframe(
    ctx: &mut HtmlContext,
    url: &str,
    attributes: &AttributeMap,
    omit_close: bool,
    tail: &[Element],
) {
    let src = crate::url::percent_encode_non_ascii(url);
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
        attributes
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
    let first_iframe = elements
        .iter()
        .position(|element| matches!(element, Element::Iframe { .. }));
    if let Some(index) = first_iframe
        && let Element::Iframe { url, attributes } = &elements[index]
    {
        let prefix_start = ctx.buffer().len();
        render_elements(ctx, &elements[..index]);
        let tail = &elements[index + 1..];
        if ctx.buffer()[prefix_start..].contains("<span") {
            render_elements(ctx, &elements[index..]);
        } else {
            render_legacy_iframe(ctx, url, attributes, false, tail);
        }
    } else {
        render_elements(ctx, elements);
    }
}

pub fn render_html(ctx: &mut HtmlContext, contents: &str, attributes: &AttributeMap) {
    render_html_with_tail(ctx, contents, attributes, &[]);
}

pub fn render_wikidot_inline_html_run(ctx: &mut HtmlContext, elements: &[Element]) {
    let mut index = 0usize;
    while index < elements.len() {
        match &elements[index] {
            Element::Html {
                contents,
                attributes,
            } => {
                let rest = &elements[index + 1..];
                let next_html = rest
                    .iter()
                    .position(|element| matches!(element, Element::Html { .. }))
                    .unwrap_or(rest.len());
                render_html_with_tail(ctx, contents, attributes, &rest[..next_html]);
                index += 1 + next_html;
            }
            _ => {
                render_element(ctx, &elements[index]);
                index += 1;
            }
        }
    }
}

fn html_block_iframe_src(
    ctx: &HtmlContext,
    contents: &str,
    attributes: &AttributeMap,
) -> String {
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
    let iframe_url = if ctx.layout().legacy() {
        ctx.handle()
            .post_html_wikidot(ctx.info(), contents, &placeholder_offsets)
    } else {
        ctx.handle().post_html(ctx.info(), contents)
    };
    normalize_href(&iframe_url, None).into_owned()
}

fn write_html_block_iframe_attributes(
    iframe: &mut super::super::builder::HtmlBuilderTag<'_, '_, '_, '_, '_>,
    src: &str,
    attributes: &AttributeMap,
) {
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
            "src" => src,
            "allowtransparency" => "true",
            "frameborder" => "0",
            "style" => &user_style; if !user_style.is_empty(),
            "class" => &class,
        ));
    } else {
        iframe.attr(attr!(
            "src" => src,
            "allowtransparency" => "true",
            "frameborder" => "0",
            "class" => &class,
            "style" => &user_style; if !user_style.is_empty(),
        ));
    }
}

fn render_html_with_tail(
    ctx: &mut HtmlContext,
    contents: &str,
    attributes: &AttributeMap,
    tail: &[Element],
) {
    debug!("Rendering html block (submitting to remote for iframe)");

    let src = html_block_iframe_src(ctx, contents, attributes);

    if ctx.layout().legacy() {
        let mut iframe = ctx.html().iframe();
        write_html_block_iframe_attributes(&mut iframe, &src, attributes);
        if !tail.is_empty() {
            iframe.inner(|ctx| render_wikidot_iframe_tail(ctx, tail));
        }
    } else {
        ctx.html().iframe().attr(attr!(
            "src" => &src,
            "crossorigin";;
            attributes
        ));
    }
}

/// The html-block iframe start tag with no closing tag. When an anchor scope
/// folds into the iframe (see `render_wikidot_paragraph_anchor_html`), live
/// leaves the iframe open and the anchor's tail lands inside a reopened
/// anchor within it.
pub(super) fn render_html_iframe_open(
    ctx: &mut HtmlContext,
    contents: &str,
    attributes: &AttributeMap,
) {
    let src = html_block_iframe_src(ctx, contents, attributes);
    let mut iframe = ctx.html().iframe();
    write_html_block_iframe_attributes(&mut iframe, &src, attributes);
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
