use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::ParseErrorKind;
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

fn render(input: &str, layout: Layout) -> String {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn render_wikidot(raw_source: &str) -> String {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = raw_source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_div_keeps_trailing_raw_pair_paragraph_after_heading() {
    assert_eq!(
        render(
            "[[div]]\n+* Heading\n\n@@@@\n@@@@\n\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div><h1><span>Heading</span></h1><p><br /></p></div>",
    );
}

#[test]
fn wikidot_scored_div_keeps_trailing_raw_pair_break_after_heading() {
    assert_eq!(
        render(
            "[[div_]]\n+* Heading\n\n@@@@\n@@@@\n\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div><h1><span>Heading</span></h1><br />\n</div>",
    );
}

#[test]
fn wikidot_div_drops_trailing_single_raw_line_after_heading() {
    assert_eq!(
        render("[[div]]\n+* Heading\n\n@@@@\n[[/div]]", Layout::Wikidot,),
        "<div><h1><span>Heading</span></h1></div>",
    );
}

#[test]
fn wikidot_scored_div_drops_trailing_single_raw_line_after_heading() {
    assert_eq!(
        render("[[div_]]\n+* Heading\n\n@@@@\n[[/div]]", Layout::Wikidot,),
        "<div><h1><span>Heading</span></h1></div>",
    );
}

#[test]
fn wikidot_div_drops_trailing_single_raw_line_after_text() {
    assert_eq!(
        render(
            "[[div]]\n+* Heading\n\nlead text\n\n@@@@\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div><h1><span>Heading</span></h1><p>lead text</p></div>",
    );
}

#[test]
fn wikidot_div_keeps_trailing_raw_pair_with_adjacent_close() {
    assert_eq!(
        render(
            "[[div]]\n+* Heading\n\n@@@@\n@@@@\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div><h1><span>Heading</span></h1><p><br /></p></div>",
    );
}

/// Live-pinned by refcorr354 br19 (saved page wpr-261215-yrbf-br-19): a
/// div whose whole body is whitespace-only raw spans keeps the empty
/// paragraph those placeholders form on live.
#[test]
fn wikidot_div_keeps_empty_paragraph_from_raw_only_body() {
    assert_eq!(
        render("[[div]]\n@@\n@@ @@\n@@\n[[/div]]", Layout::Wikidot,),
        "<div><p></p></div>",
    );
    assert_eq!(
        render("[[div]]\n@@x@@\n[[/div]]", Layout::Wikidot),
        "<div><p><span style=\"white-space: pre-wrap;\">x</span></p></div>",
    );
}

#[test]
fn wikidot_scored_div_keeps_trailing_raw_pair_break_with_adjacent_close() {
    assert_eq!(
        render(
            "[[div_]]\n+* Heading\n\n@@@@\n@@@@\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div><h1><span>Heading</span></h1><br />\n</div>",
    );
}

#[test]
fn wikidot_scored_div_keeps_trailing_raw_pair_break() {
    assert_eq!(
        render(
            "[[div_]]\nsome text\n\n@@@@\n@@@@\n\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div>some text<br />\n</div>",
    );
}

#[test]
fn wikidot_scored_div_drops_trailing_single_raw_line() {
    assert_eq!(
        render("[[div_]]\nsome text\n\n@@@@\n[[/div]]", Layout::Wikidot,),
        "<div>some text</div>",
    );
}

#[test]
fn wikidot_div_strips_closer_break_from_trailing_text_paragraph() {
    assert_eq!(
        render(
            "[[div]]\n+* Heading\n\nsome text\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div><h1><span>Heading</span></h1><p>some text</p></div>",
    );
}

#[test]
fn wikidot_div_drops_the_preceding_line_break_unlike_embed() {
    assert_eq!(
        render("text\n[[div]]\nx\n[[/div]]", Layout::Wikidot),
        "<p>text</p><div><p>x</p></div>",
    );
}

#[test]
fn wikidot_div_trims_trailing_class_whitespace_only_in_legacy_layout() {
    let input = "[[div class=\"box \"]]\nbody\n[[/div]]";

    assert_eq!(
        render(input, Layout::Wikidot),
        "<div class=\"box\"><p>body</p></div>",
    );
    assert_eq!(
        render(input, Layout::Wikijump),
        "<div class=\"box \"><p>body</p></div>",
    );
}

#[test]
fn wikidot_div_closes_at_closer_on_quote_line() {
    let source = "[[div]]\nbody text\n> quoted line [[/div]]\nafter text";
    assert_eq!(
        render_preprocessed_wikidot(source),
        "<div><p>body text</p><blockquote><p>quoted line</p></blockquote></div><br />\nafter text",
    );

    let source = "[[div]]\nbody text\n> [[/div]]\nafter text";
    assert_eq!(
        render_preprocessed_wikidot(source),
        "<div><p>body text</p></div><p>after text</p>",
    );
}

fn render_preprocessed_wikidot_allowing_errors(source: &str) -> String {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_div_head_check_does_not_panic_on_multibyte_line() {
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(
            "このテーマの説明文です。[[div]]\nbody\n[[/div]]",
        ),
        "このテーマの説明文です。\n<div><p>body</p></div>",
    );
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(
            "このテーマの説明文です。[[div_]]\nbody\n[[/div]]",
        ),
        "このテーマの説明文です。\n<div>body</div>",
    );
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(
            "このテーマの説明文です。{{[[div]]}}\nbody",
        ),
        "<p>このテーマの説明文です。<tt>[[div]]</tt><br />\nbody</p>",
    );
}

#[test]
fn wikidot_div_unbalanced_fallback_keeps_raw_join_and_literal_opener() {
    let source = concat!(
        "[[div]]inline[[/div]]\n",
        "\n",
        "\n",
        "[[div]]inline, closing tag is on a new line\n",
        "[[/div]]\n",
        "\n",
        "\n",
        "\n",
        "[[div]]\n",
        "[[div]]\n",
        "div opening tag is missing\n",
        "[[/div]]\n",
        "[[/div]]\n",
        "[[/div]]\n",
        "\n",
        "\n",
        "\n",
        "[[div]]\n",
        "[[div]]\n",
        "[[div]]\n",
        "div closing tag is missing\n",
        "[[/div]]\n",
        "[[/div]]\n",
    );
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        concat!(
            "[[div]]inline[[/div]]",
            "[[div]]inline, closing tag is on a new line<br />\n",
            "[[/div]]\n",
            "<div><div><p>div opening tag is missing</p></div></div><br />\n",
            "[[/div]]\n",
            "<div><div><p>[[div]]<br />\n",
            "div closing tag is missing</p></div></div>",
        ),
    );
}

#[test]
fn wikidot_failed_div_lines_share_one_paragraph() {
    let source = "[[div]]inline[[/div]]\n\n\n[[div]]inline[[/div]]\n";
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        "<p>[[div]]inline[[/div]][[div]]inline[[/div]]</p>",
    );
}

#[test]
fn wikidot_failed_div_lines_wrap_when_no_real_div_is_adjacent() {
    let source = concat!(
        "[[div]]inline[[/div]]\n",
        "\n",
        "\n",
        "[[div]]inline, closing tag is on a new line\n",
        "[[/div]]\n",
    );
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        concat!(
            "<p>[[div]]inline[[/div]]",
            "[[div]]inline, closing tag is on a new line<br />\n",
            "[[/div]]</p>",
        ),
    );

    let source = "[[div]]inline, closing tag is on a new line\n[[/div]]\n";
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        concat!(
            "<p>[[div]]inline, closing tag is on a new line<br />\n",
            "[[/div]]</p>",
        ),
    );

    let source = concat!(
        "[[div]]inline, closing tag is on a new line\n",
        "[[/div]]\n",
        "\n",
        "\n",
        "[[div]]inline[[/div]]\n",
    );
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        concat!(
            "<p>[[div]]inline, closing tag is on a new line<br />\n",
            "[[/div]][[div]]inline[[/div]]</p>",
        ),
    );
}

#[test]
fn wikidot_failed_div_line_wraps_away_from_real_div_blocks() {
    let source = concat!(
        "[[div]]\n",
        "x\n",
        "[[/div]]\n",
        "\n",
        "\n",
        "plain text\n",
        "\n",
        "\n",
        "[[div]]inline[[/div]]\n",
    );
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        concat!(
            "<div><p>x</p></div>",
            "<p>plain text</p>",
            "<p>[[div]]inline[[/div]]</p>",
        ),
    );

    let source = "BEFORE\n\n[[div]]inline[[/div]]\n\n\nafter text\n";
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        "<p>BEFORE</p><p>[[div]]inline[[/div]]</p><p>after text</p>",
    );
}

#[test]
fn wikidot_failed_div_lines_stay_bare_next_to_a_real_div() {
    let source = concat!(
        "[[div]]inline[[/div]]\n",
        "\n",
        "\n",
        "[[div]]inline[[/div]]\n",
        "\n",
        "\n",
        "[[div]]\n",
        "x\n",
        "[[/div]]\n",
    );
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        "[[div]]inline[[/div]][[div]]inline[[/div]]\n<div><p>x</p></div>",
    );
}

#[test]
fn wikidot_sibling_divs_do_not_count_as_nesting() {
    let source = format!("[[div]]\n{}[[/div]]", "[[div]]\nx\n[[/div]]\n".repeat(200),);
    let html = render_preprocessed_wikidot(&source);
    assert_eq!(html.matches("<div>").count(), 201);
    assert!(!html.contains("[["), "{html}");
}

#[test]
fn wikidot_div_excess_nested_opener_stays_literal() {
    let source = "[[div]]\n[[div]]\nx\n[[/div]]\n";
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        "<div><p>[[div]]<br />\nx</p></div>",
    );
}

#[test]
fn wikidot_div_excess_opener_after_blank_line_stays_literal() {
    let source = "[[div]]\na\n\n[[div]]\nb\n[[/div]]\n";
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        "<div><p>a</p><p>[[div]]<br />\nb</p></div>",
    );
}

#[test]
fn wikidot_div_surplus_close_stays_in_its_own_stream_region() {
    let source = "[[div]]\nx\n[[/div]]\n[[/div]]\n[[div]]\n[[div]]\ny\n[[/div]]\n";
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        "<div><p>x</p></div><br />\n[[/div]]<div><p>[[div]]<br />\ny</p></div>",
    );
}

