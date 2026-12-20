use ftml::data::PageInfo;
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};

#[test]
fn wikidot_explicit_li_body_keeps_simple_table_syntax_literal() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!(
        "[[div]]\n",
        "[[note]]\n",
        "[[table]]\n",
        "[[row]]\n",
        "[[cell]]\n",
        "[[ul]]\n",
        "[[li]]\n",
        "||c||\n",
        "[[/li]]\n",
        "[[/ul]]\n",
        "[[/cell]]\n",
        "[[/row]]\n",
        "[[/table]]\n",
        "[[/note]]\n",
        "[[/div]]",
    );
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        html.contains("||c||"),
        "expected literal cell markers, got {html:?}",
    );
    assert!(
        !html.contains("wiki-content-table"),
        "simple table must not form inside explicit [[li]] line-owned body: {html}",
    );
}

#[test]
fn wikidot_empty_simple_table_rows_render_empty_cells() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for (source, expected_rows) in [("||", 1), ("||\n||", 2)] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert_eq!(html.matches("<tr>").count(), expected_rows, "{html}");
        assert_eq!(html.matches("<td></td>").count(), expected_rows, "{html}");
    }
}

#[test]
fn discarded_row_footnote_break_stays_outside_the_paragraph() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!(
        "||[[ul]]\n",
        "[[li]]\n",
        "[[div]]\n",
        "n[[footnote]]x[[/footnote]]\n",
        "[[/div]]\n",
        "[[/li]]\n",
        "[[/ul]]||\n",
        "[[footnoteblock]]",
    );
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(
        html.contains("</sup></p><br />\n||"),
        "break and row marker stay outside the footnote paragraph: {html}",
    );
    assert!(
        !html.contains("</sup><br />"),
        "break must not stay inside the footnote paragraph: {html}",
    );
    let ordinary = "n[[footnote]]x[[/footnote]]\ny\n[[footnoteblock]]";
    let tokenization = ftml::tokenize(ordinary);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(
        html.contains("</sup><br />\ny</p>"),
        "an ordinary footnote newline stays inside the paragraph: {html}",
    );
}

#[test]
fn wikidot_unclosed_simple_table_rows_render_one_empty_cell() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for source in [
        "|| next",
        "||> body",
        "|| Missing end",
        "||= body",
        "||~ body",
        "|||| body",
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert_eq!(
            html,
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>",
            "{source:?}",
        );
    }
}

#[test]
fn wikidot_header_table_after_underscore_break_pair_forms() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = " _\np\n _\n\n||~ H ||\n|| a ||";
    let mut text = source.to_owned();
    ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
    let tokenization = ftml::tokenize(&text);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<br />\np<br />\n<br />\n<br />\n",
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n<th>H</th>\n</tr>\n",
            "<tr>\n<td>a</td>\n</tr>\n",
            "</table>",
        ),
    );
}

#[test]
fn wikidot_simple_table_underscore_break_plus_text_joins_cell() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    // Plus-led plain text after an underscore break is cell content, not
    // a heading: the continuation joins the cell and the row completes.
    // Live pin: https://sandbox-for-codex.wikidot.com/ftml-mw02-t3-table-cont-20261208-151600-aa5e232f rev 1548882833
    for (source, expected) in [
        (
            "||~ A ||~ B ||\n|| X _\n+13 more || Y ||",
            concat!(
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<th>A</th>\n<th>B</th>\n</tr>\n",
                "<tr>\n<td>X<br />\n+13 more</td>\n<td>Y</td>\n</tr>\n",
                "</table>",
            ),
        ),
        (
            "||~ A ||~ B ||\n|| X || Y _\n+7 more || Z ||",
            concat!(
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<th>A</th>\n<th>B</th>\n</tr>\n",
                "<tr>\n<td>X</td>\n<td>Y<br />\n+7 more</td>\n<td>Z</td>\n</tr>\n",
                "</table>",
            ),
        ),
        (
            "||~ A ||~ B ||\n|| X _\n+13 more\n|| Y ||",
            concat!(
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n<th>A</th>\n<th>B</th>\n</tr>\n",
                "<tr>\n<td></td>\n</tr>\n",
                "<tr>\n<td>Y</td>\n</tr>\n",
                "</table>",
            ),
        ),
    ] {
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = ftml::tokenize(&text);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert_eq!(html, expected, "{source:?}");
    }

    // A real heading (plus signs followed by a space) is still released
    // from the unterminated row.
    let source = "|| a || b _\n+ H";
    let mut text = source.to_owned();
    ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
    let tokenization = ftml::tokenize(&text);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n<td>a</td>\n</tr>\n",
            "</table><h1 id=\"toc0\"><span>H</span></h1>",
        ),
    );
}

