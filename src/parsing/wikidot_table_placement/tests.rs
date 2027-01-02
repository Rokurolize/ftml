use super::*;
const CAP3215_A1_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> lead\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]";

const CAP3215_A3_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\ntail\n[[/div]]";

const CAP3215_B1_SOURCE: &str = r#"[[div class="case-p10_tadv_in_blockquote_unprefixed_close"]]
> [[table]]
> [[row]]
> [[cell]]A[[/cell]]
> [[/row]]
[[/table]]
[[/div]]

[[div class="case-p30_nested_tadv_with_bq_and_list_in_cell"]]
[[table]]
[[row]]
[[cell]]
> q
[[table]]
[[row]]
[[cell]]inner[[/cell]]
[[/row]]
[[/table]]
* li1
[[/cell]]
[[/row]]
[[row]]
[[cell]]r2[[/cell]]
[[/row]]
[[/table]]
[[/div]]"#;

const CAP3215_B1_LIVE_HTML: &str = r#"<div class="case-p10_tadv_in_blockquote_unprefixed_close">
<blockquote><br />
<p>[[/table]]</p>
<div class="case-p30_nested_tadv_with_bq_and_list_in_cell">
<table>
<tr>
<td>
<blockquote>
<p>q</p>
</blockquote>
[[table]]</td>
</tr>
<tr>
<td>
<p>inner</p>
</td>
</tr>
</table>
<ul>
<li>li1</li>
</ul>
</div>
<table>
<tr>
<td>A</td>
</tr>
<tr>
<td>r2</td>
</tr>
</table>
</blockquote>
</div>"#;

const CAP3215_B2_SOURCE: &str = r#"[[div class="case-p10_tadv_in_blockquote_unprefixed_close"]]
> [[table]]
> [[row]]
> [[cell]]A[[/cell]]
> [[/row]]
[[/table]]
[[/div]]

[[div class="case-p30_nested_tadv_with_bq_and_list_in_cell"]]
[[table]]
[[row]]
[[cell]]
> q
[[table]]
[[row]]
[[cell]]inner[[/cell]]
[[cell]]inner2[[/cell]]
[[/row]]
[[/table]]
* li1
[[/cell]]
[[/row]]
[[/table]]
[[/div]]"#;

const CAP3215_B2_LIVE_HTML: &str = r#"<div class="case-p10_tadv_in_blockquote_unprefixed_close">
<blockquote><br />
<p>[[/table]]</p>
<div class="case-p30_nested_tadv_with_bq_and_list_in_cell">
<table>
<tr>
<td>
<blockquote>
<p>q</p>
</blockquote>
[[table]]</td>
</tr>
<tr>
<td>
<p>inner</p>
</td>
<td>inner2</td>
</tr>
</table>
<ul>
<li>li1</li>
</ul>
</div>
<table>
<tr>
<td>A</td>
</tr>
</table>
</blockquote>
</div>"#;

const CAP3215_C1_SOURCE: &str = "[[div class=\"case-p09_tadv_in_blockquote_prefixed\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n> [[cell]]B[[/cell]]\n> [[/row]]\n> [[/table]]\n[[/div]]\n\n[[div class=\"case-p30_nested_tadv_with_bq_and_list_in_cell\"]]\n[[table]]\n[[row]]\n[[cell]]\n> q\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n* li1\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]";

const CAP3215_D1_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n> [[/row]]\nmid\n[[/table]]\n[[/div]]";

const CAP3215_D2_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n> [[/row]]\n[[/table]] tail\n[[/div]]";

const CAP3215_E1_SOURCE: &str = "[[div class=\"case-p10_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]\n\n[[div class=\"case-p10b_tadv_in_blockquote_unprefixed_close\"]]\n> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]";

const CAP3215_A3_LIVE_HTML: &str = "<div class=\"case-p10_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]</p>\n</blockquote>\n<p>[[/row]]<br />\n[[/table]]<br />\ntail</p>\n</div>";

const CAP3215_D1_LIVE_HTML: &str = "<div class=\"case-p10_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/row]]</p>\n</blockquote>\n<p>mid<br />\n[[/table]]</p>\n</div>";

const CAP3215_D2_LIVE_HTML: &str = "<div class=\"case-p10_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/row]]</p>\n</blockquote>\n<p>[[/table]] tail</p>\n</div>";

