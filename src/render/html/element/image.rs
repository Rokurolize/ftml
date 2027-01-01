/*
 * render/html/element/image.rs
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
use crate::render::{AttachmentPolicyOutcome, ResourceUrl, UrlPolicyOutcome};
use crate::tree::{
    AnchorTarget, AttributeMap, FloatAlignment, ImageSize, ImageSource, LinkLocation,
};
use crate::url::dangerous_scheme;
use std::borrow::Cow;

pub fn render_image(
    ctx: &mut HtmlContext,
    source: &ImageSource,
    link: &Option<LinkLocation>,
    alignment: Option<FloatAlignment>,
    attributes: &AttributeMap,
    target: Option<AnchorTarget>,
) {
    debug!(
        "Rendering image element (source '{}', link {:?}, alignment {}, float {})",
        source.name(),
        link,
        match alignment {
            Some(image) => image.align.name(),
            None => "<default>",
        },
        match alignment {
            Some(image) => image.float,
            None => false,
        },
    );

    match source {
        ImageSource::Direct(source) => {
            let request = ResourceUrl::Image(source);
            let url = match ctx.resource_policy().resolve_url(
                request,
                ctx.info(),
                ctx.settings(),
            ) {
                UrlPolicyOutcome::Default => {
                    ctx.handle()
                        .get_file_link(source, ctx.info(), ctx.settings())
                }
                UrlPolicyOutcome::Replace(url) => Some(Cow::Owned(url)),
                UrlPolicyOutcome::Deny => None,
            };
            match url {
                Some(url) => render_image_element(
                    ctx,
                    ImageRenderArgs {
                        image_url: &url,
                        link,
                        attachment_link: None,
                        attachment_alt: None,
                        alignment,
                        attributes,
                        target,
                    },
                ),
                None => render_image_missing(ctx),
            }
        }
        ImageSource::ImplicitAttachment {
            file,
            page,
            alt,
            size,
        } => match attachment_urls(ctx, file, page.as_deref(), Some(*size)) {
            Some((display_url, original_url)) => render_image_element(
                ctx,
                ImageRenderArgs {
                    image_url: &display_url,
                    link,
                    attachment_link: Some(&original_url),
                    attachment_alt: Some(alt),
                    alignment,
                    attributes,
                    target,
                },
            ),
            None => render_image_missing(ctx),
        },
        ImageSource::FirstAttachment {
            size: explicit_size,
        } => {
            if let Some(file) = ctx
                .current_page_images()
                .and_then(|files| files.first())
                .cloned()
            {
                let size = (*explicit_size)
                    .or_else(|| ImageSize::wikidot_attachment_default(&file));
                if let Some((display_url, original_url)) =
                    attachment_urls(ctx, &file, None, size)
                {
                    let (image_url, attachment_link) = match size {
                        Some(_) => (display_url.as_str(), Some(original_url.as_str())),
                        None => (original_url.as_str(), None),
                    };
                    render_image_element(
                        ctx,
                        ImageRenderArgs {
                            image_url,
                            link,
                            attachment_link,
                            attachment_alt: Some(&file),
                            alignment,
                            attributes,
                            target,
                        },
                    );
                }
            }
        }
        ImageSource::Flickr { photo_id } => {
            ctx.html()
                .span()
                .attr(attr!("class" => "error-inline"))
                .inner(|ctx| {
                    ctx.push_escaped_text("Cannot fetch Flickr photo (id: ");
                    ctx.push_escaped_text(photo_id);
                    ctx.push_escaped_text(
                        "). The photo either does not exist, or is private",
                    );
                });
        }
    }
}

pub(super) fn attachment_urls(
    ctx: &HtmlContext,
    file: &str,
    page: Option<&str>,
    size: Option<ImageSize>,
) -> Option<(String, String)> {
    let request = ResourceUrl::AttachmentImage { file, page, size };
    match ctx.resource_policy().resolve_attachment_image(
        request,
        ctx.info(),
        ctx.settings(),
    ) {
        AttachmentPolicyOutcome::Default => {
            ctx.handle().get_implicit_attachment_image_links(
                file,
                page,
                size.unwrap_or(ImageSize::Medium),
                ctx.info(),
                ctx.settings(),
            )
        }
        AttachmentPolicyOutcome::Replace { display, original } => {
            Some((display, original))
        }
        AttachmentPolicyOutcome::Deny => None,
    }
}

struct ImageRenderArgs<'a, 't> {
    image_url: &'a str,
    link: &'a Option<LinkLocation<'t>>,
    attachment_link: Option<&'a str>,
    attachment_alt: Option<&'a str>,
    alignment: Option<FloatAlignment>,
    attributes: &'a AttributeMap<'t>,
    target: Option<AnchorTarget>,
}

fn render_image_element(ctx: &mut HtmlContext, args: ImageRenderArgs<'_, '_>) {
    let ImageRenderArgs {
        image_url,
        link,
        alignment,
        attributes,
        target,
        ..
    } = args;
    trace!("Found URL, rendering image (value '{image_url}')");

    match ctx.layout() {
        Layout::Wikidot => {
            render_image_element_wikidot(ctx, args);
        }
        Layout::Wikijump => {
            render_image_element_wikijump(
                ctx, image_url, link, alignment, attributes, target,
            );
        }
    }
}

fn render_image_element_wikidot(ctx: &mut HtmlContext, args: ImageRenderArgs<'_, '_>) {
    let ImageRenderArgs {
        image_url,
        link,
        attachment_link,
        attachment_alt,
        alignment,
        attributes,
        target,
    } = args;
    let target_value = match target {
        Some(target) => target.html_attr(),
        None => "",
    };
    let encoded_wikidot_prefix = image_url.starts_with('%')
        && (image_url.contains("http://") || image_url.contains("https://"));
    let safety_url = image_url
        .strip_prefix('"')
        .map(|value| value.strip_suffix('"').unwrap_or(value))
        .or_else(|| {
            image_url
                .strip_prefix('\'')
                .map(|value| value.strip_suffix('\'').unwrap_or(value))
        })
        .unwrap_or(image_url);
    let scheme_probe = safety_url.strip_prefix('*').unwrap_or(safety_url);
    let invalid_url = dangerous_scheme(scheme_probe)
        && !encoded_wikidot_prefix
        && !wikidot_quoted_attribute_source(image_url);
    let image_url = if invalid_url {
        "#invalid-url"
    } else {
        image_url
    };
    let get = |name| attributes.get().get(name).map(|value| value.as_ref());
    // Live Wikidot derives the default alt text from everything after the
    // last slash, keeping any query string or fragment. A rejected source
    // has no usable name, so its alt stays empty.
    let default_alt = if invalid_url {
        ""
    } else {
        image_url
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
    };
    let alt: Cow<'_, str> = match get("alt") {
        Some(authored) => Cow::Borrowed(authored),
        None => {
            normalize_wikidot_image_default_alt(attachment_alt.unwrap_or(default_alt))
        }
    };
    let class = get("class").unwrap_or("image");
    let width = get("width");
    let height = get("height");
    let title = get("title");
    let style = get("style");
    let image_src = normalize_wikidot_image_uri(image_url, true);
    let attachment_href =
        attachment_link.map(|url| normalize_wikidot_image_uri(url, false));

    let build_image = |ctx: &mut HtmlContext| {
        let mut image = ctx.html().img();
        image.attr(attr!("src" => image_src.as_ref()));
        if let Some(title) = title {
            image.attr_wikidot_attribute("title", title);
        }
        if let Some(style) = style {
            image.attr_wikidot_attribute("style", style);
        }
        if let Some(authored_class) = get("class") {
            image.attr_quoted("class", authored_class);
        }
        if let Some(authored_alt) = get("alt") {
            image.attr_wikidot_attribute("alt", authored_alt);
        }
        if let Some(height) = height {
            image.attr_quoted("height", height);
        }
        if let Some(width) = width {
            image.attr_quoted("width", width);
        }
        if get("alt").is_none() {
            image.attr_quoted("alt", alt.as_ref());
        }
        if get("class").is_none() {
            image.attr_quoted("class", class);
        }
    };

    let build_link = |ctx: &mut HtmlContext| match link {
        Some(link) => {
            let Some(url) = super::link::image_link_url(ctx, link) else {
                build_image(ctx);
                return;
            };
            let url = normalize_wikidot_image_uri(&url, false);
            ctx.html()
                .a()
                .attr(
                    attr!("href" => url.as_ref(), "target" => target_value; if target.is_some()),
                )
                .inner(build_image);
        }
        None => match attachment_href.as_ref() {
            Some(url) => {
                ctx.html()
                    .a()
                    .attr(
                        attr!("href" => url.as_ref(), "target" => target_value; if target.is_some()),
                    )
                    .inner(build_image);
            }
            None => build_image(ctx),
        },
    };

    match alignment {
        None => build_link(ctx),
        Some(align) => {
            let class = if !align.recognized
                || (align.float && align.align == crate::tree::Alignment::Center)
            {
                str!("image-container")
            } else {
                format!("image-container {}", align.wd_html_class())
            };
            ctx.html()
                .div()
                .attr(attr!("class" => &class))
                .inner(build_link);
        }
    }
}

fn render_image_element_wikijump(
    ctx: &mut HtmlContext,
    image_url: &str,
    link: &Option<LinkLocation>,
    alignment: Option<FloatAlignment>,
    attributes: &AttributeMap,
    target: Option<AnchorTarget>,
) {
    let target_value = match target {
        Some(target) => target.html_attr(),
        None => "",
    };
    let opens_new_tab = matches!(target, Some(AnchorTarget::NewTab));

    let (space, align_class) = match alignment {
        Some(align) => (" ", align.wj_html_class()),
        None => ("", ""),
    };

    ctx.html()
        .div()
        .attr(attr!(
            "class" => "wj-image-container" space align_class,
        ))
        .inner(|ctx| {
            let build_image = |ctx: &mut HtmlContext| {
                ctx.html().img().attr(attr!(
                    "class" => "wj-image",
                    "src" => image_url;;
                    attributes
                ));
            };

            match link {
                Some(link) => {
                    let Some(url) = super::link::image_link_url(ctx, link) else {
                        build_image(ctx);
                        return;
                    };
                    ctx.html()
                        .a()
                        .attr(attr!(
                            "href" => &url,
                            "target" => target_value; if target.is_some(),
                            "rel" => "noopener noreferrer"; if opens_new_tab,
                        ))
                        .inner(build_image);
                }
                None => build_image(ctx),
            };
        });
}

fn wikidot_quoted_attribute_source(source: &str) -> bool {
    let Some((name, value)) = source.split_once('=') else {
        return false;
    };
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return false;
    }
    value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
}

fn normalize_wikidot_image_default_alt(value: &str) -> Cow<'_, str> {
    if !value.contains(['\r', '\n']) {
        return Cow::Borrowed(value);
    }
    let mut out = String::with_capacity(value.len());
    let mut prev_space = false;
    for ch in value.chars() {
        if matches!(ch, '\r' | '\n' | ' ') {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    Cow::Owned(out)
}

fn normalize_wikidot_image_uri(value: &str, trim_outer_spaces: bool) -> Cow<'_, str> {
    if !value.contains([' ', '\r', '\n', '\\']) {
        return crate::url::percent_encode_non_ascii(value);
    }
    let stripped: String = value
        .chars()
        .filter(|ch| !matches!(ch, '\r' | '\n'))
        .map(|ch| if ch == '\\' { '/' } else { ch })
        .collect();
    let trimmed = if trim_outer_spaces {
        stripped.trim_matches(' ')
    } else {
        stripped.as_str()
    };
    let encoded_spaces = trimmed.replace(' ', "%20");
    Cow::Owned(crate::url::percent_encode_non_ascii(&encoded_spaces).into_owned())
}

fn render_image_missing(ctx: &mut HtmlContext) {
    trace!("Image URL unresolved, missing or error");

    let message = ctx
        .handle()
        .get_message(ctx.language(), "image-context-bad");

    ctx.html()
        .div()
        .attr(attr!("class" => "wj-error-block"))
        .inner(|ctx| ctx.push_escaped_text(message));
}

#[test]
fn image_renders_missing_for_canonical_local_files_when_local_paths_are_disabled() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, ImageElement, SyntaxTree};

    let page_info = PageInfo::dummy();
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    settings.allow_local_paths = false;
    let tree = SyntaxTree {
        elements: vec![Element::Image(Box::new(ImageElement {
            source: ImageSource::Direct(crate::tree::FileSource::Url(cow!(
                "/local--files/private-page/secret.png"
            ))),
            link: None,
            alignment: None,
            attributes: AttributeMap::new(),
            target: None,
        }))],
        ..SyntaxTree::default()
    };

    let output = HtmlRender.render(&tree, &page_info, &settings);
    assert_eq!(
        output.body,
        r#"<div class="wj-error-block">No images in this context</div>"#,
    );
}

#[cfg(test)]
mod targeted_image_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Alignment, Element, FloatAlignment, ImageElement, SyntaxTree};

    #[test]
    fn image_quoted_source_and_implicit_attachment_paths() {
        crate::test::logging::enable_trace_logging();
        assert!(wikidot_quoted_attribute_source("class='x'"));
        assert!(!wikidot_quoted_attribute_source("=x"));
        assert!(!wikidot_quoted_attribute_source("bad key='x'"));
        assert!(!wikidot_quoted_attribute_source("class=x"));

        let page_info = PageInfo::dummy();
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            let alignment = Some(FloatAlignment {
                align: Alignment::Center,
                float: false,
                recognized: true,
            });
            let tree = SyntaxTree {
                elements: vec![
                    Element::Image(Box::new(ImageElement {
                        source: ImageSource::Direct(crate::tree::FileSource::Url(cow!(
                            "https://example.test/a.png"
                        ))),
                        link: None,
                        alignment,
                        attributes: AttributeMap::new(),
                        target: None,
                    })),
                    Element::Image(Box::new(ImageElement {
                        source: ImageSource::ImplicitAttachment {
                            file: cow!("a.png"),
                            page: None,
                            alt: cow!("alt"),
                            size: crate::tree::ImageSize::Medium,
                        },
                        link: None,
                        alignment: None,
                        attributes: AttributeMap::new(),
                        target: None,
                    })),
                ],
                ..SyntaxTree::default()
            };
            let output = HtmlRender.render(&tree, &page_info, &settings);
            assert!(output.body.contains("a.png"), "{}", output.body);
        }
    }
}
