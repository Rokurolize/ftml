use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::ParseErrorKind;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{ContainerType, Element};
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
fn wikidot_span_close_after_deep_nesting_stays_structural() {
    let mut source = "[[span]]".repeat(300);
    source.push('x');
    source.push_str(&"[[/span]]".repeat(260));
    source.push_str("[[/span]] label ]");
    source.push_str(&"[[/span]]".repeat(40));
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(html.contains("[[/span]] label ]"), "{html}");
    assert!(!html.contains("<a href=\"/span"), "{html}");
}

#[test]
fn wikidot_span_unmatched_close_after_full_nesting_becomes_link() {
    let mut source = "[[span]]".repeat(300);
    source.push('x');
    source.push_str(&"[[/span]]".repeat(300));
    source.push_str(" [[/span]] label ]");
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(html.contains("<a href=\"/span]]\">label</a>"), "{html}");
    assert!(!html.contains("[[/span</a>"), "{html}");
}

#[test]
fn wikidot_span_keeps_unmatched_end_blocks_literal() {
    for (source, expected) in [
        (
            "x [[span]]y [[/foo]] w[[/span]]",
            "<p>x <span>y [[/foo]] w</span></p>",
        ),
        (
            "x [[span]]y [[/div]] w[[/span]]",
            "<p>x <span>y [[/div]] w</span></p>",
        ),
        (
            "x [[span]]y [[html]]z[[/html]] w[[/span]]",
            "<p>x <span>y [[html]]z[[/html]] w</span></p>",
        ),
    ] {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "{source}");
    }
}

#[test]
fn wikidot_span_bold_markers_pair_across_span_boundary() {
    let source = "[[span class=\"a\"]]**X[[/span]][[span class=\"b\"]]:** [[/span]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<p><span class=\"a\"><strong>X</strong></span><strong><span class=\"b\">:</span></strong></p>",
    );
}

#[test]
fn wikidot_span_space_before_final_close_is_dropped() {
    let source = "[[span]]x [[/span]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html, "<p><span>x</span></p>");
}

#[test]
fn wikidot_span_space_before_mid_text_close_is_kept() {
    let source = "[[span]]x [[/span]] y";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html, "<p><span>x</span> y</p>");
}

#[test]
fn wikidot_span_bold_open_inside_close_outside_pairs() {
    let source = "[[span]]**X[[/span]]Y**";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<p><span><strong>X</strong></span><strong>Y</strong></p>"
    );
}

#[test]
fn wikidot_span_unmatched_bold_marker_stays_literal() {
    let source = "[[span]]**X[[/span]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html, "<p><span>**X</span></p>");
}

#[test]
fn score_span_strips_line_breaks_from_body() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[span_ class=\"compact\"]]\nalpha\n[[/span]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let [Element::Container(span)] = tree.elements.as_slice() else {
        panic!("expected one scored span, got {:?}", tree.elements);
    };
    assert_eq!(span.ctype(), ContainerType::Span);

    assert_eq!(span.elements(), &[Element::Text(Cow::Borrowed("alpha"))]);
    assert_eq!(
        span.attributes()
            .get()
            .get("class")
            .map(|value| value.as_ref()),
        Some("compact"),
    );
}

#[test]
fn wikidot_score_span_joins_only_its_adjacent_paragraph_boundaries() {
    let source = "PREVIOUS\n\nEMPTY [[span_]][[/span]]\nBASIC [[span_]]durian[[/span]]\n\nNEWLINES\n\n[[span_]]eggplant\nrafflesia[[/span]]\n\n[[span_]]\nparagraph\n\nin span\n[[/span]]\n\n[[span_ id=\"this-thing\"]]span2[[/span]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<p>PREVIOUS</p><p>EMPTY BASIC <span>durian</span>NEWLINES<span>eggplant<br />\nrafflesia</span><span>paragraph</span></p><span>in span</span><span id=\"u-this-thing\">span2</span>",
    );
}

#[test]
fn wikidot_span_does_not_duplicate_space_across_its_close_boundary() {
    let source = "[[span]]literal [[/span]] tail";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html, "<p><span>literal</span> tail</p>");
}

#[test]
fn wikidot_span_wraps_continuation_after_paragraph_break() {
    let source = "[[span]]mango\n\npineapple\n[[/span]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<p><span>mango</span></p><p><span>pineapple<br /></span></p>",
    );
}

#[test]
fn wikidot_empty_span_removes_its_preceding_space() {
    let source = "EMPTY [[span]][[/span]]\nBASIC [[span]]apple[[/span]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html, "<p>EMPTY<br />\nBASIC <span>apple</span></p>");
}

