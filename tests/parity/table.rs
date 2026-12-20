use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::{ParseError, ParseErrorKind};
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{Element, TableType};

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: "some-page".into(),
        category: None,
        site: "sandbox".into(),
        title: "A page for the age".into(),
        alt_title: None,
        score: ScoreValue::Float(69.0),
        tags: vec!["tale".into(), "_cc".into()],
        language: "default".into(),
    }
}

fn with_parse<R>(
    source: &str,
    check: impl for<'t> FnOnce(Vec<Element<'t>>, Vec<ParseError>) -> R,
) -> R {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    check(tree.elements, errors)
}

fn element_text(elements: &[Element]) -> String {
    elements
        .iter()
        .filter_map(|element| match element {
            Element::Text(text) => Some(text.as_ref()),
            _ => None,
        })
        .collect()
}

fn render(source: &str) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn advanced_table_preserves_rows_cells_headers_and_colspan() {
    with_parse(
        r#"[[table class="grid"]]
[[row class="top"]]
[[hcell colspan="2" class="heading"]]
 Heading 
[[/hcell]]
[[/row]]
[[row]]
[[cell class="body"]]Content[[/cell]]
[[/row]]
[[/table]]"#,
        |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::Table(table)] = tree.as_slice() else {
                panic!("expected one advanced table, got {tree:?}");
            };

            assert_eq!(table.table_type, TableType::Advanced);
            assert_eq!(
                table
                    .attributes
                    .get()
                    .get("class")
                    .map(|value| value.as_ref()),
                Some("grid")
            );
            assert_eq!(table.rows.len(), 2);

            let header_row = &table.rows[0];
            assert_eq!(
                header_row
                    .attributes
                    .get()
                    .get("class")
                    .map(|value| value.as_ref()),
                Some("top")
            );
            let [header_cell] = header_row.cells.as_slice() else {
                panic!("expected one header cell, got {:?}", header_row.cells);
            };
            assert!(header_cell.header);
            assert_eq!(header_cell.column_span.get(), 2);
            assert_eq!(
                header_cell
                    .attributes
                    .get()
                    .get("class")
                    .map(|value| value.as_ref()),
                Some("heading")
            );
            assert_eq!(element_text(&header_cell.elements), "Heading");

            let body_row = &table.rows[1];
            let [body_cell] = body_row.cells.as_slice() else {
                panic!("expected one body cell, got {:?}", body_row.cells);
            };
            assert!(!body_cell.header);
            assert_eq!(body_cell.column_span.get(), 1);
            assert_eq!(
                body_cell
                    .attributes
                    .get()
                    .get("class")
                    .map(|value| value.as_ref()),
                Some("body")
            );
            assert_eq!(element_text(&body_cell.elements), "Content");
        },
    );
}

#[test]
fn wikidot_quoted_simple_table_keeps_adjacent_rows_in_one_table() {
    let source = concat!(
        "> Quote lead\n",
        ">\n",
        "> ||~ H || V ||\n",
        "> || A || //B// ||\n",
        ">\n",
        "> trailing quote\n",
        "\n",
        "Intro [[footnote]]note[[/footnote]] tail.",
    );

    let html = render(source);

    assert_eq!(
        html.matches("<table class=\"wiki-content-table\">").count(),
        1,
        "{html}"
    );
    assert_eq!(html.matches("<tr>").count(), 2, "{html}");
}

#[test]
fn advanced_header_cell_accepts_wikidot_cell_closer() {
    with_parse(
        "[[table]][[row]][[hcell]]Heading[[/cell]][[/row]][[/table]]",
        |tree, errors| {
            assert!(errors.is_empty(), "{errors:?}");
            let [Element::Table(table)] = tree.as_slice() else {
                panic!("expected one advanced table, got {tree:?}");
            };
            let [row] = table.rows.as_slice() else {
                panic!("expected one row, got {:?}", table.rows);
            };
            let [cell] = row.cells.as_slice() else {
                panic!("expected one cell, got {:?}", row.cells);
            };

            assert!(!cell.header);
            assert_eq!(element_text(&cell.elements), "Heading");
        },
    );
}

#[test]
fn advanced_table_rejects_non_row_body() {
    with_parse("[[table]]plain text[[/table]]", |_tree, errors| {
        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::TableContainsNonRow)
        );
    });
}

#[test]
fn malformed_table_closes_reenter_wikidot_single_link_lexing() {
    assert_eq!(
        render("[[table]] [[cell]] Also no row [[/cell]] [[/table]]"),
        concat!(
            "<p>[[table]] [[cell]] Also no row ",
            "[<a href=\"/cell]]\">[[/table</a>]</p>",
        ),
    );
}

#[test]
fn advanced_table_row_rejects_non_cell_body() {
    with_parse(
        "[[table]][[row]]plain text[[/row]][[/table]]",
        |_tree, errors| {
            assert!(
                errors
                    .iter()
                    .any(|error| error.kind() == ParseErrorKind::TableRowContainsNonCell)
            );
        },
    );
}

#[test]
fn attributed_empty_table_recovers_at_later_valid_table() {
    let source = concat!(
        "[[table class=\"outer\"]]\n",
        "[[/table]]\n\n",
        "[[table]]\n",
        "[[row bad=1]]\n",
        "[[/row]]\n",
        "[[/table]]\n\n",
        "[[table class=\"inner\"]]",
        "[[row]][[cell]]x[[/cell]][[/row]]",
        "[[/table]]",
    );

    assert_eq!(
        render(source),
        "<table class=\"outer\">\n<tr>\n<td>x</td>\n</tr>\n</table>",
    );
}

#[test]
fn bare_attributed_empty_table_recovers_without_rendering_bare_attribute() {
    let source = concat!(
        "[[table bad=1]]\n",
        "[[/table]]\n\n",
        "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
    );

    assert_eq!(render(source), "<table>\n<tr>\n<td>x</td>\n</tr>\n</table>",);
}

#[test]
fn attributed_empty_table_without_later_rows_remains_literal() {
    assert_eq!(
        render("[[table bad=1]]\n[[/table]]"),
        "<p>[[table bad=1]]<br />\n[[/table]]</p>",
    );
}

#[test]
fn unadorned_empty_table_does_not_consume_later_valid_table() {
    let source = concat!(
        "[[table]]\n",
        "[[/table]]\n\n",
        "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
    );

    assert_eq!(
        render(source),
        concat!(
            "<p>[[table]]<br />\n[[/table]]</p>",
            "<table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        ),
    );
}

#[test]
fn wikidot_nested_table_wraps_blank_line_text_in_paragraph() {
    let source = concat!(
        "[[table]][[row]][[cell]]\n\n",
        "1\n\n",
        "[[table]][[row]][[cell]]2[[/cell]][[/row]][[/table]]",
        "[[/cell]][[/row]][[/table]]",
    );

    assert_eq!(
        render(source),
        concat!(
            "<table>\n<tr>\n<td><p>1</p>",
            "<table>\n<tr>\n<td>2</td>\n</tr>\n</table>",
            "</td>\n</tr>\n</table>",
        ),
    );
}

#[test]
fn iftags_wrapping_table_cells_and_rows_keeps_table_intact() {
    use ftml::render::Render;
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for source in [
        "[[table]][[row]]\n[[iftags -foo]]\n[[cell]]hi[[/cell]]\n[[/iftags]]\n[[/row]][[/table]]",
        "[[table]][[row]][[cell]]ok[[/cell]]\n[[iftags +foo]]\n[[cell]]no[[/cell]]\n[[/iftags]]\n[[/row]][[/table]]",
        "[[table]]\n[[iftags -foo]]\n[[row]][[cell]]hi[[/cell]][[/row]]\n[[/iftags]]\n[[/table]]",
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert!(html.contains("<table>"), "{source:?}: {html}");
    }
}

// Live-verified standalone capture (REFCORR260 / #710): live Wikidot rejects
// quoted `[[table]]` whose closers drop below the opener's blockquote depth.
#[test]
fn wikidot_nested_failed_table_stray_tail_fosters_before_outer_table() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };

    let basic = render(
        "[[table]][[row]][[cell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]",
    );
    assert_eq!(
        basic,
        "stray[[/table]]<br />\n[[/cell]][[/row]]\n<table>\n<tr>\n<td>[[table]][[row]][[cell]]inner</td>\n</tr>\n</table>"
    );

    let hcell = render(
        "[[table class=\"outer\"]][[row]][[hcell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/hcell]][[/row]][[/table]]",
    );
    assert_eq!(
        hcell,
        "stray[[/table]]<br />\n[[/hcell]][[/row]]\n<table class=\"outer\">\n<tr>\n<td>[[table]][[row]][[cell]]inner</td>\n</tr>\n</table>"
    );
}

#[test]
fn wikidot_nested_failed_table_intervening_stray_containers_and_depth() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };

    // rc267-01: intervening stray text between [[/table]] and [[/cell]][[/row]]
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray1[[/table]]\nstray2\n[[/cell]][[/row]][[/table]]",
        ),
        "stray1[[/table]]<br />\nstray2<br />\n[[/cell]][[/row]]\n<table>\n<tr>\n<td>[[table]][[row]][[cell]]inner</td>\n</tr>\n</table>"
    );

    // rc267-02: rejected scored outer [[table_]] followed by inner [[table]] + outer closers
    assert_eq!(
        render(
            "[[table_]][[row_]][[cell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]",
        ),
        "<p>[[table_]][[row_]][[cell_]]</p>\nstray[[/table]]<br />\n[[/cell]][[/row]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>"
    );

    // rc267-03: intervening [[span_]]...[[/span]] around nested failed table
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]\n[[span_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/span]]\n[[/cell]][[/row]][[/table]]",
        ),
        "stray[[/table]][[/cell]][[/row]]\n<table>\n<tr>\n<td><span>[[table]][[row]][[cell]]inner</span></td>\n</tr>\n</table>"
    );

    // rc267-04: intervening [[div_]]...[[/div]] around nested failed table
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]\n[[div_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/div]]\n[[/cell]][[/row]][[/table]]",
        ),
        "stray[[/table]]<br />\n[[/cell]][[/row]]\n<table>\n<tr>\n<td><div>[[table]][[row]][[cell]]inner</div></td>\n</tr>\n</table>"
    );

    // rc267-05: 3-level nested table splits stray[[/table]] before inner <table> and [[/cell]][[/row]] after
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]\n[[table]][[row]][[cell]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
        ),
        "<table>\n<tr>\n<td>stray[[/table]]\n<table>\n<tr>\n<td>[[table]][[row]][[cell]]inner</td>\n</tr>\n</table>\n[[/cell]][[/row]]</td>\n</tr>\n</table>"
    );
}

#[test]
fn wikidot_nested_failed_table_with_extra_outer_closers_refcorr269() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };

    // rc269-01: rejected [[table_]] prefix + inner [[table]]...stray[[/table]] + two outer closers
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]\n[[table_]][[row_]][[cell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
        ),
        "<table>\n<tr>\n<td><p>[[table_]][[row_]][[cell_]]</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\n[[/cell]][[/row]]</td>\n</tr>\n</table>"
    );

    // rc269-03: hcell variant
    assert_eq!(
        render(
            "[[table]][[row]][[hcell]]\n[[table_]][[row_]][[hcell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/hcell]][[/row]][[/table]]\n[[/hcell]][[/row]][[/table]]",
        ),
        "<table>\n<tr>\n<th><p>[[table_]][[row_]][[hcell_]]</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\n[[/hcell]][[/row]]</th>\n</tr>\n</table>"
    );

    // rc269-04: plain paragraphs before inner [[table]] without [[table_]] prefix
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]\nbefore\n\nafter\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[/table]]",
        ),
        "<table>\n<tr>\n<td><p>before</p><p>after</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\n[[/cell]][[/row]]</td>\n</tr>\n</table>"
    );

    // rc269-05: outer table has a second row after the inner recovery
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]\n[[table_]][[row_]][[cell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n[[/cell]][[/row]][[row]][[cell]]row2[[/cell]][[/row]][[/table]]",
        ),
        "<table>\n<tr>\n<td><p>[[table_]][[row_]][[cell_]]</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\n[[/cell]][[/row]]</td>\n</tr>\n<tr>\n<td>row2</td>\n</tr>\n</table>"
    );

    // rc269-06: trailing text after inner [[table]] relocates [[/cell]][[/row]] to cell end
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]\n[[table_]][[row_]][[cell_]]\n[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]\n[[/cell]][[/row]][[/table]]\n\nafter\n[[/cell]][[/row]][[/table]]",
        ),
        "<table>\n<tr>\n<td><p>[[table_]][[row_]][[cell_]]</p>\nstray[[/table]]\n<table>\n<tr>\n<td>inner</td>\n</tr>\n</table>\nafter<br />\n[[/cell]][[/row]]</td>\n</tr>\n</table>"
    );
}

