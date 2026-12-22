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
use std::borrow::Cow;

pub fn render_gallery(ctx: &mut HtmlContext, gallery: &Gallery<'_>) {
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

fn wikidot_entry_argument<'a>(
    entry: &'a GalleryEntry<'_>,
    name: &str,
) -> Option<Cow<'a, str>> {
    if let Some(value) = parse_wikidot_entry_argument(entry.source(), name) {
        return Some(value);
    }
    entry
        .arguments()
        .iter()
        .rev()
        .find(|argument| argument.name() == name)
        .map(|argument| Cow::Borrowed(argument.value()))
}

fn parse_wikidot_entry_argument<'a>(line: &'a str, target: &str) -> Option<Cow<'a, str>> {
    let tail = line.strip_prefix(": ")?.trim_start_matches([' ', '\t']);
    let (_, rest) = crate::tree::split_gallery_entry_source(tail)?;

    let bytes = rest.as_bytes();
    let mut cursor = 0;
    let mut found = None;
    while cursor < bytes.len() {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if cursor == bytes.len() {
            break;
        }
        let key_start = cursor;
        while bytes.get(cursor).is_some_and(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
        }) {
            cursor += 1;
        }
        if cursor == key_start {
            break;
        }
        let key = &rest[key_start..cursor];
        while bytes
            .get(cursor)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'=') {
            break;
        }
        cursor += 1;
        while bytes
            .get(cursor)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            cursor += 1;
        }
        let value = match bytes.get(cursor).copied() {
            Some(quote @ (b'\'' | b'"')) => {
                cursor += 1;
                let content_start = cursor;
                let mut has_escape = false;
                while cursor < bytes.len() {
                    if bytes[cursor] == b'\\' && bytes.get(cursor + 1) == Some(&quote) {
                        has_escape = true;
                        cursor += 2;
                        continue;
                    }
                    if bytes[cursor] == quote {
                        break;
                    }
                    cursor += 1;
                }
                if bytes.get(cursor) != Some(&quote) {
                    break;
                }
                let raw = &rest[content_start..cursor];
                cursor += 1;
                if has_escape {
                    let needle = if quote == b'"' { "\\\"" } else { "\\'" };
                    let replacement = if quote == b'"' { "\"" } else { "'" };
                    Cow::Owned(raw.replace(needle, replacement))
                } else {
                    Cow::Borrowed(raw)
                }
            }
            Some(_) => {
                let content_start = cursor;
                while bytes
                    .get(cursor)
                    .is_some_and(|byte| !byte.is_ascii_whitespace())
                {
                    cursor += 1;
                }
                Cow::Borrowed(&rest[content_start..cursor])
            }
            None => break,
        };
        if key == target {
            found = Some(value);
        }
    }
    found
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
) -> Option<ResolvedGalleryEntry> {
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

    let (href, target_blank) = if external {
        (full_url, star)
    } else {
        match wikidot_entry_argument(entry, "link") {
            Some(ref link) => {
                let (link_star, link_body) = match link.strip_prefix('*') {
                    Some(rest) => (true, rest),
                    None => (false, link.as_ref()),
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
            wikidot_gallery_uri_attr(&href)
        }
    };
    let image_url = wikidot_gallery_uri_attr(&image_url);

    Some(ResolvedGalleryEntry {
        href,
        target_blank,
        image_url,
        alt: wikidot_entry_argument(entry, "alt")
            .map(Cow::into_owned)
            .unwrap_or_default(),
    })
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
    let size = match gallery_argument(gallery, "size") {
        Some("small") => "small",
        Some("medium") => "medium",
        Some("square") => "square",
        Some("original") => "original",
        _ => "thumbnail",
    };
    let attached = matches!(gallery.selection(), GallerySelection::CurrentPageFiles);
    let items: Vec<ResolvedGalleryEntry> = if attached {
        use crate::tree::ImageSize;
        let display = ImageSize::parse_wikidot(size).unwrap_or(ImageSize::Medium);
        ctx.current_page_images()
            .unwrap_or_default()
            .iter()
            .filter_map(|file| {
                let resized = |size| {
                    ctx.handle()
                        .get_implicit_attachment_image_links(
                            file,
                            None,
                            size,
                            ctx.info(),
                            ctx.settings(),
                        )
                        .map(|(url, _)| url)
                };
                Some(ResolvedGalleryEntry {
                    href: resized(ImageSize::Medium)?,
                    target_blank: false,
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
            for item in &items {
                ctx.push_raw_str("\n");
                ctx.html()
                    .div()
                    .attr(attr!("class" => &item_class))
                    .inner(|ctx| {
                        ctx.push_raw_str("\n<table>\n<tr>\n<td>");
                        ctx.push_raw_str("<a href=\"");
                        ctx.push_escaped_wikidot_attribute(&item.href);
                        if attached {
                            ctx.push_raw_str("\">");
                        } else if item.target_blank {
                            ctx.push_raw_str("\" target=\"_blank\">");
                        } else {
                            ctx.push_raw_str("\" class=\"with-lb\">");
                        }
                        ctx.push_raw_str("<img src=\"");
                        ctx.push_escaped_wikidot_attribute(&item.image_url);
                        ctx.push_raw_str("\" alt=\"");
                        ctx.push_escaped_wikidot_attribute(&item.alt);
                        if !attached {
                            ctx.push_raw_str("\" class=\"");
                            ctx.push_raw_str(&image_class);
                        }
                        ctx.push_raw_str("\" /></a>");
                        ctx.push_raw_str("</td>\n</tr>\n</table>\n");
                    });
            }
            ctx.push_raw_str("\n");
        });

    if !matches!(
        gallery_argument(gallery, "viewer"),
        Some("no") | Some("false")
    ) {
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

    #[test]
    fn gallery_entry_argument_parser_edges_and_size_rendering() {
        assert_eq!(
            parse_wikidot_entry_argument(": image.png alt='x'", "alt").as_deref(),
            Some("x")
        );
        assert_eq!(
            parse_wikidot_entry_argument(": image.png alt='x'   ", "alt").as_deref(),
            Some("x")
        );
        assert_eq!(
            parse_wikidot_entry_argument(": image.png alt ='x'", "alt").as_deref(),
            Some("x")
        );
        assert_eq!(
            parse_wikidot_entry_argument(": image.png alt= 'x'", "alt").as_deref(),
            Some("x")
        );
        assert_eq!(
            parse_wikidot_entry_argument(": image.png alt=", "alt"),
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
