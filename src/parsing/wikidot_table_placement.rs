use crate::data::PageInfo;
use crate::settings::WikitextSettings;
use crate::tree::{
    AttributeMap, ColorElement, Container, ContainerType, Element, ListItem,
    PartialElement, Table, TableCell, TableRow, TableType,
    WIKIDOT_HEADING_BARRIER_MARKER, WIKIDOT_HEADING_REOPEN_MARKER,
};
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashSet;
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
                let quote_body = container_elements_mut(&mut host[0])
                    .expect("quoted table blockquote");
                *quote_body = std::mem::take(&mut body);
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

thread_local! {
    static HOST_TABLE_DEPTH: Cell<usize> = const { Cell::new(0) };
}

const HOST_TABLE_MAX_DEPTH: usize = 4;

struct HostTableCtx<'r, 't> {
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    absorbing: HashSet<usize>,
}

/// Repairs advanced tables whose `[[table]][[row]][[cell]]` opening sequence
/// sits on a heading or list-item line while the table body continues on the
/// following lines. The reference claims such a table (its Tableadv rule is
/// not line-anchored), so the host's closing tokens land inside the first
/// cell and the following content is repaired around the table; FTML's own
/// parsers keep the table literal instead. This pass rebuilds the table
/// from the assembled region text and applies the reference's placement:
/// after the heading for a heading host, and inside the item with the first
/// cell's trailing content hoisted ahead of it for a list host.
pub(super) fn repair_host_tables<'t>(
    elements: &mut Vec<Element<'t>>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
) {
    let depth = HOST_TABLE_DEPTH.with(|cell| cell.get());
    if depth >= HOST_TABLE_MAX_DEPTH {
        return;
    }
    HOST_TABLE_DEPTH.with(|cell| cell.set(depth + 1));
    let mut ctx = HostTableCtx {
        page_info,
        settings,
        absorbing: HashSet::new(),
    };
    repair_block_vec(&mut ctx, elements, true);
    HOST_TABLE_DEPTH.with(|cell| cell.set(depth));
}

fn donated_tail_text(foster_text: &str) -> Option<String> {
    let mut text = foster_text;
    loop {
        let trimmed = text.trim_end();
        let lower = trimmed.to_ascii_lowercase();
        let mut cut = None;
        for closer in ["[[/cell]]", "[[/row]]", "[[/table]]"] {
            if lower
                .strip_suffix(closer)
                .is_some_and(|head| head.contains("[[/table]]"))
            {
                cut = Some(trimmed.len() - closer.len());
                break;
            }
        }
        match cut {
            Some(position) => text = &trimmed[..position],
            None => {
                text = trimmed;
                break;
            }
        }
    }
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let mut donated = String::new();
    if lower.starts_with("[[/row]]") || lower.starts_with("[[/table]]") {
        donated.push_str("[[/cell]]");
    }
    donated.push_str(text);
    Some(donated)
}

fn foster_donation(
    elements: &mut [Element<'_>],
    index: usize,
) -> Option<(String, usize)> {
    if index == 0 || !matches!(&elements[index], Element::Table(_)) {
        return None;
    }
    let (tail_text, run_start) =
        if let Element::Partial(PartialElement::WikidotFoster(foster)) =
            &elements[index - 1]
        {
            (elements_text(foster)?, index - 1)
        } else {
            let mut start = index;
            while start > 0
                && matches!(&elements[start - 1], Element::Text(_) | Element::LineBreak)
            {
                start -= 1;
            }
            if start == index {
                return None;
            }
            (elements_text(&elements[start..index])?, start)
        };
    if !tail_text.to_ascii_lowercase().contains("[[/table]]") {
        return None;
    }
    let donated = donated_tail_text(&tail_text)?;
    let Element::Table(table) = &mut elements[index] else {
        return None;
    };
    for row in &mut table.rows {
        for cell in &mut row.cells {
            cell.elements
                .push(paragraph_element(vec![Element::Text(Cow::Owned(
                    donated.clone(),
                ))]));
        }
    }
    Some((donated, run_start))
}

fn is_donated_paragraph(element: &Element<'_>, donated: &str) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph
    ) && paragraph(element).as_deref() == Some(donated)
}