#[test]
fn wikidot_quoted_explicit_table_with_unprefixed_or_shallower_close_stays_literal() {
    let source = "> [[table]]\n> [[row]]\n> [[cell]]A[[/cell]]\n[[/row]]\n[[/table]]";
    assert_eq!(
        render(source),
        concat!(
            "<blockquote><p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]</p></blockquote>",
            "<p>[[/row]]<br />\n[[/table]]</p>",
        ),
    );

    let nested_shallower =
        ">> [[table]]\n>> [[row]]\n>> [[cell]]deep[[/cell]]\n> [[/row]]\n> [[/table]]";
    assert_eq!(
        render(nested_shallower),
        concat!(
            "<blockquote><blockquote><p>[[table]]<br />\n[[row]]<br />\n[[cell]]deep[[/cell]]</p></blockquote>",
            "<p>[[/row]]<br />\n[[/table]]</p></blockquote>",
        ),
    );

    // Prefixed closer control stays clean.
    let prefixed = concat!(
        "> [[table]]\n",
        "> [[row]]\n",
        "> [[cell]]A[[/cell]]\n",
        "> [[cell]]B[[/cell]]\n",
        "> [[/row]]\n",
        "> [[/table]]",
    );
    assert_eq!(
        render(prefixed),
        "<blockquote><table>\n<tr>\n<td>A</td>\n<td>B</td>\n</tr>\n</table></blockquote>",
    );
}

// Live-pinned against P2:
// https://sandbox-for-codex.wikidot.com/p-wave-p2-crossnest-20261208-135222-0c0b95ab
// rev 0 (revision_id=1548881466), case p30_nested_tadv_with_bq_and_list_in_cell (#2498)
#[test]
fn wikidot_nested_explicit_table_after_blockquote_in_cell_promotes_cell_and_ejects_list()
{
    let source = concat!(
        "[[table]]\n",
        "[[row]]\n",
        "[[cell]]\n",
        "> q\n",
        "[[table]]\n",
        "[[row]]\n",
        "[[cell]]inner[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]\n",
        "* li1\n",
        "[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]",
    );
    // Superseded by REFCORR358 (cf01): isolated nested table after `> q` and
    // before `* li1` remains nested inside the outer cell.
    assert_eq!(
        render(source),
        concat!(
            "<table>\n<tr>\n",
            "<td><blockquote><p>q</p></blockquote><table>\n<tr>\n<td>inner</td>\n</tr>\n</table><ul>\n<li>li1</li>\n</ul></td>\n",
            "</tr>\n</table>",
        ),
    );
}

#[test]
fn wikidot_row_closer_inside_cell_leaves_table_literal() {
    // Live Wikidot (refcorr176 #387): when an outer [[/row]] closes the row
    // after [[/cell]]/[[/hcell]], an inner [[/row]] stays literal inside the cell.
    let cell = "[[table]][[row]][[cell]]a[[/row]]b[[/cell]][[/row]][[/table]]";
    assert_eq!(
        render(cell),
        "<table>\n<tr>\n<td>a[[/row]]b</td>\n</tr>\n</table>",
    );

    let hcell = "[[table]][[row]][[hcell]]a[[/row]]b[[/hcell]][[/row]][[/table]]";
    assert_eq!(
        render(hcell),
        "<table>\n<tr>\n<th>a[[/row]]b</th>\n</tr>\n</table>",
    );

    let upper = "[[table]][[row]][[cell]]a[[/ROW]]b[[/cell]][[/row]][[/table]]";
    assert_eq!(
        render(upper),
        "<table>\n<tr>\n<td>a[[/ROW]]b</td>\n</tr>\n</table>",
    );

    // Without an outer [[/row]] after [[/cell]], the table remains literal.
    let unclosed_row = "[[table]][[row]][[cell]]a[[/row]]b[[/cell]][[/table]]";
    assert_eq!(render(unclosed_row), format!("<p>{unclosed_row}</p>"));

    let raw_shielded = "[[table]][[row]][[cell]]@@[[/row]]@@[[/cell]][[/row]][[/table]]";
    assert_eq!(
        render(raw_shielded),
        "<table>\n<tr>\n<td><span style=\"white-space: pre-wrap;\">[[/row]]</span></td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_single_line_explicit_table_in_native_list_renders_table() {
    assert_eq!(
        render("* [[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]"),
        "<ul>\n<li><table>\n<tr>\n<td>a</td>\n</tr>\n</table></li>\n</ul>",
    );
    assert_eq!(
        render("# [[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]"),
        "<ol>\n<li><table>\n<tr>\n<td>a</td>\n</tr>\n</table></li>\n</ol>",
    );
    assert_eq!(
        render("* [[table]][[row]][[hcell]]a[[/hcell]][[/row]][[/table]]"),
        "<ul>\n<li><table>\n<tr>\n<th>a</th>\n</tr>\n</table></li>\n</ul>",
    );
    // Multi-line explicit tables starting on a native list-item line stay literal.
    assert_eq!(
        render("* [[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]"),
        "<ul>\n<li>[[table]]</li>\n</ul><p>[[row]][[cell]]a[[/cell]][[/row]]<br />\n[[/table]]</p>",
    );
    assert_eq!(
        render("* [[table]][[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]"),
        "<ul>\n<li>[[table]][[row]][[cell]]a[[/cell]][[/row]]</li>\n</ul><p>[[/table]]</p>",
    );
}

#[test]
fn wikidot_explicit_table_terminal_doubled_quote_in_head_parses_attribute() {
    assert_eq!(
        render(
            "[[table style=\"color:red;\"\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",
        ),
        "<table style=\"color:red;&quot;\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render(
            "[[table style=\"color:red;\"\" class=\"foo\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",
        ),
        "<table class=\"foo\" style=\"color:red;&quot;\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[table class=\"\"\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]"),
        "<table class=\"&quot;\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[table data-x=\"a]]b\"\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",),
        "<table data-x=\"a]]b&quot;\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
    );
    // Preserves quoted `]]` when quotes are balanced.
    assert_eq!(
        render("[[table data-x=\"a]]b\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",),
        "<table data-x=\"a]]b\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
    );
    // REFCORR358: whitespace-introduced head extends past intermediate `]]` to the
    // first viable `[[row]]...[[h?cell]]` boundary, matching PHP Tableadv.
    let interior =
        "[[table data-x=\"a\"\"]]b\"]][[row]][[cell]]a[[/cell]][[/row]][[/table]]";
    assert_eq!(
        render(interior),
        "<table data-x=\"a&quot;&quot;]]b\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_inline_explicit_table_with_native_list_or_heading_parses_table() {
    assert_eq!(
        render("[[table]][[row]][[cell]]* a\n* b[[/cell]][[/row]][[/table]]"),
        "<table>\n<tr>\n<td><p>* a</p><ul>\n<li>b</li>\n</ul></td>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[table]][[row]][[cell]]# a\n# b[[/cell]][[/row]][[/table]]"),
        "<table>\n<tr>\n<td><p># a</p><ol>\n<li>b</li>\n</ol></td>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[table]][[row]][[cell]]a\n+ b[[/cell]][[/row]][[/table]]"),
        "<table>\n<tr>\n<td><p>a</p><h1 id=\"toc0\"><span>b</span></h1></td>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[table]][[row]][[hcell]]* a\n* b[[/hcell]][[/row]][[/table]]"),
        "<table>\n<tr>\n<th><p>* a</p><ul>\n<li>b</li>\n</ul></th>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[table]][[row]][[hcell]]# a\n# b[[/hcell]][[/row]][[/table]]"),
        "<table>\n<tr>\n<th><p># a</p><ol>\n<li>b</li>\n</ol></th>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[table]][[row]][[hcell]]a\n+ b[[/hcell]][[/row]][[/table]]"),
        "<table>\n<tr>\n<th><p>a</p><h1 id=\"toc0\"><span>b</span></h1></th>\n</tr>\n</table>",
    );
    // Control: standalone list-item table closer on a later line still stays literal.
    let separate_list_close =
        "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n* [[/table]]";
    assert!(!render(separate_list_close).contains("<table>"));
}

#[test]
fn wikidot_explicit_table_cell_ending_with_native_table_row_breaks_outer_table() {
    assert_eq!(
        render("[[table]]\n[[row]]\n[[cell]]a\n|| b ||[[/cell]]\n[[/row]]\n[[/table]]"),
        concat!(
            "[[table]]<br />\n",
            "[[row]]<br />\n",
            "[[cell]]a<br />\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n</tr>\n</table>",
            "<p>[[/row]]<br />\n[[/table]]</p>",
        ),
    );
    assert_eq!(
        render("[[table]]\n[[row]]\n[[hcell]]a\n|| b ||[[/hcell]]\n[[/row]]\n[[/table]]"),
        concat!(
            "[[table]]<br />\n",
            "[[row]]<br />\n",
            "[[hcell]]a<br />\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n</tr>\n</table>",
            "<p>[[/row]]<br />\n[[/table]]</p>",
        ),
    );
    assert_eq!(
        render("[[table]][[row]][[cell]]a\n|| b ||[[/cell]][[/row]][[/table]]"),
        concat!(
            "[[table]][[row]][[cell]]a<br />\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
    );
}

#[test]
fn wikidot_explicit_table_inner_multiline_blockquote_breaks_table() {
    assert_eq!(
        render("[[table]]\n[[row]]\n[[cell]]> q1\n> q2[[/cell]]\n[[/row]]\n[[/table]]"),
        concat!(
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]&gt; q1</p>",
            "<blockquote><p>q2[[/cell]]</p></blockquote>",
            "<p>[[/row]]<br />\n[[/table]]</p>",
        ),
    );
    assert_eq!(
        render("[[table]]\n[[row]]\n[[cell]]a\n> b[[/cell]]\n[[/row]]\n[[/table]]"),
        concat!(
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p>",
            "<blockquote><p>b[[/cell]]</p></blockquote>",
            "<p>[[/row]]<br />\n[[/table]]</p>",
        ),
    );
    assert_eq!(
        render("[[table]]\n[[row]]\n[[hcell]]> q1\n> q2[[/hcell]]\n[[/row]]\n[[/table]]"),
        concat!(
            "<p>[[table]]<br />\n[[row]]<br />\n[[hcell]]&gt; q1</p>",
            "<blockquote><p>q2[[/hcell]]</p></blockquote>",
            "<p>[[/row]]<br />\n[[/table]]</p>",
        ),
    );
}

#[test]
fn wikidot_explicit_table_strips_legacy_and_global_html_attributes() {
    let legacy_attrs = concat!(
        "[[table id=\"t1\" class=\"c1\" style=\"color:red\" dir=\"ltr\" lang=\"en\" ",
        "role=\"grid\" tabindex=\"0\" type=\"t\" border=\"1\" bgcolor=\"#eee\" ",
        "width=\"100%\" height=\"50\" name=\"n1\" data-a=\"1\"]]\n",
        "[[row id=\"r1\" class=\"c2\" style=\"color:blue\" dir=\"rtl\" lang=\"ja\" ",
        "role=\"row\" tabindex=\"1\" bgcolor=\"#ddd\" width=\"90%\" height=\"20\" data-b=\"2\"]]\n",
        "[[hcell id=\"h1\" class=\"c3\" style=\"color:green\" dir=\"ltr\" lang=\"en\" ",
        "role=\"columnheader\" tabindex=\"2\" colspan=\"2\" rowspan=\"2\" width=\"50%\" ",
        "height=\"30\" bgcolor=\"#ccc\" span=\"2\" data-c=\"3\"]]H[[/hcell]]\n",
        "[[cell id=\"d1\" class=\"c4\" style=\"color:black\" dir=\"rtl\" lang=\"fr\" ",
        "role=\"cell\" tabindex=\"3\" colspan=\"2\" rowspan=\"2\" alt=\"a\" ",
        "href=\"http://x\" src=\"http://y\" value=\"v\" data-d=\"4\"]]C[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]",
    );
    assert_eq!(
        render(legacy_attrs),
        concat!(
            "<table id=\"u-t1\" class=\"c1\" style=\"color:red\" role=\"grid\" type=\"t\" data-a=\"1\">\n",
            "<tr id=\"u-r1\" class=\"c2\" style=\"color:blue\" role=\"row\" data-b=\"2\">\n",
            "<th id=\"u-h1\" class=\"c3\" style=\"color:green\" role=\"columnheader\" data-c=\"3\" colspan=\"2\" rowspan=\"2\">H</th>\n",
            "<td id=\"u-d1\" class=\"c4\" style=\"color:black\" role=\"cell\" data-d=\"4\" colspan=\"2\" rowspan=\"2\">C</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    let cellpadding = concat!(
        "[[table border=\"1\" bgcolor=\"#eee\" width=\"100%\" height=\"30\" ",
        "cellpadding=\"5\" cellspacing=\"2\" summary=\"s\" title=\"t\" hidden=\"hidden\" ",
        "style=\"color:red\"]]\n",
        "[[row valign=\"top\" align=\"center\"]]\n",
        "[[hcell scope=\"col\" headers=\"h1\" colspan=\"2\" rowspan=\"2\"]]H[[/hcell]]\n",
        "[[/row]]\n",
        "[[/table]]",
    );
    assert_eq!(
        render(cellpadding),
        "<table style=\"color:red\">\n<tr>\n<th colspan=\"2\" rowspan=\"2\">H</th>\n</tr>\n</table>",
    );

    let ctrl = concat!(
        "[[table id=\"t\" class=\"c\" style=\"color:red\" role=\"grid\" type=\"x\" ",
        "data-k=\"v\" colspan=\"2\" rowspan=\"2\"]]\n",
        "[[row colspan=\"2\" rowspan=\"2\"]]\n",
        "[[cell colspan=\"2\" rowspan=\"3\"]]A[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]",
    );
    assert_eq!(
        render(ctrl),
        concat!(
            "<table id=\"u-t\" class=\"c\" style=\"color:red\" role=\"grid\" type=\"x\" data-k=\"v\">\n",
            "<tr>\n",
            "<td colspan=\"2\" rowspan=\"3\">A</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );
}

#[test]
fn wikidot_explicit_table_fosters_inter_cell_content_and_rejects_lead_or_trail() {
    assert_eq!(
        render(
            "[[table]]\n[[row]][[cell]]c1[[/cell]] inter-cell [[cell]]c2[[/cell]][[/row]]\n[[/table]]"
        ),
        "inter-cell\n<table>\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render(
            "[[table]]\n[[row]][[cell]]a[[/cell]]mid-cell[[cell]]b[[/cell]][[/row]]\n[[/table]]"
        ),
        "mid-cell\n<table>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render(
            "[[table]]\n[[row]][[cell]]a[[/cell]]**bold**[[cell]]b[[/cell]][[/row]]\n[[/table]]"
        ),
        "<strong>bold</strong><table>\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[table]]\n[[row]]lead-cell[[cell]]a[[/cell]][[/row]]\n[[/table]]"),
        "<p>[[table]]<br />\n[[row]]lead-cell[[cell]]a[[/cell]][[/row]]<br />\n[[/table]]</p>",
    );
    assert_eq!(
        render("[[table]]\n[[row]][[cell]]a[[/cell]]trail-cell[[/row]]\n[[/table]]"),
        "<p>[[table]]<br />\n[[row]][[cell]]a[[/cell]]trail-cell[[/row]]<br />\n[[/table]]</p>",
    );
}

