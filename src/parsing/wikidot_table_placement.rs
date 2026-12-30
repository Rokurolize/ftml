use crate::tree::{
    AttributeMap, Container, ContainerType, Element, Table, TableCell, TableRow,
    TableType,
};
use std::borrow::Cow;
use std::num::NonZeroU32;

const OUTPUT_NEWLINE: Element<'static> = Element::Text(Cow::Borrowed("\n"));

fn block<'a, 't>(element: &'a mut Element<'t>) -> Option<&'a mut Vec<Element<'t>>> {
    match element {
        Element::Container(c) if c.ctype() == ContainerType::Div => {
            Some(c.elements_mut())
        }
        Element::WikidotBlockFrame(frame)
            if !frame.omit_close && frame.collapsible_link.is_none() =>
        {
            Some(&mut frame.children)
        }
        _ => None,
    }
}

fn container_elements_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<&'a mut Vec<Element<'t>>> {
    match element {
        Element::Container(container) => Some(container.elements_mut()),
        _ => None,
    }
}

fn paragraph(element: &Element<'_>) -> Option<String> {
    let Element::Container(c) = element else {
        return None;
    };
    if c.ctype() != ContainerType::Paragraph {
        return None;
    }
    let mut text = String::new();
    for child in c.elements() {
        match child {
            Element::Text(piece) => text.push_str(piece),
            Element::LineBreak => text.push('\n'),
            _ => return None,
        }
    }
    Some(text)
}

fn literal_cell(text: &str) -> Option<&str> {
    let body = text.strip_prefix("[[cell]]")?.strip_suffix("[[/cell]]")?;
    (!body.is_empty()
        && !body.contains('\n')
        && !body.contains("[[")
        && !body.contains("]]"))
    .then_some(body)
}

fn cell<'t>(elements: Vec<Element<'t>>) -> TableCell<'t> {
    TableCell {
        header: false,
        column_span: NonZeroU32::MIN,
        align: None,
        attributes: AttributeMap::new(),
        elements,
    }
}

fn row<'t>(cell: TableCell<'t>) -> TableRow<'t> {
    TableRow {
        attributes: AttributeMap::new(),
        cells: vec![cell],
    }
}

fn table<'t>(rows: Vec<TableRow<'t>>) -> Table<'t> {
    Table {
        table_type: TableType::Advanced,
        attributes: AttributeMap::new(),
        rows,
    }
}

fn quoted_table<'t>(children: &[Element<'t>]) -> Option<(Table<'t>, bool)> {
    let [Element::Container(quote), tail] = children else {
        return None;
    };
    if quote.ctype() != ContainerType::Blockquote {
        return None;
    }
    let [head] = quote.elements() else {
        return None;
    };
    let text = paragraph(head)?;
    let (body, row_closed) = match paragraph(tail)?.as_str() {
        "[[/row]]\n[[/table]]" => (text.as_str(), false),
        "[[/table]]" => (text.strip_suffix("\n[[/row]]")?, true),
        _ => return None,
    };
    let value = literal_cell(body.strip_prefix("[[table]]\n[[row]]\n")?)?;
    Some((
        table(vec![row(cell(vec![Element::Text(Cow::Owned(
            value.to_owned(),
        ))]))]),
        row_closed,
    ))
}

fn wrap_cell_text(cell: &mut TableCell<'_>) {
    cell.elements = vec![Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        std::mem::take(&mut cell.elements),
        AttributeMap::new(),
    )))];
}

fn split_nested(children: &mut Vec<Element<'_>>, row_closed: bool) -> Option<()> {
    let [Element::Table(outer)] = children.as_mut_slice() else {
        return None;
    };
    let [outer_row] = outer.rows.as_mut_slice() else {
        return None;
    };
    let [first] = outer_row.cells.as_mut_slice() else {
        return None;
    };
    let [
        Element::Container(quote),
        Element::Table(inner),
        Element::List { .. },
    ] = first.elements.as_mut_slice()
    else {
        return None;
    };
    let [inner_row] = inner.rows.as_mut_slice() else {
        return None;
    };
    let [second] = inner_row.cells.as_mut_slice() else {
        return None;
    };
    if quote.ctype() != ContainerType::Blockquote
        || outer.table_type != TableType::Advanced
        || inner.table_type != TableType::Advanced
        || !inner.attributes.is_effectively_empty()
        || !inner_row.attributes.is_effectively_empty()
        || second.elements.is_empty()
        || !second
            .elements
            .iter()
            .all(|e| matches!(e, Element::Text(_)))
    {
        return None;
    }
    wrap_cell_text(second);
    let second = inner_row.cells.pop()?;
    let list = first.elements.pop()?;
    first.elements.truncate(1);
    first
        .elements
        .push(Element::Text(Cow::Borrowed("[[table]]")));
    if row_closed {
        outer.rows.push(row(second));
    } else {
        first
            .elements
            .extend([Element::LineBreak, Element::Text(Cow::Borrowed("[[row]]"))]);
        outer_row.cells.push(second);
    }
    children.push(list);
    Some(())
}