#[test]
fn wikidot_div_deficit_opener_inside_open_region_stays_literal() {
    let source = "[[div]]\n[[div]]\nx\n[[/div]]\n[[div]]\ny\n[[/div]]\n";
    assert_eq!(
        render_preprocessed_wikidot_allowing_errors(source),
        "<div><div><p>x</p></div>\n[[div]]<br />\ny</div>",
    );
}

#[test]
fn wikidot_div_crossed_center_close_keeps_following_div() {
    let source = concat!(
        "[[=]]\n",
        "[[collapsible]]\n",
        "[[/=]]\n",
        "[[div]]\n",
        "INNER\n",
        "[[/div]]\n",
        "[[/collapsible]]\n",
    );
    let html = render_preprocessed_wikidot(source);
    assert!(html.contains("<div><p>INNER</p></div>"), "{html}");
    assert!(!html.contains("[[div]]"), "{html}");
}

#[test]
fn wikidot_continuation_before_a_div_preserves_its_block_boundary() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = concat!(
        "[[div id=\"outer\"]]\n",
        "[[a href=\"x\"]]x[[/a]]\\\n",
        "[[div_ class=\"image\"]]\n",
        "x\n",
        "[[/div]]\n",
        "[[/div]]",
    )
    .to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<div id=\"u-outer\"><a href=\"x\">x</a>\n<div class=\"image\">x</div></div>",
    );
}

#[test]
fn wikidot_continuation_before_a_div_like_name_remains_inline() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = concat!(
        "[[a href=\"x\"]]x[[/a]]\\\n",
        "[[division]]\n",
        "x\n",
        "[[/div]]",
    )
    .to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(!errors.is_empty());
    assert_eq!(
        html,
        "<p><a href=\"x\">x</a>[[division]]<br />\nx<br />\n[[/div]]</p>",
    );
}

#[test]
fn wikidot_exact_div_names_discard_malformed_arguments() {
    for (name, normal, continued) in [
        (
            "div",
            "<p>before</p><div><p>x</p></div><br />\nafter",
            "<a href=\"x\">x</a>\n<div><p>x</p></div>",
        ),
        (
            "div_",
            "<p>before</p><div>x</div><br />\nafter",
            "<a href=\"x\">x</a>\n<div>x</div>",
        ),
    ] {
        let normal_source =
            format!("before\n[[{name} @=\"value\"]]\nx\n[[/div]]\nafter",);
        assert_eq!(render_preprocessed_wikidot(&normal_source), normal);

        let continued_source =
            format!("[[a href=\"x\"]]x[[/a]]\\\n[[{name} @=\"value\"]]\nx\n[[/div]]",);
        assert_eq!(render_preprocessed_wikidot(&continued_source), continued,);
    }

    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let mut source = "before\n[[div @=\"value\"]]\nx\n[[/div]]\nafter".to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(
        errors
            .iter()
            .any(|error| { error.kind() == ParseErrorKind::BlockMalformedArguments })
    );
    assert!(html.contains("[[div @=&quot;value&quot;]]"), "{html}");
    assert!(!html.contains("<div>"), "{html}");
}

fn render_preprocessed_wikidot(source: &str) -> String {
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
fn wikidot_div_drops_the_terminal_break_after_a_nested_list() {
    let input = concat!(
        "[[div id=\"fruit\" class=\"box\"]]\n",
        "  [[ul]]\n",
        "    [[li]] 1  [[/li]]\n",
        "    [[li]] 2  [[/li]]\n",
        "  [[/ul]]\n",
        "[[/div]]",
    );

    assert_eq!(
        render(input, Layout::Wikidot),
        "<div id=\"u-fruit\" class=\"box\"><ul>\n<li>1</li>\n<li>2</li>\n</ul></div>",
    );
    assert_eq!(
        render(input, Layout::Wikijump),
        "<div class=\"box\" id=\"fruit\"><ul><li>1 </li><li>2 </li></ul></div>",
    );
}

#[test]
fn quoted_multiline_div_with_quoted_close_remains_native_and_bounded() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        "> [[div style=\"font-weight: bold;\"]]\n",
        "> First quoted line.\n",
        "> \n",
        "> Second quoted line.\n",
        "> [[/div]]\n",
    );
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<blockquote><div style=\"font-weight: bold;\"><p>First quoted line.</p><p>Second quoted line.</p></div></blockquote>",
    );
}

#[test]
fn quoted_inline_div_remains_literal_like_wikidot() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "> [[div class=\"notice\"]]Quoted body.[[/div]]\n";
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(!errors.is_empty());
    assert_eq!(
        html,
        "<blockquote><p>[[div class=&quot;notice&quot;]]Quoted body.[[/div]]</p></blockquote>",
    );
}

#[test]
fn inline_div_remains_literal_in_wikidot_layout() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "[[div id=\"credit-view\"]]X[[/div]]";
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(
        !errors.is_empty(),
        "literal fallback should retain diagnostics"
    );
    assert_eq!(html, "<p>[[div id=&quot;credit-view&quot;]]X[[/div]]</p>",);
}

#[test]
fn prose_adjacent_inline_div_remains_one_literal_paragraph() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "BEFORE|[[div]]X[[/div]]|AFTER";
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html, "<p>BEFORE|[[div]]X[[/div]]|AFTER</p>");
}

#[test]
fn wikidot_divs_follow_inline_list_and_div_closers() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for row_count in [1, 2] {
        let mut input = String::new();
        for _ in 0..row_count {
            input.push_str(
                "[[div_ class=\"colmod-block\"]]\n\
                     [[ul]][[li class=\"folded\"]][[ul]]_[[/ul]][[div class=\"colmod-link-top\"]]\n\
                     [[div_ class=\"foldable-list-container\"]]\n\
                     link[[/div]][[/div]][[div class=\"colmod-content\"]]\n",
            );
        }
        for _ in 0..row_count {
            input.push_str(
                "[[/div]][[div]]\n\
                     [[div_ class=\"foldable-list-container\"]]\n\
                     link[[/div]][[/div]][[/li]][[/ul]][[/div]]\n",
            );
        }

        let tokenization = ftml::tokenize(&input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("colmod-link-top").count(), row_count);
        assert_eq!(html.matches("colmod-content").count(), row_count);
        assert_eq!(
            html.matches("foldable-list-container").count(),
            row_count * 2,
        );
        assert!(!html.contains("[[div"), "{html}");
        assert!(!html.contains("[[/div]]"), "{html}");
    }
}

#[test]
fn wikijump_unclosed_div_runs_fail_before_recursive_body_parsing() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    for closer_count in [0, 1, 2, 4] {
        let mut input = "[[div]]\n".repeat(256);
        input.push_str(&"[[/div]]\n".repeat(closer_count));
        let tokenization = ftml::tokenize(&input);
        ftml::reset_work();
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            ftml::work_units(),
            ftml::input_bytes(),
        );
        assert!(!errors.is_empty());
        assert!(!tree.elements.is_empty());
    }
}

#[test]
fn wikijump_malformed_div_fuzz_shape_reuses_nested_failure_cache() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let mut input = "[[div]]\n".repeat(6);
    input.push_str("\u{1}\0\0\0\0\0\0\u{2}");
    input.push_str(&"[[div]]\n".repeat(25));
    input.push_str("[[div][[tabview]][div]]\n");
    input.push_str(&"[[div]]\n".repeat(3));
    input.push_str("[d[iv]]\n");
    input.push_str(&"[[div]]\n".repeat(15));
    input.push('\u{13}');
    input.push_str(&"[[div]]\n".repeat(3));
    input.push_str("/div]]\n");
    input.push_str(&"[[/div]]\n".repeat(13));

    let tokenization = ftml::tokenize(&input);
    ftml::reset_work();
    let (_tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    assert!(!errors.is_empty());
}

#[test]
fn unclosed_normal_div_lines_remain_in_a_paragraph() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "[[div]]\n[[div]]\n[[div]]";
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(
        errors.iter().any(|error| {
            error.rule() == "block-div"
                && error.kind() == ParseErrorKind::BlockExpectedEnd
        }),
        "{errors:#?}",
    );
    assert_eq!(html, "<p>[[div]]<br />\n[[div]]<br />\n[[div]]</p>");
}

#[test]
fn quoted_scored_div_closes_without_absorbing_following_page() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        "> [[div_ class=\"notice\"]]\n",
        "> body\n",
        "> [[/div]]\n",
        "following page\n",
    );
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("<div class=\"notice\">body</div>"), "{html}");
    assert!(html.contains("following page"), "{html}");
    assert!(!html.contains("[[/div]]"), "{html}");
    let div_end = html.find("</div>").expect("div close missing");
    let following = html.find("following page").expect("following text missing");
    assert!(div_end < following, "{html}");
}

#[test]
fn wikidot_div_underscore_failed_align_head_stays_byte_contiguous() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!(
        "[[div_]]\n",
        "[[note]]\n",
        "n\n",
        "[[/note]]\n",
        "[[=]]\n",
        "m\n",
        "[[/=]]\n",
        "[[/div]]",
    );
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(!html.contains("[[\n"), "{html}");
    assert!(html.contains("[[=]]"), "{html}");
    assert!(html.contains("[[/=]]"), "{html}");
    let _ = tree;
}

#[test]
fn scored_div_does_not_accept_scored_close_in_wikidot_layout() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[div_]]\nbody\n[[/div_]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(!errors.is_empty());
    assert_eq!(html, "<p>[[div_]]<br />\nbody<br />\n[[/div_]]</p>");
}

#[test]
fn wikidot_scored_div_discards_formatting_breaks_around_nested_divs() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!(
        "[[div_ class=\"outer\"]]\n",
        "    \t[[div_ class=\"left\"]]\n",
        "    \t\t[[span]]alpha[[/span]] [[span]]beta[[/span]]\n",
        "    \t[[/div]]\n",
        "    \t[[div_ class=\"empty\"]]\n",
        "    \t[[/div]]\n",
        "[[/div]]",
    );
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<div class=\"outer\"><div class=\"left\"><span>alpha</span> <span>beta</span></div><div class=\"empty\"></div></div>",
    );
}

