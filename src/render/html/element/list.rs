/*
 * render/html/element/list.rs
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

use super::container::render_container;
use super::math::{render_math_block, wikidot_math_number_will_render};
use super::prelude::*;
use crate::tree::{
    AttributeMap, Container, ContainerType, ListItem, ListType, PartialElement,
    WIKIDOT_CROSSED_LIST, WIKIDOT_IMPLIED_LIST_MARKER, WIKIDOT_LIST_OPEN_ITEM_NO_NEWLINE,
    WikidotInternalFlags,
};

fn render_scope_math_pair(
    ctx: &mut HtmlContext,
    elements: &[Element],
    index: usize,
) -> bool {
    let Element::Container(container) = &elements[index] else {
        return false;
    };
    if !matches!(container.ctype(), ContainerType::Span | ContainerType::Size) {
        return false;
    }
    let Some(math) = elements.get(index + 1) else {
        return false;
    };
    let Element::Math(math_box) = math else {
        return false;
    };
    let crate::tree::MathElement {
        name,
        latex_source,
        environment,
        wikidot_block_open_elements,
        wikidot_label_spans,
        ..
    } = math_box.as_ref();
    if wikidot_label_spans.is_empty() {
        return false;
    }
    let Some(assigned) = ctx.wikidot_equation_number(std::ptr::from_ref(math) as usize)
    else {
        return false;
    };
    let number_will_render =
        wikidot_math_number_will_render(environment.as_deref(), latex_source);
    let mut children = container.elements().to_vec();
    let mut trailing_breaks = 0;
    for element in children.iter().rev() {
        match element {
            Element::LineBreak => trailing_breaks += 1,
            Element::LineBreaks(amount) => trailing_breaks += amount.get(),
            _ => break,
        }
    }
    for _ in trailing_breaks..2 {
        children.push(Element::LineBreak);
    }
    if number_will_render {
        children.push(Element::Partial(PartialElement::WikidotEquationNumber(
            assigned,
            Box::new(wikidot_block_open_elements.to_vec()),
        )));
    }
    let merged =
        Container::new(container.ctype(), children, container.attributes().clone());
    render_container(ctx, &merged);
    render_math_block(
        ctx,
        super::math::MathBlockRender {
            assigned_index: Some(assigned),
            name: name.as_deref(),
            latex_source,
            environment: environment.as_deref(),
            open_elements: wikidot_block_open_elements,
            label_spans: wikidot_label_spans,
            suppress_number: number_will_render,
            capture_eq: false,
        },
    );
    true
}

pub fn render_list(
    ctx: &mut HtmlContext,
    ltype: ListType,
    list_items: &[ListItem],
    attributes: &AttributeMap,
    unclosed: bool,
) {
    debug!(
        "Rendering list '{}' (items {})",
        ltype.name(),
        list_items.len(),
    );
    let list_tag = ltype.html_tag();
    let attributes_of_list = attributes.get();
    let mut tag = ctx.html().tag(list_tag);
    if unclosed {
        tag.omit_close();
    }

    tag.attr(attr!(;; attributes)).inner(|ctx| {
        if ctx.layout().legacy() {
            ctx.push_raw('\n');
        }
        for list_item in list_items {
            match list_item {
                ListItem::Elements {
                    elements,
                    attributes,
                } => {
                    let omit_item_close = unclosed
                        && attributes_of_list
                            .get(WIKIDOT_IMPLIED_LIST_MARKER)
                            .is_none_or(|marker| marker == WIKIDOT_CROSSED_LIST)
                        && list_items
                            .iter()
                            .rfind(|item| matches!(item, ListItem::Elements { .. }))
                            .is_some_and(|last| std::ptr::eq(last, list_item));
                    let omit_item_tail_newline = omit_item_close
                        && matches!(
                            elements.last(),
                            Some(Element::Container(container))
                                if container.ctype() == ContainerType::Paragraph
                        );
                  {
                    let mut li = ctx.html().li();
                    li.attr(attr!(;; attributes));
                    if omit_item_close {
                        li.omit_close();
                    }
                    li.inner(|ctx| {
                        let mut index = 0;
                        let mut prev_was_aligned_image = false;
                        let mut prev_was_paragraph = false;
                        let mut prev_was_break = false;
                        let mut prev_was_nested_list = false;
                        while index < elements.len() {
                            if ctx.layout().legacy()
                                && render_scope_math_pair(ctx, elements, index)
                            {
                                prev_was_break = false;
                                prev_was_nested_list = false;
                                index += 2;
                                continue;
                            }
                            let element = &elements[index];
                            let is_last = index + 1 == elements.len();
                            if ctx.layout().legacy()
                                && is_last
                                && !attributes
                                    .get()
                                    .get("style")
                                    .is_some_and(|style| style == "list-style: none")
                                && matches!(
                                    element,
                                    Element::LineBreak | Element::LineBreaks(_)
                                )
                            {
                                super::container::render_contents_dropping_final_break_newline(
                                    ctx,
                                    &elements[index..],
                                );
                                break;
                            }
                            if ctx.layout().legacy()
                                && (prev_was_break || prev_was_nested_list)
                                && let Element::Text(text) = element
                            {
                                let trimmed = text.trim_start_matches([' ', '\t']);
                                if trimmed.is_empty() {
                                    index += 1;
                                    continue;
                                }
                                ctx.push_escaped_text(trimmed);
                                prev_was_aligned_image = false;
                                prev_was_paragraph = false;
                                prev_was_break = false;
                                prev_was_nested_list = false;
                                index += 1;
                                continue;
                            }
                            let nested_list = matches!(element, Element::List { .. });
                            let block_frame = matches!(
                                element,
                                Element::WikidotBlockFrame(_) | Element::Collapsible(_)
                            );
                            let paragraph = matches!(
                                element,
                                Element::Container(container)
                                    if container.ctype() == ContainerType::Paragraph
                            );
                            let paragraph_after_table_list = omit_item_tail_newline
                                && is_last
                                && matches!(
                                    &elements[..index],
                                    [.., Element::Table(_), Element::List {
                                        wikidot_explicit_block: false, ..
                                    }]
                                );
                            let aligned_image = matches!(
                                element,
                                Element::Image(image) if image.alignment.is_some()
                            );
                            let quoted_definition_tail = matches!(
                                element,
                                Element::Container(container) if container.has_internal_flag(
                                    WikidotInternalFlags::QUOTED_DEFLIST_TAIL_PARAGRAPH
                                )
                            );
                            if ctx.layout().legacy()
                                && (nested_list
                                    || (block_frame
                                        && !prev_was_paragraph
                                        && !prev_was_nested_list
                                        && !prev_was_aligned_image)
                                    || (paragraph
                                        && !prev_was_aligned_image
                                        && !paragraph_after_table_list
                                        && !quoted_definition_tail)
                                    || (aligned_image && !prev_was_paragraph))
                            {
                                ctx.push_raw('\n');
                            }
                            render_element(ctx, element);
                            if ctx.layout().legacy()
                                && (nested_list || paragraph || (aligned_image && !is_last))
                                && !(omit_item_tail_newline && is_last && paragraph)
                            {
                                ctx.push_raw('\n');
                            }
                            prev_was_aligned_image = aligned_image;
                            prev_was_paragraph = paragraph;
                            prev_was_break = matches!(
                                element,
                                Element::LineBreak | Element::LineBreaks(_)
                            );
                            prev_was_nested_list = nested_list;
                            index += 1;
                        }
                    });
                  }
                    if ctx.layout().legacy()
                        && !omit_item_tail_newline
                        && !attributes.get().contains_key(WIKIDOT_LIST_OPEN_ITEM_NO_NEWLINE)
                    {
                        ctx.push_raw('\n');
                    }
                }
                ListItem::SubList { element } => {
                    let attributes = match ctx.layout() {
                        Layout::Wikidot => {
                            attr!("style" => "list-style: none; display: inline")
                        }
                        Layout::Wikijump => attr!(),
                    };
                    ctx.html().li().attr(attributes).inner(|ctx| {
                        if ctx.layout().legacy() {
                            ctx.push_raw('\n');
                        }
                        render_element(ctx, element);
                        if ctx.layout().legacy() {
                            ctx.push_raw('\n');
                        }
                    });
                    if ctx.layout().legacy() {
                        ctx.push_raw('\n');
                    }
                }
            }
        }
    });
    drop(tag);
    if unclosed
        && ctx.layout().legacy()
        && let Some(ListItem::Elements { elements, .. }) = list_items.last()
        && let Some(Element::DefinitionList(definition)) = elements.last()
        && let Some(item) = definition.last()
        && let [
            ..,
            Element::List { .. },
            Element::Text(separator),
            Element::Email(_) | Element::EmailDescribed { .. } | Element::Raw(_),
        ] = item.value_elements.as_slice()
        && separator == "\n"
    {
        let buffer = ctx.buffer();
        let end = buffer.trim_end_matches('\n').len();
        buffer.truncate(end);
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::render::Handle;
    use crate::render::html::output::HtmlOutput;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{BibliographyList, MathElement};

    fn math_with_labels(labels: Vec<AttributeMap<'static>>) -> Element<'static> {
        Element::Math(Box::new(MathElement {
            name: None,
            latex_source: cow!("x"),
            environment: None,
            wikidot_closer_line_br_prefix: false,
            wikidot_block_open_elements: Vec::new(),
            wikidot_label_spans: labels,
            wikidot_capture_eq: false,
        }))
    }

    #[test]
    fn scope_math_pair_checks_labels_assignment_and_line_break_runs() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let handle = Handle;
        let elements: [Element<'static>; 0] = [];
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let bibliographies = BibliographyList::new();
        let mut ctx = HtmlContext::new(
            &info,
            &handle,
            &settings,
            &elements,
            &footnotes,
            &bibliographies,
            0,
        );
        let empty_span = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            Vec::new(),
            AttributeMap::new(),
        )));
        let unlabeled = vec![empty_span.clone(), math_with_labels(Vec::new())];
        assert!(!render_scope_math_pair(&mut ctx, &unlabeled, 0));

        let unassigned = vec![empty_span, math_with_labels(vec![AttributeMap::new()])];
        assert!(!render_scope_math_pair(&mut ctx, &unassigned, 0));

        let breaks_span = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap())],
            AttributeMap::new(),
        )));
        let assigned = vec![breaks_span, math_with_labels(vec![AttributeMap::new()])];
        let math_ptr = std::ptr::from_ref(&assigned[1]) as usize;
        ctx.assign_wikidot_equation_number(
            math_ptr,
            std::num::NonZeroUsize::new(1).unwrap(),
        );
        assert!(render_scope_math_pair(&mut ctx, &assigned, 0));
        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains("equation-number"), "{}", output.body);
    }
}
