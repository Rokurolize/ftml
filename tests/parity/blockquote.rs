use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender, text::TextRender};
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

#[test]
fn native_blockquote_accepts_wikidot_observed_depth_31() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = format!("{} too deep", ">".repeat(31));
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("<blockquote>").count(), 31, "{html}");
    assert!(html.contains("<p>too deep</p>"), "{html}");
}

#[test]
fn native_blockquote_prunes_empty_rows_at_every_depth() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = "> \n>\n>> \n".to_owned();
    ftml::preprocess(&mut input);
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.trim().is_empty(), "{html}");
}

#[test]
fn native_quote_simple_tables_join_across_unspaced_empty_row() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!("> ||~ H || V ||\n", ">\n", "> || A || B ||",);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html.matches("<table class=\"wiki-content-table\">").count(),
        1,
        "{html}"
    );
    assert_eq!(html.matches("<tr>").count(), 2, "{html}");
}

#[test]
fn native_quote_simple_tables_stay_separate_after_spaced_empty_row() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!("> ||~ H || V ||\n", "> \n", "> || A || B ||",);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html.matches("<table class=\"wiki-content-table\">").count(),
        2,
        "{html}"
    );
    assert_eq!(html.matches("<tr>").count(), 2, "{html}");
}

#[test]
fn native_blockquote_prunes_rows_consumed_by_an_invisible_child() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = concat!(
        "> [[collapsible show=\"show\" hide=\"hide\"]]\n",
        "> [[iftags +missing]]\n",
        "> [[div]]\n",
        "> OMEGA_HIDDEN\n",
        "> [[/iftags]]\n",
        "> OMEGA_VISIBLE_INSIDE\n",
        "> [[/collapsible]]\n",
        "OMEGA_AFTER",
    )
    .to_owned();
    ftml::preprocess(&mut input);
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(!html.contains("OMEGA_HIDDEN"), "{html}");
    assert!(html.contains("OMEGA_VISIBLE_INSIDE"), "{html}");
    assert!(html.contains("OMEGA_AFTER"), "{html}");
}

#[test]
fn native_blockquote_content_respects_virtual_line_start_for_headings() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        "> + {{WARNING}}\n",
        ">\n",
        "> {{Body}}\n",
        ">\n",
        "> ++ {{LEVEL 5 AUTHORIZATION REQUIRED}}\n",
    );
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");

    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(html.contains("<blockquote>"));
    assert!(html.contains("<h1"));
    assert!(html.contains("WARNING"));
    assert!(html.contains("<h2"));
    assert!(html.contains("LEVEL 5 AUTHORIZATION REQUIRED"));
    assert!(!html.contains("+ <tt>WARNING</tt>"));
    assert!(!html.contains("++ <tt>LEVEL 5 AUTHORIZATION REQUIRED</tt>"));
    assert_eq!(html.matches("<p>").count(), 1, "{html}");
    assert_eq!(html.matches("<br>").count(), 0, "{html}");

    let text = TextRender.render(&tree, &page_info, &settings);
    assert!(text.contains("WARNING"));
    assert!(text.contains("LEVEL 5 AUTHORIZATION REQUIRED"));
    assert!(!text.contains("+ WARNING"));
    assert!(!text.contains("++ LEVEL 5 AUTHORIZATION REQUIRED"));
}

#[test]
fn native_blockquote_depth_counts_only_contiguous_markers() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        ">> ALPHA_CONTIGUOUS_DEPTH_TWO\n",
        "> > ALPHA_SPACED_LITERAL\n",
        "> >ALPHA_TIGHT_SPACED_LITERAL\n",
        "> ALPHA_BEFORE\n",
        "> >ALPHA_ACTIVE_LITERAL\n",
        "> ALPHA_AFTER\n",
    );
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("<blockquote>").count(), 2, "{html}");
    assert!(html.contains("ALPHA_CONTIGUOUS_DEPTH_TWO"), "{html}");
    assert!(html.contains("&gt; ALPHA_SPACED_LITERAL"), "{html}");
    assert!(html.contains("&gt;ALPHA_TIGHT_SPACED_LITERAL"), "{html}");
    assert!(html.contains("&gt;ALPHA_ACTIVE_LITERAL"), "{html}");
    assert!(html.contains("ALPHA_AFTER"), "{html}");
}

