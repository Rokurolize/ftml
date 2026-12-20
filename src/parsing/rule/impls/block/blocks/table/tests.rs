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
use crate::tree::{ListItem, ListType};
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

const CAP3209R2_CAP01_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]]**x**[[table]][[row]][[cell]]N[[/cell]][[/row]][[/table]]y[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP02_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]]x[[table]][[row a]][[cell]]N[[/cell]][[/row]][[/table]]y[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP03_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]][[row]][[cell]]N[[/cell]][[/row]][[/table]]y[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP04_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]]x[[table]][[row]][[hcell]]N[[/cell]][[/row]][[/table]]y[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP05_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]]x[[table]][[row]]plain[[cell]]N[[/cell]][[/row]][[/table]]y[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP06_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]]x[[table]][[row]][[cell]]N[[/row]][[/cell]][[/row]][[/table]]y[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP07_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]]x[[table]][[row]][[cell]]N[[/cell]][[/row]][[/table]]y[[/table]]z[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP08_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]]x[[table]][[row]][[cell]]N[[/cell]][[/row]][[/table]]y[[z[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP09_SOURCE: &str = "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]n[[/cell]][[/row]][[/cell]][[/row]][[/table]] \nb[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP10_SOURCE: &str = "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]k[[/cell]][[/row]]oops[[/cell]][[/row]][[row]][[cell]]n[[/cell]][[/row]][[/cell]][[/row]][[/table]]b[[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP11_SOURCE: &str = "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]n[[/cell]][[/row]][[/cell]][[/row]][[/table]]b[[/cell]][[/cell]][[/row]][[/table]]";

const CAP3209R2_CAP12_SOURCE: &str = "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]n[[/cell]][[/row]][[/cell]][[/row]][[/table]]b[[/hcell]][[/row]][[/table]]";

const CAP3209R2_CAP13_SOURCE: &str = "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]b[[table]][[row]][[cell]]n[[/cell]][[/row]][[/cell]][[/cell]][[/row]][[/table]]c[[/cell]][[/row]][[/table]]d[[/cell]][[/row]][[/table]]";

fn cap3209r2_with_elements<R>(source: &str, check: impl FnOnce(&[Element]) -> R) -> R {
    let mut text = str::to_owned(source);
    crate::preprocess_for_layout(&mut text, Layout::Wikidot);
    let tokens = crate::tokenize(&text);
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let (tree, _) = crate::parsing::parse_for_test(&tokens, &page_info, &settings).into();
    check(&tree.elements)
}

fn cap3209r2_tables<'e>(elements: &'e [Element<'e>]) -> Vec<&'e Table<'e>> {
    elements
        .iter()
        .filter_map(|element| match element {
            Element::Table(table) => Some(table),
            _ => None,
        })
        .collect()
}

fn cap3209r2_deep_text(elements: &[Element], out: &mut String) {
    for element in elements {
        match element {
            Element::Text(text) => out.push_str(text),
            Element::Container(container) => {
                cap3209r2_deep_text(container.elements(), out)
            }
            Element::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        cap3209r2_deep_text(&cell.elements, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn cap3209r2_text(elements: &[Element]) -> String {
    let mut out = String::new();
    cap3209r2_deep_text(elements, &mut out);
    out
}

fn cap3209r2_cell_text(cell: &TableCell) -> String {
    cap3209r2_text(&cell.elements)
}

#[test]
fn cap3209r2_demoted_cell_with_nontext_element_is_not_respliced() {
    cap3209r2_with_elements(CAP3209R2_CAP01_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 2);
        let table = tables[1];
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.rows[0].cells.len(), 1);
        let cell = &table.rows[0].cells[0];
        assert!(!cell.header);
        assert!(cell.elements.iter().any(|element| matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Bold
        )));
        assert_eq!(cap3209r2_cell_text(cell), "x[[table]][[row]][[cell]]N");
    });
}

#[test]
fn cap3209r2_demoted_cell_with_attributed_row_opener_is_not_respliced() {
    cap3209r2_with_elements(CAP3209R2_CAP02_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 2);
        let table = tables[1];
        assert_eq!(table.rows.len(), 1);
        let cell = &table.rows[0].cells[0];
        assert_eq!(cap3209r2_cell_text(cell), "x[[table]][[row a]][[cell]]N");
    });
}

#[test]
fn cap3209r2_demoted_cell_starting_with_row_opener_is_not_respliced() {
    cap3209r2_with_elements(CAP3209R2_CAP03_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 2);
        let table = tables[1];
        assert_eq!(table.rows.len(), 1);
        let cell = &table.rows[0].cells[0];
        assert_eq!(cap3209r2_cell_text(cell), "[[row]][[cell]]N");
    });
}