#[test]
fn wikidot_nested_div_line_and_scored_paragraph_boundaries_match_live_dom() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!(
        "[[div]]\n",
        "cherry\n",
        "[[div id=\"tasty\"]]mango[[/div]]\n",
        "melon\n",
        "[[/div]]\n",
        "[[div_]][[/div]]\n",
        "[[div_ class=\"blockquote\"]]\n",
        "Apple\n",
        "[[/div]]\n",
        "[[div_]]Banana[[/div]]\n",
        "[[div_]]\n",
        "alpha\n\nbeta\n\ngamma\n",
        "[[/div]]",
    );
    let tokenization = ftml::tokenize(source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert_eq!(
        html,
        "<div><p>cherry</p><div id=\"u-tasty\"><p>melon</p></div><div class=\"blockquote\">Apple</div>\n[[div_]]Banana</div><div>alpha\n<p>beta</p>\ngamma</div>",
    );
}

#[test]
fn wikidot_inline_div_in_simple_table_cell_keeps_footnotes_and_formatting() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let tokenization = ftml::tokenize("|| [[div]]a[[footnote]]f[[/footnote]][[/div]] ||");
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(html.contains("class=\"footnoteref\""), "{html}");
    assert!(html.contains("class=\"footnotes-footer\""), "{html}");

    let tokenization = ftml::tokenize("|| [[div]]**a**[[/div]] ||");
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<table class=\"wiki-content-table\">\n<tr>\n<td>[[div]]<strong>a</strong>[[/div]]</td>\n</tr>\n</table>",
    );
}

// Live pin: https://sandbox-for-codex.wikidot.com/p4-link-typo-audit-20261208-135258-e80dd7fb
// (page_id 1470238813, rev 0, revision_id 1548881473, cases a04 + a05).
#[test]
fn wikidot_scored_anchor_in_div_absorbs_sibling_div_opener() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!(
        "[[div class=\"case-a04\"]]\n",
        "[[a_ href=\"#sec-1\" title=\"Tip\"]]scored body[[/a]]\n",
        "[[/div]]\n",
        "\n",
        "[[div class=\"case-a05\"]]\n",
        "[[a href=\"javascript:alert(1)\" onclick=\"alert(1)\" data-x=\"1\"]]js-bad[[/a]] [[a]]no-href[[/a]] [[a href=\"mailto:a@b.com\"]]mail[[/a]]\n",
        "[[/div]]",
    );
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<div class=\"case-a04\"><p><a data-x=\"1\" href=\"javascript:alert-1\">js-bad</a> ",
            "<a href=\"\">no-href</a> <a href=\"mailto:a@b.com\">mail</a></p></div>",
        ),
    );
}

#[test]
fn wikidot_div_unclosed_line_raw_does_not_hide_close_from_later_raw() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for (source, expected) in [
        (
            "[[div]]\n@@x\n[[/div]]\n@@ @@",
            "<div><p>@@x</p></div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
        ),
        (
            "[[div]]\n[!-- a@@ --]@@@@x\n[[/div]]\n@@ @@",
            "<div><p>[!&#8212; a<span style=\"white-space: pre-wrap;\">&#32;--]</span>@@x</p></div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
        ),
        (
            "[[div class=\"foo\"]]\n@@x\n[[/div]]\n@@ @@",
            "<div class=\"foo\"><p>@@x</p></div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
        ),
        (
            "[[div]]\n[[div]]\n@@x\n[[/div]]\n[[/div]]\n@@ @@",
            "<div><div><p>@@x</p></div></div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
        ),
        ("[[div]]\n@@x\n[[/div]] @@", "<div><p>@@x</p></div>\n@@"),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert_eq!(html, expected, "{source:?}");
    }
}

#[test]
fn wikidot_scored_div_unclosed_line_raw_does_not_hide_close_from_later_raw() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[div_]]\n@@x\n[[/div]]\n@@ @@";
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert_eq!(
        html,
        "<div>@@x</div><br />\n<span style=\"white-space: pre-wrap;\">&#32;</span>",
    );
}

#[test]
fn wikidot_div_same_line_closed_raw_still_hides_close() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let only_raw_close = "[[div]]\n@@[[/div]]@@";
    let tokenization = ftml::tokenize(only_raw_close);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<p>[[div]]<br />\n<span style=\"white-space: pre-wrap;\">[[/div]]</span></p>",
    );

    let raw_then_real_close = "[[div]]\n@@[[/div]]@@\n[[/div]]";
    let tokenization = ftml::tokenize(raw_then_real_close);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<div><p><span style=\"white-space: pre-wrap;\">[[/div]]</span></p></div>",
    );
}

#[test]
fn wikidot_quoted_div_blank_line_before_close_consumes_closer() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("> [[div]]\n> hello\n\n> [[/div]]"),
        "<blockquote><div><p>hello</p></div></blockquote>",
    );
    assert_eq!(
        render("> [[div]]\n> hello\n\n> world\n> [[/div]]"),
        "<blockquote><div><p>hello</p></div></blockquote><blockquote><p>world</p></blockquote>",
    );
    assert_eq!(
        render(">> [[div]]\n>> hello\n\n>> [[/div]]"),
        "<blockquote><blockquote><div><p>hello</p></div></blockquote></blockquote>",
    );
    assert_eq!(
        render("> [[div]]\n> hello\n\n> world"),
        "<blockquote><p>[[div]]<br />\nhello</p></blockquote><blockquote><p>world</p></blockquote>",
    );
}

#[test]
fn wikidot_div_preserves_explicitly_empty_data_attributes() {
    assert_eq!(
        render("[[div data-x=\"\"]]\nhi\n[[/div]]", Layout::Wikidot),
        "<div data-x=\"\"><p>hi</p></div>",
    );
    assert_eq!(
        render("[[div_ data-x=\"\"]]\nhi\n[[/div]]", Layout::Wikidot),
        "<div data-x=\"\">hi</div>",
    );
    assert_eq!(
        render(
            "[[div data-X=\"\" data-x=\"\"]]\nhi\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div data-x=\"\"><p>hi</p></div>",
    );
    assert_eq!(
        render(
            "[[div data-x=\"\" data-y=\"1\"]]\nhi\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div data-x=\"\" data-y=\"1\"><p>hi</p></div>",
    );
    assert_eq!(
        render("[[div data-x=\"   \"]]\nhi\n[[/div]]", Layout::Wikidot),
        "<div data-x=\"\"><p>hi</p></div>",
    );
    assert_eq!(
        render(
            "[[div data-X=\"1\" data-x=\"\"]]\nhi\n[[/div]]",
            Layout::Wikidot,
        ),
        "<div data-x=\"\"><p>hi</p></div>",
    );
    assert_eq!(
        render("[[div data-x=\"@@@@\"]]\nhi\n[[/div]]", Layout::Wikidot),
        "<div data-x=\"\"><p>hi</p></div>",
    );
    assert_eq!(
        render("[[span data-x=\"\"]]hi[[/span]]", Layout::Wikidot),
        "<p><span data-x=\"\">hi</span></p>",
    );
}

#[test]
fn wikidot_even_backslash_continuations_before_standalone_div_stay_bare() {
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
        render("lead\\\n[[div]]\ninside\n[[/div]]"),
        "lead\n<div><p>inside</p></div>",
    );
    assert_eq!(
        render("lead\\\\\n[[div]]\ninside\n[[/div]]"),
        "lead\\\n<div><p>inside</p></div>",
    );
    assert_eq!(
        render("lead\\\\\\\n[[div]]\ninside\n[[/div]]"),
        "lead\\\\\n<div><p>inside</p></div>",
    );
    assert_eq!(
        render("lead\\\\\\\\\n[[div]]\ninside\n[[/div]]"),
        "lead\\\\\\\n<div><p>inside</p></div>",
    );
}

#[test]
fn wikidot_literal_scored_div_closer_does_not_inflate_closer_budget() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source =
        "[[div class=\"a\"]]\nhello\n[[/div_]]\n[[div_ class=\"b\"]]\nworld\n[[/div]]"
            .to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert_eq!(
        html,
        "<div class=\"a\"><p>hello<br />\n[[/div_]]<br />\n[[div_ class=&quot;b&quot;]]<br />\nworld</p></div>",
    );
}

#[test]
fn wikidot_refcorr127_div_empty_data_attributes() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let cases = [
        (
            "i212-div-empty-data-attrs",
            "[[div data-ok=\"\"]]\ntext1\n[[/div]]\n\n[[div data-ok=\"\"]]\n[[/div]]\n\n[[div class=\"\" id=\"\" style=\"\" role=\"\" type=\"\"]]\ntext2\n[[/div]]\n\n[[div class=\"\"]]\n[[/div]]\n\n[[div data-a=\"\" data-b=\"1\"]]\ntext3\n[[/div]]",
            "<div data-ok=\"\"><p>text1</p></div>\n\n<div data-ok=\"\"></div>\n\n<div><p>text2</p></div>\n<div data-a=\"\" data-b=\"1\"><p>text3</p></div>",
        ),
        (
            "i212-div-scored-empty-data",
            "[[div_ data-ok=\"\"]]\n[[/div]]",
            "<div data-ok=\"\"></div>",
        ),
        (
            "i212-div-mixed-attrs-empty-data",
            "[[div id=\"my id\" class=\"c1\" style=\"margin:0\" role=\"note\" type=\"t\" title=\"hi\" lang=\"en\" dir=\"rtl\" tabindex=\"0\" aria-label=\"lbl\" data-=\"empty\" data-ok=\"\"]]\ntext\n[[/div]]",
            "<div id=\"u-my id\" class=\"c1\" style=\"margin:0\" role=\"note\" type=\"t\" data-=\"empty\" data-ok=\"\"><p>text</p></div>",
        ),
        (
            "i212-ctrl-empty-standard-div-vanishes",
            "[[div class=\"\" id=\"\" style=\"\" role=\"\" type=\"\"]]\n[[/div]]",
            "",
        ),
    ];
    for (id, raw_source, expected) in cases {
        let mut source = raw_source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "{id}");
    }
}