#[test]
fn native_blockquote_horizontal_rule_does_not_consume_outer_block_close() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = concat!(
        "[[collapsible]]\n",
        "> Derivative of:\n",
        "> ------\n",
        "> Author\n",
        "[[/collapsible]]\n",
        "After\n",
    )
    .to_owned();
    ftml::preprocess(&mut input);
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");

    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(html.contains(r#"<div class="collapsible-block""#), "{html}");
    assert!(html.contains("<blockquote>"), "{html}");
    assert!(html.contains("<hr>"), "{html}");
    assert!(html.contains("Author"), "{html}");
    assert!(html.contains("After"), "{html}");
    assert!(!html.contains("[[collapsible"), "{html}");
    assert!(!html.contains("[[/collapsible]]"), "{html}");
    assert_eq!(html.matches("<p>").count(), 2, "{html}");
    assert_eq!(html.matches("<br />").count(), 1, "{html}");
    assert!(html.contains("</div><br />\nAfter"), "{html}");
}

#[test]
fn native_blockquote_line_rules_do_not_trigger_combinatorial_div_retries() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let cases = [
        ("= Centered corpus quote", "text-align: center;"),
        ("+ Quoted heading", "<h1"),
        ("* Quoted list item", "<ul>"),
        ("[[toc]]", "id=\"toc\""),
        ("----", "<hr>"),
    ];

    for (quoted_line, expected) in cases {
        let mut input = String::new();
        for _ in 0..25 {
            input.push_str("[[div class=\"table1\"]]\n> ");
            input.push_str(quoted_line);
            input.push_str("\n[[/div]]\n");
        }
        input.push_str("Following sentinel\n");
        ftml::preprocess(&mut input);

        let tokenization = ftml::tokenize(&input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{quoted_line}: {errors:#?}");
        assert_eq!(
            html.matches("class=\"table1\"").count(),
            25,
            "{quoted_line}: {html}",
        );
        assert_eq!(
            html.matches("<blockquote>").count(),
            25,
            "{quoted_line}: {html}",
        );
        assert_eq!(html.matches("<br />").count(), 1, "{quoted_line}: {html}",);
        let expected_paragraphs = usize::from(quoted_line.starts_with('='));
        assert_eq!(
            html.matches("<p").count(),
            expected_paragraphs * 25,
            "{quoted_line}: {html}",
        );
        assert!(html.contains(expected), "{quoted_line}: {html}");
        assert!(html.contains("Following sentinel"), "{quoted_line}: {html}");
    }
}

#[test]
fn structural_quote_line_break_policy_is_wikidot_only() {
    let page_info = dummy_page_info();
    let input = "> + Quoted heading\n";

    let render = |layout| {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let tokenization = ftml::tokenize(input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{layout:?}: {errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let wikidot = render(Layout::Wikidot);
    let wikijump = render(Layout::Wikijump);
    assert_eq!(wikidot.matches("<br>").count(), 0, "{wikidot}");
    assert_eq!(wikijump.matches("<br>").count(), 1, "{wikijump}");
}

#[test]
fn multiline_inline_pairs_stay_in_one_native_blockquote() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for (open, close) in [
        ("^^", "^^"),
        ("**", "**"),
        ("//", "//"),
        (",,", ",,"),
        ("__", "__"),
    ] {
        let mut input = String::new();
        for _ in 0..64 {
            input.push_str("> ");
            input.push_str(open);
            input.push_str("\n> quoted text");
            input.push_str(close);
            input.push('\n');
        }

        let tokenization = ftml::tokenize(&input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{open}: {errors:#?}");
        assert_eq!(html.matches("<blockquote>").count(), 1, "{open}: {html}");
        assert_eq!(html.matches("<p>").count(), 1, "{open}: {html}");
        assert_eq!(html.matches("<br />").count(), 127, "{open}: {html}");
        assert_eq!(html.matches("quoted text").count(), 64, "{open}: {html}");
    }
}

#[test]
fn native_blockquote_clear_float_row_is_consumed() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = String::from(
        "> ----\n\n> ||~ Head A ||~ Head B ||\n> || 1 || 2 ||\n\n> [[div class=\"note\"]]\n> +++ Inside div\n> [[/div]]\n\n> [[=]]\n> Centered\n> [[/=]]\n\n> ~~~~\n",
    );
    ftml::preprocess(&mut input);
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(
        html.contains("<div style=\"clear:both; height: 0px; font-size: 1px\"></div>"),
        "{html}",
    );
    assert!(!html.contains("~~~~"), "{html}");
    assert!(
        html.contains("<h3 id=\"toc0\"><span>Inside div</span></h3>"),
        "{html}",
    );
}

#[test]
fn native_blockquote_indented_heading_marker_stays_literal() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = String::from(
        "> + Level one\n> ++ Level two\n> +++ Level three\n> ++++ Level four\n> +++++ Level five\n> ++++++ Level six\n\n> +++* Hidden from the table of contents\n> +++ **Bold heading**\n>  +++ Indented is not a heading\n>> +++ Nested depth\n",
    );
    ftml::preprocess(&mut input);
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(
        html.contains("<p>+++ Indented is not a heading</p>"),
        "{html}",
    );
    assert!(
        html.contains("<h3 id=\"toc7\"><span>Nested depth</span></h3>"),
        "{html}",
    );
    assert!(!html.contains("toc8"), "{html}");
}

#[test]
fn native_blockquote_indented_list_items_nest() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = String::from(
        "> * Apple\n>  * Banana\n>   * Cherry\n> * Durian\n\n> # One\n> # Two\n\n> : Term : Definition\n",
    );
    ftml::preprocess(&mut input);
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(html.contains("<li>Apple\n<ul>"), "{html}");
    assert!(html.contains("<li>Banana\n<ul>"), "{html}");
    assert!(html.contains("<li>Cherry</li>"), "{html}");
    assert!(html.contains("<li>Durian</li>"), "{html}");
    assert_eq!(html.matches("<ul>").count(), 3, "{html}");
    assert_eq!(html.matches("</ul>").count(), 3, "{html}");
    assert!(html.contains("<li>One</li>"), "{html}");
    assert!(html.contains("<dt>Term</dt>"), "{html}");
}

#[test]
fn native_blockquote_definition_list_items_merge() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = String::from(
        "> **Credits:**\n> : **Terminus Font** : (c) 2010 X\n> : **Terminus (TTF)** : (c) 2011 Y\n> **License:** zzz\n",
    );
    ftml::preprocess(&mut input);
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html.matches("<dl>").count(), 1, "{html}");
    assert_eq!(html.matches("</dl>").count(), 1, "{html}");
    assert!(
        html.contains("<dt><strong>Terminus Font</strong></dt>"),
        "{html}"
    );
    assert!(
        html.contains("<dt><strong>Terminus (TTF)</strong></dt>"),
        "{html}"
    );

    let mut input = String::from("> : **A** : aaa\n> text\n> : **B** : bbb\n");
    ftml::preprocess(&mut input);
    let tokenization = ftml::tokenize(&input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html.matches("<dl>").count(), 2, "{html}");
}

#[test]
fn wikidot_quote_anchor_ends_at_empty_explicit_list() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let render = |src: &str, expect_clean: bool| {
        let mut input = String::from(src);
        ftml::preprocess(&mut input);
        let tokenization = ftml::tokenize(&input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        if expect_clean {
            assert!(errors.is_empty(), "{src:?}: {errors:#?}");
        }
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("> [[a]]\n> [[ul]]\n> [[/ul]]\n> [[/a]]", true),
        "<blockquote><p><a href=\"\"><br /></a></p></blockquote>",
    );
    assert_eq!(
        render("> [[a href=\"#x\"]]\n> [[ul]]\n> [[/ul]]\n> [[/a]]", true),
        "<blockquote><p><a href=\"#x\"><br /></a></p></blockquote>",
    );
    assert_eq!(
        render("> [[a]]\n> [[ol]]\n> [[/ol]]\n> [[/a]]", true),
        "<blockquote><p><a href=\"\"><br /></a></p></blockquote>",
    );
    assert_eq!(
        render("> [[a]]\n> [[ul]]\n> [[/ul]]\n> after\n> [[/a]]", true),
        "<blockquote><p><a href=\"\"><br /></a></p>\nafter<br /></blockquote>",
    );
    assert_eq!(
        render("> [[a]]\n> \n> [[ul]]\n> [[/ul]]\n> [[/a]]", true),
        "<blockquote><p><a href=\"\"></a></p><p><a href=\"\"></a></p></blockquote>",
    );
    assert_eq!(
        render("> [[a]]\n> [[ul]]\n> [[/ul]]", false),
        "<blockquote>[[a]]<br />\n<br /></blockquote>",
    );
    assert_eq!(
        render("> [[ul]]\n> [[/ul]]", true),
        "<blockquote><br /></blockquote>",
    );
}

#[test]
fn wikidot_multiline_footnote_blank_line_keeps_enclosing_blockquote() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let render = |src: &str, expect_clean: bool| {
        let mut input = String::from(src);
        ftml::preprocess(&mut input);
        let tokenization = ftml::tokenize(&input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        if expect_clean {
            assert!(errors.is_empty(), "{src:?}: {errors:#?}");
        }
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let ref1 = concat!(
        "<sup class=\"footnoteref\">",
        "<a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" ",
        "onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a>",
        "</sup>",
    );
    let ref2 = concat!(
        "<sup class=\"footnoteref\">",
        "<a id=\"footnoteref-2\" href=\"javascript:;\" class=\"footnoteref\" ",
        "onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-2')\">2</a>",
        "</sup>",
    );
    let footer1 = concat!(
        "<div class=\"footnotes-footer\">",
        "<div class=\"title\">Footnotes</div>",
        "<div class=\"footnote-footer\" id=\"footnote-1\">",
        "<a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. x\n<p>y</p>",
        "</div></div>",
    );

    let single_quote_expected =
        format!("<blockquote><p>a{ref1}<br />\nb</p></blockquote>{footer1}");
    for src in [
        "> a[[footnote]]x\n\ny\n[[/footnote]]\n> b",
        "> a[[footnote]]x\n\ny[[/footnote]]\n> b",
        "> a[[footnote]]x\n\n\ny\n[[/footnote]]\n> b",
        "> a[[footnote]]x\n\ny\n> [[/footnote]]\n> b",
        "> a[[footnote]]x\n\ny\n[[/footnote]]\n>\n> b",
        "> a[[footnote]]x\n\ny\n[[/footnote]]   \n> b",
    ] {
        assert_eq!(render(src, true), single_quote_expected, "{src:?}");
    }

    assert_eq!(
        render("> a[[footnote]]x\n\ny\n[[/footnote]] c\n> b", true),
        format!("<blockquote><p>a{ref1} c<br />\nb</p></blockquote>{footer1}"),
    );

    assert_eq!(
        render("> a[[footnote]]x\n\ny\n[[/footnote]]\n> \n> b", true),
        format!("<blockquote><p>a{ref1}</p><p>b</p></blockquote>{footer1}"),
    );

    assert_eq!(
        render(">> a[[footnote]]x\n\ny\n[[/footnote]]\n>> b", true),
        format!(
            "<blockquote><blockquote><p>a{ref1}<br />\nb</p></blockquote></blockquote>{footer1}"
        ),
    );
    assert_eq!(
        render(">> a[[footnote]]x\n\ny\n[[/footnote]]\n> b", true),
        format!(
            "<blockquote><blockquote><p>a{ref1}</p></blockquote><p>b</p></blockquote>{footer1}"
        ),
    );

    assert_eq!(
        render(
            "> a[[footnote]]x\n\ny\n[[/footnote]]\n> b[[footnote]]p\n\nq\n[[/footnote]]\n> c",
            true,
        ),
        format!(
            "<blockquote><p>a{ref1}<br />\nb{ref2}<br />\nc</p></blockquote>\
             <div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>\
             <div class=\"footnote-footer\" id=\"footnote-1\">\
             <a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. x\n<p>y</p></div>\
             <div class=\"footnote-footer\" id=\"footnote-2\">\
             <a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. p\n<p>q</p></div></div>"
        ),
    );

    let div_fn = render(
        "> a[[footnote]]x\n\n[[div]]\nz\n[[/div]]\n[[/footnote]]\n> b",
        true,
    );
    assert_eq!(div_fn.matches("<blockquote>").count(), 1, "{div_fn}");
    assert!(
        div_fn.contains(&format!("<blockquote><p>a{ref1}<br />\nb</p></blockquote>")),
        "{div_fn}"
    );

    let html_fn = render(
        "> a[[footnote]]x\n\n[[html]]\n[[/html]]\n[[/footnote]]\n> b",
        true,
    );
    assert_eq!(html_fn.matches("<blockquote>").count(), 1, "{html_fn}");
    assert!(
        html_fn.contains(&format!("<blockquote><p>a{ref1}<br />\nb</p></blockquote>")),
        "{html_fn}"
    );

    assert_eq!(
        render("> **a[[footnote]]x\n\ny\n[[/footnote]]**\n> b", true),
        format!(
            "<blockquote><p><strong>a{ref1}</strong><br />\nb</p></blockquote>{footer1}"
        ),
    );
    assert_eq!(
        render("> **a[[footnote]]x\n\ny\n[[/footnote]]** c\n> b", true),
        format!(
            "<blockquote><p><strong>a{ref1}</strong> c<br />\nb</p></blockquote>{footer1}"
        ),
    );
    assert_eq!(
        render("> //a[[footnote]]x\n\ny\n[[/footnote]]//\n> b", true),
        format!("<blockquote><p><em>a{ref1}</em><br />\nb</p></blockquote>{footer1}"),
    );
    assert_eq!(
        render(
            "> [[span]]a[[footnote]]x\n\ny\n[[/footnote]][[/span]]\n> b",
            true
        ),
        format!("<blockquote><p><span>a{ref1}</span><br />\nb</p></blockquote>{footer1}"),
    );
    assert_eq!(
        render("> ##red|a[[footnote]]x\n\ny\n[[/footnote]]##\n> b", true),
        format!(
            "<blockquote><p><span style=\"color: red\">a{ref1}</span><br />\nb</p></blockquote>{footer1}"
        ),
    );
    assert_eq!(
        render(
            "> [[size 120%]]a[[footnote]]x\n\ny\n[[/footnote]][[/size]]\n> b",
            true,
        ),
        format!(
            "<blockquote><p><span style=\"font-size:120%;\">a{ref1}</span><br />\nb</p></blockquote>{footer1}"
        ),
    );
    assert_eq!(
        render(
            "[[div]]\n> a[[footnote]]x\n\ny\n[[/footnote]]\n> b\n[[/div]]",
            true
        ),
        format!("<div><blockquote><p>a{ref1}<br />\nb</p></blockquote></div>{footer1}"),
    );

    assert_eq!(
        render("> a[[footnote]]x\n\ny\n[[/footnote]]\n\n> b", true),
        format!(
            "<blockquote><p>a{ref1}</p></blockquote><blockquote><p>b</p></blockquote>{footer1}"
        ),
    );
    assert_eq!(
        render("> a[[footnote]]x\n\ny\n[[/footnote]] c\n\n> b", true),
        format!(
            "<blockquote><p>a{ref1} c</p></blockquote><blockquote><p>b</p></blockquote>{footer1}"
        ),
    );
    assert_eq!(
        render("> a[[footnote]]x\n\ny\n[[/footnote]]\nplain\n> b", true),
        format!(
            "<blockquote><p>a{ref1}</p></blockquote><p>plain</p><blockquote><p>b</p></blockquote>{footer1}"
        ),
    );
    assert_eq!(
        render("> a[[footnote]]x\n\ny\n> b", false),
        "<blockquote><p>a[[footnote]]x</p></blockquote><p>y</p><blockquote><p>b</p></blockquote>",
    );
    assert_eq!(
        render(
            "> [[span]]a[[footnote]]x[[/footnote]]\n\ny[[/span]]\n> b",
            true
        ),
        format!(
            "<blockquote><p><span>a{ref1}</span></p></blockquote><p><span>y</span></p><blockquote><p>b</p></blockquote>\
             <div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>\
             <div class=\"footnote-footer\" id=\"footnote-1\">\
             <a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. x</div></div>"
        ),
    );
}

#[test]
fn wikidot_blockquote_explicit_list_does_not_merge_with_native_list() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut input = source.to_string();
        ftml::preprocess(&mut input);
        let tokenization = ftml::tokenize(&input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("> [[ul]]\n> [[li]]x[[/li]]\n> [[/ul]]\n> * y"),
        "<blockquote><ul>\n<li>x</li>\n</ul><ul>\n<li>y</li>\n</ul></blockquote>",
    );
    assert_eq!(
        render("> * x\n> [[ul]]\n> [[li]]y[[/li]]\n> [[/ul]]"),
        "<blockquote><ul>\n<li>x</li>\n</ul><ul>\n<li>y</li>\n</ul><br /></blockquote>",
    );
    assert_eq!(
        render("> [[ol]]\n> [[li]]x[[/li]]\n> [[/ol]]\n> # y"),
        "<blockquote><ol>\n<li>x</li>\n</ol><ol>\n<li>y</li>\n</ol></blockquote>",
    );
    assert_eq!(
        render("> # x\n> [[ol]]\n> [[li]]y[[/li]]\n> [[/ol]]"),
        "<blockquote><ol>\n<li>x</li>\n</ol><ol>\n<li>y</li>\n</ol><br /></blockquote>",
    );
    assert_eq!(
        render("> [[ul]]\n> [[li]]x[[/li]]\n> [[/ul]]\n>\n> * y"),
        "<blockquote><ul>\n<li>x</li>\n</ul><ul>\n<li>y</li>\n</ul></blockquote>",
    );
    assert_eq!(
        render(
            "> [[ul]]\n> [[li]]x[[/li]]\n> [[/ul]]\n> [[ul]]\n> [[li]]y[[/li]]\n> [[/ul]]",
        ),
        "<blockquote><ul>\n<li>x</li>\n</ul><ul>\n<li>y</li>\n</ul><br /></blockquote>",
    );
    assert_eq!(
        render("> [[ul]]\n> [[li]]x[[/li]]\n> [[/ul]]\n>  * y"),
        "<blockquote><ul>\n<li>x</li>\n</ul>\n* y</blockquote>",
    );
    assert_eq!(
        render("> * x\n>  [[ul]]\n>  [[li]]y[[/li]]\n>  [[/ul]]"),
        "<blockquote><ul>\n<li>x</li>\n</ul><ul>\n<li>y</li>\n</ul><br /></blockquote>",
    );
    assert_eq!(
        render(">> [[ul]]\n>> [[li]]x[[/li]]\n>> [[/ul]]\n>> * y"),
        "<blockquote><blockquote><ul>\n<li>x</li>\n</ul><ul>\n<li>y</li>\n</ul></blockquote></blockquote>",
    );
    assert_eq!(
        render("> [[ul class=\"a\"]]\n> [[li]]x[[/li]]\n> [[/ul]]\n> * y",),
        "<blockquote><ul class=\"a\">\n<li>x</li>\n</ul><ul>\n<li>y</li>\n</ul></blockquote>",
    );
}

#[test]
fn wikidot_blockquote_cross_depth_container_closes_match_live() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render(">> [[div]]\n>> hello\n> [[/div]]"),
        "<blockquote><blockquote><div><p>hello</p></div></blockquote></blockquote>",
    );
    assert_eq!(
        render(">> [[=]]\n>> hello\n> [[/=]]"),
        "<blockquote><blockquote><div style=\"text-align: center;\"><p>hello</p></div></blockquote></blockquote>",
    );
    assert_eq!(
        render(">> [[note]]\n>> hello\n> [[/note]]"),
        "<blockquote><blockquote><div class=\"wiki-note\"><p>hello</p></div></blockquote></blockquote>",
    );
    assert_eq!(
        render(">> [[ul]]\n>> [[li]]hi[[/li]]\n> [[/ul]]"),
        "<blockquote><blockquote><ul>\n<li>hi</li>\n</ul></blockquote><br /></blockquote>",
    );
    assert_eq!(
        render(">> [[ol]]\n>> [[li]]hi[[/li]]\n> [[/ol]]"),
        "<blockquote><blockquote><ol>\n<li>hi</li>\n</ol></blockquote><br /></blockquote>",
    );
    assert_eq!(
        render(">>> [[ul]]\n>>> [[li]]hi[[/li]]\n> [[/ul]]"),
        "<blockquote><blockquote><blockquote><ul>\n<li>hi</li>\n</ul></blockquote></blockquote><br /></blockquote>",
    );
    assert_eq!(
        render(">> [[div]]\n>> hello\n> unrelated"),
        "<blockquote><blockquote><p>[[div]]<br />\nhello</p></blockquote><p>unrelated</p></blockquote>",
    );
}

