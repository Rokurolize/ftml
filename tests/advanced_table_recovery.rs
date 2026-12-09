use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("advanced-table-recovery"),
        category: None,
        site: Cow::Borrowed("compatibility"),
        title: Cow::Borrowed("Advanced table recovery"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: vec![],
        language: Cow::Borrowed("en"),
    }
}

fn render_with_layout(source: &str, layout: Layout) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn render(source: &str) -> String {
    render_with_layout(source, Layout::Wikidot)
}

// Merged-tree output writes live's legacy `<br />` spelling in literal table
// residuals, so the Wikidot-layout expectations below pin that byte shape.
#[test]
fn advanced_table_structural_recovery_matches_live_wikidot() {
    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]\n",
            "A\n",
            "[[/hcell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "<table>\n<tr>\n<th>A</th>\n</tr>\n</table>",
    );

    assert_eq!(
        render("[[table]]\n[[row]]\n[[cell]]A[[/row]]\n[[/table]]"),
        "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/row]]<br />\n[[/table]]</p>",
    );

    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[row]]\n",
            "[[cell]]\n",
            "A\n",
            "[[/cell]]\n",
            "[[/cell]]\n",
            "[[/row]]\n",
            "[[/table]]",
        )),
        "[[/cell]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
    );
}

#[test]
fn advanced_table_invocation_scope_matches_live_wikidot() {
    const TABLE: &str = concat!(
        "[[table]]\n",
        "[[row]]\n",
        "[[cell]]\n",
        "A\n",
        "[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]",
    );
    const TABLE_HTML: &str = "<table>\n<tr>\n<td>A</td>\n</tr>\n</table>";

    assert_eq!(
        render("[[ table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[/table]]"),
        "<p>[[ table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/row]]<br />\n[[/table]]</p>",
    );
    assert_eq!(
        render("[[ table ]]\n[[ row ]]\n[[ cell ]]A[[/cell]]\n[[/row]]\n[[/table]]"),
        "<p>[[ table ]]<br />\n[[ row ]]<br />\n[[ cell ]]A[[/cell]]<br />\n[[/row]]<br />\n[[/table]]</p>",
    );

    assert_eq!(
        render(&format!("+ {TABLE}")),
        concat!(
            "<h1 id=\"toc0\"><span>[[table]]</span></h1>",
            "<p>[[row]]<br />\n[[cell]]<br />\nA<br />\n",
            "[[/cell]]<br />\n[[/row]]<br />\n[[/table]]</p>",
        ),
    );
    assert_eq!(
        render(&format!("{{{{{TABLE}}}}}")),
        format!("<p>{{{{</p>{TABLE_HTML}<p>}}}}</p>"),
    );

    assert_eq!(
        render(&format!("> {}", TABLE.replace('\n', "\n> "))),
        format!("<blockquote>{TABLE_HTML}</blockquote>"),
    );
    assert_eq!(
        render(&format!("* {}", TABLE.replace('\n', "\n* "))),
        concat!(
            "<ul>\n",
            "<li>[[table]]</li>\n<li>[[row]]</li>\n<li>[[cell]]</li>\n",
            "<li>A</li>\n<li>[[/cell]]</li>\n<li>[[/row]]</li>\n",
            "<li>[[/table]]</li>\n</ul>",
        ),
    );
    assert_eq!(
        render(&format!("@@{TABLE}@@")),
        format!("<p>@@</p>{TABLE_HTML}<p>@@</p>"),
    );
    assert_eq!(render(&format!("[!--{TABLE}--]")), "");
    // Live's code serializer keeps the newline after the code div; the merged
    // tree writes it, and `test/code/basic/wikidot.html` pins the same byte.
    assert_eq!(
        render(&format!("[[code]]\n{TABLE}\n[[/code]]")),
        format!("<div class=\"code\">\n<pre><code>{TABLE}</code></pre></div>"),
    );
}