const CAP3215_E1_LIVE_HTML: &str = "<div class=\"case-p10_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]</p>\n</blockquote>\n<p>[[/row]]<br />\n[[/table]]</p>\n</div>\n<div class=\"case-p10b_tadv_in_blockquote_unprefixed_close\">\n<blockquote>\n<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]</p>\n</blockquote>\n<p>[[/row]]<br />\n[[/table]]</p>\n</div>";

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

pub(super) fn render_wikidot(source: &str) -> String {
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

pub(super) fn without_newlines(text: &str) -> String {
    text.replace('\n', "")
}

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
fn cap3215_b1_transfers_the_extra_outer_row() {
    assert_eq!(render_wikidot(CAP3215_B1_SOURCE), CAP3215_B1_LIVE_HTML);
}

#[test]
fn cap3215_b2_keeps_the_extra_inner_cell() {
    assert_eq!(render_wikidot(CAP3215_B2_SOURCE), CAP3215_B2_LIVE_HTML);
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
fn formed_table_with_extra_outer_row_nested_split_rejected() {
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
fn formed_table_with_extra_inner_cell_nested_split_rejected() {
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
        assert!(split_literal(children, &mut table(Vec::new())).is_none());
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

#[test]
fn container_elements_mut_matches_only_containers() {
    let mut text = Element::Text(Cow::Borrowed("x"));
    assert!(container_elements_mut(&mut text).is_none());
    let mut container = Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        vec![Element::LineBreak],
        AttributeMap::new(),
    )));
    let elements = container_elements_mut(&mut container).expect("container");
    assert_eq!(elements.len(), 1);
    elements.push(Element::LineBreak);
    let Element::Container(container) = &container else {
        panic!("container");
    };
    assert_eq!(container.elements().len(), 2);
}

#[test]
fn split_literal_rejects_non_blockquote_quote_container() {
    let mut children = vec![
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        ))),
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        ))),
        Element::Text(Cow::Borrowed("nested")),
        Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        },
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        ))),
    ];
    let mut pending = table(Vec::new());
    assert!(split_literal(&mut children, &mut pending).is_none());
}
#[test]
fn host_table_heading_line_claims_table_after_empty_heading() {
    let rendered =
        render_wikidot("+ [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"></h1>\n<table>\n<tr>\n<td>\n<p>b</p>\n</td>\n</tr>\n</table>\n<p>z</p>"
        ),
    );
}

#[test]
fn host_table_heading_keeps_text_before_the_table() {
    let rendered =
        render_wikidot("+ head [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]]");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"><span>head</span></h1>\n<table>\n<tr>\n<td>\n<p>b</p>\n</td>\n</tr>\n</table>"
        ),
    );
}

#[test]
fn host_table_heading_one_line_table_leaves_the_empty_heading() {
    let rendered =
        render_wikidot("+ [[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"></h1>\n<table>\n<tr>\n<td>b</td>\n</tr>\n</table>"
        ),
    );
}

#[test]
fn host_table_heading_one_line_table_moves_the_line_tail_into_a_span() {
    let rendered =
        render_wikidot("+ [[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]] z");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"></h1>\n<table>\n<tr>\n<td>b</td>\n</tr>\n</table>\n<span>z</span>"
        ),
    );
}

#[test]
fn host_table_heading_one_line_table_keeps_text_before_the_table() {
    let rendered =
        render_wikidot("+ head [[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<h1 id=\"toc0\"><span>head</span></h1>\n<table>\n<tr>\n<td>b</td>\n</tr>\n</table>"
        ),
    );
}

#[test]
fn host_table_heading_inside_a_cell_claims_the_inner_table() {
    let rendered = render_wikidot(
        "[[table]][[row]][[cell]]\n+ [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z\n[[/cell]][[/row]][[/table]]",
    );
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<table>\n<tr>\n<td>\n<h1 id=\"toc0\"></h1>\n<table>\n<tr>\n<td>\n<p>b</p>\n</td>\n</tr>\n</table>\n<p>z</p>\n</td>\n</tr>\n</table>"
        ),
    );
}

#[test]
fn host_table_list_inside_a_cell_claims_the_inner_table() {
    let rendered = render_wikidot(
        "[[table]][[row]][[cell]]\n* [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z\n[[/cell]][[/row]][[/table]]",
    );
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<table>\n<tr>\n<td>\n<ul>\n<li>\n<p>b</p>\n<table>\n<tr>\n<td></td>\n</tr>\n</table>\n<p>z</p>\n</li>\n</ul>\n</td>\n</tr>\n</table>"
        ),
    );
}