fn remove_donated_paragraph(elements: &mut Vec<Element<'_>>, donated: &str) -> bool {
    if let Some(position) = elements
        .iter()
        .rposition(|element| is_donated_paragraph(element, donated))
    {
        elements.remove(position);
        return true;
    }
    for element in elements.iter_mut() {
        let removed = match element {
            Element::Container(container) => {
                remove_donated_paragraph(container.elements_mut(), donated)
            }
            Element::Table(table) => table.rows.iter_mut().any(|row| {
                row.cells
                    .iter_mut()
                    .any(|cell| remove_donated_paragraph(&mut cell.elements, donated))
            }),
            Element::TabView(items) => items
                .iter_mut()
                .any(|item| remove_donated_paragraph(item.elements_mut(), donated)),
            Element::Anchor { elements, .. } => {
                remove_donated_paragraph(elements, donated)
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_mut();
                remove_donated_paragraph(elements, donated)
            }
            Element::Collapsible(collapsible) => {
                remove_donated_paragraph(&mut collapsible.elements, donated)
            }
            Element::Include(include) => {
                remove_donated_paragraph(&mut include.elements, donated)
            }
            Element::WikidotBlockFrame(frame) => {
                remove_donated_paragraph(&mut frame.children, donated)
            }
            Element::List { items, .. } => items.iter_mut().any(|item| match item {
                ListItem::Elements { elements, .. } => {
                    remove_donated_paragraph(elements, donated)
                }
                ListItem::SubList { element } => {
                    remove_donated_from_element(element, donated)
                }
            }),
            Element::DefinitionList(items) => items.iter_mut().any(|item| {
                remove_donated_paragraph(&mut item.key_elements, donated)
                    || remove_donated_paragraph(&mut item.value_elements, donated)
            }),
            Element::Partial(partial) => match partial {
                PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                    remove_donated_paragraph(elements, donated)
                }
                PartialElement::ListItem(ListItem::SubList { element }) => {
                    remove_donated_from_element(element, donated)
                }
                PartialElement::TableRow(row) => row
                    .cells
                    .iter_mut()
                    .any(|cell| remove_donated_paragraph(&mut cell.elements, donated)),
                PartialElement::TableCell(cell) => {
                    remove_donated_paragraph(&mut cell.elements, donated)
                }
                PartialElement::WikidotFoster(inner)
                | PartialElement::WikidotCollapsibleTail(inner) => {
                    remove_donated_paragraph(inner, donated)
                }
                PartialElement::Tab(tab) => {
                    remove_donated_paragraph(&mut tab.elements, donated)
                }
                PartialElement::RubyText(ruby_text) => {
                    remove_donated_paragraph(&mut ruby_text.elements, donated)
                }
                _ => false,
            },
            _ => false,
        };
        if removed {
            return true;
        }
    }
    false
}

fn remove_donated_from_element(element: &mut Element<'_>, donated: &str) -> bool {
    let mut wrapper = vec![std::mem::replace(element, Element::Text(Cow::Borrowed("")))];
    let removed = remove_donated_paragraph(&mut wrapper, donated);
    *element = wrapper.into_iter().next().expect("wrapper element");
    removed
}

fn finish_foster_donation(element: &mut Element<'_>, donated: &str) -> bool {
    let Element::Table(table) = element else {
        return false;
    };
    let mut consumed = false;
    for row in &mut table.rows {
        for cell in &mut row.cells {
            if !remove_donated_paragraph(&mut cell.elements, donated) {
                consumed = true;
            }
        }
    }
    consumed
}

