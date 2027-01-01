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
use crate::render::UrlPolicyOutcome;
use crate::render::email::{
    wikidot_obfuscated_email, wikidot_obfuscated_email_claimed,
    wikidot_obfuscated_email_described,
};
use crate::render::html::context::valid_code_link_name;
use crate::render::html::escape::{escape_wikidot_angle_raw, escape_wikidot_raw};
use crate::settings::WikitextMode;
use crate::tree::{AttributeMap, CodeBlock};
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
    if !ctx.resource_policy().mailto_enabled() {
        ctx.push_escaped_text(email);
        return;
    }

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
    if !ctx.resource_policy().mailto_enabled() {
        ctx.push_escaped_text(label);
        return;
    }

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

/// Resolves the store link for a named code block.
///
/// The caller-supplied allowlist is a provenance boundary: callers must omit
/// include-contributed and collision-unsafe normalized names. FTML cannot
/// recover that provenance from an expanded tree, so omitting a collided name
/// fails closed and suppresses the link on every copy.
fn code_link_url(
    ctx: &mut HtmlContext,
    block: &CodeBlock,
    render_index: std::num::NonZeroUsize,
) -> Option<String> {
    let name = block
        .name
        .as_deref()
        .filter(|name| valid_code_link_name(name))?;
    if ctx.settings().mode == WikitextMode::List
        || block.show_link == Some(false)
        || !ctx.code_link_name_allowed(name)
    {
        return None;
    }

    let index = if ctx.has_code_block_registry() {
        let (index, owner) = ctx.code_block_owner(name)?;
        if owner.show_link == Some(false)
            || owner.contents != block.contents
            || owner.language != block.language
        {
            return None;
        }
        index
    } else {
        render_index
    };

    if !ctx.claim_code_block_name(name) {
        return None;
    }
    match ctx
        .resource_policy()
        .resolve_code_block_link(block, index, ctx.info())
    {
        UrlPolicyOutcome::Default if ctx.info().page.is_empty() => return None,
        UrlPolicyOutcome::Default => {}
        UrlPolicyOutcome::Deny => return None,
        UrlPolicyOutcome::Replace(url) => {
            return Some(normalize_href(&url, None).into_owned());
        }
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

pub fn render_code(ctx: &mut HtmlContext, block: &CodeBlock) {
    let language = block.language.as_deref();
    let contents = &block.contents;
    debug!(
        "Rendering code block (language {})",
        language.unwrap_or("<none>"),
    );

    if ctx.layout().legacy() {
        render_wikidot_code(
            ctx,
            language,
            contents,
            &block.wikidot_block_open_elements,
            &block.wikidot_label_spans,
            &block.wikidot_code_format_wrappers,
        );
        return;
    }

    let index = ctx.next_code_snippet_index();
    let code_url = code_link_url(ctx, block, index);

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
                if block.show_lines.unwrap_or(true) {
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

pub(crate) use ftml_render::highlight::escape_wikidot_code;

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
    let contents = crate::parsing::discard_wikidot_controls(contents);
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
                    && ftml_render::highlight::is_highlighted_language(language)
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
                    match ftml_render::highlight::highlight_code(language, contents) {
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

    #[test]
    fn code_link_name_length_counts_unicode_characters() {
        assert!(valid_code_link_name(&"é".repeat(32)));
        assert!(!valid_code_link_name(&"é".repeat(33)));
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Handle;
    use crate::render::html::output::HtmlOutput;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::BibliographyList;
    use crate::tree::InlineFormatKind;

    #[test]
    fn text_render_helpers_cover_wikijump_and_email_escapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let bibliographies = BibliographyList::new();
        let elements: [Element<'_>; 0] = [];
        let footnotes: [Vec<Element<'_>>; 0] = [];
        let handle = Handle;
        let mut ctx = HtmlContext::new(
            &page_info,
            &handle,
            &settings,
            &elements,
            &footnotes,
            &bibliographies,
            0,
        );
        render_form_line(&mut ctx, "line");
        render_wikitext_raw(&mut ctx, "raw");
        render_wikitext_angle_raw(&mut ctx, "<angle>");
        render_email(&mut ctx, "a@b.example");
        render_email_described(&mut ctx, "a@b.example", "label", None, &[]);
        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains("wj-raw"));
        assert!(output.body.contains("wj-email"));
        assert_eq!(escape_wikidot_email("a&b<c>d"), "a&amp;b&lt;c&gt;d");
    }

    #[test]
    fn wikidot_code_contents_cover_all_format_wrappers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let bibliographies = BibliographyList::new();
        let elements: [Element<'_>; 0] = [];
        let footnotes: [Vec<Element<'_>>; 0] = [];
        let handle = Handle;
        let wrappers = [
            InlineFormatKind::Bold,
            InlineFormatKind::Italics,
            InlineFormatKind::Underline,
            InlineFormatKind::Strikethrough,
            InlineFormatKind::Superscript,
            InlineFormatKind::Subscript,
            InlineFormatKind::Monospace,
        ];
        for kind in wrappers {
            let mut ctx = HtmlContext::new(
                &page_info,
                &handle,
                &settings,
                &elements,
                &footnotes,
                &bibliographies,
                0,
            );
            let label_spans = [crate::tree::AttributeMap::new()];
            render_wikidot_code_contents(&mut ctx, &label_spans, &[kind], &mut |ctx| {
                ctx.push_raw_str("body");
            });
            let output = HtmlOutput::from(ctx);
            assert!(output.body.contains("body"));
            assert!(output.body.contains("<span"));
        }
    }

    #[test]
    fn render_code_handles_missing_language_and_names() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let bibliographies = BibliographyList::new();
        let elements: [Element<'_>; 0] = [];
        let footnotes: [Vec<Element<'_>>; 0] = [];
        let handle = Handle;
        let mut ctx = HtmlContext::new(
            &page_info,
            &handle,
            &settings,
            &elements,
            &footnotes,
            &bibliographies,
            0,
        );
        render_code(
            &mut ctx,
            &CodeBlock {
                contents: "plain code".into(),
                show_lines: Some(false),
                show_link: Some(false),
                ..CodeBlock::default()
            },
        );
        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains("plain code"));
    }
}