#[test]
fn wikidot_simple_table_left_alignment_marker_sets_inline_style() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("||< left ||");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<table class=\"wiki-content-table\">\n<tr>\n<td style=\"text-align: left;\">left</td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_simple_table_less_than_word_remains_cell_text() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("||<div>||");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<table class=\"wiki-content-table\">\n<tr>\n<td>&lt;div&gt;</td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_combined_header_alignment_markers_remain_cell_text() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!(
        "||~> header right ||\n",
        "||~= header center ||\n",
        "||>~ right header ||\n",
        "||=~ center header ||",
    );
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<table class=\"wiki-content-table\">\n",
            "<tr>\n<td>~&gt; header right</td>\n</tr>\n",
            "<tr>\n<td>~= header center</td>\n</tr>\n",
            "<tr>\n<td>&gt;~ right header</td>\n</tr>\n",
            "<tr>\n<td>=~ center header</td>\n</tr>\n",
            "</table>",
        ),
    );
}

#[test]
fn wikidot_discards_incomplete_trailing_simple_cells() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (source, expected) in [
        ("|| Another || missing end", "Another"),
        ("|| durian ||||", "durian"),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert_eq!(
            html,
            format!(
                "<table class=\"wiki-content-table\">\n<tr>\n<td>{expected}</td>\n</tr>\n</table>"
            ),
            "{source:?}",
        );
    }
}

#[test]
fn wikidot_simple_table_inside_quoted_container_keeps_multiple_rows() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for source in [
        "> [[div]]\n> || a ||\n> || b ||\n> [[/div]]",
        "> [[collapsible]]\n> || a ||\n> || b ||\n> [[/collapsible]]",
        "> [[tabview]]\n> [[tab T]]\n> || a ||\n> || b ||\n> [[/tab]]\n> [[/tabview]]",
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert_eq!(
            html.matches("<table class=\"wiki-content-table\">").count(),
            1,
            "{source:?}: {html}",
        );
        assert_eq!(html.matches("<tr>").count(), 2, "{source:?}: {html}");
    }
}

#[test]
fn wikidot_quoted_simple_table_underscore_continuation_respects_quote_depth() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (source, expected) in [
        (
            "> || a _\n> b || c ||",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a<br />\nb</td>\n<td>c</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "> || a _\n> + Heading",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><h1 id=\"toc0\"><span>Heading</span></h1></blockquote>",
        ),
        (
            "> || a _\n>> b || c ||",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><blockquote><p>b || c ||</p></blockquote></blockquote>",
        ),
        (
            ">> || a _\n> b || c ||",
            "<blockquote><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table></blockquote><p>b || c ||</p></blockquote>",
        ),
        (
            "|| a _\n> b",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><blockquote><p>b</p></blockquote>",
        ),
    ] {
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokenization = ftml::tokenize(&preprocessed);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "{source:?}");
    }
}