fn repair_block_vec(
    ctx: &mut HostTableCtx<'_, '_>,
    elements: &mut Vec<Element<'_>>,
    root_tailed: bool,
) -> bool {
    let mut index = 0;
    while index < elements.len() {
        let donation = foster_donation(elements, index);
        if let Element::List { items, .. } = &mut elements[index] {
            let mut last_open = false;
            let mut last_ptr = None;
            for item in items.iter_mut() {
                match item {
                    ListItem::Elements {
                        elements: item_elements,
                        ..
                    } => {
                        last_open = repair_block_vec(ctx, item_elements, root_tailed);
                        last_ptr = Some(item_elements.as_ptr() as usize);
                    }
                    ListItem::SubList { element } => {
                        repair_child_elements(ctx, element);
                    }
                }
            }
            if last_open && let Some(ptr) = last_ptr {
                ctx.absorbing.insert(ptr);
            }
        } else {
            repair_child_elements(ctx, &mut elements[index]);
        }
        if let Some((donated, run_start)) = donation
            && finish_foster_donation(&mut elements[index], &donated)
        {
            elements.drain(run_start..index);
            index = run_start;
        }
        index += 1;
    }

    let mut index = elements.len();
    while index > 0 {
        index -= 1;
        let is_heading = matches!(
            &elements[index],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(_))
        );
        let is_list = matches!(&elements[index], Element::List { .. });
        if is_heading {
            repair_heading_host(ctx, elements, index);
        } else if is_list {
            repair_list_host(ctx, elements, index);
        }
    }

    let mut index = elements.len();
    while index > 0 {
        index -= 1;
        if !matches!(&elements[index], Element::List { items, .. } if list_is_absorbing(items, ctx))
        {
            continue;
        }
        let rest: Vec<Element<'_>> = elements.drain(index + 1..).collect();
        if let Element::List {
            items,
            wikidot_unclosed,
            ..
        } = &mut elements[index]
        {
            if root_tailed {
                *wikidot_unclosed = true;
            }
            append_to_innermost(items, ctx, rest);
        }
    }

    root_tailed
        && matches!(
            elements.last(),
            Some(Element::List { items, .. }) if list_is_absorbing(items, ctx)
        )
}

fn repair_child_elements(ctx: &mut HostTableCtx<'_, '_>, element: &mut Element<'_>) {
    match element {
        Element::Container(container) => {
            repair_block_vec(ctx, container.elements_mut(), false);
        }
        Element::Table(table) => {
            for row in &mut table.rows {
                for cell in &mut row.cells {
                    repair_block_vec(ctx, &mut cell.elements, false);
                }
            }
        }
        Element::TabView(items) => {
            for item in items.iter_mut() {
                repair_block_vec(ctx, item.elements_mut(), false);
            }
        }
        Element::Anchor { elements, .. } => {
            repair_block_vec(ctx, elements, false);
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            repair_block_vec(ctx, elements, false);
        }
        Element::Collapsible(collapsible) => {
            repair_block_vec(ctx, &mut collapsible.elements, false);
        }
        Element::Include(include) => {
            repair_block_vec(ctx, &mut include.elements, false);
        }
        Element::WikidotBlockFrame(frame) => {
            repair_block_vec(ctx, &mut frame.children, false);
        }
        Element::List { items, .. } => {
            for item in items.iter_mut() {
                match item {
                    ListItem::Elements { elements, .. } => {
                        repair_block_vec(ctx, elements, false);
                    }
                    ListItem::SubList { element } => repair_child_elements(ctx, element),
                }
            }
        }
        Element::DefinitionList(items) => {
            for item in items.iter_mut() {
                repair_block_vec(ctx, &mut item.key_elements, false);
                repair_block_vec(ctx, &mut item.value_elements, false);
            }
        }
        Element::Partial(partial) => match partial {
            PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                repair_block_vec(ctx, elements, false);
            }
            PartialElement::ListItem(ListItem::SubList { element }) => {
                repair_child_elements(ctx, element);
            }
            PartialElement::TableRow(row) => {
                for cell in &mut row.cells {
                    repair_block_vec(ctx, &mut cell.elements, false);
                }
            }
            PartialElement::TableCell(cell) => {
                repair_block_vec(ctx, &mut cell.elements, false);
            }
            PartialElement::WikidotFoster(elements)
            | PartialElement::WikidotCollapsibleTail(elements) => {
                repair_block_vec(ctx, elements, false);
            }
            PartialElement::Tab(tab) => {
                repair_block_vec(ctx, &mut tab.elements, false);
            }
            PartialElement::RubyText(ruby_text) => {
                repair_block_vec(ctx, &mut ruby_text.elements, false);
            }
            _ => {}
        },
        _ => {}
    }
}

