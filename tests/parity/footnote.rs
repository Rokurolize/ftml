use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::{ParseError, ParseErrorKind};
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::Element;
use std::borrow::Cow;

fn dummy_page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("some-page"),
        category: None,
        site: Cow::Borrowed("sandbox"),
        title: Cow::Borrowed("A page for the age"),
        alt_title: None,
        score: ScoreValue::Float(69.0),
        tags: vec![Cow::Borrowed("tale"), Cow::Borrowed("_cc")],
        language: Cow::Borrowed("default"),
    }
}

fn render_wikidot(source: &str) -> (String, Vec<ParseError>) {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    (HtmlRender.render(&tree, &page_info, &settings).body, errors)
}

#[test]
fn footnote_rejects_nested_footnote_blocks() {
    let page_info = dummy_page_info();
    let wikidot = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[footnote]][[footnoteblock]][[/footnote]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &wikidot).into();

    assert!(
        errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::RuleFailed),
        "Wikidot: {errors:#?}",
    );

    let html = HtmlRender.render(&tree, &page_info, &wikidot).body;
    assert!(html.contains("footnoteblock"), "Wikidot: {html}");

    let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let (tree_j, errors_j) = ftml::parse(&tokenization, &page_info, &wikijump).into();
    assert!(
        errors_j
            .iter()
            .any(|error| error.kind() == ParseErrorKind::FootnotesNested),
        "Wikijump: {errors_j:#?}",
    );
    let html_j = HtmlRender.render(&tree_j, &page_info, &wikijump).body;
    assert!(html_j.contains("footnoteblock"), "Wikijump: {html_j}");
}

#[test]
fn footnote_module_first_content_stays_literal() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[footnote]][[module Rate]][[/footnote]]");
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert_eq!(tree.footnotes.len(), 1);
    let body_text: String = tree.footnotes[0]
        .iter()
        .map(|element| match element {
            Element::Text(text) => text.as_ref(),
            _ => panic!("unexpected footnote body element: {element:?}"),
        })
        .collect();
    assert_eq!(body_text, "[[module Rate]]");
}

#[test]
fn wikidot_footnote_lowers_inline_span_scopes() {
    let (html, errors) = render_wikidot(
        "before[[footnote]]以[[span class=\"ruby\"]]精神-物质[[span class=\"rt\"]]灵与肉[[/span]][[/span]]后[[/footnote]]after[[footnoteblock]]",
    );

    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        html.contains(
            ". 以<span class=\"ruby\">精神-物质<span class=\"rt\">灵与肉</span></span>后",
        ),
        "{html}",
    );
}

#[test]
fn wikidot_footnote_block_ignores_unknown_arguments() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[footnoteblock bogus=\"true\"]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        tree.elements
            .iter()
            .any(|element| matches!(element, Element::FootnoteBlock { .. }))
    );
}

#[test]
fn wikidot_second_footnote_block_remains_literal() {
    let (html, errors) = render_wikidot(
        "Alpha[[footnote]]A[[/footnote]]\n[[footnoteblock]]\n\nBeta[[footnote]]B[[/footnote]]\n[[footnoteblock]]",
    );

    assert!(!errors.is_empty());
    assert_eq!(html.matches("class=\"footnotes-footer\"").count(), 1);
    assert!(html.contains("Beta<sup class=\"footnoteref\""), "{html}");
    assert!(html.contains("<br />\n[[footnoteblock]]</p>"), "{html}");
}

#[test]
fn wikidot_multiline_footnote_unwraps_its_first_paragraph() {
    let (html, errors) = render_wikidot(
        "Apple[[footnote]]\nfirst line\n\nsecond paragraph\nlast line\n[[/footnote]]",
    );

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        html.contains("\">1</a>. first line\n<p>second paragraph<br />\nlast line</p>"),
        "{html}",
    );
    assert!(!html.contains("\">1</a>. <p>first line</p>"), "{html}");
}

#[test]
fn wikidot_footnote_closes_at_closer_on_quote_line() {
    let source = "First[[footnote]] excerpt\n> quoted one [[/footnote]] and second[[footnote]] excerpt two\n> quoted two [[/footnote]] done.\n\n[[div]]\n[[code]]\ncode body\n[[/code]]\n[[/div]]\n\n[[footnoteblock]]";
    let (html, errors) = render_wikidot(source);

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("<blockquote>"), "{html}");
    assert!(html.contains("quoted one"), "{html}");
    assert!(html.contains("quoted two"), "{html}");
    assert!(html.contains("<div class=\"code\">"), "{html}");
    assert!(html.contains("code body"), "{html}");
    assert!(!html.contains("[[footnote]]"), "{html}");
    assert!(!html.contains("[[code]]"), "{html}");

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert_eq!(tree.footnotes.len(), 2);
}

#[test]
fn wikidot_footnote_renders_mid_line_math_opener() {
    let (html, errors) = render_wikidot(
        "Text[[footnote]]note [[math]]\nx^2\n[[/math]] end[[/footnote]] done.\n\n[[footnoteblock]]",
    );

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("class=\"math-equation\""), "{html}");
    assert!(
        html.contains("\\begin{equation} x^2 \\end{equation}"),
        "{html}"
    );
    assert!(html.contains("<p>end</p>"), "{html}");
}

#[test]
fn wikidot_footnote_leaves_single_line_math_block_literal() {
    let (html, _) = render_wikidot(
        "Text[[footnote]]See [[math]] x^2 [[/math]] here[[/footnote]]\n\n[[footnoteblock]]",
    );

    assert!(!html.contains("class=\"math-equation\""), "{html}");
    assert!(html.contains("See [[math]] x^2 [[/math]] here"), "{html}");
}

#[test]
fn wikidot_footnote_from_table_header_renders_math_block() {
    let (html, errors) = render_wikidot(
        "||~ N ||~ x[[footnote]]\n[[math]]\nx^2\n[[/math]] tail\n[[/footnote]]||\n|| a ||\n\n[[footnoteblock]]",
    );

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("<th>x<sup class=\"footnoteref\""), "{html}");
    assert!(html.contains("class=\"math-equation\""), "{html}");
    assert!(
        html.contains("\\begin{equation} x^2 \\end{equation}"),
        "{html}"
    );
    assert!(html.contains("<p>tail</p>"), "{html}");
    assert!(!html.contains("[[math]]"), "{html}");
}

#[test]
fn wikidot_footnote_block_ignores_hide_true() {
    let (html, errors) = render_wikidot(
        "Apple[[footnote]]Banana[[/footnote]]\n\n[[footnoteblock hide=\"true\"]]",
    );

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("class=\"footnotes-footer\""), "{html}");
    assert!(html.contains(">1</a>. Banana</div>"), "{html}");
}