#[test]
fn wikidot_explicit_table_recovers_invalid_leading_row_and_hoists_attributes() {
    // i271-min-05-scored-cell
    assert_eq!(
        render(concat!(
            "[[table style=\"width:100%\"]]\n",
            "[[row]]\n",
            "[[cell_ class=\"r1\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "<table style=\"width:100%\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
    );

    // i271-w44-s6-19-hoist-class
    assert_eq!(
        render(concat!(
            "[[table style=\"width:100%\"]]\n",
            "[[row]]\n",
            "[[cell_ rowspan=\"1\" class=\"r1\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "<table class=\"r1\" style=\"width:100%\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
    );

    // i271-var-two-invalid-leading-rows
    assert_eq!(
        render(concat!(
            "[[table style=\"width:100%\"]]\n",
            "[[row]]\n",
            "[[cell_ class=\"r1\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell_ id=\"r2\" class=\"r2\"]]z[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "<table class=\"r2\" style=\"width:100%\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
    );

    // i271-var-space-only-table-head
    assert_eq!(
        render(concat!(
            "[[table ]]\n",
            "[[row]]\n",
            "[[cell_ rowspan=\"1\" class=\"r1\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "<table class=\"r1\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
    );

    // i271-var-valid-then-invalid-then-valid
    // Superseded by REFCORR251 (#673): interior invalid row stays in foster gap.
    assert_eq!(
        render(concat!(
            "[[table style=\"width:100%\"]]\n",
            "[[row]]\n",
            "[[cell]]a[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell_ class=\"r2\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "[[row]]<br />\n[[cell_ class=&quot;r2&quot;]]x[[/cell]]<br />\n[[/row]]\n<table style=\"width:100%\">\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>y</td>\n</tr>\n</table>",
    );

    // i271-var-leading-junk-in-first-row
    assert_eq!(
        render(concat!(
            "[[table style=\"width:100%\"]]\n",
            "[[row]]\n",
            "stray\n",
            "[[cell]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "<table style=\"width:100%\">\n<tr>\n<td>y</td>\n</tr>\n</table>",
    );

    // ctrl-attributeless-table-stays-literal
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell_ class=\"r1\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<p>[[table]]<br />\n",
            "[[row]]<br />\n",
            "[[cell_ class=&quot;r1&quot;]]x[[/cell]]<br />\n",
            "[[/row]]<br />\n",
            "[[row]]<br />\n",
            "[[cell]]y[[/cell]]<br />\n",
            "[[/row]]<br />\n",
            "[[/table]]</p>",
        ),
    );

    // ctrl-only-invalid-row-stays-literal
    assert_eq!(
        render(concat!(
            "[[table style=\"width:100%\"]]\n",
            "[[row]]\n",
            "[[cell_ class=\"r1\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<p>[[table style=&quot;width:100%&quot;]]<br />\n",
            "[[row]]<br />\n",
            "[[cell_ class=&quot;r1&quot;]]x[[/cell]]<br />\n",
            "[[/row]]<br />\n",
            "[[/table]]</p>",
        ),
    );

    // i320-w52-s2-ctrl-03-attributed-table-trailing-row-scored-cell
    assert_eq!(
        render(concat!(
            "[[table style=\"width:100%\"]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell_ class=\"r1\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "[[row]]<br />\n",
            "[[cell_ class=&quot;r1&quot;]]x[[/cell]]<br />\n",
            "[[/row]]\n",
            "<table style=\"width:100%\">\n",
            "<tr>\n",
            "<td>y</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    // ctrl-valid-two-row-table
    assert_eq!(
        render(concat!(
            "[[table style=\"width:100%\"]]\n",
            "[[row]]\n",
            "[[cell class=\"r1\"]]x[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]y[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "<table style=\"width:100%\">\n<tr>\n<td class=\"r1\">x</td>\n</tr>\n<tr>\n<td>y</td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_explicit_table_fosters_trailing_scored_row() {
    // i289-live-witness-trailing-scored-row
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]a[[/cell]]\n",
            "[[hcell]]b[[/hcell]]\n",
            "[[/row]]\n",
            "[[row_]]\n",
            "[[cell]]c[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "[[row_]]<br />\n",
            "[[cell]]c[[/cell]]<br />\n",
            "[[/row]]\n",
            "<table>\n",
            "<tr>\n",
            "<td>a</td>\n",
            "<th>b</th>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    // i289-trailing-scored-row-with-attrs
    assert_eq!(
        render(concat!(
            "[[table class=\"t1\"]]\n",
            "[[row]]\n",
            "[[cell]]a[[/cell]]\n",
            "[[/row]]\n",
            "[[row_ class=\"bad\"]]\n",
            "[[cell]]c[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "[[row_ class=&quot;bad&quot;]]<br />\n",
            "[[cell]]c[[/cell]]<br />\n",
            "[[/row]]\n",
            "<table class=\"t1\">\n",
            "<tr>\n",
            "<td>a</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    // i289-two-trailing-scored-rows
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]a[[/cell]]\n",
            "[[/row]]\n",
            "[[row_]]\n",
            "[[cell]]c[[/cell]]\n",
            "[[/row]]\n",
            "[[row_]]\n",
            "[[cell]]d[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "[[row_]]<br />\n",
            "[[cell]]c[[/cell]]<br />\n",
            "[[/row]]<br />\n",
            "[[row_]]<br />\n",
            "[[cell]]d[[/cell]]<br />\n",
            "[[/row]]\n",
            "<table>\n",
            "<tr>\n",
            "<td>a</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    // ctrl-i289-only-scored-row-stays-literal
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row_]]\n",
            "[[cell]]c[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<p>[[table]]<br />\n",
            "[[row_]]<br />\n",
            "[[cell]]c[[/cell]]<br />\n",
            "[[/row]]<br />\n",
            "[[/table]]</p>",
        ),
    );

    // ctrl-i289-trailing-plain-text-stays-literal
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]a[[/cell]]\n",
            "[[/row]]\n",
            "tail\n",
            "[[/table]]",
        )),
        concat!(
            "<p>[[table]]<br />\n",
            "[[row]]<br />\n",
            "[[cell]]a[[/cell]]<br />\n",
            "[[/row]]<br />\n",
            "tail<br />\n",
            "[[/table]]</p>",
        ),
    );

    // i320-w52-s2-ctrl-01-trailing-row-scored-cell
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]a[[/cell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell_]]c[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "[[row]]<br />\n",
            "[[cell_]]c[[/cell]]<br />\n",
            "[[/row]]\n",
            "<table>\n",
            "<tr>\n",
            "<td>a</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );
}

#[test]
fn wikidot_explicit_table_merges_cross_row_unclosed_cell() {
    // i290-live-witness-cross-row-hcell-pairing
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]][[cell]]z[[/row]]\n",
            "[[row]]\n",
            "[[hcell_]]eps[[/hcell]]\n",
            "[[hcell]]theta[[/hcell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<table>\n",
            "<tr>\n",
            "<th>z[[/row]]<br />\n",
            "[[row]]<br />\n",
            "[[hcell_]]eps</th>\n",
            "<th>theta</th>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    // i290-cross-row-cell-closer-td
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]][[cell]]z[[/row]]\n",
            "[[row]]\n",
            "[[cell_]]eps[[/cell]]\n",
            "[[cell]]theta[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<table>\n",
            "<tr>\n",
            "<td>z[[/row]]<br />\n",
            "[[row]]<br />\n",
            "[[cell_]]eps</td>\n",
            "<td>theta</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    // i290-cross-row-followed-by-valid-row
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]][[cell]]z[[/row]]\n",
            "[[row]]\n",
            "[[hcell_]]eps[[/hcell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]after[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<table>\n",
            "<tr>\n",
            "<th>z[[/row]]<br />\n",
            "[[row]]<br />\n",
            "[[hcell_]]eps</th>\n",
            "</tr>\n",
            "<tr>\n",
            "<td>after</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    // i289-i290-combined
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]][[cell]]z[[/row]]\n",
            "[[row]]\n",
            "[[hcell_]]eps[[/hcell]]\n",
            "[[/row]]\n",
            "[[row_]]\n",
            "[[cell]]c[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "[[row_]]<br />\n",
            "[[cell]]c[[/cell]]<br />\n",
            "[[/row]]\n",
            "<table>\n",
            "<tr>\n",
            "<th>z[[/row]]<br />\n",
            "[[row]]<br />\n",
            "[[hcell_]]eps</th>\n",
            "</tr>\n",
            "</table>",
        ),
    );

    // ctrl-i290-unclosed-cell-no-closer-stays-literal
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]][[cell]]z[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<p>[[table]]<br />\n",
            "[[row]][[cell]]z[[/row]]<br />\n",
            "[[/table]]</p>",
        ),
    );

    // ctrl-i290-normal-two-row-table
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]a[[/cell]]\n",
            "[[hcell]]b[[/hcell]]\n",
            "[[/row]]\n",
            "[[row]]\n",
            "[[cell]]c[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<table>\n",
            "<tr>\n",
            "<td>a</td>\n",
            "<th>b</th>\n",
            "</tr>\n",
            "<tr>\n",
            "<td>c</td>\n",
            "</tr>\n",
            "</table>",
        ),
    );
}

