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
    assert!(errors.is_empty(), "{errors:?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn render_wikijump(source: &str) -> String {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn render_wikidot_allowing_errors(source: &str) -> String {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_block_boundary_breaks() {
    assert_eq!(
        render_wikidot("[[=]]\n+ h\n[[/=]]\n\n a"),
        "<div style=\"text-align: center;\"><h1 id=\"toc0\"><span>h</span></h1></div><p>a</p>",
    );
    assert_eq!(
        render_wikidot("[[=]]\n+ h\n[[/=]]\n\na"),
        "<div style=\"text-align: center;\"><h1 id=\"toc0\"><span>h</span></h1></div><p>a</p>",
    );
    assert_eq!(
        render_wikidot(
            "> [[div]]\n> [[image a.png link=\"x\"]]\n> [[div]]\n> c\n> [[/div]]\n> [[/div]]"
        ),
        "<blockquote><div><a href=\"/x\"><img src=\"/local--files/some-page/a.png\" alt=\"a.png\" class=\"image\"></a><div><p>c</p></div></div></blockquote>",
    );
    assert_eq!(
        render_wikidot("> [[div]]\n> x\n> [[div]]\n> c\n> [[/div]]\n> [[/div]]"),
        "<blockquote><div><p>x</p><div><p>c</p></div></div></blockquote>",
    );
    assert_eq!(
        render_wikidot("> a\n> [[div]]\n> c\n> [[/div]]"),
        "<blockquote><p>a</p><div><p>c</p></div></blockquote>",
    );
    assert_eq!(
        render_wikidot_allowing_errors("||[[div]]\n[[/div]]\n[[/div]]"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><br />\n[[/div]]",
    );
    assert_eq!(
        render_wikidot_allowing_errors("||a||\n[[/div]]"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n</tr>\n</table><p>[[/div]]</p>",
    );
    assert_eq!(
        render_wikidot_allowing_errors("||[[div]]\n[[/div]]\n\n[[/div]]"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table><p>[[/div]]</p>",
    );
}

#[test]
fn wikijump_inline_containers_split_at_paragraph_breaks() {
    for (source, expected) in [
        (
            "Para [[span]]A1 one\n\npara two B2[[/span]] C3",
            "<p>Para <span>A1 one</span></p><p><span>para two B2</span> C3</p>",
        ),
        (
            "Para [[span class=\"x\"]]A1 one\n\npara two B2[[/span]] C3",
            concat!(
                "<p>Para <span class=\"x\">A1 one</span></p>",
                "<p><span class=\"x\">para two B2</span> C3</p>",
            ),
        ),
        (
            "Para [[size 150%]]A1 one\n\npara two B2[[/size]] C3",
            concat!(
                "<p>Para <span style=\"font-size: 150%;\">A1 one</span></p>",
                "<p><span style=\"font-size: 150%;\">para two B2</span> C3</p>",
            ),
        ),
        (
            "Para [[b]]A1 one\n\npara two B2[[/b]] C3",
            "<p>Para <strong>A1 one</strong></p><p><strong>para two B2</strong> C3</p>",
        ),
        (
            "Para [[i]]A1 one\n\npara two B2[[/i]] C3",
            "<p>Para <em>A1 one</em></p><p><em>para two B2</em> C3</p>",
        ),
        (
            "[[span]]A\n\nB\n\nC[[/span]]",
            "<p><span>A</span></p><p><span>B</span></p><p><span>C</span></p>",
        ),
        (
            "[[span]]A [[span]]B\n\nC[[/span]] D[[/span]]",
            concat!(
                "<p><span>A <span>B</span></span></p>",
                "<p><span><span>C</span> D</span></p>",
            ),
        ),
        (
            "x [[span]]\n\nA[[/span]] y",
            "<p>x</p><p><span>A</span> y</p>",
        ),
        (
            "x [[span]]A\n\n[[/span]] y",
            "<p>x <span>A</span></p><p> y</p>",
        ),
        ("x [[span]]\n\n[[/span]] y", "<p>x</p><p> y</p>"),
        (
            "[[div]]Para [[span]]A1\n\nB2[[/span]] C3[[/div]]",
            "<div><p>Para <span>A1</span></p><p><span>B2</span> C3</p></div>",
        ),
    ] {
        assert_eq!(render_wikijump(source), expected, "{source}");
    }

    assert_eq!(
        render_wikijump("Para [[span]]A1 one\npara two B2[[/span]] C3"),
        "<p>Para <span>A1 one<br>para two B2</span> C3</p>",
    );
}

#[test]
fn empty_quote_control_does_not_leave_a_line_break() {
    assert_eq!(render_wikidot("a\n>b"), "<p>a</p>");
}

#[test]
fn wikidot_nbsp_only_line_stays_in_its_surrounding_paragraph() {
    assert_eq!(
        render_wikidot("Alpha\n\u{00a0}\nBeta"),
        "<p>Alpha<br />\n&nbsp;<br />\nBeta</p>",
    );
}

#[test]
fn wikidot_html_block_starts_a_new_paragraph() {
    assert_eq!(
        render_wikidot(
            "before\n[[html]]\n<b>first</b>\n[[/html]]\nmiddle\n[[html]]\n<b>second</b>\n[[/html]]\nafter",
        ),
        concat!(
            "<p>before</p>",
            "<p><iframe src=\"/some-page/html/0584ea04273c626d8ea0a38a1d5f08634ccb0c16-1060131486549624153\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe><br />\n",
            "middle</p>",
            "<p><iframe src=\"/some-page/html/ddc4c61b41193eeafef01bebd3092268bb7cfb97-389445466868732322\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe><br />\n",
            "after</p>",
        ),
    );
}

#[test]
fn discarded_controls_are_invisible_without_losing_physical_line_occupancy() {
    assert_eq!(render_wikidot("\0\t \t\t\nΩ"), "<p><br />\nΩ</p>",);
    assert_eq!(
        render_wikidot("\u{0007}\talpha \u{000b} beta"),
        "<p>alpha beta</p>",
    );
}

#[test]
fn discarded_control_remains_a_structural_syntax_barrier() {
    assert_eq!(render_wikidot("\0> quote"), "<p>&gt; quote</p>",);
}

#[test]
fn discarded_control_does_not_preserve_leading_line_whitespace() {
    assert_eq!(
        render_wikidot("a\r\u{0001}\t\u{fffd}\0b"),
        "<p>a<br />\nb</p>",
    );
}

#[test]
fn wikidot_preserves_an_underscore_at_the_start_of_a_line() {
    assert_eq!(render_wikidot("_\na"), "<p>_<br />\na</p>");
    assert_eq!(render_wikidot(" _\na"), "<p><br />\na</p>");
}

#[test]
fn wikidot_terminal_spaced_underscore_emits_two_line_breaks() {
    assert_eq!(render_wikidot("a\\ _"), "\n\na\\<br />\n<br />\n");
}

#[test]
fn wikidot_terminal_backslash_becomes_an_unwrapped_line_break() {
    assert_eq!(render_wikidot("\\"), "");
    assert_eq!(render_wikidot("alpha\\"), "\n\nalpha<br />\n");
    assert_eq!(
        render_wikidot("first\nsecond\\"),
        "\n\nfirst<br />\nsecond<br />\n",
    );
    assert_eq!(
        render_wikidot("paragraph\n\nlast\\"),
        "<p>paragraph</p>\nlast<br />\n",
    );
    assert_eq!(render_wikidot("a\u{fffd}\\"), "\n\na1");
}

#[test]
fn wikidot_comment_only_line_does_not_leave_a_line_break() {
    assert_eq!(
        render_wikidot("alpha\n[!-- hidden --]\nomega"),
        "<p>alpha<br />\nomega</p>",
    );
    assert_eq!(
        render_wikidot("alpha\n[!-- hidden --]\n\nomega"),
        "<p>alpha</p><p>omega</p>",
    );
    assert_eq!(
        render_wikidot("alpha\n[!-- hidden --] visible\nomega"),
        "<p>alpha visible<br />\nomega</p>",
    );
    assert_eq!(
        render_wikidot("before [!-- hidden --] after"),
        "<p>before after</p>",
    );
    assert_eq!(
        render_wikidot(
            "[!-- --]OMEGA_TRUE[!-- --]\n[!-- OMEGA_FALSE[!-- --]\n[!-- 2 OMEGA_COMMENT --]\nOMEGA_AFTER",
        ),
        "<p>OMEGA_TRUE<br />\nOMEGA_AFTER</p>",
    );
    assert_eq!(
        render_wikidot("before\n\n[!-- --]\nbranch body\n[!----]\n\n\nmiddle"),
        "<p>before</p><p>branch body</p><p>middle</p>",
    );
}

#[test]
fn wikidot_comment_after_advanced_list_preserves_the_list_break() {
    assert_eq!(
        render_wikidot(
            "[[ol]][[li]]before[[/li]][[/ol]]\n\n[!-- hidden --]\n[[ul]][[li]]after[[/li]][[/ul]]",
        ),
        "<ol>\n<li>before</li>\n</ol><br />\n<ul>\n<li>after</li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_aligned_image_paragraph_break_keeps_newline_before_bare_run() {
    assert_eq!(
        render_wikidot(
            "FLOAT RIGHT [[f>image landscape.jpg]]\n\nEXTERNAL [[image https://example.com/some-image.webp]]",
        ),
        concat!(
            "<p>FLOAT RIGHT</p>",
            "<div class=\"image-container floatright\">",
            "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
            "</div>",
            "\nEXTERNAL ",
            "<img src=\"https://example.com/some-image.webp\" alt=\"some-image.webp\" class=\"image\">",
        ),
    );

    assert_eq!(
        render_wikidot("[[f>image landscape.jpg]]\n\nplain"),
        concat!(
            "<div class=\"image-container floatright\">",
            "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
            "</div>",
            "<p>plain</p>",
        ),
    );

    assert_eq!(
        render_wikidot(
            "[[f>image landscape.jpg]]\nEXTERNAL [[image https://example.com/some-image.webp]]",
        ),
        concat!(
            "<div class=\"image-container floatright\">",
            "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
            "</div>",
            "EXTERNAL ",
            "<img src=\"https://example.com/some-image.webp\" alt=\"some-image.webp\" class=\"image\">",
        ),
    );

    assert_eq!(
        render_wikidot("[[f>image landscape.jpg]]\n\n"),
        concat!(
            "<div class=\"image-container floatright\">",
            "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
            "</div>",
        ),
    );
}

#[test]
fn line_after_block_is_unwrapped_only_in_wikidot_layout() {
    let page_info = dummy_page_info();
    let input = "[[div]]\nblock\n[[/div]]\nafter";
    let render = |layout| {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let tokenization = ftml::tokenize(input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{layout:?}: {errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let wikidot = render(Layout::Wikidot);
    let wikijump = render(Layout::Wikijump);
    assert!(wikidot.contains("</div><br />\nafter"), "{wikidot}");
    assert!(!wikidot.contains("<p>after</p>"), "{wikidot}");
    assert!(wikijump.contains("</div><p>after</p>"), "{wikijump}");
}

#[test]
fn wikidot_explicit_list_single_newline_before_tabview_omits_break() {
    let single_nl = render_wikidot(
        "[[ul]][[li]]x[[/li]][[/ul]]\n[[tabview]][[tab A]]hi[[/tab]][[/tabview]]",
    );
    assert!(
        single_nl.starts_with("<ul>\n<li>x</li>\n</ul><div id=\"wiki-tabview-"),
        "{single_nl}",
    );

    let blank_nl = render_wikidot(
        "[[ul]][[li]]x[[/li]][[/ul]]\n\n[[tabview]][[tab A]]hi[[/tab]][[/tabview]]",
    );
    assert!(
        blank_nl.starts_with("<ul>\n<li>x</li>\n</ul><br />\n<div id=\"wiki-tabview-"),
        "{blank_nl}",
    );
}

#[test]
fn wikidot_explicit_list_blank_line_before_div_omits_break() {
    assert_eq!(
        render_wikidot(
            "[[ul]][[li]]x[[/li]][[/ul]]\n\n[[div class=\"d\"]]\nhi\n[[/div]]",
        ),
        "<ul>\n<li>x</li>\n</ul><div class=\"d\"><p>hi</p></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[ol]][[li]]x[[/li]][[/ol]]\n\n[[div class=\"d\"]]\nhi\n[[/div]]",
        ),
        "<ol>\n<li>x</li>\n</ol><div class=\"d\"><p>hi</p></div>",
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]x[[/li]][[/ul]]\n[[div class=\"d\"]]\nhi\n[[/div]]",),
        "<ul>\n<li>x</li>\n</ul><br />\n<div class=\"d\"><p>hi</p></div>",
    );
}

#[test]
fn wikidot_explicit_list_blank_line_before_definition_list_keeps_break() {
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n\n: term : def"),
        "<ul>\n<li>b</li>\n</ul><br />\n<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n\n: term : def\n\n[[ul]]\n[[li]]c[[/li]]\n[[/ul]]\n\n|| cell ||",
        ),
        concat!(
            "<ul>\n<li>b</li>\n</ul><br />\n",
            "<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
            "<ul>\n<li>c</li>\n</ul><br />\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>cell</td>\n</tr>\n</table>",
        ),
    );
    assert_eq!(
        render_wikidot(
            "[[ol]]\n[[li]]b[[/li]]\n[[/ol]]\n\n: term : def\n\n[[ol]]\n[[li]]c[[/li]]\n[[/ol]]\n\n|| cell ||",
        ),
        concat!(
            "<ol>\n<li>b</li>\n</ol><br />\n",
            "<dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\n",
            "<ol>\n<li>c</li>\n</ol><br />\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>cell</td>\n</tr>\n</table>",
        ),
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]b[[/li]]\n[[/ul]]\n: term : def"),
        "<ul>\n<li>b</li>\n</ul>\n: term : def",
    );
}

/// REFCORR204 (#473): preceding prose before a scored explicit list
/// (`[[ul_]]`/`[[ol_]]`) wraps in `<p>...</p>` when trailing prose joins
/// after the close, while staying bare at EOF or before block rules (`----`).
#[test]
fn wikidot_refcorr204_scored_explicit_list_lead_prose_parity() {
    let cases = [
        (
            "rc204-473-witness",
            "Before\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nAfter",
            "<p>Before</p><ul>\n<li>a</li>\n</ul>\nAfter",
        ),
        (
            "rc204-473-var-ol",
            "Before\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n\nAfter",
            "<p>Before</p><ol>\n<li>a</li>\n</ol>\nAfter",
        ),
        (
            "rc204-473-var-scored-li-literal",
            "Before\n\n[[ul_]]\n[[li_]]a[[/li]]\n[[/ul]]\n\nAfter",
            "<p>Before</p><ul>\n<li style=\"list-style: none\">[[li_]]a[[/li]]</li>\n</ul>\nAfter",
        ),
        (
            "rc204-473-var-single-nl-after",
            "Before\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\nAfter",
            "<p>Before</p><ul>\n<li>a</li>\n</ul>\nAfter",
        ),
        (
            "rc204-473-var-single-nl-before",
            "Before\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nAfter",
            "<p>Before</p><ul>\n<li>a</li>\n</ul>\nAfter",
        ),
        (
            "rc204-473-var-trailing-spaces",
            "Before   \n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nAfter",
            "<p>Before</p><ul>\n<li>a</li>\n</ul>\nAfter",
        ),
        (
            "rc204-473-ctrl-after-horiz",
            "Before\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n----",
            "Before<ul>\n<li>a</li>\n</ul><hr>",
        ),
        (
            "rc204-473-ctrl-eof",
            "Before\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
            "Before<ul>\n<li>a</li>\n</ul>",
        ),
        (
            "rc204-473-ctrl-unscored",
            "Before\n\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nAfter",
            "<p>Before</p><ul>\n<li>a</li>\n</ul><br />\nAfter",
        ),
    ];
    for (case_id, input, expected) in cases {
        let actual = if case_id == "rc204-473-var-scored-li-literal" {
            render_wikidot_allowing_errors(input)
        } else {
            render_wikidot(input)
        };
        assert_eq!(actual, expected, "case {case_id}");
    }
}

#[test]
fn wikidot_scored_explicit_list_keeps_blank_line_prose_bare() {
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter-ul"),
        "<ul>\n<li>a</li>\n</ul>\nafter-ul",
    );
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter-ul\n\n[[ol_]]\n[[li]]1[[/li]]\n[[/ol]]\n\n[[ol_]]\n[[li]]2[[/li]]\n[[/ol]]",
        ),
        "<ul>\n<li>a</li>\n</ul>\nafter-ul<ol>\n<li>1</li>\n</ol><ol>\n<li>2</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nafter-ul"),
        "<ul>\n<li>a</li>\n</ul><br />\nafter-ul",
    );
}