fn list_is_absorbing(items: &[ListItem<'_>], ctx: &HostTableCtx<'_, '_>) -> bool {
    items.iter().rev().find_map(|item| match item {
        ListItem::Elements { elements, .. } => {
            Some(ctx.absorbing.contains(&(elements.as_ptr() as usize)))
        }
        ListItem::SubList { .. } => None,
    }) == Some(true)
}

fn append_to_innermost<'t>(
    items: &mut [ListItem<'t>],
    ctx: &HostTableCtx<'_, '_>,
    rest: Vec<Element<'t>>,
) {
    let Some(position) = items
        .iter()
        .rposition(|item| matches!(item, ListItem::Elements { .. }))
    else {
        return;
    };
    let ListItem::Elements { elements, .. } = &mut items[position] else {
        return;
    };
    let descend = matches!(
        elements.last(),
        Some(Element::List { items: inner, .. }) if list_is_absorbing(inner, ctx)
    );
    if descend {
        if let Some(Element::List { items: inner, .. }) = elements.last_mut() {
            append_to_innermost(inner, ctx, rest);
        }
    } else {
        elements.extend(rest);
    }
}

fn elements_text(elements: &[Element<'_>]) -> Option<String> {
    let mut text = String::new();
    for element in elements {
        match element {
            Element::Text(piece) => text.push_str(piece),
            Element::LineBreak => text.push('\n'),
            _ => return None,
        }
    }
    Some(text)
}

fn cow_slice<'t>(text: &Cow<'t, str>, start: usize, end: usize) -> Cow<'t, str> {
    match text {
        Cow::Borrowed(s) => Cow::Borrowed(&s[start..end]),
        Cow::Owned(s) => Cow::Owned(s[start..end].to_owned()),
    }
}

fn split_elements_at(
    elements: Vec<Element<'_>>,
    offset: usize,
) -> (Vec<Element<'_>>, Vec<Element<'_>>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut position = 0;
    let mut rest = false;
    for element in elements {
        if rest {
            right.push(element);
            continue;
        }
        match &element {
            Element::Text(text) => {
                let length = text.len();
                if position + length <= offset {
                    left.push(element);
                    position += length;
                } else if position >= offset {
                    right.push(element);
                    rest = true;
                } else {
                    let cut = offset - position;
                    left.push(Element::Text(cow_slice(text, 0, cut)));
                    right.push(Element::Text(cow_slice(text, cut, length)));
                    rest = true;
                }
            }
            Element::LineBreak => {
                if position < offset {
                    left.push(element);
                } else {
                    right.push(element);
                    rest = true;
                }
                position += 1;
            }
            _ => {
                right.push(element);
                rest = true;
            }
        }
    }
    (left, right)
}

fn match_tag_end(text: &str, position: usize, names: &[&str]) -> Option<usize> {
    let bytes = text.as_bytes();
    if !text[position..].starts_with("[[") {
        return None;
    }
    let rest = &text[position + 2..];
    for name in names {
        if rest.len() < name.len() || !rest[..name.len()].eq_ignore_ascii_case(name) {
            continue;
        }
        let after = position + 2 + name.len();
        match bytes.get(after) {
            Some(b']') | Some(b' ') | Some(b'\t') | Some(b'\n') => {}
            _ => continue,
        }
        let close = text[after..].find("]]")? + after;
        return Some(close + 2);
    }
    None
}

fn skip_inline_spaces(text: &str, mut position: usize) -> usize {
    while matches!(text.as_bytes().get(position), Some(b' ') | Some(b'\t')) {
        position += 1;
    }
    position
}

fn host_open_end(text: &str) -> Option<usize> {
    let mut position = match_tag_end(text, 0, &["table"])?;
    position = skip_inline_spaces(text, position);
    position = match_tag_end(text, position, &["row"])?;
    position = skip_inline_spaces(text, position);
    match_tag_end(text, position, &["hcell", "cell"])
}

fn table_open_starts(text: &str) -> Vec<usize> {
    text.to_ascii_lowercase()
        .match_indices("[[table")
        .map(|(index, _)| index)
        .collect()
}

struct HostRegion {
    assembled: String,
    end: usize,
    body_start: usize,
    host_len: usize,
    consumed: Vec<usize>,
    last_local_end: usize,
    last_chunk_start: usize,
    last_chunk_paragraph: bool,
}