#[test]
fn wikidot_refcorr156_trailing_and_leading_scored_row_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |raw_source: &str| {
        let mut source = raw_source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "i301-live-witness-trailing-scored-row-unclosed-cell",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row_]]\n",
                "[[cell]]b\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell]]a[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[row_]]<br />\n",
                "[[cell]]b<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        ),
        (
            "i301-trailing-scored-row-plain-text",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row_]]\n",
                "plain\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell]]a[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[row_]]<br />\n",
                "plain<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        ),
        (
            "i301-trailing-scored-row-closed-then-unclosed-cell",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row_]]\n",
                "[[cell]]b[[/cell]]\n",
                "[[cell]]c\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell]]a[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[row_]]<br />\n",
                "[[cell]]b[[/cell]]<br />\n",
                "[[cell]]c<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        ),
        (
            "ctrl-i301-valid-trailing-scored-row-still-hoists",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row_]]\n",
                "[[cell]]b[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[row_]]<br />\n",
                "[[cell]]b[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i302-live-witness-leading-scored-row-table-spaces",
            concat!(
                "[[table class=\"t\"]]\n",
                "[[row_]]\n",
                "lead\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]   \n",
                "[[table_]]\n",
                "[[/table]]",
            ),
            concat!(
                "<table class=\"t\">\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
                "<p><br />\n",
                "[[table_]]<br />\n",
                "[[/table]]</p>",
            ),
        ),
        (
            "i302-leading-scored-row-attributed-table-standalone",
            concat!(
                "[[table class=\"t\"]]\n",
                "[[row_]]\n",
                "lead\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<table class=\"t\">\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "ctrl-i302-attributeless-table-leading-scored-row-stays-literal",
            concat!(
                "[[table]]\n",
                "[[row_]]\n",
                "lead\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row_]]<br />\n",
                "lead<br />\n",
                "[[/row]]<br />\n",
                "[[row]]<br />\n",
                "[[cell]]a[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        ),
    ];

    for (id, source, expected) in cases {
        assert_eq!(render(source), expected, "{id}");
    }
}

#[test]
fn wikidot_refcorr160_tableadv_trailing_scored_cell_and_row_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |raw_source: &str| {
        let mut source = raw_source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };

    let cases = [
        (
            "i320-w51-s2-min-07-tableadv-trailing-invalid-row",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a\n\n",
                "b\n",
                "[[/cell]]  [[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]c[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[row]]<br />\n",
                "[[hcell_]]c[[/hcell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td><p>a</p><p>b</p></td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i326-w51-s2-min-14-tableadv-trailing-scored-cell-and-row",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[cell_]]b[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]c[[/hcell]]\n",
                "[[hcell]]d[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[cell_]]b[[/cell]][[row]]<br />\n",
                "[[hcell_]]c[[/hcell]]<br />\n",
                "[[hcell]]d[[/hcell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i320-w52-s2-ctrl-01-trailing-row-scored-cell",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell_]]c[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[row]]<br />\n",
                "[[cell_]]c[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i326-w52-s2-ctrl-02-single-row-trailing-scored-cell",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[cell_]]b[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[cell_]]b[[/cell]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i320-w52-s2-ctrl-03-attributed-table-trailing-row-scored-cell",
            concat!(
                "[[table style=\"width:100%\"]]\n",
                "[[row]]\n",
                "[[cell]]y[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[cell_ class=\"r1\"]]x[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[row]]<br />\n",
                "[[cell_ class=&quot;r1&quot;]]x[[/cell]]<br />\n",
                "[[/row]]\n",
                "<table style=\"width:100%\">\n",
                "<tr>\n",
                "<td>y</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "ctrl-i326-normal-two-row-table",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[hcell]]d[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "<tr>\n",
                "<th>d</th>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "ctrl-i326-trailing-row-unclosed-cell-stays-literal",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]c\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<p>[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell]]a[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[row]]<br />\n",
                "[[hcell_]]c<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        ),
        (
            "i320-control-table-cell-spaces-row",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a\n",
                "\n",
                "b\n",
                "[[/cell]]  [[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]c[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[row]]<br />\n",
                "[[hcell_]]c[[/hcell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td><p>a</p><p>b</p></td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
    ];

    for (id, source, expected) in cases {
        assert_eq!(render(source), expected, "{id}");
    }
}

#[test]
fn wikidot_refcorr166_tableadv_hoisted_blank_line_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |raw_source: &str| {
        let mut source = raw_source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };

    let cases = [
        (
            "i339-live-witness-hcell-hoist-blank",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[hcell]]a[[/hcell]]\n",
                "[[hcell_]]x\n",
                "\n",
                "y[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[hcell_]]xy[[/hcell]]\n",
                "<table>\n",
                "<tr>\n",
                "<th>a</th>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-variation-hcell-hoist-three-segments",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[hcell]]a[[/hcell]]\n",
                "[[hcell_]]x\n",
                "\n",
                "y\n",
                "\n",
                "z[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[hcell_]]x\n",
                "<p>y</p>\n",
                "z[[/hcell]]\n",
                "<table>\n",
                "<tr>\n",
                "<th>a</th>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-variation-cell-hoist-blank",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[cell_]]x\n",
                "\n",
                "y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[cell_]]xy[[/cell]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-variation-cell-hoist-three-segments",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[cell_]]x\n",
                "\n",
                "y\n",
                "\n",
                "z[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[cell_]]x\n",
                "<p>y</p>\n",
                "z[[/cell]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-variation-mid-cell-hoist-blank",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[cell_]]x\n",
                "\n",
                "y[[/cell]]\n",
                "[[cell]]b[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[cell_]]xy[[/cell]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<td>b</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-variation-inter-row-blank",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "x\n",
                "\n",
                "y\n",
                "[[row]]\n",
                "[[cell]]b[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "xy\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "<tr>\n",
                "<td>b</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-variation-trailing-invalid-row-blank",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]x\n",
                "\n",
                "y[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[row]]<br />\n",
                "[[hcell_]]xy[[/hcell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-variation-hcell-hoist-trailing-para",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[hcell]]a[[/hcell]]\n",
                "[[hcell_]]x\n",
                "\n",
                "y[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]\n",
                "\n",
                "after",
            ),
            concat!(
                "[[hcell_]]xy[[/hcell]]\n",
                "<table>\n",
                "<tr>\n",
                "<th>a</th>\n",
                "</tr>\n",
                "</table><p>after</p>",
            ),
        ),
        (
            "i339-control-normal-cell-blank-line",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]\n",
                "x\n",
                "\n",
                "y\n",
                "[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<td><p>x</p><p>y</p></td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-control-normal-cell-inline-blank",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]x\n",
                "\n",
                "y[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<td><p>x</p><p>y</p></td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-control-hcell-hoist-single-line",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[hcell]]a[[/hcell]]\n",
                "[[hcell_]]x[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[hcell_]]x[[/hcell]]\n",
                "<table>\n",
                "<tr>\n",
                "<th>a</th>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-extra-inter-row-three-segments",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "x\n",
                "\n",
                "y\n",
                "\n",
                "z\n",
                "[[row]]\n",
                "[[cell]]b[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "x\n",
                "<p>y</p>\n",
                "z\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "<tr>\n",
                "<td>b</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i339-extra-trailing-invalid-row-three-segments",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[/row]]\n",
                "[[row]]\n",
                "[[hcell_]]x\n",
                "\n",
                "y\n",
                "\n",
                "z[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "[[row]]<br />\n",
                "[[hcell_]]x\n",
                "<p>y</p>\n",
                "z[[/hcell]]<br />\n",
                "[[/row]]\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
    ];

    for (id, source, expected) in cases {
        assert_eq!(render(source), expected, "{id}");
    }
}

#[test]
fn wikidot_refcorr167_nested_invalid_inner_table_closes_outer_parity() {
    let render = |input: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = input.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = ftml::tokenize(&text);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };

    for (id, source, expected) in [
        (
            "i350-live-witness-nested-invalid-inner-table-closes-outer",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]\n",
                "[[table]]\n",
                "[[row]]\n",
                "[[cell_]]a[[/cell]]\n",
                "[[hcell]]b[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]\n",
                "[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<td>[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell_]]a</td>\n",
                "<th>b</th>\n",
                "</tr>\n",
                "</table>",
                "<p>[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]</p>",
            ),
        ),
        (
            "i350-variation-nested-invalid-inner-table-trailing-line",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]\n",
                "[[table]]\n",
                "[[row]]\n",
                "[[cell_]]a[[/cell]]\n",
                "[[hcell]]b[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]\n",
                "[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]\n",
                "after",
            ),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<td>[[table]]<br />\n",
                "[[row]]<br />\n",
                "[[cell_]]a</td>\n",
                "<th>b</th>\n",
                "</tr>\n",
                "</table>",
                "<p>[[/cell]]<br />\n",
                "[[/row]]<br />\n",
                "[[/table]]<br />\n",
                "after</p>",
            ),
        ),
        (
            "i350-control-valid-nested-table-still-nests",
            concat!(
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]\n",
                "[[table]]\n",
                "[[row]]\n",
                "[[cell]]a[[/cell]]\n",
                "[[hcell]]b[[/hcell]]\n",
                "[[/row]]\n",
                "[[/table]]\n",
                "[[/cell]]\n",
                "[[/row]]\n",
                "[[/table]]",
            ),
            concat!(
                "<table>\n",
                "<tr>\n",
                "<td>\n",
                "<table>\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<th>b</th>\n",
                "</tr>\n",
                "</table>\n",
                "</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
    ] {
        assert_eq!(render(source), expected, "{id}");
    }
}

