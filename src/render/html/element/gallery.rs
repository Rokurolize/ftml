/*
 * render/html/element/gallery.rs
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
use crate::tree::{Gallery, GalleryEntry, GalleryEntrySource, GallerySelection};

pub fn render_gallery(ctx: &mut HtmlContext, gallery: &Gallery<'_>) {
    if ctx.layout() == Layout::Wikidot
        && let GallerySelection::Explicit(entries) = gallery.selection()
    {
        render_wikidot_gallery(ctx, gallery, entries);
        return;
    }

    let id = ctx.random().generate_gallery_id();
    ctx.require_gallery(id.clone(), gallery);

    let mut marker = ctx.html().div();
    marker.attr(attr!(
        "class" => "wj-gallery",
        "id" => &id,
    ));
}

struct ResolvedGalleryEntry {
    href: String,
    target_blank: bool,
    image_url: String,
    alt: String,
}

fn gallery_argument<'a>(gallery: &'a Gallery<'_>, name: &str) -> Option<&'a str> {
    gallery
        .arguments()
        .iter()
        .rev()
        .find(|argument| argument.name() == name)
        .map(|argument| argument.value())
}

fn entry_argument<'a>(entry: &'a GalleryEntry<'_>, name: &str) -> Option<&'a str> {
    entry
        .arguments()
        .iter()
        .rev()
        .find(|argument| argument.name() == name)
        .map(|argument| argument.value())
}

fn unquoted_gallery_source(source: &str) -> &str {
    source
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
        .or_else(|| {
            source
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
        })
        .unwrap_or(source)
}

fn is_http_source(source: &str) -> bool {
    source
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
        || source
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
}

fn resolve_wikidot_entry(
    ctx: &HtmlContext,
    entry: &GalleryEntry<'_>,
    size: &str,
) -> Option<ResolvedGalleryEntry> {
    let source = unquoted_gallery_source(entry.image().source());
    let (star, body) = match source.strip_prefix('*') {
        Some(rest) => (true, rest),
        None => (false, source),
    };
    let external = is_http_source(body);
    let (full_url, image_url) = if external {
        (body.to_owned(), body.to_owned())
    } else if matches!(entry.image(), GalleryEntrySource::Inert(_))
        && (body.contains("://") || body.contains(':'))
    {
        return None;
    } else {
        let info = ctx.info();
        let site = info.site.as_ref();
        if body.contains('/') {
            let stripped = body.strip_prefix('/').unwrap_or(body);
            let full_url = format!("https://{site}.wdfiles.com/local--files/{stripped}");
            let image_url = if size == "original" {
                full_url.clone()
            } else {
                format!(
                    "https://{site}.wdfiles.com/local--resized-images/{stripped}/{size}.jpg"
                )
            };
            (full_url, image_url)
        } else {
            let page = match info.category.as_deref() {
                Some(category) if category != "_default" => {
                    format!("{category}:{}", info.page)
                }
                _ => info.page.to_string(),
            };
            let full_url =
                format!("https://{site}.wdfiles.com/local--files/{page}/{body}");
            let image_url = if size == "original" {
                full_url.clone()
            } else {
                format!(
                    "https://{site}.wdfiles.com/local--resized-images/{page}/{body}/{size}.jpg"
                )
            };
            (full_url, image_url)
        }
    };

    let (href, target_blank) = if external {
        (full_url, star)
    } else {
        match entry_argument(entry, "link") {
            Some(link) => {
                let (link_star, link_body) = match link.strip_prefix('*') {
                    Some(rest) => (true, rest),
                    None => (false, link),
                };
                (link_body.to_owned(), star || link_star)
            }
            None => (full_url, star),
        }
    };
    let href = {
        let probe = href.trim_start().to_ascii_lowercase();
        if probe.starts_with("javascript:")
            || probe.starts_with("vbscript:")
            || probe.starts_with("data:")
        {
            "#".to_owned()
        } else {
            href
        }
    };

    Some(ResolvedGalleryEntry {
        href,
        target_blank,
        image_url,
        alt: entry_argument(entry, "alt").unwrap_or_default().to_owned(),
    })
}

fn render_wikidot_gallery(
    ctx: &mut HtmlContext,
    gallery: &Gallery<'_>,
    entries: &[GalleryEntry<'_>],
) {
    let size = match gallery_argument(gallery, "size") {
        Some("small") => "small",
        Some("medium") => "medium",
        Some("square") => "square",
        Some("original") => "original",
        _ => "thumbnail",
    };
    let items: Vec<ResolvedGalleryEntry> = entries
        .iter()
        .filter_map(|entry| resolve_wikidot_entry(ctx, entry, size))
        .collect();
    let box_id = ctx.random().generate_wikidot_gallery_id();
    let item_class = format!("gallery-item {size}");
    let image_class = format!("gallery-image-size-{size}");

    ctx.html()
        .div()
        .attr(attr!(
            "class" => "gallery-box",
            "id" => &box_id,
        ))
        .inner(|ctx| {
            for item in &items {
                ctx.push_raw_str("\n");
                ctx.html()
                    .div()
                    .attr(attr!("class" => &item_class))
                    .inner(|ctx| {
                        ctx.push_raw_str("\n<table>\n<tr>\n<td>");
                        let render_img = |ctx: &mut HtmlContext| {
                            let mut img = ctx.html().img();
                            img.attr_quoted("src", &item.image_url);
                            img.attr_quoted("alt", &item.alt);
                            img.attr_quoted("class", &image_class);
                        };
                        {
                            let mut anchor = ctx.html().a();
                            anchor.attr_quoted("href", &item.href);
                            if item.target_blank {
                                anchor.attr_quoted("target", "_blank");
                            } else {
                                anchor.attr_quoted("class", "with-lb");
                            }
                            anchor.inner(render_img);
                        }
                        ctx.push_raw_str("</td>\n</tr>\n</table>\n");
                    });
            }
            ctx.push_raw_str("\n");
        });

    ctx.push_raw_str("\n<script type=\"text/javascript\" src=\"https://d3g0gp89917ko0.cloudfront.net/v--1e049c54eb7c/common--javascript/lightbox-jquery.js\"></script>\n<script type=\"text/javascript\">\n//<![CDATA[\n\njQuery(function(){\njQuery('#");
    ctx.push_raw_str(&box_id);
    ctx.push_raw_str(" a.with-lb').lightBox();    \n});         \n//]]>\n</script>");
}
