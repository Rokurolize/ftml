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

fn without_newlines(text: &str) -> String {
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
    let mut container = Element::Container(Container::new(
        ContainerType::Paragraph,
        vec![Element::LineBreak],
        AttributeMap::new(),
    ));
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
        Element::Container(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        )),
        Element::Container(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        )),
        Element::Text(Cow::Borrowed("nested")),
        Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Vec::new(),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        },
        Element::Container(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        )),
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