#[test]
fn wikidot_refcorr176_crossed_cell_row_table_closers() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "i387-w61-s3-min-03-crossed-cell-row-table-close",
            "[[table]]\n[[row]]\n[[cell]]in1[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>in1[[/row]]<br />\n[[/table]]</td>\n</tr>\n</table>",
        ),
        (
            "i387-var-crossed-cell-then-second-row",
            "[[table]]\n[[row]]\n[[cell]]in1[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[row]]\n[[cell]]in2[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>in1[[/row]]<br />\n[[/table]]</td>\n</tr>\n<tr>\n<td>in2</td>\n</tr>\n</table>",
        ),
        (
            "i387-var-crossed-cell-row-single-table",
            "[[table]]\n[[row]]\n[[cell]]in1[[/row]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>in1[[/row]]</td>\n</tr>\n</table>",
        ),
        (
            "i387-var-crossed-hcell-row-table-close",
            "[[table]]\n[[row]]\n[[hcell]]hdr[[/row]]\n[[/table]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<th>hdr[[/row]]<br />\n[[/table]]</th>\n</tr>\n</table>",
        ),
        (
            "ctrl-i387-missing-outer-table-close",
            "[[table]]\n[[row]]\n[[cell]]in1[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]in1[[/row]]<br />\n[[/table]]<br />\n[[/cell]]<br />\n[[/row]]</p>",
        ),
    ];
    let mut failures = Vec::new();
    for (name, source, expected) in cases {
        let actual = render(source);
        if actual != expected {
            failures.push(format!(
                "{name}:\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
}

#[test]
fn wikidot_refcorr27_37_nested_table_cell_seams() {
    let render = |source: &str| {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let page_info = page_info();
        let tokens = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // refcorr27/tableadv-comment-indented-line & refcorr37/PROBE-TABLECELL-LEADING-SEAM
    let leading = render(
        "  [[table]]\n    [[row]]\n      [[cell style=\"border: 2px solid black\"]]  [!-- Begin Page 1--]\n        [[table]]\n          [[row]]\n            [[cell]]x[[/cell]]\n          [[/row]]\n          [!--add image 1 --]\n          [[row]]\n            [[cell]]y[[/cell]]\n          [[/row]]\n        [[/table]]\n      [[/cell]]  [!-- End Page 1--]\n    [[/row]]\n  [[/table]]",
    );
    assert_eq!(
        leading,
        "<table>\n<tr>\n<td style=\"border: 2px solid black\"><p><br /></p><table>\n<tr>\n<td>x</td>\n</tr>\n<tr>\n<td>y</td>\n</tr>\n</table></td>\n</tr>\n</table>",
        "refcorr27/tableadv-comment-indented-line",
    );

    // refcorr37/PROBE-TABLECELL C2 (explicit break lead) + C1/C3/C4 controls
    let c2 = render(
        "[[table]]\n[[row]]\n[[cell]]\n _\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
    );
    assert_eq!(
        c2,
        "<table>\n<tr>\n<td><p><br /></p><table>\n<tr>\n<td>inner</td>\n</tr>\n</table></td>\n</tr>\n</table>",
        "refcorr37/PROBE-TABLECELL C2",
    );
    for (label, src) in [
        (
            "C1-newline",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
        ),
        (
            "C3-blank",
            "[[table]]\n[[row]]\n[[cell]]\n\n[[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
        ),
        (
            "C4-sameline",
            "[[table]]\n[[row]]\n[[cell]][[table]]\n[[row]]\n[[cell]]inner[[/cell]]\n[[/row]]\n[[/table]][[/cell]]\n[[/row]]\n[[/table]]",
        ),
    ] {
        let actual = render(src);
        assert!(
            !actual.contains("<p><br /></p>"),
            "{label} control must not emit break paragraph: {actual}",
        );
    }

    // refcorr37/PROBE-TABLECELL-TRAILING-SEAM F1 + F2/F3/F4 controls
    let f1 = render(
        "[[table]]\n  [[row]]\n    [[cell]]\n      [[table]]\n      [[row]]\n      [[cell]]inner[[/cell]]\n      [[/row]]\n      [[/table]]  \n    [[/cell]]\n  [[/row]]\n[[/table]]",
    );
    assert_eq!(
        f1,
        "<table>\n<tr>\n<td><table>\n<tr>\n<td>inner</td>\n</tr>\n</table><p><br /></p></td>\n</tr>\n</table>",
        "refcorr37/PROBE-TABLECELL-TRAILING-SEAM F1",
    );
    for (label, src) in [
        (
            "F2-nospaces",
            "[[table]]\n  [[row]]\n    [[cell]]\n      [[table]]\n      [[row]]\n      [[cell]]inner[[/cell]]\n      [[/row]]\n      [[/table]]\n    [[/cell]]\n  [[/row]]\n[[/table]]",
        ),
        (
            "F3-noindent",
            "[[table]]\n  [[row]]\n    [[cell]]\n      [[table]]\n      [[row]]\n      [[cell]]inner[[/cell]]\n      [[/row]]\n      [[/table]]  \n[[/cell]]\n  [[/row]]\n[[/table]]",
        ),
        (
            "F4-comment-nospaces",
            "[[table]]\n  [[row]]\n    [[cell]]\n      [[table]]\n      [[row]]\n      [[cell]]inner[[/cell]]\n      [[/row]]\n      [[/table]][!-- x --]\n    [[/cell]]\n  [[/row]]\n[[/table]]",
        ),
    ] {
        let actual = render(src);
        assert!(
            !actual.contains("<p><br /></p>"),
            "{label} control must not emit trailing break paragraph: {actual}",
        );
    }
}

#[test]
fn wikidot_refcorr36_f1000_cell_rejects_unmatched_trailing_closer() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let page_info = page_info();
    let source = "[[table]]\n[[row]]\n[[cell style=\"text-align: center;\"]]\n\n[[size smaller]][[collapsible show=\"+ show\" hide=\"- hide\"]][[/size]]\n||a||\n[[/collapsible]]\n\n[[/cell]][[/row]]\n\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]";
    let tokens = ftml::tokenize(source);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    // Superseded by REFCORR358 (ce06): outer table renders and fosters the
    // trailing unmatched closers before `<table>`.
    assert!(
        html.starts_with(
            "<br />\n[[/collapsible]]<br />\n[[/cell]]<br />\n[[/row]]\n<table>"
        ),
        "REFCORR358 ce06 must foster trailing closers before <table>: {html}",
    );
    assert!(
        html.contains("<div class=\"collapsible-block-content\"><br />\n<table class=\"wiki-content-table\">"),
        "REFCORR358 ce06 inner collapsible must still render: {html}",
    );
}

#[test]
fn wikidot_refcorr50_54_inter_row_blank_line_foster_break() {
    let render = |source: &str| {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let page_info = page_info();
        let tokens = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // refcorr50/tableadv-t4 (root)
    let t4 = render(
        "shape T4 rawspace-root\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n\n@@ @@\n\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
    );
    assert!(
        t4.contains("<p>shape T4 rawspace-root</p><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>\n<table>"),
        "refcorr50/tableadv-t4: {t4}",
    );

    // refcorr50/tableadv-t5 & refcorr54/exact-springfestival-projection (collapsible + UTF-8 hcell)
    let t5 = render(
        "[[collapsible show=\"+T\"]]\n[[table]]\n[[row]]\n[[hcell]]基本信息[[/hcell]]\n[[/row]]\n\n@@ @@\n\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]\n[[/collapsible]]",
    );
    assert!(
        t5.contains("<div class=\"collapsible-block-content\"><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>\n<table>"),
        "refcorr50/tableadv-t5 + refcorr54 UTF-8 hcell: {t5}",
    );

    // Controls: single-newline inter-row gap must NOT add a leading <br />
    let ctrl_zwsp = render(
        "shape T2\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n\u{200b}[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
    );
    assert!(
        !ctrl_zwsp.contains("<br />"),
        "control single-newline zwsp must not emit <br />: {ctrl_zwsp}",
    );
    let ctrl_raw_noblank = render(
        "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n@@ @@\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
    );
    assert!(
        !ctrl_raw_noblank.contains("<br />"),
        "control single-newline rawspace must not emit <br />: {ctrl_raw_noblank}",
    );
}

#[test]
fn wikidot_refcorr186_trailing_scored_row_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |raw_source: &str| {
        let mut source = raw_source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "i417-min-01-row-scored-cell",
            "[[table]]\n[[row]]\n[[hcell]]H[[/hcell]]\n[[/row]]\n[[row_]]\n[[cell_]]C[[/cell]]\n[[/row]]\n[[/table]]",
            "[[row_]]<br />\n[[cell_]]C[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<th>H</th>\n</tr>\n</table>",
        ),
        (
            "i417-min-02-row-scored-hcell",
            "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_]]\n[[hcell_]]B[[/hcell]]\n[[/row]]\n[[/table]]",
            "[[row_]]<br />\n[[hcell_]]B[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "i417-min-03-row-scored-cell-attrs-mismatched",
            "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_]]\n[[cell_ style=\"color:red\"]]Scored[[/cell]]\n[[cell]]Mismatched[[/hcell]]\n[[/row]]\n[[/table]]",
            "[[row_]]<br />\n[[cell_ style=&quot;color:red&quot;]]Scored[[/cell]]<br />\n[[cell]]Mismatched[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "i417-var-01-two-trailing-scored-rows",
            "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_]]\n[[cell_]]B[[/cell]]\n[[/row]]\n[[row_]]\n[[hcell_]]C[[/hcell]]\n[[/row]]\n[[/table]]",
            "[[row_]]<br />\n[[cell_]]B[[/cell]]<br />\n[[/row]]<br />\n[[row_]]<br />\n[[hcell_]]C[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "i417-var-02-trailing-scored-row-plain-cell-closer",
            "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_ class=\"r2\"]]\nplain[[/cell]]\n[[/row]]\n[[/table]]",
            "[[row_ class=&quot;r2&quot;]]<br />\nplain[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "ctrl-i417-trailing-scored-row-unclosed-scored-cell",
            "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[row_]]\n[[cell_]]C\n[[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/row]]<br />\n[[row_]]<br />\n[[cell_]]C<br />\n[[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "ctrl-i417-only-scored-row-with-scored-cell",
            "[[table]]\n[[row_]]\n[[cell_]]C[[/cell]]\n[[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row_]]<br />\n[[cell_]]C[[/cell]]<br />\n[[/row]]<br />\n[[/table]]</p>",
        ),
    ];

    let mut failures = Vec::new();
    for (case_id, input, expected) in cases {
        let actual = render(input);
        if actual != expected {
            failures.push(format!(
                "{case_id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr186 #417 mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn wikidot_refcorr199_tableadv_nested_and_duplicate_openers_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "i460-unclosed-nested-table",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]a</td>\n</tr>\n</table>",
        ),
        (
            "i460-var-hcell",
            "[[table]]\n[[row]]\n[[hcell]]\n[[table]]\n[[row]]\n[[hcell]]a[[/hcell]]\n[[/row]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<th>[[table]]<br />\n[[row]]<br />\n[[hcell]]a</th>\n</tr>\n</table>",
        ),
        (
            "i460-var-no-inner-table",
            "[[table]]\n[[row]]\n[[cell]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[row]]<br />\n[[cell]]a</td>\n</tr>\n</table>",
        ),
        (
            "i460-var-inline-closers",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]][[/row]]\n[[/table]]",
            "[[/cell]][[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]a</td>\n</tr>\n</table>",
        ),
        (
            "i460-var-two-rows-then-unclosed",
            "[[table]]\n[[row]]\n[[cell]]x[[/cell]]\n[[/row]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>x</td>\n</tr>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]a</td>\n</tr>\n</table>",
        ),
        (
            "i460-ctrl-extra-row-only",
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]a[[/cell]]<br />\n[[/row]]<br />\n[[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "i460-ctrl-trailing-cell-only",
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/cell]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]a[[/cell]]<br />\n[[/row]]<br />\n[[/cell]]<br />\n[[/table]]</p>",
        ),
        (
            "i460-ctrl-closed-nested-table",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>a</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
        ),
        (
            "i461-dup-opener-trailing-text",
            "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb\n[[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\n[[/table]]</p>",
        ),
        (
            "i461-var-spaced-dup-trailing-text",
            "[[table]] [[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb\n[[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\n[[/table]]</p>",
        ),
        (
            "i461-var-trailing-same-line",
            "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb[[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b[[/table]]</p>",
        ),
        (
            "i461-var-multiline-trailing",
            "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb\nc\n[[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\nc<br />\n[[/table]]</p>",
        ),
        (
            "i461-ctrl-blank-line-before-closer",
            "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nb\n\n[[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b</p><p>[[/table]]</p>",
        ),
        (
            "i461-ctrl-no-trailing-text",
            "[[table]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]</p>",
        ),
    ];

    let mut failures = Vec::new();
    for (case_id, input, expected) in cases {
        let actual = render(input);
        if actual != expected {
            failures.push(format!(
                "{case_id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr199 #460/#461 mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn wikidot_refcorr202_tableadv_triple_and_nested_div_parity() {
    let render = |input: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "i470-triple-opener-witness",
            "[[table]]\n[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]\n[[/table]]",
            "<p>[[table]]<br />\n[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]<br />\n[[/table]]</p>",
        ),
        (
            "i470-var-triple-with-trailing-text",
            "[[table]]\n[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\nb\n[[/table]]\nc\n[[/table]]",
            "<p>[[table]]<br />\n[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\n[[/table]]<br />\nc<br />\n[[/table]]</p>",
        ),
        (
            "i470-var-quadruple-openers",
            "[[table]]\n[[table]]\n[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]\n[[/table]]\n[[/table]]",
            "<p>[[table]]<br />\n[[table]]<br />\n[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]<br />\n[[/table]]<br />\n[[/table]]</p>",
        ),
        (
            "i470-var-spaced-triple-openers",
            "[[table]] [[table]] [[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]][[/table]][[/table]]",
            "<p>[[table]] [[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]][[/table]]</p>",
        ),
        (
            "i470-var-blank-line-in-triple",
            "[[table]]\n[[table]]\n\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]\n[[/table]]",
            "<p>[[table]]<br />\n[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]<br />\n[[/table]]</p>",
        ),
        (
            "i470-ctrl-adjacent-triple-openers",
            "[[table]][[table]][[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]][[/table]][[/table]]",
            "<p>[[table]][[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]][[/table]]</p>",
        ),
        (
            "i470-ctrl-double-opener-trailing",
            "[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\nb\n[[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>b<br />\n[[/table]]</p>",
        ),
        (
            "i470-ctrl-attributed-outer-triple",
            "[[table class=\"x\"]]\n[[table]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/table]]\n[[/table]]",
            "<table class=\"x\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/table]]<br />\n[[/table]]</p>",
        ),
        (
            "i471-unclosed-middle-div-witness",
            "[[table]]\n[[row]]\n[[cell]]\n[[div_]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div><table>\n<tr>\n<td>[[table]]<br />\n[[row]][[cell]]a</td>\n</tr>\n</table></div></td>\n</tr>\n</table>",
        ),
        (
            "i471-var-unscored-div",
            "[[table]]\n[[row]]\n[[cell]]\n[[div]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div><table>\n<tr>\n<td>[[table]]<br />\n[[row]][[cell]]a</td>\n</tr>\n</table></div></td>\n</tr>\n</table>",
        ),
        (
            "i471-var-span-around-unclosed",
            "[[table]]\n[[row]]\n[[cell]]\n[[span_]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/span]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]][[cell]]a</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
        ),
        (
            "i471-var-two-level-div-unclosed",
            "[[table]]\n[[row]]\n[[cell]]\n[[div_]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div>[[table]]<br />\n[[row]]<br />\n[[cell]]a</div></td>\n</tr>\n</table>",
        ),
        (
            "i471-var-hcell-div-unclosed",
            "[[table]]\n[[row]]\n[[hcell]]\n[[div_]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/div]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div><table>\n<tr>\n<td>[[table]]<br />\n[[row]][[cell]]a</td>\n</tr>\n</table></div></td>\n</tr>\n</table>",
        ),
        (
            "i471-ctrl-closed-middle-div",
            "[[table]]\n[[row]]\n[[cell]]\n[[div_]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><div><table>\n<tr>\n<td>a</td>\n</tr>\n</table></div></td>\n</tr>\n</table>",
        ),
        (
            "i471-ctrl-div-trailing-row-only",
            "[[table]]\n[[row]]\n[[cell]]\n[[div_]]\na\n[[/cell]]\n[[/row]]\n[[/div]]\n[[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]</p><div>a<br />\n[[/cell]]<br />\n[[/row]]</div><br />\n[[/row]]<br />\n[[/table]]",
        ),
    ];

    let mut failures = Vec::new();
    for (case_id, input, expected) in cases {
        let actual = render(input);
        if actual != expected {
            failures.push(format!(
                "{case_id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr202 #470/#471 mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn wikidot_refcorr205_size_divalign_and_tableadv_unclosed_parity() {
    let render = |input: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokens = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "rc205-01",
            "[[size 130%]]Start\n[[=]]\nMiddle[[/size]]\n[[/=]]",
            "<p><span style=\"font-size:130%;\">Start<br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">Middle</span></p></div>",
        ),
        (
            "rc205-02",
            "[[size 130%]]Start\n[[=]]\nMiddle\n[[/=]]\nEnd[[/size]]",
            "<p><span style=\"font-size:130%;\">Start<br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">Middle</span></p></div><span style=\"font-size:130%;\"><br />\nEnd</span>",
        ),
        (
            "rc205-03",
            "[[span style=\"color:red\"]]Start\n[[=]]\nMiddle[[/span]]\n[[/=]]",
            "<p><span style=\"color:red\">Start<br /></span></p><div style=\"text-align: center;\"><span style=\"color:red\"><br />\n<br /></span><p><span style=\"color:red\">Middle</span></p></div>",
        ),
        (
            "rc205-04",
            "[[size 120%]]Line 1\nLine 2\n[[=]]\nCentered[[/size]]\n[[/=]]",
            "<p><span style=\"font-size:120%;\">Line 1<br />\nLine 2<br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:120%;\"><br />\n<br /></span><p><span style=\"font-size:120%;\">Centered</span></p></div>",
        ),
        (
            "rc205-05",
            "[[>]]\nRight\n[[/>]]\n[[size 110%]]Start\n[[=]]\nCenter\n[[/=]]\nEnd[[/size]]",
            "<div style=\"text-align: right;\"><p>Right</p></div><br />\n<span style=\"font-size:110%;\">Start<br /></span><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">Center</span></p></div><span style=\"font-size:110%;\"><br />\nEnd</span>",
        ),
        (
            "rc205-06",
            "[[size 130%]]\n[[=]]\nMiddle[[/size]]\n[[/=]]",
            "<p><span style=\"font-size:130%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">Middle</span></p></div>",
        ),
        (
            "rc205-07",
            "[[div]]\n[[size 130%]]Start\n[[=]]\nMiddle[[/size]]\n[[/=]]\n[[/div]]",
            "<div><p><span style=\"font-size:130%;\">Start<br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">Middle</span></p></div></div>",
        ),
        (
            "rc205-08",
            "[[table]]\n[[row]]\n[[cell]]\n[[collapsible show=\"+ C\" hide=\"- C\"]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;C</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;C</a></div><div class=\"collapsible-block-content\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p></div></div></div></td>\n</tr>\n</table>",
        ),
        (
            "rc205-09",
            "[[table]]\n[[row]]\n[[cell]]\n[[collapsible show=\"+ Outer\" hide=\"- Outer\"]]\n[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]deep[[/cell]]\n[[/row]]\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;Outer</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;Outer</a></div><div class=\"collapsible-block-content\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]<br />\n[[table]]<br />\n[[row]]<br />\n[[cell]]deep</p></div></div></div></td>\n</tr>\n</table>",
        ),
        // Deferred: rc205-10 (unclosed nested table inside [[tabview]]/[[tab]])
        // requires out-of-ownership `src/parsing/rule/impls/block/blocks/tabs.rs`
        // to yield to enclosing table cell/row closers before `table.rs` sees
        // the post-row closer gap.
        (
            "rc205-11",
            "[[table]]\n[[row]]\n[[cell]]\n[[=]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/=]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div style=\"text-align: center;\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p></div></td>\n</tr>\n</table>",
        ),
        (
            "rc205-12",
            "[[table]]\n[[row]]\n[[hcell]]\n[[collapsible show=\"+ H\" hide=\"- H\"]]\n[[table]]\n[[row]]\n[[hcell]]hdr[[/hcell]]\n[[/row]]\n[[/collapsible]]\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<th><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;H</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;H</a></div><div class=\"collapsible-block-content\"><p>[[table]]<br />\n[[row]]<br />\n[[hcell]]hdr</p></div></div></div></th>\n</tr>\n</table>",
        ),
        (
            "rc205-13",
            "[[table]]\n[[row]]\n[[cell]]\n[[collapsible show=\"+ S\" hide=\"- S\"]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/collapsible]]\n[[/cell]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]",
            "<br />\n[[/cell]]<br />\n[[cell]]b[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;S</a></div><div class=\"collapsible-block-content\"><p>[[table]]<br />\n[[row]]<br />\n[[cell]]a</p></div></div></div></td>\n</tr>\n</table>",
        ),
        (
            "rc205-14",
            "[[table]]\n[[row]]\n[[cell]]\n[[collapsible show=\"+ OK\" hide=\"- OK\"]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;OK</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;OK</a></div><div class=\"collapsible-block-content\"><table>\n<tr>\n<td>a</td>\n</tr>\n</table></div></div></div></td>\n</tr>\n</table>",
        ),
    ];

    let mut failures = Vec::new();
    for (case_id, input, expected) in cases {
        let actual = render(input);
        if actual != *expected {
            failures.push(format!(
                "{case_id}:\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr205 #477/#479 mismatches:\n{}",
        failures.join("\n")
    );
}

fn assert_saved_table_recovery_capture(case: &str) {
    let captures: serde_json::Value = serde_json::from_str(include_str!(
        "../fixtures/wikidot-table-recovery-cap3147.json"
    ))
    .unwrap();
    let capture = &captures[case];
    let source = capture["source"].as_str().unwrap();
    let expected = capture["live_html"].as_str().unwrap();
    assert_eq!(
        render(source).replace("</table>\n<", "</table><"),
        expected.replace("</table>\n<", "</table><"),
    );
}

#[test]
fn wikidot_flat_table_recovery_before_inline_tail() {
    assert_saved_table_recovery_capture("flat-a");
}

#[test]
fn wikidot_inter_row_table_split_moves_the_break_to_the_front() {
    assert_saved_table_recovery_capture("flat-b");
}

#[test]
fn wikidot_inter_row_table_split_two_line_gap() {
    assert_saved_table_recovery_capture("line-541");
}

#[test]
fn wikidot_head_backtracking_recovery_multiline_skipped_span() {
    assert_saved_table_recovery_capture("v1-multiline-trims");
}

#[test]
fn wikidot_head_backtracking_recovery_non_text_skipped_span() {
    assert_saved_table_recovery_capture("v2-div-decline");
}

#[test]
fn wikidot_refcorr239_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc239-01",
            "[[table]]\nstray\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/table]]",
            "<p>[[table]]<br />\nstray</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
        ),
        (
            "rc239-02",
            "[[table]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        ),
        (
            "rc239-03",
            "[[table]]\n[[row]]\n[[hcell]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/hcell]]\n[[cell]]unclosed\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>[[table]][[row]][[cell]]x</td>\n</tr>\n</table><p>[[/hcell]]<br />\n[[cell]]unclosed<br />\n[[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc239-04",
            "[[table]]\nstray-top\n[[row]]\nstray-row\n[[hcell]]\n[[table]][[row]][[cell]]nested[[/cell]][[/row]][[/table]]\n[[/hcell]]\n[[cell]]unclosed-cell\n[[/row]]\n[[/table]]",
            "<p>[[table]]<br />\nstray-top<br />\n[[row]]<br />\nstray-row<br />\n[[hcell]]</p><table>\n<tr>\n<td>nested</td>\n</tr>\n</table><p>[[/hcell]]<br />\n[[cell]]unclosed-cell<br />\n[[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc239-05",
            "[[table]]\nstray\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "<p>[[table]]<br />\nstray</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        ),
        (
            "rc239-06",
            "[[table class=\"outer\"]]\nstray\n[[table class=\"inner\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/table]]",
            "<table class=\"outer\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
        ),
        (
            "rc239-07",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]][[row]][[hcell]]x[[/hcell]][[/row]][[/table]]\n[[/cell]]\n[[cell]]unclosed\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<th>[[table]][[row]][[hcell]]x</th>\n</tr>\n</table><p>[[/cell]]<br />\n[[cell]]unclosed<br />\n[[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc239-08",
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]\n[[/table]]",
            "[[table]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table><p>[[/table]]</p>",
        ),
        (
            "rc239-09",
            "[[table]]\nstray1\n[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]\nstray2\n[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]\n[[/table]]",
            "<p>[[table]]<br />\nstray1</p><table>\n<tr>\n<td>a</td>\n</tr>\n</table><p>stray2</p><table>\n<tr>\n<td>b</td>\n</tr>\n</table><p>[[/table]]</p>",
        ),
        (
            "rc239-10",
            "[[table]]\nstray\n[[table]][[row]][[cell]][[table]][[row]][[cell]]deep[[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]\n[[/table]]",
            "<p>[[table]]<br />\nstray</p><table>\n<tr>\n<td>\n<table>\n<tr>\n<td>deep</td>\n</tr>\n</table>\n</td>\n</tr>\n</table><p>[[/table]]</p>",
        ),
        (
            "rc239-11",
            "[[table]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/table]]",
            "<p>[[table]]</p><table>\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
        ),
        (
            "rc239-12",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>x</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr248_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc248-01",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc248-02",
            "[[table]]\n[[row]][[hcell style=\"width:50%\" class=\"hc\"]]H[[/hcell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell colspan=\"2\"]]\n|| a || b ||\n[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]]\n<table>\n<tr>\n<th class=\"hc\" style=\"width:50%\">H</th>\n</tr>\n<tr>\n<td colspan=\"2\">\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
        ),
        (
            "rc248-03",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]][[cell]]a[[/cell]][[/row]]<br />\n[[row]][[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc248-04",
            "[[table]]\n[[row]][[/row]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]][[/row]]<br />\n[[row]][[cell]]a[[/cell]][[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc248-05",
            "[[table class=\"t\"]]\n[[row]][[/row]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[/table]]",
            "<table class=\"t\">\n<tr>\n<td>a</td>\n</tr>\n</table>",
        ),
        (
            "rc248-06",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]]   \n[[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
            "[[row]]<br />\n[[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc248-07",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]]<br />\n[[row]][[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc248-08",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]]loose[[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
            "[[row]]loose[[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc248-09",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row style=\"color:red\"]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
            "[[row style=&quot;color:red&quot;]][[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc248-10",
            "[[table]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[cell_]]c[[/cell]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[cell_]]c[[/cell]][[/row]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc248-11",
            "[[table class=\"t\"]]\n[[row]][[cell]]a[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]b[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]]\n<table class=\"t\">\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "rc248-12",
            "[[table]][[row]][[cell]]\n[[table]]\n[[row]][[cell]]in1[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]in2[[/cell]][[/row]]\n[[/table]]\n[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td>[[row]][[/row]]\n<table>\n<tr>\n<td>in1</td>\n</tr>\n<tr>\n<td>in2</td>\n</tr>\n</table></td>\n</tr>\n</table>",
        ),
        (
            "rc248-13",
            "[[table]]\n[[row]][[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]][[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc248-14",
            "[[table]]\n[[row]][[cell]]1[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]2[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell]]3[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]][[row]][[/row]]\n<table>\n<tr>\n<td>1</td>\n</tr>\n<tr>\n<td>2</td>\n</tr>\n<tr>\n<td>3</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr251_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc251-01",
            "[[table class=\"t1\"]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[cell_]]X[[/cell]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[cell_]]X[[/cell]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
        ),
        (
            "rc251-02",
            "[[table class=\"t1\"]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[hcell_ style=\"color:red\"]]X[[/hcell]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[hcell_ style=&quot;color:red&quot;]]X[[/hcell]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
        ),
        (
            "rc251-03",
            "[[table class=\"t1\"]]\n[[row]][[cell_ style=\"color:red\"]]X[[/cell]][[/row]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[/table]]",
            "<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "rc251-04",
            "[[table class=\"t1\"]]\n[[row]][[cell_]]L[[/cell]][[/row]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[cell_]]M[[/cell]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[cell_]]M[[/cell]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
        ),
        (
            "rc251-05",
            "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "rc251-06",
            "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]]loose[[/row]]\n[[row]][[hcell_]]Z[[/hcell]][[/row]]\n[[/table]]",
            "[[row]]loose[[/row]]<br />\n[[row]][[hcell_]]Z[[/hcell]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "rc251-07",
            "[[table class=\"t1\"]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[/row]]\n[[row]][[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]]<br />\n[[row]][[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "rc251-08",
            "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row_]]bad[[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[/table]]",
            "[[row_]]bad[[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
        ),
        (
            "rc251-09",
            "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[row]][[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]][[cell]]A[[/cell]][[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]<br />\n[[row]][[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc251-10",
            "[[table]]\n[[row]][[/row]]\n[[row]][[cell_]]Z[[/cell]][[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]][[/row]]<br />\n[[row]][[cell_]]Z[[/cell]][[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc251-11",
            "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>X</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
        ),
        (
            "rc251-12",
            "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]]\n[[row class=\"r2\"]][[cell]]X[[/cell]][[/row]]\n[[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n<tr class=\"r2\">\n<td>X</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
        ),
        (
            "rc251-13",
            "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
            "[[row]][[row]][[/row]][[/row]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<td>X</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
        ),
        (
            "rc251-14",
            "[[table]]\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc251-15",
            "[[table]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]][[cell]]A[[/cell]][[/row]]<br />\n[[row]][[row]][[cell]]X[[/cell]][[/row]][[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc251-16",
            "[[table class=\"t1\"]]\n[[row]][[cell]]A[[/cell]][[/row]]\n[[row class=\"outer\"]][[row]][[hcell]]H[[/hcell]][[cell]]X[[/cell]][[/row]][[/row]]\n[[row]][[cell]]B[[/cell]][[/row]]\n[[/table]]",
            "[[row class=&quot;outer&quot;]][[/row]]\n<table class=\"t1\">\n<tr>\n<td>A</td>\n</tr>\n<tr>\n<th>H</th>\n<td>X</td>\n</tr>\n<tr>\n<td>B</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_nested_failed_table_post_table_and_sibling_cells_refcorr272() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "rc272-01",
            "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]

[[span_]]sp[[/span]]
[[/cell]][[/row]][[/table]]",
            "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
<span>sp</span>[[/cell]][[/row]]</td>
</tr>
</table>",
        ),
        (
            "rc272-02",
            "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]in1[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]

[[table]][[row]][[cell]]in2[[/cell]][[/row]][[/table]]
[[/cell]][[/row]][[/table]]",
            "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>in1</td>
</tr>
</table>
<table>
<tr>
<td>in2</td>
</tr>
</table>
[[/cell]][[/row]]</td>
</tr>
</table>",
        ),
        (
            "rc272-03",
            "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]

[[span]]sp[[/span]]
[[/cell]][[/row]][[/table]]",
            "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
<span>sp</span><br />
[[/cell]][[/row]]</td>
</tr>
</table>",
        ),
        (
            "rc272-04",
            "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]
[[/cell]][[cell]]c2[[/cell]][[/row]][[/table]]",
            "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
[[/cell]][[cell]]c2[[/cell]][[/row]]</td>
</tr>
</table>",
        ),
        (
            "rc272-05",
            "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]
[[/cell]][[hcell]]h2[[/hcell]][[/row]][[/table]]",
            "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
[[/cell]][[hcell]]h2[[/hcell]][[/row]]</td>
</tr>
</table>",
        ),
        (
            "rc272-06",
            "[[table]][[row]][[cell]]
[[table_]][[row_]][[cell_]]
[[table]][[row]][[cell]]inner[[/cell]][[/row]]stray[[/table]]
[[/cell]][[/row]][[/table]]
[[/cell]][[/row]][[row]][[cell]]r2[[/cell]][[/row]][[/table]]",
            "<table>
<tr>
<td><p>[[table_]][[row_]][[cell_]]</p>
stray[[/table]]
<table>
<tr>
<td>inner</td>
</tr>
</table>
[[/cell]][[/row]]</td>
</tr>
<tr>
<td>r2</td>
</tr>
</table>",
        ),
    ];

    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr290_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc290-14",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfter\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfter<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc290-15",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/hcell]]\n[[/row]]\n[[/table]]\nAfter\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<th><table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfter<br />\n[[/cell]]</th>\n</tr>\n</table>",
        ),
        (
            "rc290-16",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[collapsible show=\"S\" hide=\"H\"]]\nInside coll\n[[/collapsible]]\n[[/collapsible]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p>Inside coll</p></div></div></div><br />\n[[/collapsible]]<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc290-17",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[cell]]Cell2[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\n[[/cell]]</td>\n<td>Cell2</td>\n</tr>\n</table>",
        ),
        (
            "rc290-18",
            "[[table]]\n[[row]]\n[[cell]]Top[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[/cell]]\n<table>\n<tr>\n<td>Top</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr291_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc291-07",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/row]]\n[[/row]]\n[[/table]]\n[[/table]]\nAfterRow\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[/row]]<br />\n[[/table]]<br />\n[[/table]]<br />\nAfterRow<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]Inner</td>\n</tr>\n</table>",
        ),
        (
            "rc291-08",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/row]]\n[[/row]]\n[[/table]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[/row]]<br />\n[[/table]]<br />\n[[/table]]<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]Inner</td>\n</tr>\n</table>",
        ),
        (
            "rc291-09",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/row]]\n[[/row]]\n[[/table]]\n[[/table]]\nAfterH\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "[[/row]]<br />\n[[/table]]<br />\n[[/table]]<br />\nAfterH<br />\n[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>[[table]]<br />\n[[row]]<br />\n[[cell]]Inner</td>\n</tr>\n</table>",
        ),
        (
            "rc291-10",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[table]]\n[[row]]\n[[cell]]Second[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\n</td>\n</tr>\n</table><table>\n<tr>\n<td>Second</td>\n</tr>\n</table>",
        ),
        (
            "rc291-11",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterTwo\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterTwo<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc291-12",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterThree\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>[[/cell]]<br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterThree<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc291-13",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]][[/cell]]\n[[/row]]\n[[/table]]\nAfterSame\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterSame<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc291-14",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/hcell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterHC\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<th>[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterHC<br />\n[[/cell]]</th>\n</tr>\n</table>",
        ),
        (
            "rc291-15",
            "[[table]]\n[[row]]\n[[cell]]Top[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[/cell]]<br />\n[[/cell]]\n<table>\n<tr>\n<td>Top</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr292_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc292-01",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterBlank\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterBlank<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc292-02",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n\n\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterTriple\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterTriple<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc292-03",
            "[[table]]\n[[row]]\n[[hcell]]\n[[table]]\n[[row]]\n[[hcell]]InnerH[[/hcell]]\n[[/hcell]]\n\n[[/hcell]]\n[[/row]]\n[[/table]]\nAfterBlankH\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<th><br />\n[[/hcell]]\n<table>\n<tr>\n<th>InnerH</th>\n</tr>\n</table>\nAfterBlankH<br />\n[[/hcell]]</th>\n</tr>\n</table>",
        ),
        (
            "rc292-04",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterSingle\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterSingle<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc292-05",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n\n[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterThree\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><br />\n[[/cell]]<br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterThree<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc292-06",
            "[[table]]\n[[row]]\n[[cell]]\nBeforeStrayRow\n[[row]][[cell]]StrayInCell[[/cell]][[/row]]\nAfterStrayRow\n[[/cell]]\n[[/row]]\n[[/table]]",
            "AfterStrayRow<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>BeforeStrayRow<br />\n[[row]][[cell]]StrayInCell</td>\n</tr>\n</table>",
        ),
        (
            "rc292-07",
            "[[table]]\n[[row]]\n[[hcell]]\nBeforeStrayH\n[[row]][[hcell]]StrayHInCell[[/hcell]][[/row]]\nAfterStrayH\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "AfterStrayH<br />\n[[/hcell]]<br />\n[[/row]]\n<table>\n<tr>\n<th>BeforeStrayH<br />\n[[row]][[hcell]]StrayHInCell</th>\n</tr>\n</table>",
        ),
        (
            "rc292-08",
            "[[table]]\n[[row]]\n[[cell]]\nBeforeBold\n[[row]][[cell]]InCell[[/cell]][[/row]]\n**BoldAfter**\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<strong>BoldAfter</strong><br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>BeforeBold<br />\n[[row]][[cell]]InCell</td>\n</tr>\n</table>",
        ),
        (
            "rc292-09",
            "[[table]]\n[[row]]\n[[cell]]\nBeforeMulti\n[[row]][[cell]]InCell[[/cell]][[/row]]\nAfterLine1\nAfterLine2\n[[/cell]]\n[[/row]]\n[[/table]]",
            "AfterLine1<br />\nAfterLine2<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>BeforeMulti<br />\n[[row]][[cell]]InCell</td>\n</tr>\n</table>",
        ),
        (
            "rc292-10",
            "[[table]]\n[[row]]\n[[cell]]NormalCell[[/cell]]\n[[/row]]\nLooseText\n[[/cell]]\n[[/row]]\n[[/table]]",
            "LooseText<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>NormalCell</td>\n</tr>\n</table>",
        ),
        (
            "rc292-11",
            "[[table]]\n[[row]]\n[[cell]]NormalCell[[/cell]]\n[[/row]]\nLooseText\n[[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]NormalCell[[/cell]]<br />\n[[/row]]<br />\nLooseText<br />\n[[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "rc292-12",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]\nInnerBefore\n[[row]][[cell]]InnerStray[[/cell]][[/row]]\nInnerAfter\n[[/cell]]\n[[/row]]\n[[/table]]\nOuterAfter\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>InnerAfter\n<table>\n<tr>\n<td>InnerBefore<br />\n[[row]][[cell]]InnerStray</td>\n</tr>\n</table>\nOuterAfter<br />\n[[/cell]]<br />\n[[/row]]</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr296_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc296-01",
            "[[table]]\n[[row]]\n[[cell]]\nTop\n[[row]][[cell]]Mid[[/cell]][[/row]]\n[[span style=\"color:red\"]]red[[/span]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<span style=\"color:red\">red</span><br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>Top<br />\n[[row]][[cell]]Mid</td>\n</tr>\n</table>",
        ),
        (
            "rc296-02",
            "[[table]]\n[[row]]\n[[cell]]\nTop\n[[row]][[cell]]Mid[[/cell]][[/row]]\n//ital// [[span style=\"color:red\"]]red[[/span]] [[#expr 2+3]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<em>ital</em><span style=\"color:red\">red</span>5<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>Top<br />\n[[row]][[cell]]Mid</td>\n</tr>\n</table>",
        ),
        (
            "rc296-03",
            "[[table]]\n[[row]]\n[[cell]]\nTopS\n[[row]][[cell]]MidS[[/cell]][[/row]]\n[[size 80%]]small[[/size]] [[button print text=\"P\"]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<span style=\"font-size:80%;\">small</span><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.printClick(event)\">P</a><br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>TopS<br />\n[[row]][[cell]]MidS</td>\n</tr>\n</table>",
        ),
        (
            "rc296-04",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]\nInTop\n[[row]][[cell]]InMid[[/cell]][[/row]]\n[[span class=\"hi\"]]InSpan[[/span]]\n[[/cell]]\n[[/row]]\n[[/table]]\nOutTail\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><span class=\"hi\">InSpan</span>\n<table>\n<tr>\n<td>InTop<br />\n[[row]][[cell]]InMid</td>\n</tr>\n</table>\nOutTail<br />\n[[/cell]]<br />\n[[/row]]</td>\n</tr>\n</table>",
        ),
        (
            "rc296-05",
            "[[table]]\n[[row]]\n[[cell]]\nTopD\n[[row]][[cell]]MidD[[/cell]][[/row]]\n[[div class=\"d\"]]blk[[/div]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "[[div class=&quot;d&quot;]]blk[[/div]]<br />\n[[/cell]]<br />\n[[/row]]\n<table>\n<tr>\n<td>TopD<br />\n[[row]][[cell]]MidD</td>\n</tr>\n</table>",
        ),
        (
            "rc296-06",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\nMidBetween\n\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterMid\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>MidBetween[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterMid<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc296-07",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\nMidLine\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterLine\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>MidLine<br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterLine<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
        (
            "rc296-08",
            "[[table]]\n[[row]]\n[[hcell]]\n[[table]]\n[[row]]\n[[hcell]]InnerH[[/hcell]]\n[[/hcell]]\nMidH\n\n[[/hcell]]\n[[/row]]\n[[/table]]\nAfterH\n[[/hcell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<th>MidH[[/hcell]]\n<table>\n<tr>\n<th>InnerH</th>\n</tr>\n</table>\nAfterH<br />\n[[/hcell]]</th>\n</tr>\n</table>",
        ),
        (
            "rc296-09",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]Inner[[/cell]]\n[[/cell]]\n\n[[/cell]]\n[[/row]]\n[[/table]]\nAfterCtrl\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><br />\n[[/cell]]\n<table>\n<tr>\n<td>Inner</td>\n</tr>\n</table>\nAfterCtrl<br />\n[[/cell]]</td>\n</tr>\n</table>",
        ),
    ];
    for (id, source, expected) in cases {
        let mut text = (*source).to_owned();
        ftml::preprocess(&mut text);
        assert_eq!(render(&text), *expected, "case {id}");
    }
}

