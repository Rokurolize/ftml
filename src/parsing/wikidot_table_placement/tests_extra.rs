use super::tests::{
    projcov_ctx, projcov_para, projcov_settings, projcov_text, render_wikidot,
    without_newlines,
};
use super::*;
use crate::data::PageRef;
use crate::tree::{
    CollapsibleElement, ColorElement, DefinitionListItem, Heading, HeadingLevel,
    IncludeElement, ListType, RubyText, Tab, TabViewItem, WikidotBlockFrameElement,
};

#[test]
fn projcov_find_host_region_rejects_table_closed_in_host() {
    let elements = vec![projcov_para("host")];
    let host_text = "[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]";
    assert!(find_host_region(&elements, 0, host_text, 0).is_none());
    let unclosed = "[[table]][[row]][[cell]]b";
    assert!(find_host_region(&elements, 0, unclosed, 0).is_none());
    let with_sibling = vec![
        projcov_para("host"),
        projcov_para("[[/cell]][[/row]][[/table]] z"),
    ];
    let region = find_host_region(&with_sibling, 0, unclosed, 0)
        .expect("region across paragraph sibling");
    assert!(region.last_chunk_paragraph);
    let with_text_sibling = vec![
        projcov_para("host"),
        projcov_text("[[/cell]][[/row]][[/table]] z"),
    ];
    let region = find_host_region(&with_text_sibling, 0, unclosed, 0)
        .expect("region across text sibling");
    assert!(!region.last_chunk_paragraph);
    let with_block_sibling = vec![
        projcov_para("host"),
        Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            AttributeMap::new(),
        ))),
    ];
    assert!(find_host_region(&with_block_sibling, 0, unclosed, 0).is_none());
}

#[test]
fn projcov_repair_child_elements_recurses_through_containers() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let mut ctx = projcov_ctx(&page, &settings);
    let host = || {
        vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::One,
                    has_toc: false,
                }),
                vec![projcov_text("[[table]][[row]][[cell]]")],
                AttributeMap::new(),
            ))),
            projcov_para("b"),
            projcov_para("[[/cell]][[/row]][[/table]] z"),
        ]
    };
    let mut cases: Vec<Element<'static>> = vec![
        Element::TabView(vec![TabViewItem::Content(host())]),
        Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(host()),
        },
        Element::Color(Box::new(ColorElement {
            color: Cow::Borrowed("red"),
            background: false,
            elements: host(),
            attributes: AttributeMap::new(),
        })),
        Element::Collapsible(Box::new(CollapsibleElement {
            elements: host(),
            unfolded_tail_start: None,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: AttributeMap::new(),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: false,
            show_bottom: false,
        })),
        Element::Include(Box::new(IncludeElement {
            paragraph_safe: false,
            variables: Default::default(),
            location: PageRef::page_only("x"),
            elements: host(),
        })),
        Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
            attributes: AttributeMap::new(),
            children: host(),
            collapsible_link: None,
            omit_close: false,
            outer_close_eof: false,
        })),
        Element::DefinitionList(vec![DefinitionListItem {
            key_string: Cow::Borrowed("k"),
            key_elements: host(),
            value_elements: host(),
        }]),
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(host()),
        })),
        Element::Partial(PartialElement::ListItem(ListItem::SubList {
            element: Box::new(Element::Container(Box::new(Container::new(
                ContainerType::Div,
                host(),
                AttributeMap::new(),
            )))),
        })),
        Element::Partial(PartialElement::TableRow(Box::new(row(cell(host()))))),
        Element::Partial(PartialElement::TableCell(Box::new(cell(host())))),
        Element::Partial(PartialElement::WikidotFoster(Box::new(host()))),
        Element::Partial(PartialElement::WikidotCollapsibleTail(Box::new(host()))),
        Element::Partial(PartialElement::Tab(Box::new(Tab {
            label: Cow::Borrowed("t"),
            elements: host(),
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        }))),
        Element::Partial(PartialElement::RubyText(Box::new(RubyText {
            attributes: AttributeMap::new(),
            elements: host(),
        }))),
        Element::Partial(PartialElement::InlineColorClose),
        projcov_text("plain"),
    ];
    for element in &mut cases {
        repair_child_elements(&mut ctx, element);
    }
}

