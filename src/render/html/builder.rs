/*
 * render/html/builder.rs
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

use super::attributes::AddedAttributes;
use super::context::HtmlContext;
use super::render::ItemRender;
use std::borrow::Cow;
use std::collections::HashSet;

macro_rules! tag_method {
    ($tag:tt) => {
        pub fn $tag(self) -> HtmlBuilderTag<'c, 'i, 'h, 'e, 't> {
            self.tag(stringify!($tag))
        }
    };
}

#[derive(Debug)]
pub struct HtmlBuilder<'c, 'i, 'h, 'e, 't>
where
    'e: 't,
{
    ctx: &'c mut HtmlContext<'i, 'h, 'e, 't>,
}

impl<'c, 'i, 'h, 'e, 't> HtmlBuilder<'c, 'i, 'h, 'e, 't>
where
    'e: 't,
{
    #[inline]
    pub fn new(ctx: &'c mut HtmlContext<'i, 'h, 'e, 't>) -> Self {
        HtmlBuilder { ctx }
    }

    #[inline]
    pub fn tag(self, tag: &'t str) -> HtmlBuilderTag<'c, 'i, 'h, 'e, 't> {
        debug_assert!(is_alphanumeric(tag));

        let HtmlBuilder { ctx } = self;
        HtmlBuilderTag::new(ctx, tag)
    }

    #[inline]
    pub fn element(self, tag: &'t str) -> HtmlBuilderTag<'c, 'i, 'h, 'e, 't> {
        debug_assert!(tag.starts_with("wj-"));

        self.tag(tag)
    }

    #[inline]
    pub fn table_cell(self, header: bool) -> HtmlBuilderTag<'c, 'i, 'h, 'e, 't> {
        if header {
            self.tag("th")
        } else {
            self.tag("td")
        }
    }

    pub fn sprite(self, id: &'t str) {
        let viewbox = if id == "wj-karma" {
            "0 0 64 114"
        } else {
            "0 0 24 24"
        };

        let class = format!("wj-sprite sprite-{id}");
        let href = format!("/files--static/media/ui.svg#{id}");

        self.tag("svg")
            .attr(attr!(
                "class" => &class,
                "viewBox" => viewbox,
            ))
            .inner(|ctx| {
                ctx.html().tag("use").attr(attr!("href" => &href));
            });
    }

    tag_method!(a);
    tag_method!(article);
    tag_method!(br);
    tag_method!(code);
    tag_method!(dd);
    tag_method!(details);
    tag_method!(div);
    tag_method!(dl);
    tag_method!(dt);
    tag_method!(em);
    tag_method!(hr);
    tag_method!(iframe);
    tag_method!(img);
    tag_method!(input);
    tag_method!(li);
    tag_method!(nav);
    tag_method!(ol);
    tag_method!(pre);
    tag_method!(rp);
    tag_method!(script);
    tag_method!(style);
    tag_method!(span);
    tag_method!(sub);
    tag_method!(sup);
    tag_method!(summary);
    tag_method!(table);
    tag_method!(tbody);
    tag_method!(tr);
    tag_method!(ul);

    #[inline]
    pub fn text(&mut self, text: &str) {
        self.ctx.push_escaped_text(text);
    }
}

#[derive(Debug)]
pub struct HtmlBuilderTag<'c, 'i, 'h, 'e, 't>
where
    'e: 't,
{
    ctx: &'c mut HtmlContext<'i, 'h, 'e, 't>,
    tag: &'t str,
    in_tag: bool,
    in_contents: bool,
    omit_close: bool,
}

impl<'c, 'i, 'h, 'e, 't> HtmlBuilderTag<'c, 'i, 'h, 'e, 't> {
    pub fn new(ctx: &'c mut HtmlContext<'i, 'h, 'e, 't>, tag: &'t str) -> Self {
        ctx.push_raw('<');
        ctx.push_raw_str(tag);

        HtmlBuilderTag {
            ctx,
            tag,
            in_tag: true,
            in_contents: false,
            omit_close: false,
        }
    }

    pub fn omit_close(&mut self) -> &mut Self {
        self.omit_close = true;
        self.chain()
    }

    fn chain(&mut self) -> &mut Self {
        std::convert::identity(self)
    }

    fn attr_key(&mut self, key: &str, has_value: bool) {
        debug_assert!(self.in_tag);

        self.ctx.push_raw(' ');
        self.ctx.push_escaped(key);

        if has_value {
            self.ctx.push_raw('=');
        }
    }

    fn attr_value(&mut self, value_parts: &[&str]) {
        self.ctx.push_raw('"');

        for part in value_parts {
            self.ctx.push_escaped(part);
        }

        self.ctx.push_raw('"');
    }

    pub fn attr_quoted(&mut self, key: &str, value: &str) -> &mut Self {
        debug_assert!(self.in_tag);

        if omit_unsafe_wikijump_style(self.ctx.layout().legacy(), key, value) {
            return self.chain();
        }

        self.ctx.push_raw(' ');
        self.ctx.push_escaped(key);
        self.ctx.push_raw('=');
        self.ctx.push_raw('"');
        self.ctx.push_escaped(value);
        self.ctx.push_raw('"');

        self.chain()
    }

    pub fn attr_single(&mut self, key: &str, value_parts: &[&str]) -> &mut Self {
        let has_value = !value_parts.iter().all(|s| s.is_empty());

        self.attr_key(key, has_value);

        if has_value {
            self.attr_value(value_parts);
        }

        self.chain()
    }

    pub fn attr_single_quoted(&mut self, key: &str, value_parts: &[&str]) -> &mut Self {
        self.attr_key(key, true);
        self.attr_value(value_parts);
        self.chain()
    }

    pub fn attr_iframe_single_quoted(
        &mut self,
        key: &str,
        value_parts: &[&str],
    ) -> &mut Self {
        self.attr_key(key, true);
        self.ctx.push_raw('"');
        for part in value_parts {
            self.ctx.push_escaped_wikidot_iframe_attribute(part);
        }
        self.ctx.push_raw('"');
        self.chain()
    }

    fn attr_value_wikidot(&mut self, value_parts: &[&str]) {
        self.ctx.push_raw('"');

        for part in value_parts {
            self.ctx.push_escaped_wikidot_attribute(part);
        }

        self.ctx.push_raw('"');
    }

    fn attr_value_preserving_nul(&mut self, value_parts: &[&str], wikidot_values: bool) {
        self.ctx.push_raw('"');

        for part in value_parts {
            if wikidot_values {
                self.ctx.push_escaped_wikidot_attribute_preserving_nul(part);
            } else {
                self.ctx.push_escaped_preserving_nul(part);
            }
        }

        self.ctx.push_raw('"');
    }

    fn attr_single_mode(
        &mut self,
        key: &str,
        value_parts: &[&str],
        wikidot_values: bool,
        preserve_nul: bool,
    ) {
        let has_value = !value_parts.iter().all(|s| s.is_empty());
        self.attr_key(key, has_value);

        if has_value {
            if preserve_nul {
                self.attr_value_preserving_nul(value_parts, wikidot_values);
            } else if wikidot_values {
                self.attr_value_wikidot(value_parts);
            } else {
                self.attr_value(value_parts);
            }
        }
    }

    pub fn attr_wikidot_attribute(&mut self, key: &str, value: &str) -> &mut Self {
        self.attr_key(key, true);
        self.ctx.push_raw('"');
        self.ctx.push_escaped_wikidot_attribute(value);
        self.ctx.push_raw('"');
        self.chain()
    }

    pub fn attr(&mut self, attributes: AddedAttributes) -> &mut Self {
        self.attr_impl(attributes, false)
    }

    pub fn attr_wikidot(&mut self, attributes: AddedAttributes) -> &mut Self {
        self.attr_impl(attributes, true)
    }

    fn attr_impl(
        &mut self,
        attributes: AddedAttributes,
        wikidot_values: bool,
    ) -> &mut Self {
        let Some(map_ref) = attributes.map else {
            for (key, value_parts) in filter_attribute_entries(&attributes) {
                self.attr_single_mode(key, value_parts, wikidot_values, false);
            }

            return self.chain();
        };
        let attribute_map = map_ref.get();
        if attribute_map.is_empty() {
            let legacy = self.ctx.layout().legacy();
            for (key, value_parts) in filter_attribute_entries(&attributes) {
                self.attr_single_mode(
                    key,
                    value_parts,
                    wikidot_values,
                    legacy && map_ref.attribute_has_raw_nul(key),
                );
            }

            return self.chain();
        }
        let legacy = self.ctx.layout().legacy();
        // Attributes whose Wikidot value evaluated to empty through raw inline
        // markup are written `key=""` by live, whatever the attribute name.
        let explicit_empty = explicit_empty_names(attribute_map, legacy);

        if attributes.entries.is_empty() {
            let ordered_entries = if legacy && map_ref.wikidot_ordered() {
                map_ref.ordered_entries_wikidot()
            } else {
                attribute_map.iter().collect()
            };
            for (key, value) in ordered_entries {
                if omit_internal_attribute_marker(key)
                    || omit_empty_user_class(key, value)
                    || omit_unsafe_wikijump_style(legacy, key, value)
                    || explicit_empty.contains(key.as_ref())
                {
                    continue;
                }
                if legacy && value.is_empty() {
                    if matches!(key.as_ref(), "class" | "id" | "role" | "style" | "type")
                    {
                        continue;
                    }
                    self.attr_single_quoted(key, &[]);
                    continue;
                }
                self.attr_single_mode(
                    key,
                    &[value],
                    wikidot_values,
                    legacy && map_ref.attribute_has_raw_nul(key),
                );
            }

            for name in explicit_empty.iter() {
                self.attr_single_quoted(name, &[]);
            }

            return self.chain();
        }

        let mut merged = HashSet::new();
        let mut merged_value = Vec::new();

        for (key, value_parts) in filter_attribute_entries(&attributes) {
            if explicit_empty.contains(key) {
                merged.insert(key);
                continue;
            }
            if let Some(map_value) = attribute_map.get(&cow!(key)) {
                if omit_empty_user_class(key, map_value)
                    || omit_unsafe_wikijump_style(legacy, key, map_value)
                {
                    self.attr_single_mode(
                        key,
                        value_parts,
                        wikidot_values,
                        legacy && map_ref.attribute_has_raw_nul(key),
                    );
                    merged.insert(key);
                    continue;
                }

                merged_value.clear();
                merged_value.extend(value_parts);
                merged_value.push(" ");
                merged_value.push(map_value);

                self.attr_single_mode(
                    key,
                    &merged_value,
                    wikidot_values,
                    legacy && map_ref.attribute_has_raw_nul(key),
                );
                merged.insert(key);
            }
        }

        for (key, value_parts) in filter_attribute_entries(&attributes) {
            if !merged.contains(key) {
                self.attr_single_mode(
                    key,
                    value_parts,
                    wikidot_values,
                    legacy && map_ref.attribute_has_raw_nul(key),
                );
            }
        }

        let ordered_entries = if legacy && map_ref.wikidot_ordered() {
            map_ref.ordered_entries_wikidot()
        } else {
            attribute_map.iter().collect()
        };
        for (key, value) in ordered_entries {
            if !merged.contains(key.as_ref())
                && !omit_internal_attribute_marker(key)
                && !explicit_empty.contains(key.as_ref())
                && !omit_empty_user_class(key, value)
                && !omit_unsafe_wikijump_style(legacy, key, value)
            {
                if legacy && value.is_empty() {
                    if matches!(key.as_ref(), "class" | "id" | "role" | "style" | "type")
                    {
                        continue;
                    }
                    self.attr_single_quoted(key, &[]);
                    continue;
                }
                self.attr_single_mode(
                    key,
                    &[value],
                    wikidot_values,
                    legacy && map_ref.attribute_has_raw_nul(key),
                );
            }
        }

        for name in explicit_empty.iter() {
            self.attr_single_quoted(name, &[]);
        }

        self.chain()
    }

    fn close_open_tag(&mut self) {
        if self.tag == "br" && self.ctx.layout().legacy() {
            self.ctx.push_raw_str(" /");
        }
        self.ctx.push_raw('>');
    }

    fn content_start(&mut self) {
        if self.in_tag {
            self.close_open_tag();
            self.in_tag = false;
        }

        assert!(!self.in_contents, "Already in tag contents");
        self.in_contents = true;
    }

    #[inline]
    pub fn contents<R: ItemRender>(&mut self, item: R) -> &mut Self {
        self.content_start();
        item.render(self.ctx);
        self.chain()
    }

    pub fn inner<F>(&mut self, mut f: F) -> &mut Self
    where
        F: FnMut(&mut HtmlContext),
    {
        self.content_start();
        f(self.ctx);
        self.chain()
    }
}

impl Drop for HtmlBuilderTag<'_, '_, '_, '_, '_> {
    fn drop(&mut self) {
        if self.in_tag && !self.in_contents {
            self.close_open_tag();
        }

        if !is_solo_html_tag(self.tag) && !self.omit_close {
            self.ctx.push_raw_str("</");
            self.ctx.push_raw_str(self.tag);
            self.ctx.push_raw('>');
        }
    }
}

fn is_alphanumeric(value: &str) -> bool {
    value.chars().all(|c| {
        c.is_ascii_alphabetic()
            || c.is_ascii_digit()
            || matches!(c, '-' | '_' | '.' | ':')
    })
}

fn filter_attribute_entries<'a>(
    attributes: &AddedAttributes<'a>,
) -> impl Iterator<Item = (&'a str, &'a [&'a str])> {
    let entries = attributes.entries.iter();
    entries.filter_map(|(item, accept)| if *accept { Some(*item) } else { None })
}

fn omit_empty_user_class(key: &str, value: &str) -> bool {
    key == "class" && value.is_empty()
}

fn omit_unsafe_wikijump_style(legacy: bool, key: &str, value: &str) -> bool {
    !legacy && key == "style" && has_unsafe_inline_style(value)
}

pub(crate) fn has_unsafe_inline_style(value: &str) -> bool {
    let normalized = normalize_css_for_security_probe(value);
    [
        "url(javascript:",
        "url(vbscript:",
        "url(data:",
        "expression(",
        "behavior:",
        "-moz-binding",
        "@import",
    ]
    .iter()
    .any(|dangerous| normalized.contains(dangerous))
}

fn normalize_css_for_security_probe(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == b'\\' {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            let hex_start = i;
            while i < bytes.len() && i - hex_start < 6 && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
            if i > hex_start {
                if let Ok(code) = u32::from_str_radix(&value[hex_start..i], 16)
                    && let Some(ch) = char::from_u32(code)
                    && !ch.is_ascii_whitespace()
                    && !ch.is_control()
                    && !matches!(ch, '"' | '\'')
                {
                    out.push(ch.to_ascii_lowercase());
                }
                if bytes.get(i) == Some(&b'\r') && bytes.get(i + 1) == Some(&b'\n') {
                    i += 2;
                } else if bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                    i += 1;
                }
            } else {
                let ch = value[i..].chars().next().unwrap();
                i += ch.len_utf8();
                if !ch.is_ascii_whitespace()
                    && !ch.is_control()
                    && !matches!(ch, '"' | '\'')
                {
                    out.push(ch.to_ascii_lowercase());
                }
            }
            continue;
        }
        let ch = value[i..].chars().next().unwrap();
        i += ch.len_utf8();
        if !ch.is_ascii_whitespace() && !ch.is_control() && !matches!(ch, '"' | '\'') {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

/// Attribute names live writes as `key=""` in the Wikidot layout because their
/// quoted head value held raw inline markup.
///
/// The names stay in marker order for the trailing `key=""` pass, and a
/// membership set rides along so the per-attribute checks in `attr_impl`
/// do not rescan the name list for every attribute on the tag.
#[derive(Default)]
struct ExplicitEmptyNames<'a> {
    ordered: Vec<&'a str>,
    members: HashSet<&'a str>,
}

impl<'a> ExplicitEmptyNames<'a> {
    fn contains(&self, name: &str) -> bool {
        self.members.contains(name)
    }

    fn iter(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.ordered.iter().copied()
    }
}

fn explicit_empty_names<'a>(
    attribute_map: &'a std::collections::BTreeMap<Cow<'a, str>, Cow<'a, str>>,
    legacy: bool,
) -> ExplicitEmptyNames<'a> {
    if !legacy {
        return ExplicitEmptyNames::default();
    }
    let ordered: Vec<&'a str> = attribute_map
        .get(crate::tree::WIKIDOT_EMPTY_VALUE_ATTRIBUTE_MARKER)
        .map(|names| {
            names
                .split(' ')
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let members = ordered.iter().copied().collect();
    ExplicitEmptyNames { ordered, members }
}

fn omit_internal_attribute_marker(key: &str) -> bool {
    key.starts_with("data-ftml-")
}

fn is_solo_html_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input"
    ) || matches!(tag, "link" | "meta" | "param" | "source" | "track" | "wbr")
}

#[cfg(test)]
mod tests {
    use super::super::output::HtmlOutput;
    use super::super::test_utils::context;
    use super::*;
    use crate::data::PageInfo;
    use crate::tree::AttributeMap;

    #[test]
    fn html_builder_renders_core_tag_shapes_and_escaped_text() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);

        ctx.html().element("wj-box").contents("A&B");
        ctx.html().table_cell(true).contents("Head");
        ctx.html().table_cell(false).contents("Cell");
        ctx.html().br();
        ctx.html().input().attr(attr!(
            "checked",
            "disabled" => "",
            "ignored"; if false,
        ));

        let mut builder = ctx.html();
        builder.text("x < y");

        let output = HtmlOutput::from(ctx);
        assert_eq!(
            output.body,
            concat!(
                "<wj-box>A&amp;B</wj-box>",
                "<th>Head</th>",
                "<td>Cell</td>",
                "<br>",
                "<input checked disabled>",
                "x &lt; y",
            ),
        );
    }

    #[test]
    fn html_builder_merges_renderer_and_user_attributes() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("class", cow!("from-map")));
        assert!(attributes.insert("data-extra", cow!("1&2")));

        ctx.html()
            .div()
            .attr(attr!(
                "class" => "base",
                "data-skip" => "no"; if false;;
                attributes
            ))
            .contents("body");

        let output = HtmlOutput::from(ctx);
        assert_eq!(
            output.body,
            r#"<div class="base from-map" data-extra="1&amp;2">body</div>"#,
        );
    }

    #[test]
    fn html_builder_appends_user_attributes_without_renderer_attrs() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("data-extra", cow!("1&2")));

        ctx.html().div().attr(attr!(;; attributes)).contents("body");

        let output = HtmlOutput::from(ctx);
        assert_eq!(output.body, r#"<div data-extra="1&amp;2">body</div>"#);
    }

    #[test]
    fn html_builder_omits_an_empty_user_class_attribute() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("class", cow!("")));

        ctx.html().div().attr(attr!(;; attributes)).contents("body");
        ctx.html()
            .div()
            .attr(attr!("class" => "base";; attributes))
            .contents("merged");

        let output = HtmlOutput::from(ctx);
        assert_eq!(
            output.body,
            r#"<div>body</div><div class="base">merged</div>"#,
        );
    }

    #[test]
    fn html_builder_keeps_solo_tags_unclosed() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);

        for tag in [
            "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta",
            "param", "source", "track", "wbr",
        ] {
            ctx.html().tag(tag);
        }

        let output = HtmlOutput::from(ctx);
        assert_eq!(
            output.body,
            concat!(
                "<area><base><br><col><embed><hr><img><input><link><meta><param>",
                "<source><track><wbr>",
            ),
        );
    }

    #[test]
    fn html_builder_renders_sprite_viewboxes() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);

        ctx.html().sprite("wj-karma");
        ctx.html().sprite("wj-clipboard");

        let output = HtmlOutput::from(ctx);
        assert_eq!(
            output.body,
            concat!(
                r#"<svg class="wj-sprite sprite-wj-karma" "#,
                r#"viewBox="0 0 64 114">"#,
                r##"<use href="/files--static/media/ui.svg#wj-karma"></use></svg>"##,
                r#"<svg class="wj-sprite sprite-wj-clipboard" "#,
                r#"viewBox="0 0 24 24">"#,
                r##"<use href="/files--static/media/ui.svg#wj-clipboard"></use></svg>"##,
            ),
        );
    }
}

#[cfg(test)]
mod targeted_builder_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Handle;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::Element;
    use std::sync::LazyLock;

    fn context_for<'a>(
        info: &'a PageInfo<'a>,
        settings: &'static WikitextSettings,
    ) -> HtmlContext<'a, 'static, 'static, 'static> {
        static HANDLE: Handle = Handle;
        static ELEMENTS: [Element<'static>; 0] = [];
        static FOOTNOTES: [Vec<Element<'static>>; 0] = [];
        static BIBLIOGRAPHIES: LazyLock<crate::tree::BibliographyList<'static>> =
            LazyLock::new(crate::tree::BibliographyList::new);
        HtmlContext::new(
            info,
            &HANDLE,
            settings,
            &ELEMENTS,
            &FOOTNOTES,
            &BIBLIOGRAPHIES,
            0,
        )
    }

    #[test]
    fn builder_helpers_cover_attributes_and_css_normalization() {
        let info = PageInfo::dummy();
        static WIKIDOT: LazyLock<WikitextSettings> = LazyLock::new(|| {
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
        });
        static WIKIJUMP: LazyLock<WikitextSettings> = LazyLock::new(|| {
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump)
        });
        let mut ctx = context_for(&info, &WIKIDOT);
        ctx.html().div().attr_quoted("style", "color:red");
        ctx.html().div().attr_single("data-x", &["a&b"]);
        ctx.html().div().attr_single("disabled", &[]);
        {
            let mut tag = ctx.html().div();
            tag.attr_single_mode("class", &["a\0b"], true, true);
        }
        let output = crate::render::html::output::HtmlOutput::from(ctx);
        assert!(
            output.body.contains("data-x=\"a&amp;b\""),
            "{}",
            output.body
        );
        assert!(output.body.contains("disabled"), "{}", output.body);

        let mut ctx = context_for(&info, &WIKIJUMP);
        ctx.html()
            .div()
            .attr_quoted("style", "background:url(javascript:alert(1))");
        let output = crate::render::html::output::HtmlOutput::from(ctx);
        assert!(!output.body.contains("background"), "{}", output.body);

        assert_eq!(normalize_css_for_security_probe("/*a*/x"), "x");
        assert_eq!(normalize_css_for_security_probe("\\"), "");
        assert_eq!(normalize_css_for_security_probe("\\41\r\nB"), "ab");
        assert_eq!(normalize_css_for_security_probe("\\41 B"), "ab");
        assert_eq!(normalize_css_for_security_probe("\\\"X"), "x");
        assert_eq!(normalize_css_for_security_probe("x\u{0}y"), "xy");
        assert_eq!(normalize_css_for_security_probe("\\q"), "q");
        assert_eq!(normalize_css_for_security_probe("\\22 Q"), "q");
        assert_eq!(normalize_css_for_security_probe("\\7fQ"), "q");
        assert!(has_unsafe_inline_style(
            "background:url(javascript:alert(1))"
        ));
    }

    #[test]
    fn builder_merges_explicit_empty_attribute_markers() {
        let info = PageInfo::dummy();
        static WIKIDOT: LazyLock<WikitextSettings> = LazyLock::new(|| {
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
        });
        let mut attributes = crate::tree::AttributeMap::new();
        assert!(attributes.insert(
            crate::tree::WIKIDOT_EMPTY_VALUE_ATTRIBUTE_MARKER,
            cow!("class")
        ));
        assert!(attributes.insert("class", cow!("saved")));
        let mut ctx = context_for(&info, &WIKIDOT);
        ctx.html()
            .div()
            .attr(attr!("class" => "added";; attributes))
            .contents("body");
        let output = crate::render::html::output::HtmlOutput::from(ctx);
        assert!(output.body.contains(r#"class="""#), "{}", output.body);
        assert!(!output.body.contains("added"), "{}", output.body);
        assert!(!output.body.contains("saved"), "{}", output.body);
    }

    #[test]
    fn builder_writes_multiple_explicit_empty_names_in_marker_order() {
        let info = PageInfo::dummy();
        static WIKIDOT: LazyLock<WikitextSettings> = LazyLock::new(|| {
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
        });
        let mut attributes = crate::tree::AttributeMap::new();
        assert!(attributes.insert(
            crate::tree::WIKIDOT_EMPTY_VALUE_ATTRIBUTE_MARKER,
            cow!("data-x data-y")
        ));
        assert!(attributes.insert("data-y", cow!("why")));
        assert!(attributes.insert("data-x", cow!("ex")));
        assert!(attributes.insert("title", cow!("tee")));
        assert!(attributes.insert("class", cow!("cee")));
        let mut ctx = context_for(&info, &WIKIDOT);
        ctx.html().div().attr(attr!(;; attributes)).contents("body");
        let output = crate::render::html::output::HtmlOutput::from(ctx);
        assert_eq!(
            output.body,
            r#"<div class="cee" title="tee" data-x="" data-y="">body</div>"#
        );
    }

    #[test]
    #[should_panic(expected = "Already in tag contents")]
    fn builder_rejects_a_second_content_start() {
        let info = PageInfo::dummy();
        static WIKIDOT: LazyLock<WikitextSettings> = LazyLock::new(|| {
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
        });
        let mut ctx = context_for(&info, &WIKIDOT);
        let mut tag = ctx.html().div();
        tag.contents("first");
        tag.contents("second");
    }
}
