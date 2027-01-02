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

struct GalleryItem {
    link: Option<GalleryLink>,
    image_url: String,
    alt: String,
}

struct GalleryLink {
    href: String,
    target_blank: bool,
}

pub fn render_gallery(ctx: &mut HtmlContext, gallery: &Gallery<'_>) {
    if let Some(html) =
        ctx.resource_policy()
            .render_gallery(gallery, ctx.info(), ctx.settings())
    {
        ctx.push_raw_str(&html);
        return;
    }
    if let Some(items) =
        ctx.resource_policy()
            .resolve_gallery(gallery, ctx.info(), ctx.settings())
    {
        let items: Vec<_> = items
            .into_iter()
            .map(|item| GalleryItem {
                link: Some(GalleryLink {
                    href: item.href,
                    target_blank: item.target_blank,
                }),
                image_url: item.image_url,
                alt: item.alt,
            })
            .collect();
        render_gallery_items(ctx, gallery, &items);
        return;
    }
    if ctx.layout() == Layout::Wikidot
        && let GallerySelection::Explicit(entries) = gallery.selection()
    {
        render_wikidot_gallery(ctx, gallery, entries);
        return;
    }

    if ctx.layout() == Layout::Wikidot && ctx.current_page_images().is_some() {
        render_wikidot_gallery(ctx, gallery, &[]);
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

fn wikidot_gallery_uri_attr(uri: &str) -> String {
    if crate::tree::contains_wikidot_gallery_token(uri) {
        String::new()
    } else {
        normalize_wikidot_gallery_uri(uri)
    }
}

fn normalize_wikidot_gallery_uri(uri: &str) -> String {
    let mut collapsed = String::with_capacity(uri.len());
    let mut in_ws = false;
    for ch in uri.chars() {
        if matches!(ch, ' ' | '\t') {
            if !in_ws {
                collapsed.push_str("%20");
                in_ws = true;
            }
        } else {
            in_ws = false;
            collapsed.push(ch);
        }
    }
    crate::url::percent_encode_non_ascii(&collapsed).into_owned()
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
) -> Option<GalleryItem> {
    let source = unquoted_gallery_source(entry.image().source());
    let (star, body) = match source.strip_prefix('*') {
        Some(rest) => (true, rest),
        None => (false, source),
    };
    let external = is_http_source(body)
        || (body.contains("://")
            && !matches!(entry.image(), GalleryEntrySource::Inert(_)));
    let (full_url, image_url) = if external {
        (body.to_owned(), body.to_owned())
    } else if matches!(entry.image(), GalleryEntrySource::Inert(_))
        && (body.contains("://") || body.contains(':'))
    {
        return None;
    } else {
        let info = ctx.info();
        if body.contains('/') {
            let stripped = body.strip_prefix('/').unwrap_or(body);
            let full_url = format!("/local--files/{stripped}");
            let image_url = if size == "original" {
                full_url.clone()
            } else {
                format!("/local--resized-images/{stripped}/{size}.jpg")
            };
            (full_url, image_url)
        } else {
            let page = match info.category.as_deref() {
                Some(category) if category != "_default" => {
                    format!("{category}:{}", info.page)
                }
                _ => info.page.to_string(),
            };
            let full_url = format!("/local--files/{page}/{body}");
            let image_url = if size == "original" {
                full_url.clone()
            } else {
                format!("/local--resized-images/{page}/{body}/{size}.jpg")
            };
            (full_url, image_url)
        }
    };

    let link = if !external && let Some(link) = entry.argument("link") {
        let link_body = link.strip_prefix('*');
        super::link::resolve_authored_url(ctx, link_body.unwrap_or(link)).map(|href| {
            GalleryLink {
                href: wikidot_gallery_href(&href),
                target_blank: star || link_body.is_some(),
            }
        })
    } else {
        Some(GalleryLink {
            href: wikidot_gallery_href(&full_url),
            target_blank: star,
        })
    };

    Some(GalleryItem {
        link,
        image_url: wikidot_gallery_uri_attr(&image_url),
        alt: entry.argument("alt").unwrap_or_default().to_owned(),
    })
}

fn wikidot_gallery_href(href: &str) -> String {
    let probe = href.trim_start().to_ascii_lowercase();
    if probe.starts_with("javascript:")
        || probe.starts_with("vbscript:")
        || probe.starts_with("data:")
    {
        "#".to_owned()
    } else {
        wikidot_gallery_uri_attr(href)
    }
}

fn render_wikidot_gallery(
    ctx: &mut HtmlContext,
    gallery: &Gallery<'_>,
    entries: &[GalleryEntry<'_>],
) {
    if entries
        .iter()
        .any(|entry| entry.image().source().contains("flickr:"))
    {
        ctx.push_raw_str(
            "<div class=\"error-block\">Error fetching flickr image (id: $s) info. The file does not exist, is private or other problem.</div>",
        );
        return;
    }
    let size = gallery_size(gallery);
    let attached = matches!(gallery.selection(), GallerySelection::CurrentPageFiles);
    let items: Vec<GalleryItem> = if attached {
        use crate::tree::ImageSize;
        let display = ImageSize::parse_wikidot(size).unwrap_or(ImageSize::Medium);
        ctx.current_page_images()
            .unwrap_or_default()
            .iter()
            .filter_map(|file| {
                let resized = |size| {
                    super::image::attachment_urls(ctx, file, None, Some(size))
                        .map(|(url, _)| url)
                };
                Some(GalleryItem {
                    link: Some(GalleryLink {
                        href: resized(ImageSize::Medium)?,
                        target_blank: false,
                    }),
                    image_url: resized(display)?,
                    alt: String::new(),
                })
            })
            .collect()
    } else {
        entries
            .iter()
            .filter_map(|entry| resolve_wikidot_entry(ctx, entry, size))
            .collect()
    };
    render_gallery_items(ctx, gallery, &items);
}

fn gallery_size(gallery: &Gallery<'_>) -> &'static str {
    match gallery.argument("size") {
        Some("small") => "small",
        Some("medium") => "medium",
        Some("square") => "square",
        Some("original") => "original",
        _ => "thumbnail",
    }
}

fn render_gallery_items(
    ctx: &mut HtmlContext,
    gallery: &Gallery<'_>,
    items: &[GalleryItem],
) {
    let size = gallery_size(gallery);
    let attached = matches!(gallery.selection(), GallerySelection::CurrentPageFiles);
    if attached && items.is_empty() {
        ctx.push_raw_str(r#"<div class="error-block">Sorry, we couldn't find any images attached to this page.</div>"#);
        return;
    }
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
            for item in items {
                ctx.push_raw_str("\n");
                ctx.html()
                    .div()
                    .attr(attr!("class" => &item_class))
                    .inner(|ctx| {
                        ctx.push_raw_str("\n<table>\n<tr>\n<td>");
                        if let Some(link) = &item.link {
                            ctx.push_raw_str("<a href=\"");
                            ctx.push_escaped_wikidot_attribute(&link.href);
                            if attached {
                                ctx.push_raw_str("\">");
                            } else if link.target_blank {
                                ctx.push_raw_str("\" target=\"_blank\">");
                            } else {
                                ctx.push_raw_str("\" class=\"with-lb\">");
                            }
                        }
                        ctx.push_raw_str("<img src=\"");
                        ctx.push_escaped_wikidot_attribute(&item.image_url);
                        ctx.push_raw_str("\" alt=\"");
                        ctx.push_escaped_wikidot_attribute(&item.alt);
                        if !attached {
                            ctx.push_raw_str("\" class=\"");
                            ctx.push_raw_str(&image_class);
                        }
                        ctx.push_raw_str("\" />");
                        if item.link.is_some() {
                            ctx.push_raw_str("</a>");
                        }
                        ctx.push_raw_str("</td>\n</tr>\n</table>\n");
                    });
            }
            ctx.push_raw_str("\n");
        });

    if !matches!(gallery.argument("viewer"), Some("no") | Some("false")) {
        ctx.push_raw_str(
            "\n<script type=\"text/javascript\" src=\"https://d3g0gp89917ko0.cloudfront.net/v--1e049c54eb7c/common--javascript/lightbox-jquery.js\"></script>\n<script type=\"text/javascript\">\n//<![CDATA[\n\njQuery(function(){\njQuery('#",
        );
        ctx.push_raw_str(&box_id);
        ctx.push_raw_str(if attached { " a" } else { " a.with-lb" });
        ctx.push_raw_str("').lightBox();    \n});         \n//]]>\n</script>");
    }
}

#[cfg(test)]
mod wave46_gallery_tests {
    use crate::data::{PageInfo, ScoreValue};
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::borrow::Cow;

    fn render_wikidot(page: &'static str, source: &str) -> String {
        let page_info = PageInfo {
            page: Cow::Borrowed(page),
            category: None,
            site: Cow::Borrowed("sandbox-for-codex"),
            title: Cow::Borrowed("Test"),
            alt_title: None,
            score: ScoreValue::Integer(0),
            tags: Vec::new(),
            language: Cow::Borrowed("en"),
        };
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn issue_2765_case1_unowned_gallery_in_div_keeps_first_line_bare() {
        let html = render_wikidot(
            "w38-s8-15",
            "[[div]][[gallery]]\n: a.jpg\n[[/gallery]][[/div]]",
        );
        assert_eq!(
            html,
            "[[div]][[gallery]]<br />\n<p>[[/gallery]][[/div]]</p>"
        );
    }

    #[test]
    fn issue_2765_case2_explicit_gallery_uses_relative_local_urls_and_xhtml_img() {
        let html = render_wikidot("w38-s8-16", "[[gallery]]\n: a.jpg\n[[/gallery]]");
        assert!(
            html.contains(
                "<a href=\"/local--files/w38-s8-16/a.jpg\" class=\"with-lb\"><img src=\"/local--resized-images/w38-s8-16/a.jpg/thumbnail.jpg\" alt=\"\" class=\"gallery-image-size-thumbnail\" /></a>"
            ),
            "{html}"
        );
        assert!(!html.contains("wdfiles.com"), "{html}");
    }

    #[test]
    fn refcorr128_i204_viewer_false_omits_scripts_and_keeps_with_lb() {
        let html = render_wikidot(
            "i204",
            "[[gallery viewer=\"false\"]]\n: https://example.com/a.png alt=\"NoViewer\"\n[[/gallery]]",
        );
        assert!(
            html.contains(
                "<a href=\"https://example.com/a.png\" class=\"with-lb\"><img src=\"https://example.com/a.png\" alt=\"NoViewer\" class=\"gallery-image-size-thumbnail\" /></a>"
            ),
            "{html}"
        );
        assert!(!html.contains("<script"), "{html}");

        for source in [
            "[[gallery viewer=\"0\"]]\n: https://example.com/a.png alt=\"ZeroViewer\"\n[[/gallery]]",
            "[[gallery order=\"nameDesc\"]]\n: https://example.com/a.png alt=\"Ordered\"\n[[/gallery]]",
            "[[gallery size=\"small\"]]\n: https://example.com/a.png alt=\"Alt A\"\n[[/gallery]]",
        ] {
            let with_scripts = render_wikidot("i204-ctrl", source);
            assert!(
                with_scripts.contains("lightbox-jquery.js"),
                "{with_scripts}"
            );
            assert!(with_scripts.contains(".lightBox();"), "{with_scripts}");
        }
    }

    #[test]
    fn viewer_no_and_false_omit_lightbox_scripts_and_keep_with_lb() {
        for viewer in ["no", "false"] {
            let source = format!(
                "[[gallery viewer=\"{viewer}\"]]\n: https://example.com/a.png alt=\"NoViewer\"\n[[/gallery]]"
            );
            let html = render_wikidot("i204", &source);
            assert!(
                html.contains(
                    "<a href=\"https://example.com/a.png\" class=\"with-lb\"><img src=\"https://example.com/a.png\" alt=\"NoViewer\" class=\"gallery-image-size-thumbnail\" /></a>"
                ),
                "{viewer}: {html}"
            );
            assert!(!html.contains("<script"), "{viewer}: {html}");
        }
        for viewer in ["yes", "true", "0"] {
            let source = format!(
                "[[gallery viewer=\"{viewer}\"]]\n: https://example.com/a.png alt=\"Viewer\"\n[[/gallery]]"
            );
            let html = render_wikidot("i204-ctrl", &source);
            assert!(html.contains("lightbox-jquery.js"), "{viewer}: {html}");
            assert!(html.contains(".lightBox();"), "{viewer}: {html}");
        }
    }

    #[test]
    fn refcorr132_i217_gallery_attribute_escaping_and_uri_normalization() {
        let html = render_wikidot(
            "i217-query",
            "[[gallery]]\n: p/a.png link=\"https://example.com/?a=1&b=2\"\n[[/gallery]]",
        );
        assert!(
            html.contains("href=\"https://example.com/?a=1&amp;b=2\""),
            "{html}"
        );

        let html = render_wikidot(
            "i217-unicode",
            "[[gallery]]\n: p/a.png link=\"https://example.com/日本語?q=1&r=2\"\n[[/gallery]]",
        );
        assert!(
            html.contains(
                "href=\"https://example.com/%E6%97%A5%E6%9C%AC%E8%AA%9E?q=1&amp;r=2\""
            ),
            "{html}"
        );

        let html = render_wikidot(
            "i217-tab-scheme",
            "[[gallery]]\n: p/a.png link=\"java\tscript:alert(1)\"\n[[/gallery]]",
        );
        assert!(html.contains("href=\"java%20script:alert(1)\""), "{html}");

        let html = render_wikidot(
            "i217-escaped-quotes",
            "[[gallery]]\n: p/a.png link=\"a&b\\\"c<d>\"\n[[/gallery]]",
        );
        assert!(html.contains("href=\"a&amp;b&quot;c&lt;d&gt;\""), "{html}");

        let html = render_wikidot(
            "i217-local-amp",
            "[[gallery]]\n: p/g&h.png alt=\"g\"\n[[/gallery]]",
        );
        assert!(
            html.contains("href=\"/local--files/p/g&amp;h.png\""),
            "{html}"
        );
        assert!(
            html.contains("src=\"/local--resized-images/p/g&amp;h.png/thumbnail.jpg\""),
            "{html}"
        );

        let html = render_wikidot(
            "i217-ext-alt",
            "[[gallery]]\n: https://example.com/a.png?x=1&y=2 alt=\"A & B \\\"C\\\" 'D' <E>\"\n[[/gallery]]",
        );
        assert!(
            html.contains("href=\"https://example.com/a.png?x=1&amp;y=2\""),
            "{html}"
        );
        assert!(
            html.contains("src=\"https://example.com/a.png?x=1&amp;y=2\""),
            "{html}"
        );
        assert!(
            html.contains("alt=\"A &amp; B &quot;C&quot; 'D' &lt;E&gt;\""),
            "{html}"
        );

        let html = render_wikidot(
            "i217-js-ctrl",
            "[[gallery]]\n: p/a.png link=\"javascript:alert(1)\"\n[[/gallery]]",
        );
        assert!(html.contains("href=\"#\""), "{html}");
        assert!(!html.contains("javascript:"), "{html}");

        let html = render_wikidot(
            "i217-newtab-ctrl",
            "[[gallery]]\n: *p/a.png alt=\"NewTab\"\n[[/gallery]]",
        );
        assert!(
            html.contains("href=\"/local--files/p/a.png\" target=\"_blank\""),
            "{html}"
        );
        assert!(!html.contains("class=\"with-lb\""), "{html}");
    }

    #[test]
    fn refcorr369_gal_flickr_emits_error_block() {
        let expected = "<div class=\"error-block\">Error fetching flickr image (id: $s) info. The file does not exist, is private or other problem.</div>";
        assert_eq!(
            render_wikidot(
                "wpr-p7r32-04",
                "[[gallery size=\"original\"]]\n: flickr:999999999999\n: flickr:notanid\n[[/gallery]]",
            ),
            expected,
        );
        assert_eq!(
            render_wikidot(
                "wpr-p7r32-04-mixed",
                "[[gallery viewer=\"false\"]]\n: a.png\n: *flickr:123\n[[/gallery]]",
            ),
            expected,
        );
        assert_eq!(
            render_wikidot(
                "wpr-p7r32-04-http",
                "[[gallery viewer=\"false\"]]\n: https://example.com/flickr:1\n[[/gallery]]",
            ),
            expected,
        );
        let non_flickr = render_wikidot(
            "wpr-p7r32-04-case",
            "[[gallery viewer=\"false\"]]\n: FLICKR:123\n[[/gallery]]",
        );
        assert!(non_flickr.contains("class=\"gallery-box\""), "{non_flickr}");
        assert!(
            !non_flickr.contains("Error fetching flickr"),
            "{non_flickr}"
        );
    }
}

#[cfg(test)]
mod targeted_gallery_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::parse_gallery_entry;

    #[test]
    fn gallery_entry_argument_parser_edges_and_size_rendering() {
        for source in [
            ": image.png alt='x'",
            ": image.png alt='x'   ",
            ": image.png alt ='x'",
            ": image.png alt= 'x'",
        ] {
            let entry = parse_gallery_entry(source).unwrap();
            assert_eq!(entry.argument("alt"), Some("x"));
        }
        assert_eq!(
            parse_gallery_entry(": image.png alt=")
                .unwrap()
                .argument("alt"),
            None
        );
        assert_eq!(unquoted_gallery_source("\"quoted.png\""), "quoted.png");
        assert_eq!(unquoted_gallery_source("'quoted.png'"), "quoted.png");
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for size in ["medium", "square"] {
            let source = format!(
                "[[gallery size=\"{size}\"]]\n: https://example.com/a.png\n[[/gallery]]"
            );
            let mut preprocessed = source.clone();
            crate::preprocess_for_layout(&mut preprocessed, Layout::Wikidot);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            let output = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(!output.is_empty(), "{size}: {output}");
        }
    }
}