#[test]
fn wikidot_adjacent_footnotes_with_closed_raw_bodies_stay_separate() {
    let (html, _) = render_wikidot(
        "[[/footnote]][[footnote]]\n@@ @@\n[[/footnote]][[footnote]] \n@@ @@\n[[/footnote]][[footnote]] ",
    );
    assert_eq!(
        html,
        "<p>[[/footnote]]\
         <sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>\
         <sup class=\"footnoteref\"><a id=\"footnoteref-2\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-2')\">2</a></sup>\
         [[footnote]]</p>\
         <div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>\
         <div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. <span style=\"white-space: pre-wrap;\">&#32;</span></div>\
         <div class=\"footnote-footer\" id=\"footnote-2\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. <span style=\"white-space: pre-wrap;\">&#32;</span></div>\
         </div>",
    );

    let (same_line, errors) =
        render_wikidot("[[footnote]]@@x@@[[/footnote]][[footnote]]@@y@@[[/footnote]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(same_line.contains("id=\"footnote-1\""), "{same_line}");
    assert!(same_line.contains("id=\"footnote-2\""), "{same_line}");
    assert!(!same_line.contains("[[/footnote]]"), "{same_line}");

    let (empty_raw, errors) =
        render_wikidot("[[footnote]]@@@@[[/footnote]][[footnote]]@@@@[[/footnote]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(empty_raw.contains("id=\"footnote-1\""), "{empty_raw}");
    assert!(empty_raw.contains("id=\"footnote-2\""), "{empty_raw}");

    let (nested, _) =
        render_wikidot("[[footnote]]a[[footnote]]b[[/footnote]]c[[/footnote]]");
    assert!(nested.contains("id=\"footnote-1\""), "{nested}");
    assert!(!nested.contains("id=\"footnote-2\""), "{nested}");
    assert!(nested.contains(">1</a>. a[[footnote]]b</div>"), "{nested}");

    let (unpaired_cross, errors) =
        render_wikidot("[[footnote]]@@[[/footnote]] [[footnote]]@@[[/footnote]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        unpaired_cross.contains("id=\"footnote-1\""),
        "{unpaired_cross}"
    );
    assert!(
        !unpaired_cross.contains("id=\"footnote-2\""),
        "{unpaired_cross}"
    );
    assert!(
        unpaired_cross.contains(
            "<span style=\"white-space: pre-wrap;\">[[/footnote]]&#32;[[footnote]]</span>"
        ),
        "{unpaired_cross}",
    );
}

#[test]
fn wikidot_footnoteblock_multiline_title_collapses_newline_to_space() {
    let (html, errors) = render_wikidot(
        "A[[footnote]]1[[/footnote]]\n\n[[footnoteblock title=\"Line1\nLine2\"]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        html.contains(r#"<div class="title">Line1 Line2</div>"#),
        "{html}",
    );
}

#[test]
fn wikidot_refcorr169_footnoteblock_trailing_ws_before_blank_line() {
    let (tab_tabview, errors) = render_wikidot(
        "x[[footnote]]f[[/footnote]]\n[[footnoteblock]]\t\n\n[[tabview]]\n[[tab T]]a[[/tab]]\n[[/tabview]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        tab_tabview.contains("</div></div><br />\n<div id=\"wiki-tabview-"),
        "{tab_tabview}",
    );

    let (spaces_para, errors) =
        render_wikidot("x[[footnote]]f[[/footnote]]\n[[footnoteblock]]  \n\npara");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        spaces_para.ends_with("</div></div><br />\n<p>para</p>"),
        "{spaces_para}",
    );

    let (notab_tabview, errors) = render_wikidot(
        "x[[footnote]]f[[/footnote]]\n[[footnoteblock]]\n\n[[tabview]]\n[[tab T]]a[[/tab]]\n[[/tabview]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        notab_tabview.contains("</div></div><div id=\"wiki-tabview-"),
        "{notab_tabview}",
    );

    let (eof_spaces, errors) = render_wikidot(
        "a[[footnote]]fn[[/footnote]]\n\n[[footnoteblock title=\"Notes\"]]  ",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        eof_spaces.ends_with("1</a>. fn</div></div>"),
        "{eof_spaces}",
    );
}

#[test]
fn wikidot_refcorr171_duplicate_footnoteblock_and_scored_anchor_boundaries() {
    let (dup_tab_blank, errors) = render_wikidot(
        "x[[footnote]]f[[/footnote]]\n[[footnoteblock]]\t\n\nAfter\n[[footnoteblock]]",
    );
    assert!(!errors.is_empty());
    assert!(
        dup_tab_blank
            .ends_with("</div></div><br />\n<p>After<br />\n[[footnoteblock]]</p>"),
        "{dup_tab_blank}",
    );

    let (dup_spaces_eof_tab, errors) = render_wikidot(
        "x[[footnote]]f[[/footnote]]\n[[footnoteblock]]   \n\nAfter\n[[footnoteblock]]\t",
    );
    assert!(!errors.is_empty());
    assert!(
        dup_spaces_eof_tab
            .ends_with("</div></div><br />\n<p>After<br />\n[[footnoteblock]]</p>"),
        "{dup_spaces_eof_tab}",
    );

    let (eof_tab_ctrl, errors) =
        render_wikidot("x[[footnote]]f[[/footnote]]\n[[footnoteblock]]\t");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        eof_tab_ctrl.ends_with("1</a>. f</div></div>"),
        "{eof_tab_ctrl}",
    );

    let (tab_blank_scored_anchor, errors) = render_wikidot(
        "x[[footnote]]f[[/footnote]]\n[[footnoteblock]]\t\n\n[[a_ href=\"#top\"]]top[[/a]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        tab_blank_scored_anchor.ends_with("</div></div><a href=\"#top\">top</a>"),
        "{tab_blank_scored_anchor}",
    );

    let (tab_singlenl_scored_anchor, errors) = render_wikidot(
        "x[[footnote]]f[[/footnote]]\n[[footnoteblock]]\t\n[[a_ href=\"#top\"]]top[[/a]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        tab_singlenl_scored_anchor.ends_with("</div></div><a href=\"#top\">top</a>"),
        "{tab_singlenl_scored_anchor}",
    );

    let (tab_blank_unscored_anchor, errors) = render_wikidot(
        "x[[footnote]]f[[/footnote]]\n[[footnoteblock]]\t\n\n[[a href=\"#top\"]]top[[/a]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        tab_blank_unscored_anchor
            .ends_with("</div></div><br />\n<p><a href=\"#top\">top</a></p>"),
        "{tab_blank_unscored_anchor}",
    );

    let (notab_blank_scored_anchor, errors) = render_wikidot(
        "x[[footnote]]f[[/footnote]]\n[[footnoteblock]]\n\n[[a_ href=\"#top\"]]top[[/a]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        notab_blank_scored_anchor.ends_with("</div></div><a href=\"#top\">top</a>"),
        "{notab_blank_scored_anchor}",
    );
}