#[test]
fn wikidot_blockquote_lead_before_tail_explicit_list_renders_bare() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("> lead\n> [[ul]]\n> [[li]]a[[/li]]\n> [[/ul]]\n\npara"),
        "<blockquote>lead<br />\n<ul>\n<li>a</li>\n</ul><br /></blockquote><p>para</p>",
    );
    assert_eq!(
        render("> lead\n> [[ol]]\n> [[li]]a[[/li]]\n> [[/ol]]\n\npara"),
        "<blockquote>lead<br />\n<ol>\n<li>a</li>\n</ol><br /></blockquote><p>para</p>",
    );
    assert_eq!(
        render("> lead\n> [[ul]]\n> [[li]]a[[/li]]\n> [[/ul]]"),
        "<blockquote>lead<br />\n<ul>\n<li>a</li>\n</ul><br /></blockquote>",
    );
    assert_eq!(
        render("> lead\n> [[ul]]\n> [[li]]a[[/li]]\n> [[/ul]]\n> after"),
        "<blockquote><p>lead<br /></p><ul>\n<li>a</li>\n</ul>\nafter</blockquote>",
    );
}

#[test]
fn wikidot_refcorr173_blockquote_scored_anchor_pipe_table_and_scored_explicit_list() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let fnb_tail = concat!(
        "<div class=\"footnotes-footer\">",
        "<div class=\"title\">Footnotes</div>",
        "<div class=\"footnote-footer\" id=\"footnote-1\">",
        "<a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f",
        "</div>",
        "</div>",
        "<p>text<sup class=\"footnoteref\">",
        "<a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a>",
        "</sup></p>",
    );

    let cases: &[(&str, &str, String)] = &[
        (
            "i369-w57-s1-min-10-bq-multiline-scored-anchor-pipe-table",
            "> [[a_ href=\"#top\"]]Q1\n> Q2[[/a]]\n|| a || b ||",
            "<blockquote><a href=\"#top\">Q1<br />\nQ2</a></blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i369-w59-s2-var-inside-bq-pipe-table",
            "> [[a_ href=\"#top\"]]Q1\n> Q2[[/a]]\n> || a || b ||",
            "<blockquote><a href=\"#top\">Q1<br />\nQ2</a>|| a || b ||</blockquote>".to_string(),
        ),
        (
            "i369-w59-s2-var-singleline-bq-pipe-table",
            "> [[a_ href=\"#top\"]]Q1[[/a]]\n|| a || b ||",
            "<blockquote><a href=\"#top\">Q1</a></blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>".to_string(),
        ),
        (
            "ctrl-i369-toplevel-scored-anchor-pipe-table",
            "[[a_ href=\"#top\"]]Q1\nQ2[[/a]]\n|| a || b ||",
            "<p><a href=\"#top\">Q1<br />\nQ2</a>|| a || b ||</p>".to_string(),
        ),
        (
            "ctrl-i369-bq-scored-anchor-prose",
            "> [[a_ href=\"#top\"]]Q1\n> Q2[[/a]]\n> next",
            "<blockquote><a href=\"#top\">Q1<br />\nQ2</a>next</blockquote>".to_string(),
        ),
        (
            "ctrl-i369-bq-unscored-anchor-pipe-table",
            "> [[a href=\"#top\"]]Q1\n> Q2[[/a]]\n|| a || b ||",
            "<blockquote><p><a href=\"#top\">Q1<br />\nQ2</a></p></blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>".to_string(),
        ),
        (
            "i370-w57-s1-min-12-bq-prose-scored-ul-footnoteblock",
            "> a\n>\n> [[ul_]][[li_]]ql[[/li]][[/ul]]\n>\n> [[footnoteblock]]\ntext[[footnote]]f[[/footnote]]",
            format!(
                "<blockquote>a\n<ul>\n<li style=\"list-style: none\">[[li_]]ql[[/li]]</li>\n</ul></blockquote>{fnb_tail}"
            ),
        ),
        (
            "i370-w59-s2-var-ol-footnoteblock",
            "> a\n>\n> [[ol_]][[li_]]ql[[/li]][[/ol]]\n>\n> [[footnoteblock]]\ntext[[footnote]]f[[/footnote]]",
            format!(
                "<blockquote>a\n<ol>\n<li style=\"list-style: none\">[[li_]]ql[[/li]]</li>\n</ol></blockquote>{fnb_tail}"
            ),
        ),
        (
            "i370-w59-s2-var-no-footnoteblock",
            "> a\n>\n> [[ul_]][[li_]]ql[[/li]][[/ul]]",
            "<blockquote>a\n<ul>\n<li style=\"list-style: none\">[[li_]]ql[[/li]]</li>\n</ul></blockquote>".to_string(),
        ),
        (
            "i370-w59-s2-var-single-nl",
            "> a\n> [[ul_]][[li_]]ql[[/li]][[/ul]]",
            "<blockquote>a\n<ul>\n<li style=\"list-style: none\">[[li_]]ql[[/li]]</li>\n</ul></blockquote>".to_string(),
        ),
        (
            "i370-w59-s2-var-unscored-fnb-p-wrap",
            "> a\n>\n> [[ul]][[li]]ql[[/li]][[/ul]]\n>\n> [[footnoteblock]]\ntext[[footnote]]f[[/footnote]]",
            format!(
                "<blockquote><p>a<br /></p><ul>\n<li>ql</li>\n</ul></blockquote>{fnb_tail}"
            ),
        ),
        (
            "ctrl-i370-bq-unscored-ul-no-fnb",
            "> a\n>\n> [[ul]][[li]]ql[[/li]][[/ul]]",
            "<blockquote>a<br />\n<ul>\n<li>ql</li>\n</ul><br /></blockquote>".to_string(),
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr174_blockquote_scored_anchor_preceding_line_join() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "i382-w59-s3-min-08-bq-nested-blank-scored-anchor",
            "> > deep\n>\n> [[a_ href=\"#b\"]]al1\n> al2[[/a]]",
            "<blockquote>&gt; deep<a href=\"#b\">al1<br />\nal2</a></blockquote>",
        ),
        (
            "i382-w60-s2-var-plain-blank",
            "> deep\n>\n> [[a_ href=\"#b\"]]al1\n> al2[[/a]]",
            "<blockquote>deep<a href=\"#b\">al1<br />\nal2</a></blockquote>",
        ),
        (
            "i382-w60-s2-var-plain-adj",
            "> deep\n> [[a_ href=\"#b\"]]al1\n> al2[[/a]]",
            "<blockquote>deep<a href=\"#b\">al1<br />\nal2</a></blockquote>",
        ),
        (
            "i382-w60-s2-var-singleline",
            "> deep\n> [[a_ href=\"#b\"]]al1[[/a]]",
            "<blockquote>deep<a href=\"#b\">al1</a></blockquote>",
        ),
        (
            "i382-w60-s2-var-nested-adj",
            "> > deep\n> [[a_ href=\"#b\"]]al1\n> al2[[/a]]",
            "<blockquote>&gt; deep<a href=\"#b\">al1<br />\nal2</a></blockquote>",
        ),
        (
            "i382-w60-s2-var-space-blank",
            "> > deep\n> \n> [[a_ href=\"#b\"]]al1\n> al2[[/a]]",
            "<blockquote>&gt; deep<a href=\"#b\">al1<br />\nal2</a></blockquote>",
        ),
        (
            "i382-w60-s2-var-two-lines-before",
            "> a\n> b\n> [[a_ href=\"#b\"]]c[[/a]]",
            "<blockquote>a<br />\nb<a href=\"#b\">c</a></blockquote>",
        ),
        (
            "i382-w60-s2-var-two-blank-lines",
            "> deep\n> \n> \n> [[a_ href=\"#b\"]]al1[[/a]]",
            "<blockquote>deep<a href=\"#b\">al1</a></blockquote>",
        ),
        (
            "ctrl-i382-deep-level2-bq",
            ">> deep\n>\n> [[a_ href=\"#b\"]]al1\n> al2[[/a]]",
            "<blockquote><blockquote><p>deep</p></blockquote><a href=\"#b\">al1<br />\nal2</a></blockquote>",
        ),
        (
            "ctrl-i382-unscored-nested-blank",
            "> > deep\n>\n> [[a href=\"#b\"]]al1\n> al2[[/a]]",
            "<blockquote><p>&gt; deep<br />\n<a href=\"#b\">al1<br />\nal2</a></p></blockquote>",
        ),
        (
            "ctrl-i382-unscored-plain-adj",
            "> deep\n> [[a href=\"#b\"]]al1\n> al2[[/a]]",
            "<blockquote><p>deep<br />\n<a href=\"#b\">al1<br />\nal2</a></p></blockquote>",
        ),
        (
            "ctrl-i382-two-scored-anchors",
            "> [[a_ href=\"#a\"]]one[[/a]]\n> [[a_ href=\"#b\"]]two[[/a]]",
            "<blockquote><a href=\"#a\">one</a><a href=\"#b\">two</a></blockquote>",
        ),
        (
            "ctrl-i382-after-heading",
            "> + heading\n> [[a_ href=\"#b\"]]al1[[/a]]",
            "<blockquote><h1 id=\"toc0\"><span>heading</span></h1><a href=\"#b\">al1</a></blockquote>",
        ),
        (
            "ctrl-i382-after-hr",
            "> ----\n> [[a_ href=\"#b\"]]al1[[/a]]",
            "<blockquote><hr><a href=\"#b\">al1</a></blockquote>",
        ),
        (
            "ctrl-i382-toplevel-after-bq",
            "> quote\n\n[[a_ href=\"#b\"]]top[[/a]]",
            "<blockquote><p>quote</p></blockquote><a href=\"#b\">top</a>",
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr52_align_crossing_across_blockquote_break_parity() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "cd01-quoted-open-break-quoted-close",
            "PROBE-cd01\n\n> [[=]]\n> first\n> last\n\n> [[/=]]\n[[div class=\"blockquote\"]]\nnext\n[[/div]]",
            "<p>PROBE-cd01</p><blockquote><div style=\"text-align: center;\"><p>first<br />\nlast</p></div></blockquote><div class=\"blockquote\"><p>next</p></div>",
        ),
        (
            "cd05-left-align-crossing",
            "PROBE-cd05\n\n> [[<]]\n> first\n\n> [[/<]]\nafter",
            "<p>PROBE-cd05</p><blockquote><div style=\"text-align: left;\"><p>first</p></div></blockquote><p>after</p>",
        ),
        (
            "cd07-crossing-no-following-div",
            "PROBE-cd07\n\n> [[=]]\n> first\n\n> [[/=]]\nafter",
            "<p>PROBE-cd07</p><blockquote><div style=\"text-align: center;\"><p>first</p></div></blockquote><p>after</p>",
        ),
        (
            "ctrl-right-align-crossing",
            "> [[>]]\n> first\n\n> [[/>]]\nafter",
            "<blockquote><div style=\"text-align: right;\"><p>first</p></div></blockquote><p>after</p>",
        ),
        (
            "ctrl-justify-align-crossing",
            "> [[==]]\n> first\n\n> [[/==]]\nafter",
            "<blockquote><div style=\"text-align: justify;\"><p>first</p></div></blockquote><p>after</p>",
        ),
        (
            "ctrl-cd02-same-run",
            "> [[=]]\n> first\n> [[/=]]\nafter",
            "<blockquote><div style=\"text-align: center;\"><p>first</p></div></blockquote><p>after</p>",
        ),
        (
            "ctrl-cd03-unquoted-open-quoted-close",
            "[[=]]\nfirst\n> [[/=]]\nafter",
            "<div style=\"text-align: center;\"><p>first</p></div><p>after</p>",
        ),
        (
            "ctrl-cd08-spaced-nested-stays-literal",
            "> > [[=]]\n> > first\n\n> > [[/=]]\nafter",
            "<blockquote><p>&gt; [[=]]<br />\n&gt; first</p></blockquote><blockquote><p>&gt; [[/=]]</p></blockquote><p>after</p>",
        ),
        (
            "ctrl-tight-nested-crossing",
            ">> [[=]]\n>> first\n\n>> [[/=]]\nafter",
            "<blockquote><blockquote><div style=\"text-align: center;\"><p>first</p></div></blockquote></blockquote><p>after</p>",
        ),
        (
            "ctrl-double-space-prefix-stays-literal",
            ">  [[=]]\n> first\n\n>  [[/=]]\nafter",
            "<blockquote><p>[[=]]<br />\nfirst</p></blockquote><blockquote><p>[[/=]]</p></blockquote><p>after</p>",
        ),
        (
            "ctrl-mid-unquoted-paragraph",
            "> [[=]]\n> first\n\nmiddle\n\n> [[/=]]\nafter",
            "<blockquote><div style=\"text-align: center;\"><p>first</p></div></blockquote><p>middle</p><p>after</p>",
        ),
        (
            "ctrl-second-quote-has-text",
            "> [[=]]\n> first\n\n> second\n> [[/=]]\nafter",
            "<blockquote><div style=\"text-align: center;\"><p>first</p></div></blockquote><blockquote><p>second</p></blockquote><p>after</p>",
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr37_and_refcorr57_degenerate_deflist_in_blockquote() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        ("refcorr37-d7-quote-only-term", "> : term", ""),
        (
            "refcorr37-d8-quote-term-context",
            "> normal\n> : term",
            "<blockquote>normal<br /></blockquote>",
        ),
        (
            "refcorr57-t4-colon-in-blockquote",
            "> first T4\n> : | second T4\n> third T4\n\nafter T4",
            "<blockquote>first T4<br />\n<p>third T4</p></blockquote><p>after T4</p>",
        ),
        (
            "refcorr57-t5-blockquote-break-before-signature",
            "> first T5\n> : )\n> signature T5\n\nafter T5",
            "<blockquote>first T5<br />\n<p>signature T5</p></blockquote><p>after T5</p>",
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr59_crossline_raw_in_blockquote() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let spaces_32 = " ".repeat(32);
    let entities_32 = "&#32;".repeat(32);
    let e1_input = format!("> @@{spaces_32}\n@@(05/02/2022)\n> tail E1");
    let e1_expected = format!(
        "<blockquote><p><span style=\"white-space: pre-wrap;\">{entities_32}</span> (05/02/2022)<br />\ntail E1</p></blockquote>"
    );
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr59-e1-crossline-spaces-inside-quote",
            &e1_input,
            &e1_expected,
        ),
        (
            "refcorr59-e3-crossline-one-space-inside-quote",
            "> @@ \n@@(05/02/2022)\n> tail E3",
            "<blockquote><p><span style=\"white-space: pre-wrap;\">&#32;</span> (05/02/2022)<br />\ntail E3</p></blockquote>",
        ),
        (
            "refcorr59-e4-crossline-no-space-inside-quote",
            "> @@\n@@(05/02/2022)\n> tail E4",
            "<blockquote><p>(05/02/2022)<br />\ntail E4</p></blockquote>",
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr110_hoisted_loose_and_deg_upper_list() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr110-hoisted-loose-text",
            "> [[ol]]x\n[[li]]u[[/li]]\n[[/ol]]\n",
            "<blockquote><ol>\n<li style=\"list-style: none\">x</li>\n</ol></blockquote><ul>\n<li>u</li>\n<li style=\"list-style: none\"><br />\n\n",
        ),
        (
            "refcorr110-deg-blockquote-ol",
            ">> [[OL]]AFTER[[/OL]]",
            "<blockquote><blockquote>AFTER<br /></blockquote></blockquote>",
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr108_ak098_wrapped_and_blank_empty_list() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut input = source.to_owned();
        ftml::preprocess(&mut input);
        let tokenization = ftml::tokenize(&input);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr108-ak098-bare",
            "> [[ol]]\n[[/ol]]",
            "<ul>\n<li style=\"list-style: none\"><br />\n\n",
        ),
        (
            "refcorr108-ak098-wrapped",
            "[[div class=\"case-test\"]]\n> [[ol]]\n[[/ol]]\n[[/div]]",
            "<div class=\"case-test\"></div>",
        ),
        (
            "refcorr108-ctrl-bq-empty-ol-blank",
            "> [[ol]]\n\n[[/ol]]",
            "<ul>\n<li style=\"list-style: none\"><br />\n\n",
        ),
        (
            "refcorr108-bq-empty-ul-wrapped",
            "[[div class=\"case-test\"]]\n> [[ul]]\n[[/ul]]\n[[/div]]",
            "<div class=\"case-test\"></div>",
        ),
        (
            "refcorr108-bq-empty-ul-blank",
            "> [[ul]]\n\n[[/ul]]",
            "<br />\n",
        ),
        (
            "refcorr108-ctrl-bq-ol-x",
            "> [[ol]]x[[/ol]]",
            "<blockquote><ol>\n<li style=\"list-style: none\">x</li>\n</ol><br /></blockquote>",
        ),
        (
            "refcorr108-ctrl-bq-ul-li",
            "> [[ul]][[li]]x[[/li]][[/ul]]",
            "<blockquote><ul>\n<li>x</li>\n</ul><br /></blockquote>",
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr187_blockquote_boundary_between_li() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut input = source.to_owned();
        ftml::preprocess(&mut input);
        let tokenization = ftml::tokenize(&input);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "i419-min-01-bq-end-between-li",
            "> [[ul]]\n> [[li]] item 1 [[/li]]\n[[li]] outside bq [[/li]]\n[[/ul]]",
            "<blockquote><ul>\n<li>item 1</li>\n</ul></blockquote><ul>\n<li>outside bq</li>\n</ul><br />\n",
        ),
        (
            "i419-min-02-bq-start-between-li",
            "[[ol]]\n[[li]] before bq [[/li]]\n> [[li]] inside bq [[/li]]\n> [[/ol]]",
            "<ol>\n<li>before bq<blockquote><ul>\n<li>inside bq</li>\n</ul></blockquote></li>\n</ol><br />\n",
        ),
        (
            "i419-var-01-ol-bq-end",
            "> [[ol]]\n> [[li]] item 1 [[/li]]\n[[li]] outside bq [[/li]]\n[[/ol]]",
            "<blockquote><ol>\n<li>item 1</li>\n</ol></blockquote><ul>\n<li>outside bq</li>\n<li style=\"list-style: none\"><br />\n\n",
        ),
        (
            "i419-var-02-ul-bq-start",
            "[[ul]]\n[[li]] before bq [[/li]]\n> [[li]] inside bq [[/li]]\n> [[/ul]]",
            "<ul>\n<li>before bq<blockquote><ul>\n<li>inside bq</li>\n</ul><br /></blockquote>\n",
        ),
        (
            "i419-var-03-nested-bq-step-down",
            ">> [[ul]]\n>> [[li]] deep [[/li]]\n> [[li]] shallow [[/li]]\n> [[/ul]]",
            "<blockquote><blockquote><ul>\n<li>deep</li>\n</ul></blockquote><ul>\n<li>shallow</li>\n</ul><br /></blockquote>",
        ),
        (
            "i419-var-04-nested-bq-step-up",
            "> [[ul]]\n> [[li]] shallow [[/li]]\n>> [[li]] deep [[/li]]\n>> [[/ul]]",
            "<blockquote><ul>\n<li>shallow<blockquote><ul>\n<li>deep</li>\n</ul><br /></blockquote></li>\n</ul></blockquote>",
        ),
        (
            "i419-var-05-double-bq-exit",
            ">> [[ul]]\n>> [[li]] deep [[/li]]\n[[li]] outside [[/li]]\n[[/ul]]",
            "<blockquote><blockquote><ul>\n<li>deep</li>\n</ul></blockquote></blockquote><ul>\n<li>outside</li>\n</ul><br />\n",
        ),
        (
            "ctrl-i419-bq-end-blank-line",
            "> [[ul]]\n> [[li]] item 1 [[/li]]\n\n[[li]] outside bq [[/li]]\n[[/ul]]",
            "<blockquote><ul>\n<li>item 1</li>\n</ul></blockquote><ul>\n<li>outside bq</li>\n</ul><br />\n",
        ),
        (
            "i419-var-06-bq-start-blank-line",
            "[[ol]]\n[[li]] before bq [[/li]]\n\n> [[li]] inside bq [[/li]]\n> [[/ol]]",
            "<ol>\n<li>before bq<blockquote><ul>\n<li>inside bq</li>\n</ul></blockquote></li>\n</ol><br />\n",
        ),
        (
            "ctrl-i419-scored-ul-bq-end",
            "> [[ul_]]\n> [[li]] item 1 [[/li]]\n[[li]] outside bq [[/li]]\n[[/ul]]",
            "<blockquote><ul>\n<li>item 1</li>\n</ul></blockquote><ul>\n<li>outside bq</li>\n</ul>",
        ),
        (
            "ctrl-i419-loose-text-after-bq-end",
            "> [[ul]]\n> [[li]] item 1 [[/li]]\nloose text\n[[li]] outside bq [[/li]]\n[[/ul]]",
            "<blockquote><ul>\n<li>item 1</li>\n</ul></blockquote>\nloose text\n<ul>\n<li>outside bq</li>\n</ul><br />\n",
        ),
        (
            "ctrl-i419-ul-inside-bq-no-cross",
            "> [[ul]]\n> [[li]] item 1 [[/li]]\n> [[li]] item 2 [[/li]]\n> [[/ul]]",
            "<blockquote><ul>\n<li>item 1</li>\n<li>item 2</li>\n</ul><br /></blockquote>",
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), *expected, "case {case_id}");
    }
}