#[test]
fn cap3209r2_demoted_split_into_header_cell() {
    cap3209r2_with_elements(CAP3209R2_CAP04_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 2);
        let table = tables[1];
        assert_eq!(table.rows.len(), 2);
        let first = &table.rows[0].cells[0];
        assert!(!first.header);
        assert_eq!(cap3209r2_cell_text(first), "x[[table]]");
        let second = &table.rows[1].cells[0];
        assert!(second.header);
        assert_eq!(cap3209r2_cell_text(second), "N");
    });
}

#[test]
fn cap3209r2_demoted_row_with_plain_text_before_cell_is_not_respliced() {
    cap3209r2_with_elements(CAP3209R2_CAP05_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 2);
        let table = tables[1];
        assert_eq!(table.rows.len(), 1);
        let cell = &table.rows[0].cells[0];
        assert_eq!(cap3209r2_cell_text(cell), "x[[table]][[row]]plain[[cell]]N");
    });
}

#[test]
fn cap3209r2_demoted_split_content_with_row_closer_is_not_respliced() {
    cap3209r2_with_elements(CAP3209R2_CAP06_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 2);
        let table = tables[1];
        assert_eq!(table.rows.len(), 1);
        let cell = &table.rows[0].cells[0];
        assert_eq!(
            cap3209r2_cell_text(cell),
            "x[[table]][[row]][[cell]]N[[/row]]"
        );
    });
}

#[test]
fn cap3209r2_post_tail_with_surplus_table_closer_declines_ejection() {
    cap3209r2_with_elements(CAP3209R2_CAP07_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        assert_eq!(cap3209r2_cell_text(&tables[0].rows[0].cells[0]), "first");
        assert!(cap3209r2_text(elements).contains("[[table]][[row]][[cell]]x[[table]]"));
    });
}

#[test]
fn cap3209r2_post_tail_with_bracket_opener_declines_ejection() {
    cap3209r2_with_elements(CAP3209R2_CAP08_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        assert_eq!(cap3209r2_cell_text(&tables[0].rows[0].cells[0]), "first");
        assert!(cap3209r2_text(elements).contains("y[[z[[/cell]][[/row]]"));
    });
}

#[test]
fn cap3209r2_borrowed_closers_invalidated_by_seam_break() {
    cap3209r2_with_elements(CAP3209R2_CAP09_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        let nested = cap3209r2_tables(&cell.elements);
        assert_eq!(nested.len(), 1);
        assert_eq!(cap3209r2_cell_text(&nested[0].rows[0].cells[0]), "n");
        let Some(Element::Container(paragraph)) = cell.elements.last() else {
            panic!("expected a trailing paragraph in the borrowed cell");
        };
        assert_eq!(paragraph.ctype(), ContainerType::Paragraph);
        assert!(matches!(
            paragraph.elements().first(),
            Some(Element::LineBreak)
        ));
        assert_eq!(cap3209r2_cell_text(cell), "anb");
    });
}

#[test]
fn cap3209r2_borrowed_closer_with_bare_text_trailing_run() {
    cap3209r2_with_elements(CAP3209R2_CAP10_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        let nested = cap3209r2_tables(&cell.elements);
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].rows.len(), 2);
        assert_eq!(cap3209r2_cell_text(&nested[0].rows[0].cells[0]), "k");
        assert_eq!(cap3209r2_cell_text(&nested[0].rows[1].cells[0]), "n");
        assert!(
            cap3209r2_cell_text(cell).ends_with("b[[/cell]][[/row]][[/cell]][[/row]]")
        );
    });
}

#[test]
fn cap3209r2_borrowed_row_closer_skipped_for_surplus_cell_closer() {
    cap3209r2_with_elements(CAP3209R2_CAP11_SOURCE, |elements| {
        assert!(matches!(
            elements.first(),
            Some(Element::Text(text)) if text.as_ref() == "[[/cell]]\n"
        ));
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        let nested = cap3209r2_tables(&cell.elements);
        assert_eq!(nested.len(), 1);
        assert!(cap3209r2_cell_text(cell).ends_with("b[[/cell]]"));
    });
}

#[test]
fn cap3209r2_borrowed_row_closer_with_header_cell_closer() {
    cap3209r2_with_elements(CAP3209R2_CAP12_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        assert!(cell.header);
        let nested = cap3209r2_tables(&cell.elements);
        assert_eq!(nested.len(), 1);
        assert!(cap3209r2_cell_text(cell).ends_with("b[[/hcell]][[/row]]"));
    });
}