#[test]
fn host_table_list_item_hoists_first_cell_tail_into_the_item() {
    let rendered =
        render_wikidot("* [[table]][[row]][[cell]]\nb\n[[/cell]][[/row]][[/table]] z");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<ul>\n<li>\n<p>b</p>\n<table>\n<tr>\n<td></td>\n</tr>\n</table>\n<p>z</p>"
        ),
    );
}

#[test]
fn host_table_list_item_keeps_cell_text_before_the_line_break() {
    let rendered =
        render_wikidot("* [[table]][[row]][[cell]]b\nc[[/cell]][[/row]][[/table]]");
    assert_eq!(
        without_newlines(&rendered),
        without_newlines(
            "<ul>\n<li>\n<p>c</p>\n<table>\n<tr>\n<td>b</td>\n</tr>\n</table>"
        ),
    );
}

use crate::data::PageRef;
use crate::layout::Layout;
use crate::settings::WikitextMode;
use crate::tree::{
    CollapsibleElement, ColorElement, DefinitionListItem, Heading, HeadingLevel,
    IncludeElement, ListType, RubyText, Tab, TabViewItem, WikidotBlockFrameElement,
};

pub(super) fn projcov_text(text: &str) -> Element<'static> {
    Element::Text(Cow::Owned(text.to_owned()))
}

pub(super) fn projcov_para(text: &str) -> Element<'static> {
    paragraph_element(vec![projcov_text(text)])
}

pub(super) fn projcov_ctx<'a>(
    page: &'a PageInfo<'static>,
    settings: &'a WikitextSettings,
) -> HostTableCtx<'a, 'static> {
    HostTableCtx {
        page_info: page,
        settings,
        absorbing: HashSet::new(),
    }
}

pub(super) fn projcov_settings() -> WikitextSettings {
    WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
}

#[test]
fn projcov_remove_donated_paragraph_recurses_through_containers() {
    let donated = "donated";
    let wrap_cases: Vec<Element<'static>> = vec![
        Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![projcov_para(donated)],
            AttributeMap::new(),
        ))),
        Element::Table(Box::new(table(vec![row(cell(vec![projcov_para(
            donated,
        )]))]))),
        Element::TabView(vec![TabViewItem::Content(vec![projcov_para(donated)])]),
        Element::TabView(vec![TabViewItem::Tab(Tab {
            label: Cow::Borrowed("t"),
            elements: vec![projcov_para(donated)],
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        })]),
        Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![projcov_para(donated)]),
        },
        Element::Color(Box::new(ColorElement {
            color: Cow::Borrowed("red"),
            background: false,
            elements: vec![projcov_para(donated)],
            attributes: AttributeMap::new(),
        })),
        Element::Collapsible(Box::new(CollapsibleElement {
            elements: vec![projcov_para(donated)],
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
            elements: vec![projcov_para(donated)],
        })),
        Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
            attributes: AttributeMap::new(),
            children: vec![projcov_para(donated)],
            collapsible_link: None,
            omit_close: false,
            outer_close_eof: false,
        })),
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![projcov_para(donated)]),
            }]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        },
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::List {
                    ltype: ListType::Bullet,
                    attributes: AttributeMap::new(),
                    items: Box::new(vec![ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: Box::new(vec![projcov_para(donated)]),
                    }]),
                    wikidot_explicit_block: false,
                    wikidot_unclosed: false,
                    wikidot_marker_head_spawn: false,
                }),
            }]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        },
        Element::DefinitionList(vec![DefinitionListItem {
            key_string: Cow::Borrowed("k"),
            key_elements: vec![projcov_para(donated)],
            value_elements: Vec::new(),
        }]),
        Element::DefinitionList(vec![DefinitionListItem {
            key_string: Cow::Borrowed("k"),
            key_elements: Vec::new(),
            value_elements: vec![projcov_para(donated)],
        }]),
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(vec![projcov_para(donated)]),
        })),
        Element::Partial(PartialElement::ListItem(ListItem::SubList {
            element: Box::new(Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::new(),
                items: Box::new(vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![projcov_para(donated)]),
                }]),
                wikidot_explicit_block: false,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            }),
        })),
        Element::Partial(PartialElement::TableRow(Box::new(row(cell(vec![
            projcov_para(donated),
        ]))))),
        Element::Partial(PartialElement::TableCell(Box::new(cell(vec![
            projcov_para(donated),
        ])))),
        Element::Partial(PartialElement::WikidotFoster(Box::new(vec![projcov_para(
            donated,
        )]))),
        Element::Partial(PartialElement::WikidotCollapsibleTail(Box::new(vec![
            projcov_para(donated),
        ]))),
        Element::Partial(PartialElement::Tab(Box::new(Tab {
            label: Cow::Borrowed("t"),
            elements: vec![projcov_para(donated)],
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        }))),
        Element::Partial(PartialElement::RubyText(Box::new(RubyText {
            attributes: AttributeMap::new(),
            elements: vec![projcov_para(donated)],
        }))),
    ];
    for (index, element) in wrap_cases.into_iter().enumerate() {
        let mut elements = vec![element];
        assert!(
            remove_donated_paragraph(&mut elements, donated),
            "wrap case {index} should remove the donated paragraph"
        );
    }
    let mut miss = vec![
        projcov_text("plain"),
        Element::Partial(PartialElement::InlineColorClose),
        projcov_para("other"),
    ];
    assert!(!remove_donated_paragraph(&mut miss, donated));
    assert_eq!(miss.len(), 3);
}