fn split_literal(
    children: &mut Vec<Element<'_>>,
    pending: &mut Table<'_>,
) -> Option<bool> {
    let [
        head,
        Element::Container(quote),
        nested,
        Element::List { .. },
        tail,
    ] = children.as_slice()
    else {
        return None;
    };
    if quote.ctype() != ContainerType::Blockquote {
        return None;
    }
    let head = paragraph(head)?;
    let head = head.strip_prefix("[[table]]\n[[row]]\n[[cell]]")?;
    let head_lead = Some(head).filter(|text| !text.contains('\n'))?;
    let tail = paragraph(tail)?;
    let outer_row = tail
        .strip_prefix("[[/cell]]\n[[/row]]\n")?
        .strip_suffix("[[/table]]")?;
    let outer_cell = if outer_row.is_empty() {
        None
    } else {
        Some(literal_cell(
            outer_row
                .strip_prefix("[[row]]\n")?
                .strip_suffix("\n[[/row]]\n")?,
        )?)
    };
    let text = paragraph(nested)?;
    let inner_row = text
        .strip_prefix("[[table]]\n[[row]]\n")?
        .strip_suffix("\n[[/row]]\n[[/table]]")?;
    let mut inner_cells = inner_row.split('\n');
    let first_cell = literal_cell(inner_cells.next()?)?;
    let mut second = cell(vec![Element::Text(Cow::Owned(first_cell.to_owned()))]);
    wrap_cell_text(&mut second);
    let mut second_row = row(second);
    let mut following_cells = false;
    for value in inner_cells {
        let value = literal_cell(value)?;
        let text = Element::Text(Cow::Owned(value.to_owned()));
        second_row.cells.push(cell(vec![text]));
        following_cells = true;
    }
    if let Some(value) = outer_cell {
        pending
            .rows
            .push(row(cell(vec![Element::Text(Cow::Owned(value.to_owned()))])));
    }
    let expanded = outer_cell.is_some() || following_cells;
    let list = children.remove(3);
    let mut quote = children.remove(1);
    let mut first = Vec::new();
    if expanded && let Element::Container(quote) = &mut quote {
        quote.elements_mut().insert(0, OUTPUT_NEWLINE);
        quote.elements_mut().push(OUTPUT_NEWLINE);
        first.push(OUTPUT_NEWLINE);
    }
    if !head_lead.is_empty() {
        first.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Owned(head_lead.to_owned()))],
            AttributeMap::new(),
        ))));
        first.push(OUTPUT_NEWLINE);
    }
    first.extend([quote, Element::Text(Cow::Borrowed("[[table]]"))]);
    let formed = Element::Table(Box::new(table(vec![row(cell(first)), second_row])));
    *children = if expanded {
        vec![OUTPUT_NEWLINE, formed, OUTPUT_NEWLINE, list, OUTPUT_NEWLINE]
    } else {
        vec![formed, list]
    };
    Some(expanded)
}

pub(super) fn repair_quoted_tables(elements: &mut Vec<Element<'_>>) {
    let Some(first) = elements
        .iter_mut()
        .enumerate()
        .find_map(|(index, element)| {
            let (table, row_closed) = quoted_table(block(element)?)?;
            Some((index, table, row_closed))
        })
    else {
        return;
    };
    let remainder = elements.split_off(first.0 + 1);
    let mut pending = Some(first);
    for mut element in remainder {
        if let Some(children) = block(&mut element) {
            if let Some((table, row_closed)) = quoted_table(children) {
                pending = Some((elements.len(), table, row_closed));
            } else if let Some((_, table, row_closed)) = &mut pending
                && let Some(expanded) = if split_nested(children, *row_closed).is_some() {
                    Some(false)
                } else if *row_closed {
                    split_literal(children, table)
                } else {
                    None
                }
            {
                let (index, table, _) = pending.take().expect("quoted table pending");
                let siblings = elements.split_off(index + 1);
                let host = block(&mut elements[index]).expect("quoted table host");
                let tail = host.pop().expect("table closers");
                let mut body = vec![Element::LineBreak, tail];
                if expanded {
                    body.push(OUTPUT_NEWLINE);
                }
                body.extend(siblings);
                body.push(element);
                if expanded {
                    body.push(OUTPUT_NEWLINE);
                }
                body.push(Element::Table(Box::new(table)));
                if expanded {
                    body.push(OUTPUT_NEWLINE);
                }
                container_elements_mut(&mut host[0])
                    .into_iter()
                    .for_each(|quote_body| *quote_body = std::mem::take(&mut body));
                if expanded {
                    host.insert(0, OUTPUT_NEWLINE);
                    host.push(OUTPUT_NEWLINE);
                }
                continue;
            }
        } else if !element.is_whitespace() {
            pending = None;
        }
        elements.push(element);
    }
}

#[test]
fn pwave01_p26_crossed_div_keeps_both_cells_in_the_pending_quote() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    let mut source = r#"[[div class="case-p26_crossed_div_across_tadv_cells"]]
[[table]]
[[row]]
[[cell]]
[[div class="x"]]
A[[/cell]]
[[cell]]B
[[/div]]
[[/cell]]
[[/row]]
[[/table]]
[[/div]]"#
        .to_owned();
    crate::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokens = crate::tokenize(&source);
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let (mut tree, _) = crate::parsing::parse_for_test(&tokens, &page, &settings).into();
    let children = block(&mut tree.elements[0]).expect("p26 wrapper");
    assert!(matches!(
        children.as_slice(),
        [Element::Table(table)] if table.rows.len() == 1 && table.rows[0].cells.len() == 2
    ));
    let original = children.clone();
    assert!(split_nested(children, false).is_none());
    assert_eq!(*children, original);
}

#[cfg(all(test, feature = "html"))]
mod tests;