#[test]
fn wikidot_simple_table_edge_lead_and_trail_inline_delimiters() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokenization = ftml::tokenize(&preprocessed);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        // refcorr125 #197
        (
            "i197-table-edge-lead-inline-delims",
            "|| **a || **b ||\n|| //a || //b ||\n|| __a || __b ||\n|| ^^a || ^^b ||\n|| --a || --b ||\n|| ,,a || ,,b ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>**a</td>\n<td>**b</td>\n</tr>\n<tr>\n<td>//a</td>\n<td>//b</td>\n</tr>\n<tr>\n<td>__a</td>\n<td>__b</td>\n</tr>\n<tr>\n<td>^^a</td>\n<td>^^b</td>\n</tr>\n<tr>\n<td>&#8212;a</td>\n<td>&#8212;b</td>\n</tr>\n<tr>\n<td>,,a</td>\n<td>,,b</td>\n</tr>\n</table>",
        ),
        (
            "i197-ctrl-table-closed-inline-per-cell",
            "|| **a** || **b** ||\n|| //a// || //b// ||\n|| __a__ || __b__ ||\n|| ^^a^^ || ^^b^^ ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><strong>a</strong></td>\n<td><strong>b</strong></td>\n</tr>\n<tr>\n<td><em>a</em></td>\n<td><em>b</em></td>\n</tr>\n<tr>\n<td><span style=\"text-decoration: underline;\">a</span></td>\n<td><span style=\"text-decoration: underline;\">b</span></td>\n</tr>\n<tr>\n<td><sup>a</sup></td>\n<td><sup>b</sup></td>\n</tr>\n</table>",
        ),
        // refcorr131 #220
        (
            "i220-dash-3",
            "|| -- || --- ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>&#8212;</td>\n<td>&#8212;-</td>\n</tr>\n</table>",
        ),
        (
            "i220-dash-4",
            "|| -- || ---- ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>&#8212;</td>\n<td>&#8212;&#8212;</td>\n</tr>\n</table>",
        ),
        (
            "i220-sub-3",
            "|| ,, || ,,, ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>,,</td>\n<td>,,,</td>\n</tr>\n</table>",
        ),
        (
            "i220-sub-4",
            "|| ,, || ,,,, ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>,,</td>\n<td></td>\n</tr>\n</table>",
        ),
        (
            "i220-dash-a",
            "|| -- || a-- ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>&#8212;</td>\n<td>a&#8212;</td>\n</tr>\n</table>",
        ),
        (
            "i220-sub-a",
            "|| ,, || a,, ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>,,</td>\n<td>a,,</td>\n</tr>\n</table>",
        ),
        (
            "i220-strong-a",
            "|| ** || a** ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>**</td>\n<td>a**</td>\n</tr>\n</table>",
        ),
        (
            "i220-em-a",
            "|| // || a// ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>//</td>\n<td>a//</td>\n</tr>\n</table>",
        ),
        (
            "i220-ul-a",
            "|| __ || a__ ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>__</td>\n<td>a__</td>\n</tr>\n</table>",
        ),
        (
            "i220-sup-a",
            "|| ^^ || a^^ ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>^^</td>\n<td>a^^</td>\n</tr>\n</table>",
        ),
        // refcorr131 #220 controls
        (
            "i220-ctrl-notrail-dash-3",
            "|| --|| --- ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>-</td>\n</tr>\n</table>",
        ),
        (
            "i220-ctrl-notrail-dash-a",
            "|| --|| a-- ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>a</td>\n</tr>\n</table>",
        ),
        (
            "i220-ctrl-notrail-sub-3",
            "|| ,,|| ,,, ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>,</td>\n</tr>\n</table>",
        ),
        (
            "i220-ctrl-notrail-sub-a",
            "|| ,,|| a,, ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n<td>a</td>\n</tr>\n</table>",
        ),
        (
            "i220-ctrl-local-strike",
            "|| --a-- || b ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><span style=\"text-decoration: line-through;\">a</span></td>\n<td>b</td>\n</tr>\n</table>",
        ),
        // refcorr44::f1cellraw F1G: leading-space cell-edge `,,` cannot close pending subscript
        (
            "refcorr44-f1cellraw-f1g",
            "|| @@,,x''@@ || ,,x'' || \n|| @@,,y''@@ || ,,y,, || ",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><span style=\"white-space: pre-wrap;\">,,x''</span></td>\n<td><sub>x''</sub></td>\n</tr>\n<tr>\n<td><span style=\"white-space: pre-wrap;\">,,y''</span></td>\n<td>,,y</td>\n</tr>\n</table>",
        ),
        // refcorr131 #221 & refcorr144 #221 controls
        (
            "i221-table-mid-li",
            "[[ul]]\n[[li]]|| a || b ||[[/li]]\n[[li]]lead\n|| c || d ||[[/li]]\n[[li]]after[[/li]]\n[[/ul]]",
            "<ul>\n<li>|| a || b ||</li>\n<li>lead<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>\n",
        ),
        (
            "ctrl-nested-outer-mid-li",
            "[[ul]]\n[[li]]outer1\n[[ul]]\n[[li]]inner\n|| 1 || 2 ||\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]",
            "<ul>\n<li>outer1<br />\n\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n</table></li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n",
        ),
        (
            "i221-ctrl-p13-end-li",
            "[[div class=\"case-p13\"]]\n[[ul]]\n[[li]]\n|| A || B ||\n|| C || D ||\n[[/li]]\n[[/ul]]\n[[/div]]",
            "<div class=\"case-p13\"><ul>\n<li>|| A || B ||<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>C</td>\n<td>D</td>\n</tr>\n</table></li>\n</ul></div>",
        ),
        // refcorr161 #321, #324, #325
        (
            "i321-live-witness-ul-li_-pipe-table-li",
            "[[ul]]\n[[li_]]\n||a||b||\n[[li]]c[[/li]]\n[[/ul]]",
            "<ul>\n<li style=\"list-style: none\">[[li_]]<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n",
        ),
        (
            "i324-live-witness-ul_-li_-multiline-pipe-closeli",
            "[[ul_]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c|| [[/li]]\n\n[[li]] d[[/li]]\n[[/ul]]",
            "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n||a||b||<br />\n||c|| [[/li]]</li>\n<li>d</li>\n</ul>",
        ),
        (
            "ctrl-i324-live-unscored-ul-li_-multiline-pipe",
            "[[ul]]\n[[li]]\na\n[[/li]]\n\n[[li_]] ||x||y||\n||a||b||\n||c|| [[/li]]\n\n[[li]] d[[/li]]\n[[/ul]]",
            "<ul>\n<li>a<br />\n[[li_]] ||x||y||<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n<tr>\n<td>c</td>\n</tr>\n</table>\n",
        ),
        (
            "i325-live-var-ol-li-plain-pipe-table-tail",
            "[[ol]]\n[[li]] \n||a||b||\ny\n[[/li]]\n[[/ol]]",
            "<ol>\n<li><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>y<br /></li>\n</ol><br />\n",
        ),
        (
            "i444-two-scored-divs-pipe-row",
            "|| [[div_ class=\"l\"]]\nLeft\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"l\">Left</div></td>\n<td><div class=\"r\">Right</div></td>\n</tr>\n</table>",
        ),
        (
            "i444-three-scored-divs-pipe-row",
            "|| [[div_ class=\"a\"]]\nA\n[[/div]] || [[div_ class=\"b\"]]\nB\n[[/div]] || [[div_ class=\"c\"]]\nC\n[[/div]] ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"a\">A</div></td>\n<td><div class=\"b\">B</div></td>\n<td><div class=\"c\">C</div></td>\n</tr>\n</table>",
        ),
        (
            "i444-two-rows-scored-divs",
            "|| [[div_ class=\"r1c1\"]]\nR1C1\n[[/div]] || [[div_ class=\"r1c2\"]]\nR1C2\n[[/div]] ||\n|| [[div_ class=\"r2c1\"]]\nR2C1\n[[/div]] || [[div_ class=\"r2c2\"]]\nR2C2\n[[/div]] ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><div class=\"r1c1\">R1C1</div></td>\n<td><div class=\"r1c2\">R1C2</div></td>\n</tr>\n<tr>\n<td><div class=\"r2c1\">R2C1</div></td>\n<td><div class=\"r2c2\">R2C2</div></td>\n</tr>\n</table>",
        ),
        (
            "i444-header-and-scored-divs",
            "||~ [[div_ class=\"h1\"]]\nH1\n[[/div]] ||~ [[div_ class=\"h2\"]]\nH2\n[[/div]] ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<th><div class=\"h1\">H1</div></th>\n<th><div class=\"h2\">H2</div></th>\n</tr>\n</table>",
        ),
        (
            "i444-ctrl-multiline-first-scored-div",
            "|| [[div_ class=\"l\"]]\nLine1\nLine2\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>\nLine2 ||\n<div class=\"r\">Right</div>\n||",
        ),
        (
            "i444-ctrl-nontable-line-scored-divs",
            "foo [[div_ class=\"l\"]]\nLeft\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||",
            "foo\n<div class=\"l\">Left</div>\n||\n<div class=\"r\">Right</div>\n||",
        ),
    ];

    let mut failures = Vec::new();
    for (name, source, expected) in cases {
        let actual = render(source);
        if actual != expected {
            failures.push(format!(
                "CASE {name}:\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn wikidot_simple_table_trailing_underscore_releases_pre_newline_blocks() {
    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }
    for (source, expected) in [
        (
            "|| a || _\n[[code]]\nx\n[[/code]] _\n5",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><div class=\"code\">\n<pre><code>x</code></pre></div>\n<br />\n5",
        ),
        (
            "|| a || _\n+ Heading",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><h1 id=\"toc0\"><span>Heading</span></h1>",
        ),
        (
            "|| a || _\n> quote",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><blockquote><p>quote</p></blockquote>",
        ),
        (
            "|| a || _\n----",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><hr>",
        ),
        (
            "|| a || _\n~~~~",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
        ),
        (
            "|| a || junk _\n[[code]]\nx\n[[/code]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><div class=\"code\">\n<pre><code>x</code></pre></div>",
        ),
        (
            "|| a || _\n[[math]]\nx\n[[/math]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x \\end{equation}</div>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source}");
    }
}

#[test]
fn wikidot_simple_table_header_single_space_and_underscore_collapsible_tabview() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokenization = ftml::tokenize(&preprocessed);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (source, expected) in [
        (
            "||~ --- ||~ --a-- ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<th><span style=\"text-decoration: line-through;\">-</span></th>\n<th>a&#8212;</th>\n</tr>\n</table>",
        ),
        (
            "||~  --- ||~  --a-- ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<th><span style=\"text-decoration: line-through;\">-</span></th>\n<th>&#8212;a</th>\n</tr>\n</table>",
        ),
        (
            "|| a || _\n[[collapsible]]\nbody\n[[/collapsible]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>body</p>",
        ),
        (
            "|| a || _\n[[collapsible]]body[[/collapsible]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>body</p>",
        ),
        (
            "|| a || _\n[[tabview]]\n[[tab T1]]\nbody\n[[/tab]]\n[[/tabview]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[tab T1]]<br />\nbody<br />\n[[/tab]]<br />\n[[/tabview]]</p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source}");
    }
}

#[test]
fn wikidot_blockquote_pipe_table_scored_inline_swallow() {
    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }
    for (source, expected) in [
        (
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "> outer\n>> || a || b ||\n>> [[a_ href=\"https://example.com\"]]lk[[/a]]",
            "<blockquote><p>outer</p><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "> outer\n>> || a || b ||\n>> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> back",
            "<blockquote><p>outer</p><blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>back</p></blockquote>",
        ),
        (
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> \n> \n> after_sp",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></blockquote>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source}");
    }
}