#[test]
fn wikidot_demoted_indented_list_marker_collapses_whitespace_runs() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut source = source.to_owned();
        ftml::preprocess(&mut source);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "ak-065-numbered-double-space",
            ">  #  ##red|1##",
            r#"<blockquote><p># <span style="color: red">1</span></p></blockquote>"#,
        ),
        (
            "numbered-triple-space",
            ">  #   x",
            "<blockquote><p># x</p></blockquote>",
        ),
        (
            "numbered-tab",
            ">  #	##red|1##",
            r#"<blockquote><p># <span style="color: red">1</span></p></blockquote>"#,
        ),
        (
            "bullet-double-space",
            ">  *  ##red|1##",
            r#"<blockquote><p>* <span style="color: red">1</span></p></blockquote>"#,
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr283_deflist_and_span_bridge_scored_anchor_unwraps_blockquote() {
    let render = |source: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess(&mut source);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "rc283-01-deflist-next-line-scored-anchor",
            ": T1 : V1\n[[a_ href=\"/z7\"]]A1[[/a]]\n> Q1",
            "<dl>\n<dt>T1</dt>\n<dd>V1<a href=\"/z7\">A1</a></dd>\n</dl>\n<p>Q1</p>",
        ),
        (
            "rc283-02-deflist-inline-scored-anchor",
            ": T1 : V1[[a_ href=\"/z7\"]]A1[[/a]]\n> Q1",
            "<dl>\n<dt>T1</dt>\n<dd>V1<a href=\"/z7\">A1</a></dd>\n</dl>\n<p>Q1</p>",
        ),
        (
            "rc283-03-list-span-bridge-scored-anchor",
            "* L1\n[[span_]]S1[[/span]]\nX\n[[a_ href=\"/z7\"]]A1[[/a]]\n> Q1",
            "<ul>\n<li>L1<span>S1</span>X<a href=\"/z7\">A1</a></li>\n</ul><p>Q1</p>",
        ),
        (
            "rc283-09-chained-span-bridges-utf8",
            "* 項目\n[[span_]]S1[[/span]]\nX\n[[span_]]S2[[/span]]\nY\n[[a_ href=\"/z7\"]]A1[[/a]]\n> 引用",
            "<ul>\n<li>項目<span>S1</span>X<span>S2</span>Y<a href=\"/z7\">A1</a></li>\n</ul><p>引用</p>",
        ),
        (
            "rc283-10-deflist-blank-line-scored-anchor",
            ": T1 : V1\n\n[[a_ href=\"/z7\"]]A1[[/a]]\n> Q1",
            "<dl>\n<dt>T1</dt>\n<dd>V1<a href=\"/z7\">A1</a></dd>\n</dl>\n<p>Q1</p>",
        ),
        (
            "rc283-12-control-unscored-anchor-keeps-blockquote",
            ": T1 : V1\n[[a href=\"/z7\"]]A1[[/a]]\n> Q1",
            "<dl>\n<dt>T1</dt>\n<dd>V1</dd>\n</dl>\n<p><a href=\"/z7\">A1</a></p><blockquote><p>Q1</p></blockquote>",
        ),
    ];

    for (case_id, input, expected) in cases {
        assert_eq!(render(input), expected, "case {case_id}");
    }
}