#[test]
fn projcov_finish_foster_donation_requires_a_table() {
    let mut not_table = projcov_para("x");
    assert!(!finish_foster_donation(&mut not_table, "donated"));
    let mut all_donated =
        Element::Table(Box::new(table(vec![row(cell(vec![projcov_para(
            "donated",
        )]))])));
    assert!(!finish_foster_donation(&mut all_donated, "donated"));
    let mut one_missing = Element::Table(Box::new(Table {
        table_type: TableType::Advanced,
        attributes: AttributeMap::new(),
        rows: vec![TableRow {
            attributes: AttributeMap::new(),
            cells: vec![
                cell(vec![projcov_para("donated")]),
                cell(vec![projcov_para("kept")]),
            ],
        }],
    }));
    assert!(finish_foster_donation(&mut one_missing, "donated"));
}

#[test]
fn projcov_donated_tail_text_strips_closer_chains() {
    assert_eq!(donated_tail_text(""), None);
    assert_eq!(donated_tail_text("   "), None);
    assert_eq!(
        donated_tail_text("[[/table]][[/row]]").as_deref(),
        Some("[[/cell]][[/table]]")
    );
    assert_eq!(
        donated_tail_text("x[[/table]] tail").as_deref(),
        Some("x[[/table]] tail")
    );
    assert_eq!(
        donated_tail_text("x[[/table]][[/cell]]  ").as_deref(),
        Some("x[[/table]]")
    );
}

#[test]
fn projcov_foster_donation_rejects_without_table_tail() {
    let mut elements = vec![
        projcov_text("no closer here"),
        Element::Table(Box::new(table(vec![row(cell(vec![projcov_para("b")]))]))),
    ];
    assert_eq!(foster_donation(&mut elements, 1), None);
    let mut foster_first = vec![
        Element::Partial(PartialElement::WikidotFoster(Box::new(vec![projcov_text(
            "still no closer",
        )]))),
        Element::Table(Box::new(table(vec![row(cell(vec![projcov_para("b")]))]))),
    ];
    assert_eq!(foster_donation(&mut foster_first, 1), None);
    let mut at_zero = vec![Element::Table(Box::new(table(vec![row(cell(vec![
        projcov_para("b"),
    ]))])))];
    assert_eq!(foster_donation(&mut at_zero, 0), None);
}

#[test]
fn projcov_foster_donation_rejects_non_table_target() {
    let mut elements = vec![projcov_text("[[/table]]"), projcov_para("x")];
    assert_eq!(foster_donation(&mut elements, 1), None);
}