#[test]
fn advanced_table_cell_closer_matrix_matches_live_wikidot() {
    for (opener, closer, tag) in [
        ("cell", "cell", "td"),
        ("cell", "hcell", "th"),
        ("hcell", "cell", "td"),
        ("hcell", "hcell", "th"),
    ] {
        let source = format!(
            "[[table]]\n[[row]]\n[[{opener}]]A[[/{closer}]]\n[[/row]]\n[[/table]]"
        );
        assert_eq!(
            render(&source),
            format!("<table>\n<tr>\n<{tag}>A</{tag}>\n</tr>\n</table>"),
            "{opener}/{closer}",
        );
    }

    for (opener, closer, residual, tag) in [
        ("cell", "cell", "cell", "td"),
        ("cell", "cell", "hcell", "td"),
        ("hcell", "hcell", "cell", "th"),
        ("hcell", "hcell", "hcell", "th"),
    ] {
        let source = format!(
            concat!(
                "[[table]]\n[[row]]\n[[{opener}]]A[[/{closer}]]\n",
                "[[/{residual}]]\n[[/row]]\n[[/table]]",
            ),
            opener = opener,
            closer = closer,
            residual = residual
        );
        assert_eq!(
            render(&source),
            format!("[[/{residual}]]\n<table>\n<tr>\n<{tag}>A</{tag}>\n</tr>\n</table>"),
        );
    }

    let duplicate = concat!(
        "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n",
        "[[/cell]]\n[[/cell]]\n[[/row]]\n[[/table]]",
    );
    assert_eq!(
        render(duplicate),
        "[[/cell]]<br />\n[[/cell]]\n<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
    );
}