#[test]
fn wikidot_refcorr156_scored_div_pipe_table_end_parity() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let cases = [
        (
            "i308-live-witness-scored-div-pipe-table-tab-spaces",
            "[[div_]]\nx\n||a||b||\n[[/div]]\t  \n\ntail",
            concat!(
                "<div>x<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<td>b</td>\n",
                "</tr>\n",
                "</table>",
                "<p>tail</p>",
            ),
        ),
        (
            "i308-scored-div-pipe-table-plain-closer",
            "[[div_]]\nx\n||a||b||\n[[/div]]\n\ntail",
            concat!(
                "<div>x<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<td>b</td>\n",
                "</tr>\n",
                "</table>",
                "<p>tail</p>",
            ),
        ),
        (
            "i308-scored-div-pipe-table-spaces-closer",
            "[[div_]]\nx\n||a||b||\n[[/div]]  \n\ntail",
            concat!(
                "<div>x<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<td>b</td>\n",
                "</tr>\n",
                "</table>",
                "<p>tail</p>",
            ),
        ),
        (
            "i308-scored-div-pipe-table-eof-attributed",
            "[[div_ class=\"d1\"]]\n||A||\n||B||\n[[/div]]",
            concat!(
                "<div class=\"d1\">||A||<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n",
                "<td>B</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "i308-scored-div-pipe-table-eof-bare",
            "[[div_]]\nx\n||a||b||\n[[/div]]",
            concat!(
                "<div>x<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<td>b</td>\n",
                "</tr>\n",
                "</table>",
            ),
        ),
        (
            "ctrl-i308-unscored-div-pipe-table-tab-spaces-closes",
            "[[div]]\nx\n||a||b||\n[[/div]]\t  \n\ntail",
            concat!(
                "<div>x<br />\n",
                "<table class=\"wiki-content-table\">\n",
                "<tr>\n",
                "<td>a</td>\n",
                "<td>b</td>\n",
                "</tr>\n",
                "</table>",
                "</div>",
                "<p>tail</p>",
            ),
        ),
        (
            "ctrl-i308-scored-div-plain-text-tab-spaces-closes",
            "[[div_]]\nx\n[[/div]]\t  \n\ntail",
            "<div>x</div><p>tail</p>",
        ),
    ];
    for (id, raw_source, expected) in cases {
        let mut source = raw_source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "{id}");
    }
}

#[test]
fn i244_and_i280_div_dotall_span_anchor_keeps_trailing_break() {
    let source = "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[a_ href=\"/y\"]]y[[/a]]\n[[/div]]\n[[/div]]";
    let html = render_wikidot(source);
    assert_eq!(
        html,
        "<div class=\"a\">[[div class=&quot;b&quot;]]<span class=\"s\">x</span><a href=\"/y\">y</a></div><br />\n[[/div]]"
    );
}

#[test]
fn i244_div_dotall_span_only_keeps_trailing_break() {
    let source = "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[/div]]\n[[/div]]";
    let html = render_wikidot(source);
    assert_eq!(
        html,
        "<div class=\"a\">[[div class=&quot;b&quot;]]<span class=\"s\">x</span></div><br />\n[[/div]]"
    );
}

#[test]
fn wikidot_literal_div_between_text_lines_omits_extra_newline_before_break() {
    assert_eq!(
        render_wikidot("x\n[[div]][[/div]]\ny"),
        "<p>x<br />\n[[div]][[/div]]<br />\ny</p>"
    );
    assert_eq!(
        render_wikidot("[[div]][[/div]]\ny"),
        "<p>[[div]][[/div]]<br />\ny</p>"
    );
    assert_eq!(
        render_wikidot("x\n[[div]]a[[/div]]\ny"),
        "<p>x<br />\n[[div]]a[[/div]]<br />\ny</p>"
    );
}

#[test]
fn wikidot_refcorr178_adjacent_div_and_scored_explicit_list() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "i389-w61-s3-min-05-bq-div-scored-ul-scored",
            "> [[div_]]\n> in div\n> [[/div]]\n> [[ul_]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
            "<blockquote><div>in div</div><ul>\n<li>l1</li>\n</ul></blockquote>",
        ),
        (
            "i389-w62-s4-02-toplevel-div-scored-ul-scored",
            "[[div_]]\nin div\n[[/div]]\n[[ul_]]\n[[li]]l1[[/li]]\n[[/ul]]",
            "<div>in div</div><ul>\n<li>l1</li>\n</ul>",
        ),
        (
            "i389-w62-s4-03-bq-div-unscored-ul-scored",
            "> [[div]]\n> in div\n> [[/div]]\n> [[ul_]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
            "<blockquote><div><p>in div</p></div><ul>\n<li>l1</li>\n</ul></blockquote>",
        ),
        (
            "i389-w62-s4-04-toplevel-div-unscored-ul-scored",
            "[[div]]\nin div\n[[/div]]\n[[ul_]]\n[[li]]l1[[/li]]\n[[/ul]]",
            "<div><p>in div</p></div><ul>\n<li>l1</li>\n</ul>",
        ),
        (
            "i389-w62-s4-07-bq-div-scored-ol-scored",
            "> [[div_]]\n> in div\n> [[/div]]\n> [[ol_]]\n> [[li]]l1[[/li]]\n> [[/ol]]",
            "<blockquote><div>in div</div><ol>\n<li>l1</li>\n</ol></blockquote>",
        ),
        (
            "ctrl-i389-w62-s4-05-bq-div-scored-ul-unscored",
            "> [[div_]]\n> in div\n> [[/div]]\n> [[ul]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
            "<blockquote><div>in div</div><br />\n<ul>\n<li>l1</li>\n</ul><br /></blockquote>",
        ),
        (
            "ctrl-i389-w62-s4-06-toplevel-div-scored-ul-unscored",
            "[[div_]]\nin div\n[[/div]]\n[[ul]]\n[[li]]l1[[/li]]\n[[/ul]]",
            "<div>in div</div><br />\n<ul>\n<li>l1</li>\n</ul><br />\n",
        ),
        (
            "ctrl-i389-w62-s4-08-bq-div-scored-blank-ul-scored",
            "> [[div_]]\n> in div\n> [[/div]]\n> \n> [[ul_]]\n> [[li]]l1[[/li]]\n> [[/ul]]",
            "<blockquote><div>in div</div><ul>\n<li>l1</li>\n</ul></blockquote>",
        ),
        (
            "ctrl-i389-w62-s4-09-bq-div-scored-after-text",
            "> [[div_]]\n> in div\n> [[/div]]\n> after",
            "<blockquote><div>in div</div><br />\nafter</blockquote>",
        ),
        (
            "ctrl-i389-w62-s4-10-bq-div-scored-native-list",
            "> [[div_]]\n> in div\n> [[/div]]\n> * item",
            "<blockquote><div>in div</div><ul>\n<li>item</li>\n</ul></blockquote>",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), *expected, "refcorr178 case {id}");
    }
}