#[test]
fn projcov_repair_host_tables_foster_donation_drains_the_tail_run() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let heading = Element::Container(Box::new(Container::new(
        ContainerType::Header(Heading {
            level: HeadingLevel::One,
            has_toc: false,
        }),
        vec![projcov_text("[[table]][[row]][[cell]]")],
        AttributeMap::new(),
    )));
    let mut elements = vec![
        projcov_text("[[/cell]][[/row]][[/table]] z"),
        Element::Table(Box::new(table(vec![row(cell(vec![
            heading,
            projcov_para("b"),
        ]))]))),
    ];
    repair_host_tables(&mut elements, &page, &settings);
    assert_eq!(elements.len(), 1);
    assert!(matches!(&elements[0], Element::Table(_)));
}

#[test]
fn projcov_repair_host_tables_depth_limit_is_a_no_op() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let mut elements = vec![
        projcov_text("x[[/table]]"),
        Element::Table(Box::new(table(vec![row(cell(vec![projcov_para("b")]))]))),
    ];
    HOST_TABLE_DEPTH.with(|cell| cell.set(HOST_TABLE_MAX_DEPTH));
    repair_host_tables(&mut elements, &page, &settings);
    HOST_TABLE_DEPTH.with(|cell| cell.set(0));
    assert_eq!(elements.len(), 2);
}

#[test]
fn projcov_append_to_innermost_descends_into_absorbing_list() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let mut ctx = projcov_ctx(&page, &settings);
    let inner_elements = vec![projcov_para("inner")];
    ctx.absorbing.insert(inner_elements.as_ptr() as usize);
    let inner_list = Element::List {
        ltype: ListType::Bullet,
        attributes: AttributeMap::new(),
        items: Box::new(vec![ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(inner_elements),
        }]),
        wikidot_explicit_block: false,
        wikidot_unclosed: false,
        wikidot_marker_head_spawn: false,
    };
    let mut items = vec![ListItem::Elements {
        attributes: AttributeMap::new(),
        elements: Box::new(vec![inner_list]),
    }];
    append_to_innermost(&mut items, &ctx, vec![projcov_para("rest")]);
    let ListItem::Elements { elements, .. } = &items[0] else {
        panic!("outer item");
    };
    let Element::List { items: inner, .. } = &elements[0] else {
        panic!("inner list");
    };
    let ListItem::Elements {
        elements: inner_elements,
        ..
    } = &inner[0]
    else {
        panic!("inner item");
    };
    assert_eq!(inner_elements.len(), 2);
    let mut no_elements = vec![ListItem::SubList {
        element: Box::new(projcov_para("x")),
    }];
    append_to_innermost(&mut no_elements, &ctx, vec![projcov_para("rest")]);
    assert_eq!(no_elements.len(), 1);
    let mut plain = vec![ListItem::Elements {
        attributes: AttributeMap::new(),
        elements: Box::new(vec![projcov_text("item")]),
    }];
    append_to_innermost(&mut plain, &ctx, vec![projcov_para("rest")]);
    let ListItem::Elements { elements, .. } = &plain[0] else {
        panic!("plain item");
    };
    assert_eq!(elements.len(), 2);
}

#[test]
fn projcov_split_elements_at_line_break_boundaries() {
    let (left, right) = split_elements_at(
        vec![projcov_text("ab"), Element::LineBreak, projcov_text("cd")],
        2,
    );
    assert_eq!(left.len(), 1);
    assert_eq!(right.len(), 2);
    let (left, right) = split_elements_at(
        vec![projcov_text("ab"), Element::LineBreak, projcov_text("cd")],
        3,
    );
    assert_eq!(left.len(), 2);
    assert_eq!(right.len(), 1);
    let owned = Cow::Owned("owned".to_owned());
    assert_eq!(cow_slice(&owned, 1, 3), Cow::<str>::Owned("wn".to_owned()));
    assert_eq!(elements_text(&[projcov_para("x")]), None);
}

#[test]
fn projcov_blank_and_trim_edges() {
    assert!(is_blank_element(&projcov_text("  ")));
    assert!(!is_blank_element(&projcov_text("x")));
    assert!(is_blank_element(&Element::LineBreak));
    assert!(is_blank_element(&Element::LineBreaks(
        NonZeroU32::new(2).unwrap()
    )));
    assert!(!is_blank_element(&projcov_para("x")));
    let trimmed = trim_element_edges(vec![
        Element::LineBreak,
        projcov_text("  lead"),
        projcov_para("mid"),
        projcov_text("trail  "),
        Element::LineBreaks(NonZeroU32::new(2).unwrap()),
    ]);
    assert_eq!(trimmed.len(), 3);
    assert_eq!(trimmed[0], projcov_text("lead"));
    assert_eq!(trimmed[2], projcov_text("trail"));
    let emptied = trim_element_edges(vec![projcov_text("   "), Element::LineBreak]);
    assert!(emptied.is_empty());
}

