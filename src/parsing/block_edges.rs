/*
 * parsing/block_edges.rs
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
use crate::tree::{ContainerType, Element, ListItem};
use std::borrow::Cow;

const SPACES: [char; 2] = [' ', '\t'];

/// Applies libtidy's whitespace trimming where inline text meets the edge of
/// a heading or list item, or a block inside one.
pub(super) fn trim_wikidot_block_edges(elements: &mut Vec<Element<'_>>) {
    elements.retain(|element| !is_line_break_span(element));
    for element in elements {
        match element {
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(_)) =>
            {
                trim_leading_space(container.elements_mut());
            }
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    if let ListItem::Elements { elements, .. } = item {
                        trim_leading_space(elements);
                        trim_space_around_error_blocks(elements);
                    }
                }
            }
            _ => {}
        }
        visit_children_mut(element, &mut trim_wikidot_block_edges);
    }
}

fn is_line_break_span(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Span
                && container.attributes().get().is_empty()
                && matches!(container.elements(), [Element::Text(text)] if text == "\n")
    )
}

fn trim_leading_space(elements: &mut Vec<Element<'_>>) {
    let blank = elements
        .iter()
        .take_while(|element| {
            matches!(element, Element::Text(text) if text.trim_matches(SPACES).is_empty())
        })
        .count();
    if blank == elements.len() {
        return;
    }
    elements.drain(..blank);
    if let Some(Element::Text(text)) = elements.first_mut()
        && text.starts_with(SPACES)
    {
        *text = Cow::Owned(text.trim_start_matches(SPACES).to_owned());
    }
}

fn trim_space_around_error_blocks(elements: &mut Vec<Element<'_>>) {
    let blocks: Vec<bool> = elements.iter().map(is_error_block).collect();
    if !blocks.contains(&true) {
        return;
    }
    for (index, element) in elements.iter_mut().enumerate() {
        let Element::Text(text) = element else {
            continue;
        };
        if index > 0 && blocks[index - 1] && text.starts_with(SPACES) {
            *text = Cow::Owned(text.trim_start_matches(SPACES).to_owned());
        }
        if blocks.get(index + 1) == Some(&true) && text.ends_with(SPACES) {
            *text = Cow::Owned(text.trim_end_matches(SPACES).to_owned());
        }
    }
    elements.retain(|element| !matches!(element, Element::Text(text) if text.is_empty()));
}

pub(crate) fn is_error_block(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Div
                && container
                    .attributes()
                    .get()
                    .get("class")
                    .is_some_and(|class| class == "error-block")
    )
}