#[test]
fn wikidot_refcorr43_scored_div_nested_alignment_combo() {
    let input = "\
[[div_ class=\"x-w9-combo\"]]
W9-COMBO one

[[collapsible show=\"+W9-COMBO\" hide=\"close\"]]

[[div class=\"cover\"]]
@@ @@
[[/div]]

[[div_ class=\"fadein-txt\"]]

[[size 0px]]\u{3000}[[/size]]

= W9-COMBO center
[[=]]
W9-COMBO centered one

W9-COMBO centered two
[[/=]]
= W9-COMBO center again

W9-COMBO hidden text

[[size 0px]]\u{3000}[[/size]]

[[/div]]

[[/collapsible]]
[[/div]]";
    let html = render_wikidot(input);
    assert!(
        html.contains(
            "<div style=\"text-align: center;\"><p>W9-COMBO centered one</p><p>W9-COMBO centered two</p></div>"
        ),
        "expected nested align block inside scored div: {html}"
    );
    assert!(!html.contains("[[=]]"), "align opener leaked: {html}");
    assert!(!html.contains("[[/=]]"), "align closer leaked: {html}");

    // refcorr43/scoredcss shape: CSS module preceding scored-div nested alignment
    let css_input =
        format!("[[module css]]\n.x-probe {{ color: black; }}\n[[/module]]\n\n{input}");
    let css_html = render_wikidot(&css_input);
    assert!(
        css_html.contains(
            "<div style=\"text-align: center;\"><p>W9-COMBO centered one</p><p>W9-COMBO centered two</p></div>"
        ),
        "expected nested align block after css module: {css_html}"
    );
}

#[test]
fn wikidot_refcorr59_scored_div_align_close_bare_matrix() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "B1-outer-center-blank-bare",
            "[[div_ class=\"b1outer\"]]\nlead B1\n\n[[=]]\n-\n[[/=]]\n\nbare-B1-continuation\n[[/div]]",
            "<div class=\"b1outer\">lead B1\n<div style=\"text-align: center;\"><p>-</p></div>\nbare-B1-continuation</div>",
        ),
        (
            "B2-outer-center-noblank-bare",
            "[[div_ class=\"b2outer\"]]\nlead B2\n\n[[=]]\n-\n[[/=]]\nbare-B2-continuation\n[[/div]]",
            "<div class=\"b2outer\">lead B2\n<div style=\"text-align: center;\"><p>-</p></div><br />\nbare-B2-continuation</div>",
        ),
        (
            "B4-outer-right-blank-bare",
            "[[div_ class=\"b4outer\"]]\nlead B4\n\n[[>]]\n-\n[[/>]]\n\nbare-B4-continuation\n[[/div]]",
            "<div class=\"b4outer\">lead B4\n<div style=\"text-align: right;\"><p>-</p></div>\nbare-B4-continuation</div>",
        ),
        (
            "B6-outer-center-blank-emphasis",
            "[[div_ class=\"b6outer\"]]\nlead B6\n\n[[=]]\n-\n[[/=]]\n\n//bare-B6-emphasis//\n[[/div]]",
            "<div class=\"b6outer\">lead B6\n<div style=\"text-align: center;\"><p>-</p></div>\n<em>bare-B6-emphasis</em></div>",
        ),
        (
            "B7-outer-center-blank-plain-lines",
            "[[div_ class=\"b7outer\"]]\nlead B7\n\n[[=]]\n-\n[[/=]]\n\nbare-B7-one\nbare-B7-two\n[[/div]]",
            "<div class=\"b7outer\">lead B7\n<div style=\"text-align: center;\"><p>-</p></div>\nbare-B7-one<br />\nbare-B7-two</div>",
        ),
        (
            "B8-outer-center-blank-after-para",
            "[[div_ class=\"b8outer\"]]\nlead B8\n\n[[=]]\n-\n[[/=]]\n\nbare-B8-continuation\n\nfollowing-B8-paragraph\n[[/div]]",
            "<div class=\"b8outer\">lead B8\n<div style=\"text-align: center;\"><p>-</p></div>\n<p>bare-B8-continuation</p>\nfollowing-B8-paragraph</div>",
        ),
        (
            "round2-cjk-inline-tail",
            "[[div_ class=\"fancyborder\"]]\n\u{4eb2}\u{7231}\u{7684}\u{6bcd}\u{4eb2}\u{ff0c}\n\u{8bf4}\u{5230}\u{5e95}\u{ff0c}\u{4f60}\u{600e}\u{80fd}\u{4e0d}\u{8d70}\u{ff1f}\n\n[[=]]\n-\n[[/=]]\n\n\u{6211}\u{5fc5}\u{987b}\u{95ee}\u{4f60}\u{ff0c}//\u{65cf}\u{4eba}//\u{4e0d}\u{5b89}\u{7684}//\u{5c16}\u{5578}//\u{ff1f}\n\u{6211}\u{8981}\u{5f97}\u{5230}\u{7b54}\u{6848}\u{3002}\n[[/div]]",
            "<div class=\"fancyborder\">\u{4eb2}\u{7231}\u{7684}\u{6bcd}\u{4eb2}\u{ff0c}<br />\n\u{8bf4}\u{5230}\u{5e95}\u{ff0c}\u{4f60}\u{600e}\u{80fd}\u{4e0d}\u{8d70}\u{ff1f}\n<div style=\"text-align: center;\"><p>-</p></div>\n\u{6211}\u{5fc5}\u{987b}\u{95ee}\u{4f60}\u{ff0c}<em>\u{65cf}\u{4eba}</em>\u{4e0d}\u{5b89}\u{7684}<em>\u{5c16}\u{5578}</em>\u{ff1f}<br />\n\u{6211}\u{8981}\u{5f97}\u{5230}\u{7b54}\u{6848}\u{3002}</div>",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), *expected, "refcorr59 case {id}");
    }
}

#[test]
fn wikidot_scored_div_align_boundary_controls() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "first-line-suppressed",
            "[[div_ class=\"a\"]]\n[[=]]\nhi\n[[/=]]\ntail\n[[/div]]",
            "<div class=\"a\">[[=]]<br />\nhi<br />\n[[/=]]<br />\ntail</div>",
        ),
        (
            "first-line-after-blank-suppressed",
            "[[div_ class=\"a\"]]\n\n[[=]]\nhi\n[[/=]]\ntail\n[[/div]]",
            "<div class=\"a\">[[=]]<br />\nhi<br />\n[[/=]]<br />\ntail</div>",
        ),
        (
            "last-line-closer-suppressed",
            "[[div_ class=\"a\"]]\nlead\n[[=]]\nhi\n[[/=]]\n[[/div]]",
            "<div class=\"a\">lead<br />\n[[=]]<br />\nhi<br />\n[[/=]]</div>",
        ),
        (
            "last-line-closer-trailing-blank-suppressed",
            "[[div_ class=\"a\"]]\nlead\n[[=]]\nhi\n[[/=]]\n\n[[/div]]",
            "<div class=\"a\">lead<br />\n[[=]]<br />\nhi<br />\n[[/=]]</div>",
        ),
        (
            "last-line-closer-trailing-space-suppressed",
            "[[div_ class=\"a\"]]\nlead\n[[=]]\nhi\n[[/=]]\n \n[[/div]]",
            "<div class=\"a\">lead<br />\n[[=]]<br />\nhi<br />\n[[/=]]</div>",
        ),
        (
            "all-four-alignments-middle",
            "[[div_ class=\"a\"]]\nlead\n[[<]]\nl\n[[/<]]\n[[>]]\nr\n[[/>]]\n[[=]]\nc\n[[/=]]\n[[==]]\nj\n[[/==]]\ntail\n[[/div]]",
            "<div class=\"a\">lead<br />\n<div style=\"text-align: left;\"><p>l</p></div><br />\n<div style=\"text-align: right;\"><p>r</p></div><br />\n<div style=\"text-align: center;\"><p>c</p></div><br />\n<div style=\"text-align: justify;\"><p>j</p></div><br />\ntail</div>",
        ),
        (
            "nested-align-outer-at-end-suppresses-only-outer",
            "[[div_ class=\"a\"]]\nlead\n[[=]]\nouter\n[[>]]\ninner\n[[/>]]\n[[/=]]\n[[/div]]",
            "<div class=\"a\">lead<br />\n[[=]]<br />\nouter<br />\n<div style=\"text-align: right;\"><p>inner</p></div><br />\n[[/=]]</div>",
        ),
        (
            "quote-row-align-literal-pool-5585",
            "[[div_ class=\"a\"]]\n> [[=]]\nbare\n[[/=]]\n[[/div]]",
            "<div class=\"a\"><blockquote><p>[[=]]</p></blockquote>\nbare<br />\n[[/=]]</div>",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), *expected, "control case {id}");
    }
}

#[test]
fn wikidot_refcorr108_110_explist_cross_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr108-ak-101",
            "[[div]]\n[[ol]]\n[[/div]]\n[[/ol]]",
            "<ul>\n<li style=\"list-style: none\"><br />\n\n",
        ),
        (
            "refcorr108-ak-105-standalone",
            "[[ol]]\n# [[ul]]\n[[li]]u[[/li]]\n[[/ol]]\n* b\n[[/ol]]",
            "<ol>\n<li>u\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ol><br />\n",
        ),
        (
            "refcorr110-ak-105-div-wrapped",
            "[[div class=\"case-ak-105\"]]\n[[ol]]\n# [[ul]]\n[[li]]u[[/li]]\n[[/ol]]\n* b\n[[/ol]]\n[[/div]]",
            "<div class=\"case-ak-105\"><ol>\n<li>u\n<ul>\n<li>b</li>\n</ul>\n</li>\n</ol></div>",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr194_i437_vanished_scored_div() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "i437-vanished-scored-div-inline",
            "foo[[div_]]\n[[/div]]bar",
            "foobar",
        ),
        (
            "i437-ctrl-vanished-scored-div-lines",
            "foo\n[[div_]]\n[[/div]]\nbar",
            "<p>foo</p><br />\nbar",
        ),
        (
            "i437-ctrl-nonempty-scored-div-inline",
            "foo[[div_]]\nok\n[[/div]]bar",
            "foo\n<div>ok</div>\nbar",
        ),
        (
            "i437-vanished-scored-div-witness",
            "[[div_]][[/div]]\n[[div_]]   [[/div]]\n[[div_]]\n[[/div]]\n[[div]]ok[[/div]]",
            "[[div_]][ <a href=\"/div]][[div_]]\">[[/div</a>][[div]]ok[[/div]]",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr213_div_leading_comment_and_mid_tail_swallow() {
    let parity_cases: &[(&str, &str, &str)] = &[
        (
            "505-witness",
            "[[div_ class=\"c\"]]\n   [!-- c --]\nline\n[[/div]]",
            "<div class=\"c\">line</div>",
        ),
        (
            "505-var-multi-comment",
            "[[div_ class=\"c\"]]\n   [!-- c1 --]\n  [!-- c2 --]\nline\n[[/div]]",
            "<div class=\"c\">line</div>",
        ),
        (
            "505-ctrl-blank-around",
            "[[div_ class=\"c\"]]\n\n   [!-- c --]\n\nline\n[[/div]]",
            "<div class=\"c\">line</div>",
        ),
        (
            "505-var-no-attrs",
            "[[div_]]\n  [!-- c --]\nline\n[[/div]]",
            "<div>line</div>",
        ),
        (
            "505-ctrl-unscored",
            "[[div class=\"c\"]]\n   [!-- c --]\nline\n[[/div]]",
            "<div class=\"c\"><p><br />\nline</p></div>",
        ),
        (
            "505-ctrl-mid-body",
            "[[div_ class=\"c\"]]\nline1\n   [!-- c --]\nline2\n[[/div]]",
            "<div class=\"c\">line1<br />\n<br />\nline2</div>",
        ),
        (
            "505-ctrl-unindented",
            "[[div_ class=\"c\"]]\n[!-- c --]\nline\n[[/div]]",
            "<div class=\"c\">line</div>",
        ),
        (
            "505-extra-repeated-scored-divs",
            "[[div_ class=\"a\"]]\n  [!-- c1 --]\nx\n[[/div]]\n[[div_ class=\"b\"]]\n   [!-- c2 --]\ny\n[[/div]]",
            "<div class=\"a\">x</div>\n\n<div class=\"b\">y</div>",
        ),
        (
            "505-extra-comment-only-body",
            "[[div_ class=\"c\"]]\n  [!-- only --]\n[[/div]]",
            "<div class=\"c\"></div>",
        ),
        (
            "505-extra-inline-text-after-comment",
            "[[div_ class=\"c\"]]\n  [!-- c --] text\n[[/div]]",
            "<div class=\"c\">text</div>",
        ),
        (
            "507-ctrl-end-tail",
            "[[div_ class=\"shell\"]]\n[[div class=\"in\"]]\n[[span_ class=\"in2\"]]\nmix\n[[/div]]\n[[/span]]\ntail\n[[/div]]",
            "<div class=\"shell\">[[div class=&quot;in&quot;]]<span class=\"in2\">mix</span></div>\ntail<br />\n[[/div]]",
        ),
        (
            "507-witness",
            "[[div_ class=\"shell\"]]\n[[tabview]]\n[[tab Crossed]]\n[[div class=\"in\"]]\n[[span_ class=\"in2\"]]\nmix\n[[/div]]\n[[/span]]\n[[/tab]]\n[[/tabview]]\n[[/div]]",
            "<div class=\"shell\">[[tabview]]<br />\n[[tab Crossed]]<div class=\"in\"><p>[[/tabview]]</p></div>",
        ),
        (
            "507-var-unscored-outer",
            "[[div class=\"shell\"]]\n[[div class=\"in\"]]\n[[span_ class=\"in2\"]]\nmix\n[[/div]]\n[[/span]]\n[[/tab]]\ntail\n[[/div]]",
            "<div class=\"shell\"><div class=\"in\"><p>tail</p></div>",
        ),
        (
            "507-var-anchor-collapse",
            "[[div_ class=\"shell\"]]\n[[div class=\"in\"]]\n[[a_ href=\"#x\"]]\nmix\n[[/div]]\n[[/a]]\n[[/note]]\ntail\n[[/div]]",
            "<div class=\"shell\"><div class=\"in\"><p>tail</p></div>",
        ),
        (
            "507-ctrl-enough-closers",
            "[[div_ class=\"shell\"]]\n[[div class=\"in\"]]\n[[span_ class=\"in2\"]]\nmix\n[[/div]]\n[[/span]]\n[[/tab]]\nbody\n[[/div]]\n[[/div]]",
            "<div class=\"shell\"><div class=\"in\"><p>body</p></div></div>",
        ),
    ];
    for (id, input, expected) in parity_cases {
        assert_eq!(render_wikidot(input), *expected, "refcorr213 case {id}");
    }
}

#[test]
fn utf8_multibyte_scored_div_scan_does_not_panic() {
    // "[[aaあ]]" has byte 6 inside 'あ' (bytes 4..7).
    let inputs = [
        "[[div_]]\n[[aaあ]]\n[[/div]]",
        "[[div_]]\n[[a😀]]\n[[/div]]",
    ];
    for input in inputs {
        let html = render_wikidot(input);
        assert!(html.contains("<div>"), "expected div render for: {input}");
    }
}

#[test]
fn refcorr295_deflist_div_parity() {
    let cases = [
        (
            "rc295-03",
            ": t1 : [[div_]]\nline1\nline2\n[[/div]]\nafter",
            "<dl>\n<dt>t1</dt>\n<dd><div>line1</div></dd>\n</dl>\nline2<br />\nafter",
        ),
        (
            "rc295-07",
            ": t1 : [[div_]]\np1\n\np2\n[[/div]]\nafter",
            "<dl>\n<dt>t1</dt>\n<dd><div>p1</div></dd>\n</dl>\np2<br />\nafter",
        ),
        (
            "rc295-09",
            ": t1 : [[div]]\nbody\n[[/div]]\n: t2 : v2",
            "<dl>\n<dt>t1</dt>\n<dd></dd>\n</dl>\n<p>body</p><br />\n<dl>\n<dt>t2</dt>\n<dd>v2</dd>\n</dl>\n",
        ),
        (
            "rc295-10",
            ": t1 : [[div]]\nbody\n[[/div]]\nafter",
            "<dl>\n<dt>t1</dt>\n<dd></dd>\n</dl>\n<p>body</p><br />\nafter",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), expected, "refcorr295 case {id}");
    }
}

