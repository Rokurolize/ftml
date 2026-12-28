/*
 * parsing/rule/impls/block/blocks/list/blank_head.rs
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

use super::*;

/// Wikidot drops the line break after `[[ul]] ` when an empty line or a block
/// that owns its line follows.
pub(super) fn head_line_break_is_absorbed(
    source: &str,
    opener_start: usize,
    body: &[Element<'_>],
) -> bool {
    let after_head = source[opener_start..]
        .find("]]")
        .map_or("", |head_end| &source[opener_start + head_end + 2..]);
    let head_newlines = after_head
        .bytes()
        .take_while(u8::is_ascii_whitespace)
        .filter(|byte| *byte == b'\n')
        .count();
    head_newlines > 1
        || body
            .iter()
            .find(|element| !element.is_whitespace())
            .is_some_and(owns_its_line)
}

fn owns_its_line(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            matches!(
                container.ctype(),
                ContainerType::Div | ContainerType::Blockquote | ContainerType::Header(_)
            ) && !container
                .attributes()
                .get()
                .get("class")
                .is_some_and(|class| class == "error-block")
        }
        Element::Image(image) => image.alignment.is_some(),
        Element::Table(table) => table.table_type == TableType::Advanced,
        Element::HorizontalRule
        | Element::ClearFloat(_)
        | Element::ContentSeparator
        | Element::Code(_)
        | Element::Html { .. }
        | Element::Math(_)
        | Element::Collapsible(_)
        | Element::BibliographyBlock { .. }
        | Element::TableOfContents { .. } => true,
        _ => false,
    }
}