#[test]
fn wikidot_span_scope_resumes_without_a_paragraph_after_div() {
    let source = "[[span style=\"color: rgb(1, 2, 3);\"]]SPAN_BEFORE\n[[div class=\"span-scope-block\"]]\nSPAN_INSIDE\n[[/div]]\nSPAN_AFTER[[/span]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<p><span style=\"color: rgb(1, 2, 3);\">SPAN_BEFORE</span></p><div class=\"span-scope-block\"><p><span style=\"color: rgb(1, 2, 3);\">SPAN_INSIDE</span></p></div><span style=\"color: rgb(1, 2, 3);\"><br />\nSPAN_AFTER</span>",
    );
}

#[test]
fn wikidot_span_scope_stays_open_across_unsupported_inline_aliases() {
    let source = "[[b]]Nested [[span]]blocks [[bold]][[span]]even[[strong]]more[[/strong]][[/span]][[/bold]][[/span]][[/b]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<p>[[b]]Nested <span>blocks [[bold]]<span>even[[strong]]more[[/strong]]</span>[[/bold]]</span>[[/b]]</p>",
    );
}

#[test]
fn wikijump_underclosed_nested_spans_reuse_failure_cache() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

    let semantic_control = "[[span]][[span]]X[[/span]]";
    let tokenization = ftml::tokenize(semantic_control);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html, "<p><span>[[span]]X</span></p>");
    assert_eq!(
        errors
            .iter()
            .map(|error| (error.rule(), error.kind()))
            .collect::<Vec<_>>(),
        Vec::new(),
    );

    for (openers, closers) in [(32, 0), (64, 32), (128, 64)] {
        let source = format!(
            "{}X{}",
            "[[span]]".repeat(openers),
            "[[/span]]".repeat(closers),
        );
        let tokenization = ftml::tokenize(&source);
        ftml::reset_work();
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            ftml::work_units(),
            ftml::input_bytes(),
        );
        assert!(!tree.elements.is_empty());
        if closers == 0 {
            assert!(
                errors
                    .iter()
                    .any(|error| error.kind() == ParseErrorKind::EndOfInput),
                "{errors:#?}",
            );
        } else {
            assert!(errors.is_empty(), "{errors:#?}");
        }
    }
}

#[test]
fn wikidot_adjacent_span_scopes_remain_distinct_elements() {
    let source = "[[span]]one[[/span]][[span]]two[[/span]]";
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html, "<p><span>one</span><span>two</span></p>");
}

#[test]
fn wikidot_nested_scored_span_claims_closer_before_outer_plain_span() {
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
        render("[[span class=\"a\"]]hi [[span_ class=\"b\"]]yo[[/span]]"),
        "<p><span class=\"a\">hi [[span_ class=&quot;b&quot;]]yo</span></p>",
    );
    assert_eq!(
        render("[[span class=\"a\"]]hi [[span_ class=\"b\"]]yo[[/span]] tail"),
        "<p><span class=\"a\">hi [[span_ class=&quot;b&quot;]]yo</span> tail</p>",
    );
    assert_eq!(
        render("[[span class=\"a\"]]hi [[span_ class=\"b\"]]yo[[/span]] end[[/span]]"),
        "<p><span class=\"a\">hi <span class=\"b\">yo</span> end</span></p>",
    );
    assert_eq!(
        render("[[span class=\"a\"]]hi [[span class=\"b\"]]yo[[/span]]"),
        "<p><span class=\"a\">hi [[span class=&quot;b&quot;]]yo</span></p>",
    );
}

#[test]
fn wikidot_scored_span_leading_space_and_whitespace_only_body() {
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
        render("x[[span_ class=\"sp\"]] a\nb\n[[/span]]"),
        "x<span class=\"sp\">a<br />\nb</span>",
    );
    assert_eq!(render("a[[span_ class=\"sp\"]]   [[/span]]b"), "<p>ab</p>");
    assert_eq!(
        render("[[span_ class=\"sp\"]] \na\nb\n[[/span]]"),
        "<span class=\"sp\">a<br />\nb</span>",
    );
    assert_eq!(
        render("foo \n[[span_ class=\"sc\"]]bar[[/span]]"),
        "foo <span class=\"sc\">bar</span>",
    );
}

