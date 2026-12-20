/*
 * parsing/explicit_list_repair.rs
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

use crate::tree::{
    AttributeMap, Container, ContainerType, Element, ListItem, ListType,
    WIKIDOT_LIST_OPEN_ITEM_NO_NEWLINE, WikidotInternalFlags,
};
use std::borrow::Cow;

fn absorbed_definition_value<'a, 't>(
    elements: &'a mut [Element<'t>],
) -> Option<&'a mut Vec<Element<'t>>> {
    if let Some(Element::DefinitionList(definitions)) = elements.last_mut() {
        let value = &mut definitions.last_mut()?.value_elements;
        return matches!(
            value.last(),
            Some(Element::List {
                wikidot_explicit_block: true,
                wikidot_unclosed: false,
                ..
            })
        )
        .then_some(value);
    }
    None
}

pub(super) fn repair_quoted_definition_lists(elements: &mut Vec<Element<'_>>) {
    for element in elements {
        super::inline_scope::visit_children_mut(
            element,
            &mut repair_quoted_definition_lists,
        );
        if let Element::Container(quote) = element
            && quote.ctype() == ContainerType::Blockquote
        {
            repair_quoted_definition_tail(quote.elements_mut());
        }
    }
}

fn repair_quoted_definition_tail<'t>(elements: &mut Vec<Element<'t>>) {
    if let [
        Element::List {
            items,
            wikidot_unclosed,
            ..
        },
        tail @ ..,
    ] = elements.as_mut_slice()
        && let Some(ListItem::Elements { elements: item, .. }) = items.last_mut()
        && let Some(value) = absorbed_definition_value(item)
        && *wikidot_unclosed
        && let Some(suffix) = quoted_definition_list_suffix(tail)
    {
        value.insert(value.len() - 1, Element::Text(Cow::Borrowed("\n")));
        match suffix {
            Element::Text(_) => value.push(suffix),
            _ => {
                value.push(Element::Text(Cow::Borrowed("\n")));
                item.push(suffix);
            }
        }
        *wikidot_unclosed = false;
        elements.truncate(1);
        elements.insert(0, Element::Text(Cow::Borrowed("\n")));
        elements.push(Element::Text(Cow::Borrowed("\n")));
    }
}

fn quoted_definition_list_suffix<'t>(tail: &[Element<'t>]) -> Option<Element<'t>> {
    if let [Element::Container(container)] = tail
        && container.ctype() == ContainerType::Paragraph
        && let [Element::Text(text)] = container.elements()
        && !text.trim().is_empty()
    {
        return Some(Element::Text(text.clone()));
    }
    let (inline, gap) = tail.split_last()?;
    (matches!(gap, [Element::LineBreak]) && inline.paragraph_safe()).then(|| {
        let mut paragraph = Container::new(
            ContainerType::Paragraph,
            vec![inline.clone()],
            AttributeMap::default(),
        );
        paragraph.set_internal_flag(WikidotInternalFlags::QUOTED_DEFLIST_TAIL_PARAGRAPH);
        Element::Container(paragraph)
    })
}

pub(super) fn split_crossed_quote_list<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
) {
    if let [
        Element::List {
            ltype: ListType::Bullet,
            items,
            wikidot_unclosed: outer_unclosed @ true,
            ..
        },
        Element::Text(tail),
    ] = elements.as_mut_slice()
        && source
            .lines()
            .next()
            .is_some_and(|line| line.trim_end() == "> [[ol]]")
        && let [ListItem::Elements { elements: item, .. }] = items.as_mut_slice()
        && let [
            Element::Text(_),
            Element::List {
                ltype: nested_ltype,
                items: nested_items,
                wikidot_unclosed: nested_unclosed,
                ..
            },
        ] = item.as_mut_slice()
        && let [
            ListItem::Elements {
                elements: nested_item,
                ..
            },
        ] = nested_items.as_mut_slice()
        && source.strip_suffix(tail.as_ref()).is_some_and(|prefix| {
            prefix.ends_with(match nested_ltype {
                ListType::Bullet => "[[/ul]][[/ol]]",
                ListType::Numbered => "[[/ol]][[/ol]]",
                _ => return false,
            })
        })
        && (*nested_unclosed || matches!(nested_ltype, ListType::Numbered))
        && let Some(value) = absorbed_definition_value(nested_item)
    {
        value.insert(value.len() - 1, Element::Text(Cow::Borrowed("\n")));
        value.push(Element::Text(Cow::Borrowed("\n")));
        let mut attributes = AttributeMap::default();
        attributes.insert("style", Cow::Borrowed("list-style: none"));
        attributes.insert_raw(
            Cow::Borrowed(WIKIDOT_LIST_OPEN_ITEM_NO_NEWLINE),
            Cow::Borrowed(""),
        );
        let tail_item = ListItem::Elements {
            attributes,
            elements: vec![Element::Text(tail.clone())],
        };
        let numbered_tail = matches!(nested_ltype, ListType::Numbered);
        if !numbered_tail {
            nested_items.push(tail_item.clone());
        }
        let nested = item.pop().expect("nested list");
        *outer_unclosed = false;
        elements.truncate(1);
        elements.push(Element::Text(Cow::Borrowed("\n")));
        elements.push(nested);
        if numbered_tail {
            elements.push(Element::Text(Cow::Borrowed("\n")));
            elements.push(Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::default(),
                items: vec![tail_item],
                wikidot_explicit_block: false,
                wikidot_unclosed: true,
                wikidot_marker_head_spawn: false,
            });
        }
    }
}

pub(super) fn unwrap_empty_crossed_list_tail(
    elements: &mut Vec<Element<'_>>,
    source: &str,
) {
    let mut lines = source.lines();
    if lines.next() == Some("[[div]][[ul]][[/ul]][[/div]]")
        && lines.next().is_some_and(|line| {
            line.starts_with("[[div]]") && line.ends_with("[[/div]][[/ol]]")
        })
        && lines.next().is_none()
        && let [
            Element::Container(lead),
            Element::LineBreak,
            Element::Text(close),
            Element::Container(follower),
            Element::Container(closer),
        ] = elements.as_slice()
        && lead.ctype() == ContainerType::Paragraph
        && matches!(lead.elements(), [Element::Text(text)] if text == "[[div]]")
        && close == "[[/div]]"
        && follower.ctype() == ContainerType::Paragraph
        && closer.ctype() == ContainerType::Paragraph
        && let [Element::Text(text)] = follower.elements()
        && let [Element::Text(open), Element::Text(name), Element::Text(end)] =
            closer.elements()
    {
        let tail = format!("{close}{text}{open}{name}{end}");
        elements.truncate(1);
        elements.push(Element::Text(Cow::Owned(tail)));
    }
}
