/*
 * tree/equation_order.rs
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

use super::{BibliographyList, Element, ListItem, PartialElement};
use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroUsize;

#[derive(Debug)]
pub(crate) struct WikidotEquationOrder {
    pub(crate) named: HashMap<String, NonZeroUsize>,
    pub(crate) assigned: Vec<(usize, NonZeroUsize)>,
    pub(crate) next: NonZeroUsize,
}

pub(crate) fn wikidot_equation_order<'t>(
    elements: &[Element<'t>],
    footnotes: &[Vec<Element<'t>>],
    footnote_groups: &[Option<Cow<'t, str>>],
    bibliographies: &BibliographyList<'t>,
    needs_footnote_block: bool,
    needs_group_footnote_blocks: &[Cow<'t, str>],
) -> WikidotEquationOrder {
    let mut order = WikidotEquationOrder {
        named: HashMap::new(),
        assigned: Vec::new(),
        next: NonZeroUsize::new(1).unwrap(),
    };
    let mut footnote_walked = vec![false; footnotes.len()];
    order.walk_slices(
        &[elements],
        footnotes,
        footnote_groups,
        bibliographies,
        &mut footnote_walked,
    );
    if needs_footnote_block {
        order.walk_remaining_group(
            footnotes,
            footnote_groups,
            bibliographies,
            &mut footnote_walked,
            None,
        );
    }
    for group in needs_group_footnote_blocks {
        order.walk_remaining_group(
            footnotes,
            footnote_groups,
            bibliographies,
            &mut footnote_walked,
            Some(group.as_ref()),
        );
    }
    order
}

impl WikidotEquationOrder {
    fn walk_remaining_group<'t>(
        &mut self,
        footnotes: &[Vec<Element<'t>>],
        footnote_groups: &[Option<Cow<'t, str>>],
        bibliographies: &BibliographyList<'t>,
        footnote_walked: &mut [bool],
        group: Option<&str>,
    ) {
        let bodies: Vec<&[Element]> = footnotes
            .iter()
            .enumerate()
            .filter(|(slot, _)| {
                !footnote_walked[*slot]
                    && footnote_groups
                        .get(*slot)
                        .and_then(|group| group.as_deref())
                        == group
            })
            .map(|(_, body)| body.as_slice())
            .collect();
        self.walk_slices(
            &bodies,
            footnotes,
            footnote_groups,
            bibliographies,
            footnote_walked,
        );
    }

    fn walk_slices<'t>(
        &mut self,
        initial: &[&[Element<'t>]],
        footnotes: &[Vec<Element<'t>>],
        footnote_groups: &[Option<Cow<'t, str>>],
        bibliographies: &BibliographyList<'t>,
        footnote_walked: &mut [bool],
    ) {
        let mut stack: Vec<(&[Element], usize)> =
            initial.iter().rev().map(|slice| (*slice, 0)).collect();
        while let Some((elements, position)) = stack.pop() {
            let Some(element) = elements.get(position) else {
                continue;
            };
            stack.push((elements, position + 1));
            match element {
                Element::Container(container) => stack.push((container.elements(), 0)),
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
                Element::TabView(tabs) => {
                    for tab in tabs.iter().rev() {
                        stack.push((tab.elements(), 0));
                    }
                }
                Element::Anchor { elements, .. } => stack.push((elements.as_slice(), 0)),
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
                Element::Collapsible {
                    elements,
                    unfolded_tail_start,
                    wikidot_block_open_elements,
                    ..
                } => {
                    let (elements, unfolded_tail) = unfolded_tail_start
                        .map(|start| elements.split_at(start.min(elements.len())))
                        .unwrap_or((elements, &[]));
                    stack.push((unfolded_tail, 0));
                    stack.push((elements, 0));
                    stack.push((wikidot_block_open_elements.as_slice(), 0));
                }
                Element::WikidotBlockFrame { children, .. } => {
                    stack.push((children.as_slice(), 0))
                }
                Element::Color { elements, .. } => stack.push((elements.as_slice(), 0)),
                Element::Include { elements, .. } => stack.push((elements.as_slice(), 0)),
                Element::Footnote(reference) => {
                    let number = reference.index;
                    if let Some(walked) = number
                        .checked_sub(1)
                        .and_then(|slot| footnote_walked.get_mut(slot))
                        && !*walked
                    {
                        *walked = true;
                        stack.push((footnotes[number - 1].as_slice(), 0));
                    }
                }
                Element::FootnoteBlock { group, .. } => {
                    for (slot, (body, walked)) in footnotes
                        .iter()
                        .zip(footnote_walked.iter_mut())
                        .enumerate()
                        .rev()
                    {
                        if *walked {
                            continue;
                        }
                        let body_group =
                            footnote_groups.get(slot).and_then(|group| group.as_deref());
                        if body_group != group.as_deref() {
                            continue;
                        }
                        *walked = true;
                        stack.push((body.as_slice(), 0));
                    }
                }
                Element::BibliographyBlock {
                    index: block_index, ..
                } => {
                    if let Some(bibliography) = bibliographies.slice().get(*block_index) {
                        for (_, elements) in bibliography.slice().iter().rev() {
                            stack.push((elements.as_slice(), 0));
                        }
                    }
                }
                Element::Math { name, .. } => {
                    self.named
                        .insert(name.as_deref().unwrap_or("").to_owned(), self.next);
                    self.assigned
                        .push((std::ptr::from_ref(element) as usize, self.next));
                    self.next = NonZeroUsize::new(self.next.get() + 1).unwrap();
                }
                Element::Partial(partial) => match partial {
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
                    PartialElement::TableCell(cell) => {
                        stack.push((cell.elements.as_slice(), 0))
                    }
                    PartialElement::WikidotFoster(elements) => {
                        stack.push((elements.as_slice(), 0))
                    }
                    PartialElement::Tab(tab) => stack.push((tab.elements.as_slice(), 0)),
                    PartialElement::RubyText(ruby_text) => {
                        stack.push((ruby_text.elements.as_slice(), 0));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
}
