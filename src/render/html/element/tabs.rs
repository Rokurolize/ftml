/*
 * render/html/element/tabs.rs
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
    AttributeMap, ColorElement, ContainerType, ListItem, PartialElement, SyntaxTree,
    TabViewItem, WikidotRowCut,
};
use std::iter;

pub fn render_tabview(ctx: &mut HtmlContext, items: &[TabViewItem]) {
    debug!("Rendering tabview (items {})", items.len());

    if ctx.layout().legacy() {
        render_wikidot_tabview(ctx, items);
        return;
    }

    let tab_count = items
        .iter()
        .filter(|item| matches!(item, TabViewItem::Tab(_) | TabViewItem::Remote(_)))
        .count();
    let button_ids = generate_ids(ctx.random(), tab_count);
    let tab_ids = generate_ids(ctx.random(), tab_count);

    ctx.html()
        .element("wj-tabs")
        .attr(attr!(
            "class" => "wj-tabs",
        ))
        .inner(|ctx| {
            ctx.html()
                .div()
                .attr(attr!(
                    "class" => "wj-tabs-button-list",
                    "role" => "tablist",
                ))
                .inner(|ctx| {
                    let mut tab_index = 0usize;
                    for item in items {
                        let (TabViewItem::Tab(tab) | TabViewItem::Remote(tab)) = item
                        else {
                            continue;
                        };
                        let (tab_selected, tab_position) = if tab_index == 0 {
                            ("true", "0")
                        } else {
                            ("false", "-1")
                        };

                        ctx.html()
                            .element("wj-tabs-button")
                            .attr(attr!(
                                "class" => "wj-tabs-button",
                                "id" => &button_ids[tab_index],
                                "role" => "tab",
                                "aria-label" => &tab.label,
                                "aria-selected" => tab_selected,
                                "aria-controls" => &tab_ids[tab_index],
                                "tabindex" => tab_position,
                            ))
                            .contents(&tab.label);
                        tab_index += 1;
                    }
                });

            ctx.html()
                .div()
                .attr(attr!(
                    "class" => "wj-tabs-panel-list",
                ))
                .inner(|ctx| {
                    let mut tab_index = 0usize;
                    for item in items {
                        match item {
                            TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
                                ctx.html()
                                    .div()
                                    .attr(attr!(
                                        "class" => "wj-tabs-panel",
                                        "id" => &tab_ids[tab_index],
                                        "role" => "tabpanel",
                                        "aria-labelledby" => &button_ids[tab_index],
                                        "tabindex" => "0",
                                        "hidden"; if tab_index > 0,
                                    ))
                                    .contents(&tab.elements);
                                tab_index += 1;
                            }
                            TabViewItem::Content(elements) => {
                                ctx.html()
                                    .div()
                                    .attr(attr!(
                                        "class" => "wj-tabs-content",
                                    ))
                                    .contents(elements);
                            }
                        }
                    }
                });
        });
}

/// A marker in the document-order tab/view sequence of one outermost
/// tabview subtree. Labels are identified by document-order tab index so the
/// flat Text_Wiki lists can be mapped back to hierarchical tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavMarker {
    ViewOpen(usize),
    ViewClose,
    TabOpen(usize),
    TabClose,
}

/// Compute Wikidot's flat nav lists for cleanly nested tabviews.
///
/// Live Wikidot's `Text_Wiki_Parse_Tabview` matches a view with the regex
/// `^[[tabview]] (([[tab]]...[[/tab]])+) [[/tabview]]` (tab bodies lazily to
/// the first `[[/tab]]`) and records the matched tabs as that view's nav.
/// Consuming the first descendant view's closer as the outer view's closer
/// and then re-matching the nested open on the remainder permutes the nav
/// labels across views while the `tabStart`/`tabEnd` tokens (panels) stay in
/// hierarchical order. This marker simulation reproduces those flat lists
/// (verified against saved-page probes `muse-probe-tvp-o3-*`); the renderer
/// then emits panels hierarchically and navs from the simulation.
///
/// Only tab-clean subtrees participate: every descendant view must consist of
/// `Tab` items only (no `Remote` split tabs), and every view must match.
/// `Content` runs (stray/detached closers, prose, literal marker text)
/// inside the subtree are ignored when building markers, exactly as the
/// saved-page recovery shapes (`muse-probe-tfp-w1/w8/w9/w10` and
/// `muse-probe-tfa-v*`) absorb with the permutation applied to the
/// post-recovery tab set; live does not let such runs stop the flat match.
/// Anything else keeps the hierarchical navs, preserving the stray/failed
/// pins.
pub(crate) fn preregister_wikidot_tabview_navs<'t>(
    ctx: &mut HtmlContext<'_, '_, '_, 't>,
    tree: &SyntaxTree<'t>,
) {
    let mut roots: Vec<&[Element<'_>]> = vec![&tree.elements];
    for footnote in ctx.footnotes() {
        roots.push(footnote.as_slice());
    }
    for bibliography in tree.bibliographies.slice() {
        for (_, elements) in bibliography.slice() {
            roots.push(elements.as_slice());
        }
    }
    for root in roots {
        let mut stack: Vec<(&[Element<'_>], usize)> = vec![(root, 0)];
        let mut visited_footnotes: Vec<usize> = Vec::new();
        while let Some((elements, position)) = stack.pop() {
            let Some(element) = elements.get(position) else {
                continue;
            };
            stack.push((elements, position + 1));
            match element {
                Element::TabView(tabs) => {
                    preregister_one_tabview(ctx, tabs);
                }
                Element::Container(container) => {
                    stack.push((container.elements(), 0));
                }
                Element::Table(table) => {
                    let mut cells = Vec::new();
                    for row in &table.rows {
                        for cell in &row.cells {
                            cells.push(cell.elements.as_slice());
                        }
                    }
                    for slice in cells.into_iter().rev() {
                        stack.push((slice, 0));
                    }
                }
                Element::Anchor { elements, .. } => stack.push((elements.as_slice(), 0)),
                Element::Collapsible(collapsible) => {
                    let (elements, unfolded_tail) = collapsible
                        .unfolded_tail_start
                        .map(|start| {
                            collapsible
                                .elements
                                .split_at(start.min(collapsible.elements.len()))
                        })
                        .unwrap_or((collapsible.elements.as_slice(), &[]));
                    stack.push((unfolded_tail, 0));
                    stack.push((elements, 0));
                    stack.push((collapsible.wikidot_block_open_elements.as_slice(), 0));
                }
                Element::Color(color) => {
                    let ColorElement { elements, .. } = color.as_ref();
                    stack.push((elements.as_slice(), 0))
                }
                Element::Include(include) => stack.push((include.elements.as_slice(), 0)),
                Element::WikidotBlockFrame(frame) => {
                    stack.push((frame.children.as_slice(), 0))
                }
                Element::List { items, .. } => {
                    for item in items.iter().rev() {
                        match item {
                            ListItem::Elements { elements, .. } => {
                                stack.push((elements.as_slice(), 0));
                            }
                            ListItem::SubList { element } => {
                                stack.push((std::slice::from_ref(&**element), 0));
                            }
                        }
                    }
                }
                Element::DefinitionList(items) => {
                    for item in items.iter().rev() {
                        stack.push((item.value_elements.as_slice(), 0));
                        stack.push((item.key_elements.as_slice(), 0));
                    }
                }
                Element::Footnote(reference) => {
                    let index = reference.index;
                    if !visited_footnotes.contains(&index)
                        && let Some(body) = ctx.footnotes().get(index.wrapping_sub(1))
                    {
                        visited_footnotes.push(index);
                        stack.push((body.as_slice(), 0));
                    }
                }
                Element::Partial(partial) => match partial {
                    PartialElement::Tab(tab) => stack.push((&tab.elements, 0)),
                    PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                        stack.push((elements.as_slice(), 0));
                    }
                    PartialElement::ListItem(ListItem::SubList { element }) => {
                        stack.push((std::slice::from_ref(&**element), 0));
                    }
                    PartialElement::TableRow(row) => {
                        let mut cells = Vec::new();
                        for cell in &row.cells {
                            cells.push(cell.elements.as_slice());
                        }
                        for slice in cells.into_iter().rev() {
                            stack.push((slice, 0));
                        }
                    }
                    PartialElement::TableCell(cell) => stack.push((&cell.elements, 0)),
                    PartialElement::WikidotFoster(elements) => {
                        stack.push((elements.as_slice(), 0))
                    }
                    PartialElement::WikidotCollapsibleTail(elements) => {
                        stack.push((elements.as_slice(), 0))
                    }
                    PartialElement::RubyText(ruby) => stack.push((&ruby.elements, 0)),
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

fn preregister_one_tabview<'t>(
    ctx: &mut HtmlContext<'_, '_, '_, 't>,
    tabs: &[TabViewItem<'t>],
) {
    if !tabview_subtree_has_nested_tabview(tabs) {
        return;
    }
    let mut collector = TabNavCollector::new(tabs.as_ptr() as usize);
    if !collector.collect_tabview_items(ctx, tabs) {
        return;
    }
    collector.events.push(NavMarker::ViewClose);
    let Some(assignments) =
        simulate_tabview_navs(&collector.events, collector.views.len())
    else {
        return;
    };
    for (view_index, tab_indices) in assignments.iter().enumerate() {
        let view_ptr = collector.views[view_index];
        let nav: Vec<(String, Vec<AttributeMap<'static>>)> = tab_indices
            .iter()
            .filter_map(|tab_index| collector.labels.get(*tab_index).cloned())
            .collect();
        debug_assert_eq!(nav.len(), tab_indices.len());
        ctx.assign_wikidot_tabview_nav(view_ptr, nav);
    }
}

fn tabview_subtree_has_nested_tabview(tabs: &[TabViewItem<'_>]) -> bool {
    fn elements_have_nested(elements: &[Element<'_>]) -> bool {
        let mut found = false;
        for element in elements {
            if matches!(element, Element::TabView(_)) {
                return true;
            }
            element.visit_child_slices(|children| {
                if !found && elements_have_nested(children) {
                    found = true;
                }
            });
            if found {
                return true;
            }
        }
        false
    }
    tabs.iter()
        .any(|item| elements_have_nested(item.elements()))
}

struct TabNavCollector {
    views: Vec<usize>,
    labels: Vec<(String, Vec<AttributeMap<'static>>)>,
    events: Vec<NavMarker>,
    footnote_stack: Vec<usize>,
}

impl TabNavCollector {
    fn new(root_ptr: usize) -> Self {
        TabNavCollector {
            views: vec![root_ptr],
            labels: Vec::new(),
            events: vec![NavMarker::ViewOpen(0)],
            footnote_stack: Vec::new(),
        }
    }

    fn collect_tabview_items<'t>(
        &mut self,
        ctx: &HtmlContext<'_, '_, '_, 't>,
        items: &[TabViewItem<'t>],
    ) -> bool {
        for item in items {
            match item {
                TabViewItem::Tab(tab) => {
                    let tab_index = self.labels.len();
                    self.labels.push((
                        tab.label.to_string(),
                        tab.wikidot_label_spans
                            .iter()
                            .map(AttributeMap::to_owned)
                            .collect(),
                    ));
                    self.events.push(NavMarker::TabOpen(tab_index));
                    if !self.collect_elements(ctx, &tab.elements) {
                        return false;
                    }
                    self.events.push(NavMarker::TabClose);
                }
                TabViewItem::Remote(_) => return false,
                // Content runs carry no tab markers: live's flat match scans
                // straight past stray/prose text between (or after) the tabs
                // it collects (verified against the recovery saved pages).
                TabViewItem::Content(_) => {}
            }
        }
        true
    }

    fn collect_elements<'t>(
        &mut self,
        ctx: &HtmlContext<'_, '_, '_, 't>,
        elements: &[Element<'t>],
    ) -> bool {
        for element in elements {
            match element {
                Element::TabView(tabs) => {
                    let view_index = self.views.len();
                    self.views.push(tabs.as_ptr() as usize);
                    self.events.push(NavMarker::ViewOpen(view_index));
                    if !self.collect_tabview_items(ctx, tabs) {
                        return false;
                    }
                    self.events.push(NavMarker::ViewClose);
                }
                Element::Collapsible(collapsible) => {
                    if !self
                        .collect_elements(ctx, &collapsible.wikidot_block_open_elements)
                    {
                        return false;
                    }
                    let (body, unfolded_tail) =
                        super::collapsible::wikidot_collapsible_body_slices(
                            &collapsible.elements,
                            collapsible.unfolded_tail_start,
                        );
                    if !self.collect_elements(ctx, body)
                        || !self.collect_elements(ctx, unfolded_tail)
                    {
                        return false;
                    }
                }
                Element::Footnote(reference) => {
                    let index = reference.index;
                    if self.footnote_stack.contains(&index) {
                        continue;
                    }
                    let Some(body) = ctx.footnotes().get(index.wrapping_sub(1)) else {
                        continue;
                    };
                    self.footnote_stack.push(index);
                    let ok = self.collect_elements(ctx, body);
                    self.footnote_stack.pop();
                    if !ok {
                        return false;
                    }
                }
                _ => {
                    let mut ok = true;
                    element.visit_child_slices(|children| {
                        if ok && !self.collect_elements(ctx, children) {
                            ok = false;
                        }
                    });
                    if !ok {
                        return false;
                    }
                }
            }
        }
        true
    }
}

fn simulate_tabview_navs(
    events: &[NavMarker],
    view_count: usize,
) -> Option<Vec<Vec<usize>>> {
    let mut consumed = vec![false; events.len()];
    let mut assignments: Vec<Option<Vec<usize>>> = vec![None; view_count];
    // Each pass mirrors one Text_Wiki `preg_replace_callback` run: matches
    // are non-overlapping left-to-right, and a matched view's span is
    // skipped for the rest of the pass, so nested opens match next pass.
    loop {
        let mut changed = false;
        let mut scan = 0usize;
        while scan < events.len() {
            let NavMarker::ViewOpen(view_index) = events[scan] else {
                scan += 1;
                continue;
            };
            if consumed[scan] {
                scan += 1;
                continue;
            }
            let mut pos = scan + 1;
            let mut flat: Vec<(usize, usize, usize)> = Vec::new();
            let close_pos = loop {
                let NavMarker::TabOpen(tab_index) =
                    events.get(pos).copied().unwrap_or(NavMarker::ViewClose)
                else {
                    break None;
                };
                debug_assert!(!consumed[pos]);
                let mut close = pos + 1;
                while close < events.len()
                    && !(events[close] == NavMarker::TabClose && !consumed[close])
                {
                    close += 1;
                }
                if close >= events.len() {
                    break None;
                }
                flat.push((pos, close, tab_index));
                pos = close + 1;
                if events.get(pos).is_some_and(|marker| {
                    matches!(marker, NavMarker::TabOpen(_)) && !consumed[pos]
                }) {
                    continue;
                }
                if events.get(pos) == Some(&NavMarker::ViewClose) && !consumed[pos] {
                    break Some(pos);
                }
                break None;
            };
            let Some(close_pos) = close_pos else {
                scan += 1;
                continue;
            };
            consumed[scan] = true;
            consumed[close_pos] = true;
            for &(open, close, _) in &flat {
                consumed[open] = true;
                consumed[close] = true;
            }
            let tab_indices = flat.iter().map(|&(_, _, index)| index).collect::<Vec<_>>();
            if assignments[view_index].is_some() {
                return None;
            }
            assignments[view_index] = Some(tab_indices);
            changed = true;
            scan = close_pos + 1;
        }
        if !changed {
            break;
        }
    }
    let mut result = Vec::with_capacity(view_count);
    for assignment in assignments {
        result.push(assignment?);
    }
    Some(result)
}

fn render_wikidot_tab_anchor(
    ctx: &mut HtmlContext,
    label: &str,
    label_spans: &[AttributeMap],
) {
    fn render_wrapped(ctx: &mut HtmlContext, label: &str, label_spans: &[AttributeMap]) {
        let Some((attributes, remaining)) = label_spans.split_first() else {
            ctx.html()
                .a()
                .attr(attr!("href" => "javascript:;"))
                .inner(|ctx| {
                    // Live emits an empty anchor, not an
                    // empty <em> wrapper, when the title
                    // resolves to nothing.
                    if !label.is_empty() {
                        ctx.html()
                            .em()
                            .inner(|ctx| ctx.push_escaped_text_preserving_nul(label));
                    }
                });
            return;
        };
        ctx.html().span().attr(attr!(;; attributes)).inner(|ctx| {
            render_wrapped(ctx, label, remaining);
        });
    }
    render_wrapped(ctx, label, label_spans);
}

fn tabview_wrapper_tail<'a, 't>(
    items: &'a [TabViewItem<'t>],
) -> Option<&'a [Element<'t>]> {
    let TabViewItem::Content(elements) = items.last()? else {
        return None;
    };
    let [Element::Container(container)] = elements.as_slice() else {
        return None;
    };
    container
        .attributes()
        .get()
        .contains_key(crate::tree::WIKIDOT_TABVIEW_TAIL_MARKER)
        .then_some(container.elements())
}

/// A row-suffix tail that belongs at the end of `yui-content` (item 84(c)):
/// the suffix run of a table row cut inside the tab above it. Live ejects
/// the tail out of the tab's panel but keeps it inside `yui-content`, with
/// every item after it spilled into the navset (saved-page probes
/// `muse-probe-ft84-t-*`). When an inner block (align/div/note/…) ejected
/// the suffix instead, the tail stays after `yui-content` (the pinned
/// `simple-row-suffix-tabview-tail` shape).
#[derive(Debug, Clone, Copy)]
struct WikidotTabviewRowTail<'a, 't> {
    index: usize,
    elements: &'a [Element<'t>],
    wrapper: bool,
    direct: bool,
    cut: Option<WikidotRowCut>,
}

fn wikidot_tabview_row_suffix_run(elements: &[Element<'_>]) -> bool {
    let mut elements = elements;
    loop {
        let Some(first) = elements.first() else {
            return false;
        };
        match first {
            Element::Text(text) => return text.as_ref() == "||",
            Element::Container(container) => elements = container.elements(),
            _ => return false,
        }
    }
}

fn wikidot_tabview_row_tail_context(
    items: &[TabViewItem<'_>],
    pos: usize,
) -> (bool, Option<WikidotRowCut>) {
    items[..pos]
        .iter()
        .rev()
        .find_map(|item| match item {
            TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => Some((
                tab.elements
                    .iter()
                    .any(|element| matches!(element, Element::Table(_))),
                tab.wikidot_row_cut,
            )),
            _ => None,
        })
        .unwrap_or((false, None))
}

fn wikidot_tabview_row_tail_like<'a, 't>(
    items: &'a [TabViewItem<'t>],
    wrapper_tail: Option<&'a [Element<'t>]>,
) -> Option<WikidotTabviewRowTail<'a, 't>> {
    for (index, item) in items.iter().enumerate() {
        let TabViewItem::Content(elements) = item else {
            continue;
        };
        let post_collapsible_cut = !wikidot_tabview_row_suffix_run(elements)
            && !elements.is_empty()
            && matches!(
                index.checked_sub(1).and_then(|prior| items.get(prior)),
                Some(TabViewItem::Tab(tab) | TabViewItem::Remote(tab))
                    if tab.wikidot_row_cut == Some(WikidotRowCut::Collapsible)
            );
        if wikidot_tabview_row_suffix_run(elements) || post_collapsible_cut {
            let (direct, cut) = wikidot_tabview_row_tail_context(items, index);
            return Some(WikidotTabviewRowTail {
                index,
                elements,
                wrapper: false,
                direct,
                cut,
            });
        }
    }
    if let Some(elements) = wrapper_tail {
        let (direct, cut) = wikidot_tabview_row_tail_context(items, items.len());
        return Some(WikidotTabviewRowTail {
            index: items.len(),
            elements,
            wrapper: true,
            direct,
            cut,
        });
    }
    None
}

/// Whether any nested tabview inside these elements ended its own
/// `yui-content` on a row-suffix tail (live propagates that break to every
/// enclosing view, probes `muse-probe-ft84r-p4-b9/-b10/-b11`).
fn elements_contain_row_tail_run(elements: &[Element<'_>]) -> bool {
    elements.iter().any(element_contains_row_tail_view)
}

fn element_contains_row_tail_view(element: &Element<'_>) -> bool {
    match element {
        Element::TabView(items) => items_contain_row_tail(items),
        Element::Container(container) => {
            elements_contain_row_tail_run(container.elements())
        }
        Element::WikidotBlockFrame(frame) => {
            elements_contain_row_tail_run(&frame.children)
        }
        Element::Collapsible(collapsible) => {
            elements_contain_row_tail_run(&collapsible.elements)
        }
        Element::Include(include) => elements_contain_row_tail_run(&include.elements),
        Element::Anchor {
            elements: children, ..
        } => elements_contain_row_tail_run(children),
        Element::Color(color) => {
            let ColorElement {
                elements: children, ..
            } = color.as_ref();
            elements_contain_row_tail_run(children)
        }
        Element::Table(table) => table.rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|cell| elements_contain_row_tail_run(&cell.elements))
        }),
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => {
                elements_contain_row_tail_run(elements)
            }
            ListItem::SubList { element } => element_contains_row_tail_view(element),
        }),
        Element::DefinitionList(items) => items.iter().any(|item| {
            elements_contain_row_tail_run(&item.key_elements)
                || elements_contain_row_tail_run(&item.value_elements)
        }),
        Element::Partial(partial) => match partial {
            PartialElement::Tab(tab) => elements_contain_row_tail_run(&tab.elements),
            PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                elements_contain_row_tail_run(elements)
            }
            PartialElement::ListItem(ListItem::SubList { element }) => {
                element_contains_row_tail_view(element)
            }
            PartialElement::TableRow(row) => row
                .cells
                .iter()
                .any(|cell| elements_contain_row_tail_run(&cell.elements)),
            PartialElement::TableCell(cell) => {
                elements_contain_row_tail_run(&cell.elements)
            }
            PartialElement::WikidotFoster(elements)
            | PartialElement::WikidotCollapsibleTail(elements) => {
                elements_contain_row_tail_run(elements)
            }
            PartialElement::RubyText(ruby) => {
                elements_contain_row_tail_run(&ruby.elements)
            }
            _ => false,
        },
        _ => false,
    }
}

fn items_contain_row_tail(items: &[TabViewItem<'_>]) -> bool {
    items.iter().any(|item| match item {
        TabViewItem::Content(elements) => wikidot_tabview_row_suffix_run(elements),
        TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
            elements_contain_row_tail_run(&tab.elements)
        }
    })
}

/// Drop a trailing line break from a row-tail run (live's `yui-content`
/// ends at the tail without it, e.g. `**` with no trailing break).
fn wikidot_tabview_row_tail_run<'a, 't>(
    elements: &'a [Element<'t>],
) -> &'a [Element<'t>] {
    let mut end = elements.len();
    while end > 0
        && matches!(
            elements[end - 1],
            Element::LineBreak | Element::LineBreaks { .. }
        )
    {
        end -= 1;
    }
    &elements[..end]
}

#[derive(Debug, Clone, Copy)]
enum NestedTabviewLift<'a, 't> {
    PanelsToContent {
        panels: &'a [TabViewItem<'t>],
    },
    PanelsToNavset {
        panels: &'a [TabViewItem<'t>],
        tail_after_navset: Option<&'a [Element<'t>]>,
        literals: Option<&'a [Element<'t>]>,
    },
    TailToContent {
        elements: &'a [Element<'t>],
    },
}

fn row_tail_elements<'a, 't>(elements: &'a [Element<'t>]) -> &'a [Element<'t>] {
    if let [Element::Container(container)] = elements
        && container
            .attributes()
            .get()
            .contains_key(crate::tree::WIKIDOT_TABVIEW_TAIL_MARKER)
    {
        return container.elements();
    }
    elements
}

fn nested_tabview_lift<'a, 't>(
    items: &'a [TabViewItem<'t>],
) -> Option<NestedTabviewLift<'a, 't>> {
    let wrapper_tail = tabview_wrapper_tail(items);
    let mut tail_index = None;
    for (index, item) in items.iter().enumerate() {
        if let TabViewItem::Content(elements) = item
            && wikidot_tabview_row_suffix_run(elements)
        {
            tail_index = Some(index);
            break;
        }
    }
    let tail_index = match (tail_index, wrapper_tail) {
        (Some(index), _) => index,
        (None, Some(_)) => items.len(),
        (None, None) => return None,
    };
    let stray_index = items.iter().position(|item| match item {
        TabViewItem::Content(elements) => wikidot_tabview_stray_split(elements).is_some(),
        TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
            elements_contain_stray_tab_close(&tab.elements)
        }
    });
    let cut = items[..tail_index.min(items.len())]
        .iter()
        .rev()
        .find_map(|item| match item {
            TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => Some(tab.wikidot_row_cut),
            _ => None,
        })
        .flatten();
    if cut == Some(WikidotRowCut::Collapsible)
        && stray_index.is_some_and(|index| index < tail_index)
        && tail_index + 1 == items.len()
        && let Some(elements) = wrapper_tail
    {
        return Some(NestedTabviewLift::TailToContent {
            elements: row_tail_elements(wikidot_tabview_row_tail_run(elements)),
        });
    }
    let Some(TabViewItem::Content(tail_elements)) = items.get(tail_index) else {
        return None;
    };
    let later = &items[tail_index + 1..];
    let panels_len = later
        .iter()
        .rposition(|item| matches!(item, TabViewItem::Tab(_) | TabViewItem::Remote(_)))
        .map(|index| index + 1)
        .unwrap_or(0);
    let panels = &later[..panels_len];
    let trailing_tail = match later.get(panels_len) {
        Some(TabViewItem::Content(elements)) => {
            let elements = row_tail_elements(wikidot_tabview_row_tail_run(elements));
            (!elements.is_empty()).then_some(elements)
        }
        _ => None,
    };
    let literals = wikidot_tabview_stray_split(tail_elements)
        .map(|(_, post_start)| &tail_elements[post_start..])
        .filter(|rest| !rest.is_empty());
    if stray_index.is_some() && cut == Some(WikidotRowCut::Collapsible) {
        return Some(NestedTabviewLift::PanelsToNavset {
            panels,
            tail_after_navset: trailing_tail,
            literals,
        });
    }
    if cut == Some(WikidotRowCut::Collapsible) {
        return Some(NestedTabviewLift::PanelsToContent { panels });
    }
    None
}

fn tab_elements_nested_lift<'a, 't>(
    elements: &'a [Element<'t>],
) -> Option<NestedTabviewLift<'a, 't>> {
    elements.iter().find_map(|element| match element {
        Element::TabView(items) => nested_tabview_lift(items),
        _ => None,
    })
}

struct WikidotTabviewRenderCtx {
    depth: usize,
    multi_tab_recovery: bool,
    tab_index: usize,
}

impl WikidotTabviewRenderCtx {
    fn render_item(
        &mut self,
        ctx: &mut HtmlContext,
        item: &TabViewItem,
        override_elements: Option<&[Element]>,
    ) {
        render_wikidot_tabview_yui_item(
            ctx,
            item,
            &mut self.tab_index,
            self.multi_tab_recovery,
            override_elements,
            self.depth,
        );
    }
}

struct NavsetSpillBreak {
    item_index: usize,
    post_start: Option<usize>,
}

struct WikidotTabviewSpill<'a, 't> {
    spill_from: usize,
    spill_break: Option<NavsetSpillBreak>,
    deferred_lift_break: bool,
    post_lift_panels: Vec<&'a TabViewItem<'t>>,
    post_lift_literals: Option<&'a [Element<'t>]>,
    after_navset_lift_tail: Option<&'a [Element<'t>]>,
    lift_consumed: bool,
    close_tail: Option<Vec<Element<'t>>>,
}

impl<'a, 't> WikidotTabviewSpill<'a, 't> {
    fn new(item_count: usize) -> Self {
        WikidotTabviewSpill {
            spill_from: item_count,
            spill_break: None,
            deferred_lift_break: false,
            post_lift_panels: Vec::new(),
            post_lift_literals: None,
            after_navset_lift_tail: None,
            lift_consumed: false,
            close_tail: None,
        }
    }
}

struct WikidotTabviewRowTails<'a, 't> {
    yui_tail: Option<WikidotTabviewRowTail<'a, 't>>,
    navset_tail: Option<WikidotTabviewRowTail<'a, 't>>,
    close_tail: Option<WikidotTabviewRowTail<'a, 't>>,
    navset_break_spill: bool,
}

fn truncate_row_tail_at_break<'a, 't>(
    elements: &'a [Element<'t>],
    tail_index: usize,
    break_point: Option<&WikidotTabviewBreak>,
) -> &'a [Element<'t>] {
    match (break_point, tail_index) {
        (Some(point), index) if point.item_index == index => match point.run_split {
            Some((pre_end, _)) => &elements[..pre_end.min(elements.len())],
            None => elements,
        },
        _ => elements,
    }
}

fn render_wikidot_tabview_nav(
    ctx: &mut HtmlContext,
    items: &[TabViewItem],
    nav_override: Option<&[(String, Vec<AttributeMap<'static>>)]>,
) {
    ctx.html()
        .ul()
        .attr(attr!("class" => "yui-nav"))
        .inner(|ctx| {
            if let Some(nav) = nav_override {
                for (tab_index, (label, spans)) in nav.iter().enumerate() {
                    ctx.html()
                        .li()
                        .attr(attr!(
                            "class" => "selected"; if tab_index == 0,
                        ))
                        .inner(|ctx| {
                            render_wikidot_tab_anchor(ctx, label, spans);
                        });
                }
                return;
            }
            let mut tab_index = 0usize;
            for item in items {
                let (TabViewItem::Tab(tab) | TabViewItem::Remote(tab)) = item else {
                    continue;
                };
                ctx.html()
                    .li()
                    .attr(attr!(
                        "class" => "selected"; if tab_index == 0,
                    ))
                    .inner(|ctx| {
                        render_wikidot_tab_anchor(
                            ctx,
                            &tab.label,
                            &tab.wikidot_label_spans,
                        );
                    });
                tab_index += 1;
            }
        });
}

fn classify_wikidot_tabview_row_tails<'a, 't>(
    items: &'a [TabViewItem<'t>],
    tail: Option<&'a [Element<'t>]>,
    depth: usize,
    tab_count: usize,
    own_lift: Option<NestedTabviewLift<'a, 't>>,
    break_point: Option<&WikidotTabviewBreak>,
) -> WikidotTabviewRowTails<'a, 't> {
    let lift_splits_content = own_lift.is_some();
    let any_row_tail = (tab_count > 0)
        .then(|| wikidot_tabview_row_tail_like(items, tail))
        .flatten();
    let navset_break_spill = depth >= 1
        && break_point.is_some_and(|point| {
            any_row_tail.is_some_and(|tail| tail.index <= point.item_index)
        });
    let row_tail = (tab_count > 0 && (break_point.is_none() || lift_splits_content))
        .then_some(any_row_tail)
        .flatten();
    let (yui_tail, navset_tail, close_tail) = match row_tail {
        Some(_) if matches!(own_lift, Some(NestedTabviewLift::TailToContent { .. })) => {
            (None, None, None)
        }
        Some(row_tail) if row_tail.cut == Some(WikidotRowCut::Collapsible) => {
            if row_tail.direct && (depth == 0 || own_lift.is_some()) {
                (None, None, Some(row_tail))
            } else {
                (None, Some(row_tail), None)
            }
        }
        Some(row_tail) if row_tail.direct && own_lift.is_none() => {
            (Some(row_tail), None, None)
        }
        Some(row_tail) => (None, Some(row_tail), None),
        None => (None, None, None),
    };
    WikidotTabviewRowTails {
        yui_tail,
        navset_tail,
        close_tail,
        navset_break_spill,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_wikidot_tabview_content<'a, 't>(
    ctx: &mut HtmlContext,
    items: &'a [TabViewItem<'t>],
    item_lifts: &[Option<NestedTabviewLift<'a, 't>>],
    tab_count: usize,
    nested_break: Option<usize>,
    break_point: Option<&WikidotTabviewBreak>,
    lift_hoists_tail: bool,
    tails: &WikidotTabviewRowTails<'a, 't>,
    render_ctx: &mut WikidotTabviewRenderCtx,
    spill: &mut WikidotTabviewSpill<'a, 't>,
) {
    ctx.html()
        .div()
        .attr(attr!("class" => "yui-content"))
        .inner(|ctx| {
            if tab_count == 0 {
                render_wikidot_tabview_content_only(ctx, items);
                return;
            }
            let mut content_end = if let Some(index) = nested_break {
                index + 1
            } else if let Some(point) = break_point {
                if lift_hoists_tail {
                    point.item_index
                } else {
                    point.item_index + 1
                }
            } else if let Some(tail) = &tails.close_tail {
                tail.index.min(items.len())
            } else if let Some(ytail) = &tails.yui_tail {
                ytail.index.saturating_add(1).min(items.len())
            } else if let Some(tail) = &tails.navset_tail {
                tail.index.min(items.len())
            } else {
                items.len()
            };
            let mut position = 0usize;
            while position < content_end {
                let item = &items[position];
                let mut emitted_lift_break = false;
                if render_ctx.depth == 0 {
                    if spill.deferred_lift_break {
                        ctx.push_raw_str("<br>");
                        spill.deferred_lift_break = false;
                        emitted_lift_break = true;
                    }
                    ctx.arm_wikidot_tabview_lift();
                }
                let prev_is_tab = !emitted_lift_break
                    && position > 0
                    && matches!(items[position - 1], TabViewItem::Tab(_));
                if let Some(ytail) = &tails.yui_tail
                    && !ytail.wrapper
                    && position == ytail.index
                    && let TabViewItem::Content(_) = item
                {
                    let run = wikidot_tabview_row_tail_run(ytail.elements);
                    if prev_is_tab && wikidot_tabview_content_starts_with_bare_text(run) {
                        ctx.push_raw('\n');
                    }
                    render_ctx.render_item(ctx, item, Some(run));
                } else if let Some(point) = break_point
                    && position == point.item_index
                    && let Some((pre_end, _)) = point.run_split
                    && let TabViewItem::Content(elements) = item
                {
                    let run = &elements[..pre_end];
                    if prev_is_tab && wikidot_tabview_content_starts_with_bare_text(run) {
                        ctx.push_raw('\n');
                    }
                    render_ctx.render_item(ctx, item, Some(run));
                } else {
                    if prev_is_tab
                        && let TabViewItem::Content(elements) = item
                        && wikidot_tabview_content_starts_with_bare_text(elements)
                    {
                        ctx.push_raw('\n');
                    }
                    render_ctx.render_item(ctx, item, None);
                }
                if let Some(Some(lift)) = item_lifts.get(position) {
                    match *lift {
                        NestedTabviewLift::PanelsToContent { panels } => {
                            for panel in panels {
                                render_ctx.render_item(ctx, panel, None);
                            }
                            content_end = position + 1;
                            spill.spill_from = content_end;
                            spill.lift_consumed = true;
                        }
                        NestedTabviewLift::PanelsToNavset {
                            panels,
                            tail_after_navset,
                            literals,
                        } => {
                            content_end = position + 1;
                            spill.spill_from = content_end;
                            spill.post_lift_panels = panels.iter().collect();
                            spill.post_lift_literals = literals;
                            if let Some(tail) = tail_after_navset {
                                spill.after_navset_lift_tail = Some(tail);
                            }
                            spill.lift_consumed = true;
                        }
                        NestedTabviewLift::TailToContent { elements } => {
                            render_elements(ctx, elements);
                            content_end = position + 1;
                            spill.spill_from = content_end;
                            spill.lift_consumed = true;
                        }
                    }
                }
                if render_ctx.depth == 0 && Some(position) != nested_break {
                    spill.deferred_lift_break =
                        flush_wikidot_tabview_lifts(ctx, spill.deferred_lift_break);
                }
                position += 1;
            }
            if let Some(ytail) = &tails.yui_tail
                && ytail.wrapper
            {
                render_elements(ctx, wikidot_tabview_row_tail_run(ytail.elements));
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn render_wikidot_tabview_after_content<'a, 't>(
    ctx: &mut HtmlContext,
    items: &'a [TabViewItem<'t>],
    tail: Option<&'a [Element<'t>]>,
    trailing: &[Element<'t>],
    own_lift: Option<NestedTabviewLift<'a, 't>>,
    lift_hoists_tail: bool,
    nested_break: Option<usize>,
    break_point: Option<&WikidotTabviewBreak>,
    tails: &WikidotTabviewRowTails<'a, 't>,
    render_ctx: &mut WikidotTabviewRenderCtx,
    spill: &mut WikidotTabviewSpill<'a, 't>,
) {
    if spill.lift_consumed {
        if let Some(literals) = spill.post_lift_literals {
            render_elements(ctx, literals);
        }
        for panel in &spill.post_lift_panels {
            render_ctx.render_item(ctx, panel, None);
        }
    }
    if render_ctx.depth == 0 && nested_break.is_some() && !spill.lift_consumed {
        spill.deferred_lift_break =
            flush_wikidot_tabview_lifts(ctx, spill.deferred_lift_break);
        if spill.deferred_lift_break {
            ctx.push_raw_str("<br>");
        }
    }
    if spill.lift_consumed {
    } else if let Some(index) = nested_break {
        for item in &items[index + 1..] {
            render_ctx.render_item(ctx, item, None);
        }
    } else if lift_hoists_tail {
    } else if let Some(point) = break_point {
        if tails.navset_break_spill {
            spill.spill_break = Some(NavsetSpillBreak {
                item_index: point.item_index,
                post_start: point.run_split.map(|(_, post)| post),
            });
        } else {
            if let (Some((_, post_start)), Some(item)) =
                (point.run_split, items.get(point.item_index))
                && let TabViewItem::Content(elements) = item
            {
                render_ctx.render_item(ctx, item, Some(&elements[post_start..]));
            }
            for item in &items[point.item_index + 1..] {
                render_ctx.render_item(ctx, item, None);
            }
        }
    }
    if let Some(ytail) = &tails.yui_tail
        && !ytail.wrapper
    {
        for item in &items[ytail.index + 1..] {
            render_ctx.render_item(ctx, item, None);
        }
    }
    if let Some(navset_tail) = &tails.navset_tail {
        let elements = truncate_row_tail_at_break(
            navset_tail.elements,
            navset_tail.index,
            break_point,
        );
        render_elements(ctx, wikidot_tabview_row_tail_run(elements));
        if own_lift.is_none() {
            spill.spill_from = navset_tail.index.saturating_add(1).min(items.len());
        }
    }
    if let Some(tail) = tail {
        let rendered = own_lift.is_some()
            || tails.yui_tail.is_some_and(|ytail| ytail.wrapper)
            || tails.navset_tail.is_some_and(|tail| tail.wrapper)
            || tails.close_tail.is_some_and(|tail| tail.wrapper);
        if !rendered {
            render_elements(ctx, wikidot_tabview_row_tail_run(tail));
        }
    }
    for element in trailing {
        render_element(ctx, element);
    }
}

fn render_wikidot_tabview_after_navset<'a, 't>(
    ctx: &mut HtmlContext,
    items: &'a [TabViewItem<'t>],
    render_ctx: &mut WikidotTabviewRenderCtx,
    spill: &mut WikidotTabviewSpill<'a, 't>,
) {
    if let Some(tail) = &spill.close_tail {
        render_elements(ctx, tail);
    }
    if spill.lift_consumed {
        if let Some(tail) = spill.after_navset_lift_tail {
            render_elements(ctx, tail);
        }
        if render_ctx.depth == 0 {
            spill.deferred_lift_break =
                flush_wikidot_tabview_lifts(ctx, spill.deferred_lift_break);
            if spill.deferred_lift_break {
                ctx.push_raw_str("<br>");
            }
        }
    }
    if let Some(spill_break) = &spill.spill_break {
        if let (Some(post_start), Some(item)) =
            (spill_break.post_start, items.get(spill_break.item_index))
            && let TabViewItem::Content(elements) = item
        {
            render_ctx.render_item(
                ctx,
                item,
                Some(&elements[post_start.min(elements.len())..]),
            );
        }
        for item in &items[spill_break.item_index + 1..] {
            render_ctx.render_item(ctx, item, None);
        }
    }
    for item in &items[spill.spill_from.min(items.len())..] {
        render_ctx.render_item(ctx, item, None);
    }
}

fn render_wikidot_tabview(ctx: &mut HtmlContext, items: &[TabViewItem]) {
    let depth = ctx.wikidot_tabview_depth();
    ctx.set_wikidot_tabview_depth(depth + 1);
    let (items, trailing) = split_bibliography_split_tail(items);
    let own_lift = (depth >= 1).then(|| nested_tabview_lift(items)).flatten();
    let tail = tabview_wrapper_tail(items);
    let items = if tail.is_some() {
        items.split_last().map(|(_, head)| head).unwrap_or(items)
    } else {
        items
    };
    let item_lifts: Vec<Option<NestedTabviewLift<'_, '_>>> = items
        .iter()
        .map(|item| match item {
            TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
                tab_elements_nested_lift(&tab.elements)
            }
            TabViewItem::Content(_) => None,
        })
        .collect();
    let lift_hoists_tail =
        matches!(own_lift, Some(NestedTabviewLift::PanelsToNavset { .. }));
    let id = ctx.random().generate_wikidot_tabview_id();
    let init_script = ctx.resource_policy().wikidot_tabview_init_script();
    if init_script.is_none() {
        ctx.require_wikidot_tab_view(id.clone());
    }

    let nav_override = ctx.wikidot_tabview_nav(items.as_ptr() as usize).cloned();
    let tab_count = items
        .iter()
        .filter(|item| matches!(item, TabViewItem::Tab(_) | TabViewItem::Remote(_)))
        .count();
    let mut render_ctx = WikidotTabviewRenderCtx {
        depth,
        multi_tab_recovery: tab_count > 1,
        tab_index: 0,
    };
    let mut spill = WikidotTabviewSpill::new(items.len());
    ctx.html()
        .div()
        .attr(attr!("id" => &id, "class" => "yui-navset"))
        .inner(|ctx| {
            render_wikidot_tabview_nav(ctx, items, nav_override.as_deref());

            // A stray escaped `[[/tab]]` inside a nested view's Content run
            // ends that view's `yui-content` at the marker (live leaves the
            // marker in the outermost view's content; see
            // `find_wikidot_tabview_break`). The rendering below emits the
            // prefix items into `yui-content` and the rest into the spill
            // region after it, both inside this navset.
            let break_point = if depth >= 1 && tab_count > 0 {
                find_wikidot_tabview_break(ctx, items)
            } else {
                None
            };
            let tails = classify_wikidot_tabview_row_tails(
                items,
                tail,
                depth,
                tab_count,
                own_lift,
                break_point.as_ref(),
            );
            if let Some(close_tail) = &tails.close_tail {
                let elements = truncate_row_tail_at_break(
                    close_tail.elements,
                    close_tail.index,
                    break_point.as_ref(),
                );
                spill.close_tail = Some(wikidot_tabview_row_tail_run(elements).to_vec());
                spill.spill_from = if own_lift.is_some() {
                    items.len()
                } else {
                    close_tail.index.saturating_add(1).min(items.len())
                };
            }
            let nested_break = items
                .iter()
                .position(|item| match item {
                    TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
                        elements_contain_row_tail_run(&tab.elements)
                    }
                    TabViewItem::Content(_) => false,
                })
                .filter(|index| *index + 1 < items.len());
            let tails = WikidotTabviewRowTails {
                navset_tail: tails.navset_tail.filter(|_| {
                    nested_break.is_none() && (break_point.is_none() || lift_hoists_tail)
                }),
                ..tails
            };
            render_wikidot_tabview_content(
                ctx,
                items,
                &item_lifts,
                tab_count,
                nested_break,
                break_point.as_ref(),
                lift_hoists_tail,
                &tails,
                &mut render_ctx,
                &mut spill,
            );
            render_wikidot_tabview_after_content(
                ctx,
                items,
                tail,
                trailing,
                own_lift,
                lift_hoists_tail,
                nested_break,
                break_point.as_ref(),
                &tails,
                &mut render_ctx,
                &mut spill,
            );
        });
    if let Some(script) = init_script {
        ctx.push_raw_str(script);
    }
    render_wikidot_tabview_after_navset(ctx, items, &mut render_ctx, &mut spill);
    ctx.set_wikidot_tabview_depth(depth);
}

/// Where a nested legacy tabview's `yui-content` stops because of a stray
/// escaped `[[/tab]]` in a Content run: the last prefix item, plus the split
/// of that item's run when the stray is in this view's own Content item.
struct WikidotTabviewBreak {
    item_index: usize,
    run_split: Option<(usize, usize)>,
}

fn find_wikidot_tabview_break(
    ctx: &mut HtmlContext,
    items: &[TabViewItem],
) -> Option<WikidotTabviewBreak> {
    if !ctx.wikidot_tabview_lift_armed() {
        return None;
    }
    for (index, item) in items.iter().enumerate() {
        match item {
            TabViewItem::Content(elements) => {
                if let Some(split) = wikidot_tabview_stray_split(elements) {
                    ctx.queue_wikidot_tabview_lift();
                    return Some(WikidotTabviewBreak {
                        item_index: index,
                        run_split: Some(split),
                    });
                }
            }
            TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
                if elements_contain_stray_tab_close(&tab.elements) {
                    return Some(WikidotTabviewBreak {
                        item_index: index,
                        run_split: None,
                    });
                }
            }
        }
    }
    None
}

/// Split a Content run at its first literal `[[/tab]]` text run, returning
/// the pre-marker end (with trailing line breaks dropped: live ends the
/// content before the marker without them) and the post-marker start (with
/// one leading line break dropped: the marker line's own break is consumed
/// by the lift, whose `<br>[[/tab]]<br>` carries it).
fn wikidot_tabview_stray_split(elements: &[Element]) -> Option<(usize, usize)> {
    let flat: Vec<&Element> = elements.iter().collect();
    for start in 0..flat.len() {
        if let Some(end) = match_wikidot_literal_text_run(&flat, start, "[[/tab]]") {
            let mut pre_end = start;
            while pre_end > 0
                && matches!(
                    flat[pre_end - 1],
                    Element::LineBreak | Element::LineBreaks { .. }
                )
            {
                pre_end -= 1;
            }
            let mut post_start = end;
            if matches!(
                flat.get(post_start),
                Some(Element::LineBreak | Element::LineBreaks { .. })
            ) {
                post_start += 1;
            }
            return Some((pre_end, post_start));
        }
    }
    None
}

fn elements_contain_stray_tab_close(elements: &[Element]) -> bool {
    elements.iter().any(|element| match element {
        Element::TabView(items) => items.iter().any(|item| match item {
            TabViewItem::Content(elements) => {
                wikidot_tabview_stray_split(elements).is_some()
            }
            TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
                elements_contain_stray_tab_close(&tab.elements)
            }
        }),
        Element::Container(container) => {
            elements_contain_stray_tab_close(container.elements())
        }
        Element::Table(table) => table.rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|cell| elements_contain_stray_tab_close(&cell.elements))
        }),
        Element::Anchor { elements, .. } => elements_contain_stray_tab_close(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_contain_stray_tab_close(elements)
        }
        Element::Include(include) => elements_contain_stray_tab_close(&include.elements),
        Element::WikidotBlockFrame(frame) => {
            elements_contain_stray_tab_close(&frame.children)
        }
        Element::Collapsible(collapsible) => {
            let (elements, unfolded_tail) = collapsible
                .unfolded_tail_start
                .map(|start| {
                    collapsible
                        .elements
                        .split_at(start.min(collapsible.elements.len()))
                })
                .unwrap_or((collapsible.elements.as_slice(), &[][..]));
            elements_contain_stray_tab_close(elements)
                || elements_contain_stray_tab_close(unfolded_tail)
                || elements_contain_stray_tab_close(
                    &collapsible.wikidot_block_open_elements,
                )
        }
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => {
                elements_contain_stray_tab_close(elements)
            }
            ListItem::SubList { element } => {
                elements_contain_stray_tab_close(std::slice::from_ref(&**element))
            }
        }),
        Element::DefinitionList(items) => items.iter().any(|item| {
            elements_contain_stray_tab_close(&item.key_elements)
                || elements_contain_stray_tab_close(&item.value_elements)
        }),
        Element::Partial(partial) => match partial {
            PartialElement::Tab(tab) => elements_contain_stray_tab_close(&tab.elements),
            PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                elements_contain_stray_tab_close(elements)
            }
            PartialElement::ListItem(ListItem::SubList { element }) => {
                elements_contain_stray_tab_close(std::slice::from_ref(&**element))
            }
            PartialElement::TableRow(row) => row
                .cells
                .iter()
                .any(|cell| elements_contain_stray_tab_close(&cell.elements)),
            PartialElement::TableCell(cell) => {
                elements_contain_stray_tab_close(&cell.elements)
            }
            PartialElement::WikidotFoster(elements)
            | PartialElement::WikidotCollapsibleTail(elements) => {
                elements_contain_stray_tab_close(elements)
            }
            PartialElement::RubyText(ruby) => {
                elements_contain_stray_tab_close(&ruby.elements)
            }
            _ => false,
        },
        _ => false,
    })
}

fn wikidot_tabview_content_starts_with_bare_text(elements: &[Element]) -> bool {
    matches!(
        elements.first(),
        Some(Element::Text(text)) if !text.is_empty() && !text.starts_with('\n')
    )
}

fn render_wikidot_tabview_yui_item(
    ctx: &mut HtmlContext,
    item: &TabViewItem,
    tab_index: &mut usize,
    multi_tab_recovery: bool,
    content_run: Option<&[Element]>,
    depth: usize,
) {
    match item {
        TabViewItem::Tab(tab) => {
            let tab_id = format!("wiki-tab-0-{tab_index}");
            let index = *tab_index;
            *tab_index += 1;
            // Live closes an outermost panel right after a strayed inner
            // view: everything after it in the panel spills into the
            // outermost content (probes `muse-probe-tte-m1/m2`).
            let panel_break = if depth == 0 {
                tab.elements
                    .iter()
                    .enumerate()
                    .find(|(_, element)| {
                        elements_contain_stray_tab_close(std::slice::from_ref(element))
                    })
                    .map(|(position, _)| position)
                    .filter(|position| *position + 1 < tab.elements.len())
            } else {
                None
            };
            if let Some(break_at) = panel_break {
                if index > 0 {
                    ctx.push_raw_str(&format!(
                        "<div id=\"{tab_id}\" style=\"display:none\">"
                    ));
                } else {
                    ctx.push_raw_str(&format!("<div id=\"{tab_id}\">"));
                }
                render_elements(ctx, &tab.elements[..=break_at]);
                ctx.push_raw_str("</div>");
                render_elements(ctx, &tab.elements[break_at + 1..]);
            } else {
                // Live Wikidot hides every panel after the first inline.
                ctx.html()
                    .div()
                    .attr(attr!(
                        "id" => &tab_id,
                        "style" => "display:none"; if index > 0,
                    ))
                    .contents(&tab.elements);
            }
        }
        TabViewItem::Remote(_) => {
            *tab_index += 1;
        }
        TabViewItem::Content(elements) => {
            let run = content_run.unwrap_or(elements);
            let flat: Vec<&Element> = run.iter().collect();
            if wikidot_tabview_content_has_literal_tabview_closer(&flat) {
                render_wikidot_tabview_content_stream(ctx, &flat, multi_tab_recovery);
            } else {
                render_elements(ctx, run);
            }
        }
    }
}

/// Emit queued lifted `[[/tab]]` markers in the outermost view's content:
/// each as `<br>[[/tab]]`, with the trailing `<br>` deferred until the next
/// item (live drops it when the marker ends the content). Returns whether a
/// deferred break is pending.
fn flush_wikidot_tabview_lifts(ctx: &mut HtmlContext, deferred_break: bool) -> bool {
    let mut lifts = ctx.take_wikidot_tabview_lifts();
    let mut deferred = deferred_break;
    while lifts > 0 {
        ctx.push_raw_str("<br>[[/tab]]");
        lifts -= 1;
        deferred = true;
    }
    deferred
}

fn split_bibliography_split_tail<'a, 't>(
    items: &'a [TabViewItem<'t>],
) -> (&'a [TabViewItem<'t>], &'a [Element<'t>]) {
    let Some((last, head)) = items.split_last() else {
        return (items, &[]);
    };
    let TabViewItem::Content(elements) = last else {
        return (items, &[]);
    };
    if elements.is_empty()
        || !elements.iter().all(|element| {
            let Element::Container(container) = element else {
                return false;
            };
            container.ctype() == ContainerType::Div
                && container
                    .attributes()
                    .get()
                    .get("class")
                    .is_some_and(|class| {
                        class.split_whitespace().any(|part| part == "bibitem")
                    })
        })
    {
        return (items, &[]);
    }
    (head, elements)
}

fn wikidot_tabview_content_has_literal_tabview_closer(elements: &[&Element]) -> bool {
    let mut buf = String::new();
    for element in elements {
        if let Element::Text(text) = element {
            buf.push_str(text.as_ref());
            if buf.contains("[[/tabview]]") || buf.contains("[[/tabs]]") {
                return true;
            }
            if buf.len() > 32 {
                buf.clear();
            }
        }
    }
    false
}

fn match_wikidot_literal_text_run<'t>(
    elements: &[&'t Element<'t>],
    start: usize,
    pattern: &str,
) -> Option<usize> {
    let mut i = start;
    let mut need = pattern;
    while !need.is_empty() {
        let Element::Text(text) = elements.get(i)? else {
            return None;
        };
        let frag = text.as_ref();
        if frag.is_empty() {
            i += 1;
            continue;
        }
        if need.starts_with(frag) {
            need = need.get(frag.len()..)?;
            i += 1;
        } else {
            return None;
        }
    }
    Some(i)
}

fn compact_wikidot_literal_adjacent_tabview_recovery<'t>(
    elements: &[&'t Element<'t>],
    multi_tab_recovery: bool,
) -> Vec<&'t Element<'t>> {
    if !multi_tab_recovery {
        return elements.to_vec();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < elements.len() {
        let compact_range = (|| {
            let close_end = match_wikidot_literal_text_run(elements, i, "[[/tabview]]")?;
            if close_end >= elements.len() {
                return None;
            }
            if !matches!(
                *elements[close_end],
                Element::LineBreak | Element::LineBreaks { .. }
            ) {
                return None;
            }
            let open_end =
                match_wikidot_literal_text_run(elements, close_end + 1, "[[tabview]]")?;
            Some((close_end, open_end))
        })();
        if let Some((close_end, open_end)) = compact_range {
            out.extend_from_slice(&elements[i..close_end]);
            out.extend_from_slice(&elements[(close_end + 1)..open_end]);
            i = open_end;
        } else {
            out.push(elements[i]);
            i += 1;
        }
    }
    out
}

fn render_wikidot_tabview_content_group(
    ctx: &mut HtmlContext,
    group: &[&Element],
    paragraph: bool,
) {
    if group.is_empty() {
        return;
    }
    if paragraph {
        ctx.html().tag("p").inner(|ctx| {
            for element in group {
                render_element(ctx, element);
            }
        });
    } else {
        for element in group {
            render_element(ctx, element);
        }
    }
}

fn render_wikidot_tabview_content_stream<'t>(
    ctx: &mut HtmlContext,
    elements: &[&'t Element<'t>],
    multi_tab_recovery: bool,
) {
    let flat =
        compact_wikidot_literal_adjacent_tabview_recovery(elements, multi_tab_recovery);
    for element in flat {
        render_element(ctx, element);
    }
}

fn render_wikidot_tabview_content_only(ctx: &mut HtmlContext, items: &[TabViewItem]) {
    let mut flat: Vec<&Element> = Vec::new();
    for item in items {
        if let TabViewItem::Content(elements) = item {
            flat.extend(elements.iter());
        }
    }
    if flat.iter().all(|element| element.paragraph_safe()) {
        ctx.html().tag("p").inner(|ctx| {
            for element in &flat {
                render_element(ctx, element);
            }
        });
        return;
    }
    let mut group: Vec<&Element> = Vec::new();
    let mut first_group = true;
    for element in &flat {
        if element.paragraph_safe() {
            group.push(*element);
            continue;
        }
        let mut stripped = false;
        while matches!(group.last(), Some(Element::LineBreak)) {
            group.pop();
            stripped = true;
        }
        let trailing_space = match group.last() {
            Some(Element::Text(text)) => text.ends_with([' ', '\t']),
            _ => false,
        };
        let paragraph = first_group && (stripped || !trailing_space);
        first_group = false;
        render_wikidot_tabview_content_group(ctx, &group, paragraph);
        group.clear();
        render_element(ctx, element);
    }
    while matches!(group.last(), Some(Element::LineBreak)) {
        group.pop();
    }
    render_wikidot_tabview_content_group(ctx, &group, false);
}

fn generate_ids(random: &mut Random, len: usize) -> Vec<String> {
    iter::repeat_n((), len)
        .map(|_| random.generate_html_id())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{PageInfo, PageRef};
    use crate::layout::Layout;
    use crate::render::html::output::HtmlOutput;
    use crate::render::{Handle, Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        CollapsibleElement, Container, IncludeElement, RubyText, SyntaxTree, Tab,
        VariableMap,
    };

    fn tab_item(
        label: &'static str,
        elements: Vec<Element<'static>>,
    ) -> TabViewItem<'static> {
        TabViewItem::Tab(Tab {
            label: cow!(label),
            elements,
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        })
    }

    fn remote_item(label: &'static str) -> TabViewItem<'static> {
        TabViewItem::Remote(Tab {
            label: cow!(label),
            elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        })
    }

    fn row_tail_view() -> Element<'static> {
        Element::TabView(vec![TabViewItem::Content(vec![text!("||")])])
    }

    fn stray_close_view() -> Element<'static> {
        Element::TabView(vec![TabViewItem::Content(vec![text!("[[/tab]]")])])
    }

    fn cell_with(elements: Vec<Element<'static>>) -> crate::tree::TableCell<'static> {
        crate::tree::TableCell {
            header: false,
            column_span: std::num::NonZeroU32::new(1).unwrap(),
            align: None,
            attributes: AttributeMap::new(),
            elements,
        }
    }

    fn row_with(elements: Vec<Element<'static>>) -> crate::tree::TableRow<'static> {
        crate::tree::TableRow {
            attributes: AttributeMap::new(),
            cells: vec![cell_with(elements)],
        }
    }

    fn collapsible(
        elements: Vec<Element<'static>>,
        unfolded_tail_start: Option<usize>,
        open_elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Collapsible(Box::new(CollapsibleElement {
            elements,
            unfolded_tail_start,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: open_elements,
            attributes: AttributeMap::new(),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: false,
            show_bottom: false,
        }))
    }

    fn include_with(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Include(Box::new(IncludeElement {
            paragraph_safe: false,
            variables: VariableMap::new(),
            location: PageRef::page_only("component:example"),
            elements,
        }))
    }

    #[test]
    fn wikidot_tabview_uses_yui_dom_and_separates_labels() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![Element::TabView(vec![
                TabViewItem::Tab(Tab {
                    label: cow!("Apple"),
                    elements: vec![text!("one")],
                    wikidot_label_spans: Vec::new(),
                    wikidot_row_cut: None,
                }),
                TabViewItem::Tab(Tab {
                    label: cow!("Banana"),
                    elements: vec![text!("two")],
                    wikidot_label_spans: Vec::new(),
                    wikidot_row_cut: None,
                }),
            ])],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);
        let html = &output.body;
        assert!(html.contains("class=\"yui-navset\""), "{html}");
        assert!(!html.contains("yui-navset-top"), "{html}");
        assert!(!html.contains("tabview-min.js"), "{html}");
        assert!(!html.contains("title=\"active\""), "{html}");
        assert!(html.contains("<em>Apple</em></a></li><li>"), "{html}");
        assert!(
            html.contains("<div id=\"wiki-tab-0-0\">one</div>"),
            "{html}",
        );
        assert!(html.contains("id=\"wiki-tab-0-1\""), "{html}");
        assert!(
            html.contains("<div id=\"wiki-tab-0-1\" style=\"display:none\">two</div>"),
            "{html}",
        );
        assert_eq!(html.matches("display:none").count(), 1, "{html}");
        assert!(!html.contains("<wj-tabs"), "{html}");
        assert!(!html.contains("new YAHOO.widget.TabView"), "{html}");
        assert!(!html.contains("<script"), "{html}");

        let resource = output
            .resource_requirements
            .first()
            .expect("expected one tabview requirement");
        let requirement = resource
            .wikidot_tab_view_requirement()
            .expect("tabview renderer emits a tabview requirement");
        assert!(
            html.contains(&format!("id=\"{}\"", requirement.id())),
            "{html}",
        );
    }

    #[test]
    fn multiple_wikidot_tabviews_emit_distinct_typed_requirements() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![
                Element::TabView(vec![TabViewItem::Tab(Tab {
                    label: cow!("A"),
                    elements: vec![text!("one")],
                    wikidot_label_spans: Vec::new(),
                    wikidot_row_cut: None,
                })]),
                Element::TabView(vec![TabViewItem::Tab(Tab {
                    label: cow!("B"),
                    elements: vec![text!("two")],
                    wikidot_label_spans: Vec::new(),
                    wikidot_row_cut: None,
                })]),
            ],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert_eq!(output.resource_requirements.len(), 2);
        let ids = output
            .resource_requirements
            .iter()
            .map(|resource| {
                resource
                    .wikidot_tab_view_requirement()
                    .expect("only tabview requirements are emitted")
                    .id()
            })
            .collect::<Vec<_>>();
        assert_ne!(ids[0], ids[1]);
        for id in ids {
            assert!(output.body.contains(&format!("id=\"{id}\"")));
        }
        assert!(!output.body.contains("<script"));
        assert!(!output.body.contains("tabview-min.js"));
        assert!(!output.body.contains("YAHOO.widget.TabView"));
    }

    #[test]
    fn authored_tab_data_cannot_inject_resource_authority() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let attack = "wiki-tabview-x');alert(1)//";
        let tree = SyntaxTree {
            elements: vec![Element::TabView(vec![TabViewItem::Tab(Tab {
                label: cow!("</em><script>alert(1)</script>"),
                elements: vec![text!(attack)],
                wikidot_label_spans: Vec::new(),
                wikidot_row_cut: None,
            })])],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);
        let resource = output
            .resource_requirements
            .first()
            .expect("expected one resource requirement");
        let id = resource
            .wikidot_tab_view_requirement()
            .expect("tabview requirement")
            .id();
        assert_ne!(id, attack);
        assert!(id.starts_with("wiki-tabview-"));
        assert!(output.body.contains("&lt;/em&gt;&lt;script&gt;"));
        assert!(!output.body.contains("<script"));
        assert!(!output.body.contains("alert(1)// = new"));
    }

    #[test]
    fn empty_wikidot_tab_body_keeps_static_dom_and_requirement() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![Element::TabView(vec![TabViewItem::Tab(Tab {
                label: cow!("Empty"),
                elements: Vec::new(),
                wikidot_label_spans: Vec::new(),
                wikidot_row_cut: None,
            })])],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert!(
            output.body.contains("<div id=\"wiki-tab-0-0\"></div>"),
            "{}",
            output.body,
        );
        assert_eq!(output.resource_requirements.len(), 1);
    }

    #[test]
    fn preregistration_walks_include_partials_and_footnotes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let handle = Handle;
        let tree = SyntaxTree {
            elements: vec![
                include_with(vec![text!("included")]),
                Element::Partial(PartialElement::Tab(Box::new(Tab {
                    label: cow!("Partial"),
                    elements: vec![text!("content")],
                    wikidot_label_spans: Vec::new(),
                    wikidot_row_cut: None,
                }))),
                Element::Partial(PartialElement::ListItem(ListItem::SubList {
                    element: Box::new(text!("sub")),
                })),
                Element::Partial(PartialElement::RubyText(Box::new(RubyText {
                    attributes: AttributeMap::new(),
                    elements: vec![text!("ruby")],
                }))),
                Element::Footnote(1.into()),
                Element::Footnote(1.into()),
                Element::Footnote(3.into()),
            ],
            footnotes: vec![vec![text!("footnote")]],
            ..SyntaxTree::default()
        };
        let mut ctx = HtmlContext::new(
            &page_info,
            &handle,
            &settings,
            &tree.table_of_contents,
            &tree.footnotes,
            &tree.bibliographies,
            0,
        );
        preregister_wikidot_tabview_navs(&mut ctx, &tree);
    }

    #[test]
    fn nested_detection_and_collector_failure_paths_return_false() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let handle = Handle;
        let remote_view = Element::TabView(vec![remote_item("Remote")]);
        let footnotes = vec![vec![
            Element::Footnote(1.into()),
            Element::Footnote(5.into()),
            remote_view.clone(),
        ]];
        let elements: [Element<'static>; 0] = [];
        let bibliographies = crate::tree::BibliographyList::new();
        let ctx = HtmlContext::new(
            &page_info,
            &handle,
            &settings,
            &elements,
            &footnotes,
            &bibliographies,
            0,
        );

        let mut collector = TabNavCollector::new(0);
        assert!(!collector.collect_elements(&ctx, &[Element::Footnote(1.into())]));
        let mut collector = TabNavCollector::new(0);
        assert!(!collector.collect_tabview_items(
            &ctx,
            &[tab_item("outer", vec![remote_view.clone()])],
        ));
        let mut collector = TabNavCollector::new(0);
        assert!(!collector.collect_elements(
            &ctx,
            &[Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![remote_view.clone()],
                AttributeMap::new(),
            )))],
        ));
        let mut collector = TabNavCollector::new(0);
        assert!(!collector.collect_elements(
            &ctx,
            &[collapsible(
                vec![text!("ok")],
                None,
                vec![remote_view.clone()],
            )],
        ));
        let mut collector = TabNavCollector::new(0);
        assert!(
            collector.collect_elements(
                &ctx,
                &[collapsible(vec![text!("ok")], None, Vec::new())],
            )
        );
        let mut collector = TabNavCollector::new(0);
        assert!(!collector.collect_elements(
            &ctx,
            &[collapsible(
                vec![text!("ok"), remote_view.clone()],
                Some(1),
                Vec::new(),
            )],
        ));

        let ok_footnotes = vec![vec![text!("plain footnote")]];
        let ok_ctx = HtmlContext::new(
            &page_info,
            &handle,
            &settings,
            &elements,
            &ok_footnotes,
            &bibliographies,
            0,
        );
        let mut collector = TabNavCollector::new(0);
        assert!(collector.collect_elements(&ok_ctx, &[Element::Footnote(1.into())]));

        let nested_tabs = vec![tab_item(
            "Outer",
            vec![Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![Element::TabView(vec![tab_item(
                    "Inner",
                    vec![text!("panel")],
                )])],
                AttributeMap::new(),
            )))],
        )];
        assert!(tabview_subtree_has_nested_tabview(&nested_tabs));
    }

    #[test]
    fn row_tail_and_stray_close_helpers_cover_nested_element_variants() {
        assert!(element_contains_row_tail_view(&row_tail_view()));
        let row_variants = vec![
            Element::Include(Box::new(IncludeElement {
                paragraph_safe: false,
                variables: VariableMap::new(),
                location: PageRef::page_only("component:example"),
                elements: vec![row_tail_view()],
            })),
            Element::List {
                ltype: crate::tree::ListType::Bullet,
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
                items: Box::new(vec![ListItem::SubList {
                    element: Box::new(row_tail_view()),
                }]),
            },
            Element::Partial(PartialElement::Tab(Box::new(Tab {
                label: cow!("Partial"),
                elements: vec![row_tail_view()],
                wikidot_label_spans: Vec::new(),
                wikidot_row_cut: None,
            }))),
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![row_tail_view()]),
            })),
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(row_tail_view()),
            })),
            Element::Partial(PartialElement::TableRow(Box::new(row_with(vec![
                row_tail_view(),
            ])))),
            Element::Partial(PartialElement::TableCell(Box::new(cell_with(vec![
                row_tail_view(),
            ])))),
            Element::Partial(PartialElement::WikidotFoster(Box::new(vec![
                row_tail_view(),
            ]))),
            Element::Partial(PartialElement::WikidotCollapsibleTail(Box::new(vec![
                row_tail_view(),
            ]))),
            Element::Partial(PartialElement::RubyText(Box::new(RubyText {
                attributes: AttributeMap::new(),
                elements: vec![row_tail_view()],
            }))),
        ];
        for element in &row_variants {
            assert!(element_contains_row_tail_view(element));
        }

        assert!(elements_contain_stray_tab_close(&[include_with(vec![
            stray_close_view()
        ]),]));
        assert!(elements_contain_stray_tab_close(&[collapsible(
            vec![text!("body"), stray_close_view()],
            Some(1),
            Vec::new(),
        )]));
        let stray_variants = vec![
            Element::List {
                ltype: crate::tree::ListType::Bullet,
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
                items: Box::new(vec![ListItem::SubList {
                    element: Box::new(stray_close_view()),
                }]),
            },
            Element::Partial(PartialElement::Tab(Box::new(Tab {
                label: cow!("Partial"),
                elements: vec![stray_close_view()],
                wikidot_label_spans: Vec::new(),
                wikidot_row_cut: None,
            }))),
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![stray_close_view()]),
            })),
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(stray_close_view()),
            })),
            Element::Partial(PartialElement::TableRow(Box::new(row_with(vec![
                stray_close_view(),
            ])))),
            Element::Partial(PartialElement::TableCell(Box::new(cell_with(vec![
                stray_close_view(),
            ])))),
            Element::Partial(PartialElement::WikidotFoster(Box::new(vec![
                stray_close_view(),
            ]))),
            Element::Partial(PartialElement::WikidotCollapsibleTail(Box::new(vec![
                stray_close_view(),
            ]))),
            Element::Partial(PartialElement::RubyText(Box::new(RubyText {
                attributes: AttributeMap::new(),
                elements: vec![stray_close_view()],
            }))),
        ];
        for element in &stray_variants {
            assert!(elements_contain_stray_tab_close(std::slice::from_ref(
                element
            )));
        }
    }

    #[test]
    fn row_tail_helpers_cover_wrapper_empty_and_literal_run_paths() {
        assert!(!wikidot_tabview_row_suffix_run(&[]));
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert(crate::tree::WIKIDOT_TABVIEW_TAIL_MARKER, cow!("1")));
        let wrapper_items =
            vec![TabViewItem::Content(vec![Element::Container(Box::new(
                Container::new(ContainerType::Div, vec![text!("tail")], attributes),
            ))])];
        assert!(nested_tabview_lift(&wrapper_items).is_none());

        let cut_tab = TabViewItem::Tab(Tab {
            label: cow!("cut"),
            elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: Some(WikidotRowCut::Collapsible),
        });
        let tail =
            || TabViewItem::Content(vec![text!("||"), text!("[[/tab]]"), text!("after")]);
        let lift_items = vec![
            cut_tab.clone(),
            TabViewItem::Content(vec![text!("[[/tab]]")]),
            tail(),
            tab_item("panel", vec![text!("panel")]),
            TabViewItem::Content(vec![text!("after panels")]),
        ];
        assert!(matches!(
            nested_tabview_lift(&lift_items),
            Some(NestedTabviewLift::PanelsToNavset {
                tail_after_navset: Some(_),
                literals: Some(_),
                ..
            })
        ));
        let lift_without_trailing_tail = vec![
            cut_tab,
            TabViewItem::Content(vec![text!("[[/tab]]")]),
            tail(),
            tab_item("panel", vec![text!("panel")]),
        ];
        assert!(matches!(
            nested_tabview_lift(&lift_without_trailing_tail),
            Some(NestedTabviewLift::PanelsToNavset {
                tail_after_navset: None,
                literals: Some(_),
                ..
            })
        ));

        let elements = [text!("a")];
        let break_point = WikidotTabviewBreak {
            item_index: 0,
            run_split: None,
        };
        assert_eq!(
            truncate_row_tail_at_break(&elements, 0, Some(&break_point)).len(),
            1,
        );
        let (items, tail) = split_bibliography_split_tail(&[]);
        assert!(items.is_empty());
        assert!(tail.is_empty());

        let empty = Element::Text(cow!(""));
        let literal = Element::Text(cow!("[[/tab]]"));
        let refs = vec![&empty, &literal];
        assert_eq!(
            match_wikidot_literal_text_run(&refs, 0, "[[/tab]]"),
            Some(2),
        );
        let closer = Element::Text(cow!("[[/tabview]]"));
        let other = Element::Text(cow!("x"));
        let refs = vec![&closer, &other];
        assert_eq!(
            compact_wikidot_literal_adjacent_tabview_recovery(&refs, true).len(),
            2,
        );
    }

    #[test]
    fn rendering_helpers_cover_break_spill_content_only_and_break_detection() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let handle = Handle;
        let elements: [Element<'static>; 0] = [];
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let bibliographies = crate::tree::BibliographyList::new();
        let mut ctx = HtmlContext::new(
            &page_info,
            &handle,
            &settings,
            &elements,
            &footnotes,
            &bibliographies,
            0,
        );
        let content_items =
            vec![TabViewItem::Content(vec![text!("alpha"), text!("beta")])];
        let tab_items = vec![tab_item("Tab", vec![text!("panel")])];
        let tails = WikidotTabviewRowTails {
            yui_tail: None,
            navset_tail: None,
            close_tail: None,
            navset_break_spill: false,
        };
        let break_point = WikidotTabviewBreak {
            item_index: 0,
            run_split: Some((0, 1)),
        };
        let mut render_ctx = WikidotTabviewRenderCtx {
            depth: 0,
            multi_tab_recovery: false,
            tab_index: 0,
        };
        let mut spill = WikidotTabviewSpill::new(content_items.len());
        render_wikidot_tabview_after_content(
            &mut ctx,
            &content_items,
            None,
            &[],
            None,
            false,
            None,
            Some(&break_point),
            &tails,
            &mut render_ctx,
            &mut spill,
        );
        let mut spill = WikidotTabviewSpill::new(tab_items.len());
        render_wikidot_tabview_after_content(
            &mut ctx,
            &tab_items,
            None,
            &[],
            None,
            false,
            None,
            Some(&break_point),
            &tails,
            &mut render_ctx,
            &mut spill,
        );

        let after_tail = [text!("after")];
        ctx.queue_wikidot_tabview_lift();
        spill.lift_consumed = true;
        spill.after_navset_lift_tail = Some(&after_tail);
        spill.spill_break = Some(NavsetSpillBreak {
            item_index: 0,
            post_start: Some(0),
        });
        render_wikidot_tabview_after_navset(
            &mut ctx,
            &content_items,
            &mut render_ctx,
            &mut spill,
        );
        let mut deeper_ctx = WikidotTabviewRenderCtx {
            depth: 1,
            multi_tab_recovery: false,
            tab_index: 0,
        };
        let mut spill = WikidotTabviewSpill::new(content_items.len());
        spill.lift_consumed = true;
        spill.spill_break = Some(NavsetSpillBreak {
            item_index: 0,
            post_start: None,
        });
        render_wikidot_tabview_after_navset(
            &mut ctx,
            &content_items,
            &mut deeper_ctx,
            &mut spill,
        );

        ctx.arm_wikidot_tabview_lift();
        let break_items = vec![tab_item("Stray", vec![stray_close_view()])];
        let found =
            find_wikidot_tabview_break(&mut ctx, &break_items).expect("tab break point");
        assert_eq!(found.item_index, 0);
        assert!(found.run_split.is_none());

        let content_only_items = vec![
            tab_item("Ignored", vec![text!("panel")]),
            TabViewItem::Content(vec![
                Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    vec![text!("block")],
                    AttributeMap::new(),
                ))),
                text!("text"),
                Element::LineBreak,
            ]),
        ];
        render_wikidot_tabview_content_only(&mut ctx, &content_only_items);
        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains("block"), "{}", output.body);
    }

    #[test]
    fn simulate_tabview_navs_breaks_at_already_consumed_tab_open() {
        let events = vec![
            NavMarker::ViewOpen(0),
            NavMarker::ViewOpen(1),
            NavMarker::TabOpen(0),
            NavMarker::TabClose,
            NavMarker::ViewClose,
            NavMarker::ViewClose,
        ];
        assert!(simulate_tabview_navs(&events, 2).is_none());
    }

    include!("../../../../verification/render/walk/tab_nav.rs");
}
