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

const CAP3215_SPEC178_SOURCE: &str = r#"[[div class="case-p10_tadv_in_blockquote_unprefixed_close"]]
> [[table]]
> [[row]]
> [[cell]]A[[/cell]]
> [[/row]]
[[/table]]
[[/div]]

[[div class="case-p30_nested_tadv_with_bq_and_list_in_cell"]]
[[table]]
[[row]]
[[cell]]y
> q
[[table]]
[[row]]
[[cell]]inner[[/cell]]
[[cell]]second[[/cell]]
[[cell]]third[[/cell]]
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

const CAP3215_SPEC191_SOURCE: &str = r#"[[div class="case-p10_tadv_in_blockquote_unprefixed_close"]]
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
[[cell]]second[[/cell]]
[[cell]]third[[/cell]]
[[/row]]
[[/table]]
* li1
[[/cell]]
[[/row]]
[[row]]
[[cell]]r]2[[/cell]]
[[/row]]
[[/table]]
[[/div]]"#;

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
fn literal_split_rejects_a_third_inner_cell_without_consuming_the_outer_row() {
    let source = CAP3215_B1_SOURCE.replace(
        "[[cell]]inner[[/cell]]",
        "[[cell]]inner[[/cell]]\n[[cell]]second[[/cell]]\n[[cell]]third[[/cell]]",
    );
    with_parsed_wikidot(&source, |elements| {
        let (mut pending, _) =
            quoted_table(nth_block(elements, 0)).expect("quoted table");
        let children = nth_block(elements, 1);
        let original_children = children.clone();
        let original_table = pending.clone();
        assert!(split_literal(children, &mut pending).is_none());
        assert_eq!(*children, original_children);
        assert_eq!(pending, original_table);
    });
}

#[test]
fn cap3215_spec178_head_guard_declines_the_split() {
    with_parsed_wikidot(CAP3215_SPEC178_SOURCE, |elements| {
        let (mut pending, _) =
            quoted_table(nth_block(elements, 0)).expect("quoted table");
        let children = nth_block(elements, 1);
        let original_children = children.clone();
        let original_table = pending.clone();
        assert!(split_literal(children, &mut pending).is_none());
        assert_eq!(*children, original_children);
        assert_eq!(pending, original_table);
    });
}

#[test]
fn cap3215_spec191_outer_literal_cell_rejected() {
    with_parsed_wikidot(CAP3215_SPEC191_SOURCE, |elements| {
        let (mut pending, _) =
            quoted_table(nth_block(elements, 0)).expect("quoted table");
        let children = nth_block(elements, 1);
        let original_children = children.clone();
        let original_table = pending.clone();
        assert!(split_literal(children, &mut pending).is_none());
        assert_eq!(*children, original_children);
        assert_eq!(pending, original_table);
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