fn find_host_region(
    elements: &[Element<'_>],
    host_index: usize,
    host_text: &str,
    region_start: usize,
) -> Option<HostRegion> {
    let mut assembled = String::from(&host_text[region_start..]);
    let host_len = assembled.len();
    let mut consumed = Vec::new();
    let mut last_chunk: Option<(usize, bool, usize)> = None;
    let mut cursor = host_index + 1;
    loop {
        let mut memo = super::wikidot_scan::TableScanMemo::default();
        if let Some(matched) =
            super::wikidot_scan::scan_table_block(&assembled, 0, &mut memo)
        {
            if matched.end <= host_len {
                return None;
            }
            let (chunk_start, chunk_paragraph, base) = last_chunk?;
            return Some(HostRegion {
                end: matched.end,
                body_start: matched.body_start,
                host_len,
                consumed,
                last_local_end: matched.end - base,
                last_chunk_start: chunk_start,
                last_chunk_paragraph: chunk_paragraph,
                assembled,
            });
        }
        let sibling = elements.get(cursor)?;
        match sibling {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let text = paragraph(sibling)?;
                let base = assembled.len() + 1;
                assembled.push('\n');
                assembled.push_str(&text);
                last_chunk = Some((cursor, true, base));
                consumed.push(cursor);
                cursor += 1;
            }
            Element::Text(_) | Element::LineBreak => {
                let chunk_start = cursor;
                let mut text = String::new();
                while let Some(element) = elements.get(cursor) {
                    match element {
                        Element::Text(piece) => text.push_str(piece),
                        Element::LineBreak => text.push('\n'),
                        _ => break,
                    }
                    consumed.push(cursor);
                    cursor += 1;
                }
                let base = assembled.len() + 1;
                assembled.push('\n');
                assembled.push_str(&text);
                last_chunk = Some((chunk_start, false, base));
            }
            _ => return None,
        }
    }
}

const HOST_REGION_STATEFUL_TAGS: &[&str] = &[
    "footnote",
    "footnoteblock",
    "bibcite",
    "bibitem",
    "bibliography",
    "module",
    "include",
    "gallery",
    "toc",
    "tabview",
    "tab",
    "equation",
    "eref",
    "math",
    "form",
    "iftags",
    "div",
    "collapsible",
    "note",
    "ul",
    "ol",
    "li",
    "code",
    "html",
    "raw",
];

fn region_is_clean(region: &str) -> bool {
    let lower = region.to_ascii_lowercase();
    if lower.match_indices("[[table").nth(1).is_some() {
        return false;
    }
    for tag in HOST_REGION_STATEFUL_TAGS {
        for prefix in ["[[", "[[/"] {
            let pattern = format!("{prefix}{tag}");
            let mut start = 0;
            while let Some(relative) = lower[start..].find(&pattern) {
                let after = start + relative + pattern.len();
                match lower.as_bytes().get(after) {
                    Some(b']') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'/')
                    | Some(b'_') => return false,
                    _ => start = after,
                }
            }
        }
    }
    for line in region.lines().skip(1) {
        if line.starts_with("* ") || line.starts_with("# ") || line.starts_with("> ") {
            return false;
        }
        if let Some(rest) = line.strip_prefix('+')
            && (rest.is_empty() || rest.starts_with([' ', '+', '*']))
        {
            return false;
        }
    }
    true
}

fn build_fragment_table(
    ctx: &HostTableCtx<'_, '_>,
    source: String,
) -> Option<Table<'static>> {
    let tokenization = crate::tokenize(&source);
    let (tree, _) = super::parse(&tokenization, ctx.page_info, ctx.settings).into();
    let mut found = None;
    for element in &tree.elements {
        if element.is_whitespace() {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(element.to_owned());
    }
    match found {
        Some(Element::Table(table)) => Some(*table),
        _ => None,
    }
}

fn remainder_elements<'t>(
    elements: &[Element<'t>],
    region: &HostRegion,
) -> Option<Option<(Vec<Element<'t>>, bool)>> {
    let chunk: Vec<Element<'t>> = if region.last_chunk_paragraph {
        let Element::Container(container) = &elements[region.last_chunk_start] else {
            return None;
        };
        if container.ctype() != ContainerType::Paragraph {
            return None;
        }
        container.elements().to_vec()
    } else {
        let last = *region.consumed.last()?;
        elements[region.last_chunk_start..=last].to_vec()
    };
    let (_, right) = split_elements_at(chunk, region.last_local_end);
    let right = trim_element_edges(right);
    let text = elements_text(&right)?;
    Some((!text.trim().is_empty()).then_some((right, region.last_chunk_paragraph)))
}

fn region_is_repairable(region: &HostRegion) -> bool {
    region.host_len >= region.body_start
        && region_is_clean(&region.assembled[..region.end])
}

