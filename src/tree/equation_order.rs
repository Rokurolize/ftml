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

use super::{BibliographyList, ColorElement, Element, ListItem, PartialElement};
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
    bibliographies: &BibliographyList<'t>,
    needs_footnote_block: bool,
) -> WikidotEquationOrder {
    let mut order = WikidotEquationOrder {
        named: HashMap::new(),
        assigned: Vec::new(),
        next: NonZeroUsize::new(1).unwrap(),
    };
    let mut footnote_walked = vec![false; footnotes.len()];
    let mut bibliography_walked = vec![false; bibliographies.slice().len()];
    order.walk_slices(
        &[elements],
        footnotes,
        bibliographies,
        &mut footnote_walked,
        &mut bibliography_walked,
    );
    if needs_footnote_block {
        let bodies: Vec<&[Element]> = footnotes
            .iter()
            .zip(&footnote_walked)
            .filter(|(_, walked)| !**walked)
            .map(|(body, _)| body.as_slice())
            .collect();
        order.walk_slices(
            &bodies,
            footnotes,
            bibliographies,
            &mut footnote_walked,
            &mut bibliography_walked,
        );
    }
    order
}

impl WikidotEquationOrder {
    fn walk_slices<'t>(
        &mut self,
        initial: &[&[Element<'t>]],
        footnotes: &[Vec<Element<'t>>],
        bibliographies: &BibliographyList<'t>,
        footnote_walked: &mut [bool],
        bibliography_walked: &mut [bool],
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
                Element::Collapsible(collapsible) => {
                    let (elements, unfolded_tail) = collapsible
                        .unfolded_tail_start
                        .map(|start| {
                            collapsible
                                .elements
                                .split_at(start.min(collapsible.elements.len()))
                        })
                        .unwrap_or((&collapsible.elements, &[]));
                    stack.push((unfolded_tail, 0));
                    stack.push((elements, 0));
                    stack.push((collapsible.wikidot_block_open_elements.as_slice(), 0));
                }
                Element::WikidotBlockFrame(frame) => {
                    stack.push((frame.children.as_slice(), 0))
                }
                Element::Color(color) => {
                    let ColorElement { elements, .. } = color.as_ref();
                    stack.push((elements.as_slice(), 0))
                }
                Element::Include(include) => stack.push((include.elements.as_slice(), 0)),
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
                Element::FootnoteBlock { .. } => {
                    for (body, walked) in
                        footnotes.iter().zip(footnote_walked.iter_mut()).rev()
                    {
                        if !*walked {
                            *walked = true;
                            stack.push((body.as_slice(), 0));
                        }
                    }
                }
                Element::BibliographyBlock {
                    index: block_index, ..
                } => {
                    if let Some(walked) = bibliography_walked.get_mut(*block_index)
                        && !*walked
                    {
                        *walked = true;
                        if let Some(bibliography) =
                            bibliographies.slice().get(*block_index)
                        {
                            for (_, elements) in bibliography.slice().iter().rev() {
                                stack.push((elements.as_slice(), 0));
                            }
                        }
                    }
                }
                Element::Math(math) => {
                    self.named
                        .insert(math.name.as_deref().unwrap_or("").to_owned(), self.next);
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

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::tree::{BibliographyList, MathElement};
    use std::borrow::Cow;

    #[test]
    fn equation_order_walks_partial_list_sub_lists() {
        let math = Element::Math(Box::new(MathElement {
            name: None,
            latex_source: Cow::Borrowed("x"),
            environment: None,
            wikidot_closer_line_br_prefix: false,
            wikidot_block_open_elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_capture_eq: false,
        }));
        let elements = vec![Element::Partial(PartialElement::ListItem(
            ListItem::SubList {
                element: Box::new(math),
            },
        ))];
        let order =
            wikidot_equation_order(&elements, &[], &BibliographyList::new(), false);
        assert_eq!(order.assigned.len(), 1);
        assert_eq!(order.next.get(), 2);
    }
}