#[test]
fn wikidot_pipe_table_swallows_immediate_scored_anchor_line() {
    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }
    for (source, expected) in [
        (
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]line1\nline2[[/a]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2",
        ),
        (
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]only[[/a]]\nafter",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>after</p>",
        ),
        (
            "|| a || b ||\n\n[[a_ href=\"https://example.com\"]]kept[[/a]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><a href=\"https://example.com\">kept</a>",
        ),
        (
            "|| a || b ||\n[[a href=\"https://example.com\"]]unscored[[/a]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p><a href=\"https://example.com\">unscored</a></p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source}");
    }
}

#[test]
fn wikidot_underscore_break_releases_toc_and_bibliography() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut text = source.to_string();
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    let toc_out = render("|| a || b || _\n[[toc]]");
    assert!(
        toc_out.contains("</table>") && toc_out.contains("id=\"toc\""),
        "toc should be released after table row underscore break: {toc_out}"
    );
    let bib_out = render("|| a || b || _\n[[bibliography]]\n: k : v\n[[/bibliography]]");
    assert!(
        bib_out.contains("</table>") && bib_out.contains("class=\"bibitems\""),
        "bibliography should be released after table row underscore break: {bib_out}"
    );
}

#[test]
fn wikidot_simple_table_after_tabview_keeps_break() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut text =
        "[[tabview]]\n[[tab T]]\nx\n[[/tab]]\n[[/tabview]]\n|| c || d ||".to_string();
    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokenization = ftml::tokenize(&text);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(
        html.contains("<br />\n<table class=\"wiki-content-table\">"),
        "table after tabview closer should keep line break: {html}"
    );
}