fn region_before(region: &HostRegion) -> &str {
    &region.assembled[region.body_start..region.host_len]
}

fn heading_is_removable(container: &Container<'_>) -> bool {
    let ContainerType::Header(heading) = container.ctype() else {
        return false;
    };
    !heading.has_toc
        && !container.attributes().get().contains_key("id")
        && !container
            .attributes()
            .get()
            .contains_key(WIKIDOT_HEADING_REOPEN_MARKER)
        && !container
            .attributes()
            .get()
            .contains_key(WIKIDOT_HEADING_BARRIER_MARKER)
}

fn span_element<'t>(elements: Vec<Element<'t>>) -> Element<'t> {
    Element::Container(Box::new(Container::new(
        ContainerType::Span,
        elements,
        AttributeMap::new(),
    )))
}

fn finish_within_line_heading<'t>(
    elements: &mut Vec<Element<'t>>,
    index: usize,
    removable: bool,
    before: Vec<Element<'t>>,
    table: Table<'t>,
    after: Vec<Element<'t>>,
) -> bool {
    let before_blank = before.iter().all(|element| element.is_whitespace());
    let insert_at = if before_blank && removable {
        elements.remove(index);
        index
    } else {
        if let Element::Container(container) = &mut elements[index] {
            *container.elements_mut() = before;
        }
        index + 1
    };
    let mut insertion = vec![Element::Table(Box::new(table))];
    if !after.is_empty() {
        insertion.push(span_element(after));
    }
    elements.splice(insert_at..insert_at, insertion);
    true
}

fn repair_heading_within_line(
    ctx: &mut HostTableCtx<'_, '_>,
    elements: &mut Vec<Element<'_>>,
    index: usize,
) -> bool {
    let Element::Container(container) = &elements[index] else {
        return false;
    };
    if !matches!(container.ctype(), ContainerType::Header(_)) {
        return false;
    }
    let removable = heading_is_removable(container);
    let children = container.elements().to_vec();
    if let Some(table_index) = children
        .iter()
        .position(|element| matches!(element, Element::Table(_)))
    {
        let mut before: Vec<Element<'_>> = children[..table_index].to_vec();
        let after: Vec<Element<'_>> = children[table_index + 1..].to_vec();
        let Element::Table(table) = children[table_index].clone() else {
            return false;
        };
        trim_trailing_whitespace(&mut before);
        let after = trim_element_edges(after);
        return finish_within_line_heading(
            elements, index, removable, before, *table, after,
        );
    }
    let mut run_len = 0;
    let mut run_text = String::new();
    for child in &children {
        match child {
            Element::Text(text) => {
                run_text.push_str(text);
                run_len += 1;
            }
            Element::LineBreak => {
                run_text.push('\n');
                run_len += 1;
            }
            _ => break,
        }
    }
    if run_text.is_empty() {
        return false;
    }
    let mut run_spans: Vec<(usize, usize)> = Vec::new();
    {
        let mut position = 0;
        for child in &children[..run_len] {
            let length = match child {
                Element::Text(text) => text.len(),
                Element::LineBreak => 1,
                _ => 0,
            };
            run_spans.push((position, position + length));
            position += length;
        }
    }
    for region_start in table_open_starts(&run_text) {
        if host_open_end(&run_text[region_start..]).is_none() {
            continue;
        }
        let mut memo = super::wikidot_scan::TableScanMemo::default();
        let Some(matched) =
            super::wikidot_scan::scan_table_block(&run_text, region_start, &mut memo)
        else {
            continue;
        };
        if run_spans
            .iter()
            .any(|&(start, end)| start <= region_start && matched.end <= end)
        {
            continue;
        }
        let region_text = &run_text[region_start..matched.end];
        if region_text.contains('\n') || !region_is_clean(region_text) {
            continue;
        }
        let Some(table) = build_fragment_table(ctx, region_text.to_owned()) else {
            continue;
        };
        let (mut before, rest) =
            split_elements_at(children[..run_len].to_vec(), region_start);
        let (_, mut after) = split_elements_at(rest, matched.end - region_start);
        after.extend_from_slice(&children[run_len..]);
        trim_trailing_whitespace(&mut before);
        let after = trim_element_edges(after);
        return finish_within_line_heading(
            elements, index, removable, before, table, after,
        );
    }
    false
}

