use crate::parsing::inline_scope::visit_children_mut;
use crate::tree::{
    AttributeMap, ContainerType, Element, WIKIDOT_HEADING_BARRIER_MARKER,
    WIKIDOT_HEADING_EMPTIED_MARKER, WIKIDOT_HEADING_REOPEN_MARKER,
};

pub(crate) fn normalize_wikidot_headings<'t>(elements: &mut Vec<Element<'t>>) {
    elements.retain_mut(|element| {
        if let Element::Container(container) = element
            && let ContainerType::Header(heading) = container.ctype()
            && !heading.has_toc
            && !container.attributes().get().contains_key("id")
            && !container
                .attributes()
                .get()
                .contains_key(WIKIDOT_HEADING_REOPEN_MARKER)
            && !container
                .attributes()
                .get()
                .contains_key(WIKIDOT_HEADING_BARRIER_MARKER)
            && !heading_is_spaced_allocation_remnant(container)
            && heading_elements_are_empty(container.elements())
        {
            return false;
        }
        visit_children_mut(element, &mut normalize_wikidot_headings);
        true
    });
}

/// A heading inside an inline size/span scope leaves the scope behind as
/// a break-only remnant before the heading when the body is gathered as
/// paragraphs. Live drops that remnant inside table cells (including
/// containers nested in the cell), exactly as it does in footnote
/// bodies, but keeps it inside list items, so the walk tracks both
/// contexts and only drops outside lists.
pub(crate) fn drop_table_cell_heading_split_remnants<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    drop_heading_split_remnants_in(elements, false, false);
}

fn drop_heading_split_remnants_in<'t>(
    elements: &mut Vec<Element<'t>>,
    in_cell: bool,
    in_list: bool,
) {
    if in_cell && !in_list {
        let mut index = 0;
        while index + 1 < elements.len() {
            crate::work::record_work(1);
            if heading_split_remnant(&elements[index], &elements[index + 1]) {
                elements.remove(index);
            } else {
                index += 1;
            }
        }
    }
    for element in elements.iter_mut() {
        crate::work::record_work(1);
        drop_heading_split_remnants_in_element(element, in_cell, in_list);
    }
}

fn drop_heading_split_remnants_in_element<'t>(
    element: &mut Element<'t>,
    in_cell: bool,
    in_list: bool,
) {
    match element {
        Element::Table(table) => {
            for row in &mut table.rows {
                for cell in &mut row.cells {
                    drop_heading_split_remnants_in(&mut cell.elements, true, false);
                }
            }
        }
        Element::List { items, .. } => {
            for item in items.iter_mut() {
                match item {
                    crate::tree::ListItem::Elements { elements, .. } => {
                        drop_heading_split_remnants_in(elements, in_cell, true);
                    }
                    crate::tree::ListItem::SubList { element } => {
                        drop_heading_split_remnants_in_element(element, in_cell, true);
                    }
                }
            }
        }
        Element::Container(container) => {
            drop_heading_split_remnants_in(container.elements_mut(), in_cell, in_list);
        }
        Element::Collapsible(collapsible) => {
            drop_heading_split_remnants_in(&mut collapsible.elements, in_cell, in_list);
        }
        Element::TabView(tabs) => {
            for tab in tabs.iter_mut() {
                drop_heading_split_remnants_in(tab.elements_mut(), in_cell, in_list);
            }
        }
        Element::Anchor { elements, .. } => {
            drop_heading_split_remnants_in(elements, in_cell, in_list);
        }
        Element::Color(color) => {
            drop_heading_split_remnants_in(&mut color.elements, in_cell, in_list);
        }
        Element::Include(include) => {
            drop_heading_split_remnants_in(&mut include.elements, in_cell, in_list);
        }
        Element::WikidotBlockFrame(frame) => {
            drop_heading_split_remnants_in(&mut frame.children, in_cell, in_list);
        }
        Element::DefinitionList(items) => {
            for item in items.iter_mut() {
                drop_heading_split_remnants_in(&mut item.key_elements, in_cell, true);
                drop_heading_split_remnants_in(&mut item.value_elements, in_cell, true);
            }
        }
        _ => {}
    }
}

fn heading_split_remnant(first: &Element<'_>, second: &Element<'_>) -> bool {
    let Element::Container(remnant) = first else {
        return false;
    };
    if !matches!(remnant.ctype(), ContainerType::Span | ContainerType::Size)
        || remnant.elements().is_empty()
        || !remnant
            .elements()
            .iter()
            .all(|element| matches!(element, Element::LineBreak))
    {
        return false;
    }
    let Element::Container(header) = second else {
        return false;
    };
    if !matches!(header.ctype(), ContainerType::Header(_)) {
        return false;
    }
    match header.elements().first() {
        Some(Element::Container(inner)) => {
            inner.ctype() == remnant.ctype() && inner.attributes() == remnant.attributes()
        }
        _ => false,
    }
}