#[test]
fn wikidot_refcorr297_298_299_pipe_table_scored_inline_blockquote_parity() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let tbl_ab = "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>";
    let tbl_cd = "<table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table>";
    for (id, input, want) in [
        (
            "rc297-07",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> after",
            format!("<blockquote>{tbl_ab}</blockquote>"),
        ),
        (
            "rc297-11",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]] tail",
            format!("<blockquote>{tbl_ab}</blockquote>"),
        ),
        (
            "rc298-01",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> deeper",
            format!("<blockquote>{tbl_ab}<p>deeper</p></blockquote>"),
        ),
        (
            "rc298-02",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> deeper\n> back",
            format!("<blockquote>{tbl_ab}<p>deeper</p></blockquote><p>back</p>"),
        ),
        (
            "rc298-04",
            "> || c || d ||\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n>\n> after",
            format!("<blockquote>{tbl_cd}</blockquote>"),
        ),
        (
            "rc298-10",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2[[/a]]",
            format!("<blockquote>{tbl_ab}\nline2</blockquote>"),
        ),
        (
            "rc298-11",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2\n> line3[[/a]]",
            format!("<blockquote>{tbl_ab}\nline2<br />\nline3</blockquote>"),
        ),
        (
            "rc298-16",
            "> || a || b ||\n> [[span_]]s1[[/span]]\n>> deeper",
            format!("<blockquote>{tbl_ab}<p>deeper</p></blockquote>"),
        ),
        (
            "rc299-08",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> \n> \n> after_sp",
            format!("<blockquote>{tbl_ab}</blockquote>"),
        ),
    ] {
        assert_eq!(render(input), want, "case: {id}");
    }
}

