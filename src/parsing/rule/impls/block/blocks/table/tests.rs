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
            Element::Table(table) => Some(table.as_ref()),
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

#[test]
fn cap3209r2_surplus_closer_overrides_header_cell_opener() {
    let source = "[[table]][[row]][[hcell]]a[[table]][[row]][[cell]]n[[/cell]][[/row]][[/cell]][[/row]][[/table]]b[[/hcell]][[/row]][[/table]]";
    cap3209r2_with_elements(source, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        assert!(!cell.header);
        assert_eq!(cap3209r2_tables(&cell.elements).len(), 1);
    });
}

#[test]
fn cap3209r2_surplus_scan_continues_past_an_ordinary_nested_close() {
    let source = "[[table]][[row]][[hcell]]a[[table]][[row]][[cell]]n[[/cell]][[/row]][[/table]]x[[table]][[row]][[cell]]m[[/cell]][[/row]][[/cell]][[/row]][[/table]]b[[/hcell]][[/row]][[/table]]";
    cap3209r2_with_elements(source, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        assert!(!cell.header);
        assert_eq!(cap3209r2_tables(&cell.elements).len(), 2);
    });
}

#[test]
fn cap3209r2_surplus_scan_stops_at_the_continuation_barrier() {
    let source = "[[table]][[row]][[hcell]]a@<x \\\n[[table]][[row]][[cell]]n[[/cell]][[/row]][[/cell]][[/row]][[/table]]>@b[[/hcell]][[/row]][[/table]]";
    cap3209r2_with_elements(source, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        assert!(!cell.header);
    });
}

#[test]
fn cap3209r2_surplus_pattern_with_text_before_surplus_closer_keeps_header() {
    let source = "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]n[[/cell]][[/row]]q[[/cell]][[/row]][[/table]]b[[/cell]][[/row]][[/table]]";
    cap3209r2_with_elements(source, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        assert!(!cell.header);
        assert_eq!(cap3209r2_tables(&cell.elements).len(), 1);
    });
}

#[test]
fn t67_header_cell_repayment_when_cell_ends_at_the_residual_pair() {
    let source = "[[table]][[row]][[hcell]]a[[table]][[row]][[cell]]n[[/cell]][[/row]]@<q>@[[/cell]][[/row]][[/table]][[/hcell]][[/row]][[/table]]";
    cap3209r2_with_elements(source, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        assert!(!cell.header);
        let mut text = String::new();
        cap3209r2_deep_text(&cell.elements, &mut text);
        assert!(text.ends_with("[[/hcell]][[/row]]"), "{text}");
    });
}

#[test]
fn t67_residual_pair_declined_when_a_list_follows_it() {
    let source = "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]n[[/cell]][[/row]]q[[/cell]][[/row]][[/table]]\n* x\n[[/cell]][[/row]][[/table]]";
    cap3209r2_with_elements(source, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        assert!(
            cell.elements
                .iter()
                .any(|element| matches!(element, Element::List { .. }))
        );
        assert!(
            cell.elements
                .iter()
                .any(|element| matches!(element, Element::LineBreak))
        );
        let mut text = String::new();
        cap3209r2_deep_text(&cell.elements, &mut text);
        assert!(text.contains("[[/cell]][[/row]]"), "{text}");
    });
}

#[test]
fn t67_residual_pair_declined_when_the_nested_table_holds_stray_text() {
    let source = "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]\nInnerBefore\n[[row]][[cell]]InnerStray[[/cell]][[/row]]\nInnerAfter\n[[/cell]]\n[[/row]]\n[[/table]]\nOuterAfter\n[[/cell]]\n[[/row]]\n[[/table]]";
    cap3209r2_with_elements(source, |elements| {
        let tables = cap3209r2_tables(elements);
        assert_eq!(tables.len(), 1);
        let cell = &tables[0].rows[0].cells[0];
        assert!(
            cell.elements
                .iter()
                .any(|element| matches!(element, Element::LineBreak))
        );
        let mut text = String::new();
        cap3209r2_deep_text(&cell.elements, &mut text);
        assert!(text.contains("OuterAfter"), "{text}");
        assert!(text.contains("[[/cell]]"), "{text}");
    });
}

#[test]
fn t67_borrowed_pair_residual_walks_list_items_for_stray_text() {
    fn build(item_text: &'static str) -> Vec<Element<'static>> {
        vec![
            Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::new(),
                items: Box::new(vec![
                    ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: Box::new(vec![Element::Text(cow!("plain"))]),
                    },
                    ListItem::SubList {
                        element: Box::new(Element::List {
                            ltype: ListType::Bullet,
                            attributes: AttributeMap::new(),
                            items: Box::new(vec![ListItem::Elements {
                                attributes: AttributeMap::new(),
                                elements: Box::new(vec![Element::Text(cow!(item_text))]),
                            }]),
                            wikidot_explicit_block: false,
                            wikidot_unclosed: false,
                            wikidot_marker_head_spawn: false,
                        }),
                    },
                ]),
                wikidot_explicit_block: false,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            },
            Element::Table(Box::new(Table {
                table_type: TableType::Advanced,
                attributes: AttributeMap::new(),
                rows: Vec::new(),
            })),
            Element::Text(cow!("\n[[/cell]][[/row]]")),
        ]
    }

    let mut elements = build("nested");
    assert!(take_borrowed_pair_residual(&mut elements));
    assert_eq!(elements.len(), 2);

    let mut elements = build("[[row]]");
    assert!(!take_borrowed_pair_residual(&mut elements));
    assert_eq!(elements.len(), 3);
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
            Element::Table(table) => Some(table.as_ref()),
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