#[test]
fn refcorr286_rc286_12_scored_anchor_step_up_blockquote_continuation() {
    let html = render_wikidot("[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\n> q2\nafter");
    assert_eq!(
        html,
        "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><p>q1q2</p></blockquote><p>after</p>"
    );
}

#[test]
fn refcorr289_828_and_refcorr282_08_crossed_div_list_tails() {
    let cases = [
        (
            "rc289-11",
            "[[div]]\n[[ol_]][[li]][[table]][[row]][[cell]]t1[[/cell]][[/row]][[/table]][[div]]d1[[/div]][[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
            "<div><ol>\n<li><table>\n<tr>\n<td>t1</td>\n</tr>\n</table>\n<p>[[div]]d1</p>\n</li>\n</ol></div>\ntail1<ul>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
        ),
        (
            "rc289-12",
            "[[div]]\n[[ul_]][[li]][[table]][[row]][[cell]]t1[[/cell]][[/row]][[/table]][[div]]d1[[/div]][[/li]]\n\ntail1[[/ul]]\n[[/div]]\n\npara",
            "<div><ul>\n<li><table>\n<tr>\n<td>t1</td>\n</tr>\n</table>\n<p>[[div]]d1</p>\n</li>\n</ul></div>\ntail1[[/div]]<p>para</p>",
        ),
        (
            "rc282-08",
            "[[div_]]\n[[ol]][[li]][[div_]]d1[[/div]][[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
            "<div><ol>\n<li>[[div_]]d1</li>\n</ol></div>\ntail1<ul>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), expected, "case {id}");
    }
}

#[test]
fn refcorr280_and_refcorr287_crossed_div_list_tails() {
    let cases = [
        (
            "rc280-10",
            "[[div_]]\n[[ul]][[li]][[div_]]d1[[/div]][[/li]]\n\ntail1[[/ul]]\n[[/div]]",
            "<div><ul>\n<li>[[div_]]d1</li>\n</ul></div>\ntail1[[/div]]",
        ),
        (
            "rc280-11",
            "[[div_]]\n[[ul]][[li]][[div_]]d1[[/div]][[/li]]\ntail1[[/ul]]\n[[/div]]",
            "<div><ul>\n<li>[[div_]]d1</li>\n</ul></div>\ntail1[[/div]]",
        ),
        (
            "rc287-10",
            "[[div]]\n[[ol_]][[li]][[div]]d1[[/div]][[/li]][[li]]i2[[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara",
            "<div><ol>\n<li>[[div]]d1</li>\n</ol></div><ul>\n<li>i2tail1</li>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
        ),
        (
            "rc287-11",
            "[[table]][[row]][[cell]][[div]]\n[[ol_]][[li]][[div]]d1[[/div]][[/li]]\n\ntail1[[/ol]]\n[[/div]][[/cell]][[/row]][[/table]]\n\npara",
            "<table>\n<tr>\n<td><div><ol>\n<li>[[div]]d1</li>\n</ol></div>\ntail1 [[/div]]</td>\n</tr>\n</table><p>para</p>",
        ),
        (
            "rc287-12",
            "[[div]]\n[[ol_]][[li]][[div]]d1[[/div]][[/li]][[li]]i2[[/li]][[/ol]]\n[[/div]]\n\npara",
            "<div><ol>\n<li>[[div]]d1</li>\n</ol></div><ul>\n<li>i2</li>\n<li style=\"list-style: none\">[[/div]]</li>\n</ul><p>para</p>",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), expected, "case {id}");
    }
}

#[test]
fn refcorr297_and_refcorr298_table_scored_inline_swallow() {
    let cases = [
        (
            "rc297-07",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n> after",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "rc297-11",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]] tail",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "rc298-01",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> deeper",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote>",
        ),
        (
            "rc298-02",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]lk[[/a]]\n>> deeper\n> back",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote><p>back</p>",
        ),
        (
            "rc298-04",
            "> || c || d ||\n> [[a_ href=\"https://example.com\"]]lk2[[/a]]\n>\n> after",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>c</td>\n<td>d</td>\n</tr>\n</table></blockquote>",
        ),
        (
            "rc298-10",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2</blockquote>",
        ),
        (
            "rc298-11",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2\n> line3[[/a]]",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2<br />\nline3</blockquote>",
        ),
        (
            "rc298-12",
            "> || a || b ||\n> [[a_ href=\"https://example.com\"]]line1\n> line2[[/a]]\n\n> next",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2</blockquote><blockquote><p>next</p></blockquote>",
        ),
        (
            "rc298-16",
            "> || a || b ||\n> [[span_]]s1[[/span]]\n>> deeper",
            "<blockquote><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>deeper</p></blockquote>",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), expected, "case {id}");
    }
}

#[test]
fn wikidot_invisible_div_spaced_empty_inlines_and_swallowed_closer() {
    let cases = [
        (
            "size-span-pair",
            "[[div]]\n[[size 120%]][[/size]] [[span]][[/span]]\n[[/div]]",
            "<div><p></p></div>",
        ),
        (
            "nested-div-size-span",
            "[[div]]\n[[div]]\n[[size 120%]][[/size]] [[span]][[/span]]\n[[/div]]\n[[/div]]\n\nafter",
            "<div><div><p></p></div></div><p>after</p>",
        ),
        (
            "ws-span-and-angle-raw",
            "[[div]]\n[[span]] [[/span]] @<>@\n[[/div]]",
            "<div><p></p></div>",
        ),
        (
            "two-ws-spans-vs-single",
            "[[div]]\n[[span]] [[/span]] [[span]] [[/span]]\n[[/div]]\n\n[[div]]\n[[span]] [[/span]]\n[[/div]]",
            "<div><p></p></div>\n\n",
        ),
        (
            "plain-raw-pair-preserved-in-attributed-div",
            "[[div class=\"x\"]]\n@@@@ @@@@\n[[/div]]",
            "<div class=\"x\"><p></p></div>",
        ),
        (
            "swallowed-inline-div-closer",
            "[[div]]\na [[div b[[/div]] c]]\n[[/div]]",
            "<div>a",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), expected, "case {id}");
    }
}

#[test]
fn wikidot_scored_div_breaches_mixed_list() {
    let breached_align =
        render_wikidot("[[div_]]\n* a\n* b\n[[/div]]\n* c\n # d\n* e\n[[=]]\nx\n[[/=]]");
    assert_eq!(
        breached_align,
        "<div>* a\n<ul>\n<li>b</li>\n</ul></div><ul>\n<li>c</li>\n</ul><ol>\n<li>d</li>\n</ol><ul>\n<li>e</li>\n</ul><div style=\"text-align: center;\"><p>x</p></div>"
    );

    let breached_plain =
        render_wikidot("[[div_]]\n* a\n* b\n[[/div]]\n* c\n # d\n* e\nfoo");
    assert_eq!(
        breached_plain,
        "<div>* a\n<ul>\n<li>b</li>\n</ul></div><ul>\n<li>c</li>\n</ul><ol>\n<li>d</li>\n</ol><ul>\n<li>e</li>\n</ul><p>foo</p>"
    );
}

