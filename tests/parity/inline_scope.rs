use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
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

fn render_wikidot(source: &str) -> String {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_inline_scopes_reopen_in_paragraphs_after_separators() {
    for (source, expected) in [
        (
            "[[size 120%]]A\n====\nB[[/size]]",
            concat!(
                r#"<p><span style="font-size:120%;">A</span></p>"#,
                r#"<div class="content-separator" style="display: none:"></div>"#,
                r#"<p><span style="font-size:120%;">B</span></p>"#,
            ),
        ),
        (
            "[[size 120%]]A\n----\nB[[/size]]",
            concat!(
                r#"<p><span style="font-size:120%;">A</span></p>"#,
                "<hr>",
                r#"<p><span style="font-size:120%;">B</span></p>"#,
            ),
        ),
        (
            "[[span]]A\n====\nB[[/span]]",
            concat!(
                "<p><span>A</span></p>",
                r#"<div class="content-separator" style="display: none:"></div>"#,
                "<p><span>B</span></p>",
            ),
        ),
        (
            "[[span]]A\n----\nB[[/span]]",
            "<p><span>A</span></p><hr><p><span>B</span></p>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{source:?}");
    }
}

#[test]
fn wikidot_nested_span_edge_spaces_keep_outer_span_whole() {
    for (source, expected) in [
        (
            "[[span class=\"set category\"]][[span class=\"name\"]] category [[/span]][[span class=\"value\"]] _default [[/span]][[/span]]",
            concat!(
                "<p>",
                "<span class=\"set category\">",
                "<span class=\"name\">category</span>",
                " ",
                "<span class=\"value\">_default</span>",
                "</span>",
                "</p>",
            ),
        ),
        (
            "Record:[[span class=\"set category\"]][[span class=\"name\"]] category [[/span]][[span class=\"value\"]] _default [[/span]][[/span]]",
            concat!(
                "<p>",
                "Record: ",
                "<span class=\"set category\">",
                "<span class=\"name\">category</span>",
                " ",
                "<span class=\"value\">_default</span>",
                "</span>",
                "</p>",
            ),
        ),
        (
            "Record:[[span class=\"set comments\"]][[span class=\"name\"]] comments [[/span]][[span class=\"value\"]] 0 [[/span]][[/span]]",
            concat!(
                "<p>",
                "Record: ",
                "<span class=\"set comments\">",
                "<span class=\"name\">comments</span>",
                " ",
                "<span class=\"value\">0</span>",
                "</span>",
                "</p>",
            ),
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{source:?}");
    }
}

#[test]
fn wikidot_nested_span_and_size_edge_spaces_hoist_like_live() {
    for (source, expected) in [
        (
            "[[size 150%]]裏海[[span class=\"rt\"]]うらうみ [[/span]][[/size]]志緒",
            "<p><span style=\"font-size:150%;\">裏海<span class=\"rt\">うらうみ</span></span> 志緒</p>",
        ),
        (
            "[[size 150%]][[size 80%]] B[[/size]][[/size]]C",
            "<p><span style=\"font-size:150%;\"><span style=\"font-size:80%;\">B</span></span>C</p>",
        ),
        (
            "[[span class=\"ruby\"]][[size 80%]] B[[/size]][[/span]]C",
            "<p><span class=\"ruby\"><span style=\"font-size:80%;\">B</span></span>C</p>",
        ),
        (
            "X[[span class=\"ruby\"]][[span class=\"rt\"]] B[[/span]][[/span]]C",
            "<p>X <span class=\"ruby\"><span class=\"rt\">B</span></span>C</p>",
        ),
        (
            "X[[span class=\"ruby\"]][[size 80%]] B[[/size]][[/span]]C",
            "<p>X <span class=\"ruby\"><span style=\"font-size:80%;\">B</span></span>C</p>",
        ),
        (
            "X[[size 150%]][[size 80%]] B[[/size]][[/size]]C",
            "<p>X <span style=\"font-size:150%;\"><span style=\"font-size:80%;\">B</span></span>C</p>",
        ),
        (
            "**foo [[span class=\"rt\"]]bar [[/span]]**baz",
            "<p><strong>foo <span class=\"rt\">bar</span></strong> baz</p>",
        ),
        (
            "**foo [[size 80%]]bar [[/size]]**baz",
            "<p><strong>foo <span style=\"font-size:80%;\">bar</span></strong> baz</p>",
        ),
        (
            "##red|foo [[span class=\"rt\"]]bar [[/span]]##baz",
            "<p><span style=\"color: red\">foo <span class=\"rt\">bar</span></span> baz</p>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{source:?}");
    }
    let size_fn = render_wikidot(
        "[[size 150%]]裏海[[span class=\"rt\"]]うらうみ [[/span]][[/size]][[footnote]]note[[/footnote]]",
    );
    assert!(
        size_fn.starts_with(
            "<p><span style=\"font-size:150%;\">裏海<span class=\"rt\">うらうみ</span></span> <sup class=\"footnoteref\">"
        ),
        "{size_fn}"
    );
    let bold_fn = render_wikidot(
        "**foo [[span class=\"rt\"]]bar [[/span]]**[[footnote]]note[[/footnote]]",
    );
    assert!(
        bold_fn.starts_with(
            "<p><strong>foo <span class=\"rt\">bar</span></strong> <sup class=\"footnoteref\">"
        ),
        "{bold_fn}"
    );
}

#[test]
fn repeated_separator_scope_restarts_stay_bounded() {
    let unit = "[[size 120%]]A\n====\nB[[/size]]\n";
    let source = unit.repeat(1_024);
    ftml::reset_work();
    let html = render_wikidot(&source);
    assert_eq!(html.matches("content-separator").count(), 1_024, "{html}");
    assert_eq!(html.matches("font-size:120%").count(), 2_048, "{html}");
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
}

#[test]
fn legacy_parse_reports_malformed_list_cell_without_panicking() {
    let source = "[[size 170%]]heading[[/size]]\n* [[/cell]]\n";
    let tokens = ftml::tokenize(source);
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let (tree, errors) = ftml::parse(&tokens, &page_info, &settings).into();

    assert!(!tree.elements.is_empty());
    assert!(!errors.is_empty());
    assert!(
        format!("{errors:#?}").contains("NoRulesMatch"),
        "{errors:#?}",
    );
}

#[test]
fn wikidot_emptied_div_keeps_single_preceding_newline_and_companions_vanish() {
    assert_eq!(
        render_wikidot(
            "[[div]]\nnewlines\n[[/div]]\n\n[[div]][[/div]]\n\n[[div]]\n[[/div]]\n\n[[div]]\napple\nbanana\n[[/div]]"
        ),
        "<div><p>newlines</p></div>\n[[div]][[/div]]\n<div><p>apple<br />\nbanana</p></div>"
    );
    assert_eq!(render_wikidot(": \n[[div]]\n[[/div]]"), "");
    assert_eq!(
        render_wikidot("[[div]]\n[[span]]\n= [[/span]]\n[[/div]]"),
        "<div><p style=\"text-align: center;\"></p></div>"
    );
}

#[test]
fn wikidot_empty_construct_retention_shapes() {
    let cases = [
        ("1_raw", "@@@@", ""),
        ("2_space_backslash", " \\", "<br />\n"),
        ("3_empty_span", "[[span class=\"foo\"]][[/span]]", ""),
        ("4_space_comment", " [!-- --]", ""),
        ("5_quote_commas", "> ,,,,", ""),
        ("6_list_empty_interp", "* {{ }}", "<ul>\n<li></li>\n</ul>"),
        ("7_quote_empty_list", "> * ", "<blockquote></blockquote>"),
        ("quote_raw", "> @@@@", ""),
        ("quote_commas_then_text", "> ,,,,\n\nafter", "<p>after</p>"),
        (
            "quote_commas_then_unquoted_comment",
            "> ,,,,\n\n[!-- --]",
            "",
        ),
        (
            "quote_empty_list_then_text",
            "> * \n\nafter",
            "<blockquote></blockquote><p>after</p>",
        ),
        ("bare_comment", "[!-- --]", ""),
        ("bare_list_marker", "* ", ""),
        ("bare_backslash", "\\", ""),
    ];
    let mut diffs = Vec::new();
    for (name, input, expected) in cases {
        let actual = render_wikidot(input);
        if actual != expected {
            diffs.push(format!(
                "{name} ({input:?}): actual={actual:?} expected={expected:?}"
            ));
        }
    }
    assert!(diffs.is_empty(), "mismatches:\n{}", diffs.join("\n"));
}

#[test]
fn list_item_blank_line_markers_are_stripped_from_returned_tree() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[span]][[ul]][[li]]a\n\nb[[/li]][[/ul]]c[[/span]]";
    let tokenization = ftml::tokenize(source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    let json = serde_json::to_string(&tree).expect("tree should serialize");
    assert!(!json.contains("data-ftml-list-item-blank-line"), "{json}",);
}

#[test]
fn wikidot_trailing_space_before_pruned_ws_span_preserved_in_inline_wrapper() {
    assert_eq!(
        render_wikidot("**a [[span]] [[/span]]**"),
        "<p><strong>a </strong></p>"
    );
    assert_eq!(
        render_wikidot("**a [[span class=\"x\"]] [[/span]]**"),
        "<p><strong>a </strong></p>"
    );
    assert_eq!(render_wikidot("**[[span]] [[/span]]**"), "");
    assert_eq!(render_wikidot("a **[[span]] [[/span]]** b"), "<p>a b</p>");
    assert_eq!(
        render_wikidot("**[[span]] [[/span]] a**"),
        "<p><strong>a</strong></p>"
    );

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("**a [[span]] [[/span]]**");
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    let json = serde_json::to_string(&tree).expect("tree should serialize");
    assert!(
        !json.contains("data-ftml-preserve-trailing-space"),
        "{json}",
    );
}

#[test]
fn wikidot_anchor_trailing_space_hoists_past_enclosing_inline_delimiters() {
    assert_eq!(
        render_wikidot("**[[a]]x [[/a]]**b"),
        "<p><strong><a href=\"\">x</a></strong> b</p>"
    );
    assert_eq!(
        render_wikidot("//[[a]]x [[/a]]//b"),
        "<p><em><a href=\"\">x</a></em> b</p>"
    );
    assert_eq!(
        render_wikidot("**[[a href=\"http://example.com\"]]x [[/a]]**b"),
        "<p><strong><a href=\"http://example.com\">x</a></strong> b</p>"
    );
    assert_eq!(
        render_wikidot(
            "__[[a]]x [[/a]]__b --[[a]]x [[/a]]--b ^^[[a]]x [[/a]]^^b ,,[[a]]x [[/a]],,b"
        ),
        "<p><span style=\"text-decoration: underline;\"><a href=\"\">x</a></span> b <span style=\"text-decoration: line-through;\"><a href=\"\">x</a></span> b <sup><a href=\"\">x</a></sup> b <sub><a href=\"\">x</a></sub> b</p>"
    );
    assert_eq!(
        render_wikidot("**[[a]]x [[/a]]**, //[[a]]x [[/a]]//."),
        "<p><strong><a href=\"\">x</a></strong> , <em><a href=\"\">x</a></em> .</p>"
    );
    assert_eq!(
        render_wikidot("a{{[[a]]x [[/a]]}}b"),
        "<p>a<tt><a href=\"\">x</a></tt> b</p>"
    );
    assert_eq!(
        render_wikidot("a##red|[[a]]x [[/a]]##b"),
        "<p>a<span style=\"color: red\"><a href=\"\">x</a></span> b</p>"
    );
    assert_eq!(
        render_wikidot("**[[a]]x [[/a]]**"),
        "<p><strong><a href=\"\">x</a></strong></p>"
    );
}

#[test]
fn wikidot_scored_span_after_horizontal_rule_stays_unwrapped() {
    use ftml::render::{Render, html::HtmlRender};

    assert_eq!(
        render_wikidot("----\n\n[[span_]]before-ul[[/span]]\n\n* item"),
        "<hr><span>before-ul</span>* item"
    );
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut witness = "[[span_]]before-h[[/span]]\n\n+ Heading\n\n[[span_]]before-hr[[/span]]\n\n----\n\n[[span_]]before-ul[[/span]]\n\n* item\n\n[[span_]]before-tbl[[/span]]\n\n|| a || b ||".to_owned();
    ftml::preprocess_for_layout(&mut witness, settings.layout);
    let tokenization = ftml::tokenize(&witness);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        "<span>before-h</span><h1 id=\"toc0\"><span>Heading</span></h1><span>before-hr</span><hr><span>before-ul</span>* item<span>before-tbl</span>|| a || b ||"
    );
    assert_eq!(
        render_wikidot("[[span_]]before-hr[[/span]]\n\n----\n\npara"),
        "<span>before-hr</span><hr><p>para</p>"
    );
    assert_eq!(
        render_wikidot("[[span_]]foo[[/span]] \n\n+ Heading"),
        "<p><span>foo</span></p><h1 id=\"toc0\"><span>Heading</span></h1>"
    );
}

#[test]
fn wikidot_scored_anchor_whitespace_only_body_after_break_stays_unspaced() {
    assert_eq!(
        render_wikidot("foo\n\n[[a_ href=\"#x\"]] [[/a]]"),
        "foo<a href=\"#x\"></a>"
    );
    assert_eq!(
        render_wikidot("foo\n\n[[a_ href=\"#x\"]] \t [[/a]]"),
        "foo<a href=\"#x\"></a>"
    );
    assert_eq!(
        render_wikidot("foo\n[[a_ href=\"#x\"]] [[/a]]"),
        "foo<a href=\"#x\"></a>"
    );
    assert_eq!(
        render_wikidot("foo\n\n[[a_ href=\"#x\"]] bar[[/a]]"),
        "foo<a href=\"#x\">bar</a>"
    );
}

#[test]
fn wikidot_scored_anchor_multipara_closing_segment_stays_bare() {
    assert_eq!(
        render_wikidot("[[a_ href=\"#top\"]]\na\n\nb\n[[/a]]"),
        "<p><a href=\"#top\">a</a></p><a href=\"#top\">b</a>"
    );
    assert_eq!(
        render_wikidot("[[a_ href=\"#top\"]]\na\n\nb\n\nc\n[[/a]]"),
        "<p><a href=\"#top\">a</a></p><p><a href=\"#top\">b</a></p><a href=\"#top\">c</a>"
    );
    assert_eq!(
        render_wikidot("[[a_ href=\"#top\"]] \na\n\nb\n[[/a]]"),
        "<p><a href=\"#top\">a</a></p><a href=\"#top\">b</a>"
    );
    assert_eq!(
        render_wikidot("[[a_ href=\"#sp\"]]trail-sp[[/a]] \n\nafter"),
        "<p><a href=\"#sp\">trail-sp</a></p><p>after</p>"
    );
    assert_eq!(
        render_wikidot(
            "[[collapsible show=\"s\" hide=\"h\"]]\n[[a_ href=\"#c\"]]\na\n\nb\n[[/a]]\n[[/collapsible]]"
        ),
        "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div><div class=\"collapsible-block-content\"><p><a href=\"#c\">a</a></p><p><a href=\"#c\">b</a></p></div></div></div>"
    );
}