#[test]
fn projcov_host_table_heading_cell_text_before_break_unwraps() {
    let rendered =
        render_wikidot("+ [[table]][[row]][[cell]]b\nc[[/cell]][[/row]][[/table]]");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"></h1><table>\n<tr>\n<td>b<p>c</p></td>\n</tr>\n</table>"
        ),
    );
}

#[test]
fn projcov_host_table_heading_remainder_paragraph_wraps() {
    let rendered =
        render_wikidot("+ [[table]][[row]][[cell]]\nb\n\n[[/cell]][[/row]][[/table]] z");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"></h1><table>\n<tr>\n<td>\n<p>b</p>\n</td>\n</tr>\n</table><p>z</p>"
        ),
    );
}

#[test]
fn projcov_host_table_heading_unclean_regions_stay_literal() {
    for source in [
        "+ [[table]][[row]][[cell]]\n[[div]]x[[/div]]\n[[/cell]][[/row]][[/table]]",
        "+ [[table]][[row]][[cell]]\n* item\n[[/cell]][[/row]][[/table]]",
        "+ [[table]][[row]][[cell]]\n+ inner\n[[/cell]][[/row]][[/table]]",
        "+ [[table]][[row]][[cell]]\n**bold**\n[[/cell]][[/row]][[/table]] z",
        "+ [[table]][[row]][[cell]]\nb",
        "+ head [[table]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
    ] {
        let rendered = render_wikidot(source);
        assert!(
            rendered.contains("[[table]]"),
            "unclean region should stay literal: {source:?} -> {rendered}"
        );
    }
}

#[test]
fn projcov_host_table_heading_second_table_stays_literal() {
    let rendered = render_wikidot(
        "+ [[table]][[row]][[cell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
    );
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"><span>[[table]][[row]][[cell]]</span></h1><table>\n<tr>\n<td>inner</td>\n</tr>\n</table><p>[[/cell]][[/row]][[/table]]</p>"
        ),
    );
}

#[test]
fn projcov_host_table_list_remainder_and_head_text() {
    let rendered =
        render_wikidot("* [[table]][[row]][[cell]]\nb\n\n[[/cell]][[/row]][[/table]] z");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<ul>\n<li>\n<p>b</p>\n<table>\n<tr>\n<td></td>\n</tr>\n</table>\n<p>z</p>"
        ),
    );
    let rendered = render_wikidot(
        "* head [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z",
    );
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<ul>\n<li>head\n<p>b</p>\n<table>\n<tr>\n<td></td>\n</tr>\n</table>\n<p>z</p>"
        ),
    );
}

#[test]
fn projcov_host_table_list_cell_leading_space_stays_literal() {
    let rendered =
        render_wikidot("* [[table]][[row]][[cell]] b\nc[[/cell]][[/row]][[/table]]");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<ul>\n<li>[[table]][[row]][[cell]] b</li>\n</ul><p>c[[/cell]][[/row]][[/table]]</p>"
        ),
    );
}

#[test]
fn projcov_host_table_heading_inside_containers_claims_table() {
    for source in [
        "[[tabview]]\n[[tab t]]\n+ [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z\n[[/tab]]\n[[/tabview]]",
        "[[collapsible]]\n+ [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z\n[[/collapsible]]",
        "[[div]]\n+ [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z\n[[/div]]",
    ] {
        let rendered = render_wikidot(source);
        assert!(
            rendered.contains("<table>") && rendered.contains("<p>z</p>"),
            "heading host inside container should claim the table: {source:?} -> {rendered}"
        );
        assert!(!rendered.contains("[[table]]"));
    }
}

#[test]
fn projcov_host_table_heading_hcell_and_toc_heading() {
    let rendered =
        render_wikidot("+ [[table]][[row]][[hcell]]\nb\n[[/hcell]][[/row]][[/table]] z");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"></h1><table>\n<tr>\n<th>\n<p>b</p>\n</th>\n</tr>\n</table><p>z</p>"
        ),
    );
    let rendered =
        render_wikidot("+* [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines("<table>\n<tr>\n<td>\n<p>b</p>\n</td>\n</tr>\n</table><p>z</p>"),
    );
}