#[test]
fn wikidot_refcorr218_scored_span_never_hoists_leading_ws() {
    let page_info = dummy_page_info();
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
            "i526-scored-span-inline-lead-trail-ws",
            "a[[span_ class=\"s\"]]  foo  [[/span]]b",
            "<p>a<span class=\"s\">foo</span>b</p>",
        ),
        (
            "i526-scored-span-ws-only-attr",
            "a[[span_ class=\"w\"]]   [[/span]]b",
            "<p>ab</p>",
        ),
        (
            "i526-scored-span-unattr-lead-trail-ws",
            "a[[span_]]  foo  [[/span]]b",
            "<p>a<span>foo</span>b</p>",
        ),
        (
            "i526-scored-span-ws-only-unattr",
            "a[[span_]]   [[/span]]b",
            "<p>ab</p>",
        ),
        (
            "i526-scored-span-multiline-lead-space",
            "x[[span_ class=\"sp\"]] a\nb\n[[/span]]",
            "x<span class=\"sp\">a<br />\nb</span>",
        ),
        (
            "i526-scored-span-ws-only-refcorr146",
            "a[[span_ class=\"sp\"]]   [[/span]]b",
            "<p>ab</p>",
        ),
        (
            "i526-var-scored-span-tab-lead-trail",
            "a[[span_ class=\"s\"]]\tfoo\t[[/span]]b",
            "<p>a<span class=\"s\">foo</span>b</p>",
        ),
        (
            "i526-var-scored-span-bq-and-deflist",
            "> a[[span_ class=\"s1\"]]  foo  [[/span]]b\n\n: k : c[[span_ class=\"w1\"]]   [[/span]]d",
            "<blockquote><p>a<span class=\"s1\">foo</span>b</p></blockquote><dl>\n<dt>k</dt>\n<dd>cd</dd>\n</dl>\n",
        ),
        (
            "i526-ctrl-plain-span-lead-trail-ws",
            "a[[span class=\"p\"]]  foo  [[/span]]b",
            "<p>a <span class=\"p\">foo</span> b</p>",
        ),
        (
            "i526-ctrl-plain-span-ws-only-attr",
            "a[[span class=\"w\"]]   [[/span]]b",
            "<p>a b</p>",
        ),
        (
            "i526-ctrl-plain-span-unattr-lead-ws",
            "a[[span]]  foo  [[/span]]b",
            "<p>a <span>foo</span> b</p>",
        ),
        (
            "i526-ctrl-scored-span-outer-space-kept",
            "a [[span_ class=\"s\"]]  foo  [[/span]]b",
            "<p>a <span class=\"s\">foo</span>b</p>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr221_span_collapsible_deflist_heading_parity() {
    let page_info = dummy_page_info();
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
            "i539-span-ws-only-id",
            "a[[span id=\"x\"]]   [[/span]]b",
            "<p>a <span id=\"u-x\"></span>b</p>",
        ),
        (
            "i539-scored-span-ws-only-id",
            "a[[span_ id=\"x\"]]   [[/span]]b",
            "<p>a<span id=\"u-x\"></span>b</p>",
        ),
        (
            "i539-var-span-ws-only-id-multi-attr",
            "c[[span_ id=\"myid2\" data-Foo=\"  bar  \" role=\"note\"]]   [[/span]]d",
            "<p>c<span id=\"u-myid2\" role=\"note\" data-foo=\"bar\"></span>d</p>",
        ),
        (
            "i539-ctrl-span-ws-only-no-id",
            "a[[span role=\"note\" style=\"color:red\"]]   [[/span]]b",
            "<p>a b</p>",
        ),
        (
            "i540-nested-size-collapsible",
            "[[size 120%]][[size 80%]][[collapsible]]body[[/collapsible]][[/size]][[/size]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">body</span></p></div></div></div>",
        ),
        (
            "i540-nested-size-collapsible-both",
            "[[size 120%]][[size 80%]][[collapsible show=\"nest\" hide=\"hnest\" hideLocation=\"both\"]]\nnested size body\n[[/collapsible]][[/size]][[/size]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">nest</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">hnest</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">nested size body</span></p></div><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">hnest</a></span></div></div></div>",
        ),
        (
            "i540-var-triple-size-collapsible",
            "[[size 150%]][[size 120%]][[size 80%]][[collapsible]]deep[[/collapsible]][[/size]][[/size]][[/size]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:150%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:150%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:150%;\">deep</span></p></div></div></div>",
        ),
        (
            "i540-ctrl-single-size-collapsible",
            "[[size 120%]][[collapsible show=\"s\" hide=\"h\"]]body[[/collapsible]][[/size]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:120%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></span></div><div class=\"collapsible-block-content\"><p><span style=\"font-size:120%;\">body</span></p></div></div></div>",
        ),
        (
            "i541-deflist-plain-span-colon-class",
            ": c [[span class=\"y\"]] : [[/span]] d : def2",
            "<dl>\n<dt>c</dt>\n<dd>d : def2</dd>\n</dl>\n",
        ),
        (
            "i541-deflist-plain-span-colon-id",
            ": c [[span id=\"y\"]] : [[/span]] d : def2",
            "<dl>\n<dt>c <span id=\"u-y\"></span></dt>\n<dd><span id=\"u-y\"></span> d : def2</dd>\n</dl>\n",
        ),
        (
            "i541-var-deflist-plain-span-lead-colon",
            ": c [[span class=\"y\"]] : bar[[/span]] d : def2",
            "<dl>\n<dt>c</dt>\n<dd><span class=\"y\">bar</span> d : def2</dd>\n</dl>\n",
        ),
        (
            "i541-ctrl-deflist-scored-span-colon",
            ": a [[span_ class=\"x\"]] : [[/span]] b : def1",
            "<dl>\n<dt>a <span class=\"x\">:</span> b</dt>\n<dd>def1</dd>\n</dl>\n",
        ),
        (
            "i553-heading-trail-space-empty-raw",
            "+ Head2 @@@@",
            "<h1 id=\"toc0\"><span>Head2 </span></h1>",
        ),
        (
            "i553-var-heading-notoc-trail-space-empty-raw",
            "+* Head2 @@@@",
            "<h1><span>Head2 </span></h1>",
        ),
        (
            "i553-var-heading-h2-multi-space-empty-raw",
            "++ Head2   @@@@",
            "<h2 id=\"toc0\"><span>Head2 </span></h2>",
        ),
        (
            "i553-ctrl-heading-plain-trail-space",
            "+ Head2",
            "<h1 id=\"toc0\"><span>Head2</span></h1>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr159_score_span_inside_size() {
    let page_info = dummy_page_info();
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
            "i303-live-witness-raw-size-span-scored-ol",
            "@@ @<lead>@ @@  \n\n[[size 1.2em]] \n[[span_]]\n\nb\n[[/span]]\n[[/size]]  \n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
            "<span style=\"font-size:1.2em;\"><span>b</span></span><ol>\n<li>a</li>\n</ol>",
        ),
        (
            "i303-probe-size-span-scored-ol-no-lead",
            "[[size 1.2em]] \n[[span_]]\n\nb\n[[/span]]\n[[/size]]  \n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]",
            "<span style=\"font-size:1.2em;\"><span>b</span></span><ol>\n<li>a</li>\n</ol>",
        ),
        (
            "ctrl-i303-probe-raw-size-span-no-list",
            "@@ @<lead>@ @@  \n\n[[size 1.2em]] \n[[span_]]\n\nb\n[[/span]]\n[[/size]]",
            "<p><span style=\"font-size:1.2em;\"><span>b</span></span></p>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr176_unclosed_scored_span_pairing() {
    let page_info = dummy_page_info();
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
            "i392-w61-s1-min-03-unclosed-scored-span-before-plain-span",
            "[[span_ class=\"s1\"]]\na\n[[span class=\"s2\"]]\nb\n[[/span]]",
            "<span class=\"s1\">a<br />\n[[span class=&quot;s2&quot;]]<br />\nb</span>",
        ),
        (
            "i392-var-inline-unclosed-scored-span-before-plain-span",
            "[[span_ class=\"s1\"]]a [[span class=\"s2\"]]b[[/span]]",
            "<span class=\"s1\">a [[span class=&quot;s2&quot;]]b</span>",
        ),
        (
            "i392-var-two-scored-spans-single-close",
            "[[span_ class=\"s1\"]]\na\n[[span_ class=\"s2\"]]\nb\n[[/span]]",
            "<span class=\"s1\">a<br />\n[[span_ class=&quot;s2&quot;]]<br />\nb</span>",
        ),
        (
            "i392-var-plain-span-before-scored-span-single-close",
            "[[span class=\"s1\"]]\na\n[[span_ class=\"s2\"]]\nb\n[[/span]]",
            "<p><span class=\"s1\"><br />\na<br />\n[[span_ class=&quot;s2&quot;]]<br />\nb<br /></span></p>",
        ),
        (
            "ctrl-i392-balanced-scored-span-nested-plain-span",
            "[[span_ class=\"s1\"]]\na\n[[span class=\"s2\"]]\nb\n[[/span]]\nc\n[[/span]]",
            "<span class=\"s1\">a<br />\n<span class=\"s2\"><br />\nb<br /></span><br />\nc</span>",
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
fn wikidot_refcorr190_scored_span_trailing_ws_before_break() {
    let page_info = dummy_page_info();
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
            "i425-min-01-scored-span-before-newline",
            "[[div_ class=\"a\"]]\nd\n[[/div]]\n[[span_ class=\"b\"]]  span inner  [[/span]]\nafter",
            "<div class=\"a\">d</div><span class=\"b\">span inner</span>after",
        ),
        (
            "i425-min-03-scored-span-blank-line-math",
            "[[code]]\nx\n[[/code]]\n\n[[span_ class=\"rs\"]]s [[/span]]\n\n[[math]]\ny = 1\n[[/math]]",
            "<div class=\"code\">\n<pre><code>x</code></pre></div><span class=\"rs\">s</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 1 \\end{equation}</div>",
        ),
        (
            "i425-var-01-scored-span-tabs-blank-line",
            "[[span_ class=\"b\"]]\tspan inner\t[[/span]]\n\nafter",
            "<p><span class=\"b\">span inner</span>after</p>",
        ),
        (
            "i425-var-03-scored-span-unattributed-newline",
            "[[span_]]inner [[/span]]\nafter",
            "<p><span>inner</span>after</p>",
        ),
        (
            "i425-var-04-scored-span-newline-strong",
            "[[span_ class=\"b\"]]inner [[/span]]\n**after**",
            "<p><span class=\"b\">inner</span><strong>after</strong></p>",
        ),
        (
            "i425-ctrl-01-unscored-span-before-newline",
            "[[div_ class=\"a\"]]\nd\n[[/div]]\n[[span class=\"b\"]]  span inner  [[/span]]\nafter",
            "<div class=\"a\">d</div><br />\n<span class=\"b\">span inner</span><br />\nafter",
        ),
        (
            "i425-ctrl-03-scored-span-outer-space-before-newline",
            "[[div_ class=\"a\"]]\nd\n[[/div]]\n[[span_ class=\"b\"]]  span inner  [[/span]] \nafter",
            "<div class=\"a\">d</div><span class=\"b\">span inner</span><br />\nafter",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr192_scored_span_lead_ws_after_break() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (name, source, expected) in [
        (
            "i438-min-02-span-nl-scored-span-lead-ws",
            "[[span_]]a[[/span]]\n[[span_]]  x  [[/span]]",
            "<span>a</span><span>x</span>",
        ),
        (
            "i438-var-02-text-nl-scored-span-lead-ws",
            "a\n[[span_]]  x  [[/span]]",
            "a<span>x</span>",
        ),
        (
            "i438-ctrl-02-unscored-span-lead-ws",
            "a[[span]]  x  [[/span]]",
            "<p>a <span>x</span></p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr195_span_anchor_blockquote_deflist_parity() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (name, source, expected) in [
        (
            "i445-list-scored-anchor-empty-bq",
            "* Bullet\n\n[[a_ href=\"https://example.com\"]]\n[[/a]]\n> Blockquote line",
            "<ul>\n<li>Bullet<a href=\"https://example.com\"></a></li>\n</ul><p>Blockquote line</p>",
        ),
        (
            "i445-list-scored-anchor-nonempty-bq",
            "* Bullet\n\n[[a_ href=\"https://example.com\"]]\nX\n[[/a]]\n> Blockquote line",
            "<ul>\n<li>Bullet<a href=\"https://example.com\">X</a></li>\n</ul><p>Blockquote line</p>",
        ),
        (
            "i445-ol-scored-anchor-bq",
            "# Numbered\n\n[[a_ href=\"https://example.com\"]]\nX\n[[/a]]\n> Blockquote line",
            "<ol>\n<li>Numbered<a href=\"https://example.com\">X</a></li>\n</ol><p>Blockquote line</p>",
        ),
        (
            "i445-ctrl-para-scored-anchor-bq",
            "Para\n\n[[a_ href=\"https://example.com\"]]\n[[/a]]\n> Blockquote line",
            "Para<a href=\"https://example.com\"></a><blockquote><p>Blockquote line</p></blockquote>",
        ),
        (
            "i446-deflist-scored-span-prose",
            ": k2 : v2[[span_]]\n[[/span]]\nPlain after deflist",
            "<dl>\n<dt>k2</dt>\n<dd>v2Plain after deflist</dd>\n</dl>\n",
        ),
        (
            "i446-deflist-scored-span-nonempty-prose",
            ": k2 : v2[[span_]]x[[/span]]\nPlain after deflist",
            "<dl>\n<dt>k2</dt>\n<dd>v2<span>x</span>Plain after deflist</dd>\n</dl>\n",
        ),
        (
            "i446-ctrl-deflist-unscored-span-prose",
            ": k2 : v2[[span]]x[[/span]]\nPlain after deflist",
            "<dl>\n<dt>k2</dt>\n<dd>v2<span>x</span></dd>\n</dl>\n<p>Plain after deflist</p>",
        ),
        (
            "i447-scored-span-trail-space-inline",
            "[[span_]]b [[/span]]c",
            "<p><span>b</span>c</p>",
        ),
        (
            "i447-scored-span-emdash-trail-space",
            "[[span_]]b-- [[/span]]c",
            "<p><span>b&#8212;</span>c</p>",
        ),
        (
            "i447-ctrl-unscored-span-trail-space",
            "[[span]]b [[/span]]c",
            "<p><span>b</span> c</p>",
        ),
        (
            "i448-scored-anchor-trail-blank-prose",
            "[[a_ href=\"https://example.com/b2\"]]\n\nx\n\n[[/a]]\n\ny",
            "<p><a href=\"https://example.com/b2\">x</a>y</p>",
        ),
        (
            "i448-scored-anchor-multi-trail-blanks",
            "[[a_ href=\"https://example.com/b2\"]]\nx\n\n\n[[/a]]\ny",
            "<p><a href=\"https://example.com/b2\">x</a>y</p>",
        ),
        (
            "i448-ctrl-scored-anchor-internal-nl",
            "[[a_ href=\"https://example.com/b2\"]]\nx\nz\n[[/a]]\n\ny",
            "<p><a href=\"https://example.com/b2\">x<br />\nz</a>y</p>",
        ),
        (
            "i449-ws-only-scored-span-between-nl",
            "a\n[[span_]]  [[/span]]\nb",
            "<p>ab</p>",
        ),
        (
            "i449-tab-only-scored-span-between-nl",
            "a\n[[span_]]\t[[/span]]\nb",
            "<p>ab</p>",
        ),
        (
            "i449-ctrl-ws-only-unscored-span-inline",
            "a[[span]]  [[/span]]b",
            "<p>a b</p>",
        ),
        (
            "i450-list-scored-span-bq",
            "* a [[span_]]b[[/span]]\n\n> q",
            "<ul>\n<li>a <span>b</span></li>\n</ul><p>q</p>",
        ),
        (
            "i450-ctrl-para-scored-span-bq",
            "a [[span_]]b[[/span]]\n\n> q",
            "a <span>b</span><blockquote><p>q</p></blockquote>",
        ),
    ] {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr212_span_deflist_blockquote_collapsible_parity() {
    let page_info = dummy_page_info();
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
            "i504-min-deflist-ml-span-next-deflist",
            ": t1 : [[span_]]\na\n[[/span]]\n: t2 : d2",
            "<dl>\n<dt>t1</dt>\n<dd><span>a</span>: t2 : d2</dd>\n</dl>\n",
        ),
        (
            "i504-var-deflist-ml-span-attr-next-deflist",
            ": t1 : [[span_ class=\"x\"]]\nline1\n[[/span]]\n: t2 : d2",
            "<dl>\n<dt>t1</dt>\n<dd><span class=\"x\">line1</span>: t2 : d2</dd>\n</dl>\n",
        ),
        (
            "i504-var-deflist-ml-span-blank-next-deflist",
            ": t1 : [[span_]]\na\n[[/span]]\n\n: t2 : d2",
            "<dl>\n<dt>t1</dt>\n<dd><span>a</span>: t2 : d2</dd>\n</dl>\n",
        ),
        (
            "i504-ctrl-standalone-ml-span-next-deflist",
            "[[span_]]\na\n[[/span]]\n: t2 : d2",
            "<p><span>a</span>: t2 : d2</p>",
        ),
        (
            "i506-min-plain-span-spaces-nl-scored-span",
            "[[span]]a[[/span]]   \n[[span_]]b[[/span]]",
            "<span>a</span> <span>b</span>",
        ),
        (
            "i506-var-plain-span-single-space-nl-scored-span",
            "[[span class=\"a\"]]p1[[/span]] \n[[span_ class=\"b\"]]p2[[/span]]",
            "<span class=\"a\">p1</span> <span class=\"b\">p2</span>",
        ),
        (
            "i506-var-plain-span-spaces-blank-scored-span",
            "[[span]]a[[/span]]   \n\n[[span_]]b[[/span]]",
            "<span>a</span> <span>b</span>",
        ),
        (
            "i506-ctrl-plain-span-nl-scored-span",
            "[[span]]a[[/span]]\n[[span_]]b[[/span]]",
            "<span>a</span><br />\n<span>b</span>",
        ),
        (
            "i506-ctrl-plain-span-blank-scored-span",
            "[[span]]a[[/span]]\n\n[[span_]]b[[/span]]",
            "<p><span>a</span></p><span>b</span>",
        ),
        (
            "i508-min-note-deflist-span-bq-collapsible",
            "[[note]]\n: Key : [[span_ class=\"val\"]]Value   [[/span]]\n> [[collapsible show=\"More\"]]\n> > nested quote @@[[/collapsible]]@@\n> [!-- indented --]\n> [[/collapsible]]\n[[/note]]",
            "<div class=\"wiki-note\"><dl>\n<dt>Key</dt>\n<dd><span class=\"val\">Value</span></dd>\n</dl>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">More</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>&gt; nested quote <span style=\"white-space: pre-wrap;\">[[/collapsible]]</span></p></div></div></div></div>",
        ),
        (
            "i508-var-deflist-span-bq-collapsible",
            ": Key : [[span_]]Value[[/span]]\n> [[collapsible show=\"Open\"]]\n> body\n> [[/collapsible]]",
            "<dl>\n<dt>Key</dt>\n<dd><span>Value</span></dd>\n</dl>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>body</p></div></div></div>",
        ),
        (
            "i508-var-deflist-span-bq-plain",
            ": Key : [[span_]]Value[[/span]]\n> quoted line",
            "<dl>\n<dt>Key</dt>\n<dd><span>Value</span></dd>\n</dl>\n<p>quoted line</p>",
        ),
        (
            "i508-var-deflist-span-blank-bq-collapsible",
            ": Key : [[span_]]Value[[/span]]\n\n> [[collapsible show=\"Open\"]]\n> body\n> [[/collapsible]]",
            "<dl>\n<dt>Key</dt>\n<dd><span>Value</span></dd>\n</dl>\n<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">Open</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>body</p></div></div></div>",
        ),
        (
            "i508-ctrl-note-deflist-plain-bq-collapsible",
            "[[note]]\n: Key : Value\n> [[collapsible show=\"More\"]]\n> > nested quote @@[[/collapsible]]@@\n> [!-- indented --]\n> [[/collapsible]]\n[[/note]]",
            "<div class=\"wiki-note\"><dl>\n<dt>Key</dt>\n<dd>Value</dd>\n</dl>\n<blockquote><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">More</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>&gt; nested quote <span style=\"white-space: pre-wrap;\">[[/collapsible]]</span></p></div></div></div></blockquote></div>",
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
fn wikidot_refcorr215_span_deflist_comments_parity() {
    let page_info = dummy_page_info();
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
            "i521-min-deflist-two-items",
            ": [[span_ class=\"x\"]]t1[[/span]] : [[span_ class=\"y\"]]d1[[/span]]\n: t2 : d2",
            "<dl>\n<dt><span class=\"x\">t1</span></dt>\n<dd><span class=\"y\">d1</span>: t2 : d2</dd>\n</dl>\n",
        ),
        (
            "i521-min-deflist-then-para",
            ": [[span_ class=\"x\"]]t1[[/span]] : [[span_ class=\"y\"]]d1[[/span]]\n\nafter",
            "<dl>\n<dt><span class=\"x\">t1</span></dt>\n<dd><span class=\"y\">d1</span>after</dd>\n</dl>\n",
        ),
        (
            "i521-var-deflist-blank-divalign",
            ": t2 : [[span_]]b[[/span]]\n\n[[>]]\nright\n[[/>]]",
            "<dl>\n<dt>t2</dt>\n<dd><span>b</span>[[&gt;]]</dd>\n</dl>\n<p>right<br />\n[[/&gt;]]</p>",
        ),
        (
            "i521-var-deflist-adjacent-spans",
            ": t1 : [[span_]]a[[/span]][[span_]]b[[/span]]\n: t2 : d2",
            "<dl>\n<dt>t1</dt>\n<dd><span>a</span><span>b</span>: t2 : d2</dd>\n</dl>\n",
        ),
        (
            "i521-var-deflist-eof",
            ": [[span_ class=\"x\"]]term[[/span]] : [[span_ class=\"y\"]]def[[/span]]",
            ": <span class=\"x\">term</span> : <span class=\"y\">def</span>",
        ),
        (
            "i521-ctrl-deflist-trail-space",
            ": t1 : [[span_]]a[[/span]] \n: t2 : d2",
            "<dl>\n<dt>t1</dt>\n<dd><span>a</span></dd>\n<dt>t2</dt>\n<dd>d2</dd>\n</dl>\n",
        ),
        (
            "i522-min-scored-span-spaces-nl-scored-span",
            "[[span_]]c[[/span]]   \n[[span_]]d[[/span]]",
            "<span>c</span> <span>d</span>",
        ),
        (
            "i522-min-scored-span-spaces-blank-scored-span",
            "[[span_]]e[[/span]]   \n\n[[span_]]f[[/span]]",
            "<span>e</span> <span>f</span>",
        ),
        (
            "i522-var-scored-span-single-space-nl-scored-span",
            "[[span_ class=\"a\"]]x[[/span]] \n[[span_ class=\"b\"]]y[[/span]]",
            "<span class=\"a\">x</span> <span class=\"b\">y</span>",
        ),
        (
            "i522-ctrl-scored-span-spaces-nl-text",
            "[[span_]]c[[/span]]   \nd",
            "<p><span>c</span><br />\nd</p>",
        ),
        (
            "i518-min-scored-span-indented-comments-both",
            "[[span_]]\n   [!-- in s --]\ns\n   [!-- end s --]\n[[/span]]",
            "<span>s</span>",
        ),
        (
            "i518-var-scored-span-indented-comment-lead",
            "[[span_ class=\"s\"]]\n   [!-- lead --]\nbody\n[[/span]]",
            "<span class=\"s\">body</span>",
        ),
        (
            "i518-var-scored-span-indented-comment-trail",
            "[[span_ class=\"s\"]]\nbody\n   [!-- trail --]\n[[/span]]",
            "<span class=\"s\">body</span>",
        ),
        (
            "i518-ctrl-plain-span-indented-comment",
            "[[span]]\n   [!-- in plain --]\ns\n[[/span]]",
            "<p><span><br />\n<br />\ns<br /></span></p>",
        ),
        (
            "rc327-02-scored-span-list-into-size-line",
            "[[span_ class=\"w0\"]]\n* \"q\" -- en ... p\\\nq\n* --del--\n[[/span]]\n[[size 110%]]\n[[a href=\"#a0\"]]\n* [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n* a _\nb\n[[/a]]\n[[/size]]\n[[span class=\"w0\"]]\n[[size 110%]]\n[[note]]\n----\n[[/note]]\n[[/size]]\n[[/span]]",
            "<p><span class=\"w0\">* &quot;q&quot; &#8212; en &#8230; pq</span></p><ul>\n<li><span class=\"w0\"><span style=\"text-decoration: line-through;\">del</span></span></li>\n</ul><p><span style=\"font-size:110%;\"><a href=\"#a0\"></a></span></p><ul>\n<li><span style=\"font-size:110%;\"><a href=\"#a0\"></a><a href=\"#u\">ua</a> <a href=\"#k\">sa</a>* a<br />\nb</span></li>\n</ul><p><span style=\"font-size:110%;\"><br /></span><br />\n<span class=\"w0\"><br /></span></p><div class=\"wiki-note\"><hr></div><span class=\"w0\"><br /></span><br />\n",
        ),
        (
            "refcorr334-12-scored-span-list-in-anchor",
            "[[a href=\"#w170\"]]\n# o170\n## oo170 [[span_ class=\"s170\"]]y170[[/span]]\n\n[[span_ class=\"s171\"]]\n# sl171\n[[/span]]\n\n* u172\n[[/a]]",
            "<p><a href=\"#w170\"></a></p><ol>\n<li><a href=\"#w170\">o170</a></li>\n</ol><p><a href=\"#w170\">## oo170 <span class=\"s170\">y170</span><span class=\"s171\"># sl171</span>* u172<br /></a></p>",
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
fn wikidot_scored_span_inside_format_container_keeps_line_break() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (source, expected) in [
        (
            "**[[span_]]b[[/span]]**\nz",
            "<p><strong><span>b</span></strong><br />\nz</p>",
        ),
        (
            "//[[a_]]b[[/a]]//\nz",
            "<p><em><a href=\"\">b</a></em><br />\nz</p>",
        ),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "source: {source}");
    }
}