#[test]
fn wikidot_scored_div_inside_unscored_anchor_hoists_space() {
    let rc325_15 = render_wikidot(
        "[[a href=\"#a0\"]]\n[[div_ class=\"u1\"]]\n|| [[a_ href=\"#k\"]]sa[[/a]] || {{mono}} ||\n[[/div]]\n[[/a]]",
    );
    assert_eq!(
        rc325_15,
        "<p><a href=\"#a0\"></a></p><div class=\"u1\"><a href=\"#a0\">||</a><a href=\"#a0\"></a><a href=\"#k\">sa</a> || <tt>mono</tt> ||</div>"
    );

    let rc325_16 = render_wikidot(
        "[[a href=\"#a0\"]]\n[[div_ class=\"u1\"]]\nfoo [[a_ href=\"#k\"]]sa[[/a]] bar\n[[/div]]\n[[/a]]",
    );
    assert_eq!(
        rc325_16,
        "<p><a href=\"#a0\"></a></p><div class=\"u1\"><a href=\"#a0\">foo</a><a href=\"#a0\"></a><a href=\"#k\">sa</a> bar</div>"
    );

    let rc326_07 = render_wikidot(
        "[[a href=\"#a0\"]]\n[[div_ class=\"u1\"]]\n|| [[a href=\"#k1\"]]k1 [[a_ href=\"#k2\"]]k2[[/a]][[/a]] || b ||\n[[/div]]\n[[/a]]",
    );
    assert_eq!(
        rc326_07,
        "<p><a href=\"#a0\"></a></p><div class=\"u1\"><a href=\"#a0\">||</a><a href=\"#a0\"></a> <a href=\"#k1\">k1</a> <a href=\"#k2\">k2</a> || b ||</div>"
    );
}

#[test]
fn wikidot_deflist_backslash_unwraps_plain_div() {
    let plain = render_wikidot(": a : b\\\n[[div]]\n* x\n[[/div]]");
    assert_eq!(
        plain,
        "<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n<ul>\n<li>x</li>\n</ul>"
    );

    let attributed = render_wikidot(": a : b\\\n[[div class=\"c\"]]\n* x\n[[/div]]");
    assert!(attributed.contains("<div class=\"c\">"));

    let scored = render_wikidot(": a : b\\\n[[div_]]\n* x\n[[/div]]");
    assert!(scored.contains("<div>"));
}

#[test]
fn wikidot_unattributed_div_keeps_empty_raw_pair_paragraph() {
    // REFCORR351 (live captures i01, i02, p04): a bare div whose body is a
    // spaced empty raw pair keeps its empty paragraph; the REFCORR84/341
    // bare-div expectations this test previously pinned are superseded.
    assert_eq!(
        render_wikidot("[[div]]\n@@@@ @@@@\n[[/div]]"),
        "<div><p></p></div>"
    );
    assert_eq!(render_wikidot("[[div_]]\n@@@@ @@@@\n[[/div]]"), "");
    assert_eq!(
        render_wikidot("[[div]]\n[[div]]\n@@@@ @@@@\n[[/div]]\n[[/div]]"),
        "<div><div><p></p></div></div>"
    );
    assert_eq!(
        render_wikidot("[[div class=\"x\"]]\n@@@@ @@@@\n[[/div]]"),
        "<div class=\"x\"><p></p></div>"
    );
    assert_eq!(
        render_wikidot("[[div]]\n@@@@\n@@@@\n[[/div]]"),
        "<div><p><br /></p></div>"
    );
}

#[test]
fn wikidot_div_spaced_empty_inlines_keep_paragraph_attributed_and_adjacent() {
    // REFCORR351 (live captures c08, b06, h01, h03, m07): an attributed div
    // keeps the empty paragraph for a spaced empty inline pair just like a
    // bare one, an empty raw counts as an empty inline unit, and for two
    // adjacent wrappers the paragraph survives when a space sits between
    // them or inside the last one, not inside the first one alone.
    let cases = [
        (
            "attr-span-size",
            "[[div class=\"x\"]]\n[[span]][[/span]] [[size 110%]][[/size]]\n[[/div]]",
            "<div class=\"x\"><p></p></div>",
        ),
        (
            "attr-size-span",
            "[[div class=\"x\"]]\n[[size 90%]][[/size]] [[span]][[/span]]\n[[/div]]",
            "<div class=\"x\"><p></p></div>",
        ),
        (
            "bare-span-raw",
            "[[div]]\n[[span]][[/span]] @@@@\n[[/div]]",
            "<div><p></p></div>",
        ),
        (
            "bare-raw-span",
            "[[div]]\n@@@@ [[span]][[/span]]\n[[/div]]",
            "<div><p></p></div>",
        ),
        (
            "adjacent-plain-then-ws-span",
            "[[div]]\n[[span]][[/span]][[span]] [[/span]]\n[[/div]]",
            "<div><p></p></div>",
        ),
        (
            "adjacent-ws-span-then-plain",
            "[[div]]\n[[span]] [[/span]][[span]][[/span]]\n[[/div]]",
            "",
        ),
        (
            "adjacent-two-ws-spans",
            "[[div]]\n[[span]] [[/span]][[span]] [[/span]]\n[[/div]]",
            "<div><p></p></div>",
        ),
    ];
    for (id, input, expected) in cases {
        assert_eq!(render_wikidot(input), expected, "case {id}");
    }
}