#[test]
fn wikidot_refcorr300_301_blockquote_scored_anchor_parity() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("> : term : [[a_ href=\"https://example.com\"]]lk[[/a]]\n> next"),
        "<blockquote><dl>\n<dt>term</dt>\n<dd><a href=\"https://example.com\">lk</a>next</dd>\n</dl>\n</blockquote>",
    );
    assert_eq!(
        render("> [[note]]\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[/note]]"),
        "<blockquote><p>[[note]]<a href=\"https://example.com\">lk</a>[[/note]]</p></blockquote>",
    );
    assert_eq!(
        render(
            "> [[div]]\n> body\n>\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> [[/div]]"
        ),
        "<blockquote><div><p>body<a href=\"https://example.com\">lk</a></p></div></blockquote>",
    );
    assert_eq!(
        render("> prev\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n> : t2 : d2"),
        "<blockquote><p>prev<a href=\"https://example.com\">lk2</a>: t2 : d2</p></blockquote>",
    );
}

#[test]
fn wikidot_nested_bq_explicit_list_step_down_prose() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |source: &str| {
        let mut text = source.to_string();
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokens = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render(">> [[ol]]\n>> [[li]]x\n> [[/li]]\n> mid\n[[/ol]]\nafter"),
        "<blockquote><blockquote><ol>\n<li>x</li>\n</ol></blockquote><p>mid</p></blockquote><ul>\n<li style=\"list-style: none\">after \n",
    );
    assert_eq!(
        render(">> [[ul]]\n>> [[li]]x\n> [[/li]]\n> mid\n[[/ul]]\nafter"),
        "<blockquote><blockquote><ul>\n<li>x</li>\n</ul></blockquote><p>mid</p></blockquote>\nafter",
    );
    assert_eq!(
        render(">> [[ol]]\n>> [[li]]x\n> [[/li]]\n> mid1\n> \n> mid2\n[[/ol]]\nafter"),
        "<blockquote><blockquote><ol>\n<li>x</li>\n</ol></blockquote><p>mid1</p><p>mid2</p></blockquote><ul>\n<li style=\"list-style: none\">after \n",
    );
    assert_eq!(
        render("> [[ul]]\n> [[li]]one[[/li]]\n[[/ul]]\nafter"),
        "<blockquote><ul>\n<li>one</li>\n</ul></blockquote>\nafter",
    );
    assert_eq!(
        render(">> [[ol]]\n>> [[li]]x\n> [[/li]]\n[[/ol]]\nafter"),
        "<blockquote><blockquote><ol>\n<li>x</li>\n</ol></blockquote></blockquote><ul>\n<li style=\"list-style: none\">after\n",
    );
    assert_eq!(
        render(">> [[ul]]\n>> [[li]]x\n> [[/li]]\n[[/ul]]\nafter"),
        "<blockquote><blockquote><ul>\n<li>x</li>\n</ul></blockquote></blockquote>\nafter",
    );
    assert_eq!(
        render(">> a\\\n[[a_ href=\"https://example.com\"]]\nb\n[[/a]]"),
        "<blockquote><blockquote>a <a href=\"https://example.com\"></a></blockquote></blockquote><a href=\"https://example.com\">b</a>",
    );
    assert_eq!(
        render("> q1 [[a_ href=\"#a1\"]]\n> q2\n* li1\n[[/a]]\n> q3"),
        "<blockquote><p>q1 <a href=\"#a1\">q2</a></p></blockquote><ul>\n<li><a href=\"#a1\">li1</a></li>\n</ul><p>q3</p>",
    );
    assert_eq!(
        render("> q1 [[a_ href=\"#a1\"]]\n> q2\n# li1\n[[/a]]\n> q3"),
        "<blockquote><p>q1 <a href=\"#a1\">q2</a></p></blockquote><ol>\n<li><a href=\"#a1\">li1</a></li>\n</ol><p>q3</p>",
    );
    assert_eq!(
        render("> q1 [[a_ href=\"https://example.com\"]]\n----\n[[/a]]\n> q2"),
        "<blockquote>q1 <a href=\"https://example.com\"></a></blockquote><hr><blockquote><p>q2</p></blockquote>",
    );
    assert_eq!(
        render("> q1 [[a_ href=\"https://example.com\"]]\n~~~~<\n[[/a]]\n\nend"),
        "<blockquote>q1 <a href=\"https://example.com\"></a></blockquote><div style=\"clear:left; height: 0px; font-size: 1px\"><a href=\"https://example.com\"></a></div>\nend",
    );
    assert_eq!(
        render(
            "> q1\n> [[a_ href=\"https://example.com/1\"]]\n> ++ H2\n> ----\n> [[/a]]\n\nend"
        ),
        "<blockquote>q1 <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>H2</span></a></h2><hr></blockquote><p>end</p>",
    );
    assert_eq!(
        render(
            "> q1\n> [[a_ href=\"https://example.com/1\"]]\n> ++ H2\n> ~~~~\n> [[/a]]\n\nend"
        ),
        "<blockquote>q1 <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>H2</span></a></h2><div style=\"clear:both; height: 0px; font-size: 1px\"><a href=\"https://example.com/1\"></a></div></blockquote><p>end</p>",
    );
    assert_eq!(
        render(
            "> q1\n> [[a_ href=\"https://example.com/1\"]]\n> ++ H2\n> ----\n> [[/a]]\n> q2\n\nend"
        ),
        "<blockquote>q1 <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>H2</span></a></h2><hr>q2</blockquote><p>end</p>",
    );
}

