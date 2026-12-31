/*
 * render/html/element/bibliography.rs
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
use crate::tree::{
    Bibliography, BibliographyScopeWrapper, ColorElement, Container, Element, ListItem,
    PartialElement,
};
use std::borrow::Cow;

fn element_contains_outer_table(element: &Element<'_>) -> bool {
    match element {
        Element::Table(_) => true,
        Element::List { .. } => false,
        Element::Container(container) => {
            elements_contain_outer_table(container.elements())
        }
        Element::Collapsible(collapsible) => {
            elements_contain_outer_table(&collapsible.elements)
        }
        Element::Anchor { elements, .. } => elements_contain_outer_table(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_contain_outer_table(elements)
        }
        Element::DefinitionList(items) => items.iter().any(|item| {
            elements_contain_outer_table(&item.key_elements)
                || elements_contain_outer_table(&item.value_elements)
        }),
        Element::Partial(PartialElement::TableRow(row)) => row
            .cells
            .iter()
            .any(|cell| elements_contain_outer_table(&cell.elements)),
        Element::Partial(PartialElement::TableCell(cell)) => {
            elements_contain_outer_table(&cell.elements)
        }
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            elements,
            ..
        })) => elements_contain_outer_table(elements),
        Element::Partial(PartialElement::ListItem(ListItem::SubList { element })) => {
            element_contains_outer_table(element)
        }
        Element::Partial(PartialElement::WikidotFoster(elements)) => {
            elements_contain_outer_table(elements)
        }
        Element::Partial(PartialElement::Tab(tab)) => {
            elements_contain_outer_table(&tab.elements)
        }
        _ => false,
    }
}

fn element_contains_outer_list(element: &Element<'_>) -> bool {
    match element {
        Element::List { .. } => true,
        Element::Table(_) => false,
        Element::Container(container) => {
            elements_contain_outer_list(container.elements())
        }
        Element::Collapsible(collapsible) => {
            elements_contain_outer_list(&collapsible.elements)
        }
        Element::Anchor { elements, .. } => elements_contain_outer_list(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_contain_outer_list(elements)
        }
        Element::DefinitionList(items) => items.iter().any(|item| {
            elements_contain_outer_list(&item.key_elements)
                || elements_contain_outer_list(&item.value_elements)
        }),
        Element::Partial(PartialElement::TableRow(row)) => row
            .cells
            .iter()
            .any(|cell| elements_contain_outer_list(&cell.elements)),
        Element::Partial(PartialElement::TableCell(cell)) => {
            elements_contain_outer_list(&cell.elements)
        }
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            elements,
            ..
        })) => elements_contain_outer_list(elements),
        Element::Partial(PartialElement::ListItem(ListItem::SubList { element })) => {
            element_contains_outer_list(element)
        }
        Element::Partial(PartialElement::WikidotFoster(elements)) => {
            elements_contain_outer_list(elements)
        }
        Element::Partial(PartialElement::Tab(tab)) => {
            elements_contain_outer_list(&tab.elements)
        }
        _ => false,
    }
}

fn elements_contain_outer_table(elements: &[Element<'_>]) -> bool {
    elements.iter().any(element_contains_outer_table)
}

fn elements_contain_outer_list(elements: &[Element<'_>]) -> bool {
    elements.iter().any(element_contains_outer_list)
}

/// Which outer structure the bibliography residual spans (table vs list). Used to
/// place the following paragraph like live: inside `bibitems` after the table, or
/// after `</div>` when the crossing is a list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WikidotBibliographyResidualCrossing {
    OuterTable,
    OuterList,
}

#[derive(Copy, Clone)]
pub(crate) enum WikidotBibliographyTrailing<'a> {
    InsideBibitems(&'a Element<'a>),
    AfterBibitems(&'a Element<'a>),
}

pub(crate) fn wikidot_bibliography_residual_crossing(
    bibliography: &Bibliography,
) -> Option<WikidotBibliographyResidualCrossing> {
    let (label, elements) = bibliography.slice().last()?;
    if !Bibliography::is_residual(label) {
        return None;
    }
    if elements_contain_outer_table(elements) {
        return Some(WikidotBibliographyResidualCrossing::OuterTable);
    }
    if elements_contain_outer_list(elements) {
        return Some(WikidotBibliographyResidualCrossing::OuterList);
    }
    None
}

pub fn render_bibcite(ctx: &mut HtmlContext, label: &str, brackets: bool, inline: bool) {
    debug!("Rendering bibliography citation (label {label}, brackets {brackets})");

    if !ctx.enter_bibliography_ref(label) {
        warn!("Recursive bibliography citation detected for label {label}");
        render_missing_bibcite(ctx, label, brackets, inline);
        return;
    }

    match ctx.get_bibliography_ref(label) {
        Some((index, contents)) => {
            if ctx.layout().legacy() {
                render_wikidot_bibcite(ctx, index, brackets);
                ctx.exit_bibliography_ref(label);
                return;
            }

            let reference_string = ctx
                .handle()
                .get_message(ctx.language(), "bibliography-reference");
            let label = format!("{reference_string} {index}.");

            ctx.html()
                .span()
                .attr(attr!("class" => "wj-bibliography-ref"))
                .inner(|ctx| {
                    let id = str!(index);

                    if brackets {
                        ctx.push_raw('[');
                    }

                    ctx.html()
                        .element("wj-bibliography-ref-marker")
                        .attr(attr!(
                            "class" => "wj-bibliography-ref-marker",
                            "role" => "link",
                            "aria-label" => &label,
                            "data-id" => &id,
                        ))
                        .contents(&id);

                    if brackets {
                        ctx.push_raw(']');
                    }

                    ctx.html()
                        .span()
                        .attr(attr!(
                            "class" => "wj-bibliography-ref-tooltip",
                            "aria-hidden" => "true",
                        ))
                        .inner(|ctx| {
                            ctx.html()
                                .span()
                                .attr(
                                    attr!("class" => "wj-bibliography-ref-tooltip-label"),
                                )
                                .contents(&label);

                            ctx.html()
                                .span()
                                .attr(attr!("class" => "wj-bibliography-ref-contents"))
                                .contents(contents);
                        });
                });
        }
        None => {
            render_missing_bibcite(ctx, label, brackets, inline);
        }
    }

    ctx.exit_bibliography_ref(label);
}

fn render_wikidot_bibcite(ctx: &mut HtmlContext, index: usize, brackets: bool) {
    if brackets {
        ctx.push_raw('[');
    }

    let id = ctx.random().generate_wikidot_bibcite_id(index);
    let onclick = format!("WIKIDOT.page.utils.scrollToReference('bibitem-{index}')",);
    ctx.html()
        .a()
        .attr(attr!(
            "href" => "javascript:;",
            "class" => "bibcite",
            "id" => &id,
        ))
        .attr_wikidot_attribute("onclick", &onclick)
        .inner(|ctx| str_write!(ctx, "{index}"));

    if brackets {
        ctx.push_raw(']');
    }
}

fn render_missing_bibcite(
    ctx: &mut HtmlContext,
    label: &str,
    brackets: bool,
    inline: bool,
) {
    if ctx.layout().legacy() {
        if inline {
            ctx.html()
                .span()
                .attr(attr!("class" => "error-inline"))
                .inner(|ctx| {
                    ctx.push_escaped_text("Bibliography item ");
                    ctx.html().em().contents(label);
                    ctx.push_escaped_text(" not found.");
                });
            return;
        } else if brackets {
            ctx.push_escaped_text("[[bibcite ");
        } else {
            ctx.push_escaped_text("[[bibcite_ ");
        }
        ctx.push_escaped_text(label);
        ctx.push_escaped_text("]]");
        return;
    }

    let message_pre = ctx
        .handle()
        .get_message(ctx.language(), "bibliography-cite-not-found-pre");
    let message_post = ctx
        .handle()
        .get_message(ctx.language(), "bibliography-cite-not-found-post");

    ctx.html()
        .span()
        .attr(attr!("class" => "wj-error-inline"))
        .inner(|ctx| {
            ctx.push_escaped_text(message_pre);
            ctx.html().em().contents(label);
            ctx.push_escaped_text(message_post);
        });
}

fn wrap_bibliography_entry_prefix<'t>(
    elements: &[Element<'t>],
    wrappers: &[BibliographyScopeWrapper<'t>],
    prefix: String,
) -> Vec<Element<'t>> {
    let output = apply_bibliography_wrappers(elements, wrappers, Some(prefix));
    merge_bibliography_wrappers(output, wrappers)
}

fn apply_bibliography_wrappers<'t>(
    elements: &[Element<'t>],
    wrappers: &[BibliographyScopeWrapper<'t>],
    prefix: Option<String>,
) -> Vec<Element<'t>> {
    if wrappers.is_empty() {
        let mut output = Vec::with_capacity(elements.len() + 1);
        if let Some(prefix) = prefix {
            output.push(Element::Text(Cow::Owned(prefix)));
        }
        output.extend(elements.iter().cloned());
        return output;
    }
    let (first, rest) = wrappers.split_first().expect("wrappers non-empty");
    if let Some(index) = elements
        .iter()
        .position(|element| bibliography_element_matches_wrapper(element, first))
    {
        let mut output = Vec::new();
        let mut inside: Vec<Element<'t>> = Vec::new();
        if let Some(prefix) = prefix {
            inside.push(Element::Text(Cow::Owned(prefix)));
        }
        inside.extend(elements[..index].iter().cloned());
        if !inside.is_empty() {
            output.push(bibliography_wrap_chain(wrappers, inside));
        }
        let children = apply_bibliography_wrappers(
            bibliography_scope_children(&elements[index]),
            rest,
            None,
        );
        output.push(bibliography_build_wrapper(first, children));
        output.extend(elements[index + 1..].iter().cloned());
        return output;
    }
    match prefix {
        Some(prefix) => {
            let mut output = vec![bibliography_wrap_chain(
                wrappers,
                vec![Element::Text(Cow::Owned(prefix.trim_end().to_owned()))],
            )];
            let mut rest_elements: Vec<Element<'t>> = elements.to_vec();
            if let Some(Element::Text(text)) = rest_elements.first_mut() {
                let trimmed = text.trim_start_matches(|c: char| c.is_whitespace());
                if trimmed.len() != text.len() {
                    *text = Cow::Owned(trimmed.to_owned());
                }
            }
            if rest_elements.first().is_some_and(
                |element| matches!(element, Element::Text(text) if text.is_empty()),
            ) {
                rest_elements.remove(0);
            }
            if !rest_elements.is_empty() {
                output.push(Element::Text(Cow::Borrowed(" ")));
                output.extend(rest_elements);
            }
            output
        }
        None => elements.to_vec(),
    }
}

fn bibliography_wrap_chain<'t>(
    wrappers: &[BibliographyScopeWrapper<'t>],
    content: Vec<Element<'t>>,
) -> Element<'t> {
    let mut current = content;
    for wrapper in wrappers.iter().rev() {
        current = vec![bibliography_build_wrapper(wrapper, current)];
    }
    current.into_iter().next().expect("wrappers non-empty")
}

fn bibliography_build_wrapper<'t>(
    wrapper: &BibliographyScopeWrapper<'t>,
    children: Vec<Element<'t>>,
) -> Element<'t> {
    match wrapper {
        BibliographyScopeWrapper::Container { ctype, attributes } => {
            Element::Container(Box::new(Container::new(*ctype, children, attributes.clone())))
        }
        BibliographyScopeWrapper::Color { color, background } => {
            Element::Color(Box::new(ColorElement {
                color: color.clone(),
                background: *background,
                elements: children,
                attributes: Default::default(),
            }))
        }
    }
}

fn bibliography_element_matches_wrapper(
    element: &Element<'_>,
    wrapper: &BibliographyScopeWrapper<'_>,
) -> bool {
    match (element, wrapper) {
        (
            Element::Container(container),
            BibliographyScopeWrapper::Container { ctype, attributes },
        ) => container.ctype() == *ctype && container.attributes() == attributes,
        (
            Element::Color(color),
            BibliographyScopeWrapper::Color {
                color: w_color,
                background: w_background,
            },
        ) => {
            let ColorElement {
                color, background, ..
            } = color.as_ref();
            color == w_color && background == w_background
        }
        _ => false,
    }
}

fn bibliography_scope_children<'a, 't>(element: &'a Element<'t>) -> &'a [Element<'t>] {
    match element {
        Element::Container(container) => container.elements(),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements
        }
        _ => &[],
    }
}

fn merge_bibliography_wrappers<'t>(
    elements: Vec<Element<'t>>,
    wrappers: &[BibliographyScopeWrapper<'t>],
) -> Vec<Element<'t>> {
    let mut output: Vec<Element<'t>> = Vec::with_capacity(elements.len());
    for element in elements {
        let merged = match output.last_mut() {
            Some(previous) => {
                bibliography_merge_into(previous, element.clone(), wrappers)
            }
            None => false,
        };
        if !merged {
            output.push(element);
        }
    }
    output
}

fn bibliography_merge_into<'t>(
    previous: &mut Element<'t>,
    next: Element<'t>,
    wrappers: &[BibliographyScopeWrapper<'t>],
) -> bool {
    let shared = wrappers.iter().any(|wrapper| {
        bibliography_element_matches_wrapper(previous, wrapper)
            && bibliography_element_matches_wrapper(&next, wrapper)
    });
    if !shared {
        return false;
    }
    match (previous, next) {
        (Element::Container(previous), Element::Container(next)) => {
            previous.elements_mut().extend(Vec::from(*next));
            true
        }
        (Element::Color(prev_color), Element::Color(next_color)) => {
            let ColorElement {
                elements: previous_elements,
                ..
            } = prev_color.as_mut();
            let ColorElement {
                elements: next_elements,
                ..
            } = *next_color;
            previous_elements.extend(next_elements);
            true
        }
        _ => unreachable!(),
    }
}

pub(crate) fn render_wikidot_bibliography(
    ctx: &mut HtmlContext,
    title: Option<&str>,
    bibliography: &Bibliography,
    trailing_paragraph: Option<WikidotBibliographyTrailing<'_>>,
) {
    let previous = ctx.rendering_wikidot_bibliography();
    ctx.set_rendering_wikidot_bibliography(true);
    render_wikidot_bibliography_shell(ctx, title, bibliography, trailing_paragraph);
    ctx.set_rendering_wikidot_bibliography(previous);
}

fn render_wikidot_bibliography_shell(
    ctx: &mut HtmlContext,
    title: Option<&str>,
    bibliography: &Bibliography,
    trailing_paragraph: Option<WikidotBibliographyTrailing<'_>>,
) {
    let trailing_inside = match trailing_paragraph {
        Some(WikidotBibliographyTrailing::InsideBibitems(el)) => Some(el),
        _ => None,
    };
    let trailing_after = match trailing_paragraph {
        Some(WikidotBibliographyTrailing::AfterBibitems(el)) => Some(el),
        _ => None,
    };

    {
        let mut bibitems = ctx.html().div();
        bibitems.attr(attr!("class" => "bibitems"));
        if trailing_inside.is_some() {
            bibitems.omit_close();
        }
        bibitems.inner(|ctx| {
            let open_elements = bibliography.wikidot_block_open_elements();
            if !open_elements.is_empty() {
                render_elements(ctx, open_elements);
            }
            if let Some(title) = title {
                let title_wrappers = bibliography.title_wrappers();
                if title_wrappers.is_empty() {
                    ctx.html()
                        .div()
                        .attr(attr!("class" => "title"))
                        .inner(|ctx| ctx.push_escaped_text_preserving_nul(title));
                } else {
                    let wrapped = [bibliography_wrap_chain(
                        title_wrappers,
                        vec![Element::Text(Cow::Borrowed(title))],
                    )];
                    ctx.html()
                        .div()
                        .attr(attr!("class" => "title"))
                        .inner(|ctx| render_elements(ctx, &wrapped));
                }
            }

            for (position, (label, elements)) in bibliography.slice().iter().enumerate() {
                if Bibliography::is_nested(label) {
                    continue;
                }
                if Bibliography::is_residual(label) {
                    ctx.push_raw('\n');
                    render_elements(ctx, elements);
                    if bibliography.slice()[position + 1..]
                        .iter()
                        .any(|(label, _)| !Bibliography::is_residual(label))
                    {
                        ctx.push_raw('\n');
                    }
                    continue;
                }

                // Live numbers each definition by the distinct labels
                // defined before it, so a duplicate label reuses the next
                // number and repeats that number for the following entries
                // too (captured 2026-11-05; the duplicate `id` is live's).
                let entry_index = bibliography.citation_at(position);
                let id = format!("bibitem-{entry_index}");
                ctx.html()
                    .div()
                    .attr(attr!("class" => "bibitem", "id" => &id))
                    .inner(|ctx| {
                        let wrappers = bibliography.reopened_wrappers(position);
                        if wrappers.is_empty() {
                            if elements.is_empty() {
                                str_write!(ctx, "{entry_index}.");
                            } else {
                                str_write!(ctx, "{entry_index}. ");
                            }
                            render_elements(ctx, elements);
                        } else {
                            let prefix = if elements.is_empty() {
                                format!("{entry_index}.")
                            } else {
                                format!("{entry_index}. ")
                            };
                            let wrapped = wrap_bibliography_entry_prefix(
                                elements, wrappers, prefix,
                            );
                            render_elements(ctx, &wrapped);
                        }
                    });
            }
        });
    }

    if let Some(trailing) = trailing_inside {
        render_element(ctx, trailing);
    }

    if let Some(trailing) = trailing_after {
        render_element(ctx, trailing);
    }
}

pub fn render_bibliography(
    ctx: &mut HtmlContext,
    title: Option<&str>,
    bibliography_index: usize,
    bibliography: &Bibliography,
) {
    debug!(
        "Rendering bibliography block (title {}, items {})",
        title.unwrap_or("<default>"),
        bibliography.slice().len(),
    );

    let title_default;
    let title: &str = match title {
        Some(title) => title,
        None => {
            title_default = ctx
                .handle()
                .get_message(ctx.language(), "bibliography-block-title");

            title_default
        }
    };

    if ctx.layout().legacy() {
        let title = if title == crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER
            || bibliography.wikidot_empty_title()
        {
            Some("")
        } else if title.is_empty() {
            None
        } else {
            Some(title)
        };
        render_wikidot_bibliography(ctx, title, bibliography, None);
        return;
    }

    ctx.html()
        .div()
        .attr(attr!("class" => "wj-bibliography bibitems"))
        .inner(|ctx| {
            ctx.html()
                .div()
                .attr(attr!("class" => "wj-bibliography-title title"))
                .contents(title);

            let mut id = String::new();
            let mut class = String::new();
            for (entry_index, (_, elements)) in bibliography.slice().iter().enumerate() {
                let bibliography_index = bibliography_index + 1;
                let entry_index = entry_index + 1;

                id.clear();
                str_write!(
                    id,
                    "wj-bibliography-item-{bibliography_index}-{entry_index}",
                );
                class.clear();
                str_write!(
                    class,
                    "wj-bibliography-item bibitem bibitem-{bibliography_index}-{entry_index}",
                );

                ctx.html()
                    .div()
                    .attr(attr!("class" => &class, "id" => &id))
                    .inner(|ctx| {
                        ctx.html()
                            .element("wj-bibliography-item-marker")
                            .attr(attr!(
                                "class" => "wj-bibliography-item-marker",
                                "type" => "button",
                                "role" => "link",
                            ))
                            .inner(|ctx| {
                                str_write!(ctx, "{entry_index}");

                                ctx.html()
                                    .span()
                                    .attr(attr!("class" => "wj-bibliography-sep"))
                                    .inner(|ctx| ctx.push_raw('.'));
                            });

                        render_elements(ctx, elements);
                    });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::super::super::context::HtmlContext;
    use super::super::super::output::HtmlOutput;
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Handle;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{BibliographyList, Element};

    #[test]
    fn bibliography_rendering_covers_missing_and_block_variants() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let footnotes: [Vec<Element<'static>>; 0] = [];

        let mut bibliography = Bibliography::new();
        bibliography.add(cow!("alpha"), vec![text!("Alpha & source")]);

        let mut bibliographies = BibliographyList::new();
        bibliographies.push(bibliography);
        let bibliography_ref = bibliographies.get_bibliography(0);

        let mut ctx = HtmlContext::new(
            &page_info,
            &Handle,
            &settings,
            &[],
            &footnotes,
            &bibliographies,
            0,
        );

        render_bibcite(&mut ctx, "missing", false, false);
        render_bibcite(&mut ctx, "alpha", false, false);
        render_bibliography(&mut ctx, Some("Works Cited"), 0, bibliography_ref);

        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains(r#"<span class="wj-error-inline">"#));
        assert!(
            output
                .body
                .contains("Bibliography item <em>missing</em> not found.")
        );
        assert!(
            output.body.contains(
                r#"<div class="wj-bibliography-title title">Works Cited</div>"#
            )
        );
        assert!(
            output
                .body
                .contains(r#"<span class="wj-bibliography-sep">.</span>"#)
        );
        assert!(output.body.contains("Alpha &amp; source"));
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Handle;
    use crate::render::html::HtmlOutput;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, BibliographyList, CollapsibleElement, ContainerType,
        DefinitionListItem, ListItem, ListType, PartialElement, Tab, Table, TableCell,
        TableRow, TableType,
    };
    use std::num::NonZeroU32;

    fn table() -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }))
    }

    fn list() -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(Vec::new()),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn cell(elements: Vec<Element<'static>>) -> TableCell<'static> {
        TableCell {
            header: false,
            column_span: NonZeroU32::new(1).unwrap(),
            align: None,
            attributes: AttributeMap::new(),
            elements,
        }
    }

    fn row(cells: Vec<TableCell<'static>>) -> TableRow<'static> {
        TableRow {
            attributes: AttributeMap::new(),
            cells,
        }
    }

    fn tab(elements: Vec<Element<'static>>) -> Tab<'static> {
        Tab {
            label: cow!("tab"),
            elements,
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        }
    }

    #[test]
    fn outer_table_and_list_helpers_cover_every_wrapper() {
        let both = || vec![table(), list()];
        let wrappers = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                both(),
                AttributeMap::new(),
            ))),
            Element::Collapsible(Box::new(CollapsibleElement {
                elements: both(),
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: AttributeMap::new(),
                start_open: false,
                show_text: None,
                hide_text: None,
                show_top: false,
                show_bottom: false,
            })),
            Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(both()),
            },
            Element::Color(Box::new(ColorElement {
                color: cow!("red"),
                background: false,
                elements: both(),
                attributes: AttributeMap::new(),
            })),
            Element::DefinitionList(vec![DefinitionListItem {
                key_string: cow!("k"),
                key_elements: vec![table()],
                value_elements: vec![list()],
            }]),
            Element::Partial(PartialElement::TableRow(Box::new(row(vec![
                cell(vec![table()]),
                cell(vec![list()]),
            ])))),
            Element::Partial(PartialElement::TableCell(Box::new(cell(both())))),
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(both()),
            })),
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    both(),
                    AttributeMap::new(),
                )))),
            })),
            Element::Partial(PartialElement::WikidotFoster(Box::new(both()))),
            Element::Partial(PartialElement::Tab(Box::new(tab(both())))),
        ];
        for element in &wrappers {
            assert!(element_contains_outer_table(element), "{element:?}");
            assert!(element_contains_outer_list(element), "{element:?}");
        }
        assert!(!element_contains_outer_table(&list()));
        assert!(!element_contains_outer_list(&table()));
        assert!(!element_contains_outer_table(&text!("x")));
        assert!(!element_contains_outer_list(&text!("x")));
        assert!(elements_contain_outer_table(&[table()]));
        assert!(elements_contain_outer_list(&[list()]));
        assert!(!elements_contain_outer_table(&[text!("x")]));
        assert!(!elements_contain_outer_list(&[text!("x")]));
    }

    #[test]
    fn residual_crossing_reports_table_list_and_none() {
        let mut bibliography = Bibliography::new();
        bibliography.add(cow!("alpha"), vec![text!("alpha")]);
        assert_eq!(wikidot_bibliography_residual_crossing(&bibliography), None);
        bibliography.add_residual(table());
        assert_eq!(
            wikidot_bibliography_residual_crossing(&bibliography),
            Some(WikidotBibliographyResidualCrossing::OuterTable)
        );
        let mut bibliography = Bibliography::new();
        bibliography.add_residual(list());
        assert_eq!(
            wikidot_bibliography_residual_crossing(&bibliography),
            Some(WikidotBibliographyResidualCrossing::OuterList)
        );
        let mut bibliography = Bibliography::new();
        bibliography.add_residual(text!("residual"));
        assert_eq!(wikidot_bibliography_residual_crossing(&bibliography), None);
        let empty = Bibliography::new();
        assert_eq!(wikidot_bibliography_residual_crossing(&empty), None);
    }

    #[test]
    fn wrapper_application_and_merge_cover_color_container_and_prefix_paths() {
        let attributes = AttributeMap::new();
        let container_wrapper = BibliographyScopeWrapper::Container {
            ctype: ContainerType::Div,
            attributes: attributes.clone(),
        };
        let color_wrapper = BibliographyScopeWrapper::Color {
            color: cow!("red"),
            background: true,
        };
        assert_eq!(
            apply_bibliography_wrappers(&[text!("a")], &[], Some("1. ".to_owned())),
            vec![text!("1. "), text!("a")]
        );
        assert_eq!(
            apply_bibliography_wrappers(&[text!("a")], &[], None),
            vec![text!("a")]
        );
        let wrapped = apply_bibliography_wrappers(
            &[text!("body")],
            std::slice::from_ref(&container_wrapper),
            Some("2. ".to_owned()),
        );
        assert!(matches!(wrapped.first(), Some(Element::Container(_))));
        assert!(wrapped.len() >= 2);
        let nested = wrap_bibliography_entry_prefix(
            &[
                Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    vec![text!("inside")],
                    attributes.clone(),
                ))),
                Element::Color(Box::new(ColorElement {
                    color: cow!("red"),
                    background: true,
                    elements: vec![text!("color")],
                    attributes: AttributeMap::new(),
                })),
            ],
            &[container_wrapper.clone(), color_wrapper.clone()],
            "3. ".to_owned(),
        );
        assert!(!nested.is_empty());
        let chain = apply_bibliography_wrappers(
            &[text!("body")],
            &[container_wrapper.clone(), color_wrapper.clone()],
            None,
        );
        let color_merged = merge_bibliography_wrappers(
            vec![
                bibliography_build_wrapper(&color_wrapper, vec![text!("a")]),
                bibliography_build_wrapper(&color_wrapper, vec![text!("b")]),
                bibliography_build_wrapper(&container_wrapper, vec![text!("c")]),
            ],
            &[color_wrapper.clone(), container_wrapper.clone()],
        );
        assert_eq!(color_merged.len(), 2);
        let unmatched = apply_bibliography_wrappers(
            &[
                Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    vec![text!("existing")],
                    attributes,
                ))),
                text!("tail"),
            ],
            &[container_wrapper],
            None,
        );
        assert_eq!(unmatched.len(), 2);
        assert_eq!(chain.len(), 1);
        assert!(bibliography_scope_children(&text!("none")).is_empty());
        let _ = bibliography_merge_into(&mut text!("a"), text!("b"), &[]);
        let _ = bibliography_merge_into(
            &mut text!("a"),
            text!("b"),
            &[BibliographyScopeWrapper::Color {
                color: cow!("red"),
                background: false,
            }],
        );
        let mut left = bibliography_build_wrapper(&color_wrapper, vec![text!("a")]);
        let right = bibliography_build_wrapper(&color_wrapper, vec![text!("b")]);
        assert!(bibliography_merge_into(&mut left, right, &[color_wrapper],));
    }

    #[test]
    fn wikidot_missing_bibcite_and_bibliography_title_variants() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let mut bibliographies = BibliographyList::new();
        let mut bibliography = Bibliography::new();
        bibliography.add(cow!("alpha"), vec![text!("Alpha")]);
        bibliographies.push(bibliography);
        let mut ctx = HtmlContext::new(
            &page_info,
            &Handle,
            &settings,
            &[],
            &footnotes,
            &bibliographies,
            0,
        );
        render_bibcite(&mut ctx, "missing", false, false);
        render_bibcite(&mut ctx, "missing", false, true);
        render_bibcite(&mut ctx, "missing", true, false);
        render_bibcite(&mut ctx, "alpha", false, false);
        render_bibcite(&mut ctx, "alpha", true, false);
        render_bibliography(
            &mut ctx,
            Some("Title"),
            0,
            bibliographies.get_bibliography(0),
        );
        render_bibliography(&mut ctx, Some(""), 0, bibliographies.get_bibliography(0));
        render_bibliography(&mut ctx, None, 0, bibliographies.get_bibliography(0));
        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains("Bibliography item"));
        assert!(output.body.contains("[[bibcite missing]]"));
        assert!(output.body.contains("[[bibcite_ missing]]"));
    }

    #[test]
    fn wikidot_bibliography_trailing_inside_and_after_render() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let bibliographies = BibliographyList::new();
        for trailing in [
            Some(WikidotBibliographyTrailing::InsideBibitems(&Element::Text(
                cow!("inside"),
            ))),
            Some(WikidotBibliographyTrailing::AfterBibitems(&Element::Text(
                cow!("after"),
            ))),
            None,
        ] {
            let bibliography = Bibliography::new();
            let mut ctx = HtmlContext::new(
                &page_info,
                &Handle,
                &settings,
                &[],
                &footnotes,
                &bibliographies,
                0,
            );
            render_wikidot_bibliography(&mut ctx, Some("Title"), &bibliography, trailing);
            let output = HtmlOutput::from(ctx);
            assert!(output.body.contains("bibitems"));
        }
    }

    #[test]
    fn render_missing_bibcite_wikijump_layout_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let bibliographies = BibliographyList::new();
        let mut ctx = HtmlContext::new(
            &page_info,
            &Handle,
            &settings,
            &[],
            &footnotes,
            &bibliographies,
            0,
        );
        render_missing_bibcite(&mut ctx, "missing", true, false);
        render_missing_bibcite(&mut ctx, "missing", false, true);
        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains("missing"));
    }
}

#[cfg(test)]
mod targeted_bibliography_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, DefinitionListItem, Table, TableType};
    use std::sync::LazyLock;

    #[test]
    fn bibliography_helpers_cover_deflist_table_color_and_empty_title() {
        let table = Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let deflist = Element::DefinitionList(vec![DefinitionListItem {
            key_string: cow!("k"),
            key_elements: Vec::new(),
            value_elements: vec![table],
        }]);
        assert!(element_contains_outer_table(&deflist));
        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![Element::Text(cow!("x"))],
            attributes: AttributeMap::new(),
        }));
        assert_eq!(bibliography_scope_children(&color).len(), 1);

        let info = PageInfo::dummy();
        static WIKIDOT: LazyLock<WikitextSettings> = LazyLock::new(|| {
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
        });
        let settings = &*WIKIDOT;
        let bibliographies = crate::tree::BibliographyList::new();
        let mut wikidot_ctx = HtmlContext::new(
            &info,
            &crate::render::Handle,
            settings,
            &[],
            &[],
            &bibliographies,
            0,
        );
        render_bibliography(
            &mut wikidot_ctx,
            Some(crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER),
            0,
            &Bibliography::new(),
        );
        let output = crate::render::html::output::HtmlOutput::from(wikidot_ctx);
        assert!(output.body.contains("bibitems"), "{}", output.body);
    }
}