#[test]
fn wikidot_nested_scored_anchor_around_table_keeps_trailing_text_bare() {
    assert_eq!(
        render_wikidot(
            "[[a_ href=\"/start\"]]\n[[a_ href=\"/start\"]][[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]\n[[/a]] y[[/a]]"
        ),
        "<p><a href=\"/start\"></a><a href=\"/start\"></a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\ny"
    );
    assert_eq!(
        render_wikidot(
            "[[a_ href=\"/start\"]]  \n[[a_ href=\"/start\"]][[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]\n[[/a]] z[[/a]]"
        ),
        "<p><a href=\"/start\"></a><a href=\"/start\"></a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\nz"
    );
    assert_eq!(
        render_wikidot(
            "[[a href=\"/start\"]]\n[[a href=\"/start\"]][[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]\n[[/a]] y[[/a]]"
        ),
        "<p><a href=\"/start\"><br /></a> <a href=\"/start\"></a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table><p><a href=\"/start\"></a> y</p>"
    );
    assert_eq!(
        render_wikidot("[[a_ href=\"/1\"]]a [[a href=\"/2\"]]b[[/a]] c[[/a]]"),
        "<p><a href=\"/1\">a</a> <a href=\"/2\">b</a> c</p>"
    );
}

#[test]
fn wikidot_scored_anchor_after_explicit_list_blank_line_and_nested_anchor() {
    assert_eq!(
        render_wikidot(
            "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#k\"]]\n\ngamma\n\n[[a href=\"#y\"]]eta[[/a]]  \n\n[[/a]]"
        ),
        "<ol>\n<li>a</li>\n</ol><a href=\"#k\">gamma<br />\n<br /></a><p><a href=\"#y\">eta</a></p>"
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[a_ href=\"#k\"]]\n\ngamma\n\n[[a href=\"#y\"]]eta[[/a]]  \n\n[[/a]]"
        ),
        "<ul>\n<li>a</li>\n</ul><a href=\"#k\">gamma<br />\n<br /></a><p><a href=\"#y\">eta</a></p>"
    );
    assert_eq!(
        render_wikidot(
            "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#k\"]]\ngamma\n[[a href=\"#y\"]]eta[[/a]]\n[[/a]]"
        ),
        "<ol>\n<li>a</li>\n</ol><a href=\"#k\">gamma<br /></a> <a href=\"#y\">eta</a>"
    );
    assert_eq!(
        render_wikidot(
            "[[a_ href=\"/start\"]]\n[[a_ href=\"/start\"]][[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]\n[[/a]] y[[/a]]"
        ),
        "<p><a href=\"/start\"></a><a href=\"/start\"></a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\ny"
    );
}

#[test]
fn wikidot_refcorr41_heading_anchor_cross_lines_and_list_close() {
    assert_eq!(
        render_wikidot(
            "+ [[a href=\"/target\" style=\"display: contents\"]]one\n+ two[[/a]]"
        ),
        "<h1 id=\"toc0\"><span><a style=\"display: contents\" href=\"/target\">one</a></span></h1><h1 id=\"toc1\"><span><span>two</span></span></h1>"
    );
    assert_eq!(
        render_wikidot("+ [[a href=\"/target\"]]one\n+ two\n+ three[[/a]]"),
        "<h1 id=\"toc0\"><span><a href=\"/target\">one</a></span></h1><h1 id=\"toc1\"><span><span>two</span></span></h1><h1 id=\"toc2\"><span>three</span></h1>"
    );
    assert_eq!(
        render_wikidot("* [[a href=\"/target\" style=\"display: contents\"]]\n+ [[/a]]"),
        "<ul>\n<li><a style=\"display: contents\" href=\"/target\"></a></li>\n</ul><h1 id=\"toc0\"><a style=\"display: contents\" href=\"/target\"></a></h1>"
    );
    assert_eq!(
        render_wikidot(
            "[[a href=\"/target\" style=\"display: contents\"]]\n+ heading\n[[/a]]"
        ),
        "<p><a style=\"display: contents\" href=\"/target\"></a></p><h1 id=\"toc0\"><a style=\"display: contents\" href=\"/target\"><span>heading</span></a></h1><p><a style=\"display: contents\" href=\"/target\"></a></p>"
    );
}

#[test]
fn wikidot_refcorr54_unscored_anchor_with_scored_span_starts_new_paragraph() {
    assert_eq!(
        render_wikidot(
            "shape A2-anchor-at-root\n\n[[a href=\"https://example.com/x\" style=\"color: white;\"]]\n[[span_ style=\"display: inline-block; width: 100%;\"]]\nanchor body\n[[/span]]\n[[/a]]"
        ),
        "<p>shape A2-anchor-at-root</p><p><a style=\"color: white;\" href=\"https://example.com/x\"><span style=\"display: inline-block; width: 100%;\">anchor body</span></a></p>"
    );
    assert_eq!(
        render_wikidot(
            "shape A4-anchor-after-paragraph\n\nplain paragraph\n\n[[a href=\"https://example.com/x\" style=\"color: white;\"]]\n[[span_ style=\"display: inline-block; width: 100%;\"]]\nanchor body\n[[/span]]\n[[/a]]"
        ),
        "<p>shape A4-anchor-after-paragraph</p><p>plain paragraph</p><p><a style=\"color: white;\" href=\"https://example.com/x\"><span style=\"display: inline-block; width: 100%;\">anchor body</span></a></p>"
    );
    assert_eq!(
        render_wikidot("[[a href=\"x\"]]p1\n\n[[span_]]body[[/span]][[/a]]"),
        "<p><a href=\"x\">p1<span>body</span></a></p>"
    );
}

#[test]
fn wikidot_refcorr61_and_64_anchor_crossing_opaque_embed_and_modules() {
    assert_eq!(
        render_wikidot(
            "[[a href=\"/target\" style=\"display: contents\"]]\n[[embed]]body[[/embed]]\n[[/a]]"
        ),
        "<p><a style=\"display: contents\" href=\"/target\"><br /></a></p>\n<div class=\"error-block\">Sorry, no match for the embedded content.</div><br />\n"
    );
    assert_eq!(
        render_wikidot(
            "[[a href=\"/target\"]]A6-before\n[[embed]]body[[/embed]]\nA6-after[[/a]]"
        ),
        "<p><a href=\"/target\">A6-before<br /></a></p>\n<div class=\"error-block\">Sorry, no match for the embedded content.</div><br />\nA6-after"
    );
    assert_eq!(
        render_wikidot(
            "[[a href=\"/target\"]]M3-before\n[[module NoSuchModule]]\nM3-after[[/a]]"
        ),
        "<p><a href=\"/target\">M3-before</a></p>\n<div class=\"error-block\"><a href=\"/target\">[[module <em>NoSuchModule</em>]] No such module, please</a><a href=\"/target\"></a> <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div><p>M3-after</p>"
    );
    assert_eq!(
        render_wikidot(
            "[[a href=\"/target\"]]\n[[module NoSuchModule]]\n[[module NoSuchModule]]\n[[/a]]"
        ),
        "<p><a href=\"/target\"></a></p>\n<div class=\"error-block\"><a href=\"/target\">[[module <em>NoSuchModule</em>]] No such module, please</a><a href=\"/target\"></a> <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div><div class=\"error-block\">[[module <em>NoSuchModule</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div>"
    );
    assert_eq!(
        render_wikidot(
            "[[a href=\"/target\"]]before\n[[module css]]\n.probe { color: red; }\n[[/module]]\nafter[[/a]]"
        ),
        "<p><a href=\"/target\">before</a></p><p>after</p>"
    );
}

#[test]
fn wikidot_refcorr74_empty_anchor_multiplicity_and_bold_anchor_open() {
    assert_eq!(
        render_wikidot("[[a]]\n[[a]]\n[[/a]]\n[[/a]]"),
        "<p><a href=\"\"></a><a href=\"\"></a></p>"
    );
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let page_info = dummy_page_info();
    let mut source = "[[a]]\n[[a]]\n[[/a]]\n[[/a]]\n[[/a]]".to_owned();
    ftml::preprocess(&mut source);
    let tokens = ftml::tokenize(&source);
    let parsed = ftml::parse(&tokens, &page_info, &settings);
    let surplus_html = ftml::render::Render::render(
        &ftml::render::html::HtmlRender,
        parsed.value(),
        &page_info,
        &settings,
    )
    .body;
    assert_eq!(surplus_html, "<p><a href=\"\"></a><a href=\"\"></a></p>");
    assert_eq!(
        render_wikidot("[[a href=\"/1\"]]\n[[a href=\"/2\"]]\n[[/a]]\n[[/a]]"),
        "<p><a href=\"/1\"><br /></a> <a href=\"/2\"><br /></a><br /></p>"
    );
    assert_eq!(
        render_wikidot("**[[a]]**z[[/a]]"),
        "<p><a href=\"\">z</a></p>"
    );
    assert_eq!(
        render_wikidot("**[[a href=\"/x\"]]**z[[/a]]"),
        "<p><strong><a href=\"/x\">z</a></strong></p>"
    );
    assert_eq!(
        render_wikidot("//[[a]]//z[[/a]]"),
        "<p><em><a href=\"\">z</a></em></p>"
    );
}

#[test]
fn wikidot_refcorr43_to_55_loose_scope_framing() {
    const R: &str = "<div style=\"text-align: right;\">";
    const C: &str = "<div style=\"text-align: center;\">";
    const PC: &str = "<p style=\"text-align: center;\">";
    const S85: &str = "<span style=\"font-size:85%;\">";
    const S110: &str = "<span style=\"font-size:110%;\">";
    const S150: &str = "<span style=\"font-size:150%;\">";
    const F: &str = "<span class=\"frag\">";
    const N: &str = "<span class=\"noto\">";
    const P: &str = "<span class=\"probe\">";
    const RED: &str = "<span style=\"color:red\">";
    const COLL: &str = "<div class=\"collapsible-block\">";
    const CO: &str = "[[collapsible show=\"+open\" hide=\"close\"]]";
    const DIVX: &str = "[[div]]\nx\n[[/div]]";
    const BR2: &str = "<br />\n<br />";
    let sp = |a: &str| format!("[[span {a}]]");
    let (sf, sn, spr) = (
        sp("class=\"frag\""),
        sp("class=\"noto\""),
        sp("class=\"probe\""),
    );
    let pre = |src: String, want: &str| {
        let out = render_wikidot(&src);
        assert!(out.starts_with(want), "unexpected: {out}");
    };
    let eq =
        |src: &str, want: &str| assert_eq!(render_wikidot(src), want, "input: {src:?}");

    pre(
        format!(
            "[[>]]\n[[/>]]\n[[size 85%]]\n{CO}\n\n> quote one\n> quote two\n[[/collapsible]]\n[[/size]]"
        ),
        &format!("{R}</div><br />\n{S85}{BR2}</span>{COLL}"),
    );
    pre(
        format!(
            "[[>]]\n[[/>]]\nplain closed\n[[size 85%]]\n{CO}\n\n> quote one\n[[/collapsible]]\n[[/size]]"
        ),
        &format!("{R}</div><br />\nplain closed<br />\n{S85}{BR2}</span>{COLL}"),
    );
    pre(
        format!("[[>]]\n[[/>]]\n[[size 85%]]{CO}\n> q\n[[/collapsible]]\n[[/size]]"),
        &format!("{R}</div><br />\n{COLL}"),
    );
    pre(
        format!("[[>]]\n[[/>]]\n\n[[size 85%]]\n{CO}\n> q\n[[/collapsible]]\n[[/size]]"),
        &format!("{R}</div>{COLL}"),
    );
    let w1c = render_wikidot(&format!(
        "[[=]]\n[[/=]]\n[[span style=\"padding: 10%;\"]]\n[[size 85%]]closed[[/size]]\n[[/span]]\n[[size 85%]]\n{CO}\n> quote one\n[[/collapsible]]\n[[/size]]"
    ));
    assert!(
        w1c.contains(&format!("</span><br />\n{S85}{BR2}</span>{COLL}")),
        "unexpected w1c: {w1c}"
    );

    eq(
        &format!("[[=]]\nx\n[[/=]]\n{sf}\n\nTEXT\nMORE[[/span]]"),
        &format!(
            "{C}<p>x</p></div><br />\n{F}{BR2}</span><p>{F}TEXT<br />\nMORE</span></p>"
        ),
    );
    eq(
        &format!("[[=]]\nx\n[[/=]]\n{sf}\n\n**TEXT**\n\nMORE[[/span]]"),
        &format!(
            "{C}<p>x</p></div><br />\n{F}{BR2}</span><p>{F}<strong>TEXT</strong></span></p><p>{F}MORE</span></p>"
        ),
    );
    eq(
        &format!("[[=]]\nx\n[[/=]]\n{sf}\n\n= TEXT\n\n= MORE[[/span]]"),
        &format!(
            "{C}<p>x</p></div><br />\n{F}{BR2}</span>{PC}{F}TEXT</span></p>{PC}{F}MORE</span></p>"
        ),
    );
    eq(
        "[[=]]\n.\n[[/=]]\n[[size 140%]]\n= //ring//\n[[/size]]",
        &format!(
            "{C}<p>.</p></div><br />\n<span style=\"font-size:140%;\">{BR2}</span>{PC}<span style=\"font-size:140%;\"><em>ring</em></span></p>"
        ),
    );
    eq(
        "[[div class=\"box\"]]\n[[=]]\n[[span class=\"title\"]]\nHEAD\n[[/span]]\n[[/=]]\n[[span class=\"body\"]]\n\nfirst\n\nsecond\n[[/span]]\n[[/div]]",
        &format!(
            "<div class=\"box\">{C}<p><span class=\"title\"><br />\nHEAD<br /></span></p></div><br />\n<span class=\"body\">{BR2}</span><p><span class=\"body\">first</span></p><p><span class=\"body\">second<br /></span></p></div>"
        ),
    );
    eq(
        &format!("[[>]]\nx\n[[/>]]\n{sn}\nline1\n----\nline2\n----\nline3\n[[/span]]"),
        &format!(
            "{R}<p>x</p></div><br />\n{N}<br />\nline1{BR2}</span><hr><p>{N}line2</span></p><hr><p>{N}line3<br /></span></p>"
        ),
    );
    eq(
        &format!("{DIVX}\n{sn}\nline1\n----\nline2\n[[/span]]"),
        &format!(
            "<div><p>x</p></div><br />\n{N}<br />\nline1</span><hr><p>{N}line2<br /></span></p>"
        ),
    );
    eq(
        "[[>]]\nX\n[[/>]]\n[[size 110%]]one\n\ntwo\n\nthree[[/size]]",
        &format!(
            "{R}<p>X</p></div><br />\n{S110}one{BR2}</span><p>{S110}two</span></p><p>{S110}three</span></p>"
        ),
    );
    eq(
        &format!("[[>]]\nX\n[[/>]]\n{sf}one\n\ntwo\n\nthree[[/span]]"),
        &format!(
            "{R}<p>X</p></div><br />\n{F}one{BR2}</span><p>{F}two</span></p><p>{F}three</span></p>"
        ),
    );
    eq(
        "[[>]]\nX\n[[/>]]\n[[a name=\"frag\"]]one\n\ntwo\n\nthree[[/a]]",
        &format!(
            "{R}<p>X</p></div><br />\n<a href=\"\">one{BR2}</a><p>two</p><p>three</p>"
        ),
    );
    eq(
        "[[>]]\nX\n[[/>]]\n[[size 110%]]\none\n\ntwo[[/size]]",
        &format!(
            "{R}<p>X</p></div><br />\n{S110}<br />\none{BR2}</span><p>{S110}two</span></p>"
        ),
    );
    eq(
        "[[size 110%]]one\n\ntwo\n\nthree[[/size]]",
        &format!(
            "<p>{S110}one</span></p><p>{S110}two</span></p><p>{S110}three</span></p>"
        ),
    );
    eq(
        "[[>]]\nX\n[[/>]]\n[[size 110%]]b-one\n\nb-two\n[[=]]\nb-center\n[[/=]]\nb-three\n\nb-four[[/size]]",
        &format!(
            "{R}<p>X</p></div><br />\n{S110}b-one{BR2}</span><p>{S110}b-two<br /></span></p>{C}{S110}{BR2}</span><p>{S110}b-center</span></p></div>{S110}<br />\nb-three{BR2}</span><p>{S110}b-four</span></p>"
        ),
    );
    eq(
        &format!("{spr}\n[[=]]\nf-center\n[[/=]]\n\nf-after\n\nf-next[[/span]]"),
        &format!(
            "<p>{P}<br /></span></p>{C}{P}{BR2}</span><p>{P}f-center</span></p></div><p>{P}f-after</span></p><p>{P}f-next</span></p>"
        ),
    );
    eq(
        &format!("{DIVX}\n{spr}j-one\n\nj-two[[/span]]"),
        &format!("<div><p>x</p></div><br />\n{P}j-one</span><p>{P}j-two</span></p>"),
    );
    eq(
        "[[span style=\"color:red\"]]\n[[<]]\nleft\n[[/<]]\nafter\n\nnext[[/span]]",
        &format!(
            "<p>{RED}<br /></span></p><div style=\"text-align: left;\">{RED}{BR2}</span><p>{RED}left</span></p></div>{RED}<br />\nafter</span><p>{RED}next</span></p>"
        ),
    );
    eq(
        "[[>]]\npub\n[[/>]]\n[[size 200%]]head[[/size]]\n[[size 150%]]first\n\nsecond\n[[/size]]",
        &format!(
            "{R}<p>pub</p></div><br />\n<span style=\"font-size:200%;\">head</span><br />\n{S150}first{BR2}</span><p>{S150}second<br /></span></p>"
        ),
    );
    eq(
        "[[>]]\npub\n[[/>]]\n@@@@\n[[size 150%]]first\n\nsecond\n[[/size]]",
        &format!(
            "{R}<p>pub</p></div><br />\n<br />\n{S150}first{BR2}</span><p>{S150}second<br /></span></p>"
        ),
    );
    eq(
        "[[>]]\npub\n[[/>]]\n[[size 150%]]before\n[[=]]\nfirst\n[[/=]]\nmiddle\n\n[[=]]\nsecond\n[[/=]]\n[[/size]]",
        &format!(
            "{R}<p>pub</p></div><br />\n{S150}before<br /></span>{C}{S150}{BR2}</span><p>{S150}first</span></p></div>{S150}<br />\nmiddle{BR2}</span>{C}{S150}{BR2}</span><p>{S150}second</span></p></div>{S150}<br /></span>"
        ),
    );
}

