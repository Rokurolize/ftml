/*
 * parsing/implied_list.rs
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

use crate::parsing::inline_scope::visit_children_mut;
use crate::tree::{
    AttributeMap, ContainerType, Element, ListItem, PartialElement, WIKIDOT_CROSSED_LIST,
    WIKIDOT_IMPLIED_LIST_MARKER,
};
use std::borrow::Cow;

/// Moves the inline text that follows an item-headed explicit list into the
/// list libtidy left open there, and closes that list at the next block.
pub(super) fn settle_wikidot_implied_lists(elements: &mut Vec<Element<'_>>) {
    settle(elements, Scope::Page);
}

/// Where libtidy meets the orphan items. The page body and table cells exclude
/// blocks from the list it supplies; any other block parent keeps feeding it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Page,
    Cell,
    Block,
}

impl Scope {
    fn of_children(element: &Element<'_>) -> Self {
        match element {
            Element::Table(_) | Element::List { .. } | Element::DefinitionList(_) => {
                Scope::Cell
            }
            _ => Scope::Block,
        }
    }
}

fn settle(elements: &mut Vec<Element<'_>>, scope: Scope) {
    let mut index = 0;
    while index < elements.len() {
        if is_open_implied_list(&elements[index]) {
            settle_list(elements, index, scope);
        }
        let inner = Scope::of_children(&elements[index]);
        visit_children_mut(&mut elements[index], &mut |children| {
            settle(children, inner)
        });
        index += 1;
    }
}

fn is_open_implied_list(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::List {
            wikidot_explicit_block: true,
            wikidot_unclosed: true,
            wikidot_marker_head_spawn,
            items,
            attributes,
            ..
        } if *wikidot_marker_head_spawn
            || !(attributes
                .get()
                .get(WIKIDOT_IMPLIED_LIST_MARKER)
                .is_some_and(|marker| marker == WIKIDOT_CROSSED_LIST)
                || ends_in_definition_list(items)
                || last_item_contains_table(items))
    )
}

fn ends_in_definition_list(items: &[ListItem<'_>]) -> bool {
    matches!(
        items.last(),
        Some(ListItem::Elements { elements, .. })
            if matches!(elements.last(), Some(Element::DefinitionList(_)))
    )
}

/// A list whose last item already holds a table had its closers spliced into
/// that table; the reference leaves such a list open, so it is not an implied
/// tail to gather.
fn last_item_contains_table(items: &[ListItem<'_>]) -> bool {
    matches!(
        items.last(),
        Some(ListItem::Elements { elements, .. })
            if elements.iter().any(|element| matches!(element, Element::Table(_)))
    )
}

fn settle_list(elements: &mut Vec<Element<'_>>, index: usize, scope: Scope) {
    let page_end = scope == Scope::Page;
    let marker = match &mut elements[index] {
        Element::List { attributes, .. } => {
            attributes.remove(WIKIDOT_IMPLIED_LIST_MARKER)
        }
        _ => None,
    };
    let mut tail = take_blank_separated_text(elements, index + 1, marker.as_deref());
    if tail.is_empty() || scope == Scope::Block {
        let end = elements[index + 1..]
            .iter()
            .position(|element| scope != Scope::Block && !joins_open_item(element))
            .map_or(elements.len(), |offset| index + 1 + offset);
        tail.extend(elements.drain(index + 1..end));
    }
    tail.pop_if(|element| matches!(element, Element::Text(text) if text == "\n"));
    let block_follows = index + 1 < elements.len();
    if !block_follows && !page_end {
        tail.pop_if(|element| matches!(element, Element::LineBreak));
    }
    let Element::List {
        items,
        attributes,
        wikidot_unclosed,
        ..
    } = &mut elements[index]
    else {
        unreachable!("caller checked for a list");
    };
    *wikidot_unclosed = page_end && !block_follows;
    if tail.is_empty() {
        if let Some(marker) = marker.filter(|_| *wikidot_unclosed) {
            attributes.insert(WIKIDOT_IMPLIED_LIST_MARKER, marker);
        }
        return;
    }
    if marker.is_none()
        && let Some(ListItem::Elements { elements, .. }) = items.last_mut()
    {
        elements.append(&mut tail);
        return;
    }
    let mut attributes = AttributeMap::new();
    attributes.insert("style", Cow::Borrowed("list-style: none"));
    items.push(ListItem::Elements {
        elements: tail,
        attributes,
    });
}

/// Text_Wiki pads an explicit list with blank lines, so the first text after
/// one shares its paragraph chunk and gets no `<p>`.
fn take_blank_separated_text<'t>(
    elements: &mut Vec<Element<'t>>,
    index: usize,
    marker: Option<&str>,
) -> Vec<Element<'t>> {
    let Some(marker) = marker else {
        return Vec::new();
    };
    let is_paragraph = matches!(
        elements.get(index),
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Paragraph
                && container.attributes().get().is_empty()
    );
    if !is_paragraph {
        return Vec::new();
    }
    let Element::Container(mut paragraph) = elements.remove(index) else {
        unreachable!("checked for a paragraph above");
    };
    let mut tail = std::mem::take(paragraph.elements_mut());
    if marker.is_empty() {
        tail.insert(0, Element::LineBreak);
    }
    tail
}

fn joins_open_item(element: &Element<'_>) -> bool {
    match element {
        Element::LineBreak | Element::LineBreaks(_) => true,
        Element::Partial(partial) => {
            !matches!(partial, PartialElement::WikidotBlockOpen(_))
        }
        element => element.paragraph_safe(),
    }
}