#[test]
fn wikidot_blockquote_bare_empty_line_inside_quoted_block_vanishes() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let tab = render(
        "> [[tabview]]\n> [[tab A]]\n> * one\n> * two\n>\n> * three\n> [[/tab]]\n> [[/tabview]]",
    );
    assert_eq!(tab.matches("<ul>").count(), 1, "{tab}");
    assert!(tab.contains("<li>three</li>"), "{tab}");

    let collapsible = render("> [[collapsible]]\n> body\n>\n> more\n> [[/collapsible]]");
    assert!(
        collapsible.contains("<p>body<br />\nmore</p>"),
        "{collapsible}"
    );

    let spaced = render("> [[div]]\n> first\n> \n> second\n> [[/div]]");
    assert!(spaced.contains("<p>first</p>"), "{spaced}");
    assert!(spaced.contains("<p>second</p>"), "{spaced}");
}

#[test]
fn wikidot_blockquote_text_before_quoted_collapsible_wraps() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let html =
        render("> intro\n>\n> [[collapsible]]\n> body\n> [[/collapsible]]\n>\n> outro");
    assert!(html.contains("<p>intro</p>"), "{html}");
    assert!(html.contains("<br />\noutro</blockquote>"), "{html}");
}

#[test]
fn wikidot_blockquote_collapsible_inside_quoted_div_break_seams() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let html = render(
        "> [[div]]\n> intro\n> [[collapsible]]\n> body\n> [[/collapsible]]\n> outro\n> [[/div]]",
    );
    assert!(html.contains("<p>intro</p>"), "{html}");
    assert!(!html.contains("<p>intro<br />"), "{html}");
    assert!(html.contains("<br />\noutro</div>"), "{html}");
    assert!(!html.contains("<p><br />"), "{html}");

    let tab = render(
        "> [[tabview]]\n> [[tab A]]\n> intro\n> [[collapsible]]\n> body\n> [[/collapsible]]\n> [[/tab]]\n> [[/tabview]]",
    );
    assert!(tab.contains("<p>intro</p>"), "{tab}");
}