#[test]
fn projcov_host_table_list_absorbs_following_item() {
    let rendered = render_wikidot(
        "* [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]]\n* second",
    );
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<ul>\n<li>\n<p>b</p>\n<table>\n<tr>\n<td></td>\n</tr>\n</table>\n<ul>\n<li>second</li>\n</ul>"
        ),
    );
}

#[test]
fn projcov_host_table_definition_list_value_forms_table() {
    let rendered =
        render_wikidot(": k : [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]]");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<dl>\n<dt>k</dt>\n<dd><table>\n<tr>\n<td>b</td>\n</tr>\n</table></dd>\n</dl>"
        ),
    );
}

fn projcov_heading(text: &str) -> Element<'static> {
    Element::Container(Box::new(Container::new(
        ContainerType::Header(Heading {
            level: HeadingLevel::One,
            has_toc: false,
        }),
        vec![projcov_text(text)],
        AttributeMap::new(),
    )))
}

fn projcov_list(item_elements: Vec<Element<'static>>) -> Element<'static> {
    Element::List {
        ltype: ListType::Bullet,
        attributes: AttributeMap::new(),
        items: Box::new(vec![ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(item_elements),
        }]),
        wikidot_explicit_block: false,
        wikidot_unclosed: false,
        wikidot_marker_head_spawn: false,
    }
}