#[test]
fn wikidot_pipe_table_multiline_scored_anchor_and_scored_list_blank_tail() {
    let render = |source: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    assert_eq!(
        render(
            "|| x || y ||\n[[a_ href=\"https://example.com\"]]\nunder-tbl\n[[/a]]\n----\npara"
        ),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table><p>para</p>"
    );
    assert_eq!(
        render(
            "|| x || y ||\n[[a_ href=\"https://example.com\"]]\nunder-tbl\n[[/a]]\n> q1\n> q2"
        ),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n<td>y</td>\n</tr>\n</table><p>q1<br />\nq2</p>"
    );
    assert_eq!(
        render("|| a || b ||\n\n[[ul_]][[li]]x\n\ny[[/li]][[li]]z[[/li]][[/ul]]"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\ny<ul>\n<li>z</li>\n</ul>"
    );
    assert_eq!(
        render("|| a || b ||\n\n[[ul_]][[li]]p\n\n|| c || d ||\n\nq[[/li]][[/ul]]"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>\nq"
    );
}

#[test]
fn wikidot_pipe_table_scored_anchor_block_chain_interactions() {
    let render = |source: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // Scored anchor wrapping blockquote followed by blank line + plain text
    assert_eq!(
        render(
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n> quoted\n[[/a]]\n\nend"
        ),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>quoted</p>\nend"
    );

    // Single-block void/heading scored anchor at EOF rejects pipe table
    let eof_hr =
        render("|| a || b ||\n[[a_ href=\"https://example.com\"]]\n----\n[[/a]]");
    assert!(
        eof_hr.starts_with("|| a || b ||<a href=\"https://example.com\"></a>")
            && eof_hr.contains("<hr"),
        "unexpected EOF hr output: {eof_hr}"
    );
    let eof_hd =
        render("|| a || b ||\n[[a_ href=\"https://example.com\"]]\n++ Subhead\n[[/a]]");
    assert!(
        eof_hd.starts_with("|| a || b || <a href=\"https://example.com\"></a>")
            && eof_hd.contains("Subhead</span></a></h2>"),
        "unexpected EOF heading output: {eof_hd}"
    );

    // Single-block scored anchor chain followed by next pipe row embeds into joined cell
    let join_hd = render(
        "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n++ Subhead\n[[/a]]\n|| c || d ||",
    );
    assert!(
        join_hd.contains("<td><h2")
            && !join_hd.contains("<td><a href=\"https://example.com\"></a><h2")
            && join_hd.contains("<td>c</td>"),
        "unexpected joined heading cell output: {join_hd}"
    );
    let join_chain = render(
        "|| a || b ||\n[[a_ href=\"https://example.com/1\"]]\n----\n[[/a]]\n[[a_ href=\"https://example.com/2\"]]\n++ H2\n[[/a]]\n|| c || d ||",
    );
    assert!(
        join_chain.contains("<td><a href=\"https://example.com/1\"></a><hr")
            && join_chain.contains("<h2")
            && join_chain.contains("<td>c</td>"),
        "unexpected joined chain output: {join_chain}"
    );

    // Heading + void block inside scored anchor swallows heading and emits void + bare tail
    let hd_void_tail = render(
        "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n++ H2\n----\n[[/a]]\n\nend",
    );
    assert!(
        hd_void_tail.contains("</table><hr")
            && hd_void_tail.ends_with("end")
            && !hd_void_tail.contains("<h2"),
        "unexpected heading+void tail output: {hd_void_tail}"
    );
    let hd_void_pipe = render(
        "|| a || b ||\n[[a_ href=\"https://example.com\"]]\n++ H2\n~~~~\n[[/a]]\n|| c || d ||",
    );
    assert!(
        hd_void_pipe.contains("clear:both")
            && hd_void_pipe.ends_with("|| c || d ||")
            && !hd_void_pipe.contains("<h2"),
        "unexpected heading+void pipe output: {hd_void_pipe}"
    );

    // Multi-anchor single-block chain followed by blank line + plain text swallows chain & tail
    assert_eq!(
        render(
            "|| a || b ||\n[[a_ href=\"https://example.com/1\"]]\n++ H1\n[[/a]]\n[[a_ href=\"https://example.com/2\"]]\n++ H2\n[[/a]]\n\nend"
        ),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>"
    );
}