#[test]
fn cap3209r2_triple_nested_borrowed_row_closers_exhausted() {
    cap3209r2_with_elements(CAP3209R2_CAP13_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let outer = &tables[0].rows[0].cells[0];
        let middle_tables = cap3209r2_tables(&outer.elements);
        assert_eq!(middle_tables.len(), 1);
        let middle = &middle_tables[0].rows[0].cells[0];
        let inner_tables = cap3209r2_tables(&middle.elements);
        assert_eq!(inner_tables.len(), 1);
        assert_eq!(cap3209r2_cell_text(&inner_tables[0].rows[0].cells[0]), "n");
        assert!(cap3209r2_cell_text(middle).ends_with("c[[/cell]][[/row]]"));
        assert!(cap3209r2_cell_text(outer).ends_with("d[[/cell]]"));
    });
}

const CAP3209R3_CAP01_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell[[footnoteblock]]]]x[[table]][[row]][[cell]]N[[/cell]][[/row]][[/table]]y[[/cell]][[/row]][[/table]]";

#[test]
fn cap3209r3_gap_head_mismatch_declines_ejection() {
    cap3209r2_with_elements(CAP3209R3_CAP01_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        assert_eq!(cap3209r2_cell_text(&tables[0].rows[0].cells[0]), "first");
        assert!(
            cap3209r2_text(elements)
                .contains("[[table]][[row]][[cell[[footnoteblock]]]]x[[table]]")
        );
    });
}

const CAP3209R2_CAP14_SOURCE: &str = "[[table]][[row]][[cell]]first[[/cell]][[/row]]bad[[/table]]\n[[table]][[row]][[cell]]pre[[/cell]][[/row]][[row]][[cell]][[table]][[row]][[cell]]N[[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]";

#[test]
fn cap3209r2_ejection_with_empty_post_core() {
    cap3209r2_with_elements(CAP3209R2_CAP14_SOURCE, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 2);
        let table = tables[1];
        assert_eq!(table.rows.len(), 3);
        assert_eq!(cap3209r2_cell_text(&table.rows[0].cells[0]), "pre");
        assert_eq!(cap3209r2_cell_text(&table.rows[1].cells[0]), "[[table]]");
        assert_eq!(cap3209r2_cell_text(&table.rows[2].cells[0]), "N");
    });
}
#[test]
fn splice_transfer_merge_evaluates_direct_sublist_item() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[collapsible]][[table]][[row]][[cell]][[ul]][[li]]\n* [[div]]\n* [[/div]][[ul]][[ol]]a[[/li]][[/ol]][[/ul]][[/cell]]\n* [[/ul]]\n[[/cell]][[/row]]\n[[/table]]";
    let mut input = str::to_owned(source);
    crate::preprocess_for_layout(&mut input, settings.layout);
    let tokenization = crate::tokenize(&input);
    let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();

    let table = tree
        .elements
        .iter()
        .find_map(|element| match element {
            Element::Table(table) => Some(table),
            _ => None,
        })
        .expect("the spliced table survives parsing");
    let cell_elements = &table.rows[0].cells[0].elements;
    let [
        Element::List {
            items: outer_items, ..
        },
    ] = &cell_elements[..]
    else {
        panic!("expected the cell to hold one merged list, got {cell_elements:?}");
    };
    let [
        ListItem::Elements {
            elements: outer_elements,
            ..
        },
    ] = &outer_items[..]
    else {
        panic!("expected one elements item in the merged list, got {outer_items:?}");
    };
    let [
        Element::List {
            items: inner_items, ..
        },
    ] = &outer_elements[..]
    else {
        panic!("expected the transferred list inside the item, got {outer_elements:?}");
    };
    let [ListItem::SubList { element }] = &inner_items[..] else {
        panic!("expected a direct sub-list item, got {inner_items:?}");
    };
    let Element::List {
        ltype,
        items: numbered_items,
        ..
    } = element.as_ref()
    else {
        panic!("expected the sub-list to be a list element, got {element:?}");
    };
    assert_eq!(*ltype, ListType::Numbered);
    let [
        ListItem::Elements {
            elements: leaf_elements,
            ..
        },
    ] = &numbered_items[..]
    else {
        panic!("expected one elements item in the sub-list, got {numbered_items:?}");
    };
    assert_eq!(element_text(leaf_elements), "a");
}