#[test]
fn projcov_nested_absorbing_list_marks_outer_item() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let inner = projcov_list(vec![projcov_text("[[table]][[row]][[cell]]")]);
    let mut elements = vec![projcov_list(vec![
        inner,
        projcov_para("b"),
        projcov_para("[[/cell]][[/row]][[/table]] z"),
    ])];
    repair_host_tables(&mut elements, &page, &settings);
    assert!(matches!(&elements[0], Element::List { .. }), "outer list");
    if let Element::List { items, .. } = &elements[0] {
        assert!(matches!(&items[0], ListItem::Elements { .. }), "outer item");
        if let ListItem::Elements {
            elements: outer_elements,
            ..
        } = &items[0]
        {
            assert_eq!(outer_elements.len(), 1);
            assert!(
                matches!(&outer_elements[0], Element::List { .. }),
                "inner list"
            );
            if let Element::List {
                items: inner_items, ..
            } = &outer_elements[0]
            {
                assert!(
                    matches!(&inner_items[0], ListItem::Elements { .. }),
                    "inner item"
                );
                if let ListItem::Elements {
                    elements: inner_elements,
                    ..
                } = &inner_items[0]
                {
                    assert!(
                        inner_elements
                            .iter()
                            .any(|element| matches!(element, Element::Table(_))),
                        "inner item should hold the claimed table: {inner_elements:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn projcov_cow_slice_borrowed_and_split_non_text() {
    assert_eq!(
        cow_slice(&Cow::Borrowed("abc"), 1, 2),
        Cow::<str>::Borrowed("b")
    );
    let (left, right) = split_elements_at(vec![projcov_para("x"), projcov_text("ab")], 5);
    assert!(left.is_empty());
    assert_eq!(right.len(), 2);
}

#[test]
fn projcov_find_host_region_text_chunk_breaks_on_block() {
    let elements = vec![
        projcov_para("host"),
        projcov_text("[[/cell]][[/row]][[/table]] z"),
        projcov_para("after"),
    ];
    let region = find_host_region(&elements, 0, "[[table]][[row]][[cell]]b", 0)
        .expect("region across text chunk");
    assert!(!region.last_chunk_paragraph);
}

#[test]
fn projcov_finish_within_line_heading_keeps_non_blank_before() {
    let mut elements = vec![projcov_heading("head")];
    let done = finish_within_line_heading(
        &mut elements,
        0,
        true,
        vec![projcov_text("head")],
        table(vec![row(cell(vec![projcov_para("b")]))]),
        Vec::new(),
    );
    assert!(done);
    assert_eq!(elements.len(), 2);
    assert!(matches!(&elements[0], Element::Container(_)));
    assert!(matches!(&elements[1], Element::Table(_)));
}

#[test]
fn projcov_repair_heading_within_line_continue_arms() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let mut ctx = projcov_ctx(&page, &settings);
    let mut single_span = vec![projcov_heading(
        "[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]",
    )];
    assert!(!repair_heading_within_line(&mut ctx, &mut single_span, 0));
    let mut multiline = vec![Element::Container(Box::new(Container::new(
        ContainerType::Header(Heading {
            level: HeadingLevel::One,
            has_toc: false,
        }),
        vec![
            projcov_text("[[table]][[row]][[cell]]"),
            Element::LineBreak,
            projcov_text("b[[/cell]][[/row]][[/table]]"),
        ],
        AttributeMap::new(),
    )))];
    assert!(!repair_heading_within_line(&mut ctx, &mut multiline, 0));
}

#[test]
fn projcov_repair_heading_host_unwrap_mismatch_and_text_remainder() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let mut ctx = projcov_ctx(&page, &settings);
    let mut mismatch = vec![
        projcov_heading("[[table]][[row]][[cell]]**b**"),
        projcov_para("c[[/cell]][[/row]][[/table]]"),
    ];
    assert!(!repair_heading_host(&mut ctx, &mut mismatch, 0));
    let mut text_remainder = vec![
        projcov_heading("head [[table]][[row]][[cell]]"),
        projcov_text("[[/cell]][[/row]][[/table]] z"),
    ];
    assert!(repair_heading_host(&mut ctx, &mut text_remainder, 0));
    assert!(
        text_remainder
            .iter()
            .any(|element| matches!(element, Element::Table(_))),
        "heading host should claim the table: {text_remainder:?}"
    );
}

#[test]
fn projcov_repair_list_host_unclean_and_text_remainder() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let mut ctx = projcov_ctx(&page, &settings);
    let mut unclean = vec![
        projcov_list(vec![projcov_text("[[table]][[row]][[cell]]")]),
        projcov_para("[[div]]x[[/div]]"),
        projcov_para("[[/cell]][[/row]][[/table]]"),
    ];
    assert!(!repair_list_host(&mut ctx, &mut unclean, 0));
    let mut text_remainder = vec![
        projcov_list(vec![projcov_text("[[table]][[row]][[cell]]b")]),
        projcov_text("c[[/cell]][[/row]][[/table]] z"),
    ];
    assert!(repair_list_host(&mut ctx, &mut text_remainder, 0));
    let mut cell_text = vec![
        projcov_list(vec![projcov_text("[[table]][[row]][[cell]]b")]),
        projcov_para("c[[/cell]][[/row]][[/table]]"),
    ];
    assert!(repair_list_host(&mut ctx, &mut cell_text, 0));
}

#[test]
fn projcov_hoist_and_trim_break_arms() {
    let hoisted = hoist_cell_elements(vec![projcov_para("p"), projcov_text("t")]);
    assert_eq!(hoisted.len(), 2);
    let trimmed = trim_element_edges(vec![projcov_para("m"), projcov_text("t ")]);
    assert_eq!(trimmed.len(), 2);
    assert_eq!(trimmed[1], projcov_text("t"));
    let trimmed = trim_element_edges(vec![projcov_text(" l"), projcov_para("m")]);
    assert_eq!(trimmed.len(), 2);
    assert_eq!(trimmed[0], projcov_text("l"));
}

#[test]
fn projcov_finish_within_line_heading_non_container_host() {
    let mut elements = vec![projcov_text("host")];
    let done = finish_within_line_heading(
        &mut elements,
        0,
        false,
        vec![projcov_text("head")],
        table(vec![row(cell(vec![projcov_para("b")]))]),
        Vec::new(),
    );
    assert!(done);
    assert_eq!(elements.len(), 2);
    assert!(matches!(&elements[1], Element::Table(_)));
}

#[test]
fn projcov_build_fragment_table_whitespace_neighbours() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let ctx = projcov_ctx(&page, &settings);
    for source in [
        "[[table]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]\n",
        " \n[[table]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
        "[[table]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]] ",
    ] {
        assert!(
            build_fragment_table(&ctx, source.to_owned()).is_some(),
            "fragment with whitespace neighbour should build: {source:?}"
        );
    }
}
