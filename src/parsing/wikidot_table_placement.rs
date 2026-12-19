use crate::tree::{
    AttributeMap, Container, ContainerType, Element, Table, TableCell, TableRow,
    TableType,
};
use std::borrow::Cow;
use std::num::NonZeroU32;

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
    let body = text
        .strip_prefix("[[table]]\n[[row]]\n[[cell]]")?
        .strip_suffix("[[/cell]]")?;
    (!body.is_empty() && !body.contains(['\n', '[', ']'])).then_some(body)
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

fn table<'t>(rows: Vec<TableRow<'t>>) -> Element<'t> {
    Element::Table(Table {
        table_type: TableType::Advanced,
        attributes: AttributeMap::new(),
        rows,
    })
}

fn quoted_table<'t>(children: &[Element<'t>]) -> Option<(Element<'t>, bool)> {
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
    let value = literal_cell(body)?;
    Some((
        table(vec![row(cell(vec![Element::Text(Cow::Owned(
            value.to_owned(),
        ))]))]),
        row_closed,
    ))
}

fn wrap_cell_text(cell: &mut TableCell<'_>) {
    cell.elements = vec![Element::Container(Container::new(
        ContainerType::Paragraph,
        std::mem::take(&mut cell.elements),
        AttributeMap::new(),
    ))];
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

fn split_literal(children: &mut Vec<Element<'_>>) -> Option<()> {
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
    if quote.ctype() != ContainerType::Blockquote
        || paragraph(head)? != "[[table]]\n[[row]]\n[[cell]]"
        || paragraph(tail)? != "[[/cell]]\n[[/row]]\n[[/table]]"
    {
        return None;
    }
    let text = paragraph(nested)?;
    let value = literal_cell(text.strip_suffix("\n[[/row]]\n[[/table]]")?)?;
    let mut second = cell(vec![Element::Text(Cow::Owned(value.to_owned()))]);
    wrap_cell_text(&mut second);
    let list = children.remove(3);
    let quote = children.remove(1);
    let first = cell(vec![quote, Element::Text(Cow::Borrowed("[[table]]"))]);
    *children = vec![table(vec![row(first), row(second)]), list];
    Some(())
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
            } else if let Some((_, _, row_closed)) = &pending
                && (split_nested(children, *row_closed).is_some()
                    || (*row_closed && split_literal(children).is_some()))
            {
                let (index, table, _) = pending.take().expect("quoted table pending");
                let siblings = elements.split_off(index + 1);
                let host = block(&mut elements[index]).expect("quoted table host");
                let tail = host.pop().expect("table closers");
                if let Element::Container(quote) = &mut host[0] {
                    let body = quote.elements_mut();
                    body.clear();
                    body.extend([Element::LineBreak, tail]);
                    body.extend(siblings);
                    body.extend([element, table]);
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

#[cfg(test)]
const CAP3215_A1_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> lead\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]";

#[cfg(test)]
const CAP3215_A3_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\ntail\n[[/div]]";

#[cfg(test)]
const CAP3215_B1_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n> [[/row]]\n[[/table]]\n[[/div]]\n\n[[div class=\"case-p30_nested_tadv_with_bq_and_list_in_cell\"]]\n[[table]]\n[[row]]\n[[cell]]\n> q\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n* li1\n[[/cell]]\n[[/row]]\n[[row]]\n[[cell]]r2[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]";

#[cfg(test)]
const CAP3215_C1_SOURCE: &str = "[[div class=\"case-p09_tadv_in_blockquote_prefixed\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n> [[cell]]B[[/cell]]\n> [[/row]]\n> [[/table]]\n[[/div]]\n\n[[div class=\"case-p30_nested_tadv_with_bq_and_list_in_cell\"]]\n[[table]]\n[[row]]\n[[cell]]\n> q\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n* li1\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]";

#[cfg(test)]
const CAP3215_D1_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n> [[/row]]\nmid\n[[/table]]\n[[/div]]";

#[cfg(test)]
const CAP3215_D2_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n> [[/row]]\n[[/table]] tail\n[[/div]]";

#[cfg(test)]
const CAP3215_E1_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]\n\n[[div class=\"case-p10b_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]";

#[cfg(test)]
const CAP3215_A3_LIVE_HTML: &str = "<div class=\"case-p10_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]</p>\n</blockquote>\n<p>[[/row]]<br />\n[[/table]]<br />\ntail</p>\n</div>";

#[cfg(test)]
const CAP3215_D1_LIVE_HTML: &str = "<div class=\"case-p10_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/row]]</p>\n</blockquote>\n<p>mid<br />\n[[/table]]</p>\n</div>";

#[cfg(test)]
const CAP3215_D2_LIVE_HTML: &str = "<div class=\"case-p10_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/row]]</p>\n</blockquote>\n<p>[[/table]] tail</p>\n</div>";

#[cfg(test)]
const CAP3215_E1_LIVE_HTML: &str = "<div class=\"case-p10_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]</p>\n</blockquote>\n<p>[[/row]]<br />\n[[/table]]</p>\n</div>\n<div class=\"case-p10b_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]</p>\n</blockquote>\n<p>[[/row]]<br />\n[[/table]]</p>\n</div>";

#[cfg(test)]
fn with_parsed_wikidot<R>(
    source: &str,
    check: impl FnOnce(&mut Vec<Element<'_>>) -> R,
) -> R {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    let mut source = source.to_owned();
    crate::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokens = crate::tokenize(&source);
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let (mut tree, _) = crate::parsing::parse_for_test(&tokens, &page, &settings).into();
    check(&mut tree.elements)
}

#[cfg(test)]
fn render_wikidot(source: &str) -> String {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let mut source = source.to_owned();
    crate::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokens = crate::tokenize(&source);
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let (tree, _) = crate::parsing::parse_for_test(&tokens, &page, &settings).into();
    HtmlRender.render(&tree, &page, &settings).body
}

#[cfg(test)]
fn without_newlines(text: &str) -> String {
    text.replace('\n', "")
}

#[cfg(test)]
fn nth_block<'a, 't>(
    elements: &'a mut [Element<'t>],
    index: usize,
) -> &'a mut Vec<Element<'t>> {
    elements
        .iter_mut()
        .filter_map(|element| block(element))
        .nth(index)
        .expect("block element")
}

#[test]
fn cap3215_a3_texttail_quoted_table_rejected() {
    let rendered = render_wikidot(CAP3215_A3_SOURCE);
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(CAP3215_A3_LIVE_HTML),
    );
    with_parsed_wikidot(CAP3215_A3_SOURCE, |elements| {
        let children = nth_block(elements, 0);
        assert!(quoted_table(children.as_slice()).is_none());
    });
}

#[test]
fn cap3215_d1_mid_text_quoted_table_rejected() {
    let rendered = render_wikidot(CAP3215_D1_SOURCE);
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(CAP3215_D1_LIVE_HTML),
    );
    with_parsed_wikidot(CAP3215_D1_SOURCE, |elements| {
        let children = nth_block(elements, 0);
        assert!(quoted_table(children.as_slice()).is_none());
    });
}

#[test]
fn cap3215_d2_table_close_with_tail_quoted_table_rejected() {
    let rendered = render_wikidot(CAP3215_D2_SOURCE);
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(CAP3215_D2_LIVE_HTML),
    );
    with_parsed_wikidot(CAP3215_D2_SOURCE, |elements| {
        let children = nth_block(elements, 0);
        assert!(quoted_table(children.as_slice()).is_none());
    });
}

#[test]
fn cap3215_e1_second_quoted_table_becomes_pending() {
    let rendered = render_wikidot(CAP3215_E1_SOURCE);
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(CAP3215_E1_LIVE_HTML),
    );
    with_parsed_wikidot(CAP3215_E1_SOURCE, |elements| {
        let second = nth_block(elements, 1);
        assert!(quoted_table(second.as_slice()).is_some());
    });
}

#[test]
fn cap3215_b1_extra_outer_row_literal_frame_rejected() {
    let rendered = render_wikidot(CAP3215_B1_SOURCE);
    assert!(!rendered.contains("<table"));
    with_parsed_wikidot(CAP3215_B1_SOURCE, |elements| {
        let children = nth_block(elements, 1);
        assert!(split_literal(children).is_none());
    });
}

#[test]
fn cap3215_c1_row_closed_nested_split_pushes_row() {
    with_parsed_wikidot(CAP3215_C1_SOURCE, |elements| {
        let children = nth_block(elements, 1);
        assert!(split_nested(children, true).is_some());
        assert_eq!(children.len(), 2);
        assert!(matches!(children[1], Element::List { .. }));
        let Element::Table(outer) = &children[0] else {
            panic!("formed table");
        };
        assert_eq!(outer.rows.len(), 2);
        let first = &outer.rows[0].cells[0];
        assert_eq!(first.elements.len(), 2);
        assert!(
            matches!(&first.elements[1], Element::Text(text) if &**text == "[[table]]")
        );
        let second = &outer.rows[1].cells[0];
        let Element::Container(paragraph) = &second.elements[0] else {
            panic!("wrapped cell text");
        };
        assert!(
            matches!(&paragraph.elements()[0], Element::Text(text) if &**text == "inner")
        );
    });
}

#[test]
fn cap3215_b1_extra_outer_row_nested_split_rejected() {
    with_parsed_wikidot(CAP3215_C1_SOURCE, |elements| {
        let children = nth_block(elements, 1);
        let Element::Table(outer) = &mut children[0] else {
            panic!("formed table");
        };
        let extra = outer.rows[0].clone();
        outer.rows.push(extra);
        assert!(split_nested(children, false).is_none());
        assert_eq!(children.len(), 1);
        let Element::Table(outer) = &children[0] else {
            panic!("formed table");
        };
        assert_eq!(outer.rows.len(), 2);
    });
}

#[test]
fn cap3215_inner_table_extra_row_nested_split_rejected() {
    with_parsed_wikidot(CAP3215_C1_SOURCE, |elements| {
        let children = nth_block(elements, 1);
        let Element::Table(outer) = &mut children[0] else {
            panic!("formed table");
        };
        let Element::Table(inner) = &mut outer.rows[0].cells[0].elements[1] else {
            panic!("nested table");
        };
        let extra = inner.rows[0].clone();
        inner.rows.push(extra);
        assert!(split_nested(children, false).is_none());
    });
}

#[test]
fn cap3215_b2_inner_table_extra_cell_nested_split_rejected() {
    with_parsed_wikidot(CAP3215_C1_SOURCE, |elements| {
        let children = nth_block(elements, 1);
        let Element::Table(outer) = &mut children[0] else {
            panic!("formed table");
        };
        let Element::Table(inner) = &mut outer.rows[0].cells[0].elements[1] else {
            panic!("nested table");
        };
        let extra = inner.rows[0].cells[0].clone();
        inner.rows[0].cells.push(extra);
        assert!(split_nested(children, false).is_none());
    });
}

#[test]
fn cap3215_b3_inner_table_attribute_nested_split_rejected() {
    with_parsed_wikidot(CAP3215_C1_SOURCE, |elements| {
        let children = nth_block(elements, 1);
        let Element::Table(outer) = &mut children[0] else {
            panic!("formed table");
        };
        let Element::Table(inner) = &mut outer.rows[0].cells[0].elements[1] else {
            panic!("nested table");
        };
        inner.attributes.insert("class", Cow::Borrowed("q"));
        assert!(split_nested(children, false).is_none());
    });
}

#[test]
fn cap3215_c1_formed_table_literal_frame_rejected() {
    with_parsed_wikidot(CAP3215_C1_SOURCE, |elements| {
        let children = nth_block(elements, 1);
        assert!(split_literal(children).is_none());
    });
}

#[test]
fn cap3215_a1_quote_with_two_paragraphs_rejected() {
    with_parsed_wikidot(CAP3215_A1_SOURCE, |elements| {
        let children = nth_block(elements, 0);
        let head = match &children[0] {
            Element::Container(quote) => quote.elements()[0].clone(),
            _ => panic!("quote container"),
        };
        if let Element::Container(quote) = &mut children[0] {
            quote.elements_mut().push(head);
        }
        assert!(quoted_table(children.as_slice()).is_none());
    });
}

#[test]
fn cap3215_a1_quote_with_nonparagraph_child_rejected() {
    with_parsed_wikidot(CAP3215_A1_SOURCE, |elements| {
        let children = nth_block(elements, 0);
        let quote = children[0].clone();
        if let Element::Container(container) = &mut children[0] {
            *container.elements_mut() = vec![quote];
        }
        assert!(quoted_table(children.as_slice()).is_none());
    });
}