#[test]
fn projcov_hoist_cell_elements_mixes_paragraphs_and_flat_runs() {
    let hoisted = hoist_cell_elements(vec![
        projcov_text("  "),
        projcov_text("flat"),
        projcov_para("para"),
        projcov_text("tail"),
        Element::LineBreak,
    ]);
    assert_eq!(hoisted.len(), 3);
    assert!(
        matches!(&hoisted[0], Element::Container(c) if c.ctype() == ContainerType::Paragraph)
    );
    assert!(
        matches!(&hoisted[1], Element::Container(c) if c.ctype() == ContainerType::Paragraph)
    );
    assert!(
        matches!(&hoisted[2], Element::Container(c) if c.ctype() == ContainerType::Paragraph)
    );
    assert!(hoist_cell_elements(vec![projcov_text(" ")]).is_empty());
}

#[test]
fn projcov_heading_is_removable_arms() {
    let heading = |has_toc: bool, attributes: AttributeMap<'static>| {
        Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc,
            }),
            Vec::new(),
            attributes,
        )
    };
    assert!(heading_is_removable(&heading(false, AttributeMap::new())));
    assert!(!heading_is_removable(&heading(true, AttributeMap::new())));
    let mut with_id = AttributeMap::new();
    with_id.insert("id", Cow::Borrowed("x"));
    assert!(!heading_is_removable(&heading(false, with_id)));
    let mut with_reopen = AttributeMap::new();
    with_reopen.insert(WIKIDOT_HEADING_REOPEN_MARKER, Cow::Borrowed("1"));
    assert!(!heading_is_removable(&heading(false, with_reopen)));
    let mut with_barrier = AttributeMap::new();
    with_barrier.insert(WIKIDOT_HEADING_BARRIER_MARKER, Cow::Borrowed("1"));
    assert!(!heading_is_removable(&heading(false, with_barrier)));
    let not_heading =
        Container::new(ContainerType::Paragraph, Vec::new(), AttributeMap::new());
    assert!(!heading_is_removable(&not_heading));
}

#[test]
fn projcov_build_fragment_table_rejects_non_tables() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let ctx = projcov_ctx(&page, &settings);
    assert!(build_fragment_table(&ctx, "plain text".to_owned()).is_none());
    assert!(
        build_fragment_table(
            &ctx,
            "[[table]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]\n\ntrailing"
                .to_owned()
        )
        .is_none()
    );
    assert!(build_fragment_table(&ctx, String::new()).is_none());
}

#[test]
fn projcov_region_is_clean_rejections() {
    assert!(region_is_clean("[[table]][[row]][[cell]]b"));
    assert!(!region_is_clean(
        "[[table]][[row]][[cell]]b[[table]][[row]][[cell]]c"
    ));
    assert!(!region_is_clean(
        "[[table]][[row]][[cell]]\n[[div]]x[[/div]]"
    ));
    assert!(!region_is_clean("[[table]][[row]][[cell]]\n* item"));
    assert!(!region_is_clean("[[table]][[row]][[cell]]\n# item"));
    assert!(!region_is_clean("[[table]][[row]][[cell]]\n> quote"));
    assert!(!region_is_clean("[[table]][[row]][[cell]]\n+ heading"));
    assert!(!region_is_clean("[[table]][[row]][[cell]]\n++ heading"));
    assert!(!region_is_clean("[[table]][[row]][[cell]]\n+* heading"));
    assert!(region_is_clean("[[table]][[row]][[cell]]\n+notheading"));
}

#[test]
fn projcov_remainder_elements_rejects_mismatched_chunks() {
    let region = |last_chunk_paragraph: bool, consumed: Vec<usize>| HostRegion {
        assembled: String::new(),
        end: 0,
        body_start: 0,
        host_len: 0,
        consumed,
        last_local_end: 0,
        last_chunk_start: 0,
        last_chunk_paragraph,
    };
    let not_container = vec![projcov_text("x")];
    assert!(remainder_elements(&not_container, &region(true, vec![0])).is_none());
    let wrong_container = vec![Element::Container(Box::new(Container::new(
        ContainerType::Div,
        vec![projcov_text("x")],
        AttributeMap::new(),
    )))];
    assert!(remainder_elements(&wrong_container, &region(true, vec![0])).is_none());
    let text_chunk = vec![projcov_text("tail")];
    assert!(remainder_elements(&text_chunk, &region(false, Vec::new())).is_none());
    let remainder = remainder_elements(&text_chunk, &region(false, vec![0]))
        .expect("text chunk remainder");
    assert!(remainder.is_some());
}