#[test]
fn wikidot_scored_explicit_list_leaves_single_newline_root_lead_bare() {
    assert_eq!(
        render_wikidot("lead\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]"),
        "lead<ol>\n<li>a</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot(
            "lead\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\n[[div]]\n[[ul_]]\n[[li]]b[[/li]]\n[[/ul]]\n[[/div]]",
        ),
        "lead<ul>\n<li>a</li>\n</ul><div><ul>\n<li>b</li>\n</ul></div>",
    );
    assert_eq!(
        render_wikidot("lead\n\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]"),
        "lead<ul>\n<li>a</li>\n</ul>",
    );
    // The unscored newline lead dissolves at page root, per the
    // refcorr352-v05 live capture (plain lead, [[ul]], EOF).
    assert_eq!(
        render_wikidot("lead\n[[ul]]\n[[li]]a[[/li]]\n[[/ul]]"),
        "lead<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_explicit_list_lead_stays_wrapped_when_list_is_not_tight() {
    // A blank line inside an item splits the list's run: the lead keeps
    // its paragraph before a block follower (refcorr361-cv06 live shape).
    assert_eq!(
        render_wikidot(
            "lead\n[[ol]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n[[div]]\nD\n[[/div]]"
        ),
        "<p>lead<br /></p><ol>\n<li>ab</li>\n</ol><br />\n<div><p>D</p></div>",
    );
    // A block after item text (blockquote here) keeps the lead wrapped
    // even with a preceding paragraph and a heading follower
    // (refcorr361-cw24 live shape).
    assert_eq!(
        render_wikidot("First\n\nA\n[[ul]]\n[[li]]x\n> q[[/li]]\n[[/ul]]\n+ H"),
        "<p>First</p><p>A<br /></p><ul>\n<li>x<blockquote>q</blockquote></li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    // An item that starts with a block leaves the lead bare.
    assert_eq!(
        render_wikidot("A\n[[ul]]\n[[li]][[div]]\nD\n[[/div]][[/li]]\n[[/ul]]\n+ H"),
        "A<br />\n<ul>\n<li><div><p>D</p></div></li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    // Div, note, heading, code, collapsible, rule, and align blocks
    // after item text all keep the lead wrapped.
    assert_eq!(
        render_wikidot("A\n[[ul]]\n[[li]]x\n[[div]]\nD\n[[/div]][[/li]]\n[[/ul]]\n+ H"),
        "<p>A<br /></p><ul>\n<li>x<div><p>D</p></div></li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    assert_eq!(
        render_wikidot("A\n[[ul]]\n[[li]]x\n[[note]]\nN\n[[/note]][[/li]]\n[[/ul]]\n+ H"),
        "<p>A<br /></p><ul>\n<li>x<div class=\"wiki-note\"><p>N</p></div></li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    assert_eq!(
        render_wikidot("A\n[[ul]]\n[[li]]x\n+ IH[[/li]]\n[[/ul]]\n+ H"),
        "<p>A<br /></p><ul>\n<li>x<h1 id=\"toc0\"><span>IH</span></h1></li>\n</ul><br />\n<h1 id=\"toc1\"><span>H</span></h1>",
    );
    assert_eq!(
        render_wikidot(
            "A\n[[ul]]\n[[li]]a\n[[code]]\nx\n[[/code]]\nb[[/li]]\n[[/ul]]\n+ H"
        ),
        "<p>A<br /></p><ul>\n<li>a<div class=\"code\">\n<pre><code>x</code></pre></div><br />\nb</li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    assert!(
        render_wikidot(
            "A\n[[ul]]\n[[li]]x[[collapsible]]\nC\n[[/collapsible]][[/li]]\n[[/ul]]\n+ H"
        )
        .starts_with("<p>A<br /></p><ul>"),
    );
    assert_eq!(
        render_wikidot("A\n[[ul]]\n[[li]]x\n----\n[[/li]]\n[[/ul]]\n+ H"),
        "<p>A<br /></p><ul>\n<li>x<hr></li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    assert_eq!(
        render_wikidot("A\n[[ul]]\n[[li]]x\n[[=]]\ny\n[[/=]]\n[[/li]]\n[[/ul]]\n+ H"),
        "<p>A<br /></p><ul>\n<li>x<br />\n<div style=\"text-align: center;\"><p>y</p></div><br /></li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    // A block reached through an anchor or a nested list counts too.
    assert_eq!(
        render_wikidot(
            "A\n[[ul]]\n[[li]]x[[a]]\n[[div]]\nD\n[[/div]][[/a]][[/li]]\n[[/ul]]\n+ H"
        ),
        "<p>A<br /></p><ul>\n<li>x<a href=\"\"></a><div><p>D</p></div></li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    assert_eq!(
        render_wikidot(
            "A\n[[ul]]\n[[li]]x\n[[ul]]\n[[li]]y\n> q[[/li]]\n[[/ul]]\n[[/li]]\n[[/ul]]\n+ H"
        ),
        "<p>A<br /></p><ul>\n<li>x<br />\n\n<ul>\n<li>y<blockquote>q</blockquote></li>\n</ul>\n</li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    // A loose table inside an item dissolves the lead; a table
    // shielded by the [[=]] align wrapper keeps it (refcorr352-ac04
    // live capture).
    assert_eq!(
        render_wikidot(
            "A\n[[ul]]\n[[li]]\n[[span]]\n|| x ||\n[[/span]]\n[[/li]]\n[[/ul]]\n+ H"
        ),
        "A<br />\n<ul>\n<li><span><br /></span><table class=\"wiki-content-table\">\n<tr>\n<td>x</td>\n</tr>\n</table><br /></li>\n</ul><br />\n<h1 id=\"toc0\"><span>H</span></h1>",
    );
    assert_eq!(
        render_wikidot(
            "start\n[[ul]][[li]]\n[[=]]\n|| header ||\n|| data ||\n[[/=]]\n[[/li]][[/ul]]"
        ),
        "<p>start<br /></p><ul>\n<li><div style=\"text-align: center;\"><table class=\"wiki-content-table\">\n<tr>\n<td>header</td>\n</tr>\n<tr>\n<td>data</td>\n</tr>\n</table></div><br /></li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_scored_explicit_list_unwraps_rejected_table_blank_line_lead() {
    assert_eq!(
        render_wikidot_allowing_errors(
            "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]  \n\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]<ul>\n<li>x</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot_allowing_errors(
            "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]  \n\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]<ol>\n<li>x</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot_allowing_errors(
            "[[table]]\n[[row]][[cell]]lead[[/row]]\n[[/table]]  \n\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]",
        ),
        "<p>[[table]]<br />\n[[row]][[cell]]lead[[/row]]<br />\n[[/table]]</p><ul>\n<li>x</li>\n</ul><br />\n",
    );
    // Live-verified REFCORR256 #695 (superseding synthetic #295 control):
    // scored `[[ul_]]` after plain prose in a table cell omits `<br />`.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\nlead\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "<table>\n<tr>\n<td>lead<ul>\n<li>x</li>\n</ul></td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_scored_explicit_list_after_blank_size_opener_does_not_emit_leading_paragraph()
{
    assert_eq!(
        render_wikidot_allowing_errors(
            "[[size 120%]]\n\n[[ol_]]\n[[li]] \ny\n\n[[li]]a[[/li]]\n[[/ol]] [[/size]]",
        ),
        "<ol>\n<li><span style=\"font-size:120%;\"><br />\ny<br />\n<br /></span>\n<p><span style=\"font-size:120%;\">[[li]]a</span></p>\n</li>\n</ol>",
    );
    assert_eq!(
        render_wikidot(
            "[[size 120%]]\n\n[[ol_]]\n[[li]] \ny\n\na[[/li]]\n[[/ol]] [[/size]]",
        ),
        "<ol>\n<li><span style=\"font-size:120%;\"><br />\ny<br />\n<br /></span>\n<p><span style=\"font-size:120%;\">a</span></p>\n</li>\n</ol>",
    );
}

#[test]
fn wikidot_underscore_break_after_blank_line_before_heading_emits_two_breaks() {
    let root_notoc = render_wikidot("START\n\n _\n+* H1HEAD\n\nEND");
    assert_eq!(
        root_notoc,
        "<p>START</p><br />\n<br />\n<h1><span>H1HEAD</span></h1><p>END</p>",
    );

    let root_toc = render_wikidot("START\n\n _\n+ H2HEAD\n\nEND");
    assert_eq!(
        root_toc,
        "<p>START</p><br />\n<br />\n<h1 id=\"toc0\"><span>H2HEAD</span></h1><p>END</p>",
    );
}

#[test]
fn wikidot_center_and_list_collapsible_blank_line_wraps_following_paragraph() {
    let center_empty = render_wikidot("= [[collapsible]][[/collapsible]]\n\nAFTER");
    assert!(
        center_empty.ends_with("</div></div></div><p>AFTER</p>"),
        "{center_empty}",
    );

    let center_nonempty = render_wikidot("= [[collapsible]]x[[/collapsible]]\n\nAFTER");
    assert!(
        center_nonempty.ends_with("</div></div></div><p>AFTER</p>"),
        "{center_nonempty}",
    );

    let center_tail =
        render_wikidot("= lead [[collapsible]]x[[/collapsible]] tail\n\nAFTER");
    assert!(
        center_tail.ends_with("</div></div></div>\ntail<p>AFTER</p>"),
        "{center_tail}",
    );

    let bullet_collapsible = render_wikidot("* [[collapsible]][[/collapsible]]\n\nAFTER");
    assert!(
        bullet_collapsible.ends_with("</li>\n</ul><p>AFTER</p>"),
        "{bullet_collapsible}",
    );

    let ordered_collapsible =
        render_wikidot("# [[collapsible]]x[[/collapsible]]\n\nAFTER");
    assert!(
        ordered_collapsible.ends_with("<p>x</p><p>AFTER</p>"),
        "{ordered_collapsible}",
    );
}

#[test]
fn wikidot_refcorr198_math_and_standalone_block_lead_parity() {
    for (name, source, expected, allow_errors) in [
        (
            "i451-witness",
            "[[math]]\na\n[[/math]]\nAfter\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a \\end{equation}</div>After<span>b</span><span class=\"equation-number\">(2)</span>\n<div class=\"math-equation\" id=\"equation-2\">\\begin{equation} c \\end{equation}</div>",
            false,
        ),
        (
            "i451-var-single-math",
            "After\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]",
            "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
            false,
        ),
        (
            "i451-var-math-align",
            "After\n[[span_]]b[[/span]]\n[[math type=\"align\"]]\nx = y\n[[/math]]",
            "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{align} x = y \\end{align}</div>",
            false,
        ),
        (
            "i451-var-math-blank-line",
            "After\n[[span_]]b[[/span]]\n\n[[math]]\nc\n[[/math]]",
            "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
            false,
        ),
        (
            "i451-var-code",
            "After\n[[span_]]b[[/span]]\n[[code type=\"php\"]]\necho 1;\n[[/code]]",
            "After<span>b</span><div class=\"code\">\n<div class=\"hl-main\">\n<pre><span class=\"hl-code\">echo 1;</span></pre></div>\n</div>",
            false,
        ),
        (
            "i451-var-horiz",
            "After\n[[span_]]b[[/span]]\n----",
            "After<span>b</span><hr>",
            false,
        ),
        (
            "i451-var-clearfloat",
            "After\n[[span_]]b[[/span]]\n~~~~",
            "After<span>b</span><div style=\"clear:both; height: 0px; font-size: 1px\"></div>",
            false,
        ),
        (
            "i451-var-trailing-prose",
            "After\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]\n[[span_]]d[[/span]]\nTail",
            "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div><span>d</span>Tail",
            false,
        ),
        (
            "i451-ctrl-plain-prose-math",
            "After\n[[math]]\nc\n[[/math]]",
            "<p>After</p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
            false,
        ),
        (
            "i451-ctrl-unscored-span-math",
            "After\n[[span]]b[[/span]]\n[[math]]\nc\n[[/math]]",
            "<p>After<br />\n<span>b</span></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
            false,
        ),
        (
            "i451-ctrl-divalign",
            "After\n[[span_]]b[[/span]]\n[[=]]\nc\n[[/=]]",
            "<p>After<span>b</span>[[=]]<br />\nc<br />\n[[/=]]</p>",
            true,
        ),
        (
            "i451-var-empty-scored-span-math",
            "[[span_]][[/span]]\n[[math]]\nc\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
            false,
        ),
    ] {
        let actual = if allow_errors {
            render_wikidot_allowing_errors(source)
        } else {
            render_wikidot(source)
        };
        assert_eq!(actual, expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr288_and_refcorr293_cross_blockquote_anchor_parity() {
    let cases = [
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
            "rc288-06",
            "> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]",
            "<blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a><blockquote>x3</blockquote></blockquote>",
        ),
        (
            "rc288-07",
            "> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]\n> tail",
            "<blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a><blockquote>x3</blockquote><p>tail</p></blockquote>",
        ),
        (
            "rc288-08",
            ">> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n> x3[[/a]]",
            "<blockquote><blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a></blockquote><a href=\"/a7b\">x3</a></blockquote>",
        ),
        (
            "rc288-09",
            "> [[a href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]",
            "<blockquote><p><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a></p><blockquote><a href=\"/a7b\">x3</a></blockquote></blockquote>",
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
            "rc293-05",
            "[[div]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/div]]",
            "<p>[[div]]<a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote><p>[[/div]]</p>",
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
    ];
    for (name, src, expected) in cases {
        assert_eq!(render_wikidot_allowing_errors(src), expected, "{name}");
    }
    let rc293_04 = render_wikidot_allowing_errors(
        "[[collapsible show=\"S\" hide=\"H\"]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/collapsible]]",
    );
    assert!(
        rc293_04.contains(
            "<p><a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote>"
        ),
        "rc293-04: {rc293_04}"
    );
}

#[test]
fn wikidot_refcorr300_and_refcorr301_blockquote_scored_anchor_joins() {
    let cases = [
        (
            "rc300-01",
            "> : t : [[a_ href=\"/u\"]]k[[/a]]\n> n",
            "<blockquote><dl>\n<dt>t</dt>\n<dd><a href=\"/u\">k</a>n</dd>\n</dl>\n</blockquote>",
        ),
        (
            "rc300-03",
            "> * a [[a_ href=\"/u\"]]k[[/a]]\n> n\n>\n> * b",
            "<blockquote><ul>\n<li>a <a href=\"/u\">k</a>n</li>\n<li>b</li>\n</ul></blockquote>",
        ),
        (
            "rc300-11",
            "> [[note]]\n> [[a_ href=\"/u\"]]k[[/a]]\n> [[/note]]",
            "<blockquote><p>[[note]]<a href=\"/u\">k</a>[[/note]]</p></blockquote>",
        ),
        (
            "rc301-02",
            "> [[div_]]\n> [[a_ href=\"/u\"]]k[[/a]]\n> [[/div]]\n> [[a_ href=\"/u\"]]a[[/a]]",
            "<blockquote>[[div_]]<a href=\"/u\">k</a>[[/div]]<a href=\"/u\">a</a></blockquote>",
        ),
        (
            "rc301-08",
            "> [[div]]\n> b\n>\n> [[a_ href=\"/u\"]]k[[/a]]\n> [[/div]]",
            "<blockquote><div><p>b<a href=\"/u\">k</a></p></div></blockquote>",
        ),
        (
            "rc301-14",
            "> p\n> [[a_ href=\"/u\"]]k[[/a]]\n> * i",
            "<blockquote><p>p<a href=\"/u\">k</a>* i</p></blockquote>",
        ),
    ];
    for (name, src, expected) in cases {
        assert_eq!(render_wikidot_allowing_errors(src), expected, "{name}");
    }
}

#[test]
fn wikidot_empty_raw_and_angle_raw_pair_paragraphs() {
    assert_eq!(
        render_wikidot_allowing_errors("@@@@ @<>@\n\n@<>@ @<>@\n\n@@@@ [!-- c --] @@@@"),
        "<p></p><p></p><p></p>"
    );
}

#[test]
fn wikidot_note_scored_ol_with_pipe_table_keeps_lead_paragraph() {
    let html = render_wikidot_allowing_errors(
        "[[note]]\nleadtxt\n[[ol_]][[li]]||a||b||\n[[/li]][[/ol]]\n[[/note]]",
    );
    assert!(
        html.contains("<p>leadtxt</p>"),
        "leadtxt should stay in <p>: {html:?}"
    );
}

#[test]
fn wikidot_unscored_ul_followed_by_block_dissolves_plain_lead() {
    let html = render_wikidot_allowing_errors(
        "lead\n[[ul]][[li]]a[[/li]][[/ul]]\n[[div]]\ntail\n[[/div]]",
    );
    assert!(
        !html.contains("<p>lead"),
        "lead before [[ul]] + [[div]] should dissolve: {html:?}"
    );
}

#[test]
fn wikidot_unscored_explicit_list_with_internal_blank_line_at_eof_keeps_lead_paragraph() {
    let html =
        render_wikidot_allowing_errors("p1\n\np2\n[[ul]][[li]]a\n\nb[[/li]][[/ul]]");
    assert!(
        html.contains("<p>p2<br /></p>"),
        "p2 before unscored list with internal blank line should stay in <p>: {html:?}"
    );
}

#[test]
fn wikidot_div_followed_by_scored_explicit_list_drops_lone_break() {
    let html = render_wikidot_allowing_errors(
        "[[div]]\na\n[[/div]]\n[[ul_]][[li]]b[[/li]][[/ul]]",
    );
    assert!(
        !html.contains("</div><br /><ul>") && !html.contains("</div>\n<br />\n<ul>"),
        "lone break between div and scored list should be dropped: {html:?}"
    );
}

#[test]
fn wikidot_refcorr256_scored_explicit_list_in_table_cell_after_prose() {
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[hcell]]\nhead\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[/hcell]][[/row]]\n[[/table]]",
        ),
        "<table>\n<tr>\n<th>head<ol>\n<li>x</li>\n</ol></th>\n</tr>\n</table>",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\nline1\nline2\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "<table>\n<tr>\n<td>line1<br />\nline2<ul>\n<li>x</li>\n</ul></td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_deflist_continued_div_list_keeps_post_div_break_and_eof_scored_span_join() {
    let input = ": dt : dd\\\n[[div]]\n* [[a href=\"https://a.test\"]]a[[/a]]\n* [[a_ href=\"https://b.test\"]]b[[/a]]\n[[/div]]\n##red|x##\n[[=]]\nc\n[[/=]]\n\n# [[span]]sp[[/span]]\n# [[span_]]ssp[[/span]]";
    let html = render_wikidot_allowing_errors(input);
    assert_eq!(
        html,
        "<dl>\n<dt>dt</dt>\n<dd>dd</dd>\n</dl>\n<ul>\n<li><a href=\"https://a.test\">a</a></li>\n<li><a href=\"https://b.test\">b</a></li>\n</ul><br />\n<span style=\"color: red\">x</span><br />\n<div style=\"text-align: center;\"><p>c</p></div>\n# <span>sp</span><br />\n# <span>ssp</span>",
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_refcorr168_midline_ol_dissolves_plain_lead_while_ul_stays_wrapped() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("x [[ol]]\n[[li]]a[[/li]]\n[[/ol]]"),
        "x<ol>\n<li>a</li>\n</ol><br />\n",
        "i354-variation-midline-ol-simple",
    );
    assert_eq!(
        render("x [[ol]] y\n[[ol]]\n[[li]]a[[/li]]\n[[/ol]]"),
        "x<ol>\n<li style=\"list-style: none\">y<br />\n[[ol]]</li>\n<li>a</li>\n</ol><br />\n",
        "i354-live-witness-midline-ol-before-ol",
    );
    // The mid-line unscored [[ul]] lead dissolves as well, per the
    // refcorr352-z04 live capture; the older ctrl-i354 control record
    // that wrapped it was not a live capture. The capture's terminal
    // <br /> after the mid-line [[/ul]] is part of the expectation.
    assert_eq!(
        render("before [[ul]][[li]]a[[/li]][[/ul]]"),
        "before<ul>\n<li>a</li>\n</ul><br />\n",
        "ctrl-i354-midline-ul-prose-eof",
    );
}

#[test]
fn wikidot_refcorr180_i400_blockquote_crossed_align_wraps_following_tail() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        let tokens = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };
    for (src, want) in [
        (
            "> [[>]]\n> A\n\nB\n[[/>]]\nC",
            "<blockquote><div style=\"text-align: right;\"><p>A</p></div></blockquote><p>B</p><p><br />\nC</p>",
        ),
        (
            "> [[=]]\n> A\n\nB\n[[/=]]\nC",
            "<blockquote><div style=\"text-align: center;\"><p>A</p></div></blockquote><p>B</p><p><br />\nC</p>",
        ),
        (
            "> [[<]]\n> A\n\nB\n[[/<]]\nC",
            "<blockquote><div style=\"text-align: left;\"><p>A</p></div></blockquote><p>B</p><p><br />\nC</p>",
        ),
        (
            "> [[>]]\n> A\n\n[[/>]]\nC",
            "<blockquote><div style=\"text-align: right;\"><p>A</p></div></blockquote><p><br />\nC</p>",
        ),
        (
            "[[>]]\nA\n[[/>]]\nC",
            "<div style=\"text-align: right;\"><p>A</p></div><br />\nC",
        ),
    ] {
        assert_eq!(render(src), want, "input: {src:?}");
    }
}

#[test]
fn wikidot_refcorr252_255_scoped_scored_anchor_bare_block_parity() {
    let render = |input: &str| {
        let page_info = dummy_page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        let tokens = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };
    for (src, needle, forbidden) in [
        (
            "[[collapsible show=\"+a\" hide=\"-a\"]]\n[[a_ href=\"#c\"]]before hr[[/a]]\n----\n[[/collapsible]]",
            "<div class=\"collapsible-block-content\"><a href=\"#c\">before hr</a><hr></div>",
            "<p><a href=\"#c\">",
        ),
        (
            "[[collapsible show=\"+a\" hide=\"-a\"]]\n[[a_ href=\"#c\"]]before div[[/a]]\n[[div]]\ninner\n[[/div]]\n[[/collapsible]]",
            "<div class=\"collapsible-block-content\"><a href=\"#c\">before div</a><div><p>inner</p></div></div>",
            "<p><a href=\"#c\">",
        ),
        (
            "[[tabview]]\n[[tab T]]\n[[a_ href=\"#x\"]]x[[/a]]\n[[collapsible]]\nin\n[[/collapsible]]\n[[/tab]]\n[[/tabview]]",
            "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><div class=\"collapsible-block\">",
            "<p><a href=\"#x\">",
        ),
        (
            "[[tabview]]\n[[tab T]]\n[[a_ href=\"#x\"]]x[[/a]]\n\n[[collapsible]]\nin\n[[/collapsible]]\n[[/tab]]\n[[/tabview]]",
            "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><div class=\"collapsible-block\">",
            "<p><a href=\"#x\">",
        ),
        (
            "[[tabview]]\n[[tab T]]\n[[a_ href=\"#x\"]]x[[/a]]\n[[note]]\nin\n[[/note]]\n[[/tab]]\n[[/tabview]]",
            "<div id=\"wiki-tab-0-0\"><a href=\"#x\">x</a><div class=\"wiki-note\"><p>in</p></div></div>",
            "<p><a href=\"#x\">",
        ),
        (
            "[[tabview]]\n[[tab T]]\n[[a_ href=\"#x\"]]x[[/a]]\n[[table]]\n[[row]][[cell]]c[[/cell]][[/row]]\n[[/table]]\n[[/tab]]\n[[/tabview]]",
            "<div id=\"wiki-tab-0-0\"><p><a href=\"#x\">x</a></p><table>",
            "<div id=\"wiki-tab-0-0\"><a href=\"#x\">",
        ),
        (
            "[[a_ href=\"https://example.com/1\"]]Out [[a href=\"https://example.com/2\"]]In1[[/a]] [[a_ href=\"https://example.com/3\"]]In2[[/a]]\n[[/a]]\n[[div]]\nAfterDiv\n[[/div]]",
            "<p><a href=\"https://example.com/1\">Out</a> <a href=\"https://example.com/2\">In1</a> <a href=\"https://example.com/3\">In2</a></p><div><p>AfterDiv</p></div>",
            "In2</a><div>",
        ),
    ] {
        let html = render(src);
        assert!(html.contains(needle), "input={src:?}\nhtml={html}");
        assert!(!html.contains(forbidden), "input={src:?}\nhtml={html}");
    }
}

#[test]
fn wikidot_refcorr254_259_261_274_278_explicit_list_lead_parity() {
    let render = |input: &str| {
        let page_info = dummy_page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        let tokens = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };
    for (src, needle, forbidden) in [
        (
            "[[table]]\n[[row]]\n[[cell]]\nlead\n[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<td><p>lead</p><ul>",
            "<td>lead<br />",
        ),
        (
            "[[table]][[row]][[cell]]\n[[ul_]][[li]]A[[/li]][[/ul]]\n[[/cell]][[/row]]\nstray\n[[/table]]",
            "<p>[[table]][[row]][[cell]]</p><ul>",
            "[[cell]]<ul>",
        ),
        (
            "[[table]]stray[[row]][[cell]]\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/cell]][[/row]][[/table]]",
            "<p>[[table]]stray[[row]][[cell]]</p><ul>",
            "[[cell]]<ul>",
        ),
        (
            "[[a_ href=\"https://example.com\"]]\n[[ul_]][[li]]a[[/li]]\n\ntail[[/ul]]\n[[/a]]",
            "<a href=\"https://example.com\"></a><ul>",
            "<p><a href=\"https://example.com\"></a></p>",
        ),
        (
            "[[a href=\"https://example.com\"]]\n[[ol_]][[li]]a[[/li]]\ntail[[/ol]]\n[[/a]]",
            "<p><a href=\"https://example.com\"></a></p><ol>",
            "</a><ol>",
        ),
        (
            "[[a_ href=\"https://example.com\"]]\n[[ul_]][[li]][[a href=\"https://example.org\"]]x[[/a]][[/li]]\n\ntail1[[/ul]]\n[[/a]]\n\npara",
            "<p><a href=\"https://example.com\"></a></p><ul>",
            "</a><ul>",
        ),
    ] {
        let html = render(src);
        assert!(html.contains(needle), "input={src:?}\nhtml={html}");
        assert!(!html.contains(forbidden), "input={src:?}\nhtml={html}");
    }
}

#[test]
fn wikidot_refcorr321_322_scored_anchor_after_block_in_container_parity() {
    let render = |input: &str| {
        let page_info = dummy_page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        let tokens = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };
    for (src, needle, forbidden) in [
        (
            "[[>]]\n----\n[[a_ href=\"https://example.com/1\"]]a1[[/a]] tail\n[[/>]]",
            "<hr><a href=\"https://example.com/1\">a1</a> tail</div>",
            "<p><a href=\"https://example.com/1\">",
        ),
        (
            "[[=]]\n~~~~\n[[a_ href=\"https://example.com/1\"]]a1[[/a]] tail\n[[/=]]",
            "font-size: 1px\"></div><a href=\"https://example.com/1\">a1</a> tail</div>",
            "<p><a href=\"https://example.com/1\">",
        ),
        (
            "[[<]]\n++ H2\n[[a_ href=\"https://example.com/1\"]]a1[[/a]] tail\n[[/<]]",
            "<span>H2</span></h2><a href=\"https://example.com/1\">a1</a> tail</div>",
            "<p><a href=\"https://example.com/1\">",
        ),
        (
            "[[div]]\n> q1\n[[a_ href=\"https://example.com/1\"]]a1[[/a]] tail\n[[/div]]",
            "</blockquote><a href=\"https://example.com/1\">a1</a> tail</div>",
            "<p><a href=\"https://example.com/1\">",
        ),
        (
            "[[>]]\n----\n\n[[a_ href=\"https://example.com/1\"]]a1[[/a]] tail\n[[/>]]",
            "<hr><a href=\"https://example.com/1\">a1</a> tail</div>",
            "<p><a href=\"https://example.com/1\">",
        ),
        (
            "[[div]]\n----\n[[a_ href=\"https://example.com/1\"]]a1[[/a]]\n\npara\n[[/div]]",
            "<hr><a href=\"https://example.com/1\">a1</a><p>para</p></div>",
            "</a> <p>para</p>",
        ),
        (
            "[[>]]\n----\nlead [[a_ href=\"https://example.com/1\"]]a1[[/a]]\n[[/>]]",
            "<hr><p>lead <a href=\"https://example.com/1\">a1</a></p></div>",
            "<hr>lead ",
        ),
        (
            "[[table]]\n[[row]]\n[[cell]]\n> q1\n[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "</blockquote><a href=\"https://example.com\">lk</a></td>",
            "<p><a href=\"https://example.com\">lk</a></p>",
        ),
        (
            "[[table]]\n[[row]]\n[[cell]]\n++ H2\n[[a_ href=\"https://example.com\"]]lk[[/a]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<span>H2</span></h2><a href=\"https://example.com\">lk</a></td>",
            "<p><a href=\"https://example.com\">lk</a></p>",
        ),
    ] {
        let html = render(src);
        assert!(html.contains(needle), "input={src:?}\nhtml={html}");
        assert!(!html.contains(forbidden), "input={src:?}\nhtml={html}");
    }
}

#[test]
fn wikidot_scored_div_native_list_drops_gap_break_before_explicit_list() {
    let render = |src: &str| {
        let mut text = src.to_string();
        let page_info = dummy_page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        ftml::preprocess(&mut text);
        let tokens = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };
    let scored =
        render("[[div_]]\n* a\n* b\n[[/div]]\n[[ol]][[li]]c[[/li]][[/ol]]\n\npara");
    assert!(scored.contains("</div><ol>"), "scored={scored}");
    assert!(!scored.contains("</div><br />"), "scored={scored}");

    let unscored = render("[[div]]\n* a\n[[/div]]\n[[ol]][[li]]b[[/li]][[/ol]]\n\npara");
    assert!(
        unscored.contains("</div><br />\n<ol>"),
        "unscored={unscored}"
    );
}
