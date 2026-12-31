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
    WIKIDOT_IMPLIED_LIST_MARKER, WIKIDOT_NEVER_CLOSE_LIST_MARKER,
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
        elements: Box::new(tail),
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

/// An explicit list left unclosed inside a `[[div]]` stays open there in
/// the reference rendering (the never-close opener spellings, any opener
/// other than the exact lowercase `[[ul]]` / `[[ol]]`, are its main
/// source): everything that follows it in the div body lands in its last
/// item, and the list closes where the div closes. The list parse cannot
/// see the whole div body, so this pass moves the trailing siblings into
/// the item once the tree exists and closes the list.
pub(super) fn settle_wikidot_div_never_close_lists(elements: &mut Vec<Element<'_>>) {
    settle_div_lists(elements, false);
}

fn settle_div_lists(elements: &mut Vec<Element<'_>>, in_div: bool) {
    let mut index = 0;
    while index < elements.len() {
        if in_div {
            absorb_div_followers_into_list(elements, index);
        } else if let Element::List { items, .. } = &mut elements[index] {
            consume_never_close_item_marker(items);
        }
        let child_in_div = matches!(
            &elements[index],
            Element::Container(container) if container.ctype() == ContainerType::Div
        );
        visit_children_mut(&mut elements[index], &mut |children| {
            settle_div_lists(children, child_in_div)
        });
        index += 1;
    }
}

fn consume_never_close_item_marker(items: &mut [ListItem<'_>]) -> bool {
    let mut found = false;
    for item in items.iter_mut() {
        if let ListItem::Elements { attributes, .. } = item
            && attributes.remove(WIKIDOT_NEVER_CLOSE_LIST_MARKER).is_some()
        {
            found = true;
        }
    }
    found
}

fn absorb_div_followers_into_list<'t>(elements: &mut Vec<Element<'t>>, index: usize) {
    {
        let Element::List {
            attributes,
            wikidot_explicit_block,
            wikidot_marker_head_spawn,
            wikidot_unclosed,
            items,
            ..
        } = &mut elements[index]
        else {
            return;
        };
        if !*wikidot_explicit_block || *wikidot_marker_head_spawn {
            return;
        }
        if attributes.get().contains_key(WIKIDOT_IMPLIED_LIST_MARKER) {
            return;
        }
        let marked = consume_never_close_item_marker(items);
        if !*wikidot_unclosed && !marked {
            return;
        }
    }
    if index + 1 >= elements.len() {
        return;
    }
    let mut followers: Vec<Element<'t>> = elements.drain(index + 1..).collect();
    if followers.iter().all(|element| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(element, Element::Text(text) if text.chars().all(char::is_whitespace))
    }) {
        elements.splice(index + 1..index + 1, followers);
        return;
    }
    let Element::List {
        items,
        wikidot_unclosed,
        ..
    } = &mut elements[index]
    else {
        unreachable!("caller checked for a list");
    };
    let Some(ListItem::Elements {
        elements: item_elements,
        ..
    }) = items
        .iter_mut()
        .rfind(|item| matches!(item, ListItem::Elements { .. }))
    else {
        elements.splice(index + 1..index + 1, followers);
        return;
    };
    while matches!(item_elements.last(), Some(Element::LineBreak))
        && matches!(
            followers.first(),
            Some(
                Element::LineBreak
                    | Element::Container(_)
                    | Element::List { .. }
                    | Element::Table(_)
                    | Element::HorizontalRule
                    | Element::DefinitionList(_)
            )
        )
    {
        item_elements.pop();
    }
    item_elements.append(&mut followers);
    *wikidot_unclosed = false;
}