#[test]
fn wikidot_spaced_empty_inline_paragraph_survives_outside_divs() {
    // REFCORR351 (live captures c11, i08, h09): the spaced empty inline
    // paragraph is allocated at gather time, so it also survives at page
    // root, inside a note, between two prose paragraphs in a div, as one
    // of two empty paragraphs in a div, and inside blockquote and align
    // bodies. A single wrapper, or a space inside the first of two
    // adjacent wrappers alone, still allocates nothing.
    let cases = [
        (
            "root-pair",
            "[[span]][[/span]] [[size 110%]][[/size]]",
            "<p></p>",
        ),
        (
            "root-adjacent-ws-last",
            "[[span]][[/span]][[span]] [[/span]]",
            "<p></p>",
        ),
        ("root-single-ws-span", "[[span]] [[/span]]", ""),
        (
            "root-adjacent-ws-first-only",
            "[[span]] [[/span]][[span]][[/span]]",
            "",
        ),
        (
            "root-size-control-before-space",
            "[[span]][[/span]] [[size 110%]]\u{1} [[/size]]",
            "<p></p>",
        ),
        (
            "root-size-control-after-space",
            "[[span]][[/span]] [[size 110%]] \u{1}[[/size]]",
            "<p></p>",
        ),
        (
            "note-pair",
            "[[note]]\n[[span]][[/span]] [[size 110%]][[/size]]\n[[/note]]",
            "<div class=\"wiki-note\"><p></p></div>",
        ),
        (
            "div-middle",
            "[[div]]\nalpha\n\n[[span]][[/span]] [[size 110%]][[/size]]\n\nbeta\n[[/div]]",
            "<div><p>alpha</p><p></p><p>beta</p></div>",
        ),
        (
            "div-two-empty-paragraphs",
            "[[div]]\n[[span]][[/span]] [[size 110%]][[/size]]\n\n@@@@ @@@@\n[[/div]]",
            "<div><p></p><p></p></div>",
        ),
        (
            "blockquote-pair",
            "> [[span]][[/span]] [[size 110%]][[/size]]",
            "<blockquote><p></p></blockquote>",
        ),
        (
            "align-pair",
            "[[=]]\n[[span]][[/span]] [[size 110%]][[/size]]\n[[/=]]",
            "<div style=\"text-align: center;\"><p></p></div>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render_wikidot(source), expected, "case {name}");
    }
}

#[test]
fn wikidot_scored_div_pipe_suffix_keeps_the_source_join() {
    let glued = render_wikidot(
        "|| [[div_ class=\"l\"]]\nLine1\nLine2\n[[/div]]|| [[div_ class=\"r\"]]\nRight\n[[/div]] ||\n\n[reader@example.org [[$DV$]]]",
    );
    assert!(
        glued.contains("</table>\nLine2||\n<div class=\"r\">Right</div>"),
        "{glued}",
    );
    let spaced = render_wikidot(
        "|| [[div_ class=\"l\"]]\nLine1\nLine2\n[[/div]] || [[div_ class=\"r\"]]\nRight\n[[/div]] ||\n\n[reader@example.org [[$DV$]]]",
    );
    assert!(
        spaced.contains("</table>\nLine2 ||\n<div class=\"r\">Right</div>"),
        "{spaced}",
    );
}

#[test]
fn wikidot_div_extended_head_with_unterminated_attribute_keeps_its_body() {
    let module_error = "<div class=\"error-block\">[[module <em>S</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div>";
    assert_eq!(
        render_wikidot(
            "[[div style=\"]]\n\n[!----][[#if } | |]]\n[[module S]]\n\"\n[[/module]]v]]\n[[/div]]\n",
        ),
        format!("<div><p>|</p>{module_error}<p>v]]</p></div>"),
    );
    assert_eq!(
        render_wikidot(
            "[[div class=\"x\" style=\"]]\n\n[!----][[#if } | |]]\n[[module S]]\n\"\n[[/module]]v]]\n[[/div]]\n",
        ),
        format!("<div class=\"x\"><p>|</p>{module_error}<p>v]]</p></div>"),
    );
    assert_eq!(
        render_wikidot(
            "[[div style=\"]]\n\n[!----][[#if } | |]]\n[[module S]]\nx\n[[/module]]v]]\n[[/div]]\n",
        ),
        format!("<div><p>|</p>{module_error}<p>v]]</p></div>"),
    );
}

#[test]
fn wikidot_div_keeps_body_after_comment_line_with_residue() {
    assert_eq!(
        render_wikidot(
            "[[div style=\"display: none;\"]]\n\n[!-- [[#if {$code} | --] |  ]][[#if {$custom} | --] |  ]]\n[[div class=\"parade\"]]\n[[/div]]\n",
        ),
        "<div style=\"display: none;\"><p>&#8212;]<br />\n[[div class=&quot;parade&quot;]]</p></div>",
    );
}

#[test]
fn wikidot_div_single_line_head_with_unterminated_attribute_is_rewritten() {
    assert_eq!(
        render_wikidot(
            "[[div style=\"text-align: center; ]]]]\n[[/div]]\n[[div id=\"t\n",
        ),
        "[[div id=&quot;t",
    );
}

#[test]
fn wikidot_div_extended_head_ignores_quotes_inside_module_body() {
    assert_eq!(
        render_wikidot(
            "[[div class=\"article\"]]\u{202c}\n[[module CSS]]\n.x{content:\"q\";}\n[[/module]]\n[[div class=\"anom\"]]\ny\n[[/div]]\n[[/div]]\n",
        ),
        "<div class=\"article\"><p>y</p></div><br />\n[[/div]]",
    );
}

#[test]
fn wikidot_div_keeps_trailing_break_before_indented_closer_or_comment() {
    for source in [
        "[[div]]\n[[div]]\nx\n[[/div]]\n [[/div]]",
        "[[div]]\n[[div]]\nx\n[[/div]]\n [!-- c --]\n[[/div]]",
        "[[div]]\n[[div]]\nx\n[[/div]]\n [!-- a\nb --]\n[[/div]]",
        "[[div]]\n[[div]]\nx\n[[/div]]\n [!-- c --][[/div]]",
        "[[div]]\n[[div]]\nx\n[[/div]]\n [!-- c --]\n[!-- d --]\n[[/div]]",
        "[[div]]\n[[div]]\nx\n[[/div]]\n[!-- c --]\n [!-- d --]\n[[/div]]",
        "[[div]]\n[[=]]\nx\n[[/=]]\n [[/div]]",
        "[[div]]\n[[note]]\nx\n[[/note]]\n [[/div]]",
    ] {
        assert_eq!(
            render_wikidot(source),
            match source {
                s if s.contains("[[=]]") => {
                    "<div><div style=\"text-align: center;\"><p>x</p></div><br />\n</div>"
                }
                s if s.contains("[[note]]") => {
                    "<div><div class=\"wiki-note\"><p>x</p></div><br />\n</div>"
                }
                _ => "<div><div><p>x</p></div><br />\n</div>",
            },
            "{source}",
        );
    }
    assert!(
        render_wikidot("[[div]]\n[[image a.png]]\n [[/div]]").ends_with("<br />\n</div>")
    );
    assert!(
        render_wikidot("[[div]]\n[[code]]\nx\n[[/code]]\n [[/div]]")
            .ends_with("<br />\n</div>")
    );
    assert!(
        render_wikidot("[[div]]\n[[collapsible]]\nx\n[[/collapsible]]\n [[/div]]")
            .ends_with("<br />\n</div>")
    );
    assert!(
        render_wikidot(
            "[[div]]\n[[tabview]]\n[[tab a]]\nx\n[[/tab]]\n[[/tabview]]\n [[/div]]"
        )
        .ends_with("<br />\n</div>")
    );
    assert_eq!(
        render_wikidot(
            "> [[div]]\n> [[div]]\n> x\n> [[/div]]\n>  [!-- c --]\n> [[/div]]"
        ),
        "<blockquote><div><div><p>x</p></div><br />\n</div></blockquote>",
    );
    assert_eq!(
        render_wikidot("> [[div]]\n> [[div]]\n> x\n> [[/div]]\n> [[/div]]"),
        "<blockquote><div><div><p>x</p></div></div></blockquote>",
    );
    for negative in [
        "[[div]]\n[[div]]\nx\n[[/div]]\n\n [[/div]]",
        "[[div]]\n[[div]]\nx\n[[/div]]\n[!-- c --] \n[[/div]]",
        "[[div]]\n[[div]]\nx\n[[/div]]\n[[iftags +missing]]\nhidden\n[[/iftags]]\n [[/div]]",
        "[[div]]\n[[iftags -missing]]\n[[div]]\nx\n[[/div]]\n[[/iftags]]\n [[/div]]",
        "[[div_]]\n[[div]]\nx\n[[/div]]\n [[/div]]",
    ] {
        assert_eq!(
            render_wikidot(negative),
            "<div><div><p>x</p></div></div>",
            "{negative}"
        );
    }
    assert_eq!(render_wikidot("[[div]]\n[[ul]][[/ul]]\n [[/div]]"), "");
}

#[test]
fn wikidot_div_keeps_space_padded_quote_line_break_before_close() {
    for source in [
        "[[div]]\n> text\n>  \n[[/div]]",
        "[[div]]\n> text\n>  \n\n[[/div]]",
        "[[div]]\n> text\n>\t\n[[/div]]",
        "[[div]]\n> text\n> \t\n[[/div]]",
    ] {
        assert_eq!(
            render_wikidot(source),
            "<div><blockquote><p>text<br /></p></blockquote></div>",
            "{source}",
        );
    }
    assert_eq!(
        render_wikidot("[[div]]\n>  \n>  \n[[/div]]"),
        "<div><blockquote><br /></blockquote></div>",
    );
    for source in [
        "[[div]]\n> text\n> [[/div]]",
        "[[div]]\n> text\n> \n[[/div]]",
    ] {
        assert_eq!(
            render_wikidot(source),
            "<div><blockquote><p>text</p></blockquote></div>",
            "{source}",
        );
    }
    assert_eq!(render_wikidot("[[div]]\n>  \n[[/div]]"), "");
    assert_eq!(render_wikidot("[[div]]\n>  [[/div]]"), "");
}

#[test]
fn wikidot_scored_span_stays_bare_after_heading_hr_or_clear_float() {
    let cases = [
        (
            "p2_div_eh",
            "[[div class=\"c\"]]\n+* [!-- k --]\n[[span_ class=\"o\"]]Target[[/span]]\n[[/div]]",
            "<div class=\"c\"><span class=\"o\">Target</span></div>",
        ),
        (
            "p2_div_h",
            "[[div class=\"c\"]]\n+* Head\n[[span_ class=\"o\"]]Target[[/span]]\n[[/div]]",
            "<div class=\"c\"><h1><span>Head</span></h1><span class=\"o\">Target</span></div>",
        ),
        (
            "p2_div_hr",
            "[[div class=\"c\"]]\n----\n[[span_ class=\"o\"]]Target[[/span]]\n[[/div]]",
            "<div class=\"c\"><hr><span class=\"o\">Target</span></div>",
        ),
        (
            "p2_div_cf",
            "[[div class=\"c\"]]\n~~~~\n[[span_ class=\"o\"]]Target[[/span]]\n[[/div]]",
            "<div class=\"c\"><div style=\"clear:both; height: 0px; font-size: 1px\"></div><span class=\"o\">Target</span></div>",
        ),
        (
            "p2_col_eh",
            "[[collapsible show=\"a\" hide=\"b\"]]\n+* [!-- k --]\n[[span_ class=\"o\"]]Target[[/span]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">a</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">b</a></div><div class=\"collapsible-block-content\"><span class=\"o\">Target</span></div></div></div>",
        ),
        (
            "p2_align_eh",
            "[[=]]\n+* [!-- k --]\n[[span_ class=\"o\"]]Target[[/span]]\n[[/=]]",
            "<div style=\"text-align: center;\"><span class=\"o\">Target</span></div>",
        ),
        (
            "p2_note_eh",
            "[[note]]\n+* [!-- k --]\n[[span_ class=\"o\"]]Target[[/span]]\n[[/note]]",
            "<div class=\"wiki-note\"><span class=\"o\">Target</span></div>",
        ),
        (
            "p2_div_eh_a_",
            "[[div class=\"c\"]]\n+* [!-- k --]\n[[a_ href=\"#x\"]]Target[[/a]]\n[[/div]]",
            "<div class=\"c\"><a href=\"#x\">Target</a></div>",
        ),
        (
            "p2_div_eh_span_tail",
            "[[div class=\"c\"]]\n+* [!-- k --]\n[[span_ class=\"o\"]]Target[[/span]] tail\n[[/div]]",
            "<div class=\"c\"><span class=\"o\">Target</span> tail</div>",
        ),
        (
            "p2_col_blank_span_",
            "[[collapsible show=\"a\" hide=\"b\"]]\n\n[[span_ class=\"o\"]]Target[[/span]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">a</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">b</a></div><div class=\"collapsible-block-content\"><p><span class=\"o\">Target</span></p></div></div></div>",
        ),
        (
            "p2_neg_plain_span",
            "[[div class=\"c\"]]\n+* [!-- k --]\n[[span class=\"o\"]]\nTarget\n[[/span]]\n[[/div]]",
            "<div class=\"c\"><p><span class=\"o\"><br />\nTarget<br /></span></p></div>",
        ),
        (
            "p2_div_eh_after_p",
            "[[div]]\nhi\n+* [!-- k --]\n[[span_]]Target[[/span]]\n[[/div]]",
            "<div><p>hi</p><span>Target</span></div>",
        ),
        (
            "p2_div_eh_plain_text",
            "[[div]]\n+* [!-- k --]\nTarget\n[[/div]]",
            "<div><p>Target</p></div>",
        ),
        (
            "l2_root_blank",
            "----\n\n[[span_]]L2x[[/span]] \n  L2post",
            "<hr><span>L2x</span><br />\nL2post",
        ),
        (
            "l2_div_noblank",
            "[[div]]\n----\n[[span_]]L2x[[/span]] \n  L2post\n[[/div]]",
            "<div><hr><span>L2x</span><br />\nL2post</div>",
        ),
        (
            "l2_eof_nl",
            "----\n\n[[span_]]L2x[[/span]] \n",
            "<hr><span>L2x</span>",
        ),
        (
            "l2_div_eof_nl",
            "[[div]]\n----\n[[span_]]L2x[[/span]] \n[[/div]]",
            "<div><hr><span>L2x</span></div>",
        ),
        (
            "l2_div_eof_sp",
            "[[div]]\n----\n[[span_]]L2x[[/span]] [[/div]]",
            "<div><hr><span>L2x</span></div>",
        ),
        (
            "l2_anchor_root_blank",
            "----\n\n[[a_ href=\"#x\"]]L2x[[/a]] \n  L2post",
            "<hr><a href=\"#x\">L2x</a><br />\nL2post",
        ),
        (
            "l2_anchor_div_blank",
            "[[div]]\n----\n\n[[a_ href=\"#x\"]]L2x[[/a]] \n  L2post\n[[/div]]",
            "<div><hr><a href=\"#x\">L2x</a><br />\nL2post</div>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), expected, "{id}");
    }
}