#[test]
fn wikidot_refcorr181_scored_anchor_blockquote_and_plain_span_before_scored_span() {
    const A: &str = "<a href=\"https://example.com/scored\">";
    const SA: &str = "[[a_ href=\"https://example.com/scored\"]]";
    for (src, want) in [
        (
            format!("{SA}\n> quote line 1\n[[/a]]"),
            format!("{A}</a><blockquote><p>quote line 1</p></blockquote>"),
        ),
        (
            format!("{SA}\n> quote line 1\n> quote line 2\n[[/a]]"),
            format!("{A}</a><blockquote><p>quote line 1<br />\nquote line 2</p></blockquote>"),
        ),
        (
            format!("{SA}\n> outer\n>> inner\n[[/a]]"),
            format!("{A}</a><blockquote><p>outer</p><blockquote><p>inner</p></blockquote></blockquote>"),
        ),
        (
            format!("{SA}\nlead\n> quote line 1\n[[/a]]"),
            format!("<p>{A}lead</a></p><blockquote>{A}</a><p>quote line 1</p></blockquote>"),
        ),
        (
            format!("{SA}\n> quote line 1\ntail\n[[/a]]"),
            format!("{A}</a><blockquote><p>quote line 1</p></blockquote>\ntail"),
        ),
        (
            format!("{SA}\n> quote line 1\n[[/a]]\n\nafter"),
            format!("{A}</a><blockquote><p>quote line 1</p></blockquote>\nafter"),
        ),
        (
            format!("{SA}\nplain line 1\n[[/a]]"),
            format!("{A}plain line 1</a>"),
        ),
        (
            "[[span class=\"a\"]]p1[[/span]]\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
            "<p><span class=\"a\">p1</span></p><span class=\"b\">p2</span>".into(),
        ),
        (
            "[[span class=\"a\"]]p1\n\np2[[/span]]\n\n[[span_ class=\"b\"]]p3[[/span]]".into(),
            "<p><span class=\"a\">p1</span></p><p><span class=\"a\">p2</span></p><span class=\"b\">p3</span>".into(),
        ),
        (
            "[[span class=\"a\"]]p1[[/span]]\n[[span_ class=\"b\"]]p2[[/span]]".into(),
            "<span class=\"a\">p1</span><br />\n<span class=\"b\">p2</span>".into(),
        ),
        (
            "lead [[span class=\"a\"]]p1[[/span]]\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
            "<p>lead <span class=\"a\">p1</span></p><span class=\"b\">p2</span>".into(),
        ),
        (
            "first\n\n[[span_ class=\"s\"]]second[[/span]]".into(),
            "first<span class=\"s\">second</span>".into(),
        ),
        (
            "[[span class=\"a\"]]p1[[/span]] tail\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
            "<span class=\"a\">p1</span> tail<span class=\"b\">p2</span>".into(),
        ),
        (
            "[[span_ class=\"a\"]]p1[[/span]]\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
            "<span class=\"a\">p1</span><span class=\"b\">p2</span>".into(),
        ),
        (
            "[[a href=\"https://example.com\"]]p1[[/a]]\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
            "<a href=\"https://example.com\">p1</a><span class=\"b\">p2</span>".into(),
        ),
    ] {
        assert_eq!(render_wikidot(&src), want, "input: {src:?}");
    }
}

#[test]
fn wikidot_refcorr102_divalign_math_and_refcorr47_heading_span_parity() {
    const C: &str = "<div style=\"text-align: center;\">";
    for (src, want) in [
        (
            "[[=]]\n[[size 85%]]\nlead\n[[/=]]\n* item\n[[=]]\nmid\n[[/=]]\n[[/size]]",
            format!(
                "{C}<p><span style=\"font-size:85%;\"><br />\nlead</span></p></div><ul>\n<li><span style=\"font-size:85%;\">item</span></li>\n</ul>{C}<span style=\"font-size:85%;\"><br />\n<br /></span><p><span style=\"font-size:85%;\">mid</span></p></div><span style=\"font-size:85%;\"><br /></span>"
            ),
        ),
        (
            "**[[ul]]\n[[li]]\na\n\n[[math]]\nm\n[[/math]]\n[[/li]]\n[[/ul]]**",
            "<p>**</p><ul>\n<li>a<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} m \\end{equation}</div></li>\n</ul>\n**".into(),
        ),
    ] {
        assert_eq!(render_wikidot(src), want, "input: {src:?}");
    }

    let heading_chain = render_wikidot(
        "P1\n\n+ [[collapsible]][[/collapsible]]\n\nP2\n\n+ [[collapsible]]x[[/collapsible]]\n\nP3",
    );
    assert!(
        heading_chain.contains("<p><span>P2</span></p>"),
        "{heading_chain}"
    );
    assert!(heading_chain.ends_with("<p>P3</p>"), "{heading_chain}");

    let centered_under_span = render_wikidot(
        "+ [[collapsible]][[/collapsible]]\n\n= [[collapsible]]\nline1\n[[/collapsible]]",
    );
    assert!(
        centered_under_span.contains(
            "<div class=\"collapsible-block-content\"><span><br />\n<br /></span><p><span>line1</span></p></div>"
        ),
        "{centered_under_span}",
    );

    let bottom_hide = render_wikidot(
        "+ [[collapsible hideLocation=\"bottom\"]]x[[/collapsible]]\n\nP10\n\n= [[collapsible hideLocation=\"both\"]]x[[/collapsible]]",
    );
    assert!(
        bottom_hide.contains(
            "<p>P10</p><p style=\"text-align: center;\"></p><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">"
        ),
        "{bottom_hide}",
    );
}