fn repair_heading_host(
    ctx: &mut HostTableCtx<'_, '_>,
    elements: &mut Vec<Element<'_>>,
    index: usize,
) -> bool {
    let is_header = matches!(
        &elements[index],
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Header(_))
    );
    if !is_header {
        return false;
    }
    if repair_heading_within_line(ctx, elements, index) {
        return true;
    }
    let Element::Container(container) = &elements[index] else {
        return false;
    };
    let removable = heading_is_removable(container);
    let host_elements = container.elements().to_vec();
    let Some(host_text) = elements_text(&host_elements) else {
        return false;
    };
    for region_start in table_open_starts(&host_text) {
        if host_open_end(&host_text[region_start..]).is_none() {
            continue;
        }
        let Some(region) = find_host_region(elements, index, &host_text, region_start)
        else {
            continue;
        };
        if !region_is_repairable(&region) {
            continue;
        }
        let Some(remainder) = remainder_elements(elements, &region) else {
            continue;
        };
        let mut fragment = String::with_capacity(region.end + 2);
        fragment.push_str(&region.assembled[..region.host_len]);
        fragment.push_str("\n\n");
        fragment.push_str(&region.assembled[region.host_len..region.end]);
        let Some(mut table) = build_fragment_table(ctx, fragment) else {
            continue;
        };
        let before_cell = region_before(&region);
        if !before_cell.trim().is_empty() {
            let Some(first_cell) =
                table.rows.first_mut().and_then(|row| row.cells.first_mut())
            else {
                continue;
            };
            let unwrapped = match first_cell.elements.first_mut() {
                Some(Element::Container(paragraph))
                    if paragraph.ctype() == ContainerType::Paragraph
                        && elements_text(paragraph.elements())
                            .is_some_and(|text| text == before_cell.trim_end()) =>
                {
                    let children = std::mem::take(paragraph.elements_mut());
                    Some(children)
                }
                _ => None,
            };
            let Some(children) = unwrapped else {
                continue;
            };
            first_cell.elements.splice(0..1, children);
        }
        let (mut before, _) = split_elements_at(host_elements.clone(), region_start);
        trim_trailing_whitespace(&mut before);
        let before_blank =
            elements_text(&before).is_some_and(|text| text.trim().is_empty());
        for sibling in region.consumed.iter().rev() {
            elements.remove(*sibling);
        }
        let insert_at = if before_blank && removable {
            elements.remove(index);
            index
        } else {
            if let Element::Container(container) = &mut elements[index] {
                *container.elements_mut() =
                    if before_blank { Vec::new() } else { before };
            }
            index + 1
        };
        let mut insertion = vec![Element::Table(Box::new(table))];
        if let Some((right, wrap)) = remainder {
            if wrap {
                insertion.push(paragraph_element(right));
            } else {
                insertion.extend(right);
            }
        }
        elements.splice(insert_at..insert_at, insertion);
        return true;
    }
    false
}