#[test]
fn wikidot_blockquote_indented_list_marker_after_prose_stays_literal() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let tab = render(
        "> [[tabview]]\n> [[tab A]]\n> * one\n>   continuation\n>  * nested\n> [[/tab]]\n> [[/tabview]]",
    );
    assert!(tab.contains("<p>continuation<br />\n* nested</p>"), "{tab}");
    assert_eq!(tab.matches("<ul>").count(), 1, "{tab}");

    let div = render("> [[div]]\n> intro\n>  * nested\n> [[/div]]");
    assert!(div.contains("<p>intro<br />\n* nested</p>"), "{div}");

    let nested = render(
        "> [[tabview]]\n> [[tab A]]\n> * one\n>  * nested\n> [[/tab]]\n> [[/tabview]]",
    );
    assert_eq!(nested.matches("<ul>").count(), 2, "{nested}");
    assert!(nested.contains("<li>nested</li>"), "{nested}");

    for (source, literal) in [
        ("> [[div]]\n> intro\n>  #\titem\n> [[/div]]", "# item"),
        ("> [[div]]\n> intro\n>  *\titem\n> [[/div]]", "* item"),
        ("> [[div]]\n> intro\n>  *\n> [[/div]]", "*"),
        ("> [[div]]\n> intro\n>  #\n> [[/div]]", "#"),
    ] {
        let html = render(source);
        let expected = format!("<p>intro<br />\n{literal}</p>");
        assert!(html.contains(&expected), "{html}");
    }
}

#[test]
fn wikidot_blockquote_align_and_list_space_padded_br_seams() {
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_string();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("> [[=]]\n> a\n> [[/=]]\n> Body text.\n> \n> [[<]]\n> b\n> [[/<]]"),
        "<blockquote><div style=\"text-align: center;\"><p>a</p></div><br />\nBody text.<div style=\"text-align: left;\"><p>b</p></div></blockquote>",
    );
    assert_eq!(
        render("> [[=]]\n> a\n> [[/=]]\n> Body text.\n> [[<]]\n> b\n> [[/<]]"),
        "<blockquote><div style=\"text-align: center;\"><p>a</p></div><br />\nBody text.<br />\n<div style=\"text-align: left;\"><p>b</p></div></blockquote>",
    );
    assert_eq!(
        render("> * a\n>  \n> b"),
        "<blockquote><ul>\n<li>a</li>\n</ul><p>b</p></blockquote>",
    );
    assert_eq!(
        render("> # a\n>  \n> b"),
        "<blockquote><ol>\n<li>a</li>\n</ol><p>b</p></blockquote>",
    );
    assert_eq!(
        render("> * a\n> \t\n> b"),
        "<blockquote><ul>\n<li>a</li>\n</ul><p>b</p></blockquote>",
    );
    assert_eq!(
        render("> * a\n>  \n>  \n> b"),
        "<blockquote><ul>\n<li>a</li>\n</ul><p>b</p></blockquote>",
    );
    assert_eq!(
        render("> * a\n>  \n> [[=]]\n> x\n> [[/=]]"),
        "<blockquote><ul>\n<li>a</li>\n</ul><div style=\"text-align: center;\"><p>x</p></div></blockquote>",
    );
    assert_eq!(
        render("> * a\n> \n>  \n> b"),
        "<blockquote><ul>\n<li>a</li>\n</ul><p><br />\nb</p></blockquote>",
    );
    assert_eq!(
        render("> * a\n>> nested\n>  \n> b"),
        "<blockquote><ul>\n<li>a</li>\n</ul><blockquote><p>nested</p></blockquote><p><br />\nb</p></blockquote>",
    );
    assert_eq!(
        render("> [[ul]]\n> [[li]]a[[/li]]\n> [[/ul]]\n>  \n> b"),
        "<blockquote><ul>\n<li>a</li>\n</ul><br />\nb</blockquote>",
    );
}
