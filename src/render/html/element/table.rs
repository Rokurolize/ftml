/*
 * render/html/element/table.rs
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

use super::prelude::*;
use crate::tree::{Table, TableType};
use std::num::NonZeroU32;

pub fn render_table(ctx: &mut HtmlContext, table: &Table) {
    debug!("Rendering table");

    let mut column_span_buf = String::new();
    let value_one = NonZeroU32::new(1).unwrap();
    let layout = ctx.layout();

    let table_class = match (layout, table.table_type) {
        (Layout::Wikidot, TableType::Simple) => "wiki-content-table",
        (Layout::Wikidot, TableType::Advanced) => "",
        (Layout::Wikijump, TableType::Simple) => "wj-table wj-table-simple",
        (Layout::Wikijump, TableType::Advanced) => "wj-table wj-table-advanced",
    };

    let mut stripped_attributes = None;
    let table_attr_map = if table
        .attributes
        .get()
        .contains_key(crate::tree::WIKIDOT_UNCLOSED_BLOCKQUOTE_MARKER)
    {
        let mut cloned = table.attributes.clone();
        cloned.remove(crate::tree::WIKIDOT_UNCLOSED_BLOCKQUOTE_MARKER);
        stripped_attributes.insert(cloned)
    } else {
        &table.attributes
    };

    let table_attributes = if table_class.is_empty() {
        attr!(;; table_attr_map)
    } else {
        attr!(
            "class" => table_class;;
            table_attr_map,
        )
    };

    let mut table_tag = ctx.html().table();
    if layout.legacy() {
        table_tag.attr_wikidot(table_attributes);
    } else {
        table_tag.attr(table_attributes);
    }
    table_tag.inner(|ctx| {
        if layout.legacy() {
            ctx.push_raw('\n');
            render_rows(ctx, table, layout, &mut column_span_buf, value_one);
        } else {
            ctx.html().tbody().inner(|ctx| {
                render_rows(ctx, table, layout, &mut column_span_buf, value_one);
            });
        }
    });
}

fn list_items_contain_paragraph(items: &[crate::tree::ListItem]) -> bool {
    items.iter().any(|item| match item {
        crate::tree::ListItem::Elements { elements, .. } => elements.iter().any(|el| {
            matches!(
                el,
                Element::Container(c) if c.ctype() == crate::tree::ContainerType::Paragraph
            )
        }),
        crate::tree::ListItem::SubList { element } => matches!(
            element.as_ref(),
            Element::List { items, .. } if list_items_contain_paragraph(items)
        ),
    })
}

fn render_wikidot_advanced_cell_elements(
    ctx: &mut HtmlContext,
    elements: &[Element],
) -> bool {
    let Some((list_idx, items)) =
        elements
            .iter()
            .enumerate()
            .find_map(|(index, element)| match element {
                Element::List { items, .. } => Some((index, items)),
                _ => None,
            })
    else {
        return false;
    };
    if list_idx < 2 || !matches!(elements[list_idx - 1], Element::LineBreak) {
        return false;
    }
    let lead = &elements[..list_idx - 1];
    if lead.is_empty() || lead.iter().any(cell_content_is_block) {
        return false;
    }
    if !list_items_contain_paragraph(items) {
        return false;
    }
    ctx.html().tag("p").contents(lead);
    super::container::render_contents_dropping_final_break_newline(
        ctx,
        &elements[list_idx..],
    );
    true
}

fn render_wikidot_simple_cell_elements(
    ctx: &mut HtmlContext,
    elements: &[Element],
) -> bool {
    if !elements
        .iter()
        .any(|element| matches!(element, Element::List { .. }))
    {
        return false;
    }
    let (final_break, rest) = super::container::split_final_line_break(elements);
    let mut index = 0;
    let mut rendered_any = false;
    let mut prev_was_list = false;
    let mut prev_was_break = false;
    while index < rest.len() {
        let element = &rest[index];
        if element.is_whitespace()
            && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            && (prev_was_list
                || matches!(rest.get(index + 1), Some(Element::List { .. })))
        {
            index += 1;
            continue;
        }
        if prev_was_break && let Element::Text(text) = element {
            let trimmed = text.trim_start_matches([' ', '\t']);
            if trimmed.is_empty() {
                index += 1;
                continue;
            }
            ctx.push_escaped_text(trimmed);
            prev_was_list = false;
            prev_was_break = false;
            rendered_any = true;
            index += 1;
            continue;
        }
        if matches!(element, Element::List { .. }) {
            if rendered_any {
                ctx.push_raw('\n');
            }
            render_element(ctx, element);
            ctx.push_raw('\n');
            prev_was_list = true;
            prev_was_break = false;
        } else {
            render_element(ctx, element);
            prev_was_list = false;
            prev_was_break =
                matches!(element, Element::LineBreak | Element::LineBreaks(_));
        }
        rendered_any = true;
        index += 1;
    }
    if final_break > 0 {
        super::container::render_trailing_break(ctx, final_break);
    }
    true
}

fn cell_content_is_block(element: &Element) -> bool {
    match element {
        Element::List { .. } | Element::Table(_) => true,
        Element::Container(container) => {
            container.ctype() == crate::tree::ContainerType::Paragraph
        }
        _ => false,
    }
}

fn render_rows(
    ctx: &mut HtmlContext,
    table: &Table,
    layout: Layout,
    column_span_buf: &mut String,
    value_one: NonZeroU32,
) {
    for row in &table.rows {
        let mut row_tag = ctx.html().tr();
        if layout.legacy() {
            row_tag.attr_wikidot(attr!(;; &row.attributes));
        } else {
            row_tag.attr(attr!(;; &row.attributes));
        }
        row_tag.inner(|ctx| {
                if layout.legacy() {
                    ctx.push_raw('\n');
                }
                for cell in &row.cells {
                    let elements: &[Element] = &cell.elements;
                    let has_authored_column_span =
                        cell.attributes.get().contains_key("colspan");
                    if cell.column_span > value_one && !has_authored_column_span {
                        column_span_buf.clear();
                        str_write!(column_span_buf, "{}", cell.column_span);
                    }
                    let attributes = match (cell.align, layout) {
                        (Some(align), Layout::Wikidot) => attr!(
                            "colspan" => &column_span_buf; if cell.column_span > value_one && !has_authored_column_span,
                            "style" => align.wd_html_style();;
                            &cell.attributes,
                        ),
                        (Some(align), Layout::Wikijump) => attr!(
                            "colspan" => &column_span_buf; if cell.column_span > value_one && !has_authored_column_span,
                            "class" => align.wj_html_class();;
                            &cell.attributes,
                        ),
                        (None, _) => attr!(
                            "colspan" => &column_span_buf; if cell.column_span > value_one && !has_authored_column_span;;
                            &cell.attributes,
                        ),
                    };
                    let core = elements
                        .iter()
                        .filter(|element| !element.is_whitespace())
                        .collect::<Vec<_>>();
                    let pad = layout.legacy()
                        && core.len() == 1
                        && cell_content_is_block(core[0]);
                    let mut table_cell = ctx.html().table_cell(cell.header);
                    if layout.legacy() {
                        table_cell.attr_wikidot(attributes);
                    } else {
                        table_cell.attr(attributes);
                    }
                    table_cell.inner(|ctx| {
                        if pad {
                            ctx.push_raw('\n');
                        }
                        if layout.legacy() {
                            if table.table_type == TableType::Advanced {
                                if !render_wikidot_advanced_cell_elements(ctx, elements) {
                                    super::container::render_contents_dropping_final_break_newline(
                                        ctx, elements,
                                    );
                                }
                            } else if pad
                                || !render_wikidot_simple_cell_elements(ctx, elements)
                            {
                                super::container::render_contents_dropping_final_break_newline(
                                    ctx, elements,
                                );
                            }
                        } else {
                            render_elements(ctx, elements);
                        }
                        if pad {
                            ctx.push_raw('\n');
                        }
                    });
                    drop(table_cell);
                    if layout.legacy() {
                        ctx.push_raw('\n');
                    }
                }
            });
        drop(row_tag);
        if layout.legacy() {
            ctx.push_raw('\n');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, SyntaxTree, TableCell, TableRow};

    #[test]
    fn table_render_outputs_cell_contents() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let table = Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: vec![TableRow {
                attributes: AttributeMap::new(),
                cells: vec![TableCell {
                    header: false,
                    column_span: NonZeroU32::new(1).unwrap(),
                    align: None,
                    attributes: AttributeMap::new(),
                    elements: vec![Element::Text(cow!("cell <value>"))],
                }],
            }],
        };
        let tree = SyntaxTree {
            elements: vec![Element::Table(Box::new(table))],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(
            output
                .body
                .contains(r#"<table class="wj-table wj-table-simple">"#)
        );
        assert!(output.body.contains("<td>cell &lt;value&gt;</td>"));
    }
}

#[cfg(test)]
mod targeted_table_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::render::html::test_utils::context;
    use crate::tree::{AttributeMap, Container, ListItem, ListType};

    #[test]
    fn list_paragraph_detection_and_advanced_cell_elements() {
        let paragraph = || {
            Element::Container(Box::new(Container::new(
                crate::tree::ContainerType::Paragraph,
                vec![Element::Text(cow!("x"))],
                AttributeMap::new(),
            )))
        };
        let list = |items: Vec<ListItem<'static>>| Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let sublist = list(vec![ListItem::Elements {
            elements: Box::new(vec![paragraph()]),
            attributes: AttributeMap::new(),
        }]);
        assert!(list_items_contain_paragraph(&[ListItem::SubList {
            element: Box::new(sublist.clone()),
        }]));
        assert!(list_items_contain_paragraph(&[ListItem::SubList {
            element: Box::new(list(vec![ListItem::Elements {
                elements: Box::new(vec![paragraph()]),
                attributes: AttributeMap::new(),
            }])),
        }]));
        assert!(!list_items_contain_paragraph(&[ListItem::SubList {
            element: Box::new(Element::Text(cow!("x"))),
        }]));

        let info = PageInfo::dummy();
        let mut ctx = context(&info);
        let elements = vec![
            Element::Text(cow!("lead")),
            Element::LineBreak,
            list(vec![ListItem::Elements {
                elements: Box::new(vec![paragraph()]),
                attributes: AttributeMap::new(),
            }]),
        ];
        assert!(render_wikidot_advanced_cell_elements(&mut ctx, &elements));
        let output = crate::render::html::output::HtmlOutput::from(ctx);
        assert!(output.body.contains("lead"), "{}", output.body);
    }

    #[test]
    fn advanced_table_cell_renders_both_branches() {
        let paragraph = |text: &'static str| {
            Element::Container(Box::new(Container::new(
                crate::tree::ContainerType::Paragraph,
                vec![Element::Text(cow!(text))],
                AttributeMap::new(),
            )))
        };
        let list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![paragraph("item")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let table = crate::tree::Table {
            table_type: TableType::Advanced,
            attributes: AttributeMap::new(),
            rows: vec![crate::tree::TableRow {
                attributes: AttributeMap::new(),
                cells: vec![
                    crate::tree::TableCell {
                        header: false,
                        column_span: std::num::NonZeroU32::MIN,
                        align: None,
                        attributes: AttributeMap::new(),
                        elements: vec![
                            Element::Text(cow!("lead")),
                            Element::LineBreak,
                            list,
                        ],
                    },
                    crate::tree::TableCell {
                        header: false,
                        column_span: std::num::NonZeroU32::MIN,
                        align: None,
                        attributes: AttributeMap::new(),
                        elements: vec![Element::Text(cow!("plain"))],
                    },
                ],
            }],
        };
        let tree = crate::tree::SyntaxTree {
            elements: vec![Element::Table(Box::new(table))],
            ..crate::tree::SyntaxTree::default()
        };
        let page_info = PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            Layout::Wikidot,
        );
        use crate::render::Render;
        let rendered =
            crate::render::html::HtmlRender.render(&tree, &page_info, &settings);
        assert!(rendered.body.contains("lead"), "{}", rendered.body);
        assert!(rendered.body.contains("plain"), "{}", rendered.body);
    }
}
