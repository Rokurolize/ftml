/*
 * render/html/element/container.rs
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

use super::iframe::{
    render_legacy_iframe, render_wikidot_heading_contents, render_wikidot_inline_html_run,
};
use super::prelude::*;
use crate::tree::{
    ColorElement, Container, ContainerType, Embed, HtmlTag, WIKIDOT_EMPTY_QUOTE_MARKER,
    WIKIDOT_EMPTY_VALUE_ATTRIBUTE_MARKER, WIKIDOT_FOOTNOTE_LITERAL_DIV_FORMAT_MARKER,
    WIKIDOT_GENERATED_EMPTY_CLASS_MARKER, WIKIDOT_HEADING_BARRIER_MARKER,
    WIKIDOT_HEADING_EMPTIED_MARKER, WIKIDOT_HEADING_REOPEN_MARKER,
    WIKIDOT_HEADING_SWALLOWED_TOC_MARKER, WIKIDOT_QUOTE_LIST_REPAIR_MARKER,
    WIKIDOT_TAB_PANEL_MARKER, WikidotInternalFlags,
};

pub fn render_container(ctx: &mut HtmlContext, container: &Container) {
    debug!("Rendering container '{}'", container.ctype().name());

    if super::link::render_wikidot_paragraph_anchor_iframe(ctx, container) {
        return;
    }

    if super::link::render_wikidot_paragraph_anchor_html(ctx, container) {
        return;
    }

    if render_wikidot_split_tab_panel(ctx, container) {
        return;
    }

    if render_wikidot_unclosed_blockquote(ctx, container) {
        return;
    }

    if render_wikidot_unclosed_div(ctx, container) {
        return;
    }

    if render_plain_div_chain(ctx, container) {
        return;
    }

    if render_embed_error_container(ctx, container)
        || render_wikidot_embed_paragraph(ctx, container)
    {
        return;
    }

    match container.ctype() {
        ContainerType::RubyText => {
            ctx.html().rp().contents("(");
            render_container_internal(ctx, container);
            ctx.html().rp().contents(")");
        }

        _ => render_container_internal(ctx, container),
    }
}

/// A tab panel that live renders as a bare div in a later quote segment of a
/// split tabview: `<div id="wiki-tab-0-N" style="display:none">…</div>`. The
/// parser marks the container; the marker never reaches output.
fn wikidot_unclosed_blockquote_levels(elements: &[Element]) -> usize {
    match elements.last() {
        Some(Element::Table(table)) => table
            .attributes
            .get()
            .get(crate::tree::WIKIDOT_UNCLOSED_BLOCKQUOTE_MARKER)
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0),
        Some(Element::Container(child)) if child.ctype() == ContainerType::Blockquote => {
            wikidot_unclosed_blockquote_levels(child.elements()).saturating_sub(1)
        }
        _ => 0,
    }
}

fn render_wikidot_unclosed_blockquote(
    ctx: &mut HtmlContext,
    container: &Container,
) -> bool {
    if !ctx.layout().legacy() || container.ctype() != ContainerType::Blockquote {
        return false;
    }
    if wikidot_unclosed_blockquote_levels(container.elements()) == 0 {
        return false;
    }
    ctx.push_raw_str("<blockquote>");
    render_elements(ctx, container.elements());
    true
}

fn render_wikidot_unclosed_div(ctx: &mut HtmlContext, container: &Container) -> bool {
    if !ctx.layout().legacy() || container.ctype() != ContainerType::Div {
        return false;
    }
    if !container
        .attributes()
        .get()
        .contains_key(crate::tree::WIKIDOT_UNCLOSED_DIV_MARKER)
    {
        return false;
    }
    let mut attributes = container.attributes().clone();
    attributes.remove(crate::tree::WIKIDOT_UNCLOSED_DIV_MARKER);
    let mut tag = ctx.html().div();
    tag.attr(attr!(;; &attributes));
    tag.omit_close();
    tag.inner(|ctx| {
        render_elements(ctx, container.elements());
    });
    true
}

fn render_wikidot_split_tab_panel(ctx: &mut HtmlContext, container: &Container) -> bool {
    if container.ctype() != ContainerType::Div {
        return false;
    }
    let Some(index) = container.attributes().get().get(WIKIDOT_TAB_PANEL_MARKER) else {
        return false;
    };
    if !ctx.layout().legacy() {
        ctx.html().div().contents(container.elements());
        return true;
    }
    let index = index.parse::<usize>().unwrap_or(0);
    let id = format!("wiki-tab-0-{index}");
    ctx.html()
        .div()
        .attr(attr!("id" => &id, "style" => "display:none"))
        .contents(container.elements());
    true
}

fn render_embed_error_container(ctx: &mut HtmlContext, container: &Container) -> bool {
    let [Element::Embed(embed)] = container.elements() else {
        return false;
    };
    let Embed::Candidate(candidate) = embed.as_ref() else {
        return false;
    };
    if container.ctype() != ContainerType::Div
        || candidate.fallback != crate::tree::EmbedFallback::ErrorBlock
        || !container
            .attributes()
            .get()
            .get("class")
            .is_some_and(|class| class == "error-block")
    {
        return false;
    }
    super::embed::resolve_legacy_embed(ctx, candidate).render(ctx, false);
    true
}

fn render_wikidot_embed_paragraph(ctx: &mut HtmlContext, container: &Container) -> bool {
    use super::embed::{LegacyEmbedOutput, resolve_legacy_embed};

    if !ctx.layout().legacy() || container.ctype() != ContainerType::Paragraph {
        return false;
    }
    let elements = container.elements();
    let candidates: Vec<_> = elements
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            let Element::Embed(embed) = element else {
                return None;
            };
            let output = match embed.as_ref() {
                Embed::Candidate(candidate) => resolve_legacy_embed(ctx, candidate),
                Embed::Iframe { html, .. } if html.is_empty() => LegacyEmbedOutput::Empty,
                _ => return None,
            };
            Some((index, output))
        })
        .collect();
    if candidates.is_empty() {
        return false;
    }

    let draw_paragraph =
        |ctx: &mut HtmlContext, start, end, outputs: &[(usize, LegacyEmbedOutput)]| {
            let mut paragraph = ctx.html().tag("p");
            paragraph
                .attr(attr!(;; container.attributes()))
                .inner(|ctx| {
                    let mut position = start;
                    for (index, output) in outputs {
                        render_elements(ctx, &elements[position..*index]);
                        if let LegacyEmbedOutput::Html(html) = output {
                            ctx.push_raw_str(html);
                        }
                        position = index + 1;
                    }
                    render_contents_dropping_final_break_newline(
                        ctx,
                        &elements[position..end],
                    );
                });
        };
    let mut start = 0;
    let mut first_output = 0;
    for (position, (index, output)) in candidates.iter().enumerate() {
        if !matches!(output, LegacyEmbedOutput::Error) {
            continue;
        }
        let end = if *index > start
            && matches!(
                elements[index - 1],
                Element::LineBreak | Element::LineBreaks(_)
            ) {
            index - 1
        } else {
            *index
        };
        let pending = &candidates[first_output..position];
        if end > start
            && (pending.len() < end - start
                || pending
                    .iter()
                    .any(|(_, output)| matches!(output, LegacyEmbedOutput::Html(_))))
        {
            draw_paragraph(ctx, start, end, pending);
        }
        LegacyEmbedOutput::Error.render(ctx, false);
        start = index + 1;
        if matches!(
            elements.get(start),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            start += 1;
        }
        first_output = position + 1;
    }
    let pending = &candidates[first_output..];
    if pending.len() < elements.len() - start
        || pending
            .iter()
            .any(|(_, output)| matches!(output, LegacyEmbedOutput::Html(_)))
    {
        draw_paragraph(ctx, start, elements.len(), pending);
    }
    true
}

fn render_plain_div_chain(ctx: &mut HtmlContext, container: &Container) -> bool {
    if container.ctype() != ContainerType::Div || !container.attributes().get().is_empty()
    {
        return false;
    }

    let mut current = container;
    let mut depth = 0usize;
    loop {
        ctx.push_raw_str("<div>");
        depth += 1;

        match current.elements() {
            [Element::Container(child)]
                if child.ctype() == ContainerType::Div
                    && child.attributes().get().is_empty() =>
            {
                current = child;
            }
            elements => {
                render_elements(ctx, elements);
                break;
            }
        }
    }

    for _ in 0..depth {
        ctx.push_raw_str("</div>");
    }
    true
}

pub fn render_container_internal(ctx: &mut HtmlContext, container: &Container) {
    let layout = ctx.layout();
    if layout.legacy()
        && let ContainerType::Header(heading) = container.ctype()
        && heading.has_toc
        && container
            .attributes()
            .get()
            .contains_key(WIKIDOT_HEADING_SWALLOWED_TOC_MARKER)
    {
        let _ = container.ctype().html_tag(layout, ctx);
        return;
    }
    if layout.legacy()
        && let ContainerType::Header(heading) = container.ctype()
        && !heading.has_toc
        && !container.attributes().get().contains_key("id")
        && container.elements().is_empty()
        && (container
            .attributes()
            .get()
            .contains_key(WIKIDOT_HEADING_BARRIER_MARKER)
            || container
                .attributes()
                .get()
                .contains_key(WIKIDOT_HEADING_REOPEN_MARKER))
    {
        return;
    }
    let wikidot_prev_sibling_is_table = ctx.wikidot_prev_sibling_is_table();
    let tag_spec = container.ctype().html_tag(layout, ctx);

    let random_id = choose_id(ctx, &tag_spec);

    let mut tag = ctx.html().tag(tag_spec.tag());

    let mut generated_class_attributes = None;
    let mut empty_quote_attributes = None;
    let mut explicit_empty_value_attributes = None;
    let preserve_generated_empty_class = layout.legacy()
        && container.ctype() == ContainerType::Span
        && container
            .attributes()
            .get()
            .contains_key(WIKIDOT_GENERATED_EMPTY_CLASS_MARKER);
    // An ejected tabview leaves an empty blockquote run in live; the marker
    // keeps it through tree cleanup and never reaches the output.
    let strip_empty_quote_marker = container
        .attributes()
        .get()
        .contains_key(WIKIDOT_EMPTY_QUOTE_MARKER);
    let strip_quote_list_repair_marker = container
        .attributes()
        .get()
        .contains_key(WIKIDOT_QUOTE_LIST_REPAIR_MARKER);
    // Attributes whose Wikidot head value evaluated to empty are emitted as
    // `key=""` by live, unlike attributes live omits entirely.
    let explicit_empty_value_names = layout.legacy().then(|| {
        container
            .attributes()
            .get()
            .get(WIKIDOT_EMPTY_VALUE_ATTRIBUTE_MARKER)
            .map(|names| {
                names
                    .split(' ')
                    .filter(|name| {
                        !name.is_empty()
                            && name.chars().all(|character| {
                                character.is_ascii_alphanumeric() || character == '-'
                            })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    let preserve_explicit_empty_values = explicit_empty_value_names
        .as_ref()
        .is_some_and(|names| !names.is_empty());
    let bytes = container.attributes().get();
    let strip_heading_collapsible_body = bytes
        .get(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER)
        .is_some()
        || bytes
            .get(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER)
            .is_some()
        || bytes
            .get(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_TAIL_PARAGRAPH_MARKER)
            .is_some()
        || bytes
            .get(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER)
            .is_some();
    let footnote_literal_div_format = layout.legacy()
        && bytes
            .get(WIKIDOT_FOOTNOTE_LITERAL_DIV_FORMAT_MARKER)
            .is_some();
    let id_span_wrapper_div = layout.legacy()
        && container.ctype() == ContainerType::Div
        && bytes.get("data-ftml-id-span-wrapper").is_some();
    let heading_barrier = layout.legacy()
        && matches!(container.ctype(), ContainerType::Header(_))
        && (container
            .attributes()
            .get()
            .contains_key(WIKIDOT_HEADING_BARRIER_MARKER)
            || container
                .attributes()
                .get()
                .contains_key(WIKIDOT_HEADING_REOPEN_MARKER));
    let heading_emptied = layout.legacy()
        && matches!(container.ctype(), ContainerType::Header(_))
        && container
            .attributes()
            .get()
            .contains_key(WIKIDOT_HEADING_EMPTIED_MARKER);
    let mut heading_barrier_attributes = None;
    let attributes = if heading_barrier || heading_emptied {
        let mut attributes = container.attributes().clone();
        attributes.remove(WIKIDOT_HEADING_BARRIER_MARKER);
        attributes.remove(WIKIDOT_HEADING_REOPEN_MARKER);
        attributes.remove(WIKIDOT_HEADING_EMPTIED_MARKER);
        heading_barrier_attributes.insert(attributes)
    } else if preserve_generated_empty_class {
        let mut attributes = container.attributes().clone();
        attributes.remove(WIKIDOT_GENERATED_EMPTY_CLASS_MARKER);
        generated_class_attributes.insert(attributes)
    } else if strip_empty_quote_marker {
        let mut attributes = container.attributes().clone();
        attributes.remove(WIKIDOT_EMPTY_QUOTE_MARKER);
        empty_quote_attributes.insert(attributes)
    } else if strip_quote_list_repair_marker {
        let mut attributes = container.attributes().clone();
        attributes.remove(WIKIDOT_QUOTE_LIST_REPAIR_MARKER);
        empty_quote_attributes.insert(attributes)
    } else if strip_heading_collapsible_body {
        let mut attributes = container.attributes().clone();
        attributes.remove(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER);
        attributes.remove(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER);
        attributes.remove(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_TAIL_PARAGRAPH_MARKER);
        attributes.remove(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER);
        empty_quote_attributes.insert(attributes)
    } else if footnote_literal_div_format {
        let mut attributes = container.attributes().clone();
        attributes.remove(WIKIDOT_FOOTNOTE_LITERAL_DIV_FORMAT_MARKER);
        empty_quote_attributes.insert(attributes)
    } else if id_span_wrapper_div {
        let mut attributes = container.attributes().clone();
        attributes.remove("data-ftml-id-span-wrapper");
        empty_quote_attributes.insert(attributes)
    } else if preserve_explicit_empty_values {
        let mut attributes = container.attributes().clone();
        attributes.remove(WIKIDOT_EMPTY_VALUE_ATTRIBUTE_MARKER);
        for name in explicit_empty_value_names.iter().flatten() {
            attributes.remove(name);
        }
        explicit_empty_value_attributes.insert(attributes)
    } else {
        container.attributes()
    };

    match tag_spec {
        HtmlTag::Tag(_) => tag.attr(attr!(
            "class" => ""; if preserve_generated_empty_class;;
            attributes,
        )),
        HtmlTag::TagAndClass { class, .. } => tag.attr(attr!(
            "class" => class;;
            attributes,
        )),
        HtmlTag::TagAndStyle { style, .. } => tag.attr(attr!(
            "style" => style;;
            attributes,
        )),
        HtmlTag::TagAndId { id, .. } => {
            let id = random_id.as_deref().unwrap_or(&id);
            tag.attr(attr!("id" => id;; attributes))
        }
    };

    if preserve_explicit_empty_values {
        for name in explicit_empty_value_names.iter().flatten() {
            tag.attr_single_quoted(name, &[]);
        }
    }

    if layout.legacy() && wikidot_inline_container_folds_html(container) {
        tag.inner(|ctx| render_wikidot_inline_html_run(ctx, container.elements()));
    } else if layout.legacy() && matches!(container.ctype(), ContainerType::Header(_)) {
        if heading_barrier
            || container.elements().is_empty()
            || has_wikidot_heading_label_span(container.elements())
        {
            tag.contents(container.elements());
        } else {
            tag.inner(|ctx| {
                ctx.html().span().inner(|ctx| {
                    render_wikidot_heading_contents(ctx, container.elements());
                });
            });
        }
    } else if layout.legacy()
        && container.has_internal_flag(WikidotInternalFlags::BLOCKQUOTE_BLOCK_NEWLINES)
    {
        tag.inner(|ctx| {
            ctx.push_raw('\n');
            render_elements(ctx, container.elements());
            if !ctx.buffer().ends_with('\n') {
                ctx.push_raw('\n');
            }
        });
    } else if layout.legacy()
        && container.ctype() == ContainerType::Blockquote
        && let Some(elements) = wikidot_break_only_paragraph(container.elements())
    {
        tag.inner(|ctx| {
            render_contents_dropping_final_break_newline(ctx, elements);
        });
    } else if layout.legacy()
        && container.ctype() == ContainerType::Paragraph
        && let Some(elements) = wikidot_peel_break_only_span_paragraph(
            container.elements(),
            wikidot_prev_sibling_is_table,
        )
    {
        tag.contents(elements);
    } else if id_span_wrapper_div
        && let Some(id_span) = wikidot_nested_empty_id_span(container.elements())
    {
        tag.inner(|ctx| {
            render_container(ctx, id_span);
            render_contents_dropping_final_break_newline(ctx, container.elements());
        });
    } else if layout.legacy()
        && container.ctype() == ContainerType::Div
        && !footnote_literal_div_format
    {
        tag.inner(|ctx| {
            render_wikidot_div_contents_dropping_final_break_newline(
                ctx,
                container.elements(),
            );
        });
    } else if layout.legacy()
        && matches!(container.ctype(), ContainerType::Span | ContainerType::Size)
        && wikidot_iframe_break_tail(container.elements()).is_some()
    {
        tag.inner(|ctx| {
            render_wikidot_span_iframe_tail(ctx, container.elements());
        });
    } else if layout.legacy()
        && container_trailing_break_drops_newline(container.ctype())
        && !footnote_literal_div_format
    {
        tag.inner(|ctx| {
            render_contents_dropping_final_break_newline(ctx, container.elements());
        });
    } else {
        tag.contents(container.elements());
    }
}

/// In a span/size container, an iframe whose following siblings are only
/// line breaks swallows those breaks as its inner content in live
/// Wikidot: the breaks render inside the iframe element, not after it
/// (opus-med-1 wf-sizespan iframe family).
fn wikidot_iframe_break_tail<'a, 't>(
    elements: &'a [Element<'t>],
) -> Option<(&'a [Element<'t>], &'a Element<'t>, &'a [Element<'t>])> {
    let index = elements
        .iter()
        .position(|element| matches!(element, Element::Iframe { .. }))?;
    let tail = &elements[index + 1..];
    let has_break = tail
        .iter()
        .any(|element| matches!(element, Element::LineBreak | Element::LineBreaks(_)));
    let break_only = tail.iter().all(|element| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(element, Element::Text(text) if text.trim().is_empty())
    });
    (has_break && break_only).then_some((&elements[..index], &elements[index], tail))
}

fn render_wikidot_span_iframe_tail(ctx: &mut HtmlContext, elements: &[Element]) {
    let Some((prefix, iframe, tail)) = wikidot_iframe_break_tail(elements) else {
        render_elements(ctx, elements);
        return;
    };
    render_elements(ctx, prefix);
    render_legacy_iframe(ctx, iframe, tail);
}

/// A Wikidot blockquote whose whole body is one paragraph of line breaks is
/// emitted without the paragraph wrapper: live renders the breaks directly
/// inside the quote, not a paragraph shell.
fn wikidot_break_only_paragraph<'a, 't>(
    elements: &'a [Element<'t>],
) -> Option<&'a [Element<'t>]> {
    let [Element::Container(paragraph)] = elements else {
        return None;
    };
    if paragraph.ctype() != ContainerType::Paragraph {
        return None;
    }
    let elements = paragraph.elements();
    (!elements.is_empty()
        && elements.iter().all(|element| {
            matches!(element, Element::LineBreak | Element::LineBreaks(_))
        }))
    .then_some(elements)
}

fn wikidot_peel_break_only_span_paragraph<'a, 't>(
    elements: &'a [Element<'t>],
    prev_sibling_is_table: bool,
) -> Option<&'a [Element<'t>]> {
    if !prev_sibling_is_table {
        return None;
    }
    if elements.len() != 1 {
        return None;
    }
    let Element::Container(span) = &elements[0] else {
        return None;
    };
    if span.ctype() != ContainerType::Span || !wikidot_break_only_span_tree(&elements[0])
    {
        return None;
    }
    Some(span.elements())
}

fn wikidot_break_only_span_tree(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if container.ctype() != ContainerType::Span {
        return false;
    }
    let elements = container.elements();
    !elements.is_empty()
        && elements.iter().all(|child| {
            matches!(child, Element::LineBreak | Element::LineBreaks(_))
                || wikidot_break_only_span_tree(child)
        })
}

fn wikidot_nested_empty_id_span<'a, 't>(
    elements: &'a [Element<'t>],
) -> Option<&'a Container<'t>> {
    let first = elements.first()?;
    let Element::Container(child) = first else {
        return None;
    };
    if child.ctype() != ContainerType::Div {
        return None;
    }
    if let [Element::Container(span)] = child.elements()
        && span.ctype() == ContainerType::Span
        && span.elements().iter().all(|el| {
            matches!(
                el,
                Element::Partial(
                    crate::tree::PartialElement::WikidotEmptyInlineOwner
                        | crate::tree::PartialElement::WikidotEmptyRawSpan
                )
            )
        })
        && span.attributes().get().contains_key("id")
    {
        return Some(span);
    }
    wikidot_nested_empty_id_span(child.elements())
}

fn render_wikidot_div_contents_dropping_final_break_newline(
    ctx: &mut HtmlContext,
    elements: &[Element],
) {
    let has_spurious_space_before_note = elements.windows(4).any(|w| {
        matches!(w[0], Element::LineBreak | Element::LineBreaks(_))
            && matches!(&w[1], Element::Text(t) if !t.is_empty() && t.bytes().all(|b| matches!(b, b' ' | b'\t')))
            && matches!(&w[2], Element::Text(t) if t.as_ref() == "\n")
            && matches!(&w[3], Element::Container(c) if c.ctype() == ContainerType::Note)
    });
    if !has_spurious_space_before_note {
        render_contents_dropping_final_break_newline(ctx, elements);
        return;
    }
    let mut i = 0;
    while i < elements.len() {
        if i + 3 < elements.len()
            && matches!(elements[i], Element::LineBreak | Element::LineBreaks(_))
            && matches!(&elements[i + 1], Element::Text(t) if !t.is_empty() && t.bytes().all(|b| matches!(b, b' ' | b'\t')))
            && matches!(&elements[i + 2], Element::Text(t) if t.as_ref() == "\n")
            && matches!(&elements[i + 3], Element::Container(c) if c.ctype() == ContainerType::Note)
        {
            render_elements(ctx, &elements[i..=i]);
            i += 3;
            continue;
        }
        if i + 1 == elements.len() {
            render_contents_dropping_final_break_newline(ctx, &elements[i..=i]);
        } else {
            render_elements(ctx, &elements[i..=i]);
        }
        i += 1;
    }
}

fn wikidot_inline_container_folds_html(container: &Container) -> bool {
    matches!(container.ctype(), ContainerType::Span | ContainerType::Size)
        && container
            .elements()
            .iter()
            .any(|element| matches!(element, Element::Html { .. }))
}

/// Render `elements` into the already-open tag, dropping the newline that
/// `render_line_break()` appends after a break when that break is the run's
/// final element. Live writes `<br />\n` only when content follows the break,
/// and never between a break and the closing tag that ends the run; the inline
/// containers that mirror live's byte strip it through this helper.
pub(super) fn split_final_line_break<'a, 't>(
    elements: &'a [Element<'t>],
) -> (u32, &'a [Element<'t>]) {
    match elements.split_last() {
        Some((Element::LineBreak, rest)) => (1, rest),
        Some((Element::LineBreaks(amount), rest)) => (amount.get(), rest),
        _ => (0, elements),
    }
}

pub(super) fn render_trailing_break(ctx: &mut HtmlContext, final_break: u32) {
    for _ in 1..final_break {
        super::render_line_break(ctx);
    }

    ctx.html().br();
}

pub(super) fn render_contents_dropping_final_break_newline(
    ctx: &mut HtmlContext,
    elements: &[Element],
) {
    let (final_break, rest) = split_final_line_break(elements);
    if final_break == 0 {
        render_elements(ctx, elements);
        return;
    }

    render_elements(ctx, rest);
    render_trailing_break(ctx, final_break);
}

/// Containers whose content mirrors live's trailing-break byte. Live
/// writes `<br />` with no following newline immediately before a closing tag,
/// while FTML's break emitter always appends `\n`; these containers strip it.
/// Verified per container on saved pages (harvest-szbyte for the inline set;
/// the item-93 confirmation pass for paragraph, blockquote, div, note, align).
fn container_trailing_break_drops_newline(ctype: ContainerType) -> bool {
    matches!(
        ctype,
        ContainerType::Bold
            | ContainerType::Italics
            | ContainerType::Monospace
            | ContainerType::Size
            | ContainerType::Span
            | ContainerType::Strikethrough
            | ContainerType::Superscript
            | ContainerType::Subscript
            | ContainerType::Underline
            | ContainerType::Paragraph
            | ContainerType::Blockquote
            | ContainerType::Div
            | ContainerType::Note
            | ContainerType::Align(_)
    )
}

fn has_wikidot_heading_label_span(elements: &[Element]) -> bool {
    if let [element] = elements {
        match element {
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Span
                        | ContainerType::Size
                        | ContainerType::HeadingLabel
                ) =>
            {
                if container.ctype() == ContainerType::HeadingLabel {
                    true
                } else {
                    has_wikidot_heading_label_span(container.elements())
                }
            }
            Element::Anchor { elements, .. } => has_wikidot_heading_label_span(elements),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                has_wikidot_heading_label_span(elements)
            }
            _ => false,
        }
    } else {
        false
    }
}

pub fn render_color(
    ctx: &mut HtmlContext,
    color: &str,
    background: bool,
    elements: &[Element],
) {
    debug!("Rendering color container (color '{color}')");

    let property = if background {
        "background-color"
    } else {
        "color"
    };
    let style = if ctx.layout().legacy() {
        if color.is_empty() {
            format!("{property}:")
        } else {
            format!("{property}: {color}")
        }
    } else {
        format!("{property}: {color};")
    };
    ctx.html()
        .span()
        .attr(attr!("style" => &style))
        .inner(|ctx| match elements.split_last() {
            Some((Element::LineBreak, rest)) if ctx.layout().legacy() => {
                render_elements(ctx, rest);
                ctx.html().br();
            }
            _ => render_elements(ctx, elements),
        });
}

fn choose_id(ctx: &mut HtmlContext, tag_spec: &HtmlTag) -> Option<String> {
    if matches!(tag_spec, HtmlTag::TagAndId { .. }) && !ctx.settings().use_true_ids {
        Some(ctx.random().generate_html_id())
    } else {
        None
    }
}

#[test]
fn container_rendering_covers_special_tag_variants() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        Alignment, AttributeMap, Container, Heading, HeadingLevel, SyntaxTree,
    };

    let page_info = PageInfo::dummy();
    let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

    let wikijump_tree = SyntaxTree {
        elements: vec![
            Element::Container(Box::new(Container::new(
                ContainerType::RubyText,
                vec![Element::Text(cow!("go"))],
                AttributeMap::new(),
            ))),
            Element::Container(Box::new(Container::new(
                ContainerType::Monospace,
                vec![Element::Text(cow!("mono"))],
                AttributeMap::new(),
            ))),
            Element::Container(Box::new(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::Two,
                    has_toc: true,
                }),
                vec![Element::Text(cow!("Heading"))],
                AttributeMap::new(),
            ))),
        ],
        ..SyntaxTree::default()
    };
    let wikijump_output = HtmlRender.render(&wikijump_tree, &page_info, &wikijump);

    assert!(
        wikijump_output
            .body
            .contains("<rp>(</rp><rt>go</rt><rp>)</rp>")
    );
    assert!(
        wikijump_output
            .body
            .contains(r#"<code class="wj-monospace">mono</code>"#)
    );
    assert!(
        wikijump_output
            .body
            .contains(r#"<h2 id="toc0">Heading</h2>"#)
    );

    let wikidot = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let wikidot_tree = SyntaxTree {
        elements: vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Align(Alignment::Right),
                vec![Element::Text(cow!("right"))],
                AttributeMap::new(),
            ))),
            Element::Container(Box::new(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::Two,
                    has_toc: true,
                }),
                vec![Element::Text(cow!("Heading"))],
                AttributeMap::new(),
            ))),
        ],
        ..SyntaxTree::default()
    };
    let wikidot_output = HtmlRender.render(&wikidot_tree, &page_info, &wikidot);

    assert_eq!(
        wikidot_output.body,
        r#"<div style="text-align: right;">right</div><h2 id="toc0"><span>Heading</span></h2>"#
    );
}

#[test]
fn wikidot_underline_uses_the_live_span_style_dom() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, Container, ContainerType, SyntaxTree};

    let page_info = PageInfo::dummy();
    let tree = SyntaxTree {
        elements: vec![Element::Container(Box::new(Container::new(
            ContainerType::Underline,
            vec![Element::Text(cow!("underlined"))],
            AttributeMap::new(),
        )))],
        ..SyntaxTree::default()
    };

    let wikidot = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

    assert_eq!(
        HtmlRender.render(&tree, &page_info, &wikidot).body,
        r#"<span style="text-decoration: underline;">underlined</span>"#,
    );
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &wikijump).body,
        "<u>underlined</u>",
    );
}

#[test]
fn choose_id_generates_random_ids_only_when_true_ids_are_disabled() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Handle;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::BibliographyList;

    let page_info = PageInfo::dummy();
    let handle = Handle;
    let bibliographies = BibliographyList::new();
    let tag_with_id = HtmlTag::with_id("h2", str!("toc0"));

    let mut random_id_settings =
        WikitextSettings::from_mode(WikitextMode::Draft, Layout::Wikijump);
    random_id_settings.use_true_ids = false;
    let mut random_id_ctx = HtmlContext::new(
        &page_info,
        &handle,
        &random_id_settings,
        &[],
        &[],
        &bibliographies,
        0,
    );
    assert_eq!(
        choose_id(&mut random_id_ctx, &tag_with_id).as_deref(),
        Some("wj-id-zvGvLlhGI6VEZFKj"),
    );

    let true_id_settings =
        WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let mut true_id_ctx = HtmlContext::new(
        &page_info,
        &handle,
        &true_id_settings,
        &[],
        &[],
        &bibliographies,
        0,
    );
    assert_eq!(choose_id(&mut true_id_ctx, &tag_with_id), None);
    assert_eq!(choose_id(&mut true_id_ctx, &HtmlTag::new("h2")), None);
}

#[test]
fn internal_ftml_markers_never_emit_as_html_attributes() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, BibliographyList, Container, ContainerType, Element, SyntaxTree,
        WIKIDOT_EMPTY_QUOTE_MARKER, WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER,
        WIKIDOT_QUOTE_LIST_REPAIR_MARKER, WIKIDOT_TAB_PANEL_MARKER,
    };

    let page_info = PageInfo::dummy();
    for layout in [Layout::Wikijump, Layout::Wikidot] {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        for marker in [
            WIKIDOT_TAB_PANEL_MARKER,
            WIKIDOT_EMPTY_QUOTE_MARKER,
            WIKIDOT_QUOTE_LIST_REPAIR_MARKER,
            WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER,
        ] {
            let mut attrs = AttributeMap::new();
            attrs.insert(marker, "1".into());
            let (tree, _) = SyntaxTree::from_element_result(
                vec![Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    vec![Element::Text("x".into())],
                    attrs,
                )))],
                vec![],
                (vec![], vec![]),
                vec![],
                (vec![], false),
                BibliographyList::new(),
                0,
            )
            .into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(!html.contains(marker), "{layout:?} leaked {marker}: {html}");
        }
    }
}

#[cfg(test)]
mod targeted_container_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, ColorElement, Container, ContainerType, Element, Heading,
        HeadingLevel, SyntaxTree,
    };

    #[test]
    fn reopen_marker_header_and_background_color_render() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut attributes = AttributeMap::new();
        attributes.insert_raw(cow!(crate::tree::WIKIDOT_HEADING_REOPEN_MARKER), cow!(""));
        let header = Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            Vec::new(),
            attributes,
        )));
        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: true,
            elements: vec![Element::Text(cow!("body"))],
            attributes: AttributeMap::new(),
        }));
        let tree = SyntaxTree {
            elements: vec![header, color],
            ..SyntaxTree::default()
        };
        let output = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!output.contains("<h1"), "{output}");
        assert!(output.contains("background-color: red"), "{output}");
    }
}