#[test]
fn wikidot_advanced_table_cell_closer_swallowed_by_pipe_anchor() {
    let render = |source: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };
    assert_eq!(
        render(
            "[[table]]\n[[row]]\n[[cell]]\n||p1||p2||\n[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]"
        ),
        "[[table]]<br />\n[[row]]<br />\n[[cell]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>p1</td>\n<td>p2</td>\n</tr>\n</table><p>[[/row]]<br />\n[[/table]]</p>"
    );
    assert_eq!(
        render(
            "[[table]]\n[[row]]\n[[cell]]\n[[a_ href=\"https://example.com/1\"]]a1[[/a]]\n||p1||p2||\n[[a_ href=\"https://example.com/2\"]]a2[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]"
        ),
        "<table>\n<tr>\n<td><a href=\"https://example.com/1\">a1</a>||p1||p2||<a href=\"https://example.com/2\">a2</a></td>\n</tr>\n</table>"
    );
}

#[test]
fn wikidot_consecutive_table_opener_seams_and_scored_anchor_cell_guard() {
    // Plain outer + attributed inner (glued, single-LF, triple, unclosed, in div).
    assert_eq!(
        render(
            "[[table]][[table class=\"t\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]"
        ),
        "<p>[[table]]</p><table class=\"t\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>"
    );
    assert_eq!(
        render(
            "[[table]]\n[[table class=\"t\"]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]][[/table]]"
        ),
        "<p>[[table]]</p><table class=\"t\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>"
    );
    // Superseded by REFCORR358 (cc08): bare `[[table]]` stays literal while the
    // attributed `[[table class="a"]]` head extends across `[[table class="b"]]`.
    assert_eq!(
        render(
            "[[table]][[table class=\"a\"]][[table class=\"b\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]][[/table]]"
        ),
        "<p>[[table]]</p><table class=\"a\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]][[/table]]</p>"
    );
    assert_eq!(
        render(
            "[[table]][[table]]\n\n[[table class=\"t\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]]"
        ),
        "<p>[[table]][[table]]</p><table class=\"t\">\n<tr>\n<td>x</td>\n</tr>\n</table>"
    );
    // Attributed outer + attributed inner (glued, space, single-LF).
    for src in [
        "[[table class=\"a\"]][[table class=\"b\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]",
        "[[table class=\"a\"]] [[table class=\"b\"]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]",
        "[[table class=\"a\"]]\n[[table class=\"b\"]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]][[/table]]",
    ] {
        assert_eq!(
            render(src),
            "<table class=\"a\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
            "case: {src}"
        );
    }
    // REFCORR358 (cc05 / cc06 / cc11): bare `[[table]]` stays literal while the
    // inner attributed table forms, and attributed `[[table class="a"]]` extends
    // across a following `[[table]]`.
    assert_eq!(
        render(
            "[[table]] [[table class=\"i\"]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]"
        ),
        "<p>[[table]]</p><table class=\"i\">\n<tr>\n<td>A</td>\n</tr>\n</table><p>[[/table]]</p>"
    );
    assert_eq!(
        render(
            "[[table class=\"a\"]][[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]"
        ),
        "<table class=\"a\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>"
    );
    assert!(render("[[table]]\n\n[[table class=\"t\"]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]][[/table]]").starts_with("<p>[[table]]</p>"));
    // Scored anchor joining cell closer onto native list / deflist breaks table.
    assert!(
        render("[[table]]\n[[row]]\n[[cell]]\n* li1\n* li2\n[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]")
            .contains("<li>li2<a href=\"https://example.com\">lk</a>[[/cell]]</li>")
    );
    assert!(
        render("[[table]]\n[[row]]\n[[cell]]\n: t1 : d1\n[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]")
            .contains("<dd>d1<a href=\"https://example.com\">lk</a>[[/cell]]</dd>")
    );

    // Triple-nested table with foster stray [[/table]] lifts trailing [[/cell]][[/row]] to outer cell.
    let nested_out = render(
        "[[table]][[row]][[cell]][[table]][[row]][[cell]][[table]][[row]][[cell]]x[[/cell]][[/row]]stray[[/table]][[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]",
    );
    assert!(
        nested_out.contains("</table>\n[[/cell]][[/row]]</td>"),
        "unexpected nested table output: {nested_out}"
    );
}

