use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("residuals-div-c05"),
        category: None,
        site: Cow::Borrowed("residuals-div-c05"),
        title: Cow::Borrowed("Residuals div C05 parity"),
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
fn c05_scored_div_claims_closer_over_unmatched_inner_div() {
    for (case_id, source, expected) in [
        ("ak-041", "[[div_]]\n[[div]][[/div]]", "<div>[[div]]</div>"),
        (
            "ak-041-text",
            "[[div_]]\n[[div]]x[[/div]]",
            "<div>[[div]]x</div>",
        ),
        (
            "ak-041-newline",
            "[[div_]]\n[[div]]\n[[/div]]",
            "<div>[[div]]</div>",
        ),
        (
            "ak-041-scored-inner",
            "[[div_]]\n[[div_]][[/div]]",
            "<div>[[div_]]</div>",
        ),
        (
            "ak-041-balanced-empty",
            "[[div_]]\n[[div]]\n[[/div]]\n[[/div]]",
            "",
        ),
        (
            "ak-041-balanced-content",
            "[[div_]]\n[[div]]\nx\n[[/div]]\n[[/div]]",
            "<div><div><p>x</p></div></div>",
        ),
        (
            "ak-041-scored-close-rejected",
            "[[div_]]\n[[div]][[/div_]]",
            "<p>[[div_]]<br />\n[[div]][[/div_]]</p>",
        ),
        (
            "ak-041-scored-close-then-unscored",
            "[[div_]]\n[[/div_]]\n[[/div]]",
            "<div>[[/div_]]</div>",
        ),
        (
            "ak-041-same-line-stays-literal",
            "[[div_]][[div]][[/div]]",
            "<p>[[div_]][[div]][[/div]]</p>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }
}

#[test]
fn c05_repeated_unmatched_scored_divs_stay_within_linear_work() {
    let source = "[[div_]]\n".repeat(1_024);
    ftml::reset_work();
    let html = render_wikidot(&source);
    assert!(html.contains("[[div_]]"));
    assert!(
        ftml::work_within_linear_bound(256, 4_096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
}

#[test]
fn c05_scored_div_before_heading_keeps_leading_inline_unwrapped() {
    for (case_id, source, expected) in [
        (
            "ak-047",
            "[[div_]]\n[[[a]]]\n+ h\n[[/div]]",
            "<div><a href=\"/a\">a</a>\n<h1 id=\"toc0\"><span>h</span></h1></div>",
        ),
        (
            "ak-047-text",
            "[[div_]]\na\n+ h\n[[/div]]",
            "<div>a\n<h1 id=\"toc0\"><span>h</span></h1></div>",
        ),
        (
            "ak-047-bold",
            "[[div_]]\n**a**\n+ h\n[[/div]]",
            "<div><strong>a</strong>\n<h1 id=\"toc0\"><span>h</span></h1></div>",
        ),
        (
            "ak-047-two-paras",
            "[[div_]]\n[[[a]]]\n\n[[[b]]]\n+ h\n[[/div]]",
            "<div><a href=\"/a\">a</a>\n<p><a href=\"/b\">b</a></p>\n<h1 id=\"toc0\"><span>h</span></h1></div>",
        ),
        (
            "ak-047-heading-first",
            "[[div_]]\n+ h\n[[[a]]]\n[[/div]]",
            "<div><h1 id=\"toc0\"><span>h</span></h1><a href=\"/a\">a</a></div>",
        ),
        (
            "ak-047-after-heading",
            "[[div_]]\n[[[a]]]\n+ h\n[[[b]]]\n[[/div]]",
            "<div><a href=\"/a\">a</a>\n<h1 id=\"toc0\"><span>h</span></h1>\n<a href=\"/b\">b</a></div>",
        ),
        (
            "ak-047-unscored-keeps-p",
            "[[div]]\n[[[a]]]\n+ h\n[[/div]]",
            "<div><p><a href=\"/a\">a</a></p><h1 id=\"toc0\"><span>h</span></h1></div>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }
}

#[test]
fn tier1_probe_divcross_list_div_heading_close_does_not_reopen_span() {
    for (case_id, source, expected) in [
        (
            "divcross-seg",
            "* [[div]]\nalpha702\nbeta702\n+ [[/div]]\n\nL-cross-div-body-end",
            "<p>alpha702<br />\nbeta702</p><h1 id=\"toc0\"></h1><p>L-cross-div-body-end</p>",
        ),
        (
            "divcross-list-only",
            "* [[div]]\n+ [[/div]]\n\nL-cross-div-body-end",
            "<h1 id=\"toc0\"></h1><p>L-cross-div-body-end</p>",
        ),
        (
            "divcross-note",
            "* [[note]]\nalpha702\n+ [[/note]]\n\nL-end",
            "<ul>\n<li><div class=\"wiki-note\"></div></li>\n</ul><p>alpha702</p><h1 id=\"toc0\"></h1><p>L-end</p>",
        ),
        (
            "divcross-non-list-keeps-span",
            "[[div]]\nalpha702\nbeta702\n+ [[/div]]\n\nL-cross-div-body-end",
            "<div><p>alpha702<br />\nbeta702</p><h1 id=\"toc0\"></h1><p><span>L-cross-div-body-end</span></p></div>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }

    let full_probe_divcross = concat!(
        "L-div-list-start\n\n",
        "* [[div]]\n* xdivlist\n* [[/div]]\n\n",
        "L-div-list-end\n\n",
        "L-div-heading-start\n\n",
        "+ [[div]]\n+ xdivheading\n+ [[/div]]\n\n",
        "L-div-heading-end\n\n",
        "L-div-center-start\n\n",
        "= [[div]]\n= xdivcenter\n= [[/div]]\n\n",
        "L-div-center-end\n\n",
        "L-div-bq-start\n\n",
        "> [[div]]\n> xdivbq\n> [[/div]]\n\n",
        "L-div-bq-end\n\n",
        "L-cross-list-heading-start\n\n",
        "* [[span]]\n+ [[/span]]\n\n",
        "L-cross-list-heading-end\n\n",
        "L-cross-list-center-start\n\n",
        "* [[span]]\n= [[/span]]\n\n",
        "L-cross-list-center-end\n\n",
        "L-cross-div-body-start\n\n",
        "* [[div]]\nalpha702\nbeta702\n+ [[/div]]\n\n",
        "L-cross-div-body-end",
    );
    let full_expected = concat!(
        "<p>L-div-list-start</p>",
        "<ul>\n<li>xdivlist</li>\n</ul>",
        "<p>L-div-list-end</p>",
        "<p>L-div-heading-start</p>",
        "<h1 id=\"toc0\"><span>[[div]]</span></h1>",
        "<h1 id=\"toc1\"><span>xdivheading</span></h1>",
        "<h1 id=\"toc2\"><span>[[/div]]</span></h1>",
        "<p>L-div-heading-end</p>",
        "<p>L-div-center-start</p>",
        "<p style=\"text-align: center;\"></p>",
        "<div><p style=\"text-align: center;\">xdivcenter</p><p style=\"text-align: center;\"></p></div>",
        "<p>L-div-center-end</p>",
        "<p>L-div-bq-start</p>",
        "<blockquote><div><p>xdivbq</p></div></blockquote>",
        "<p>L-div-bq-end</p>",
        "<p>L-cross-list-heading-start</p>",
        "<h1 id=\"toc3\"></h1>",
        "<p>L-cross-list-heading-end</p>",
        "<p>L-cross-list-center-start</p>",
        "<p style=\"text-align: center;\"></p>",
        "<p>L-cross-list-center-end</p>",
        "<p>L-cross-div-body-start</p>",
        "<p>alpha702<br />\nbeta702</p>",
        "<h1 id=\"toc4\"></h1>",
        "<p>L-cross-div-body-end</p>",
    );
    assert_eq!(render_wikidot(full_probe_divcross), full_expected);
}