#[test]
fn advanced_table_invalid_outer_graph_preserves_complete_source() {
    for (source, expected) in [
        (
            "[[table]]\n[[row]]\n[[cell]]A[[/row]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/row]]<br />\n[[/table]]</p>",
        ),
        (
            "[[table]]\n[[row]]\n[[cell]]A[[/table]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/table]]</p>",
        ),
        (
            "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/table]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/table]]</p>",
        ),
        (
            "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]",
            "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n[[/row]]</p>",
        ),
        (
            concat!(
                "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n",
                "[[/row]]\n[[/table]]",
            ),
            concat!(
                "<p>[[table]]<br />\n[[row]]<br />\n[[cell]]A[[/cell]]<br />\n",
                "[[/row]]<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
        ),
        (
            concat!(
                "[[table]]\n[[row]]\n[[/cell]]\n",
                "[[cell]]A[[/cell]]\n[[/row]]\n[[/table]]",
            ),
            concat!(
                "<p>[[table]]<br />\n[[row]]<br />\n[[/cell]]<br />\n",
                "[[cell]]A[[/cell]]<br />\n[[/row]]<br />\n[[/table]]</p>",
            ),
        ),
    ] {
        let html = render(source);
        assert_eq!(html, expected, "{source:?}");
        assert!(!html.contains("<table>"), "{source:?}: {html}");
    }

    let valid_then_extra_table = concat!(
        "[[table]]\n[[row]]\n[[cell]]A[[/cell]]\n[[/row]]\n[[/table]]\n",
        "[[/table]]",
    );
    assert_eq!(
        render(valid_then_extra_table),
        "<table>\n<tr>\n<td>A</td>\n</tr>\n</table><p>[[/table]]</p>",
    );
}

#[test]
fn advanced_table_matching_controls_stay_unchanged() {
    for source in [
        "[[table]][[row]][[cell]]A[[/cell]][[/row]][[/table]]",
        "[[TABLE]]\n[[ROW]]\n[[CELL]]A[[/CELL]]\n[[/ROW]]\n[[/TABLE]]",
        "[[Table]]\n[[Row]]\n[[Cell]]A[[/Cell]]\n[[/Row]]\n[[/Table]]",
        "[[tAbLe]]\n[[rOw]]\n[[cElL]]A[[/cElL]]\n[[/rOw]]\n[[/tAbLe]]",
        "[[table ]]\n[[row ]]\n[[cell ]]A[[/cell]]\n[[/row]]\n[[/table]]",
        " [[table]]\n [[row]]\n [[cell]]A[[/cell]]\n [[/row]]\n [[/table]]",
        "[[table]]\n  [[row]]\n    [[cell]]A[[/cell]]\n  [[/row]]\n[[/table]]",
    ] {
        assert_eq!(
            render(source),
            "<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            "{source:?}",
        );
    }

    for source in [
        "[[table]]\n[[row]]\n[[HCELL]]A[[/HCELL]]\n[[/row]]\n[[/table]]",
        "[[table]]\n[[row]]\n[[Hcell]]A[[/Hcell]]\n[[/row]]\n[[/table]]",
        "[[table]]\n[[row]]\n[[cell]]A[[/HCELL]]\n[[/row]]\n[[/table]]",
    ] {
        assert_eq!(
            render(source),
            "<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            "{source:?}",
        );
    }

    assert_eq!(
        render("[[table]]\n[[row]]\n[[cell]]\n[[/cell]]\n[[/row]]\n[[/table]]"),
        "<table>\n<tr>\n<td></td>\n</tr>\n</table>",
    );
    for source in [
        "[[table]]\n[[/table]]",
        "[[table]]\n[[row]]\n[[/row]]\n[[/table]]",
    ] {
        assert!(!render(source).contains("<table>"), "{source:?}");
    }

    let nested = concat!(
        "[[table]][[row]][[cell]]O",
        "[[table]][[row]][[cell]]I[[/cell]][[/row]][[/table]]",
        "Z[[/cell]][[/row]][[/table]]",
    );
    let nested_html = render(nested);
    assert_eq!(nested_html.matches("<table>").count(), 2, "{nested_html}");
    assert!(nested_html.contains("<p>O</p><table>"), "{nested_html}");
    assert!(nested_html.contains("</table><p>Z</p>"), "{nested_html}");
}

#[test]
fn advanced_table_attributed_nested_table_still_nests() {
    let source = concat!(
        "[[table style=\"width: 100%; border: none;\"]]\n",
        "[[row]]\n",
        "[[cell]]\n",
        "[[table style=\"width: 100%; border: 1px dashed #000;\"]]\n",
        "[[row]]\n",
        "[[cell]]\n",
        "inner\n",
        "[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]\n",
        "[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]",
    );
    let html = render(source);

    assert_eq!(html.matches("<table").count(), 2, "{html}");
    assert!(
        html.contains("<table style=\"width: 100%; border: none;\">"),
        "{html}",
    );
    assert!(
        html.contains("<table style=\"width: 100%; border: 1px dashed #000;\">"),
        "{html}",
    );
    assert!(!html.contains("[[table"), "{html}");
}

#[test]
fn advanced_table_wikijump_layout_does_not_adopt_legacy_crossed_recovery() {
    let source = "[[table]][[row]][[cell]]A[[/hcell]][[/row]][[/table]]";
    let html = render_with_layout(source, Layout::Wikijump);
    assert_eq!(html, format!("<p>{source}</p>"));
    assert!(!html.contains("<td>"), "{html}");
    assert!(!html.contains("<th>"), "{html}");
}

#[test]
fn advanced_table_duplicate_plain_openers_leave_every_leading_opener_literal() {
    assert_eq!(
        render(concat!(
            "[[table]][[table]][[table]]\n",
            "[[row]][[cell]]x[[/cell]][[/row]]\n",
            "[[/table]][[/table]]",
        )),
        concat!(
            "<p>[[table]][[table]]</p>",
            "<table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
            "<p>[[/table]]</p>",
        ),
    );

    assert_eq!(
        render(concat!(
            "[[table]][[table]]\n",
            "[[row]][[cell]]x[[/cell]][[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<p>[[table]]</p>",
            "<table>\n<tr>\n<td>x</td>\n</tr>\n</table>",
        ),
    );

    assert_eq!(
        render(concat!(
            "[[table]][[table]][[/table]]\n",
            "[[row]][[cell]]x[[/cell]][[/row]]\n",
            "[[/table]]",
        )),
        concat!(
            "<p>[[table]][[table]][[/table]]<br />\n",
            "[[row]][[cell]]x[[/cell]][[/row]]<br />\n",
            "[[/table]]</p>",
        ),
    );
}

#[test]
fn advanced_table_non_plain_inner_opener_in_duplicate_run_stays_literal() {
    assert_eq!(
        render(
            "[[table]] [[table class=\"i\"]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]"
        ),
        "<p>[[table]] [[table class=&quot;i&quot;]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]</p>",
    );

    assert_eq!(
        render(
            "[[table]][[table class=\"i\"]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]"
        ),
        "<p>[[table]][[table class=&quot;i&quot;]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]</p>",
    );

    assert_eq!(
        render(concat!(
            "[[table]]\n",
            "[[table class=\"i\"]]\n",
            "[[row]][[cell]]A[[/cell]][[/row]]\n",
            "[[/table]][[/table]]",
        )),
        concat!(
            "<p>[[table]]<br />\n",
            "[[table class=&quot;i&quot;]]<br />\n",
            "[[row]][[cell]]A[[/cell]][[/row]]<br />\n",
            "[[/table]][[/table]]</p>",
        ),
    );

    assert_eq!(
        render(
            "[[table]][[table ]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]"
        ),
        "<p>[[table]][[table ]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]</p>",
    );

    assert_eq!(
        render(
            "[[table]] [[table]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]"
        ),
        concat!(
            "<p>[[table]]</p>",
            "<table>\n<tr>\n<td>A</td>\n</tr>\n</table>",
            "<p>[[/table]]</p>",
        ),
    );
}

#[test]
fn advanced_table_rejects_a_list_line_cell_closer_before_another_cell() {
    let source = concat!(
        "[[table]]\n",
        "[[row]]\n",
        "[[cell]]\n",
        "* item one\n",
        "\n",
        "* item two\n",
        "* [[/cell]]\n",
        "[[cell]]b[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]\n",
    );
    let html = render(source);

    assert!(!html.contains("<table"), "{html}");
    assert!(!html.contains("<td"), "{html}");
    assert!(html.contains("[[cell]]b[[/cell]]"), "{html}");
}

#[test]
fn advanced_table_cell_keeps_table_when_a_bracketed_url_ends_at_the_cell() {
    assert_eq!(
        render(
            "[[table]][[row]][[cell]][[https://example.com|E]][[/cell]][[/row]][[/table]]"
        ),
        concat!(
            "<table>\n<tr>\n<td>",
            "[[<a href=\"https://example.com|E\">https://example.com|E</a>]]",
            "</td>\n</tr>\n</table>",
        ),
    );
    assert_eq!(
        render(
            "[[table]][[row]][[cell]][[https://example.com]][[/cell]][[/row]][[/table]]"
        ),
        concat!(
            "<table>\n<tr>\n<td>",
            "[[<a href=\"https://example.com\">https://example.com</a>]]",
            "</td>\n</tr>\n</table>",
        ),
    );
    assert_eq!(
        render(
            "[[table]][[row]][[hcell]][[https://example.com|E]][[/hcell]][[/row]][[/table]]"
        ),
        concat!(
            "<table>\n<tr>\n<th>",
            "[[<a href=\"https://example.com|E\">https://example.com|E</a>]]",
            "</th>\n</tr>\n</table>",
        ),
    );
    assert_eq!(
        render(
            "[[table]][[row]][[cell]][[https://example.com.]][[/cell]][[/row]][[/table]]"
        ),
        concat!(
            "<table>\n<tr>\n<td>",
            "[[<a href=\"https://example.com\">https://example.com</a>.]]",
            "</td>\n</tr>\n</table>",
        ),
    );
}

#[test]
fn advanced_table_fosters_inter_row_content_before_the_table() {
    let source = concat!(
        "[[table]]\n",
        "[[row]][[cell]]a[[/cell]][[/row]]\n",
        "hello\n",
        "[[row]][[cell]]b[[/cell]][[/row]]\n",
        "[[/table]]\n",
    );
    let html = render(source);

    assert_eq!(
        html,
        "hello\n<table>\n<tr>\n<td>a</td>\n</tr>\n<tr>\n<td>b</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render_with_layout(source, Layout::Wikijump),
        "<p>[[table]]<br>[[row]][[cell]]a[[/cell]][[/row]]<br>hello<br>[[row]][[cell]]b[[/cell]][[/row]]<br>[[/table]]</p>",
    );
}