#[test]
fn wikidot_refcorr191_scored_anchor_before_code() {
    const A: &str = "<a href=\"http://example.com\"></a>";
    const ADC: &str = "<a style=\"display: contents\" href=\"http://example.com\"></a>";
    const CODE: &str = "<div class=\"code\">\n<pre><code>x</code></pre></div>";
    const CODE_A: &str = "<div class=\"code\">\n<a href=\"http://example.com\"></a><pre><code>x</code></pre></div>";
    const COL_HEAD: &str = "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">W</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\">";
    const COL_TAIL: &str = "</div></div></div>";
    for (id, input, want) in [
        (
            "i426-min-06-root-scored-a-code",
            "[[a_ href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
            format!("{A}{CODE}"),
        ),
        (
            "i426-min-07-collapsible-scored-a-code",
            "[[collapsible show=\"W\" hide=\"H\"]]\n[[a_ href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]\n[[/collapsible]]",
            format!("{COL_HEAD}{A}{CODE}{COL_TAIL}"),
        ),
        (
            "i426-var-01-scored-a-display-contents-code",
            "[[a_ href=\"http://example.com\" style=\"display: contents\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
            format!("{ADC}{CODE}"),
        ),
        (
            "i426-var-02-scored-a-code-trailing-text",
            "[[a_ href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\nafter[[/a]]",
            format!("{A}{CODE}<br />\nafter"),
        ),
        (
            "i426-var-03-scored-a-blank-line-code",
            "[[a_ href=\"http://example.com\"]]\n\n[[code]]\nx\n[[/code]]\n[[/a]]",
            format!("{A}{CODE}"),
        ),
        (
            "i426-var-04-scored-a-after-different-link-para",
            "[[a href=\"http://other.com\"]]prev[[/a]]\n\n[[a_ href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
            format!("<p><a href=\"http://other.com\">prev</a></p>{A}{CODE}"),
        ),
        (
            "i426-ctrl-01-scored-a-before-and-after-text",
            "[[a_ href=\"http://example.com\"]]before\n[[code]]\nx\n[[/code]]\nafter[[/a]]",
            format!(
                "<p><a href=\"http://example.com\">before</a></p>{CODE_A}<br />\nafter"
            ),
        ),
        (
            "i426-ctrl-02-unscored-a-root-code",
            "[[a href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
            format!("<p>{A}</p>{CODE_A}<br />\n"),
        ),
        (
            "i426-ctrl-03-unscored-a-collapsible-code",
            "[[collapsible show=\"W\" hide=\"H\"]]\n[[a href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]\n[[/collapsible]]",
            format!("{COL_HEAD}<p>{A}</p>{CODE_A}<br />\n{COL_TAIL}"),
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr227_parity() {
    const S110: &str = "<span style=\"font-size:110%;\">";
    const S120: &str = "<span style=\"font-size:120%;\">";
    const S80: &str = "<span style=\"font-size:80%;\">";
    const BR2: &str = "<br />\n<br />";
    const COL_110: &str = "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:110%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:110%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">\u{2013}&nbsp;hide&nbsp;block</a></span></div><div class=\"collapsible-block-content\">";
    const COL_END: &str = "</div></div></div>";

    for (id, input, want) in [
        (
            "rc227_01_size_para_divalign",
            "[[size 120%]]\nPara\n\n[[=]]\nAligned\n[[/=]]\n[[/size]]",
            format!(
                "<p>{S120}<br />\nPara</span></p><div style=\"text-align: center;\">{S120}{BR2}</span><p>{S120}Aligned</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc227_02_size_bq_divalign",
            "[[size 120%]]\n> Q\n\n[[=]]\nAligned\n[[/=]]\n[[/size]]",
            format!(
                "<blockquote><p>{S120}Q</span></p></blockquote><div style=\"text-align: center;\">{S120}{BR2}</span><p>{S120}Aligned</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc227_03_size_deflist_divalign_right",
            "[[size 120%]]\n: T : D\n\n[[>]]\nRight\n[[/>]]\n[[/size]]",
            format!(
                "{S120}<br /></span><dl>\n<dt>{S120}T</span></dt>\n<dd>{S120}D</span></dd>\n</dl>\n<div style=\"text-align: right;\">{S120}{BR2}</span><p>{S120}Right</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc227_05_size_para_divalign_after",
            "[[size 120%]]\nBefore\n\n[[==]]\nJustified\n[[/==]]\n\nAfter\n[[/size]]",
            format!(
                "<p>{S120}<br />\nBefore</span></p><div style=\"text-align: justify;\">{S120}{BR2}</span><p>{S120}Justified</span></p></div><p>{S120}After<br /></span></p>"
            ),
        ),
        (
            "rc227_06_size_nested_divalign",
            "[[size 120%]][[size 80%]]\nPara\n\n[[<]]\nLeft\n[[/<]]\n[[/size]][[/size]]",
            format!(
                "<p>{S120}{S80}<br />\nPara</span></span></p><div style=\"text-align: left;\">{S120}{BR2}</span><p>{S120}Left</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc227_07_ctrl_size_first_divalign",
            "[[size 120%]]\n[[=]]\nFirstOnly\n[[/=]]\n[[/size]]",
            format!(
                "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}{BR2}</span><p>{S120}FirstOnly</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc227_08_size_col_deflist",
            "[[size 110%]][[collapsible]]\n: Term : Def\n[[/collapsible]][[/size]]",
            format!(
                "{COL_110}<dl>\n<dt>{S110}Term</span></dt>\n<dd>{S110}Def</span></dd>\n</dl>\n{COL_END}"
            ),
        ),
        (
            "rc227_09_size_col_ul",
            "[[size 110%]][[collapsible]]\n* bullet\n[[/collapsible]][[/size]]",
            format!("{COL_110}<ul>\n<li>{S110}bullet</span></li>\n</ul>{COL_END}"),
        ),
        (
            "rc227_10_size_col_ol",
            "[[size 110%]][[collapsible]]\n# numbered\n[[/collapsible]][[/size]]",
            format!("{COL_110}<ol>\n<li>{S110}numbered</span></li>\n</ol>{COL_END}"),
        ),
        (
            "rc227_11_size_col_table",
            "[[size 110%]][[collapsible]]\n|| a || b ||\n[[/collapsible]][[/size]]",
            format!(
                "{COL_110}<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>{COL_END}"
            ),
        ),
        (
            "rc227_12_size_col_center",
            "[[size 110%]][[collapsible]]\n= centered\n[[/collapsible]][[/size]]",
            format!(
                "{COL_110}<p style=\"text-align: center;\">{S110}centered</span></p>{COL_END}"
            ),
        ),
        (
            "rc227_13_size_col_deflist_bq",
            "> [[size 110%]][[collapsible show=\"+ S\" hide=\"- H\"]]\n> : Term : Val\n> [[/collapsible]][[/size]]",
            format!(
                "<blockquote><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\">{S110}<a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\">{S110}<a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;H</a></span></div><div class=\"collapsible-block-content\"><dl>\n<dt>{S110}Term</span></dt>\n<dd>{S110}Val</span></dd>\n</dl>\n{COL_END}</blockquote>"
            ),
        ),
        (
            "rc227_14_ctrl_size_col_plain",
            "[[size 110%]][[collapsible]]\nPlain single line\n[[/collapsible]][[/size]]",
            format!("{COL_110}<p>{S110}Plain single line</span></p>{COL_END}"),
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }

    let tabview = render_wikidot(
        "[[size 130%]]\n[[tabview]]\n[[tab A]]\n[[=]]\nInTab\n[[/=]]\n[[/tab]]\n[[/tabview]]\n[[/size]]",
    );
    assert!(
        tabview.contains(
            "<div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">InTab</span></p></div>"
        ),
        "case: rc227_04_size_tabview_divalign: {tabview}"
    );
}

#[test]
fn wikidot_refcorr230_parity() {
    const IMG_A: &str =
        "<img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\">";
    const IMG_B: &str =
        "<img src=\"https://example.com/b.png\" alt=\"b.png\" class=\"image\">";
    const S120: &str = "<span style=\"font-size:120%;\">";
    const SN: &str = "<span style=\"color:navy\">";
    const SB: &str = "<span class=\"box\">";
    const S1: &str = "<span id=\"u-s1\">";
    const ST: &str = "<span style=\"color:teal\">";

    for (id, input, want) in [
        (
            "rc230_01_deflist_fright_img_end",
            ": T : [[f>image https://example.com/a.png]] end",
            format!(
                "<dl>\n<dt>T</dt>\n<dd><div class=\"image-container floatright\">{IMG_A}</div>end</dd>\n</dl>\n"
            ),
        ),
        (
            "rc230_02_deflist_fleft_img_end",
            ": T : [[f<image https://example.com/a.png]] end",
            format!(
                "<dl>\n<dt>T</dt>\n<dd><div class=\"image-container floatleft\">{IMG_A}</div>end</dd>\n</dl>\n"
            ),
        ),
        (
            "rc230_03_deflist_center_img_end",
            ": T : [[=image https://example.com/a.png]] end",
            format!(
                "<dl>\n<dt>T</dt>\n<dd><div class=\"image-container aligncenter\">{IMG_A}</div>end</dd>\n</dl>\n"
            ),
        ),
        (
            "rc230_04_deflist_pre_and_post_img",
            ": T : pre [[f>image https://example.com/a.png]] post",
            format!(
                "<dl>\n<dt>T</dt>\n<dd>pre<div class=\"image-container floatright\">{IMG_A}</div>post</dd>\n</dl>\n"
            ),
        ),
        (
            "rc230_05_deflist_multi_items_img",
            ": T1 : [[f<image https://example.com/a.png]] mid\n: T2 : [[f>image https://example.com/b.png]] end",
            format!(
                "<dl>\n<dt>T1</dt>\n<dd><div class=\"image-container floatleft\">{IMG_A}</div>mid</dd>\n<dt>T2</dt>\n<dd><div class=\"image-container floatright\">{IMG_B}</div>end</dd>\n</dl>\n"
            ),
        ),
        (
            "rc230_06_span_para_divalign",
            "[[span style=\"color:navy\"]]\nLead\n\n[[=]]\nAligned\n[[/=]]\n[[/span]]",
            format!(
                "<p>{SN}<br />\nLead</span></p><div style=\"text-align: center;\">{SN}<br />\n<br /></span><p>{SN}Aligned</span></p></div>{SN}<br /></span>"
            ),
        ),
        (
            "rc230_07_span_bq_divalign_right",
            "[[span class=\"box\"]]\n> Q\n\n[[>]]\nRight\n[[/>]]\n[[/span]]",
            format!(
                "<blockquote><p>{SB}Q</span></p></blockquote><div style=\"text-align: right;\">{SB}<br />\n<br /></span><p>{SB}Right</span></p></div>{SB}<br /></span>"
            ),
        ),
        (
            "rc230_08_span_deflist_divalign_justify",
            "[[span id=\"s1\"]]\n: T : D\n\n[[==]]\nJustified\n[[/==]]\n[[/span]]",
            format!(
                "{S1}<br /></span><dl>\n<dt>{S1}T</span></dt>\n<dd>{S1}D</span></dd>\n</dl>\n<p>{S1}</span></p><div style=\"text-align: justify;\">{S1}<br />\n<br /></span><p>{S1}Justified</span></p><p>{S1}</span></p></div>{S1}<br /></span>"
            ),
        ),
        (
            "rc230_09_ctrl_span_first_divalign",
            "[[span style=\"color:navy\"]]\n[[=]]\nFirst\n[[/=]]\n[[/span]]",
            format!(
                "<p>{SN}<br /></span></p><div style=\"text-align: center;\">{SN}<br />\n<br /></span><p>{SN}First</span></p></div>{SN}<br /></span>"
            ),
        ),
        (
            "rc230_10_size_consec_center_right",
            "[[size 120%]]\n[[=]]\nC1\n[[/=]]\n[[>]]\nR1\n[[/>]]\n[[/size]]",
            format!(
                "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C1</span></p></div>{S120}<br /></span><div style=\"text-align: right;\">{S120}<br />\n<br /></span><p>{S120}R1</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc230_11_size_consec_three_aligns",
            "[[size 120%]]\n[[=]]\nC1\n[[/=]]\n[[==]]\nJ1\n[[/==]]\n[[<]]\nL1\n[[/<]]\n[[/size]]",
            format!(
                "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C1</span></p></div>{S120}<br /></span><div style=\"text-align: justify;\">{S120}<br />\n<br /></span><p>{S120}J1</span></p></div>{S120}<br /></span><div style=\"text-align: left;\">{S120}<br />\n<br /></span><p>{S120}L1</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc230_12_size_consec_right_center",
            "[[size 120%]]\n[[>]]\nR1\n[[/>]]\n[[=]]\nC1\n[[/=]]\n[[/size]]",
            format!(
                "<p>{S120}<br /></span></p><div style=\"text-align: right;\">{S120}<br />\n<br /></span><p>{S120}R1</span></p></div>{S120}<br /></span><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C1</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc230_13_size_consec_center_center",
            "[[size 120%]]\n[[=]]\nC1\n[[/=]]\n[[=]]\nC2\n[[/=]]\n[[/size]]",
            format!(
                "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C1</span></p></div>{S120}<br /></span><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C2</span></p></div>{S120}<br /></span>"
            ),
        ),
        (
            "rc230_14_span_consec_center_left",
            "[[span style=\"color:teal\"]]\n[[=]]\nC1\n[[/=]]\n[[<]]\nL1\n[[/<]]\n[[/span]]",
            format!(
                "<p>{ST}<br /></span></p><div style=\"text-align: center;\">{ST}<br />\n<br /></span><p>{ST}C1</span></p></div>{ST}<br /></span><div style=\"text-align: left;\">{ST}<br />\n<br /></span><p>{ST}L1</span></p></div>{ST}<br /></span>"
            ),
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr232_parity() {
    const SA: &str = "<span id=\"u-a\">";
    const SACS: &str = "<span id=\"u-a\" class=\"c\" style=\"color:navy\">";
    const S120: &str = "<span style=\"font-size:120%;\">";
    const ST: &str = "<span style=\"color:teal\">";

    let div_id = |align: &str, s: &str, text: &str| {
        format!(
            "<div style=\"text-align: {align};\">{s}<br />\n<br /></span><p>{s}{text}</span></p><p>{s}</span></p></div>"
        )
    };
    let div_plain = |align: &str, s: &str, text: &str| {
        format!(
            "<div style=\"text-align: {align};\">{s}<br />\n<br /></span><p>{s}{text}</span></p></div>"
        )
    };

    for (id, input, want) in [
        (
            "refcorr232_01_witness_599",
            "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]",
            format!(
                "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}{SA}<br /></span>",
                div_id("center", SA, "A"),
                div_id("right", SA, "B"),
            ),
        ),
        (
            "refcorr232_02_span_id_three_align",
            "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[==]]\nB\n[[/==]]\n[[<]]\nC\n[[/<]]\n[[/span]]",
            format!(
                "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}{SA}<br /></span>{}{SA}<br /></span>",
                div_id("center", SA, "A"),
                div_id("justify", SA, "B"),
                div_id("left", SA, "C"),
            ),
        ),
        (
            "refcorr232_03_span_id_right_then_center",
            "[[span id=\"a\"]]\n[[>]]\nA\n[[/>]]\n[[=]]\nB\n[[/=]]\n[[/span]]",
            format!(
                "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}{SA}<br /></span>",
                div_id("right", SA, "A"),
                div_id("center", SA, "B"),
            ),
        ),
        (
            "refcorr232_04_span_id_center_then_center",
            "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[=]]\nB\n[[/=]]\n[[/span]]",
            format!(
                "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}{SA}<br /></span>",
                div_id("center", SA, "A"),
                div_id("center", SA, "B"),
            ),
        ),
        (
            "refcorr232_05_span_id_class_style",
            "[[span id=\"a\" class=\"c\" style=\"color:navy\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]",
            format!(
                "<p>{SACS}<br /></span></p>{}{SACS}<br /></span>{}{SACS}<br /></span>",
                div_id("center", SACS, "A"),
                div_id("right", SACS, "B"),
            ),
        ),
        (
            "refcorr232_07_span_id_lead_para",
            "[[span id=\"a\"]]\nLead\n\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]",
            format!(
                "<p>{SA}<br />\nLead</span></p><p>{SA}</span></p>{}{SA}<br /></span>{}{SA}<br /></span>",
                div_id("center", SA, "A"),
                div_id("right", SA, "B"),
            ),
        ),
        (
            "refcorr232_08_span_id_tail_para",
            "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n\nTail\n[[/span]]",
            format!(
                "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}<p>{SA}Tail<br /></span></p>",
                div_id("center", SA, "A"),
                div_id("right", SA, "B"),
            ),
        ),
        (
            "refcorr232_09_size_wrapping_span_id",
            "[[size 120%]][[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]][[/size]]",
            format!(
                "<p>{S120}{SA}<br /></span></span></p>{}{S120}<br /></span>{}{S120}<br /></span>",
                div_plain("center", S120, "A"),
                div_plain("right", S120, "B"),
            ),
        ),
        (
            "refcorr232_10_span_id_blank_line_between",
            "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n\n[[>]]\nB\n[[/>]]\n[[/span]]",
            format!(
                "<p>{SA}<br /></span></p>{}<p>{SA}</span></p>{}{SA}<br /></span>",
                div_id("center", SA, "A"),
                div_id("right", SA, "B"),
            ),
        ),
        (
            "refcorr232_11_control_size_consecutive",
            "[[size 120%]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/size]]",
            format!(
                "<p>{S120}<br /></span></p>{}{S120}<br /></span>{}{S120}<br /></span>",
                div_plain("center", S120, "A"),
                div_plain("right", S120, "B"),
            ),
        ),
        (
            "refcorr232_12_control_span_style_only",
            "[[span style=\"color:teal\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]",
            format!(
                "<p>{ST}<br /></span></p>{}{ST}<br /></span>{}{ST}<br /></span>",
                div_plain("center", ST, "A"),
                div_plain("right", ST, "B"),
            ),
        ),
        (
            "refcorr232_13_control_no_span",
            "[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]",
            "<div style=\"text-align: center;\"><p>A</p></div><br />\n<div style=\"text-align: right;\"><p>B</p></div>".to_owned(),
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }

    let render_lossy = |source: &str| {
        use ftml::render::{Render, html::HtmlRender};
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    assert_eq!(
        render_lossy("[[span_ id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]"),
        format!(
            "{SA}[[=]]<br />\nA<br />\n[[/=]]<br />\n[[&gt;]]<br />\nB<br />\n[[/&gt;]]</span>"
        ),
        "case: refcorr232_06_span_scored_id",
    );
}

#[test]
fn wikidot_refcorr237_parity() {
    const SP: &str = "<span>";
    const S120: &str = "<span style=\"font-size:120%;\">";
    const SOUT: &str = "<span class=\"outer\" style=\"color:navy\">";
    const SID: &str = "<span id=\"u-s1\" class=\"c1\">";
    const S15: &str = "<span style=\"font-size:1.5em;\">";
    const S90: &str = "<span style=\"font-size:90%;\">";

    let nested = |s: &str, outer: &str, inner: &str, body: &str, tail: &str| {
        format!(
            "<p>{s}<br /></span></p><div style=\"text-align: {outer};\">{s}<br />\n<br /></span><div style=\"text-align: {inner};\">{s}<br />\n<br /></span><p>{s}{body}</span></p></div>{s}<br />\n{tail}<br />\n<br /></span></div>{s}<br /></span>"
        )
    };

    for (id, input, want) in [
        (
            "w100-s2-01",
            "[[span]]\n[[=]]\n[[<]]\nB\n[[/<]]\nC\n[[/=]]\n[[/span]]",
            nested(SP, "center", "left", "B", "C"),
        ),
        (
            "w100-s2-02",
            "[[size 120%]]\n[[=]]\n[[<]]\nB\n[[/<]]\nC\n[[/=]]\n[[/size]]",
            nested(S120, "center", "left", "B", "C"),
        ),
        (
            "w100-s2-03",
            "[[span class=\"outer\" style=\"color:navy\"]]\n[[=]]\nCenter top\n[[<]]\nLeft mid\n[[>]]\nRight inner\n[[/>]]\n[[/<]]\nCenter bottom\n[[/=]]\n[[/span]]",
            format!(
                "<p>{SOUT}<br /></span></p><div style=\"text-align: center;\">{SOUT}<br />\n<br /></span><p>{SOUT}Center top<br /></span></p><div style=\"text-align: left;\">{SOUT}<br />\n<br /></span><p>{SOUT}Left mid<br /></span></p><div style=\"text-align: right;\">{SOUT}<br />\n<br /></span><p>{SOUT}Right inner</span></p></div></div>{SOUT}<br />\nCenter bottom<br />\n<br /></span></div>{SOUT}<br /></span>"
            ),
        ),
        (
            "w100-s2-04",
            "[[span id=\"s1\" class=\"c1\"]]\n[[>]]\n[[==]]\nInner justify\n[[/==]]\nTail right\n[[/>]]\n[[/span]]",
            format!(
                "<p>{SID}<br /></span></p><div style=\"text-align: right;\">{SID}<br />\n<br /></span><p>{SID}</span></p><div style=\"text-align: justify;\">{SID}<br />\n<br /></span><p>{SID}Inner justify</span></p><p>{SID}</span></p></div>{SID}<br />\nTail right<br />\n<br /></span><p>{SID}</span></p></div>{SID}<br /></span>"
            ),
        ),
        (
            "w100-s2-05",
            "[[size 1.5em]]\n[[<]]\n[[=]]\nInner center\n[[/=]]\nAfter center\n[[/<]]\n[[/size]]",
            nested(S15, "left", "center", "Inner center", "After center"),
        ),
        (
            "w100-s2-06",
            "[[span]]\n[[=]]\n[[=]]\nInner center\n[[/=]]\nAfter inner center\n[[/=]]\n[[/span]]",
            nested(SP, "center", "center", "Inner center", "After inner center"),
        ),
        (
            "w100-s2-07",
            "[[span]]\n[[==]]\n[[>]]\nRight\n[[/>]]\nTail 1\nTail 2\n[[/==]]\n[[/span]]",
            nested(SP, "justify", "right", "Right", "Tail 1<br />\nTail 2"),
        ),
        (
            "w100-s2-08",
            "[[size 90%]]\n[[<]]\n[[>]]\n[[==]]\nDeep\n[[/==]]\nMid tail\n[[/>]]\nOuter tail\n[[/<]]\n[[/size]]",
            format!(
                "<p>{S90}<br /></span></p><div style=\"text-align: left;\">{S90}<br />\n<br /></span><div style=\"text-align: right;\">{S90}<br />\n<br /></span><div style=\"text-align: justify;\">{S90}<br />\n<br /></span><p>{S90}Deep</span></p></div>{S90}<br />\nMid tail<br />\n<br /></span></div>{S90}<br />\nOuter tail<br />\n<br /></span></div>{S90}<br /></span>"
            ),
        ),
        (
            "w100-s2-09",
            "[[=]]\n[[<]]\nB\n[[/<]]\nC\n[[/=]]",
            "<div style=\"text-align: center;\"><div style=\"text-align: left;\"><p>B</p></div><br />\nC</div>".to_owned(),
        ),
        (
            "w100-s2-10",
            "[[span]]\n[[=]]\nB\n[[/=]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}B</span></p></div>{SP}<br /></span>"
            ),
        ),
        (
            "w100-s2-11",
            "[[span]]\n[[=]]\nA\n[[/=]]\n[[<]]\nB\n[[/<]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}A</span></p></div>{SP}<br /></span><div style=\"text-align: left;\">{SP}<br />\n<br /></span><p>{SP}B</span></p></div>{SP}<br /></span>"
            ),
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }

    let render_lossy = |source: &str| {
        use ftml::render::{Render, html::HtmlRender};
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    assert_eq!(
        render_lossy("[[span_]]\n[[=]]\n[[<]]\nB\n[[/<]]\nC\n[[/=]]\n[[/span]]"),
        format!(
            "<p>{SP}[[=]]<br /></span></p><div style=\"text-align: left;\">{SP}<br />\n<br /></span><p>{SP}B</span></p></div>{SP}<br />\nC<br />\n[[/=]]</span>"
        ),
        "case: w100-s2-12",
    );
}

#[test]
fn wikidot_refcorr238_parity() {
    const SP: &str = "<span>";
    const S120: &str = "<span style=\"font-size:120%;\">";
    const SLNK: &str = "<span class=\"sp-lnk\">";

    let anchored = |s: &str, lead: &str, align: &str| {
        format!(
            "<p>{s}{lead}</span></p><div style=\"text-align: {align};\">{s}<br />\n<br /></span><p>{s}X</span></p></div>{s}<br /></span>"
        )
    };

    for (id, input, want) in [
        (
            "rc238-01",
            "[[span]]\n[[# a]]\n[[=]]\nX\n[[/=]]\n[[/span]]",
            anchored(SP, "<br />\n<a name=\"a\"></a><br />", "center"),
        ),
        (
            "rc238-02",
            "[[size 120%]]\n[[# a]]\n[[=]]\nX\n[[/=]]\n[[/size]]",
            anchored(S120, "<br />\n<a name=\"a\"></a><br />", "center"),
        ),
        (
            "rc238-03",
            "[[span class=\"sp-lnk\"]]\n[[# sp-anc]]\n[[=]]\n[https://example.com/1 Link One]\n[[/=]]\n[[>]]\n[[[page-two|Link Two]]]\n[[/>]]\n[[/span]]",
            format!(
                "<p>{SLNK}<br />\n<a name=\"sp-anc\"></a><br /></span></p><div style=\"text-align: center;\">{SLNK}<br />\n<br /></span><p>{SLNK}<a href=\"https://example.com/1\">Link One</a></span></p></div>{SLNK}<br /></span><div style=\"text-align: right;\">{SLNK}<br />\n<br /></span><p>{SLNK}<a href=\"/page-two\">Link Two</a></span></p></div>{SLNK}<br /></span>"
            ),
        ),
        (
            "rc238-04",
            "[[span]]\n[[# a]]\n[[<]]\nX\n[[/<]]\n[[/span]]",
            anchored(SP, "<br />\n<a name=\"a\"></a><br />", "left"),
        ),
        (
            "rc238-05",
            "[[span]]\n[[# a]]\n[[>]]\nX\n[[/>]]\n[[/span]]",
            anchored(SP, "<br />\n<a name=\"a\"></a><br />", "right"),
        ),
        (
            "rc238-06",
            "[[span]]\n[[# a]]\n[[==]]\nX\n[[/==]]\n[[/span]]",
            anchored(SP, "<br />\n<a name=\"a\"></a><br />", "justify"),
        ),
        (
            "rc238-07",
            "[[size 120%]]\n[[# a]]\n[[<]]\nX\n[[/<]]\n[[/size]]",
            anchored(S120, "<br />\n<a name=\"a\"></a><br />", "left"),
        ),
        (
            "rc238-08",
            "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]",
            anchored(SP, "<br />", "center"),
        ),
        (
            "rc238-09",
            "[[span]]\n[[# a]]\n\n[[=]]\nX\n[[/=]]\n[[/span]]",
            anchored(SP, "<br />\n<a name=\"a\"></a>", "center"),
        ),
        (
            "rc238-10",
            "[[span]]\n[[[page]]]\n[[=]]\nX\n[[/=]]\n[[/span]]",
            anchored(SP, "<br />\n<a href=\"/page\">page</a><br />", "center"),
        ),
        (
            "rc238-11",
            "[[size 120%]]\n[https://example.com Link]\n[[=]]\nX\n[[/=]]\n[[/size]]",
            anchored(
                S120,
                "<br />\n<a href=\"https://example.com\">Link</a><br />",
                "center",
            ),
        ),
        (
            "rc238-12",
            "[[div]]\n[[span]]\n[[# a]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[/div]]",
            format!(
                "<div>{}</div>",
                anchored(SP, "<br />\n<a name=\"a\"></a><br />", "center")
            ),
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr241_parity() {
    const SP: &str = "<span>";
    const S120: &str = "<span style=\"font-size:120%;\">";
    const S90: &str = "<span style=\"font-size:90%;\">";
    const SX: &str = "<span class=\"x\" style=\"color:red\">";
    const SY: &str = "<span class=\"y\">";
    const FN_REF1: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
    const FN_BLK1: &str = "<div class=\"footnotes-footer\"><div class=\"title\"><span>Footnotes</span></div><div class=\"footnote-footer\" id=\"footnote-1\"><span><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</span></div></div>";

    let crossed = |s: &str, outer: &str, inner: &str| {
        format!(
            "<p>{s}<br /></span></p><div style=\"text-align: {outer};\">{s}<br />\n<br /></span><div style=\"text-align: {inner};\">{s}<br />\n<br /></span><p>{s}A</span></p></div>{s}<br />\nB<br />\n<br /></span></div>{s}<br /></span>"
        )
    };
    let bib = |s: &str| {
        format!(
            "<div class=\"bibitems\"><div class=\"title\">{s}Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\">{s}1. Ref</span></div></div>"
        )
    };
    let render_lossy = |source: &str| {
        use ftml::render::{Render, html::HtmlRender};
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (id, input, want) in [
        (
            "rc241-01",
            "[[span]]\n[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]\n[[/span]]",
            crossed(SP, "center", "right"),
        ),
        (
            "rc241-02",
            "[[size 120%]]\n[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]\n[[/size]]",
            crossed(S120, "center", "right"),
        ),
        (
            "rc241-03",
            "[[span]]\n[[<]]\n[[==]]\nA\n[[/<]]\nB\n[[/==]]\n[[/span]]",
            crossed(SP, "left", "justify"),
        ),
        (
            "rc241-04",
            "[[span]]\n[[# n10a]]\n[[=]]\n**cross\n[[# n10b]]\n[[>]]\ninner** //overlap\n[[/=]]\nmid//\n[[/>]]\n[[/span]]",
            format!(
                "<p>{SP}<br />\n<a name=\"n10a\"></a><br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}**cross<br />\n<a name=\"n10b\"></a><br /></span></p><div style=\"text-align: right;\">{SP}<br />\n<br /></span><p>{SP}inner** //overlap</span></p></div>{SP}<br />\nmid//<br />\n<br /></span></div>{SP}<br /></span>"
            ),
        ),
        (
            "rc241-05",
            "[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]",
            "<div style=\"text-align: center;\"><div style=\"text-align: right;\"><p>A</p></div><br />\nB</div>".to_owned(),
        ),
    ] {
        assert_eq!(render_lossy(input), want, "case: {id}");
    }

    for (id, input, want) in [
        (
            "rc241-06",
            "[[span]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/span]]\n[[span_]]\n[[footnoteblock]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X{FN_REF1}</span></p></div>{SP}<br /></span><br />\n{FN_BLK1}"
            ),
        ),
        (
            "rc241-07",
            "[[span]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/span]]\n[[span]]\n[[footnoteblock]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X{FN_REF1}</span></p></div>{SP}<br /></span><br />\n{SP}<br />\n<br /></span>{FN_BLK1}"
            ),
        ),
        (
            "rc241-08",
            "[[size 120%]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/size]]\n[[span_]]\n[[footnoteblock]]\n[[/span]]",
            format!(
                "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}X{FN_REF1}</span></p></div>{S120}<br /></span>{FN_BLK1}"
            ),
        ),
        (
            "rc241-09",
            "[[span]]\n[[<]]\nX[[footnote]]f1[[/footnote]]\n[[/<]]\n[[/span]]\n[[span_]]\n[[footnoteblock]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: left;\">{SP}<br />\n<br /></span><p>{SP}X{FN_REF1}</span></p></div>{SP}<br /></span><br />\n{FN_BLK1}"
            ),
        ),
        (
            "rc241-10",
            "[[span class=\"x\" style=\"color:red\"]]\n[[=]]\n**[[footnote]]fn21a[[/footnote]]** //[[footnote]]fn21b[[/footnote]]// __[[footnote]]fn21c[[/footnote]]__\n[[/=]]\n[[/span]]\n[[span_ class=\"y\"]]\n[[footnoteblock]]\n[[/span]]",
            format!(
                "<p>{SX}<br /></span></p><div style=\"text-align: center;\">{SX}<br />\n<br /></span><p>{SX}<strong>{FN_REF1}</strong> <em><sup class=\"footnoteref\"><a id=\"footnoteref-2\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-2')\">2</a></sup></em> <span style=\"text-decoration: underline;\"><sup class=\"footnoteref\"><a id=\"footnoteref-3\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-3')\">3</a></sup></span></span></p></div><br />\n<br />\n<div class=\"footnotes-footer\"><div class=\"title\">{SY}Footnotes</span></div><div class=\"footnote-footer\" id=\"footnote-1\">{SY}<a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn21a</span></div><div class=\"footnote-footer\" id=\"footnote-2\">{SY}<a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. fn21b</span></div><div class=\"footnote-footer\" id=\"footnote-3\">{SY}<a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-3')\">3</a>. fn21c</span></div></div>"
            ),
        ),
        (
            "rc241-11",
            "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{S90}<br />\n<br /></span>{}",
                bib(S90),
            ),
        ),
        (
            "rc241-12",
            "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{SP}<br />\n<br /></span>{}",
                bib(SP),
            ),
        ),
        (
            "rc241-13",
            "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span_]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{}",
                bib(SP),
            ),
        ),
        (
            "rc241-14",
            "[[=]]\nX\n[[/=]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]",
            format!(
                "<div style=\"text-align: center;\"><p>X</p></div><br />\n{S90}<br />\n<br /></span>{}",
                bib(S90),
            ),
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr243_parity() {
    const SP: &str = "<span>";
    const S90: &str = "<span style=\"font-size:90%;\">";
    const S110: &str = "<span style=\"font-size:110%;\">";
    const S115: &str = "<span style=\"font-size:115%;\">";
    const TBL: &str = "<table>\n<tr>\n<td><div style=\"text-align: center;\"><p>X</p></div><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></td>\n</tr>\n</table>";
    const NOTE: &str = "<div class=\"wiki-note\"><p><span>N</span></p></div>";
    const FN_REF1: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
    const FN_BLK1: &str = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</div></div>";
    const BIB_PLAIN: &str = "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. Ref</div></div>";
    let bib = |open: &str| {
        format!(
            "<div class=\"bibitems\"><div class=\"title\">{open}Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\">{open}1. Ref</span></div></div>"
        )
    };
    let fn_bib_want =
        format!("X{FN_REF1}<a href=\"#b\"></a>{FN_BLK1}<a href=\"#c\"></a>{BIB_PLAIN}");
    let render_lossy = |source: &str| {
        use ftml::render::{Render, html::HtmlRender};
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (id, input, want) in [
        (
            "rc243-01",
            "[[span]]\n[[table]]\n[[row]]\n[[cell]]\n[[=]]\nX\n[[/=]]\n|| a || b ||\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/span]]",
            TBL.to_owned(),
        ),
        (
            "rc243-02",
            "[[size 110%]]\n[[table]]\n[[row]]\n[[cell]]\n[[=]]\nX\n[[/=]]\n|| a || b ||\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/size]]",
            TBL.to_owned(),
        ),
        (
            "rc243-03",
            "[[table]]\n[[row]]\n[[cell]]\n[[=]]\nX\n[[/=]]\n|| a || b ||\n[[/cell]]\n[[/row]]\n[[/table]]",
            TBL.to_owned(),
        ),
        (
            "rc243-04",
            "[[size 115%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span_]]\n[[note]]\nN\n[[/note]]\n[[/span]]",
            format!(
                "<p>{S115}<br /></span></p><div style=\"text-align: center;\">{S115}<br />\n<br /></span><p>{S115}X</span></p></div>{S115}<br /></span>{NOTE}"
            ),
        ),
        (
            "rc243-05",
            "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span_]]\n[[note]]\nN\n[[/note]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{NOTE}"
            ),
        ),
        (
            "rc243-06",
            "[[span]]\n[[<]]\nX\n[[/<]]\n[[/span]]\n[[span_]]\n[[note]]\nN\n[[/note]]\n[[/span]]",
            format!(
                "<p>{SP}<br /></span></p><div style=\"text-align: left;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{NOTE}"
            ),
        ),
        (
            "rc243-11",
            "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]",
            format!(
                "<p>{S110}<br /></span></p><div style=\"text-align: center;\">{S110}<br />\n<br /></span><p>{S110}X</span></p></div>{S110}<br /></span><br />\n{SP}<br />\n<br /></span>{}",
                bib(SP),
            ),
        ),
        (
            "rc243-12",
            "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]",
            format!(
                "<p>{S110}<br /></span></p><div style=\"text-align: center;\">{S110}<br />\n<br /></span><p>{S110}X</span></p></div>{S110}<br /></span><br />\n{S90}<br />\n<br /></span>{}",
                bib(S90),
            ),
        ),
        (
            "rc243-13",
            "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span_]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]",
            format!(
                "<p>{S110}<br /></span></p><div style=\"text-align: center;\">{S110}<br />\n<br /></span><p>{S110}X</span></p></div>{S110}<br /></span>{}",
                bib(SP),
            ),
        ),
        (
            "rc243-14",
            "X[[footnote]]f1[[/footnote]]\n[[a_ href=\"#b\"]]\n[[footnoteblock]]\n[[/a]]\n[[a href=\"#c\"]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/a]]",
            fn_bib_want.clone(),
        ),
        (
            "rc243-15",
            "[[a href=\"#c\"]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/a]]",
            "<p><a href=\"#c\"></a></p><div class=\"bibitems\"><a href=\"#c\"></a><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. Ref</div></div>".to_owned(),
        ),
        (
            "rc243-16",
            "X[[footnote]]f1[[/footnote]]\n[[a_ href=\"#b\"]]\n[[footnoteblock]]\n[[/a]]\n[[a_ href=\"#c\"]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/a]]",
            fn_bib_want,
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
    for (id, input, want) in [
        (
            "rc243-07",
            "[[=]]\nX\n[[/=]]\n[[span_]]\n[[note]]\nN\n[[/note]]\n[[/span]]",
            format!("[[=]]<br />\nX<br />\n[[/=]]{NOTE}"),
        ),
        (
            "rc243-08",
            "[[a href=\"#1\"]]\n[[=]]\n[[>]]\nA1\n[[/=]]\nB1\n[[/>]]\n[[/a]]\n[[a_ href=\"#2\"]]\n[[=]]\n[[>]]\nA2\n[[/=]]\nB2\n[[/>]]\n[[/a]]",
            "<p><a href=\"#1\"><br /></a></p><div style=\"text-align: center;\"><div style=\"text-align: right;\"><p>A1<br />\n[[/=]]<br />\nB1</p></div><br />\n<br />\n<a href=\"#2\">[[=]]<br />\n[[&gt;]]<br />\nA2<br />\n<br /></a></div><a href=\"#2\"><br />\nB2<br />\n[[/&gt;]]</a>".to_owned(),
        ),
        (
            "rc243-09",
            "[[a href=\"#1\"]]\n[[<]]\n[[==]]\nA1\n[[/<]]\nB1\n[[/==]]\n[[/a]]\n[[a_ href=\"#2\"]]\n[[<]]\n[[==]]\nA2\n[[/<]]\nB2\n[[/==]]\n[[/a]]",
            "<p><a href=\"#1\"><br /></a></p><div style=\"text-align: left;\"><div style=\"text-align: justify;\"><p>A1<br />\n[[/&lt;]]<br />\nB1</p></div><br />\n<br />\n<a href=\"#2\">[[&lt;]]<br />\n[[==]]<br />\nA2<br />\n<br /></a></div><a href=\"#2\"><br />\nB2<br />\n[[/==]]</a>".to_owned(),
        ),
        (
            "rc243-10",
            "[[a_ href=\"#2\"]]\n[[=]]\n[[>]]\nA2\n[[/=]]\nB2\n[[/>]]\n[[/a]]",
            "<a href=\"#2\">[[=]]<br />\n[[&gt;]]<br />\nA2<br />\n[[/=]]<br />\nB2<br />\n[[/&gt;]]</a>".to_owned(),
        ),
    ] {
        assert_eq!(render_lossy(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr245_parity() {
    const EX: &str = "https://example.com";
    for (id, input, want) in [
        (
            "rc245-01",
            "before _\n[[a_]]x[[/a]]",
            "before<br />\n<a href=\"\">x</a>".to_owned(),
        ),
        (
            "rc245-02",
            "before _\n[[a_ href=\"https://example.com\"]]x[[/a]]",
            format!("before<br />\n<a href=\"{EX}\">x</a>"),
        ),
        (
            "rc245-03",
            "before _\n[[a_ href=\"https://example.com\"]]x[[/a]] _\nend",
            format!("<p>before<br />\n<a href=\"{EX}\">x</a><br />\nend</p>"),
        ),
        (
            "rc245-04",
            "before _\n\n[[a_ href=\"https://example.com\"]]x[[/a]]",
            format!("before<br />\n<a href=\"{EX}\">x</a>"),
        ),
        (
            "rc245-05",
            "before  _\n[[a_ href=\"https://example.com\"]]x[[/a]]",
            format!("before<br />\n<a href=\"{EX}\">x</a>"),
        ),
        (
            "rc245-06",
            "before _\n[[a_ href=\"https://example.com\"]]outer[[a href=\"https://example.org\"]]inner[[/a]][[/a]]",
            format!(
                "<p>before<br />\n<a href=\"{EX}\">outer</a><a href=\"https://example.org\">inner</a></p>"
            ),
        ),
        (
            "rc245-07",
            "[[a_ href=\"https://example.com\"]]x _\n[[/a]]",
            format!("<a href=\"{EX}\">x<br /></a>"),
        ),
        (
            "rc245-08",
            "[[a_ href=\"https://example.com\"]]x _\ny[[/a]]",
            format!("<a href=\"{EX}\">x<br />\ny</a>"),
        ),
        (
            "rc245-09",
            "[[size 115%]]//c _\nd//[[/size]] _\n[[a_ href=\"https://example.com\"]]##blue|e _\nf##[[/a]]",
            format!(
                "<span style=\"font-size:115%;\"><em>c<br />\nd</em></span><br />\n<a href=\"{EX}\"><span style=\"color: blue\">e<br />\nf</span></a>"
            ),
        ),
        (
            "rc245-10",
            "before _\n[[a href=\"https://example.com\"]]x[[/a]]",
            format!("<p>before<br />\n<a href=\"{EX}\">x</a></p>"),
        ),
        (
            "rc245-11",
            "before _\n[[span_]]x[[/span]]",
            "before<br />\n<span>x</span>".to_owned(),
        ),
        (
            "rc245-12",
            "before _\n\n[[span_]]x[[/span]]",
            "before<br />\n<span>x</span>".to_owned(),
        ),
        (
            "rc245-13",
            "before _\n[[div_]]\nx\n[[/div]]",
            "before<br />\n\n<div>x</div>".to_owned(),
        ),
        (
            "rc245-14",
            "before_\n[[a_ href=\"https://example.com\"]]x[[/a]]",
            format!("before_<a href=\"{EX}\">x</a>"),
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr286_scored_inline_close_unwraps_blockquote_paragraph() {
    for (id, input, want) in [
        (
            "rc286-01",
            "> [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]",
            "<blockquote><a href=\"/b2\">a1</a><blockquote>a2</blockquote></blockquote>",
        ),
        (
            "rc286-03",
            ">> [[a_ href=\"/b2\"]]a1\n> a2[[/a]]",
            "<blockquote><blockquote><a href=\"/b2\">a1</a></blockquote><a href=\"/b2\">a2</a></blockquote>",
        ),
        (
            "rc286-05",
            "> pre [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]",
            "<blockquote><p>pre <a href=\"/b2\">a1</a></p><blockquote><a href=\"/b2\">a2</a></blockquote></blockquote>",
        ),
        (
            "rc286-07",
            "> [[span_]]s1\n>> s2[[/span]]",
            "<blockquote><span>s1</span><blockquote><span>s2</span></blockquote></blockquote>",
        ),
        (
            "rc286-08",
            "[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\">q1</a></blockquote><p>after</p>",
        ),
        (
            "rc286-10",
            "[[a_ href=\"/e7\"]]pre\n>> q1[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><blockquote>q1</blockquote></blockquote><p>after</p>",
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr288_293_blockquote_anchor_depth_drop_and_continuation() {
    for (id, input, want) in [
        (
            "rc288-01",
            ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote>",
        ),
        (
            "rc288-02",
            ">>> [[a_ href=\"/a2\"]]d3\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/a2\">d3</a></blockquote><a href=\"/a2\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc288-03",
            "> [[a_ href=\"/a2\"]]d1\n>> d2[[/a]]\n>> tail",
            "<blockquote><a href=\"/a2\">d1</a><blockquote><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc288-04",
            ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail\nafter",
            "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote><p>after</p>",
        ),
        (
            "rc293-01",
            ">>> [[a_ href=\"/m1\"]]d3\n> d1\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a></blockquote><p><a href=\"/m1\">d1</a></p><blockquote><a href=\"/m1\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc293-02",
            ">>> [[a_ href=\"/m1\"]]d3\n>> d2\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a><p>d2</p></blockquote><p>d1tail</p></blockquote>",
        ),
        (
            "rc293-08",
            ">> [[a_ href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><a href=\"/a1\">d2<br /></a></blockquote><a href=\"/a1\"></a><p>d1tail</p></blockquote>",
        ),
        (
            "rc293-09",
            ">>> [[a_ href=\"/a1\"]]d3 _\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/a1\">d3<br /></a></blockquote><a href=\"/a1\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc293-10",
            ">> [[a href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><p><a href=\"/a1\">d2<br /></a></p><a href=\"/a1\"></a></blockquote><p><a href=\"/a1\">d1</a><br />\ntail</p></blockquote>",
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr289_826_span_scored_list_blank_line_and_bare_tail() {
    for (id, input, want) in [
        (
            "rc289-04",
            "[[span]]
[[ol_]][[li]]s1

s2

s3[[/li]]

tail1[[/ol]]
[[/span]]

para",
            "<ol>
<li><span>s1<br />
<br /></span>
<p><span>s2</span></p>

<p><span>s3tail1</span></p>
</li>
</ol><p>para</p>",
        ),
        (
            "rc289-05",
            "[[span_]]
[[ul_]][[li]]s1

s2[[/li]]
tail1[[/ul]]
[[/span]]

para",
            "<ul>
<li><span>s1<br />
<br /></span>
<p><span>s2tail1</span></p>
</li>
</ul>
para",
        ),
        (
            "rc289-06",
            "[[span_]]
[[ol_]][[li]]s1[[ul]][[li]]n1

n2[[/li]][[/ul]][[/li]]

tail1[[/ol]]
[[/span]]

para",
            "<ol>
<li><span>s1</span>
<ul>
<li><span>n1<br />
<br /></span>
<p><span>n2</span></p>
</li>
</ul>
<span>tail1</span></li>
</ol>
para",
        ),
        (
            "rc289-07",
            "[[span]]
[[ol_]][[li]]s1

s2

s3[[/li]][[/ol]]
[[/span]]

para",
            "<ol>
<li><span>s1<br />
<br /></span>
<p><span>s2</span></p>

<p><span>s3</span></p>
</li>
</ol><p>para</p>",
        ),
    ] {
        assert_eq!(render_wikidot(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr298_13_simple_table_multiline_scored_anchor_leaves_tail_bare() {
    assert_eq!(
        render_wikidot(
            "|| a || b ||\n[[a_ href=\"https://example.com\"]]line1\nline2[[/a]]"
        ),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2",
    );
}

#[test]
fn wikidot_scored_span_blank_line_list_item_parity() {
    assert_eq!(
        render_wikidot(
            "[[span_ class=\"s\"]]\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\n[[/ol]]\n[[/span]]"
        ),
        "<ol>\n<li><span class=\"s\">inner1<br />\n<br />\ninner2<br /></span></li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]][[span_]]a\n\nb[[/li]]\n[[/ul]]\ntail[[/span]]"),
        "<ul>\n<li><span>a<br />\n<br />\nb</span></li>\n</ul><span>tail</span>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]][[span]]b\n\nc[[/li]]\n[[/ul]]\ntail[[/span]]"),
        "<ul>\n<li><span>b<br />\n<br /></span>\n<p><span>c</span></p>\n</li>\n</ul><span>tail</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[span_]]lead\n[[ul_]]\n[[li]]a[[/span]][[/li]]\n[[li]][[span]]b\n\nc[[/li]]\n[[/ul]]\ntail[[/span]]"
        ),
        "<p><span>lead</span></p><ul>\n<li><span>a</span></li>\n<li><span>b<br />\n<br /></span>\n<p><span>c</span></p>\n</li>\n</ul><span>tail</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]][[span]]a[[/li]]\n[[li]]b\n\nc[[/span]] [[span_]]d\n\ne[[/li]]\n[[/ul]]\ntail[[/span]]"
        ),
        "<ul>\n<li><span>a</span></li>\n<li><span>b<br />\n<br /></span>\n<p><span>c</span> <span>d</span></p>\n<span>e</span></li>\n</ul><span>tail</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]][[span_]]a\n\nb\n\nc[[/li]]\n[[/ul]]\ntail[[/span]]"
        ),
        "<ul>\n<li><span>a<br />\n<br /></span>\n<p><span>b</span></p>\n<span>c</span></li>\n</ul><span>tail</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[span_ style=\"color:red\"]]lead\n[[ul_]]\n[[li]]a[[/span]][[/li]]\n[[li]]b[[/li]]\n[[/ul]]"
        ),
        "<span style=\"color:red\">lead</span><ul>\n<li><span style=\"color:red\">a</span></li>\n<li>b</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[span_ class=\"s\"]]\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n[[/ol]]\n[[/span]]"
        ),
        "<ol>\n<li><span class=\"s\">inner1<br />\n<br /></span>\n<p><span class=\"s\">inner2<br />\nlooseA</span></p>\n<span class=\"s\">looseB</span></li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("> a [[a_ href=\"https://example.com\"]]\nb\n[[/a]]"),
        "<blockquote>a <a href=\"https://example.com\"></a></blockquote><a href=\"https://example.com\">b</a>",
    );
}

#[test]
fn wikidot_heading_and_block_scored_scope_parity() {
    assert_eq!(
        render_wikidot("+* Head 1\\\n[[span_]]\nplain\n[[/span]]\n\n+* Head 2"),
        "<h1><span>Head 1</span></h1>\nplain<h1><span>Head 2</span></h1>",
    );
    assert_eq!(
        render_wikidot("+* Head 1\\\n[[span_]]\nplain\n[[/span]]\n\nbar"),
        "<h1><span>Head 1</span></h1><p>plainbar</p>",
    );
    assert_eq!(
        render_wikidot("+* Head A\\\n[[a_ href=\"https://example.com\"]]\nbody\n[[/a]]"),
        "<h1><span>Head A<a href=\"https://example.com\"></a></span></h1><span>body</span>",
    );
    assert_eq!(
        render_wikidot(
            "before\n[[a_ href=\"https://example.com\"]]\n----\nmid\n~~~~\n[[/a]]\n\nafter"
        ),
        "before<a href=\"https://example.com\"></a><hr><p>mid</p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>after",
    );
    assert_eq!(
        render_wikidot(
            "before\n[[a_ href=\"https://example.com\"]]\n> quoted\n[[/a]]\n\nafter"
        ),
        "before<a href=\"https://example.com\"></a><blockquote><p>quoted</p></blockquote>\nafter",
    );
    assert_eq!(
        render_wikidot("> a\\\n[[a_ href=\"https://example.com\"]]\n> b\n[[/a]]"),
        "<blockquote><p>a<a href=\"https://example.com\">b</a></p></blockquote>",
    );
}

#[test]
fn wikidot_wave192_slot4_parity_sweep6() {
    assert_eq!(
        render_wikidot("[[div]]\nP _\n+* H1\n[[/div]]"),
        "<div>P<br />\n<br />\n<h1><span>H1</span></h1></div>",
    );
    assert_eq!(
        render_wikidot("[[note]]\nP _\n+* H1\n[[/note]]"),
        "<div class=\"wiki-note\">P<br />\n<br />\n<h1><span>H1</span></h1></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[div]]\nx\n[[/div]]\\\n----\n\n[[a_ href=\"https://example.com\"]]\n[!-- c --] [[button edit text=\"e\"]]\n[[/a]]"
        ),
        "<div><p>x</p></div>\n&#8212;&#8212;<a href=\"https://example.com\"></a><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">e</a>",
    );
    assert_eq!(
        render_wikidot(
            "+* Head A\\\n[[a_ href=\"https://example.com\"]]\nbody\n[[/a]]\n\n: t1 : d1\n: t2 : d2"
        ),
        "<h1><span>Head A<a href=\"https://example.com\"></a></span></h1><span>body: t1 : d1<br /></span><dl>\n<dt><span>t2</span></dt>\n<dd><span>d2</span></dd>\n</dl>\n",
    );
    assert_eq!(
        render_wikidot(": t1 : d1\n[[a_ href=\"https://example.com\"]]\n----\n[[/a]]"),
        ": t1 : d1<a href=\"https://example.com\"></a><hr>",
    );
    assert_eq!(
        render_wikidot(
            ": t1 : d1\n[[a_ href=\"https://example.com\"]]\n----\n[[/a]]\n: t2 : d2"
        ),
        "<dl>\n<dt>t1</dt>\n<dd>d1<a href=\"https://example.com\"></a><hr>: t2 : d2</dd>\n</dl>\n",
    );
    assert_eq!(
        render_wikidot(
            ": t1 : d1\n[[a_ href=\"https://example.com\"]]\n----\n[[/a]]\n\n* li1"
        ),
        "<dl>\n<dt>t1</dt>\n<dd>d1<a href=\"https://example.com\"></a><hr>* li1</dd>\n</dl>\n",
    );
    assert_eq!(
        render_wikidot("> q1\n[[a_ href=\"https://example.com\"]]\nplain\n[[/a]]\n\nend"),
        "<blockquote><p>q1</p></blockquote><a href=\"https://example.com\">plain</a>end",
    );
}

#[test]
fn wikidot_align_led_loose_inline_scope_parity() {
    assert_eq!(
        render_wikidot(
            "[[div]]\ndivbody\n[[/div]]\n[[size 120%]]\n[[=]]\nsized center\n[[/=]]\n[[/size]]"
        ),
        "<div><p>divbody</p></div><br />\n<span style=\"font-size:120%;\"><br /></span><div style=\"text-align: center;\"><p><span style=\"font-size:120%;\">sized center</span></p></div><span style=\"font-size:120%;\"><br /></span>",
    );
    assert_eq!(
        render_wikidot(
            "[[note]]\nnotebody\n[[/note]]\n[[size 120%]]\n[[=]]\nsized center\n[[/=]]\n[[/size]]"
        ),
        "<div class=\"wiki-note\"><p>notebody</p></div><br />\n<span style=\"font-size:120%;\"><br /></span><div style=\"text-align: center;\"><p><span style=\"font-size:120%;\">sized center</span></p></div><span style=\"font-size:120%;\"><br /></span>",
    );
    assert_eq!(
        render_wikidot(
            "[[==]]\n[[/==]]\n[[a href=\"#a\"]]\n[[size 120%]]\n[[=]]\nc\n[[/=]]\n[[/size]]\n[[/a]]"
        ),
        "<div style=\"text-align: justify;\"></div><br />\n<a href=\"#a\"><br />\n<span style=\"font-size:120%;\"><br /></span></a><div style=\"text-align: center;\"><p>c</p></div><br />\n<br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[==]]\n[[/==]]\n[[size 120%]]\n[[div]]\nin div\n[[/div]]\n[[/size]]"
        ),
        "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><div><p><span style=\"font-size:120%;\">in div</span></p></div><span style=\"font-size:120%;\"><br /></span>",
    );
    assert_eq!(
        render_wikidot("[[==]]\n[[/==]]\n[[size 120%]]\n> in bq\n[[/size]]"),
        "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><blockquote><p><span style=\"font-size:120%;\">in bq</span></p></blockquote>",
    );
    assert_eq!(
        render_wikidot(
            "[[==]]\n[[/==]]\n[[size 120%]]\n[[table]][[row]][[cell]]\nc1\n[[/cell]][[/row]][[/table]]\n[[/size]]"
        ),
        "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><table>\n<tr>\n<td>c1</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render_wikidot(
            "[[==]]\n[[/==]]\n[[size 120%]]lead\n[[div]]\nin div\n[[/div]]\n[[/size]]"
        ),
        "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\">lead<br />\n<br /></span><div><p><span style=\"font-size:120%;\">in div</span></p></div><span style=\"font-size:120%;\"><br /></span>",
    );
    assert_eq!(
        render_wikidot(
            "[[>]]\nr\n[[/>]]\n[[a href=\"#y\"]]\n[[div]]\nanchored div\n[[/div]]\n[[/a]]"
        ),
        "<div style=\"text-align: right;\"><p>r</p></div><br />\n<a href=\"#y\"><br />\n<br /></a><div><p>anchored div</p></div><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[==]]\n[[/==]]\n[[size 120%]]\n[[span class=\"s\"]]\n[[div]]\nnested div\n[[/div]]\n[[/span]]\n[[/size]]"
        ),
        "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<span class=\"s\"><br />\n<br /></span></span><div><p><span style=\"font-size:120%;\">nested div</span></p></div><span style=\"font-size:120%;\"><br /></span><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[>]]\nr\n[[/>]]\n[[size 120%]]\n[[a href=\"#b\"]]\n[[div]]\nd\n[[/div]]\n[[/a]]\n[[/size]]"
        ),
        "<div style=\"text-align: right;\"><p>r</p></div><br />\n<span style=\"font-size:120%;\"><br />\n<a href=\"#b\"><br />\n<br /></a></span><div><p><span style=\"font-size:120%;\">d</span></p></div><span style=\"font-size:120%;\"><br />\n<br /></span>",
    );
    assert_eq!(
        render_wikidot(
            "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span class=\"s\"]]\n[[div]]\nd\n[[/div]]\n[[/span]]"
        ),
        "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">X</span></p></div><span style=\"font-size:110%;\"><br /></span><br />\n<span class=\"s\"><br />\n<br /></span><div><p><span class=\"s\">d</span></p></div><span class=\"s\"><br /></span>",
    );
    assert_eq!(
        render_wikidot(
            "[[=]]\nm\n[[/=]]\n[[size 110%]]\n[[code]]\nx = 1\n[[/code]]\n[[/size]]"
        ),
        "<div style=\"text-align: center;\"><p>m</p></div><br />\n<span style=\"font-size:110%;\"><br />\n<br /></span><div class=\"code\">\n<pre><span style=\"font-size:110%;\"><code>x = 1</code></span></pre></div><span style=\"font-size:110%;\"><br /></span>",
    );
    assert_eq!(
        render_wikidot(
            "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[[a]]x\n: k : v\n[[/a]]\npost[[/a]]"
        ),
        "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><a href=\"\"></a><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<p><br />\npost</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[a href=\"#a1\"]]\n+* h1\n++* [[a_ href=\"#k\"]]sa[[/a]]\n[[/a]]"
        ),
        "<p><a href=\"#a1\"></a></p><h1><a href=\"#a1\"><span>h1</span></a></h1><h2><a href=\"#a1\"></a><a href=\"#k\">sa</a></h2>",
    );
}

#[test]
fn wikidot_wave217_slot4_bq_nested_anchor_unwrap() {
    assert_eq!(
        render_wikidot("> q1 [[a_ href=\"#a1\"]]\n>> q2\n> q3\n* li1\n[[/a]]\n> q4"),
        "<blockquote>q1 <a href=\"#a1\"></a><blockquote><p>q2</p></blockquote><p>q3</p></blockquote><ul>\n<li>li1</li>\n</ul><p>q4</p>",
    );
}

#[test]
fn wikidot_frame_scored_anchor_block_wrap_parity() {
    assert_eq!(
        render_wikidot(
            "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n[[/>]]\n\nend"
        ),
        "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr></div><p>end</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[>]]\nline1\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n[[/>]]\n\nend"
        ),
        "<div style=\"text-align: right;\">line1 <a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr></div><p>end</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n----\n++ Head\n[[/a]]\n[[/>]]\n\nend"
        ),
        "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><hr><h2 id=\"toc0\"><span>Head</span></h2></div><p>end</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\ntrail\n[[/a]]\n[[/>]]\n\nend"
        ),
        "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr><p><a href=\"https://example.com\">trail</a></p></div><p>end</p>",
    );
    assert_eq!(
        render_wikidot(
            "> q1\n> [[a_ href=\"https://example.com/1\"]]\n> ++ H2\n> ----\n> [[/a]]\n> q2\n\nend"
        ),
        "<blockquote>q1 <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>H2</span></a></h2><hr>q2</blockquote><p>end</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n~~~~\n[[/a]]\n[[/>]]\n\nend"
        ),
        "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><div style=\"clear:both; height: 0px; font-size: 1px\"><a href=\"https://example.com\"></a></div></div><p>end</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[note]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n[[/note]]\n\nend"
        ),
        "<div class=\"wiki-note\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr></div><p>end</p>",
    );
}

#[test]
fn wikidot_refcorr335_internal_list_size_scope_keeps_post_list_break() {
    assert_eq!(
        render_wikidot(
            "[[ol]][[li]]a[[/li]][[li]][[size 115%]]big[[/size]][[/li]][[/ol]]\n\n[[[start|Home]]] tail"
        ),
        "<ol>\n<li>a</li>\n<li><span style=\"font-size:115%;\">big</span></li>\n</ol><br />\n<a href=\"/start\">Home</a> tail",
    );
}

#[test]
fn wikidot_anchor_scope_raw_istack_nested_table_and_clear_float() {
    assert_eq!(
        render_wikidot(
            "[[span class=\"w0\"]]\n[[a href=\"#a1\"]]\n# @@**raw**@@\n# [[a_ href=\"#k\"]]sa[[/a]] x\n[[/a]]\n[[/span]]"
        ),
        "<p><span class=\"w0\"><br />\n<a href=\"#a1\"></a></span></p><ol>\n<li><span class=\"w0\"><a href=\"#a1\"><span style=\"white-space: pre-wrap;\">**raw**</span></a></span></li>\n<li><span class=\"w0\"><a href=\"#k\">sa</a> x</span></li>\n</ol>",
    );
    assert_eq!(
        render_wikidot(
            "[[a href=\"#a0\"]]\n[[div class=\"d1\"]]\n|| [[a_ href=\"#k\"]]sa[[/a]] || b ||\n[[/div]]\n[[/a]]"
        ),
        "<p><a href=\"#a0\"></a></p><div class=\"d1\"><a href=\"#a0\"></a><table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"#k\">sa</a></td>\n<td>b</td>\n</tr>\n</table></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[span class=\"w0\"]]\n[[a href=\"#a1\"]]\n# item1\n# [[a href=\"#k1\"]]k1 [[a_ href=\"#k2\"]]k2[[/a]][[/a]] tail\n[[/a]]\n[[/span]]"
        ),
        "<p><span class=\"w0\"><br />\n<a href=\"#a1\"></a></span></p><ol>\n<li><span class=\"w0\"><a href=\"#a1\">item1</a></span></li>\n<li><span class=\"w0\"><a href=\"#a1\"></a><a href=\"#k1\">k1</a> <a href=\"#k2\">k2</a> tail</span></li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("* li1 [[a href=\"#a1\"]]\n----\n~~~~\n[[/a]]"),
        "<ul>\n<li>li1 <a href=\"#a1\"></a></li>\n</ul><hr><div style=\"clear:both; height: 0px; font-size: 1px\"><a href=\"#a1\"></a></div><p><a href=\"#a1\"></a></p>",
    );
}

#[test]
fn wikidot_heading_deflist_crossed_inline_and_clear_float_trailing_space() {
    assert_eq!(
        render_wikidot("+* Head 1\\\n[[span_]]\nplain\n[[/span]] \n\n+* Head 2"),
        "<h1><span>Head 1</span></h1><p>plain</p><h1><span>Head 2</span></h1>",
    );
    assert_eq!(
        render_wikidot("+* Head A\\\n[[a href=\"https://example.com\"]]\nbody\n[[/a]]"),
        "<h1><span>Head A<a href=\"https://example.com\"></a></span></h1><p><span>body<br /></span></p>",
    );
    assert_eq!(
        render_wikidot(
            ": t1 : d1 [[span_ class=\"s1\"]]y1[[/span]]\n[[a href=\"#w1\"]]\nbody\n[[/a]]"
        ),
        "<dl>\n<dt>t1</dt>\n<dd>d1 <span class=\"s1\">y1</span><a href=\"#w1\"></a></dd>\n</dl>\n<p><a href=\"#w1\">body<br /></a></p>",
    );
    assert_eq!(
        render_wikidot(
            "* li1 [[a_ href=\"#a1\"]]\n----\n~~~~\n[[/a]]\n: t1 : d1 [[span_ class=\"s1\"]]\n~~~~<\n----\n[[/span]]"
        ),
        "<ul>\n<li>li1 <a href=\"#a1\"></a><hr></li>\n</ul><div style=\"clear:both; height: 0px; font-size: 1px\"></div>: t1 : d1<div style=\"clear:left; height: 0px; font-size: 1px\"></div><hr>",
    );
}

#[test]
fn wikidot_refcorr351_spaced_empty_inline_families() {
    // REFCORR351 (live captures): list items, divs, format containers,
    // and headings whose bodies are spaced empty-inline allocations
    // keep the allocation in live; a separator after a vanished empty
    // owner at the start of a body is dropped when text follows.
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr351-h09",
            "> [[span]][[/span]] [[size 110%]][[/size]]\n\n----\n\n* [[span]][[/span]] [[size 110%]][[/size]]\n\n----\n\n: term : [[span]][[/span]] [[size 110%]][[/size]]\n\n----\n\n|| [[span]][[/span]] [[size 110%]][[/size]] ||\n\n----\n\n[[=]]\n[[span]][[/span]] [[size 110%]][[/size]]\n[[/=]]",
            "<blockquote><p></p></blockquote><hr><ul>\n<li></li>\n</ul><hr><dl>\n<dt>term</dt>\n<dd></dd>\n</dl>\n<hr><table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><hr><div style=\"text-align: center;\"><p></p></div>",
        ),
        (
            "refcorr351-i05",
            "* [[span]][[/span]] [[span]][[/span]]\n\n----\n\n# [[span]] [[/span]] [[span]] [[/span]]\n\n----\n\n* @@@@ @@@@\n\n----\n\n* [[size 110%]][[/size]] [[span class=\"v\"]][[/span]]\n\n----\n\n* @@@@ x [[span]][[/span]]",
            "<ul>\n<li></li>\n</ul><hr><ol>\n<li></li>\n</ol><hr><ul>\n<li></li>\n</ul><hr><ul>\n<li></li>\n</ul><hr><ul>\n<li>x</li>\n</ul>",
        ),
        (
            "refcorr351-i09",
            "[[note]]\n@@@@ @@@@\n[[/note]]\n\n----\n\n[[ul]]\n[[li]][[span]][[/span]] [[size 110%]][[/size]][[/li]]\n[[/ul]]\n\n----\n\n[[div_]]\n[[span]][[/span]] [[span]][[/span]]\n[[/div]]",
            "<div class=\"wiki-note\"><p></p></div><hr><ul>\n<li></li>\n</ul><hr><div> </div>",
        ),
        (
            "refcorr351-i10",
            "+ [[span]][[/span]] [[size 110%]][[/size]]\n\n----\n\n++ [[span class=\"v\"]][[/span]] @@@@\n\n----\n\n> @@@@ @@@@\n\n----\n\n> [[span]][[/span]] [[span]][[/span]]\n> next",
            "<h1 id=\"toc0\"><span> </span></h1><hr><h2 id=\"toc1\"><span> </span></h2><hr><blockquote><p></p></blockquote><hr><blockquote><p><br />\nnext</p></blockquote>",
        ),
        (
            "refcorr351-l11",
            "[[div_]]\n**[[span]][[/span]] [[size 107%]][[/size]]**\n[[/div]]\n\n----\n\n[[div]]\n + @@@@ [[span class=\"blue\"]][[/span]]\n[[/div]]\n\n----\n\n+* @<>@ @@@@\n++ [[span class=\"blue\"]][[/span]] [[size 107%]][[/size]]\n\n----\n\n[[$ q $]]",
            "<div><strong></strong></div><hr><div><p>+</p></div><hr><h1><span> </span></h1><h2 id=\"toc0\"><span> </span></h2><hr><p><span class=\"math-inline\">$q$</span></p>",
        ),
        (
            "refcorr351-k04",
            "**[[span]][[/span]] x**\n\n----\n\n__[[size 110%]][[/size]] x__\n\n----\n\n//@@@@ x//\n\n----\n\n##red|[[span]][[/span]] x##\n\n----\n\n[[a href=\"#p\"]][[span]][[/span]] x[[/a]]",
            "<p><strong>x</strong></p><hr><p><span style=\"text-decoration: underline;\">x</span></p><hr><p><em>x</em></p><hr><p><span style=\"color: red\">x</span></p><hr><p><a href=\"#p\">x</a></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(&render_wikidot(source), expected, "{id}");
    }
}

fn render_wikidot_lenient(source: &str) -> String {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

/// MQ2-1764 (frozen Queue 2 case data): a triple-link label consisting
/// only of a discarded control character is still an authored label in
/// the reference, so the link renders with empty text instead of
/// falling back to the page title. An absent or whitespace-only label
/// keeps the title fallback.
#[test]
fn wikidot_triple_link_control_only_label_renders_empty() {
    assert_eq!(
        render_wikidot_lenient("[[[component:chicago-spirit|\u{7}]]]"),
        "<p><a href=\"/component:chicago-spirit\"></a></p>",
    );
    assert_eq!(
        render_wikidot_lenient("[[[component:chicago-spirit|\u{7}x]]]"),
        "<p><a href=\"/component:chicago-spirit\">x</a></p>",
    );
}

/// MQ2-1353 (frozen Queue 2 case data): a formatting pair whose body
/// is only a discarded control character renders nothing in the
/// reference; the empty element is dropped, unlike a pair whose body
/// is a spaced empty-inline allocation (REFCORR351 l11), which stays.
/// Verified against live saved-page capture
/// https://sandbox-for-codex.wikidot.com/wpr-bh-c0pair-01
/// (`page_id=1470419231`, `revision_id=1549306125`, captured
/// 2026-12-29T17:33:38+09:00, archive
/// `LIVE-PROBE-C0-ONLY-PAIR-20261229.json`, matching
/// `wikidot-php-reference` `snapshot-237`); `test/bold/control-c0-only-pair/wikidot.html`
/// is re-pinned to this capture.
#[test]
fn wikidot_control_only_format_pairs_vanish() {
    assert_eq!(render_wikidot_lenient("//\u{8}//Zero.//"), "<p>Zero.//</p>");
    assert_eq!(render_wikidot_lenient("a**\u{8}**b"), "<p>ab</p>");
    assert_eq!(render_wikidot_lenient("__\u{8}__x"), "<p>x</p>");
    assert_eq!(render_wikidot_lenient("--\u{8}--x"), "<p>x</p>");
}

#[test]
fn wikidot_empty_raw_span_pops_inline_span_scope() {
    let cases = [
        (
            "s1_span_raw",
            "[[span class=\"x\"]]a\n\n@@@@\n\nb[[/span]]",
            "<p><span class=\"x\">a</span></p><p>b</p>",
        ),
        (
            "s1_size_raw",
            "[[size 125%]]a\n\n@@@@\n\nb[[/size]]",
            "<p><span style=\"font-size:125%;\">a</span></p><p>b</p>",
        ),
        (
            "s1_size_angle",
            "[[size 125%]]a\n\n@<>@\n\nb[[/size]]",
            "<p><span style=\"font-size:125%;\">a</span></p><p>b</p>",
        ),
        (
            "s1_size_strong_raw",
            "[[size 125%]]\n**a@@@@b**\n\nc\n[[/size]]",
            "<p><span style=\"font-size:125%;\"><br />\n<strong>ab</strong></span></p><p>c<br /></p>",
        ),
        (
            "s1_size_anchor_raw",
            "[[size 125%]][[a href=\"#x\"]]a\n\n@@@@\n\nb[[/a]][[/size]]",
            "<p><span style=\"font-size:125%;\"><a href=\"#x\">a</a></span></p><p><a href=\"#x\"></a></p><p><span style=\"font-size:125%;\">b</span></p>",
        ),
        (
            "s1_anchor_size_raw",
            "[[a href=\"#x\"]][[size 125%]]a\n\n@@@@\n\nb[[/size]][[/a]]",
            "<p><a href=\"#x\"><span style=\"font-size:125%;\">a</span></a></p><p><a href=\"#x\"></a></p><p><a href=\"#x\">b</a></p>",
        ),
        (
            "s1_size_div_raw",
            "[[div]]\n[[size 125%]]a\n\n@@@@\n\nb[[/size]]\n[[/div]]",
            "<div><p><span style=\"font-size:125%;\">a</span></p><p>b</p></div>",
        ),
        (
            "s1_size_cell_raw",
            "[[table]][[row]][[cell]]\n[[size 125%]]a\n\n@@@@\n\nb[[/size]]\n[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><p><span style=\"font-size:125%;\">a</span></p><p>b</p></td>\n</tr>\n</table>",
        ),
        (
            "s1_double_raw_in_size",
            "[[size 125%]]a\n\n@@@@\n\n@@@@\n\nb[[/size]]",
            "<p><span style=\"font-size:125%;\">a</span></p><p>b</p>",
        ),
        (
            "s1_neg_commas",
            "[[size 125%]]a\n\n,,,,\n\nb[[/size]]",
            "<p><span style=\"font-size:125%;\">a</span></p><p><span style=\"font-size:125%;\">b</span></p>",
        ),
        (
            "s1_neg_sup",
            "[[size 125%]]a\n\n^^^^\n\nb[[/size]]",
            "<p><span style=\"font-size:125%;\">a</span></p><p><span style=\"font-size:125%;\">b</span></p>",
        ),
        (
            "s1_neg_tt",
            "[[size 125%]]a\n\n{{}}\n\nb[[/size]]",
            "<p><span style=\"font-size:125%;\">a</span></p><p><span style=\"font-size:125%;\">b</span></p>",
        ),
        (
            "s1_neg_only_raw",
            "[[size 125%]]\n@@@@\n[[/size]]",
            "<p><span style=\"font-size:125%;\"><br />\n<br /></span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), expected, "{id}");
    }
}

#[test]
fn wikidot_sync_chain_for_div_header_and_cell_local() {
    let cases = [
        (
            "s2_cell_size_color",
            "[[table]][[row]][[cell]]\n[[size large]][[=image https://example.com/a.png]]\n= ##red|line 1##\n= ##red|line 2##[[/size]]\n[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><div class=\"image-container aligncenter\"><span style=\"font-size:large;\"><img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\"></span></div><p style=\"text-align: center;\"><span style=\"font-size:large;\"><span style=\"color: red\">line 1</span></span></p><p style=\"text-align: center;\"><span style=\"color: red\">line 2</span></p></td>\n</tr>\n</table>",
        ),
        (
            "s2_cell_size_color_noimg",
            "[[table]][[row]][[cell]]\n[[size large]]\n= ##red|line 1##\n= ##red|line 2##[[/size]]\n[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><span style=\"font-size:large;\">\n</span><p style=\"text-align: center;\"><span style=\"font-size:large;\"><span style=\"color: red\">line 1</span></span></p><p style=\"text-align: center;\"><span style=\"color: red\">line 2</span></p></td>\n</tr>\n</table>",
        ),
        (
            "s3_nested_span_eqimg",
            "[[span style=\"color:red\"]]\n[[span class=\"inner\"]][[=image https://example.com/a.png]][[/span]]\n[[/span]]",
            "<p><span style=\"color:red\"><br /></span></p><div class=\"image-container aligncenter\"><span style=\"color:red\"><img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\"></span></div><p><br /></p>",
        ),
        (
            "s3_nested_span_div_img",
            "[[span style=\"color:red\"]]\n[[div]]\n[[image https://example.com/a.png]]\n[[/div]]\n[[/span]]",
            "<div><span style=\"color:red\"><img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\"></span></div><span style=\"color:red\"><br /></span>",
        ),
        (
            "s3_size_raw_fimage",
            "[[size large]]\na\n@@ @@\n\n[[f=image https://example.com/a.png]]\n\n**b**[[/size]]",
            "<p><span style=\"font-size:large;\"><br />\na<br />\n<span style=\"white-space: pre-wrap;\">&#32;</span></span></p><div class=\"image-container\"><img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\"></div><p><strong>b</strong></p>",
        ),
        (
            "s4_size_color_h",
            "[[size 180%]]\n##b01|warn##\n+ ##b01|5##[[/size]]",
            "<p><span style=\"font-size:180%;\"><br />\n<span style=\"color: #b01\">warn</span></span></p><h1 id=\"toc0\"><span><span style=\"color: #b01\">5</span></span></h1>",
        ),
        (
            "s4_size_color_plain_h",
            "[[size 180%]]\n##b01|warn##\n+ 5[[/size]]",
            "<p><span style=\"font-size:180%;\"><br />\n<span style=\"color: #b01\">warn</span></span></p><h1 id=\"toc0\"><span>5</span></h1>",
        ),
        (
            "s4_h_no_color",
            "[[size 180%]]\nwarn\n+ 5[[/size]]",
            "<p><span style=\"font-size:180%;\"><br />\nwarn</span></p><h1 id=\"toc0\"><span style=\"font-size:180%;\"><span>5</span></span></h1>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), expected, "{id}");
    }
    assert_eq!(
        render_wikidot_lenient(
            "[[div]]\n[[ul]]\n[[li]]\nx\n[[size 90%]]\n\n[[size 90%]]\n+ h[[/div]\n[[/size]]\n[[/size]]\n[[/li]]\n[[/ul]]\n[[/div]]",
        ),
        "<div><ul>\n<li>x<br />\n<span style=\"font-size:90%;\"><br />\n<br /></span><h1 id=\"toc0\"><span style=\"font-size:90%;\"><span>h[[/div]</span></span></h1>\n<p><br />\n<br /></p>\n</li>\n</ul></div>",
        "s4_li_nested_size_heading",
    );
}

#[test]
fn wikidot_drops_empty_raw_paragraphs_in_quote_and_cell_and_resets_raw_pair() {
    let cases = [
        (
            "p3_q_list_raw",
            "> * a\n> @@@@\n> * b",
            "<blockquote><ul>\n<li>a</li>\n</ul><ul>\n<li>b</li>\n</ul></blockquote>",
        ),
        (
            "p3_nested_q_raw",
            ">> a\n>> @@@@\n>> b\n> @@@@",
            "<blockquote><blockquote><p>a<br />\n<br />\nb</p></blockquote></blockquote>",
        ),
        (
            "p3_q_raw_img",
            "> @@@@\n> [[=image https://example.com/a.png]]\n> hi",
            "<blockquote><div class=\"image-container aligncenter\"><img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\"></div><p>hi</p></blockquote>",
        ),
        (
            "p3_q_center_raw",
            "> = a\n> @@@@\n> = b",
            "<blockquote><p style=\"text-align: center;\">a</p><p style=\"text-align: center;\">b</p></blockquote>",
        ),
        (
            "p3_cell_raw",
            "[[table]][[row]][[cell]]\na\n\n@@@@\n\nb\n[[/cell]][[/row]][[/table]]",
            "<table>\n<tr>\n<td><p>a</p><p>b</p></td>\n</tr>\n</table>",
        ),
        (
            "p3_div_double_raw",
            "[[div]]\na\n[[/div]]\n@@@@ @@@@\n[[div]]\nb\n[[/div]]",
            "<div><p>a</p></div><br />\n<div><p>b</p></div>",
        ),
        (
            "p3_neg_p_double_raw",
            "a\n\n@@@@ @@@@\n\nb",
            "<p>a</p><p></p><p>b</p>",
        ),
        (
            "p3_neg_q_double_raw",
            "> @@@@ @@@@",
            "<blockquote><p></p></blockquote>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), expected, "{id}");
    }
}