fn repair_list_host(
    ctx: &mut HostTableCtx<'_, '_>,
    elements: &mut Vec<Element<'_>>,
    index: usize,
) -> bool {
    let Element::List { items, .. } = &elements[index] else {
        return false;
    };
    let Some(item_position) = items
        .iter()
        .rposition(|item| matches!(item, ListItem::Elements { .. }))
    else {
        return false;
    };
    let ListItem::Elements {
        elements: item_elements,
        ..
    } = &items[item_position]
    else {
        return false;
    };
    let host_elements = item_elements.clone();
    let Some(host_text) = elements_text(&host_elements) else {
        return false;
    };
    for region_start in table_open_starts(&host_text) {
        if host_open_end(&host_text[region_start..]).is_none() {
            continue;
        }
        let Some(region) = find_host_region(elements, index, &host_text, region_start)
        else {
            continue;
        };
        if !region_is_repairable(&region) {
            continue;
        }
        let Some(remainder) = remainder_elements(elements, &region) else {
            continue;
        };
        let fragment = region.assembled[..region.end].to_owned();
        let Some(mut table) = build_fragment_table(ctx, fragment) else {
            continue;
        };
        let Some(first_cell) =
            table.rows.first_mut().and_then(|row| row.cells.first_mut())
        else {
            continue;
        };
        let before_cell = region_before(&region);
        let hoisted = if before_cell.trim().is_empty() {
            hoist_cell_elements(std::mem::take(&mut first_cell.elements))
        } else {
            let cell_elements = std::mem::take(&mut first_cell.elements);
            if before_cell.trim_start() != before_cell
                || !cell_elements
                    .iter()
                    .all(|e| matches!(e, Element::Text(_) | Element::LineBreak))
            {
                continue;
            }
            let (kept, mut after) = split_elements_at(cell_elements, before_cell.len());
            if elements_text(&kept).is_none_or(|text| text != before_cell) {
                continue;
            }
            if matches!(after.first(), Some(Element::LineBreak)) {
                after.remove(0);
            }
            first_cell.elements = kept;
            hoist_cell_elements(after)
        };
        let (mut before, _) = split_elements_at(*host_elements.clone(), region_start);
        trim_trailing_whitespace(&mut before);
        let Element::List { items, .. } = &mut elements[index] else {
            return false;
        };
        let ListItem::Elements {
            elements: item_elements,
            ..
        } = &mut items[item_position]
        else {
            return false;
        };
        let mut rebuilt = before;
        rebuilt.extend(hoisted);
        rebuilt.push(Element::Table(Box::new(table)));
        **item_elements = rebuilt;
        ctx.absorbing.insert(item_elements.as_ptr() as usize);
        for sibling in region.consumed.iter().rev() {
            elements.remove(*sibling);
        }
        if let Some((right, wrap)) = remainder {
            if wrap {
                elements.insert(index + 1, paragraph_element(right));
            } else {
                elements.splice(index + 1..index + 1, right);
            }
        }
        return true;
    }
    false
}

fn hoist_cell_elements(raw: Vec<Element<'static>>) -> Vec<Element<'static>> {
    let mut start = 0;
    let mut end = raw.len();
    while start < end && is_blank_element(&raw[start]) {
        start += 1;
    }
    while end > start && is_blank_element(&raw[end - 1]) {
        end -= 1;
    }
    let mut hoisted = Vec::new();
    let mut flat = Vec::new();
    for element in raw.into_iter().skip(start).take(end - start) {
        if matches!(&element, Element::Container(container) if container.ctype() == ContainerType::Paragraph)
        {
            if !flat.is_empty() {
                hoisted.push(paragraph_element(std::mem::take(&mut flat)));
            }
            hoisted.push(element);
        } else {
            flat.push(element);
        }
    }
    if !flat.is_empty() {
        hoisted.push(paragraph_element(flat));
    }
    hoisted
}

fn is_blank_element(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => text.trim().is_empty(),
        Element::LineBreak | Element::LineBreaks(_) => true,
        _ => false,
    }
}

fn trim_element_edges(mut elements: Vec<Element<'_>>) -> Vec<Element<'_>> {
    while let Some(first) = elements.first() {
        match first {
            Element::Text(text) => {
                let trimmed = text.trim_start_matches([' ', '\t', '\n', '\r']);
                if trimmed.is_empty() {
                    elements.remove(0);
                } else if trimmed.len() == text.len() {
                    break;
                } else {
                    elements[0] = Element::Text(cow_slice(
                        text,
                        text.len() - trimmed.len(),
                        text.len(),
                    ));
                }
            }
            Element::LineBreak | Element::LineBreaks(_) => {
                elements.remove(0);
            }
            _ => break,
        }
    }
    trim_trailing_whitespace(&mut elements);
    elements
}

fn trim_trailing_whitespace(elements: &mut Vec<Element<'_>>) {
    while let Some(last) = elements.last() {
        match last {
            Element::Text(text) => {
                let trimmed = text.trim_end_matches([' ', '\t', '\n', '\r']);
                if trimmed.is_empty() {
                    elements.pop();
                } else if trimmed.len() == text.len() {
                    break;
                } else {
                    let last_index = elements.len() - 1;
                    elements[last_index] =
                        Element::Text(cow_slice(text, 0, trimmed.len()));
                }
            }
            Element::LineBreak | Element::LineBreaks(_) => {
                elements.pop();
            }
            _ => break,
        }
    }
}

fn paragraph_element<'t>(elements: Vec<Element<'t>>) -> Element<'t> {
    Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        elements,
        AttributeMap::new(),
    )))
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

#[cfg(all(test, feature = "html"))]
mod tests_extra;
