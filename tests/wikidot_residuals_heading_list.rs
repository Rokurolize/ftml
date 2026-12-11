use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_with_layout(source: &str, layout: Layout) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("residuals-heading-list"),
        category: None,
        site: Cow::Borrowed("syntax-differential"),
        title: Cow::Borrowed("Residuals heading list"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{source:?}: {errors:#?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn render_wikidot(source: &str) -> String {
    render_with_layout(source, Layout::Wikidot)
}

#[test]
fn tier1_1900_empty_toc_headings_matches_live_capture() {
    // REFCORR128 (#207): numbered whitespace-only `+ ` allocates `toc0`
    // without emitting an `<h1>`, so the following four headings receive
    // `toc1..toc4`.
    assert_eq!(
        render_wikidot("+ \n+ ****\n+ ////\n+ {{}}\n+ [[span]][[/span]]\n"),
        "<h1 id=\"toc1\"></h1><h1 id=\"toc2\"></h1><h1 id=\"toc3\"></h1><h1 id=\"toc4\"></h1>",
    );

    let with_toc = render_wikidot(
        "[[toc]]\n+ \n+ ****\n+ ////\n+ {{}}\n+ [[span]][[/span]]\n+ real\n",
    );
    assert!(
        with_toc.contains(
            "<a href=\"#toc0\"></a></div>\
             <div style=\"margin-left: 1em;\"><a href=\"#toc1\"></a></div>\
             <div style=\"margin-left: 1em;\"><a href=\"#toc2\"></a></div>\
             <div style=\"margin-left: 1em;\"><a href=\"#toc3\"></a></div>\
             <div style=\"margin-left: 1em;\"><a href=\"#toc4\"></a></div>\
             <div style=\"margin-left: 1em;\"><a href=\"#toc5\">real</a></div>"
        ),
        "{with_toc}",
    );
    assert!(
        with_toc.ends_with(
            "<h1 id=\"toc1\"></h1><h1 id=\"toc2\"></h1><h1 id=\"toc3\"></h1>\
             <h1 id=\"toc4\"></h1><h1 id=\"toc5\"><span>real</span></h1>"
        ),
        "{with_toc}",
    );
}

#[test]
fn wikidot_empty_heading_boundaries_and_negative_controls() {
    for (case_id, source, expected) in [
        ("ws-only-h1", "+ ", ""),
        (
            "ws-only-h2",
            "++   \n+ a",
            "<h1 id=\"toc1\"><span>a</span></h1>",
        ),
        (
            "comment-only",
            "+ [!-- c --]\n+ a",
            "<h1 id=\"toc1\"><span>a</span></h1>",
        ),
        ("ws-only-before-p", "+ \nabc", "<p>abc</p>"),
        ("empty-underline", "+ ____\n", "<h1 id=\"toc0\"></h1>"),
        ("empty-sup", "+ ^^^^\n", "<h1 id=\"toc0\"></h1>"),
        ("empty-nested", "+ **//{{}}//**\n", "<h1 id=\"toc0\"></h1>"),
        ("notoc-bold", "+* ****\n", ""),
        ("notoc-span", "+* [[span]][[/span]]\n", ""),
        (
            "anchored-span-kept",
            "+ [[span id=\"a\"]][[/span]]\n",
            "<h1 id=\"toc0\"><span><span id=\"u-a\"></span></span></h1>",
        ),
        (
            "nbsp-kept",
            "+ \u{a0}\n",
            "<h1 id=\"toc0\"><span>&nbsp;</span></h1>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }

    let footnote_after_empty = render_wikidot("+ \n[[footnote]]N[[/footnote]]");
    assert!(
        footnote_after_empty.starts_with("<p>+<sup class=\"footnoteref\">"),
        "{footnote_after_empty}",
    );
}

#[test]
fn c05_list_scored_alias_residuals_ak015_and_ak036_match_live_captures() {
    for (case_id, source, expected) in [
        (
            "ak-015",
            "* y [[span_]]z[[/span]]",
            "<ul>\n<li>y <span>z</span></li>\n</ul>",
        ),
        (
            "ak-036",
            "> # [[span_]]x[[/span]]",
            "<blockquote><ol>\n<li><span>x</span></li>\n</ol></blockquote>",
        ),
        (
            "bullet-span-only",
            "* [[span_]]z[[/span]]",
            "<ul>\n<li><span>z</span></li>\n</ul>",
        ),
        (
            "bullet-two-items",
            "* a\n* y [[span_]]z[[/span]]",
            "<ul>\n<li>a</li>\n<li>y <span>z</span></li>\n</ul>",
        ),
        (
            "bullet-anchor",
            "* y [[a_]]z[[/a]]",
            "<ul>\n<li>y <a href=\"\">z</a></li>\n</ul>",
        ),
        (
            "bq-ol-anchor",
            "> # [[a_]]x[[/a]]",
            "<blockquote><ol>\n<li><a href=\"\">x</a></li>\n</ol></blockquote>",
        ),
        (
            "bq-ul-span",
            "> * [[span_]]x[[/span]]",
            "<blockquote><ul>\n<li><span>x</span></li>\n</ul></blockquote>",
        ),
        (
            "ak-016-join-next-item",
            "* [[span_]]x[[/span]]\n* m",
            "<ul>\n<li><span>x</span>* m</li>\n</ul>",
        ),
        (
            "trail-space-keeps-separate-items",
            "* [[span_]]x[[/span]] \n* m",
            "<ul>\n<li><span>x</span></li>\n<li>m</li>\n</ul>",
        ),
        (
            "join-next-text-line",
            "* [[span_]]x[[/span]]\nNext",
            "<ul>\n<li><span>x</span>Next</li>\n</ul>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{case_id}: {source:?}");
    }
}

#[test]
fn wikijump_layout_keeps_heading_and_list_semantics() {
    assert_eq!(
        render_with_layout("+ ", Layout::Wikijump),
        "<h1 id=\"toc0\"></h1>",
    );
    assert_eq!(
        render_with_layout("* y [[span_]]z[[/span]]", Layout::Wikijump),
        "<ul><li>y <span>z</span></li></ul>",
    );
}