#[test]
fn wikidot_crossed_explicit_list_post_table_tail_para() {
    assert_eq!(
        render(
            "[[table]][[row]][[cell]][[ul]][[li]]x[[/cell]][[/row]][[/table]]\n\ntail[[/li]][[/ul]]\n\npara"
        ),
        "<table>\n<tr>\n<td>\n<ul>\n<li>x</li>\n</ul>\n</td>\n</tr>\n</table><p>tail<br />\npara</p>",
    );
    assert_eq!(
        render(
            "[[table]][[row]][[cell]][[ol_]][[li]]x[[/cell]][[/row]][[/table]]\n\ntail[[/li]][[/ol]]\n\npara"
        ),
        "<table>\n<tr>\n<td>\n<ol>\n<li>x</li>\n</ol>\n</td>\n</tr>\n</table><p>tail para</p>",
    );
    assert_eq!(
        render(
            "[[table]][[row]][[cell]][[ul_]][[li]]x[[/cell]][[/row]][[/table]]\n\ntail[[/li]][[/ul]]\n\npara"
        ),
        "<table>\n<tr>\n<td>\n<ul>\n<li>x</li>\n</ul>\n</td>\n</tr>\n</table><p>tail para</p>",
    );
    assert_eq!(
        render(
            "[[table]][[row]][[cell]][[ol]][[li]]x[[/cell]][[/row]][[/table]]\n\ntail[[/li]][[/ol]]\n\npara"
        ),
        "<table>\n<tr>\n<td>\n<ol>\n<li>x</li>\n</ol>\n</td>\n</tr>\n</table><p>tail<br />\npara</p>",
    );
}

