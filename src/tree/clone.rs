/*
 * tree/clone.rs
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

use super::element::Element;
use super::list::ListItem;
use super::{
    elements_require_bounded_tree_stack, on_bounded_tree_stack, run_on_bounded_tree_stack,
};
use ref_map::*;
use std::borrow::Cow;
use std::collections::BTreeMap;

#[inline]
pub fn option_string_to_owned(
    option_string: &Option<Cow<'_, str>>,
) -> Option<Cow<'static, str>> {
    option_string.ref_map(|s| string_to_owned(s))
}

#[inline]
pub fn string_to_owned(string: &str) -> Cow<'static, str> {
    Cow::Owned(str!(string))
}

pub fn elements_to_owned(elements: &[Element<'_>]) -> Vec<Element<'static>> {
    if on_bounded_tree_stack() {
        return elements_to_owned_on_current_stack(elements);
    }
    if elements_require_bounded_tree_stack(elements) {
        run_on_bounded_tree_stack("ftml-tree-clone", || {
            elements_to_owned_on_current_stack(elements)
        })
    } else {
        elements_to_owned_on_current_stack(elements)
    }
}

fn elements_to_owned_on_current_stack(elements: &[Element<'_>]) -> Vec<Element<'static>> {
    elements
        .iter()
        .map(Element::to_owned_on_current_stack)
        .collect()
}

pub fn elements_lists_to_owned(
    element_lists: &[Vec<Element<'_>>],
) -> Vec<Vec<Element<'static>>> {
    element_lists
        .iter()
        .map(|elements| elements_to_owned(elements.as_slice()))
        .collect()
}

pub fn list_items_to_owned(list_items: &[ListItem<'_>]) -> Vec<ListItem<'static>> {
    list_items
        .iter()
        .map(|list_item| list_item.to_owned())
        .collect()
}

pub fn string_map_to_owned(
    map: &BTreeMap<Cow<'_, str>, Cow<'_, str>>,
) -> BTreeMap<Cow<'static, str>, Cow<'static, str>> {
    map.iter()
        .map(|(key, value)| {
            let key = string_to_owned(key);
            let value = string_to_owned(value);

            (key, value)
        })
        .collect()
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::tree::{AttributeMap, Container, ContainerType};

    #[test]
    fn elements_to_owned_dispatches_deep_trees_to_the_bounded_stack() {
        let mut deep = Element::Text(cow!("leaf"));
        for _ in 0..70 {
            deep = Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![deep],
                AttributeMap::new(),
            )));
        }
        let owned = elements_to_owned(std::slice::from_ref(&deep));
        assert_eq!(owned.len(), 1);
        assert!(!on_bounded_tree_stack());
    }
}