#[test]
fn refcorr373_footnoteblock_before_nested_scored_anchor_and_following_paragraph() {
    let (html, errors) = render_wikidot(
        "[[footnote]]f[[/footnote]]\n[[footnoteblock]]\n\n[[a_]]\n[[a]]x[[/a]]\n[[/a]]\n\n[[a target=\"``x``\"]]a[[/a]]\n\n[[a href=\"#``x``\"]]a[[/a]]\n\n[[a href=\"a:b c\"]]x[[/a]]\n\n: [[span_]]x[[/span]]\n+ h\n\n----",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<p><sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div><a href=\"\"></a><a href=\"\">x</a><p><a href=\"\" target=\"\">a</a></p><p><a href=\"\">a</a></p><p><a href=\"a:b-c\">x</a></p><hr>",
    );

    for (source, expected) in [
        (
            "[[div]]\ny\n[[/div]]\n\n[[a_]]\n[[a]]x[[/a]]\n[[/a]]\n\np",
            "<div><p>y</p></div><a href=\"\"></a><a href=\"\">x</a><p>p</p>",
        ),
        (
            "----\n\n[[a_]]\n[[a]]x[[/a]]\n[[/a]]\n\np",
            "<hr><a href=\"\"></a><a href=\"\">x</a><p>p</p>",
        ),
        (
            "+ H\n\n[[a_]]\n[[a]]x[[/a]]\n[[/a]]\n\np",
            "<h1 id=\"toc0\"><span>H</span></h1><a href=\"\"></a><a href=\"\">x</a><p>p</p>",
        ),
        (
            "~~~~\n\n[[a_]]\n[[a]]x[[/a]]\n[[/a]]\n\np",
            "<div style=\"clear:both; height: 0px; font-size: 1px\"></div><a href=\"\"></a><a href=\"\">x</a><p>p</p>",
        ),
        (
            "[[bibliography]]\n: k : r\n[[/bibliography]]\n\n[[a_]]\n[[a]]x[[/a]]\n[[/a]]\n\np",
            "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. r</div></div><a href=\"\"></a><a href=\"\">x</a><p>p</p>",
        ),
        (
            "[[note]]\ny\n[[/note]]\n\n[[a_]]\n[[a]]x[[/a]]\n[[/a]]\n\np",
            "<div class=\"wiki-note\"><p>y</p></div><a href=\"\"></a><a href=\"\">x</a><p>p</p>",
        ),
        (
            "> y\n\n[[a_]]\n[[a]]x[[/a]]\n[[/a]]\n\np",
            "<blockquote><p>y</p></blockquote><a href=\"\"></a><a href=\"\">x</a><p>p</p>",
        ),
        (
            "[[div_ class=\"a\"]]\nd\n[[/div]]\n[[a_ href=\"http://example.com\"]]  link inner  [[/a]] \nafter",
            "<div class=\"a\">d</div><a href=\"http://example.com\">link inner</a><br />\nafter",
        ),
    ] {
        let (rendered, errs) = render_wikidot(source);
        assert!(errs.is_empty(), "{source:?}: {errs:#?}");
        assert_eq!(rendered, expected, "{source:?}");
    }
}

#[test]
fn wikidot_footnote_trailing_center_line_renders_centered_paragraph() {
    let (after_newline_lead, errors) =
        render_wikidot("[[footnote]]\nleadcl09\n= centerwordcl09[[/footnote]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        after_newline_lead.contains(
            "1</a>. leadcl09\n<p style=\"text-align: center;\">centerwordcl09</p></div>"
        ),
        "{after_newline_lead}",
    );

    let (after_inline_lead, errors) =
        render_wikidot("A[[footnote]]introbs06\n= centered[[/footnote]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        after_inline_lead.contains(
            "1</a>. introbs06\n<p style=\"text-align: center;\">centered</p></div>"
        ),
        "{after_inline_lead}",
    );

    let (first_line_only, errors) =
        render_wikidot("[[footnote]]\n= centered[[/footnote]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        !first_line_only.contains("text-align: center;"),
        "{first_line_only}",
    );
}

#[test]
fn wikidot_empty_mid_doc_footnoteblock_trailing_ws_keeps_break() {
    let cases = [
        (
            "i401-min-empty-fnb-tab-heading",
            "A\n[[footnoteblock]]\t\n+ H",
            "<p>A<br /></p><h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "i401-min-note-empty-fnb-tab-heading",
            "[[note]]\nA\n[[/note]]\n[[footnoteblock]]\t\n+ H",
            "<div class=\"wiki-note\"><p>A</p></div><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "i401-var-space-heading",
            "A\n[[footnoteblock]] \n+ H",
            "<p>A<br /></p><h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "i401-var-tab-para",
            "A\n[[footnoteblock]]\t\nB",
            "<p>A<br />\n<br />\nB</p>",
        ),
        (
            "i401-ctrl-note-empty-fnb-notab",
            "[[note]]\nA\n[[/note]]\n[[footnoteblock]]\n+ H",
            "<div class=\"wiki-note\"><p>A</p></div><h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "i401-ctrl-bof-tab-heading",
            "[[footnoteblock]]\t\n+ H",
            "<h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "i401-ctrl-bof-space-heading",
            "[[footnoteblock]] \n+ H",
            "<h1 id=\"toc0\"><span>H</span></h1>",
        ),
        ("i401-ctrl-eof-tab", "A\n[[footnoteblock]]\t", "<p>A</p>"),
        (
            "i401-ctrl-notab-heading",
            "A\n[[footnoteblock]]\n+ H",
            "<p>A</p><h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "ctrl-div-tab-heading",
            "[[div]]\nA\n[[/div]]\n[[footnoteblock]]\t\n+ H",
            "<div><p>A</p></div><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "ctrl-blank-before-tab-heading",
            "A\n\n[[footnoteblock]]\t\n+ H",
            "<p>A</p><h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "ctrl-tab-blank-after-heading",
            "A\n[[footnoteblock]]\t\n\n+ H",
            "<p>A<br /></p><h1 id=\"toc0\"><span>H</span></h1>",
        ),
        (
            "ctrl-tab-blank-after-para",
            "A\n[[footnoteblock]]\t\n\nB",
            "<p>A<br /></p><p>B</p>",
        ),
    ];

    for (case_id, input, expected) in cases {
        let (html, errors) = render_wikidot(input);
        assert!(errors.is_empty(), "case {case_id}: {errors:#?}");
        assert_eq!(html, expected, "case {case_id}");
    }

    let (nonempty_after, errors) =
        render_wikidot("A\n[[footnoteblock]]\t\n+ H\n\nB[[footnote]]f[[/footnote]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        nonempty_after
            .contains("</div></div><br />\n<h1 id=\"toc0\"><span>H</span></h1>"),
        "{nonempty_after}",
    );
    assert!(
        nonempty_after.starts_with("<p>A</p><div class=\"footnotes-footer\">"),
        "{nonempty_after}",
    );
}