#[test]
fn wikidot_refcorr355_and_358_paired_table_scanner_parity() {
    // REFCORR355: trailing non-row gap rejects before speculative allocation.
    assert_eq!(
        render("[[table]][[row]][[cell]]x[[/cell]][[/row]]bad[[/table]]"),
        "<p>[[table]][[row]][[cell]]x[[/cell]][[/row]]bad[[/table]]</p>",
    );

    // REFCORR358 (bu01): malformed first table absorbs into valid second table.
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]x[[/table]]\n[[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]"
        ),
        "x[[/table]]<br />\n[[table]]\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
    );

    // REFCORR358 (cc05 / cc06 / cc11): bare [[table]] stays literal; whitespace-introduced
    // head extends across intermediate `]]` to the first viable row/cell opener.
    assert_eq!(
        render(
            "[[table]] [[table class=\"i\"]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]"
        ),
        "<p>[[table]]</p><table class=\"i\">\n<tr>\n<td>A</td>\n</tr>\n</table><p>[[/table]]</p>",
    );
    assert_eq!(
        render(
            "[[table class=\"a\"]][[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]][[/table]]"
        ),
        "<table class=\"a\">\n<tr>\n<td>x</td>\n</tr>\n</table><p>[[/table]]</p>",
    );

    // REFCORR358 (cn05 / co10): nested table is demoted only when it would starve
    // the enclosing parent table of its closer.
    assert_eq!(
        render(
            "[[table]][[row]][[cell]][[table]][[row]][[cell]]in[[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]"
        ),
        "<table>\n<tr>\n<td>\n<table>\n<tr>\n<td>in</td>\n</tr>\n</table>\n</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render(
            "[[table]][[row]][[cell]]a[[table]][[row]][[cell]]in[[/cell]][[/row]][[/table]]"
        ),
        "<table>\n<tr>\n<td>a[[table]][[row]][[cell]]in</td>\n</tr>\n</table>",
    );

    // REFCORR358 (REFCORR3): only exact lowercase `[[/hcell]]` produces `<th>`.
    assert_eq!(
        render(
            "[[table]][[row]][[hcell]]h1[[/hcell]][[cell]]h2[[/hcell]][[hcell]]d1[[/cell]][[hcell]]d2[[/HCELL]][[/row]][[/table]]"
        ),
        "<table>\n<tr>\n<th>h1</th>\n<th>h2</th>\n<td>d1</td>\n<td>d2</td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_trailing_gap_keeps_stray_div_closer_as_text() {
    // refcorr358-ch12: live capture keeps a [[/div]] with no matching opener
    // before the gap as literal fostered text ahead of the table.
    let rendered = render(
        r##"[[table]]
[[row]]
[[cell style="text-align: center; border: 1px solid gray; padding: 1px;"]]

[[size smaller]][[collapsible show="+ 2001-AL120の詳細" hide="- 2001-AL120の詳細"]][[/size]]
||||~ [[size smaller]]軌道成分[[/size]] ||
||~ [[size smaller]]軌道長半径[[/size]] || [[size smaller]]5.6779724 AU[[/size]] ||
||~ [[size smaller]]公転周期[[/size]] || [[size smaller]]12.17年[[/size]] ||
||~ [[size smaller]]平均軌道速度[[/size]] || [[size smaller]]13.58km/s[[/size]] ||
||||~ [[size smaller]]物理成分[[/size]] ||
||~ [[size smaller]]直径[[/size]] || [[size smaller]]1134.9km[[/size]] ||
||~ [[size smaller]]質量[[/size]] || [[size smaller]]4.164 x 10^^21^^kg[[/size]] ||
||~ [[size smaller]]表面重力[[/size]] || [[size smaller]]2.03m/s^^2^^[[/size]] ||
||~ [[size smaller]]自転周期[[/size]] || [[size smaller]]12.880014h[[/size]] ||
||~ [[size smaller]]スペクトル分類[[/size]] || [[size smaller]]G[[/size]] ||
||~ [[size smaller]]表面温度[[/size]] || [[size smaller]]40K - 396K[[/size]] ||
[[/collapsible]]

[[/cell]][[/row]]

[[/div]]
[[/cell]]
[[/row]]
[[/table]]

[reader@example.org [[$z$]]]"##,
    );
    assert!(
        rendered
            .starts_with("<br />\n[[/div]]<br />\n[[/cell]]<br />\n[[/row]]\n<table>"),
        "{rendered}"
    );
}

#[test]
fn wikidot_trailing_gap_blank_line_start_yields_leading_break() {
    // refcorr358-ch15: live capture starts the fostered closers with a line
    // break when the trailing gap begins with a blank line.
    let rendered = render(
        r##"[[table]]
[[row]]
[[cell style="text-align: center; border: 1px solid gray; padding: 1px;"]]

[[size smaller]][[collapsible show="+ 2001-AL120の詳細" hide="- 2001-AL120の詳細"]][[/size]]
||||~ [[size smaller]]軌道成分[[/size]] ||
||~ [[size smaller]]軌道長半径[[/size]] || [[size smaller]]5.6779724 AU[[/size]] ||
||~ [[size smaller]]公転周期[[/size]] || [[size smaller]]12.17年[[/size]] ||
||~ [[size smaller]]平均軌道速度[[/size]] || [[size smaller]]13.58km/s[[/size]] ||
||||~ [[size smaller]]物理成分[[/size]] ||
||~ [[size smaller]]直径[[/size]] || [[size smaller]]1134.9km[[/size]] ||
||~ [[size smaller]]質量[[/size]] || [[size smaller]]4.164 x 10^^21^^kg[[/size]] ||
||~ [[size smaller]]表面重力[[/size]] || [[size smaller]]2.03m/s^^2^^[[/size]] ||
||~ [[size smaller]]自転周期[[/size]] || [[size smaller]]12.880014h[[/size]] ||
||~ [[size smaller]]スペクトル分類[[/size]] || [[size smaller]]G[[/size]] ||
||~ [[size smaller]]表面温度[[/size]] || [[size smaller]]40K - 396K[[/size]] ||
[[/collapsible]]

[[/cell]][[/row]]


[[/cell]]
[[/row]]
[[/table]]

[reader@example.org [[$z$]]]"##,
    );
    assert!(
        rendered.starts_with("<br />\n[[/cell]]<br />\n[[/row]]\n<table>"),
        "{rendered}"
    );
}

#[test]
fn wikidot_email_placeholder_counter_tableadv() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let counter = |source: &str| {
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let start = html.find('#').expect("email placeholder") + 1;
        let rest = &html[start..];
        let first = rest.find('\u{fffd}').expect("opening fffd") + "\u{fffd}".len();
        let digits = &rest[first..];
        let second = digits.find('\u{fffd}').expect("closing fffd");
        let reversed: String = digits[..second].chars().rev().collect();
        reversed.parse::<usize>().expect("numeric token index")
    };

    let cases: &[(&str, &str, usize)] = &[
        (
            "basic",
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "hcell_attrs",
            "[[table class=\"t\"]]\n[[row style=\"color:red\"]]\n[[hcell colspan=\"2\"]]h[[/hcell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "multi_para_cell",
            "[[table]]\n[[row]]\n[[cell]]\na\n\nb\n[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "adjacent_tables",
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[table]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            15,
        ),
        (
            "nested_and_lit",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]n[[/cell]]\n[[/row]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[table]]\n[[row]]\n[[cell]]bad\n\n[reader@example.org [[$x$]]]",
            19,
        ),
        (
            "nested_demote",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]n[[/cell]]\n[[/row]]\n[[/table]]\n[[/table]]\n[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            17,
        ),
        (
            "nested_swallow_row",
            "[[table]]\n[[row]]\n[[cell]]a[[row]]oops[[table]]\n[[row]]\n[[cell]]n[[/cell]]\n[[/row]]\n[[/table]]b[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            19,
        ),
        (
            "bq_table",
            "> [[table]]\n> [[row]]\n> [[cell]]a[[/cell]]\n> [[/row]]\n> [[/table]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "prot_table",
            "@@[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]@@\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "bad_heads",
            "[[tablex]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[table]]\n[[rowx]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            14,
        ),
        (
            "unclosed_cell_row",
            "[[table]]\n[[row]]\n[[cell]]a[[/row]]\n[[/table]]\n[[table]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "outer_nl",
            "before\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\nafter\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "inline_wrap",
            "before[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]after\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "unmatched_cell_close",
            "[[table]]\n[[row]]\n[[cell]]a[[/hcell]][[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "nested_no_close_backtrack",
            "[[table]]\n[[row]]\n[[cell]][[table]][[row]][[cell]]n[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "table_open_no_row",
            "[[table]]no row[[/table]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "table_eof_after_sub",
            "[[table]][[row]][[cell]][[table]][[row]][[cell]]n[[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            15,
        ),
        (
            "table_in_math",
            "[[math]]\n[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n[[/math]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "row_bad_cell",
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[row]]text[[/row]]\n[[row]]\n[[cell]]b[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "cell_no_close_in_row",
            "[[table]]\n[[row]]\n[[cell]]a[[/cell]]\n[[cell]]b\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "table_attr_no_rb",
            "[[table class=\"x\"]\n[[row]]\n[[cell]]a[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "case_insensitive_end",
            "[[TABLE]]\n[[ROW]]\n[[HCELL]]a[[/HCELL]]\n[[/ROW]]\n[[/TABLE]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "trailing_eof_table",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "prot_cell_close",
            "[[table]][[row]][[cell]]@@[[/cell]]@@[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "prot_table_close",
            "[[table]][[row]][[cell]]@@[[/table]]@@[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "prot_row_open",
            "[[table]]@@[[row]]@@[[row]][[cell]]a[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "row_whitespace_prefix",
            "[[table]]\n  [[row]]\n  [[cell]]a[[/cell]]\n  [[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "nested_table_no_close",
            "[[table]]\n[[row]]\n[[cell]]\n[[table]]\n[[row]]\n[[cell]]x\n[[/cell]]\n[[/row]]\n[[/table]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "cell_bracket_skip",
            "[[table]][[row]][[cell]]a[[b]]c[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "row_slash_skip",
            "[[table]][[row]][[cell]]a[[/b]]c[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "cell_no_slash_row",
            "[[table]][[row]][[cell]]a[[/cell]]x[[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "table_open_no_close_tag",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "table_head_ws_after",
            "[[table ]] [[row ]] [[cell ]]a[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "tag_end_no_rb",
            "[[table]][[row]][[cell x[[/table]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "row_no_cell_open",
            "[[table]][[row]]x[[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "cell_ws_gap",
            "[[table]][[row]][[cell]]a[[/cell]]  [[cell]]b[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "row_bad_mid",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]][[rowx]][[row]][[cell]]b[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "row_eats_close",
            "[[table]][[row]][[cell]]a[[/cell]][[/row]][[row x[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "memo_body_hit",
            "[[table]][[row]][[cell]][[table]][[row]][[cell]]n[[/cell]][[/row]][[/table]][[table]][[row]][[cell]]m[[/cell]][[/row]][[/table]][[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            21,
        ),
        (
            "memo_body_fail",
            "[[table]][[row]][[cell]][[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]  [[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            17,
        ),
        (
            "memo_body_nested",
            "[[table]][[row]][[cell]][[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]][[table]][[row]][[cell]][[table]][[row]][[cell]]b[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            17,
        ),
        (
            "memo_body_two_outer",
            "[[table]][[row]][[cell]][[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]][[row]][[cell]]b\n\n[[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            19,
        ),
        (
            "email_before_eof_nested",
            "[reader@example.org [[$x$]]]\n\n[[table]][[row]][[cell]][[table]][[row]][[cell]]n[[/cell]][[/row]][[/table]]",
            9,
        ),
        (
            "email_before_eof_simple",
            "[reader@example.org [[$x$]]]\n\n[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]",
            9,
        ),
        (
            "eof_tag_no_rb",
            "[reader@example.org [[$x$]]]\n[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]\n[[table]][[row]][[cell x",
            11,
        ),
        (
            "cell_eats_last_close",
            "[[table]][[row]][[cell]]a[[/cell]][[cell x[[/cell]][[/row]][[/table]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
    ];
    for &(id, source, expected) in cases {
        assert_eq!(counter(source), expected, "case {id}");
    }
}
