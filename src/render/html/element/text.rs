/*
 * render/html/element/text.rs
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
use crate::render::html::context::valid_code_link_name;
use crate::render::html::escape::{escape_wikidot_angle_raw, escape_wikidot_raw};
use crate::settings::WikitextMode;
use crate::tree::AttributeMap;
use crate::url::normalize_href;

pub fn render_form_line(ctx: &mut HtmlContext, text: &str) {
    match ctx.layout() {
        Layout::Wikidot => {
            let mut escaped = String::new();
            escape_wikidot_raw(&mut escaped, text);
            let formatted = escaped.replace("&#32;&#32;", "&nbsp;&#32;");
            ctx.html()
                .span()
                .attr(attr!("style" => "white-space: pre-wrap;"))
                .inner(|ctx| {
                    ctx.push_raw_str(&formatted);
                });
        }
        Layout::Wikijump => {
            ctx.html()
                .span()
                .attr(attr!("class" => "wj-raw"))
                .contents(text);
        }
    }
}

pub fn render_wikitext_raw(ctx: &mut HtmlContext, text: &str) {
    debug!("Escaping raw string '{text}'");

    match ctx.layout() {
        Layout::Wikidot => {
            ctx.html()
                .span()
                .attr(attr!("style" => "white-space: pre-wrap;"))
                .inner(|ctx| ctx.push_escaped_wikidot_raw(text));
        }
        Layout::Wikijump => {
            ctx.html()
                .span()
                .attr(attr!("class" => "wj-raw"))
                .contents(text);
        }
    }
}

pub fn render_wikitext_angle_raw(ctx: &mut HtmlContext, text: &str) {
    debug!("Escaping angle raw string '{text}'");

    match ctx.layout() {
        Layout::Wikidot => {
            ctx.html()
                .span()
                .attr(attr!("style" => "white-space: pre-wrap;"))
                .inner(|ctx| {
                    let mut escaped = String::new();
                    escape_wikidot_angle_raw(&mut escaped, text);
                    ctx.push_raw_str(&escaped);
                });
        }
        Layout::Wikijump => {
            ctx.html()
                .span()
                .attr(attr!("class" => "wj-raw"))
                .contents(text);
        }
    }
}

pub fn render_email(ctx: &mut HtmlContext, email: &str) {
    debug!("Rendering email address");

    match ctx.layout() {
        Layout::Wikidot => {
            let obfuscated = escape_wikidot_email(&wikidot_obfuscated_email(email));
            ctx.html()
                .span()
                .attr(attr!("class" => "wiki-email"))
                .inner(|ctx| ctx.push_raw_str(&obfuscated));
        }
        Layout::Wikijump => {
            ctx.html()
                .span()
                .attr(attr!("class" => "wj-email"))
                .contents(email);
        }
    }
}

pub fn render_email_described(
    ctx: &mut HtmlContext,
    email: &str,
    label: &str,
    claimed_placeholder: Option<usize>,
    newline_placeholders: &[usize],
) {
    debug!("Rendering described email address");

    match ctx.layout() {
        Layout::Wikidot => {
            let obfuscated = escape_wikidot_email(&match claimed_placeholder {
                Some(index) => wikidot_obfuscated_email_claimed(email, index),
                None => {
                    wikidot_obfuscated_email_described(email, label, newline_placeholders)
                }
            });
            ctx.html()
                .span()
                .attr(attr!("class" => "wiki-email"))
                .inner(|ctx| ctx.push_raw_str(&obfuscated));
        }
        Layout::Wikijump => {
            ctx.html()
                .span()
                .attr(attr!("class" => "wj-email"))
                .contents(email);
        }
    }
}

fn wikidot_obfuscate_email(email: &str, label: &[u8]) -> String {
    let mut joined = Vec::with_capacity(email.len() + label.len() + 1);
    joined.extend(email.bytes().rev());
    joined.push(b'#');
    joined.extend_from_slice(label);
    for byte in &mut joined {
        if *byte == b'@' {
            *byte = b'|';
        }
    }
    String::from_utf8_lossy(&joined).into_owned()
}

pub(crate) fn wikidot_obfuscated_email(email: &str) -> String {
    if !email.contains('@') {
        return email.to_owned();
    }
    let label = email.bytes().rev().collect::<Vec<u8>>();
    wikidot_obfuscate_email(email, &label)
}

pub(crate) fn wikidot_obfuscated_email_described(
    email: &str,
    label: &str,
    newline_placeholders: &[usize],
) -> String {
    if newline_placeholders.is_empty() {
        let label = label.bytes().rev().collect::<Vec<u8>>();
        return wikidot_obfuscate_email(email, &label);
    }

    let segments: Vec<&str> = label.split('\n').collect();
    let mut reversed = Vec::with_capacity(label.len() + newline_placeholders.len() * 8);
    if let Some((&last, rest)) = segments.split_last() {
        reversed.extend(last.bytes().rev());
        for (segment, index) in rest.iter().zip(newline_placeholders.iter()).rev() {
            let digits = index.to_string();
            reversed.extend_from_slice("\u{fffd}".as_bytes());
            reversed.extend(digits.bytes().rev());
            reversed.extend_from_slice("\u{fffd}".as_bytes());
            reversed.extend(segment.bytes().rev());
        }
    }
    wikidot_obfuscate_email(email, &reversed)
}

pub(crate) fn wikidot_obfuscated_email_claimed(email: &str, index: usize) -> String {
    let digits = index.to_string();
    let mut label = Vec::with_capacity(digits.len() + 6);
    label.extend_from_slice("\u{fffd}".as_bytes());
    label.extend(digits.bytes().rev());
    label.extend_from_slice("\u{fffd}".as_bytes());
    wikidot_obfuscate_email(email, &label)
}

fn escape_wikidot_email(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

pub struct CodeDisplay<'a> {
    pub name: Option<&'a str>,
    pub show_lines: bool,
    pub show_link: bool,
}

/// Resolves the store link for a named code block.
///
/// The caller-supplied allowlist is a provenance boundary: callers must omit
/// include-contributed and collision-unsafe normalized names. FTML cannot
/// recover that provenance from an expanded tree, so omitting a collided name
/// fails closed and suppresses the link on every copy.
fn code_link_url(
    ctx: &mut HtmlContext,
    name: Option<&str>,
    contents: &str,
    language: Option<&str>,
    show_link: bool,
) -> Option<String> {
    let name = name.filter(|name| valid_code_link_name(name))?;

    if ctx.settings().mode == WikitextMode::List {
        return None;
    }

    if !show_link || ctx.info().page.is_empty() {
        return None;
    }

    if ctx.has_code_block_registry() {
        let owner = ctx.code_block_owner(name)?;

        if owner.show_link == Some(false)
            || owner.contents != contents
            || owner.language.as_deref() != language
        {
            return None;
        }
    }

    if !ctx.code_link_name_allowed(name) {
        return None;
    }

    if !ctx.claim_code_block_name(name) {
        return None;
    }

    let info = ctx.info();
    let page = info.page.as_ref();
    let full_slug = match info.category.as_deref() {
        Some(category) if !category.is_empty() && category != "_default" => {
            format!("{category}:{page}")
        }
        _ => page.to_owned(),
    };

    Some(normalize_href(&format!("/local--code/{full_slug}/{name}"), None).into_owned())
}

pub fn render_code(
    ctx: &mut HtmlContext,
    language: Option<&str>,
    contents: &str,
    display: CodeDisplay<'_>,
    open_elements: &[Element],
    label_spans: &[AttributeMap],
    format_wrappers: &[crate::tree::InlineFormatKind],
) {
    debug!(
        "Rendering code block (language {})",
        language.unwrap_or("<none>"),
    );

    if ctx.layout().legacy() {
        render_wikidot_code(
            ctx,
            language,
            contents,
            open_elements,
            label_spans,
            format_wrappers,
        );
        return;
    }

    let code_url =
        code_link_url(ctx, display.name, contents, language, display.show_link);

    let class = {
        let mut class = format!("wj-code wj-language-{}", language.unwrap_or("none"));
        class.make_ascii_lowercase();
        class
    };

    ctx.html()
        .element("wj-code")
        .attr(attr!("class" => &class))
        .inner(|ctx| {
            ctx.html()
                .div()
                .attr(attr!(
                    "class" => "wj-code-panel",
                ))
                .inner(|ctx| {
                    let button_title = ctx
                        .handle()
                        .get_message(ctx.language(), "button-copy-clipboard");

                    ctx.html()
                        .element("wj-code-copy")
                        .attr(attr!(
                            "type" => "button",
                            "class" => "wj-code-copy",
                            "title" => button_title,
                        ))
                        .inner(|ctx| {
                            ctx.html().sprite("wj-clipboard");
                            ctx.html().sprite("wj-clipboard-success");
                        });

                    ctx.html()
                        .span()
                        .attr(attr!(
                            "class" => "wj-code-language",
                        ))
                        .contents(language.unwrap_or(""));

                    if let Some(code_url) = &code_url {
                        ctx.html()
                            .a()
                            .attr(attr!(
                                "class" => "wj-code-link",
                                "href" => code_url,
                            ))
                            .contents(code_url);
                    }
                });

            ctx.html().pre().inner(|ctx| {
                if display.show_lines {
                    let numbers = (1..=contents.lines().count())
                        .map(|line| line.to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    ctx.html()
                        .element("wj-code-lines")
                        .attr(attr!(
                            "class" => "wj-code-lines",
                            "aria-hidden" => "true",
                        ))
                        .contents(numbers);
                }

                ctx.html().code().contents(contents);
            });
        });
}

/// Escapes plain (unhighlighted) code bodies for the Wikidot layout the way
/// live does: `&`, `<`, `>`, and `"` are escaped, while `'` is left as-is.
/// (The shared escaped-content path would render `'` as `&#39;`, which live
/// never emits inside code.)
pub(crate) fn escape_wikidot_code(contents: &str) -> String {
    let mut out = String::with_capacity(contents.len());
    for ch in contents.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn render_wikidot_code(
    ctx: &mut HtmlContext,
    language: Option<&str>,
    contents: &str,
    open_elements: &[Element],
    label_spans: &[AttributeMap],
    format_wrappers: &[crate::tree::InlineFormatKind],
) {
    let contents =
        crate::preproc::typography::restore_wikidot_literal_typography_sentinels(
            contents,
        );
    let contents = contents.as_ref();
    ctx.html()
        .div()
        .attr(attr!("class" => "code"))
        .inner(|ctx| {
            if !contents.is_empty() {
                ctx.push_raw_str("\n");
            }
            render_elements(ctx, open_elements);
            if contents.is_empty() {
                // Live keeps an empty hl-main wrapper (without a <pre>) when
                // the type maps to a highlighter; plain and unmapped code
                // render nothing inside the code div.
                if let Some(language) = language
                    && super::highlight::is_highlighted_language(language)
                {
                    ctx.html()
                        .div()
                        .attr(attr!("class" => "hl-main"))
                        .inner(|ctx| {
                            render_wikidot_code_contents(
                                ctx,
                                label_spans,
                                format_wrappers,
                                &mut |_ctx: &mut HtmlContext| {},
                            );
                        });
                }
                return;
            }

            let render_plain = |ctx: &mut HtmlContext| {
                let escaped = escape_wikidot_code(contents);
                ctx.html().pre().inner(|ctx| {
                    render_wikidot_code_contents(
                        ctx,
                        label_spans,
                        format_wrappers,
                        &mut |ctx| {
                            ctx.html().code().inner(|ctx| {
                                ctx.push_raw_str(&escaped);
                            });
                        },
                    );
                });
            };

            match language {
                Some(language) => {
                    match super::highlight::highlight_code(language, contents) {
                        Some(highlighted) => {
                            ctx.html().div().attr(attr!("class" => "hl-main")).inner(
                                |ctx| {
                                    ctx.push_raw_str("\n");
                                    ctx.html().pre().inner(|ctx| {
                                        render_wikidot_code_contents(
                                            ctx,
                                            label_spans,
                                            format_wrappers,
                                            &mut |ctx| ctx.push_raw_str(&highlighted),
                                        );
                                    });
                                },
                            );
                            ctx.push_raw_str("\n");
                        }
                        None => render_plain(ctx),
                    }
                }
                None => render_plain(ctx),
            }
        });
}

fn render_wikidot_code_contents(
    ctx: &mut HtmlContext,
    label_spans: &[AttributeMap],
    format_wrappers: &[crate::tree::InlineFormatKind],
    contents: &mut dyn FnMut(&mut HtmlContext),
) {
    let Some((kind, remaining_wrappers)) = format_wrappers.split_first() else {
        render_code_span_contents(ctx, label_spans, contents);
        return;
    };
    use crate::tree::InlineFormatKind;
    match kind {
        InlineFormatKind::Bold => {
            ctx.html().tag("strong").inner(|ctx| {
                render_wikidot_code_contents(
                    ctx,
                    label_spans,
                    remaining_wrappers,
                    contents,
                )
            });
        }
        InlineFormatKind::Italics => {
            ctx.html().em().inner(|ctx| {
                render_wikidot_code_contents(
                    ctx,
                    label_spans,
                    remaining_wrappers,
                    contents,
                )
            });
        }
        InlineFormatKind::Underline => {
            ctx.html()
                .span()
                .attr(attr!("style" => "text-decoration: underline;"))
                .inner(|ctx| {
                    render_wikidot_code_contents(
                        ctx,
                        label_spans,
                        remaining_wrappers,
                        contents,
                    )
                });
        }
        InlineFormatKind::Strikethrough => {
            ctx.html()
                .span()
                .attr(attr!("style" => "text-decoration: line-through;"))
                .inner(|ctx| {
                    render_wikidot_code_contents(
                        ctx,
                        label_spans,
                        remaining_wrappers,
                        contents,
                    )
                });
        }
        InlineFormatKind::Superscript => {
            ctx.html().sup().inner(|ctx| {
                render_wikidot_code_contents(
                    ctx,
                    label_spans,
                    remaining_wrappers,
                    contents,
                )
            });
        }
        InlineFormatKind::Subscript => {
            ctx.html().sub().inner(|ctx| {
                render_wikidot_code_contents(
                    ctx,
                    label_spans,
                    remaining_wrappers,
                    contents,
                )
            });
        }
        InlineFormatKind::Monospace => {
            ctx.html().tag("tt").inner(|ctx| {
                render_wikidot_code_contents(
                    ctx,
                    label_spans,
                    remaining_wrappers,
                    contents,
                )
            });
        }
    }
}

fn render_code_span_contents(
    ctx: &mut HtmlContext,
    label_spans: &[AttributeMap],
    contents: &mut dyn FnMut(&mut HtmlContext),
) {
    let Some((attributes, remaining)) = label_spans.split_first() else {
        contents(ctx);
        return;
    };
    ctx.html()
        .span()
        .attr(attr!(;; attributes))
        .inner(|ctx| render_code_span_contents(ctx, remaining, contents));
}

#[cfg(test)]
mod tests {
    use super::valid_code_link_name;
    use super::wikidot_obfuscated_email;
    use crate::data::{PageInfo, PageRef, ScoreValue};
    use crate::includes::{FetchedPage, IncludeRef, Includer};
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{CodeBlock, Element, SyntaxTree};
    use std::borrow::Cow;
    use std::collections::HashSet;

    fn page_info<'a>(page: &'a str, category: Option<&'a str>) -> PageInfo<'a> {
        PageInfo {
            page: Cow::Borrowed(page),
            category: category.map(Cow::Borrowed),
            site: Cow::Borrowed("sandbox"),
            title: Cow::Borrowed("Title"),
            alt_title: None,
            score: ScoreValue::Integer(0),
            tags: Vec::new(),
            language: Cow::Borrowed("default"),
        }
    }

    fn render_code_page(
        source: &str,
        page: &str,
        category: Option<&str>,
        layout: Layout,
    ) -> String {
        render_code_page_in_mode(source, page, category, WikitextMode::Page, layout)
    }

    fn render_code_page_in_mode(
        source: &str,
        page: &str,
        category: Option<&str>,
        mode: WikitextMode,
        layout: Layout,
    ) -> String {
        render_code_page_in_mode_with_allowlist(
            source, page, category, mode, layout, None,
        )
    }

    fn render_code_page_with_allowlist(
        source: &str,
        page: &str,
        category: Option<&str>,
        layout: Layout,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> String {
        render_code_page_in_mode_with_allowlist(
            source,
            page,
            category,
            WikitextMode::Page,
            layout,
            allowed_code_link_names,
        )
    }

    fn render_code_page_in_mode_with_allowlist(
        source: &str,
        page: &str,
        category: Option<&str>,
        mode: WikitextMode,
        layout: Layout,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> String {
        let info = page_info(page, category);
        let settings = WikitextSettings::from_mode(mode, layout);
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        HtmlRender
            .render_with_code_link_allowlist(
                &tree,
                &info,
                &settings,
                allowed_code_link_names,
            )
            .body
    }

    fn render_named_code(name: &str, category: Option<&str>) -> String {
        render_code_page(
            &format!("[[code name=\"{name}\"]]x[[/code]]"),
            "some-page",
            category,
            Layout::Wikijump,
        )
    }

    #[test]
    fn wikidot_email_obfuscation_reverses_local_and_domain_independently() {
        assert_eq!(
            wikidot_obfuscated_email("support@wikidot.com"),
            "moc.todikiw|troppus#moc.todikiw|troppus",
        );
        assert_eq!(wikidot_obfuscated_email("not-an-email"), "not-an-email");
    }

    #[test]
    fn named_code_link_uses_uncategorized_page_slug() {
        let html = render_named_code("Alpha Block", None);

        assert!(
            html.contains(
                r#"<a class="wj-code-link" href="/local--code/some-page/alpha-block">/local--code/some-page/alpha-block</a>"#
            ),
            "{html}",
        );
    }

    #[test]
    fn named_code_link_uses_real_category_full_slug() {
        let html = render_named_code("Alpha Block", Some("scp"));

        assert!(
            html.contains(r#"href="/local--code/scp:some-page/alpha-block""#),
            "{html}",
        );
    }

    #[test]
    fn named_code_link_treats_default_category_as_uncategorized() {
        let html = render_named_code("Alpha Block", Some("_default"));

        assert!(
            html.contains(r#"href="/local--code/some-page/alpha-block""#),
            "{html}",
        );
    }

    #[test]
    fn unnamed_code_block_has_no_link() {
        let html =
            render_code_page("[[code]]x[[/code]]", "some-page", None, Layout::Wikijump);

        assert!(html.contains("wj-code-panel"), "{html}");
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn code_link_suppressed_when_show_link_is_false() {
        let html = render_code_page(
            "[[code name=\"alpha\" link=\"false\"]]x[[/code]]",
            "some-page",
            None,
            Layout::Wikijump,
        );

        assert!(html.contains("wj-code-panel"), "{html}");
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn ineligible_code_link_names_have_no_link() {
        for name in ["", "12345", &"a".repeat(33)] {
            let html = render_named_code(name, None);
            assert!(!html.contains("wj-code-link"), "{name:?}: {html}");
        }
    }

    #[test]
    fn code_link_name_accepts_thirty_two_characters() {
        let name = "a".repeat(32);
        let html = render_named_code(&name, None);

        assert!(
            html.contains(&format!(r#"href="/local--code/some-page/{name}""#)),
            "{html}",
        );
    }

    #[test]
    fn code_link_name_length_counts_unicode_characters() {
        assert!(valid_code_link_name(&"é".repeat(32)));
        assert!(!valid_code_link_name(&"é".repeat(33)));
    }

    #[test]
    fn duplicate_code_link_names_only_first_block_links() {
        let html = render_code_page(
            "[[code name=\"dup\"]]a[[/code]]\n[[code name=\"dup\"]]b[[/code]]",
            "some-page",
            None,
            Layout::Wikijump,
        );

        assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
        assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
        assert!(
            html.contains(r#"href="/local--code/some-page/dup""#),
            "{html}",
        );
    }

    #[test]
    fn linkless_first_duplicate_code_link_name_suppresses_later_link() {
        let html = render_code_page(
            "[[code name=\"dup\" link=\"false\"]]a[[/code]]\n[[code name=\"dup\"]]b[[/code]]",
            "some-page",
            None,
            Layout::Wikijump,
        );

        assert!(!html.contains("wj-code-link"), "{html}");
    }

    fn assert_single_link_inside_footnote_list(html: &str) {
        assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
        let link = html.find("wj-code-link").expect("one code link");
        let footnote_list = html.find("wj-footnote-list").expect("footnote list");
        assert!(link > footnote_list, "{html}");
        assert!(
            html.contains(r#"href="/local--code/some-page/dup""#),
            "{html}",
        );
    }

    #[test]
    fn footnote_duplicate_links_source_owner() {
        for source in [
            "[[footnote]]\n[[code name=\"dup\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\"]]\nB\n[[/code]]",
            "[[footnote]][[code name=\"dup\"]]A[[/code]][[/footnote]]\n[[code name=\"dup\"]]B[[/code]]",
        ] {
            let html = render_code_page(source, "some-page", None, Layout::Wikijump);

            assert_eq!(html.matches("wj-code-panel").count(), 2, "{source}: {html}");
            assert_single_link_inside_footnote_list(&html);
        }
    }

    #[test]
    fn footnote_duplicate_owner_link_false_suppresses_all() {
        let html = render_code_page(
            "[[footnote]]\n[[code name=\"dup\" link=\"false\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\"]]\nB\n[[/code]]",
            "some-page",
            None,
            Layout::Wikijump,
        );

        assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn identical_duplicate_code_link_names_link_once() {
        let html = render_code_page(
            "[[code name=\"dup\"]]x[[/code]]\n[[code name=\"dup\"]]x[[/code]]",
            "some-page",
            None,
            Layout::Wikijump,
        );

        assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
        assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
        assert!(
            html.contains(r#"href="/local--code/some-page/dup""#),
            "{html}",
        );
    }

    #[test]
    fn linkfalse_nonowner_does_not_consume_owner_link() {
        let html = render_code_page(
            "[[footnote]]\n[[code name=\"dup\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\" link=\"false\"]]\nA\n[[/code]]",
            "some-page",
            None,
            Layout::Wikijump,
        );

        assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
        assert_single_link_inside_footnote_list(&html);
    }

    fn named_code(contents: &'static str, name: &'static str) -> CodeBlock<'static> {
        CodeBlock {
            contents: Cow::Borrowed(contents),
            name: Some(Cow::Borrowed(name)),
            ..Default::default()
        }
    }

    #[test]
    fn hand_built_tree_without_code_blocks_keeps_first_render_claim() {
        let info = page_info("some-page", None);
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![
                Element::Code(Box::new(named_code("a", "dup"))),
                Element::Code(Box::new(named_code("b", "dup"))),
            ],
            ..Default::default()
        };

        let html = HtmlRender.render(&tree, &info, &settings).body;

        assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
        let link = html.find("wj-code-link").expect("one code link");
        let first_body = html.find("<code>a</code>").expect("first body");
        assert!(link < first_body, "{html}");
    }

    #[test]
    fn code_block_identity_must_match_its_registry_entry() {
        let info = page_info("some-page", None);
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let block = named_code("a", "dup");
        let mut tree = SyntaxTree {
            elements: vec![Element::Code(Box::new(block.clone()))],
            code_blocks: vec![block],
            ..Default::default()
        };

        let html = HtmlRender.render(&tree, &info, &settings).body;
        assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");

        tree.code_blocks[0].contents = Cow::Borrowed("elsewhere");
        let html = HtmlRender.render(&tree, &info, &settings).body;
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn legacy_code_block_has_no_native_link() {
        let html = render_code_page(
            "[[code name=\"alpha\"]]x[[/code]]",
            "some-page",
            None,
            Layout::Wikidot,
        );

        assert!(html.contains("<div class=\"code\">"), "{html}");
        assert!(!html.contains("wj-code-panel"), "{html}");
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn named_code_link_requires_a_page_slug() {
        let html = render_code_page(
            "[[code name=\"alpha\"]]x[[/code]]",
            "",
            None,
            Layout::Wikijump,
        );

        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn named_code_link_is_suppressed_in_list_mode() {
        let html = render_code_page_in_mode(
            "[[code name=\"alpha\"]]x[[/code]]",
            "some-page",
            None,
            WikitextMode::List,
            Layout::Wikijump,
        );

        assert!(html.contains("wj-code-panel"), "{html}");
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn named_code_link_is_emitted_in_page_mode() {
        let html = render_code_page_in_mode(
            "[[code name=\"alpha\"]]x[[/code]]",
            "some-page",
            None,
            WikitextMode::Page,
            Layout::Wikijump,
        );

        assert!(
            html.contains(r#"href="/local--code/some-page/alpha""#),
            "{html}",
        );
    }

    struct NamedCodeIncluder;

    impl<'t> Includer<'t> for NamedCodeIncluder {
        type Error = std::convert::Infallible;

        fn include_pages(
            &mut self,
            includes: &[IncludeRef<'t>],
        ) -> Result<Vec<FetchedPage<'t>>, Self::Error> {
            Ok(includes
                .iter()
                .map(|include| FetchedPage {
                    page_ref: include.page_ref().clone(),
                    content: Some(Cow::Borrowed("[[code name=\"inc\"]]x[[/code]]")),
                })
                .collect())
        }

        fn no_such_include(
            &mut self,
            page_ref: &PageRef,
        ) -> Result<Cow<'t, str>, Self::Error> {
            Ok(Cow::Owned(format!("<MISSING-PAGE {page_ref}>")))
        }
    }

    fn expand_named_code_include(source: &str) -> String {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let (expanded, pages) =
            crate::include(source, &settings, NamedCodeIncluder, || unreachable!())
                .unwrap();
        assert_eq!(pages.len(), 1);
        expanded
    }

    #[test]
    fn page_mode_include_keeps_named_code_link() {
        let source = expand_named_code_include("[[include component:code]]");
        let html = render_code_page_in_mode(
            &source,
            "some-page",
            None,
            WikitextMode::Page,
            Layout::Wikijump,
        );

        assert!(
            html.contains(r#"href="/local--code/some-page/inc""#),
            "{html}",
        );
    }

    #[test]
    fn some_allowlist_suppresses_nonlisted_include_name() {
        let source = expand_named_code_include("[[include component:code]]");
        let allowed = HashSet::<String>::new();
        let html = render_code_page_with_allowlist(
            &source,
            "some-page",
            None,
            Layout::Wikijump,
            Some(&allowed),
        );

        assert!(html.contains("wj-code-panel"), "{html}");
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn some_allowlist_suppresses_collided_name_on_all_copies() {
        let included = expand_named_code_include("[[include component:code]]");
        let own_collision = "[[code name=\"inc\"]]own copy[[/code]]";
        let uncollided_own = "[[code name=\"own\"]]mine[[/code]]";
        let allowed = HashSet::from([String::from("own")]);

        for source in [
            format!("{included}\n{own_collision}\n{uncollided_own}"),
            format!("{own_collision}\n{included}\n{uncollided_own}"),
        ] {
            let html = render_code_page_with_allowlist(
                &source,
                "some-page",
                None,
                Layout::Wikijump,
                Some(&allowed),
            );

            assert_eq!(html.matches("wj-code-panel").count(), 3, "{html}");
            assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
            assert!(
                html.contains(r#"href="/local--code/some-page/own""#),
                "{html}",
            );
            assert!(
                !html.contains(r#"href="/local--code/some-page/inc""#),
                "{html}",
            );
        }
    }

    #[test]
    fn none_allowlist_preserves_source_order_owner_linking() {
        let html = render_code_page_with_allowlist(
            "[[footnote]]\n[[code name=\"dup\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\"]]\nB\n[[/code]]",
            "some-page",
            None,
            Layout::Wikijump,
            None,
        );

        assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
        assert_single_link_inside_footnote_list(&html);
    }

    #[test]
    fn allowlist_does_not_override_list_mode_suppression() {
        let allowed = HashSet::from([String::from("alpha")]);
        let html = render_code_page_in_mode_with_allowlist(
            "[[code name=\"alpha\"]]x[[/code]]",
            "some-page",
            None,
            WikitextMode::List,
            Layout::Wikijump,
            Some(&allowed),
        );

        assert!(html.contains("wj-code-panel"), "{html}");
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn allowlist_does_not_override_owner_link_false() {
        let allowed = HashSet::from([String::from("dup")]);
        let html = render_code_page_with_allowlist(
            "[[footnote]]\n[[code name=\"dup\" link=\"false\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\"]]\nB\n[[/code]]",
            "some-page",
            None,
            Layout::Wikijump,
            Some(&allowed),
        );

        assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    #[test]
    fn allowlist_matches_normalized_code_link_names() {
        let source = "[[code name=\"Alpha Block\"]]x[[/code]]";
        let normalized = HashSet::from([String::from("alpha-block")]);
        let html = render_code_page_with_allowlist(
            source,
            "some-page",
            None,
            Layout::Wikijump,
            Some(&normalized),
        );
        assert!(
            html.contains(r#"href="/local--code/some-page/alpha-block""#),
            "{html}",
        );

        let unnormalized = HashSet::from([String::from("Alpha Block")]);
        let html = render_code_page_with_allowlist(
            source,
            "some-page",
            None,
            Layout::Wikijump,
            Some(&unnormalized),
        );
        assert!(!html.contains("wj-code-link"), "{html}");
    }

    /// Refcorr183 (#409): consecutive spaces anywhere in `[[form]]` lines emit `&nbsp;&#32;`.
    #[test]
    fn wikidot_refcorr183_form_non_leading_consecutive_spaces() {
        let render = |source: &str| {
            let mut text = source.to_owned();
            crate::preprocess(&mut text);
            let tokens = crate::tokenize(&text);
            let page = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                Layout::Wikidot,
            );
            let (tree, _) = crate::parse(&tokens, &page, &settings).into();
            use crate::render::Render;
            crate::render::html::HtmlRender
                .render(&tree, &page, &settings)
                .body
        };
        for (source, expected) in [
            (
                "[[form]]\na:  b   c\n[[/form]]",
                "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">a:&nbsp;&#32;b&nbsp;&#32;&#32;c</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
            ),
            (
                "[[form]]  \nx: 1\n[[/form]]",
                "<p><span style=\"white-space: pre-wrap;\">[[form]]&nbsp;&#32;</span><br />\n<span style=\"white-space: pre-wrap;\">x:&#32;1</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
            ),
            (
                "[[form]]\na:    b     c   \n[[/form]]",
                "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">a:&nbsp;&#32;&nbsp;&#32;b&nbsp;&#32;&nbsp;&#32;&#32;c&nbsp;&#32;&#32;</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
            ),
            (
                "[[form]]\n  a: 1\n   b: 2\n    c: 3\n[[/form]]",
                "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;a:&#32;1</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;&#32;b:&#32;2</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;&nbsp;&#32;c:&#32;3</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
            ),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }
}