/// A no-TOC heading whose body was a spaced empty-inline allocation
/// (REFCORR351 l11: `+* @<>@ @@@@`) keeps the allocation's separator as
/// its sole element after the units vanish; live keeps the heading with
/// an empty span inside, so the heading is not empty. Headings the
/// heading rule itself emptied carry the emptied marker and have no
/// elements, so they still read as empty.
fn heading_is_spaced_allocation_remnant(container: &crate::tree::Container<'_>) -> bool {
    !container
        .attributes()
        .get()
        .contains_key(WIKIDOT_HEADING_EMPTIED_MARKER)
        && matches!(
            container.elements(),
            [Element::Text(text)]
                if !text.is_empty()
                    && text.bytes().all(|b| matches!(b, b' ' | b'\t'))
        )
}

fn heading_elements_are_empty(elements: &[Element<'_>]) -> bool {
    elements.iter().all(|element| match element {
        Element::Text(text) | Element::Raw(text) => text
            .chars()
            .all(|character| character.is_ascii_whitespace()),
        Element::Container(container) => {
            !has_tidy_anchor_attribute(container.attributes())
                && heading_elements_are_empty(container.elements())
        }
        Element::LineBreak => true,
        Element::Partial(partial) if partial.is_inline_format_control() => true,
        _ => false,
    })
}

fn has_tidy_anchor_attribute(attributes: &AttributeMap<'_>) -> bool {
    ["id", "name"].iter().any(|key| {
        attributes
            .get()
            .get(key)
            .is_some_and(|value| !value.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{
        AttributeMap, Container, Element, Heading, HeadingLevel, IncludeElement,
        InlineFormatKind, PartialElement, Table, TableCell, TableRow, TableType,
    };

    fn heading<'t>(
        level: HeadingLevel,
        has_toc: bool,
        elements: Vec<Element<'t>>,
    ) -> Element<'t> {
        Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading { level, has_toc }),
            elements,
            AttributeMap::new(),
        )))
    }

    fn span<'t>(elements: Vec<Element<'t>>, attributes: AttributeMap<'t>) -> Element<'t> {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            elements,
            attributes,
        )))
    }

    #[cfg(feature = "html")]
    fn render_wikidot(source: &str) -> String {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::render::Render;
        use crate::render::html::HtmlRender;
        use crate::settings::{WikitextMode, WikitextSettings};

        let mut text = source.to_string();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &info, &settings).into();
        HtmlRender.render(&tree, &info, &settings).body
    }

    #[test]
    #[cfg(feature = "html")]
    fn table_cell_heading_split_remnant_is_dropped_but_list_item_keeps_it() {
        assert_eq!(
            render_wikidot(
                "[[table]]\n[[row]]\n[[cell]]\n[[size 90%]]\n+ Heading one\n[[/size]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            ),
            "<table>\n<tr>\n<td><h1 id=\"toc0\"><span style=\"font-size:90%;\"><span>Heading one</span></span></h1></td>\n</tr>\n</table>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]\n[[size 90%]]\n+ Heading one\n[[/size]]\n[[/li]]\n[[/ul]]",
            ),
            "<ul>\n<li><span style=\"font-size:90%;\"><br />\n<br /></span><h1 id=\"toc0\"><span style=\"font-size:90%;\"><span>Heading one</span></span></h1><br /></li>\n</ul><br />\n",
        );
    }

    #[test]
    fn empty_wikidot_no_toc_headings_are_removed_after_inline_normalization() {
        let mut elements = vec![
            heading(
                HeadingLevel::One,
                false,
                vec![span(Vec::new(), AttributeMap::new())],
            ),
            heading(HeadingLevel::Two, true, Vec::new()),
        ];

        normalize_wikidot_headings(&mut elements);

        assert_eq!(elements.len(), 1);
        assert!(matches!(
            &elements[0],
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Header(Heading { has_toc: true, .. })
                )
        ));
    }

    #[test]
    fn tidy_visible_no_toc_headings_survive_normalization() {
        let mut anchored = AttributeMap::new();
        anchored.insert("id", cow!("anchored"));
        let mut classed = AttributeMap::new();
        classed.insert("class", cow!("styled"));

        let mut elements = vec![
            heading(
                HeadingLevel::One,
                false,
                vec![Element::Text(cow!("\u{a0}"))],
            ),
            heading(
                HeadingLevel::Two,
                false,
                vec![Element::Text(cow!("\u{2003}\u{2003}"))],
            ),
            heading(HeadingLevel::Three, false, vec![span(Vec::new(), anchored)]),
            heading(HeadingLevel::Four, false, vec![span(Vec::new(), classed)]),
            heading(
                HeadingLevel::Five,
                false,
                vec![Element::Text(cow!(" ")), Element::Text(cow!("\u{00a0}"))],
            ),
        ];

        normalize_wikidot_headings(&mut elements);

        assert_eq!(elements.len(), 4);
        assert!(matches!(
            &elements[0],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::One, .. }))
        ));
        assert!(matches!(
            &elements[1],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::Two, .. }))
        ));
        assert!(matches!(
            &elements[2],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::Three, .. }))
        ));
        assert!(matches!(
            &elements[3],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::Five, .. }))
        ));
    }
    #[test]
    fn heading_empty_helpers_cover_break_and_control_elements() {
        let mut elements = vec![
            heading(HeadingLevel::One, false, vec![Element::LineBreak]),
            heading(
                HeadingLevel::Two,
                false,
                vec![Element::Partial(PartialElement::InlineFormatOpen(
                    InlineFormatKind::Bold,
                ))],
            ),
            heading(HeadingLevel::Three, false, vec![Element::Text(cow!("x"))]),
        ];
        normalize_wikidot_headings(&mut elements);
        assert_eq!(elements.len(), 1);
        assert!(matches!(
            &elements[0],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::Three, .. }))
        ));
    }

    #[test]
    fn table_cell_heading_remnants_are_removed_through_includes() {
        let attributes = AttributeMap::new();
        let include = Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: crate::tree::VariableMap::new(),
            location: crate::data::PageRef::page_only("included"),
            elements: vec![
                span(vec![Element::LineBreak], attributes.clone()),
                heading(
                    HeadingLevel::One,
                    true,
                    vec![span(vec![Element::Text(cow!("title"))], attributes)],
                ),
            ],
        }));
        let mut elements = vec![Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: vec![TableRow {
                attributes: AttributeMap::new(),
                cells: vec![TableCell {
                    header: false,
                    column_span: std::num::NonZeroU32::MIN,
                    align: None,
                    attributes: AttributeMap::new(),
                    elements: vec![Element::Text(cow!("before")), include],
                }],
            }],
        }))];
        elements.insert(0, Element::Text(cow!("before")));

        drop_table_cell_heading_split_remnants(&mut elements);

        let table = elements
            .iter()
            .find_map(|element| match element {
                Element::Table(table) => Some(table),
                _ => None,
            })
            .expect("table remains the outer element");
        let include = table.rows[0].cells[0]
            .elements
            .iter()
            .find_map(|element| match element {
                Element::Include(include) => Some(include),
                _ => None,
            })
            .expect("include remains in the table cell");
        assert!(matches!(
            include.elements.as_slice(),
            [Element::Container(container)] if matches!(container.ctype(), ContainerType::Header(_))
        ));
    }

    #[test]
    fn heading_split_remnant_requires_a_matching_reopened_inline_scope() {
        let attributes = AttributeMap::new();
        let remnant = span(vec![Element::LineBreak], attributes.clone());
        let matching_header = heading(
            HeadingLevel::One,
            true,
            vec![span(vec![Element::Text(cow!("title"))], attributes.clone())],
        );
        assert!(!heading_split_remnant(
            &Element::Text(cow!("not a remnant")),
            &matching_header
        ));
        assert!(!heading_split_remnant(
            &span(vec![Element::Text(cow!("content"))], attributes.clone()),
            &matching_header
        ));
        assert!(!heading_split_remnant(
            &span(Vec::new(), attributes.clone()),
            &matching_header
        ));
        assert!(!heading_split_remnant(
            &remnant,
            &Element::Text(cow!("not a heading"))
        ));
        assert!(!heading_split_remnant(
            &remnant,
            &span(
                vec![Element::Text(cow!("not a heading"))],
                attributes.clone()
            )
        ));
        assert!(!heading_split_remnant(
            &remnant,
            &heading(HeadingLevel::One, true, Vec::new())
        ));
        assert!(!heading_split_remnant(
            &remnant,
            &heading(
                HeadingLevel::One,
                true,
                vec![Element::Text(cow!("not an inline scope"))]
            )
        ));

        let mut different_attributes = AttributeMap::new();
        different_attributes.insert("class", cow!("different"));
        assert!(!heading_split_remnant(
            &remnant,
            &heading(
                HeadingLevel::One,
                true,
                vec![span(
                    vec![Element::Text(cow!("title"))],
                    different_attributes
                )]
            )
        ));

        assert!(heading_split_remnant(&remnant, &matching_header));
    }
}