#[test]
fn projcov_repair_heading_within_line_rejects_non_headings() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let mut ctx = projcov_ctx(&page, &settings);
    let mut text_only = vec![projcov_text("x")];
    assert!(!repair_heading_within_line(&mut ctx, &mut text_only, 0));
    let mut paragraph = vec![projcov_para("x")];
    assert!(!repair_heading_within_line(&mut ctx, &mut paragraph, 0));
    let mut empty_heading = vec![Element::Container(Box::new(Container::new(
        ContainerType::Header(Heading {
            level: HeadingLevel::One,
            has_toc: false,
        }),
        Vec::new(),
        AttributeMap::new(),
    )))];
    assert!(!repair_heading_within_line(&mut ctx, &mut empty_heading, 0));
}

#[test]
fn projcov_finish_within_line_heading_removes_blank_removable_heading() {
    let heading = Element::Container(Box::new(Container::new(
        ContainerType::Header(Heading {
            level: HeadingLevel::One,
            has_toc: false,
        }),
        Vec::new(),
        AttributeMap::new(),
    )));
    let mut elements = vec![heading];
    let done = finish_within_line_heading(
        &mut elements,
        0,
        true,
        Vec::new(),
        table(vec![row(cell(vec![projcov_para("b")]))]),
        vec![projcov_text("after")],
    );
    assert!(done);
    assert_eq!(elements.len(), 2);
    assert!(matches!(&elements[0], Element::Table(_)));
    assert!(
        matches!(&elements[1], Element::Container(c) if c.ctype() == ContainerType::Span)
    );
}

#[test]
fn projcov_repair_heading_and_list_host_reject_wrong_hosts() {
    let page = PageInfo::dummy();
    let settings = projcov_settings();
    let mut ctx = projcov_ctx(&page, &settings);
    let mut paragraph = vec![projcov_para("x")];
    assert!(!repair_heading_host(&mut ctx, &mut paragraph, 0));
    assert!(!repair_list_host(&mut ctx, &mut paragraph, 0));
    let mut text = vec![projcov_text("x")];
    assert!(!repair_heading_host(&mut ctx, &mut text, 0));
    let mut sublist_only = vec![Element::List {
        ltype: ListType::Bullet,
        attributes: AttributeMap::new(),
        items: Box::new(vec![ListItem::SubList {
            element: Box::new(projcov_para("x")),
        }]),
        wikidot_explicit_block: false,
        wikidot_unclosed: false,
        wikidot_marker_head_spawn: false,
    }];
    assert!(!repair_list_host(&mut ctx, &mut sublist_only, 0));
}

#[test]
fn remove_donated_paragraph_descends_into_anchor_and_color() {
    fn donated() -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(Cow::Borrowed("donated"))],
            AttributeMap::new(),
        )))
    }

    let mut elements = vec![Element::Anchor {
        target: None,
        attributes: AttributeMap::new(),
        elements: Box::new(vec![donated()]),
    }];
    assert!(remove_donated_paragraph(&mut elements, "donated"));
    assert_eq!(
        elements,
        [Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(Vec::new()),
        }]
    );

    let mut elements = vec![Element::Color(Box::new(ColorElement {
        color: Cow::Borrowed("red"),
        background: false,
        elements: vec![donated()],
        attributes: AttributeMap::new(),
    }))];
    assert!(remove_donated_paragraph(&mut elements, "donated"));
    assert_eq!(
        elements,
        [Element::Color(Box::new(ColorElement {
            color: Cow::Borrowed("red"),
            background: false,
            elements: Vec::new(),
            attributes: AttributeMap::new(),
        }))]
    );

    let mut elements = vec![Element::Anchor {
        target: None,
        attributes: AttributeMap::new(),
        elements: Box::new(vec![donated()]),
    }];
    assert!(!remove_donated_paragraph(&mut elements, "other"));
}
