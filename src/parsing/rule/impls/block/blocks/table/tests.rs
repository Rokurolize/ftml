/*
 * parsing/rule/impls/block/blocks/table/tests.rs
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
use crate::data::PageInfo;
use crate::layout::Layout;
use crate::settings::{WikitextMode, WikitextSettings};
use std::panic::catch_unwind;

fn element_text(elements: &[Element]) -> String {
    elements
        .iter()
        .filter_map(|element| match element {
            Element::Text(text) => Some(text.as_ref()),
            _ => None,
        })
        .collect()
}

#[test]
fn table_parse_block_rejects_disallowed_flags() {
    let parse_with_flags = |flag_star, flag_score| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[table]]\n[[/table]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = parse_block(
            &mut parser,
            "table",
            flag_star,
            flag_score,
            false,
            (&BLOCK_TABLE, "table block"),
            AdvancedTableElement::Table,
        );
    };

    let star = catch_unwind(|| parse_with_flags(true, false));
    assert!(star.is_err());

    let score = catch_unwind(|| parse_with_flags(false, true));
    assert!(score.is_err());
}

#[test]
fn parse_cell_strips_whitespace_and_defaults_colspan() {
    let mut attributes = AttributeMap::new();
    assert!(attributes.insert("class", cow!("plain")));
    let elements = vec![
        Element::Text(cow!(" ")),
        Element::Text(cow!("Cell")),
        Element::Text(cow!(" ")),
    ];
    let success = parse_cell(
        elements,
        attributes,
        Vec::new(),
        CellParseConfig {
            header: false,
            wikidot_paragraphs: false,
            preserve_single_paragraph: false,
            legacy: true,
            cell_body_source: None,
            nested_stray_outer_closer: None,
            borrowed_cell_closer: None,
        },
        Vec::new(),
    )
    .unwrap();
    let Elements::Single(Element::Partial(PartialElement::TableCell(cell))) =
        success.item
    else {
        panic!("expected one table cell, got {:?}", success.item);
    };

    assert!(!cell.header);
    assert_eq!(cell.column_span.get(), 1);
    assert_eq!(
        cell.attributes
            .get()
            .get("class")
            .map(|value| value.as_ref()),
        Some("plain")
    );
    assert_eq!(element_text(&cell.elements), "Cell");
}
