/*
 * render/html/element/link.rs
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

use super::container::resource::InlineResources;
use super::prelude::*;
use crate::render::{ResourceUrl, UrlPolicyOutcome};
use crate::tree::{
    AnchorTarget, AttributeMap, Container, ContainerType, Element, LinkLabel,
    LinkLocation, LinkType,
};
use crate::url::{
    HrefKind, classify_href, is_mailto_url, normalize_link, percent_encode_non_ascii,
};
use std::borrow::Cow;

pub fn render_anchor(
    ctx: &mut HtmlContext,
    elements: &[Element],
    attributes: &AttributeMap,
    target: Option<AnchorTarget>,
) {
    let resources = InlineResources::plan(ctx, elements);
    if !resources.suppressed() {
        render_anchor_with(ctx, &resources, attributes, target);
    }
}

pub(super) fn render_anchor_with(
    ctx: &mut HtmlContext,
    resources: &InlineResources<'_>,
    attributes: &AttributeMap,
    target: Option<AnchorTarget>,
) {
    debug!("Rendering anchor");

    let layout = ctx.layout();
    if layout == Layout::Wikidot {
        render_wikidot_anchor(ctx, resources, attributes, target);
        return;
    }

    let mut updated = None;
    if let Some(href) = attributes.get().get("href") {
        let resolved = resolve_authored_url(ctx, href);
        if resolved.as_deref() != Some(href.as_ref()) {
            let mut map = attributes.clone();
            match resolved {
                Some(url) => {
                    map.insert("href", url);
                }
                None => {
                    map.remove("href");
                }
            }
            updated = Some(map);
        }
    }
    let attributes = updated.as_ref().unwrap_or(attributes);

    let target_value = match target {
        Some(target) => target.html_attr(),
        None => "",
    };
    let opens_new_tab = target == Some(AnchorTarget::NewTab);

    ctx.html()
        .a()
        .attr(attr!(
            "class" => "wj-anchor",
            "target" => target_value; if target.is_some(),
            "rel" => "noopener noreferrer"; if opens_new_tab;;
            attributes,
        ))
        .inner(|ctx| resources.render_all(ctx, false));
}

pub(super) fn render_wikidot_paragraph_anchor_iframe(
    ctx: &mut HtmlContext,
    container: &Container,
) -> bool {
    if !ctx.layout().legacy() || container.ctype() != ContainerType::Paragraph {
        return false;
    }
    let [
        Element::Anchor {
            target,
            attributes,
            elements,
        },
    ] = container.elements()
    else {
        return false;
    };
    let [
        Element::Iframe {
            url,
            attributes: iframe_attributes,
            source,
        },
    ] = elements.as_slice()
    else {
        return false;
    };
    let iframe =
        super::iframe::iframe_resource(url, source.as_deref(), iframe_attributes);
    let outcome = super::iframe::iframe_disposition(ctx, iframe);
    if outcome != crate::render::EmbedPolicyOutcome::Default {
        super::embed::render_embed_override(ctx, outcome);
        return true;
    }
    let target = *target;
    let href = wikidot_anchor_href(ctx, attributes);
    let mut paragraph = ctx.html().tag("p");
    paragraph.omit_close();
    paragraph.inner(|ctx| {
        let mut anchor = ctx.html().a();
        write_wikidot_anchor_attributes(&mut anchor, attributes, target, href.as_deref());
        anchor.omit_close();
        anchor.inner(|ctx| {
            super::iframe::write_legacy_iframe(ctx, iframe, true, &[]);
            let mut reopened = ctx.html().a();
            write_wikidot_anchor_attributes(
                &mut reopened,
                attributes,
                target,
                href.as_deref(),
            );
        });
    });
    true
}

/// A paragraph whose first element is an anchor holding an `[[html]]` block.
/// Live splits the anchor at the block: any anchor content before the block
/// forms its own closed paragraph, and from the block on the anchor folds
/// into the html-block iframe -- the iframe stays open, the anchor reopens
/// inside it around the remaining anchor content, and neither the outer
/// anchor nor the paragraph is closed. Pinned by the REFCORR432 live capture
/// in `test/html/anchor-scope-own-line-block`.
pub(super) fn render_wikidot_paragraph_anchor_html(
    ctx: &mut HtmlContext,
    container: &Container,
) -> bool {
    if !ctx.layout().legacy() || container.ctype() != ContainerType::Paragraph {
        return false;
    }
    let Some((first, rest)) = container.elements().split_first() else {
        return false;
    };
    let Element::Anchor {
        target,
        attributes,
        elements,
    } = first
    else {
        return false;
    };
    let Some((html_index, html_contents, html_attributes, html_block_index)) = elements
        .iter()
        .enumerate()
        .find_map(|(index, element)| match element {
            Element::Html {
                contents,
                attributes,
                index: block_index,
            } => Some((index, contents, attributes, *block_index)),
            _ => None,
        })
    else {
        return false;
    };
    let (pre, from_html) = elements.split_at(html_index);
    let href = wikidot_anchor_href(ctx, attributes);
    let Some(output) =
        super::iframe::html_frame(ctx, html_contents, html_attributes, html_block_index)
    else {
        ctx.html().tag("p").inner(|ctx| {
            let mut anchor = ctx.html().a();
            write_wikidot_anchor_attributes(
                &mut anchor,
                attributes,
                *target,
                href.as_deref(),
            );
            anchor.inner(|ctx| {
                super::render_elements(ctx, pre);
                super::iframe::render_wikidot_iframe_tail(ctx, &from_html[1..]);
            });
            drop(anchor);
            super::render_elements(ctx, rest);
        });
        return true;
    };
    let tail = &from_html[1..];
    let target = *target;

    if !pre.is_empty() {
        // The line break that separated the last pre-block line from the
        // `[[html]]` line is the block boundary, not content: live drops it.
        let pre = match pre.split_last() {
            Some((Element::LineBreak | Element::LineBreaks(_), rest)) => rest,
            _ => pre,
        };
        let pre_paragraph = Container::new(
            ContainerType::Paragraph,
            vec![Element::Anchor {
                target,
                attributes: attributes.clone(),
                elements: Box::new(pre.to_vec()),
            }],
            container.attributes().clone(),
        );
        super::render_container(ctx, &pre_paragraph);
    }

    let mut paragraph = ctx.html().tag("p");
    paragraph.omit_close();
    paragraph.inner(|ctx| {
        {
            let mut anchor = ctx.html().a();
            write_wikidot_anchor_attributes(
                &mut anchor,
                attributes,
                target,
                href.as_deref(),
            );
            anchor.omit_close();
            anchor.inner(|ctx| {
                super::iframe::render_html_iframe_open(ctx, &output, html_attributes);
                let mut inner = ctx.html().a();
                write_wikidot_anchor_attributes(
                    &mut inner,
                    attributes,
                    target,
                    href.as_deref(),
                );
                inner.inner(|ctx| {
                    super::iframe::render_wikidot_iframe_tail(ctx, tail);
                });
            });
        }
        super::render_elements(ctx, rest);
    });
    true
}

fn render_wikidot_anchor(
    ctx: &mut HtmlContext,
    resources: &InlineResources<'_>,
    attributes: &AttributeMap,
    target: Option<AnchorTarget>,
) {
    let elements = resources.elements;
    let href = wikidot_anchor_href(ctx, attributes);
    if let Some((index, (user, show_avatar))) =
        elements.iter().enumerate().find_map(|(index, element)| {
            super::user::wikidot_anchor_user(ctx, element).map(|user| (index, user))
        })
    {
        {
            let mut tag = ctx.html().a();
            write_wikidot_anchor_attributes(
                &mut tag,
                attributes,
                target,
                href.as_deref(),
            );
            tag.inner(|ctx| {
                resources.render(ctx, 0..index, true);
            });
        }
        super::user::render_wikidot_user_anchors(ctx, &user, show_avatar);
        resources.render(ctx, index + 1..elements.len(), false);
        return;
    }

    let mut tag = ctx.html().a();
    write_wikidot_anchor_attributes(&mut tag, attributes, target, href.as_deref());
    tag.inner(|ctx| {
        if attributes
            .get()
            .contains_key(crate::tree::WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_MARKER)
        {
            ctx.push_raw_str("</div></div><br />\n");
        }
        resources.render_all(ctx, true);
    });
}

fn render_wikidot_toc_label(ctx: &mut HtmlContext, text: &str) {
    for (index, part) in text
        .split(crate::tree::WIKIDOT_TOC_COLLAPSIBLE_NBSP_MARKER)
        .enumerate()
    {
        if index > 0 {
            ctx.push_raw_str("&nbsp;");
        }
        ctx.push_escaped_text(part);
    }
}

fn write_wikidot_anchor_attributes(
    tag: &mut super::super::builder::HtmlBuilderTag<'_, '_, '_, '_, '_>,
    attributes: &AttributeMap<'_>,
    target: Option<AnchorTarget>,
    href: Option<&str>,
) {
    let map = attributes.get();

    let internal_marker = |key: &str| key.starts_with("data-ftml-");

    for key in ["id", "class", "style", "role", "type"] {
        if let Some(value) = map.get(key) {
            tag.attr_quoted(key, value);
        } else if let Some(names) =
            map.get(crate::tree::WIKIDOT_EMPTY_VALUE_ATTRIBUTE_MARKER)
            && names.split(' ').any(|name| name == key)
        {
            tag.attr_quoted(key, "");
        }
    }

    let mut ordered = Vec::new();
    for key in attributes.ordered_keys() {
        if key.starts_with("data-")
            && !internal_marker(key)
            && let Some(value) = map.get(key.as_ref())
        {
            tag.attr_quoted(key, value);
            ordered.push(key.as_ref());
        }
    }
    for (key, value) in map {
        if key.starts_with("data-")
            && !internal_marker(key)
            && !ordered.contains(&key.as_ref())
        {
            tag.attr_quoted(key, value);
        }
    }

    if let Some(href) = href {
        tag.attr_quoted("href", href);
    }

    let target = map
        .get("target")
        .map(Cow::as_ref)
        .or_else(|| target.map(|target| target.html_attr()));
    if let Some(value) = target {
        tag.attr_quoted("target", value);
    }
}

pub fn render_anchor_target(ctx: &mut HtmlContext, target: &str) {
    debug!("Rendering anchor target");

    match ctx.layout() {
        Layout::Wikidot => {
            ctx.html().a().attr(attr!("name" => target));
        }
        Layout::Wikijump => {
            ctx.html().a().attr(attr!(
                "class" => "wj-anchor-target",
                "id" => target,
            ));
        }
    }
}

fn wikidot_freelink_escape_suffix(url: &str) -> Cow<'_, str> {
    let Some(hash) = url.find('#') else {
        return Cow::Borrowed(url);
    };
    let suffix = &url[hash..];
    if !suffix
        .bytes()
        .any(|byte| matches!(byte, b'&' | b'"' | b'<' | b'>'))
    {
        return Cow::Borrowed(url);
    }
    let mut out = String::with_capacity(url.len() + 8);
    out.push_str(&url[..hash]);
    for ch in suffix.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    Cow::Owned(out)
}

fn push_wikidot_interwiki_href(ctx: &mut HtmlContext, url: &str) {
    // Live Wikidot interpolates interwiki hrefs without HTML-escaping `&`,
    // matching Text_Wiki_Render_Xhtml_Interwiki.
    for ch in url.chars() {
        match ch {
            '"' => ctx.push_raw_str("&quot;"),
            '<' => ctx.push_raw_str("&lt;"),
            '>' => ctx.push_raw_str("&gt;"),
            _ => ctx.push_raw(ch),
        }
    }
}

pub(super) fn link_url_policy(
    ctx: &HtmlContext,
    link: &LinkLocation<'_>,
    kind: LinkType,
) -> UrlPolicyOutcome {
    ctx.resource_policy().resolve_url(
        ResourceUrl::Link {
            location: link,
            kind,
        },
        ctx.info(),
        ctx.settings(),
    )
}

fn mailto_disabled(ctx: &HtmlContext, url: &str) -> bool {
    is_mailto_url(url) && !ctx.resource_policy().mailto_enabled()
}

fn wikidot_anchor_href<'a>(
    ctx: &HtmlContext,
    attributes: &'a AttributeMap,
) -> Option<Cow<'a, str>> {
    match attributes.get().get("href") {
        Some(href) => resolve_authored_url(ctx, href),
        None => Some(Cow::Borrowed("")),
    }
}

pub(super) fn resolve_authored_url<'a>(
    ctx: &HtmlContext,
    href: &'a str,
) -> Option<Cow<'a, str>> {
    let link = LinkLocation::Url(Cow::Borrowed(href));
    resolve_authored_link(ctx, &link, || Cow::Borrowed(href))
}

fn resolve_authored_link<'a>(
    ctx: &HtmlContext,
    link: &LinkLocation,
    default: impl FnOnce() -> Cow<'a, str>,
) -> Option<Cow<'a, str>> {
    let outcome = link_url_policy(ctx, link, link.link_type());
    if matches!(link, LinkLocation::Url(url) if mailto_disabled(ctx, url)) {
        return None;
    }
    match outcome {
        UrlPolicyOutcome::Default => Some(default()),
        UrlPolicyOutcome::Deny => None,
        UrlPolicyOutcome::Replace(url) if mailto_disabled(ctx, &url) => None,
        UrlPolicyOutcome::Replace(url) => Some(Cow::Owned(url)),
    }
}

pub(super) fn image_link_url<'a>(
    ctx: &HtmlContext,
    link: &'a LinkLocation<'a>,
) -> Option<Cow<'a, str>> {
    resolve_authored_link(ctx, link, || match link {
        LinkLocation::Url(url) if ctx.layout().legacy() && is_mailto_url(url) => {
            Cow::Owned(format!("/{url}"))
        }
        _ => normalize_link(link, ctx.handle()),
    })
}

pub fn render_link(
    ctx: &mut HtmlContext,
    link: &LinkLocation,
    label: &LinkLabel,
    target: Option<AnchorTarget>,
    ltype: LinkType,
) {
    debug!("Rendering link '{:?}' (type {})", link, ltype.name());
    let layout = ctx.layout();
    let handle = ctx.handle();

    let policy = link_url_policy(ctx, link, ltype);
    let site = ctx.info().site.as_ref().to_string();
    if policy == UrlPolicyOutcome::Deny
        || matches!(link, LinkLocation::Url(url) if mailto_disabled(ctx, url))
        || matches!(&policy, UrlPolicyOutcome::Replace(url) if mailto_disabled(ctx, url))
        || (policy == UrlPolicyOutcome::Default && ltype == LinkType::Inert)
    {
        handle.get_link_label(&site, link, label, |text| ctx.push_escaped_text(text));
        return;
    }

    if ltype == LinkType::Freelink {
        ctx.add_freelink(link);
    } else if ltype != LinkType::Inert {
        ctx.add_link(link);
    }

    let normalized_url = match (policy, layout, ltype, link) {
        (UrlPolicyOutcome::Replace(url), _, _, _) => Cow::Owned(url),
        (_, _, _, LinkLocation::Url(url))
            if url != "javascript:;" && crate::url::is_script_url(url) =>
        {
            Cow::Borrowed("#invalid-url")
        }
        (_, Layout::Wikidot, LinkType::Freelink, LinkLocation::Url(url)) => {
            match wikidot_freelink_escape_suffix(url) {
                Cow::Borrowed(escaped) => percent_encode_non_ascii(escaped),
                Cow::Owned(escaped) => {
                    Cow::Owned(percent_encode_non_ascii(&escaped).into_owned())
                }
            }
        }
        (_, _, LinkType::Freelink, LinkLocation::Url(url)) => {
            percent_encode_non_ascii(url)
        }
        _ => normalize_link(link, ctx.handle()),
    };
    let url = if (layout == Layout::Wikidot
        || matches!((label, link), (LinkLabel::Url, LinkLocation::Url(_))))
        && normalized_url.contains('\\')
    {
        Cow::Owned(normalized_url.replace('\\', "/"))
    } else {
        normalized_url
    };

    let target_value = match target {
        Some(target) => target.html_attr(),
        None => "",
    };
    let opens_new_tab =
        target == Some(AnchorTarget::NewTab) && layout == Layout::Wikijump;

    let titled;
    let label = match (label, link) {
        (LinkLabel::Title(_), LinkLocation::Page(page))
            if !page.page().is_empty() && ctx.page_exists(page) =>
        {
            match ctx
                .page_title(page)
                .filter(|title| !title.trim().is_empty())
            {
                Some(title) => {
                    titled = LinkLabel::Text(Cow::Owned(title));
                    &titled
                }
                None => label,
            }
        }
        _ => label,
    };

    macro_rules! write_a {
        ($attr:expr) => {{
            let mut tag = ctx.html().a();
            let attributes = $attr;
            if layout == Layout::Wikidot {
                tag.attr_wikidot(attributes);
            } else {
                tag.attr(attributes);
            }
            if let LinkLabel::TextPreservingNul(text) = label {
                tag.inner(|ctx| {
                    for (index, part) in text.split('\0').enumerate() {
                        if index > 0 {
                            ctx.push_raw('\0');
                        }
                        ctx.push_escaped_text(part);
                    }
                });
            } else if ltype == LinkType::TableOfContents
                && let LinkLabel::Text(text) = label
            {
                tag.inner(|ctx| render_wikidot_toc_label(ctx, text));
            } else {
                handle.get_link_label(&site, link, label, |label| {
                    tag.contents(label);
                });
            }
        }};
    }

    match layout {
        Layout::Wikidot => match link {
            LinkLocation::Url(_) => {
                if ltype == LinkType::Interwiki {
                    // Live renders a resolved interwiki link in a new window
                    // through an inline handler on the anchor, not a target,
                    // and leaves `&` raw in the interpolated href.
                    ctx.push_raw_str(r#"<a href=""#);
                    push_wikidot_interwiki_href(ctx, &url);
                    ctx.push_raw_str(
                        r#"" onclick="window.open(this.href, '_blank'); return false;""#,
                    );
                    if target.is_some() {
                        ctx.push_raw_str(r#" target=""#);
                        ctx.push_escaped_wikidot_attribute(target_value);
                        ctx.push_raw('"');
                    }
                    ctx.push_raw('>');
                    if let LinkLabel::TextPreservingNul(text) = label {
                        for (index, part) in text.split('\0').enumerate() {
                            if index > 0 {
                                ctx.push_raw('\0');
                            }
                            ctx.push_escaped_text(part);
                        }
                    } else {
                        handle.get_link_label(&site, link, label, |label| {
                            ctx.push_escaped_text(label);
                        });
                    }
                    ctx.push_raw_str("</a>");
                } else if ltype == LinkType::Freelink {
                    write_a!(attr!(
                        "target" => target_value; if target.is_some(),
                        "href" => &url,
                        "rel" => "noopener noreferrer"; if opens_new_tab,
                    ));
                } else {
                    write_a!(attr!(
                        "href" => &url,
                        "target" => target_value; if target.is_some(),
                        "rel" => "noopener noreferrer"; if opens_new_tab,
                    ));
                }
            }
            LinkLocation::Page(page) => {
                if ltype == LinkType::Freelink
                    || (!page.page().is_empty() && ctx.page_exists(page))
                {
                    write_a!(attr!(
                        "href" => &url,
                        "target" => target_value; if target.is_some(),
                        "rel" => "noopener noreferrer"; if opens_new_tab,
                    ));
                } else {
                    write_a!(attr!(
                        "class" => "newpage",
                        "href" => &url,
                        "target" => target_value; if target.is_some(),
                        "rel" => "noopener noreferrer"; if opens_new_tab,
                    ));
                }
            }
        },
        Layout::Wikijump => {
            let css_class = match link {
                LinkLocation::Url(_) if ltype == LinkType::Freelink => "wj-link-external",
                LinkLocation::Url(url) => match classify_href(url) {
                    HrefKind::NoOp | HrefKind::Invalid | HrefKind::Anchor => {
                        "wj-link-anchor"
                    }
                    HrefKind::External => "wj-link-external",
                    HrefKind::AbsolutePath | HrefKind::Relative => "wj-link-internal",
                },
                LinkLocation::Page(page) => {
                    if ctx.page_exists(page) {
                        "wj-link-internal"
                    } else {
                        "wj-link-internal wj-link-missing"
                    }
                }
            };

            let interwiki_class = if ltype == LinkType::Interwiki {
                " wj-link-interwiki"
            } else {
                ""
            };

            write_a!(attr!(
                "class" => "wj-link " css_class interwiki_class,
                "data-link-type" => ltype.name(),
                "href" => &url,
                "target" => target_value; if target.is_some(),
                "rel" => "noopener noreferrer"; if opens_new_tab,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::data::{PageInfo, PageRef, UserInfo};
    use crate::layout::Layout;
    use crate::render::html::HtmlRender;
    use crate::render::{
        HtmlBlockOutput, HtmlBlockResource, ModuleRenderer, PageExistenceResolver,
        Render, ResourcePolicyResolver, UserInfoResolver,
    };
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AnchorTarget, AttributeMap, Container, ContainerType, Element, LinkLabel,
        LinkLocation, LinkType, SyntaxTree,
    };

    struct SuppressHtml;

    impl PageExistenceResolver for SuppressHtml {
        fn page_exists(&self, _site: &str, _page: &str) -> bool {
            false
        }
    }

    impl UserInfoResolver for SuppressHtml {
        fn user_info(&self, _name: &str) -> Option<UserInfo<'static>> {
            None
        }
    }

    impl ModuleRenderer for SuppressHtml {}

    impl ResourcePolicyResolver for SuppressHtml {
        fn resolve_html_block(
            &self,
            _block: HtmlBlockResource<'_>,
            _info: &PageInfo<'_>,
            _settings: &WikitextSettings,
        ) -> HtmlBlockOutput {
            HtmlBlockOutput::Suppress
        }
    }

    #[test]
    fn wikijump_interwiki_links_include_interwiki_class() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![Element::Link {
                ltype: LinkType::Interwiki,
                link: Box::new(LinkLocation::Url(cow!("https://example.com/wiki"))),
                label: Box::new(LinkLabel::Text(cow!("Example Wiki"))),
                target: None,
            }],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(output.body.contains("wj-link-interwiki"));
        assert!(output.body.contains(r#"data-link-type="interwiki""#));
        assert!(output.body.contains(">Example Wiki</a>"));
    }

    #[test]
    fn link_anchor_html_suppression_keeps_both_surrounding_tails() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut attributes = AttributeMap::new();
        attributes.insert("href", cow!("/anchor"));
        let tree = SyntaxTree {
            elements: vec![
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![
                        Element::Anchor {
                            target: Some(AnchorTarget::NewTab),
                            attributes,
                            elements: Box::new(vec![
                                Element::Text(cow!("before")),
                                Element::Html {
                                    contents: Box::new(cow!("blocked html")),
                                    attributes: AttributeMap::new(),
                                    index: std::num::NonZeroUsize::new(1),
                                },
                                Element::Text(cow!("after")),
                            ]),
                        },
                        Element::Text(cow!("outside")),
                    ],
                    AttributeMap::new(),
                ))),
                Element::Link {
                    ltype: LinkType::Page,
                    link: Box::new(LinkLocation::Page(PageRef::page_only("missing"))),
                    label: Box::new(LinkLabel::Slug(cow!("missing"))),
                    target: None,
                },
                Element::User {
                    name: Box::new(cow!("missing-user")),
                    show_avatar: false,
                },
            ],
            ..SyntaxTree::default()
        };

        let output =
            HtmlRender.render_with_handle(&tree, &page_info, &settings, &SuppressHtml);

        assert!(output.body.contains(r#"href="/anchor""#), "{}", output.body);
        assert!(output.body.contains("beforeafter"), "{}", output.body);
        assert!(output.body.contains("outside"), "{}", output.body);
        assert!(!output.body.contains("blocked html"), "{}", output.body);
    }

    #[test]
    fn wikidot_link_href_keeps_literal_apostrophe() {
        let page_info = PageInfo::dummy();

        for (layout, expected) in [
            (Layout::Wikidot, r#"href="/dir/a'b""#),
            (Layout::Wikijump, r#"href="/dir/a&#39;b""#),
        ] {
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            let tree = SyntaxTree {
                elements: vec![Element::Link {
                    ltype: LinkType::Direct,
                    link: Box::new(LinkLocation::Url(cow!("/dir/a'b"))),
                    label: Box::new(LinkLabel::Text(cow!("Label"))),
                    target: None,
                }],
                ..SyntaxTree::default()
            };
            let output = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(output.contains(expected), "{layout:?}: {output}");
        }
    }

    #[test]
    fn wikidot_url_links_use_normalized_href() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![Element::Link {
                ltype: LinkType::Direct,
                link: Box::new(LinkLocation::Url(cow!("javascript:alert(1)"))),
                label: Box::new(LinkLabel::Text(cow!("click"))),
                target: None,
            }],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(output.body.contains(r##"href="#invalid-url""##));
        assert!(!output.body.contains("javascript:alert"));
        assert!(output.backlinks.external_links.is_empty());
        assert!(output.backlinks.internal_links.is_empty());
    }

    #[test]
    fn new_tab_link_rel_is_layout_specific() {
        let page_info = PageInfo::dummy();

        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            let tree = SyntaxTree {
                elements: vec![Element::Link {
                    ltype: LinkType::Direct,
                    link: Box::new(LinkLocation::Url(cow!("https://example.com/"))),
                    label: Box::new(LinkLabel::Text(cow!("example"))),
                    target: Some(AnchorTarget::NewTab),
                }],
                ..SyntaxTree::default()
            };
            let output = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(
                output.contains(r#"target="_blank""#),
                "{layout:?}: {output}"
            );
            assert_eq!(
                output.contains(r#"rel="noopener noreferrer""#),
                layout == Layout::Wikijump,
                "{layout:?}: {output}",
            );
        }
    }

    #[test]
    fn non_new_tab_targets_do_not_gain_a_rel_attribute() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for target in [None, Some(AnchorTarget::Same), Some(AnchorTarget::Parent)] {
            let tree = SyntaxTree {
                elements: vec![Element::Link {
                    ltype: LinkType::Direct,
                    link: Box::new(LinkLocation::Url(cow!("https://example.com/"))),
                    label: Box::new(LinkLabel::Text(cow!("example"))),
                    target,
                }],
                ..SyntaxTree::default()
            };
            let output = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(!output.contains(" rel="), "{target:?}: {output}");
        }
    }

    #[derive(Debug)]
    struct FixturePageExistence;

    impl PageExistenceResolver for FixturePageExistence {
        fn page_exists(&self, _site: &str, page: &str) -> bool {
            page == "present"
        }
    }

    fn page_link(page: &str) -> Element<'static> {
        Element::Link {
            ltype: LinkType::Page,
            link: Box::new(LinkLocation::Page(PageRef::page_only(page))),
            label: Box::new(LinkLabel::Slug(std::borrow::Cow::Owned(page.to_owned()))),
            target: None,
        }
    }

    #[test]
    fn wikidot_page_classes_follow_injected_page_existence() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![page_link("present"), page_link("missing-page")],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render_with_page_existence(
            &tree,
            &page_info,
            &settings,
            &FixturePageExistence,
        );

        assert_eq!(
            output.body,
            concat!(
                r#"<a href="/present">present</a>"#,
                r#"<a class="newpage" href="/missing-page">missing-page</a>"#,
            ),
        );
        assert!(!output.body.contains(r#"class="active""#));
    }

    #[test]
    fn wikijump_missing_page_class_still_uses_injected_page_existence() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![page_link("present"), page_link("missing-page")],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render_with_page_existence(
            &tree,
            &page_info,
            &settings,
            &FixturePageExistence,
        );

        assert!(
            output
                .body
                .contains(r#"class="wj-link wj-link-internal" data-link-type="page""#),
        );
        assert!(output.body.contains(
            r#"class="wj-link wj-link-internal wj-link-missing" data-link-type="page""#,
        ));
    }

    #[test]
    fn wikidot_starred_freelink_writes_target_before_href() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            (
                "[[[*https://example.com|x]]]",
                r#"<p><a target="_blank" href="https://example.com">x</a></p>"#,
            ),
            (
                "[*https://example.com x]",
                r#"<p><a href="https://example.com" target="_blank">x</a></p>"#,
            ),
            (
                r#"[[a href="/x" data-x_y="z" data-a.b="1" data-c:d="2"]]body[[/a]]"#,
                r#"<p><a data-x_y="z" data-a.b="1" data-c:d="2" href="/x">body</a></p>"#,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(html, expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_p4_and_p3_live_pinned_link_fixes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        // P4 live pin: https://sandbox-for-codex.wikidot.com/p4-link-typo-audit-20261208-135258-e80dd7fb
        // (page_id 1470238813, rev 0, revision_id 1548881473)
        // P3 live pin: https://sandbox-for-codex.wikidot.com/p3-parser-fn-audit-20261208-135303-82097556
        // (page_id 1470238816, rev 0, revision_id 1548881479)
        for (source, expected) in [
            // #2513 (P4 case-f01): external freelink #fragment and /#/route ampersands are double-encoded
            (
                "[[[https://example.com/a(b)?x=1&y=2#c&d|label|two]]] [[[https://example.com/a?x=1&y=2/#/r&s|lbl]]]",
                r#"<p><a href="https://example.com/a(b)?x=1&amp;y=2#c&amp;amp;d">label|two</a> <a href="https://example.com/a?x=1&amp;y=2/#/r&amp;amp;s">lbl</a></p>"#,
            ),
            // #2514 (P4 case-f05): leading-slash absolute freelink with /#/route stays direct
            (
                "[[[/Old:Page  Name/#/route|Abs]]] [[[/Old:Page/|]]]",
                r#"<p><a href="/Old:Page%20Name/#/route">Abs</a> <a href="/Old:Page/">old:page</a></p>"#,
            ),
            // #2515 (P4 case-i04): interwiki target ampersand stays raw in href
            (
                "[wikipedia.pl:Polska] [pl.wikipedia:Polska PL] [google:a+b&c=d Search]",
                r#"<p><a href="https://pl.wikipedia.org/wiki/Polska" onclick="window.open(this.href, '_blank'); return false;">Polska</a> <a href="https://pl.wikipedia.org/wiki/Polska" onclick="window.open(this.href, '_blank'); return false;">PL</a> <a href="https://www.google.com/search?q=a+b&c=d" onclick="window.open(this.href, '_blank'); return false;">Search</a></p>"#,
            ),
            // #2531 (P3 case p3-16 C): stray [[/span]] after truncated opener captures [/span]] ...]
            (
                r#"C:[[#if 1 | [[span style="color:red"]]red[[/span]] | no]]"#,
                r#"<p>C:[[span style=&quot;color:red&quot;red[<a href="/span]]">| no</a>]</p>"#,
            ),
            // #2531 (P3 case p3-22 E/F): stray [[/iftags]] captures [/iftags]] ...]
            (
                "t[[/iftags]] tail[[/iftags]]",
                r#"<p>t[<a href="/iftags]]">tail[[/iftags</a>]</p>"#,
            ),
            // #2531 (P3 case p3-21 B): stray [[/iftags]] with trailing space before ]]
            (
                "1[[/iftags]] B:[[iftags   ]]2",
                r#"<p>1[<a href="/iftags]]">B:[[iftags</a> ]2</p>"#,
            ),
        ] {
            let mut preprocessed = source.to_owned();
            crate::preprocess(&mut preprocessed);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert_eq!(html, expected, "{source:?}");
        }
    }
}

#[cfg(test)]
mod targeted_link_tests {
    use super::*;
    use crate::data::{PageInfo, PageRef};
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, SyntaxTree};
    use std::borrow::Cow;

    #[test]
    fn link_targets_labels_and_toc_labels_cover_all_branches() {
        let page_info = PageInfo::dummy();
        let marker = crate::tree::WIKIDOT_TOC_COLLAPSIBLE_NBSP_MARKER;
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            let mut attributes = AttributeMap::new();
            attributes.insert_wikidot_iframe_attribute("data-extra", cow!("v"));
            let tree = SyntaxTree {
                elements: vec![
                    Element::Link {
                        ltype: LinkType::Interwiki,
                        link: Box::new(LinkLocation::Url(cow!(
                            "https://example.com/a\"b<c>d"
                        ))),
                        label: Box::new(LinkLabel::TextPreservingNul(cow!("a\0b"))),
                        target: Some(AnchorTarget::NewTab),
                    },
                    Element::Link {
                        ltype: LinkType::Freelink,
                        link: Box::new(LinkLocation::Url(cow!("https://example.com/f"))),
                        label: Box::new(LinkLabel::Text(cow!("f"))),
                        target: Some(AnchorTarget::Parent),
                    },
                    Element::Link {
                        ltype: LinkType::Direct,
                        link: Box::new(LinkLocation::Url(cow!("https://example.com/d"))),
                        label: Box::new(LinkLabel::Text(cow!("d"))),
                        target: Some(AnchorTarget::Top),
                    },
                    Element::Link {
                        ltype: LinkType::Freelink,
                        link: Box::new(LinkLocation::Page(PageRef::page_only("missing"))),
                        label: Box::new(LinkLabel::Text(cow!("p"))),
                        target: Some(AnchorTarget::Same),
                    },
                    Element::Link {
                        ltype: LinkType::Direct,
                        link: Box::new(LinkLocation::Page(PageRef::page_only("missing"))),
                        label: Box::new(LinkLabel::Text(cow!("p2"))),
                        target: Some(AnchorTarget::Same),
                    },
                    Element::Link {
                        ltype: LinkType::TableOfContents,
                        link: Box::new(LinkLocation::Url(cow!("#toc"))),
                        label: Box::new(LinkLabel::Text(Cow::Owned(format!(
                            "a{marker}b"
                        )))),
                        target: None,
                    },
                    Element::Anchor {
                        elements: Box::new(vec![Element::Text(cow!("anchor"))]),
                        attributes,
                        target: None,
                    },
                ],
                ..SyntaxTree::default()
            };
            let output = HtmlRender.render(&tree, &page_info, &settings).body;
            if layout == Layout::Wikidot {
                assert!(output.contains("&nbsp;"), "{output}");
                assert!(output.contains("a\0b"), "{output}");
                assert!(output.contains("data-extra"), "{output}");
            } else {
                assert!(output.contains("wj-link-external"), "{output}");
            }
        }
    }
}
