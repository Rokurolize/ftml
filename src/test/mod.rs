/*
 * test/mod.rs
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

mod ast;
pub(crate) mod conf_names;
#[cfg(feature = "html")]
mod delayed;
mod id_prefix;
mod image_paragraphs;
mod includer;
mod large;
pub(crate) mod logging;
mod settings;
mod table_edges;

pub(crate) fn element_container<'a, 't>(
    element: &'a crate::tree::Element<'t>,
) -> Option<&'a crate::tree::Container<'t>> {
    match element {
        crate::tree::Element::Container(container) => Some(container),
        _ => None,
    }
}

pub(crate) fn element_container_mut<'a, 't>(
    element: &'a mut crate::tree::Element<'t>,
) -> Option<&'a mut crate::tree::Container<'t>> {
    match element {
        crate::tree::Element::Container(container) => Some(container),
        _ => None,
    }
}

pub(crate) fn take_container<'t>(
    element: crate::tree::Element<'t>,
) -> Option<crate::tree::Container<'t>> {
    match element {
        crate::tree::Element::Container(container) => Some(*container),
        _ => None,
    }
}

#[cfg(test)]
mod helper_coverage_tests {
    use super::*;
    use crate::tree::{Container, ContainerType};

    #[test]
    fn take_container_returns_some_and_none() {
        let container =
            Container::new(ContainerType::Paragraph, Vec::new(), Default::default());
        assert!(
            take_container(crate::tree::Element::Container(Box::new(container)))
                .is_some()
        );
        assert!(take_container(crate::tree::Element::LineBreak).is_none());
        let mut container =
            Container::new(ContainerType::Paragraph, Vec::new(), Default::default());
        assert!(
            element_container_mut(&mut crate::tree::Element::Container(Box::new(
                container.clone()
            )))
            .is_some()
        );
        let mut line = crate::tree::Element::LineBreak;
        assert!(element_container_mut(&mut line).is_none());
        let _ = &mut container;
    }
}