#[test]
fn wikidot_refcorr186_footnote_unwrapped_parabreak_pipe_table() {
    let prefix = "<p>A<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>.</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. ";
    let cases = [
        (
            "i418-min-01-footnote-unwrapped-pipe-table",
            "A[[footnote]]\nMulti\n\nParagraph\n|| a || b ||\n[[/footnote]].",
            "MultiParagraph<br />\n\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "i418-min-02-footnote-three-para-pipe-table",
            "A[[footnote]]\nP1\n\nP2\n|| a || b ||\n\nP3\n[[/footnote]].",
            "P1P2<br />\n\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\n<p>P3</p>",
        ),
        (
            "i418-var-01-footnote-unwrapped-strong-pipe-table",
            "A[[footnote]]\nP1\n\n**P2**\n|| a || b ||\n[[/footnote]].",
            "P1<strong>P2</strong><br />\n\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "ctrl-i418-footnote-two-para-standard",
            "A[[footnote]]\nP1\n\nP2\n[[/footnote]].",
            "P1\n<p>P2</p>",
        ),
        (
            "ctrl-i418-footnote-blank-line-before-pipe-table",
            "A[[footnote]]\nP1\n\nP2\n\n|| a || b ||\n[[/footnote]].",
            "P1\n<p>P2</p>\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "ctrl-i418-footnote-direct-pipe-table-after-blank-line",
            "A[[footnote]]\nP1\n\n|| a || b ||\n[[/footnote]].",
            "P1\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "ctrl-i418-footnote-p2-followed-by-div",
            "A[[footnote]]\nP1\n\nP2\n[[div]]D[[/div]]\n[[/footnote]].",
            "P1\n<p>P2<br />\n[[div]]D[[/div]]</p>",
        ),
        (
            "ctrl-i418-footnote-p2-followed-by-tableadv",
            "A[[footnote]]\nP1\n\nP2\n[[table]]\n[[row]]\n[[cell]]c[[/cell]]\n[[/row]]\n[[/table]]\n[[/footnote]].",
            "P1\n<p>P2</p>\n<table>\n<tr>\n<td>c</td>\n</tr>\n</table>",
        ),
    ];
    for (case_id, input, expected_inner) in cases {
        let (html, errors) = render_wikidot(input);
        assert!(errors.is_empty(), "case {case_id}: {errors:#?}");
        let expected = format!("{prefix}{expected_inner}</div></div>");
        assert_eq!(html, expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr194_i440_scored_inline_blank_lines() {
    let prefix = "<p>X<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. ";
    let cases: &[(&str, &str, &str)] = &[
        (
            "i440-fn-scored-span-blank-text",
            "X[[footnote]][[span_ class=\"s\"]]\nA\n[[/span]]\n\nB[[/footnote]]",
            "<span class=\"s\">A</span>B",
        ),
        (
            "i440-fn-scored-span-blank-anchor",
            "X[[footnote]][[span_ class=\"s\"]]\nA\n[[/span]]\n\n[[a_ href=\"https://example.com\"]]\nB\n[[/a]][[/footnote]]",
            "<span class=\"s\">A</span><a href=\"https://example.com\">B</a>",
        ),
        (
            "i440-fn-scored-span-two-blanks",
            "X[[footnote]][[span_ class=\"s\"]]\nA\n[[/span]]\n\nB\n\nC[[/footnote]]",
            "<span class=\"s\">A</span>B\n<p>C</p>",
        ),
        (
            "i440-fn-scored-anchor-blank-text",
            "X[[footnote]][[a_ href=\"https://example.com\"]]\nA\n[[/a]]\n\nB[[/footnote]]",
            "<a href=\"https://example.com\">A</a>B",
        ),
        (
            "i440-fn-text-blank-scored-anchor",
            "X[[footnote]]A\n\n[[a_ href=\"https://example.com\"]]\nB\n[[/a]][[/footnote]]",
            "A<a href=\"https://example.com\">B</a>",
        ),
        (
            "i440-ctrl-unscored-span-blank-text",
            "X[[footnote]][[span class=\"s\"]]\nA\n[[/span]]\n\nB[[/footnote]]",
            "<span class=\"s\"><br />\nA<br /></span> \n<p>B</p>",
        ),
    ];
    for (case_id, input, expected_inner) in cases {
        let (html, errors) = render_wikidot(input);
        assert!(errors.is_empty(), "case {case_id}: {errors:#?}");
        let expected = format!("{prefix}{expected_inner}</div></div>");
        assert_eq!(html, expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr78_trailing_continuation_parity() {
    let ref1 = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
    let ref2 = "<sup class=\"footnoteref\"><a id=\"footnoteref-2\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-2')\">2</a></sup>";
    let fn1_empty = "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.</div>";
    let fn1_x = "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. x</div>";
    let fn2_x = "<div class=\"footnote-footer\" id=\"footnote-2\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. x</div>";
    let footer_hdr =
        "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>";

    let cases: &[(&str, &str, String)] = &[
        (
            "primary-trailing-continuation",
            "[[footnote]][[/footnote]]\\",
            format!("\n\n{ref1}<br />\n{footer_hdr}{fn1_empty}</div>"),
        ),
        (
            "nonempty-trailing-continuation",
            "[[footnote]]x[[/footnote]]\\",
            format!("\n\n{ref1}<br />\n{footer_hdr}{fn1_x}</div>"),
        ),
        (
            "two-refs-trailing-continuation",
            "[[footnote]][[/footnote]]\n\n[[footnote]]x[[/footnote]]\\",
            format!("\n\n{ref1}{ref2}<br />\n{footer_hdr}{fn1_empty}{fn2_x}</div>"),
        ),
        (
            "text-lead-trailing-continuation",
            "a\n[[footnote]][[/footnote]]\\",
            format!("\n\na{ref1}<br />\n{footer_hdr}{fn1_empty}</div>"),
        ),
        (
            "plain-control-empty",
            "[[footnote]][[/footnote]]",
            format!("<p>{ref1}</p>{footer_hdr}{fn1_empty}</div>"),
        ),
        (
            "slash-space-control",
            "[[footnote]][[/footnote]]\\ ",
            format!("<p>{ref1}\\</p>{footer_hdr}{fn1_empty}</div>"),
        ),
    ];
    for (case_id, input, expected) in cases {
        let (html, errors) = render_wikidot(input);
        assert!(errors.is_empty(), "case {case_id}: {errors:#?}");
        assert_eq!(html, *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_single_line_footnote_after_clear_float_prefix_does_not_duplicate_line() {
    let page_info = dummy_page_info();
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

    let cases = [
        ("~~~~ a[[footnote]]fn[[/footnote]]", "1</a>. fn</div>"),
        ("~~~~a[[footnote]]fn[[/footnote]]", "1</a>. fn</div>"),
        ("~~~~< a[[footnote]]fn[[/footnote]]", "1</a>. fn</div>"),
        ("~~~~> a[[footnote]]fn[[/footnote]]", "1</a>. fn</div>"),
        ("~~~~ a[[footnote]][[/footnote]]", "1</a>.</div>"),
    ];
    for (source, expected_tail) in cases {
        let html = render(source);
        assert!(
            html.contains(expected_tail),
            "source={source:?} expected {expected_tail:?} in {html:?}"
        );
        assert!(
            !html.contains("[[footnote]]"),
            "source={source:?} duplicated opener in {html:?}"
        );
    }
}

fn render(source: &str) -> String {
    let mut text = source.to_string();
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokens = ftml::tokenize(&text);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_footnote_trailing_underscore_break_parity() {
    for source in [
        "x[[footnote]]a _[[/footnote]]\n[[footnoteblock]]",
        "x[[footnote]]a _\n[[/footnote]]\n[[footnoteblock]]",
        "x[[footnote]]a  _[[/footnote]]\n[[footnoteblock]]",
        "x[[footnote]]a _\n[!-- c --][[/footnote]]\n[[footnoteblock]]",
    ] {
        let html = render(source);
        assert!(
            html.contains("1</a>. a<br />\n<br />\n</div>"),
            "expected trailing double break for {source:?}: {html}"
        );
    }
    let only_u = render("x[[footnote]] _[[/footnote]]\n[[footnoteblock]]");
    assert!(
        only_u.contains("1</a>. _</div>"),
        "lone underscore stays literal: {only_u}"
    );
    let raw_u = render("x[[footnote]]@@a _@@[[/footnote]]\n[[footnoteblock]]");
    assert!(
        !raw_u.contains("<br />"),
        "raw underscore stays literal: {raw_u}"
    );
    let fnb_code = render("[[footnoteblock]] \\\n[[code type=\"txt\"]]\nfoo\n[[/code]]");
    assert!(
        !fnb_code.contains("<br />") && fnb_code.contains("<div class=\"code\">"),
        "BOF empty footnoteblock before continued code block omits stray break: {fnb_code}"
    );
}

#[test]
fn wikidot_footnoteblock_with_args_trailing_ws_and_bof_block_followers() {
    let render = |source: &str| {
        let mut preprocessed = source.to_string();
        ftml::preprocess(&mut preprocessed);
        let tokens = ftml::tokenize(&preprocessed);
        let page_info = dummy_page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };
    assert_eq!(
        render("[[footnoteblock title=\"Notes\"]] \n[[footnoteblock]]"),
        "<p><br />\n[[footnoteblock]]</p>"
    );
    assert_eq!(
        render("[[footnoteblock title=\"Notes\"]] \nhello"),
        "<p><br />\nhello</p>"
    );
    let with_fn =
        render("a[[footnote]]f[[/footnote]]\n[[footnoteblock title=\"Notes\"]] \nhello");
    assert!(
        with_fn.ends_with("</div></div><br />\n<br />\nhello"),
        "attributed footnoteblock trailing ws should match bare footnoteblock: {with_fn}"
    );
    assert_eq!(render("[[footnoteblock]] \n----"), "<hr>");
    assert_eq!(render("[[footnoteblock title=\"Notes\"]] \n----"), "<hr>");
    assert_eq!(
        render("[[footnoteblock]] \n~~~~"),
        "<div style=\"clear:both; height: 0px; font-size: 1px\"></div>"
    );
    assert_eq!(
        render("[[footnoteblock]] \n> quote"),
        "<blockquote><p>quote</p></blockquote>"
    );
    assert_eq!(
        render("[[footnoteblock]] \n* item"),
        "<ul>\n<li>item</li>\n</ul>"
    );
    assert_eq!(
        render("[[footnoteblock]] \n# item"),
        "<ol>\n<li>item</li>\n</ol>"
    );
    assert!(
        !render("[[footnoteblock]] \n[[toc]]").starts_with("<p><br /></p>"),
        "empty BOF footnoteblock before toc omits leading break paragraph"
    );
    assert!(
        !render("[[footnoteblock]] \n[[bibliography]]\n: a : A\n[[/bibliography]]")
            .starts_with("<p><br /></p>"),
        "empty BOF footnoteblock before bibliography omits leading break paragraph"
    );
    assert_eq!(
        render("[[footnoteblock]] \n: t : d"),
        "<br />\n<dl>\n<dt>t</dt>\n<dd>d</dd>\n</dl>\n"
    );
}

#[test]
fn wikidot_underscore_break_before_empty_footnoteblock_keeps_paragraph() {
    assert_eq!(
        render(" _\n[[footnoteblock]]\n----x"),
        "<p><br />\n<br />\n&#8212;&#8212;x</p>"
    );
    assert_eq!(
        render("a _\n[[footnoteblock]]\ntext"),
        "<p>a<br />\n<br />\ntext</p>"
    );
}

#[test]
fn wikidot_footnote_list_item_wrap_ignores_outer_document() {
    // refcorr360 (live captures): an explicit-list item inside a footnote
    // body is loose or tight against the footnote body alone; content in
    // the outer document after [[/footnote]] never flips the wrap.
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc360_cr03_ul_item_fuses_with_outer_tail",
            "Intro[[footnote]][[ul]]\n[[li]]b\n\nc[[/li]]\n[[/ul]][[/footnote]]\n\ntail",
            "<p>Intro<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>bc</li>\n</ul><br />\n</div></div>",
        ),
        (
            "rc360_cr08_ul_item_fuses_with_lead_and_outer_tail",
            "Intro[[footnote]]a\n[[ul]]\n[[li]]b\n\nc[[/li]]\n[[/ul]][[/footnote]]\n\ntail",
            "<p>Intro<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. a<br />\n\n<ul>\n<li>bc</li>\n</ul><br />\n</div></div>",
        ),
        (
            "rc360_cr04_ul_item_wraps_middle_segment_only",
            "Intro[[footnote]][[ul]]\n[[li]]b\n\nc\n\nd[[/li]]\n[[/ul]][[/footnote]]\n\ntail",
            "<p>Intro<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>b\n<p>c</p>\nd</li>\n</ul><br />\n</div></div>",
        ),
        (
            "rc360_ct18_ol_item_fuses_with_outer_tail",
            "n[[footnote]]note\n\n[[ol]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n[[/footnote]]\n\ntail",
            "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. note\n<ol>\n<li>ab</li>\n</ol><br />\n</div></div>",
        ),
        (
            "rc360_cr13_ul_item_fuses_at_document_end",
            "Intro[[footnote]]a\n\n[[ul]]\n[[li]]b\n\nc[[/li]]\n[[/ul]][[/footnote]]",
            "<p>Intro<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. a\n<ul>\n<li>bc</li>\n</ul><br />\n</div></div>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_footnote_list_follower_fuses_and_footnoteblock_wraps() {
    // refcorr360 ct03 (live captures): inside a footnote body, a blank
    // line between two explicit lists does not loosen the first list's
    // item when the second list runs to the end of the body.
    assert_eq!(
        render(
            "n[[footnote]][[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z[[/li]]\n[[/ul]][[/footnote]]"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>ab</li>\n</ul><br />\n\n<ul>\n<li>z</li>\n</ul><br />\n</div></div>"
    );
    // refcorr360 cv24 (live captures): a [[footnoteblock]] after the
    // list close and a blank line still wraps the item segment; the
    // footnoteblock veto belongs only to the cross-tag scan.
    assert_eq!(
        render(
            "[[ol]]\n[[li]]a\n\nb[[footnote]]fn[[/footnote]][[/li]]\n[[/ol]]\n\n[[footnoteblock]]"
        ),
        "<ol>\n<li>a\n<p>b<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p>\n</li>\n</ol><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn</div></div>"
    );
}

#[test]
fn wikidot_footnote_adjacent_lists_with_real_items_stay_separate() {
    // refcorr360 ct02 (live captures): two genuine adjacent explicit
    // lists in a footnote body stay separate; the trailing-list join in
    // the footnote chrome repair only absorbs a one-item list whose
    // item is quote-marker residue.
    assert_eq!(
        render(
            "n[[footnote]][[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]z[[/li]]\n[[/ul]][[/footnote]]"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>ab</li>\n</ul>\n<ul>\n<li>z</li>\n</ul><br />\n</div></div>"
    );
    assert_eq!(
        render(
            "n[[footnote]][[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]**z**[[/li]]\n[[/ul]][[/footnote]]"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>a</li>\n</ul>\n<ul>\n<li><strong>z</strong></li>\n</ul><br />\n</div></div>"
    );
    assert_eq!(
        render(
            "n[[footnote]][[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[ul]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]\n[[/ul]][[/footnote]]"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>a</li>\n</ul>\n<ul>\n<li style=\"list-style: none; display: inline\">\n<ul>\n<li>y</li>\n</ul>\n</li>\n</ul><br />\n</div></div>"
    );
}

#[test]
fn wikidot_footnote_scored_list_followers_fuse_last_segment() {
    // refcorr360 ct06/ct07 (live captures): a scored list inside a
    // footnote whose item segment is followed by a blank line and a
    // second scored list stays fused; the footnote blank scan skips
    // the following list before deciding.
    assert_eq!(
        render(
            "n[[footnote]][[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\n[[ol_]]\n[[li]]z[[/li]]\n[[/ol]][[/footnote]]\n\ntail"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ol>\n<li>ab</li>\n</ol>\n<ol>\n<li>z</li>\n</ol></div></div>"
    );
    assert_eq!(
        render(
            "n[[footnote]][[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\n\n[[ol_]]\n[[li]]z[[/li]]\n[[/ol]][[/footnote]]\n\ntail"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ol>\n<li>ab</li>\n</ol>\n<ol>\n<li>z</li>\n</ol></div></div>"
    );
    // refcorr360 cu06 (live captures): a horizontal rule right after
    // the scored list close is not trailing prose, so the segment
    // stays fused.
    assert_eq!(
        render(
            "Text[[footnote]]n\n\n[[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n----[[/footnote]]\n\ntail"
        ),
        "<p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. n\n<ol>\n<li>ab</li>\n</ol><hr></div></div>"
    );
    // A blank line and then the footnote close: no content follows,
    // so the segment stays fused.
    assert_eq!(
        render(
            "n[[footnote]][[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\n[[/footnote]]\n\ntail"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ol>\n<li>ab</li>\n</ol></div></div>"
    );
    // An unclosed following list counts as content: the segment wraps.
    assert_eq!(
        render(
            "n[[footnote]][[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\n[[ol_]]\n[[li]]z[[/footnote]]"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\n[[ol_]]<br />\n[[li]]z</div></div>"
    );
    // Two following lists that both close before the footnote close
    // still leave the segment fused.
    assert_eq!(
        render(
            "n[[footnote]][[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\n[[ol_]]\n[[li]]z[[/li]]\n[[/ol]]\n[[ol_]]\n[[li]]w[[/li]]\n[[/ol]][[/footnote]]"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ol>\n<li>ab</li>\n</ol>\n<ol>\n<li>z</li>\n</ol>\n<ol>\n<li>w</li>\n</ol></div></div>"
    );
    // A closed list followed by an unclosed one counts as content.
    assert_eq!(
        render(
            "n[[footnote]][[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\n[[ol_]]\n[[li]]z[[/li]]\n[[/ol]]\n[[ol_]]\n[[li]]w[[/footnote]]"
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\n<ol>\n<li>z</li>\n</ol>\n[[ol_]]<br />\n[[li]]w</div></div>"
    );
}

#[test]
fn wikidot_footnote_list_trailing_line_stays_bare() {
    // refcorr360 cr26 (live captures): a lone line right after an
    // explicit list inside a footnote body stays bare, like the same
    // shape at page level, even when the body opened with a
    // blank-separated segment.
    assert_eq!(
        render(
            "Intro[[footnote]]a\n\n[[ul]]\n[[li]]b\n\nc[[/li]]\n[[/ul]]\nnext[[/footnote]]\n\ntail"
        ),
        "<p>Intro<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. a\n<ul>\n<li>b\n<p>c</p>\n</li>\n</ul>\nnext</div></div>"
    );
    // refcorr360 cu09: a definition-list line after the list stays
    // bare as well.
    assert_eq!(
        render(
            "Text[[footnote]]n\n\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n: t : v[[/footnote]]\n\ntail"
        ),
        "<p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. n\n<ul>\n<li>a\n<p>b</p>\n</li>\n</ul>\n: t : v</div></div>"
    );
    // refcorr360 cu15: a table line after the list stays bare too.
    assert_eq!(
        render(
            "Text[[footnote]]n\n\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n||a||b||[[/footnote]]\n\ntail"
        ),
        "<p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. n\n<ul>\n<li>a\n<p>b</p>\n</li>\n</ul>\n||a||b||</div></div>"
    );
    // A blank-separated segment after the bare line still wraps.
    assert_eq!(
        render(
            "x[[footnote]]a\n\n[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\nnext\n\nmore[[/footnote]]"
        ),
        "<p>x<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. a\n<ul>\n<li>b</li>\n</ul>\nnext\n\n<p>more</p></div></div>"
    );
}

#[test]
fn wikidot_footnote_list_block_followers_wrap_last_segment() {
    // refcorr360 cu07 (live captures): a native list line right after
    // the list close makes the unscored item's trailing segment loose.
    assert_eq!(
        render(
            "Text[[footnote]]n\n\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n* item[[/footnote]]\n\ntail"
        ),
        "<p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. n\n<ul>\n<li>a\n<p>b</p>\n</li>\n</ul>\n<ul>\n<li>item</li>\n</ul></div></div>"
    );
    // refcorr360 cu17 (live captures): a math block right after the
    // list close also makes the trailing segment loose.
    assert_eq!(
        render(
            "Text[[footnote]]n\n\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[math]]\nx\n[[/math]][[/footnote]]\n\ntail"
        ),
        "<p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p>tail</p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. n\n<ul>\n<li>a\n<p>b</p>\n</li>\n</ul>\n[[math]]<br />\nx<br />\n[[/math]]</div></div>"
    );
}

#[test]
fn wikidot_crossed_note_tail_probe_does_not_duplicate_footnotes() {
    let (html, _) = render_wikidot(
        "[[note]]\n[[ol_]]\n[[li_]]\n[[note]]x[[/note]]\n[[/li]]\n[[/ol]]\n[[/note]]\n[[footnote]]One note[[/footnote]]",
    );

    assert!(html.contains("id=\"footnoteref-1\""), "{html}");
    assert!(!html.contains("id=\"footnoteref-2\""), "{html}");
    assert_eq!(
        html.matches("class=\"footnote-footer\"").count(),
        1,
        "{html}"
    );
    assert!(html.contains(">1</a>. One note</div>"), "{html}");
}

#[test]
fn wikidot_footnote_leading_collapsible_starts_on_its_own_line() {
    let html = render(
        "||n[[footnote]]\n****[[span]]\n[[collapsible]]\n[[tabview]]\n[[tab A]]\n**[[div]]\n[[/div]]**\n[[/tab]]\n[[/tabview]]\n[[/collapsible]]\n[[/span]]****\n[[/footnote]]||\n[[footnoteblock]]",
    );
    assert!(
        html.contains("1</a>.\n<div class=\"collapsible-block\">"),
        "{html}",
    );
}

#[test]
fn wikidot_email_placeholder_counter_footnotes() {
    let page_info = dummy_page_info();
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
            "basic_eof",
            "a[[footnote]]b[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "empty_body",
            "a[[footnote]][[/footnote]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "para_break",
            "W[[footnote]]a\n\nb[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "comment_space",
            "[[footnote]]a\n [!-- gap --]\nb[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "with_div",
            "W[[footnote]]a\n\n[[div]]\nq\n[[/div]][[/footnote]]\n\n[reader@example.org [[$x$]]]",
            14,
        ),
        (
            "with_list",
            "W[[footnote]]a\n\n* one[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            14,
        ),
        (
            "with_bq",
            "W[[footnote]]a\n\n> q[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            14,
        ),
        (
            "with_horiz",
            "W[[footnote]]a\n\n----\nb[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "explicit_fnb_before",
            "a[[footnote]]b[[/footnote]]\n[[footnoteblock]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "explicit_fnb_args_ws",
            "a[[footnote]]b[[/footnote]]\n[[footnoteblock title=\"N\"]] \n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "explicit_fnb_trail_text",
            "a[[footnote]]b[[/footnote]]\n[[footnoteblock]]  x\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "empty_fnb_mid_ws",
            "a\n[[footnoteblock]]  \nb\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "empty_fnb_bof_scored",
            "[[footnoteblock]] \n[[ul_]]\n[[li]]i[[/li]]\n[[/ul]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "empty_fnb_before_ul_bad_attr",
            "[[footnoteblock]] \n[[ul_x]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "empty_fnb_before_ul_bad_rb",
            "[[footnoteblock]] \n[[ul_ a]b]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "empty_fnb_before_short",
            "[[footnoteblock]] \n[[x]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "empty_fnb_before_text",
            "[[footnoteblock]] \nhello\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "empty_fnb_at_eof_text",
            "[reader@example.org [[$x$]]]\n[[footnoteblock]] x",
            4,
        ),
        (
            "prot_footnote_and_close",
            "@@[[footnote]]a[[/footnote]]@@\n[[footnote]]@@[[/footnote]]@@b[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "unclosed_footnote",
            "a[[footnote]]b\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "fnb_inside_fn",
            "a[[footnote]][[footnoteblock]][[/footnote]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "fnb_prot_then_real",
            "@@[[footnoteblock]]@@\na[[footnote]]b[[/footnote]]\n[[footnoteblock]]\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "empty_fnb_before_ul_ws_attr",
            "[[footnoteblock]] \n[[ul_ ]]\n[[li]]i[[/li]]\n[[/ul]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "empty_fnb_before_plain_line",
            "[[footnoteblock]] \n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "empty_fnb_before_non_nl",
            "[[footnoteblock]][[ul_]]\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "empty_fnb_before_other_tag",
            "[[footnoteblock]] \n[[div]]a[[/div]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "empty_fnb_ws_only_after_nl",
            "[[footnoteblock]] \n   \n[[ul_]]\n[[li]]i[[/li]]\n[[/ul]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "fn_leading_ws_eat",
            "a [[footnote]]b[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "empty_fnb_x_tag",
            "a\n[[footnoteblockx]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "two_footnotes",
            "a[[footnote]]1[[/footnote]] b[[footnote]]2[[/footnote]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "fnb_unclosed_before_eof",
            "[reader@example.org [[$x$]]]\n[[footnoteblock a",
            4,
        ),
        (
            "fnb_ul_no_rb_eof",
            "[reader@example.org [[$x$]]]\n[[footnoteblock]] \n[[ul_ a",
            5,
        ),
        (
            "empty_fnb_no_fnb_at_all",
            "[[footnote]]unclosed\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "empty_fnb_eof_fn",
            "a[[footnote]]b[[/footnote]]\n\n[[footnoteblock]]\n[reader@example.org [[$x$]]]",
            10,
        ),
    ];
    for &(id, source, expected) in cases {
        assert_eq!(counter(source), expected, "case {id}");
    }
    let counter_raw = |source: &str| {
        let tokenization = ftml::tokenize(source);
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
    assert_eq!(
        counter_raw("a [[footnote]]b[[/footnote]]\n\n[reader@example.org [[$x$]]]"),
        10,
    );
    assert_eq!(
        counter_raw(
            "[[footnoteblock]] \n   \n[[ul_]]\n[[li]]i[[/li]]\n[[/ul]]\n\n[reader@example.org [[$x$]]]"
        ),
        7,
    );
}

#[test]
fn wikidot_footnoteblock_head_attachment_and_container_recursion() {
    let footer = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. n</div></div>";
    let sup = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
    let cases = [
        (
            "p1a_space",
            "hi[[footnote]]n[[/footnote]]\n [[footnoteblock]]",
            format!("hi{sup}<br />\n<br />\n{footer}"),
        ),
        (
            "p1a_tab",
            "hi[[footnote]]n[[/footnote]]\n\t[[footnoteblock]]",
            format!("hi{sup}<br />\n<br />\n{footer}"),
        ),
        (
            "p1a_multiline",
            "a\nb[[footnote]]n[[/footnote]]\n [[footnoteblock]]",
            format!("a<br />\nb{sup}<br />\n<br />\n{footer}"),
        ),
        (
            "p1b_us_fn",
            "hi[[footnote]]n[[/footnote]] _\n[[footnoteblock]]",
            format!("hi{sup}<br />\n<br />\n{footer}"),
        ),
        (
            "p1b_us_blank_us",
            "hi[[footnote]]n[[/footnote]] _\n\n _\n[[footnoteblock]]",
            format!("hi{sup}<br />\n<br />\n<br />\n<br />\n{footer}"),
        ),
        (
            "p1b_us_blank_space",
            "hi[[footnote]]n[[/footnote]] _\n\n [[footnoteblock]]",
            format!("hi{sup}<br />\n<br />\n<br />\n{footer}"),
        ),
        (
            "p1c_col",
            "hi[[footnote]]n[[/footnote]]\n[[collapsible show=\"a\" hide=\"b\"]]\n[[footnoteblock]]\n[[/collapsible]]",
            format!(
                "<p>hi{sup}</p><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">a</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">b</a></div><div class=\"collapsible-block-content\">{footer}</div></div></div>"
            ),
        ),
        (
            "p1c_col_text",
            "hi[[footnote]]n[[/footnote]]\n[[collapsible show=\"a\" hide=\"b\"]]\npre [[footnoteblock]] post\n[[/collapsible]]",
            format!(
                "<p>hi{sup}</p><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">a</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">b</a></div><div class=\"collapsible-block-content\">pre<br />\n{footer}<br />\npost</div></div></div>"
            ),
        ),
        (
            "p1_neg_blank_space",
            "hi[[footnote]]n[[/footnote]]\n\n [[footnoteblock]]",
            format!("<p>hi{sup}</p><br />\n{footer}"),
        ),
        (
            "p1_neg_nofn",
            "hello\n [[footnoteblock]]",
            "<p>hello<br /></p>".to_string(),
        ),
        (
            "p1_neg_center",
            "= hi[[footnote]]n[[/footnote]]\n [[footnoteblock]]",
            format!("<p style=\"text-align: center;\">hi{sup}</p><br />\n{footer}"),
        ),
        ("p1_bof_space", " [[footnoteblock]]", String::new()),
        ("p1_line2_space", "\n [[footnoteblock]]", String::new()),
        (
            "p1_blank_line2_space",
            "\n\n [[footnoteblock]]",
            String::new(),
        ),
        (
            "p5_align_rate_fn",
            "[[>]]\n[[module Rate]]\n[[footnote]]n[[/footnote]]\n[[/>]]",
            format!(
                "<div style=\"text-align: right;\"><p>TODO: module Rate</p>{sup}</div>{footer}"
            ),
        ),
        (
            "p5_root_rate_blank_fn",
            "[[module Rate]]\n\n[[footnote]]n[[/footnote]]",
            format!("<p>TODO: module Rate</p>{sup}{footer}"),
        ),
        (
            "p5_neg_rate_word",
            "[[module Rate]]\nword",
            "<p>TODO: module Rate</p><p>word</p>".to_string(),
        ),
    ];
    for (id, source, expected) in cases {
        let (html, errors) = render_wikidot(source);
        assert!(errors.is_empty(), "{id}: {errors:#?}");
        assert_eq!(html, expected, "{id}");
    }
    let (tab_html, tab_errors) = render_wikidot(
        "hi[[footnote]]n[[/footnote]]\n[[tabview]]\n[[tab t]]\n[[footnoteblock]]\n[[/tab]]\n[[/tabview]]",
    );
    assert!(tab_errors.is_empty(), "{tab_errors:#?}");
    assert!(
        tab_html.contains(&format!("<div id=\"wiki-tab-0-0\">{footer}</div>")),
        "p1c_tab: {tab_html}",
    );
    assert!(
        !tab_html.contains(&format!("<p>{footer}</p>")),
        "p1c_tab: {tab_html}"
    );

    let page_info = dummy_page_info();
    let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokens = ftml::tokenize("hi[[footnote]]n[[/footnote]]\n [[footnoteblock]]");
    let (tree, errors) = ftml::parse(&tokens, &page_info, &wikijump).into();
    assert!(errors.is_empty(), "{errors:#?}");
    let wj_html = HtmlRender.render(&tree, &page_info, &wikijump).body;
    assert!(wj_html.contains("<p>hi"), "{wj_html}");
}
