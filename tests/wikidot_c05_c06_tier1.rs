use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("c05-c06-tier1"),
        category: None,
        site: Cow::Borrowed("c05-c06-tier1"),
        title: Cow::Borrowed("C05 C06 Tier-1 parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn c05_scored_span_trailing_blank_grid_matches_wikidot() {
    for (case_id, source, expected) in [
        ("b01", "[[span_]]\na\n\n[[/span]]\n", "<span>a</span>"),
        (
            "b02",
            "[[span_ class=\"c\"]]\na\n\n[[/span]]\n",
            "<span class=\"c\">a</span>",
        ),
        ("b03", "[[span_]]a\n\n[[/span]]\n", "<span>a</span>"),
        (
            "b04",
            "[[span_]]\na\nb\n\n[[/span]]\n",
            "<span>a<br />\nb</span>",
        ),
        (
            "b05",
            "[[span_]]\na\n\n[[/span]] tail\n",
            "<p><span>a</span> tail</p>",
        ),
        (
            "b06",
            "[[span_]]\na\n\nb[[/span]]\n",
            "<p><span>a</span></p><span>b</span>",
        ),
        ("b07", "[[span_]]\na\n\n\n[[/span]]\n", "<span>a</span>"),
        (
            "b08",
            "[[span]]\na\n\n[[/span]]\n",
            "<p><span><br />\na</span></p>",
        ),
        (
            "b09",
            "[[span_]]\na\n\n[[/span]]\n\nz\n",
            "<p><span>a</span>z</p>",
        ),
        ("b10", "x\n[[span_]]\na\n\n[[/span]]\n", "x<span>a</span>"),
        ("b11", "[[span_]]\n\na\n\n[[/span]]\n", "<span>a</span>"),
        ("b12", "[[div_]]\na\n\n[[/div]]\n", "<div>a</div>"),
        ("b13", "[[span_]]\na\n \n[[/span]]\n", "<span>a</span>"),
        (
            "b14",
            "[[span_]]\n**b**\n\n[[/span]]\n",
            "<span><strong>b</strong></span>",
        ),
        (
            "b15",
            "[[span_]]a\n\nb\n\n[[/span]]\n",
            "<p><span>a</span></p><span>b</span>",
        ),
        ("empty", "[[span_]]\n\n[[/span]]", ""),
        (
            "lead-para",
            "p\n\n[[span_]]\na\n\n[[/span]]",
            "p<span>a</span>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }
}

#[test]
fn c05_scored_span_claims_closer_over_unmatched_inner_span() {
    for (case_id, source, expected) in [
        (
            "ak-054",
            "[[span_]][[span]][[/div]][[/span]]",
            "<span>[[span]][[/div]]</span>",
        ),
        (
            "nested-unmatched",
            "[[span_]]a[[span]]b[[/span]]",
            "<span>a[[span]]b</span>",
        ),
        (
            "nested-balanced",
            "[[span_]]a[[span]]b[[/span]]c[[/span]]",
            "<span>a<span>b</span>c</span>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }
}

#[test]
fn c06_size_raw_escapes_do_not_poison_or_flatten_shadow_heads() {
    for (case_id, source, expected) in [
        (
            "ftml-02",
            "@@[[size larger]]@@\n[[size small]]a[[/size]]",
            "<p><span style=\"white-space: pre-wrap;\">[[size&#32;larger]]</span><br />\n<span style=\"font-size:small;\">a</span></p>",
        ),
        (
            "rawold-size-shield",
            "``[[size larger]]``\n[[size small]]a[[/size]]",
            "<p>[[size larger]]<br />\n<span style=\"font-size:small;\">a</span></p>",
        ),
        (
            "ao4-z5",
            "[[size @@120%@@]]hi[[/size]]",
            "<p>[[size <span style=\"white-space: pre-wrap;\">120%</span>]]hi[[/size]]</p>",
        ),
        (
            "angle-raw-in-size-head",
            "[[size @<120%>@]]hi[[/size]]",
            "<p>[[size <span style=\"white-space: pre-wrap;\">120%</span>]]hi[[/size]]</p>",
        ),
        (
            "rawold-in-size-head",
            "[[size ``120%``]]x[[/size]]",
            "<p>[[size 120%]]x[[/size]]</p>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }
}

#[test]
fn c06_url_rawold_boundary_applies_across_all_autolink_entry_points() {
    for (case_id, source, expected) in [
        (
            "http-host",
            "http://a``x``y",
            "<p><a href=\"http://a\">http://a</a>xy</p>",
        ),
        (
            "ssh-host",
            "ssh://a``x``y",
            "<p><a href=\"ssh://a\">ssh://a</a>xy</p>",
        ),
        (
            "glued-http-host",
            "9http://a``x``y",
            "<p>9<a href=\"http://a\">http://a</a>xy</p>",
        ),
        (
            "star-ssh-host",
            "*ssh://a``x``y",
            "<p><a href=\"ssh://a\" target=\"_blank\">ssh://a</a>xy</p>",
        ),
        (
            "star-http-host",
            "*http://a``x``y",
            "<p><a href=\"http://a\" target=\"_blank\">http://a</a>xy</p>",
        ),
        ("http-nohost", "http://``x``y", "<p>http://xy</p>"),
        ("ssh-nohost", "ssh://``x``y", "<p>ssh://xy</p>"),
        ("glued-nohost", "9http://``x``y", "<p>9http://xy</p>"),
        (
            "ssh-bold-tail",
            "ssh://a``x``**b**",
            "<p><a href=\"ssh://a\">ssh://a</a>x<strong>b</strong></p>",
        ),
        (
            "glued-bold-tail",
            "9http://a``x``**b**",
            "<p>9<a href=\"http://a\">http://a</a>x<strong>b</strong></p>",
        ),
        (
            "http-dot",
            "http://a.``x``y",
            "<p><a href=\"http://a\">http://a</a>.xy</p>",
        ),
        (
            "ssh-dot",
            "ssh://a.``x``y",
            "<p><a href=\"ssh://a\">ssh://a</a>.xy</p>",
        ),
        (
            "ssh-unclosed",
            "ssh://a``x",
            "<p><a href=\"ssh://a``x\">ssh://a``x</a></p>",
        ),
        (
            "ssh-comment-nohost",
            "ssh://[!--c--]``x``y",
            "<p>ssh://xy</p>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }
}

#[test]
fn c05_repeated_unmatched_scored_spans_stay_within_linear_work() {
    let source = "[[span_]] ".repeat(1_024);
    ftml::reset_work();
    let html = render_wikidot(&source);
    assert!(html.contains("[[span_]]"));
    assert!(
        ftml::work_within_linear_bound(256, 4_096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
}

#[test]
fn tier1_probe_divcross_inline_scope_segments_match_live() {
    for (case_id, source, expected) in [
        (
            "h01-23",
            "= centered [[div]]\nx\n[[/div]]",
            "<p style=\"text-align: center;\">centered</p><div><p>x</p></div>",
        ),
        (
            "div-center",
            "= [[div]]\n= xdivcenter\n= [[/div]]",
            "<p style=\"text-align: center;\"></p><div><p style=\"text-align: center;\">xdivcenter</p><p style=\"text-align: center;\"></p></div>",
        ),
        (
            "cross-list-heading",
            "* [[span]]\n+ [[/span]]",
            "<h1 id=\"toc0\"></h1>",
        ),
        (
            "cross-list-center",
            "* [[span]]\n= [[/span]]",
            "<p style=\"text-align: center;\"></p>",
        ),
        (
            "span-cross-heading",
            "[[span]]\n+ [[/span]]",
            "<h1 id=\"toc0\"></h1>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }
}
