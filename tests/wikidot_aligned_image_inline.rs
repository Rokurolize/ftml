use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("aligned-image-inline"),
        category: Some(Cow::Borrowed("test")),
        site: Cow::Borrowed("coverage"),
        title: Cow::Borrowed("Aligned Image Inline"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokens, &page_info, &settings).into();
    assert!(errors.is_empty(), "{source:?}: {errors:#?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn aligned_image_inside_span_owns_outer_container_across_alignments() {
    let cases = [
        (
            "[[span style=\"color:red\"]][[=image a.jpg]][[/span]]",
            "aligncenter",
        ),
        (
            "[[span style=\"color:red\"]][[f<image a.jpg]][[/span]]",
            "floatleft",
        ),
        (
            "[[span style=\"color:red\"]][[f>image a.jpg]][[/span]]",
            "floatright",
        ),
        (
            "[[span style=\"color:red\"]][[<image a.jpg]][[/span]]",
            "alignleft",
        ),
        (
            "[[span style=\"color:red\"]][[>image a.jpg]][[/span]]",
            "alignright",
        ),
    ];
    for (source, align_class) in cases {
        let html = render_wikidot(source);
        assert_eq!(
            html,
            format!(
                "<div class=\"image-container {align_class}\"><span style=\"color:red\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></div>"
            ),
            "{source:?}",
        );
    }
}

#[test]
fn aligned_image_inside_span_variants_and_surrounding_text() {
    assert_eq!(
        render_wikidot("[[span class=\"foo\"]][[=image a.jpg]][[/span]]"),
        "<div class=\"image-container aligncenter\"><span class=\"foo\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></div>",
    );
    assert_eq!(
        render_wikidot("[[span id=\"x\"]][[=image a.jpg]][[/span]]"),
        "<div class=\"image-container aligncenter\"><span id=\"u-x\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></div><p><span id=\"u-x\"></span></p>",
    );
    assert_eq!(
        render_wikidot("[[size 120%]][[=image a.jpg]][[/size]]"),
        "<div class=\"image-container aligncenter\"><span style=\"font-size:120%;\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[span style=\"color:red\"]]hello [[=image a.jpg]] world[[/span]]"
        ),
        "<p><span style=\"color:red\">hello</span></p><div class=\"image-container aligncenter\"><span style=\"color:red\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></div><p><span style=\"color:red\">world</span></p>",
    );
    assert_eq!(
        render_wikidot(
            "[[span style=\"color:red\"]][[span class=\"inner\"]][[=image a.jpg]][[/span]][[/span]]"
        ),
        "<div class=\"image-container aligncenter\"><span style=\"color:red\"><span class=\"inner\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></span></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[span style=\"color:red\"]][[=image a.jpg link=\"https://example.com\"]][[/span]]"
        ),
        "<div class=\"image-container aligncenter\"><span style=\"color:red\"><a href=\"https://example.com\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></a></span></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[span style=\"color:red\"]]\nhello\n[[=image a.jpg]]\nworld\n[[/span]]"
        ),
        "<p><span style=\"color:red\"><br />\nhello</span></p><div class=\"image-container aligncenter\"><span style=\"color:red\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></div><p><span style=\"color:red\">world<br /></span></p>",
    );
    assert_eq!(
        render_wikidot("[[span style=\"color:red\"]][[image a.jpg]][[/span]]"),
        "\n\n<span style=\"color:red\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span>",
    );
}

#[test]
fn aligned_image_inside_center_line_splits_out_of_centered_paragraph() {
    assert_eq!(
        render_wikidot("= [[=image a.jpg]]"),
        "<p style=\"text-align: center;\"></p><div class=\"image-container aligncenter\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></div>",
    );
    assert_eq!(
        render_wikidot("= [[f<image a.jpg]]"),
        "<p style=\"text-align: center;\"></p><div class=\"image-container floatleft\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></div>",
    );
    assert_eq!(
        render_wikidot("= hello [[=image a.jpg]] world"),
        "<p style=\"text-align: center;\">hello</p><div class=\"image-container aligncenter\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></div><p>world</p>",
    );
    assert_eq!(
        render_wikidot("= [[=image a.jpg]] [[=image b.jpg]]"),
        "<p style=\"text-align: center;\"></p><div class=\"image-container aligncenter\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></div><div class=\"image-container aligncenter\"><img src=\"/local--files/test:aligned-image-inline/b.jpg\" alt=\"b.jpg\" class=\"image\"></div>",
    );
    assert_eq!(
        render_wikidot("= [[span style=\"color:red\"]][[=image a.jpg]][[/span]]"),
        "<p style=\"text-align: center;\"></p><div class=\"image-container aligncenter\"><span style=\"color:red\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></div>",
    );
    assert_eq!(
        render_wikidot("= [[image a.jpg]]"),
        "<p style=\"text-align: center;\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></p>",
    );
}

#[test]
fn aligned_image_inside_heading_splits_and_reopens_heading() {
    assert_eq!(
        render_wikidot("+ [[=image a.jpg]]"),
        "<h1 id=\"toc0\"></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1></div>",
    );
    assert_eq!(
        render_wikidot("++ [[=image a.jpg]]"),
        "<h2 id=\"toc0\"></h2><div class=\"image-container aligncenter\"><h2 id=\"toc0\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></h2></div>",
    );
    assert_eq!(
        render_wikidot("+++ [[f<image a.jpg]]"),
        "<h3 id=\"toc0\"></h3><div class=\"image-container floatleft\"><h3 id=\"toc0\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></h3></div>",
    );
    assert_eq!(
        render_wikidot("+* [[=image a.jpg]]"),
        "<div class=\"image-container aligncenter\"><h1><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1></div>",
    );
    assert_eq!(
        render_wikidot("+ hello [[=image a.jpg]] world"),
        "<h1 id=\"toc0\"><span>hello</span></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1></div><p><span>world</span></p>",
    );
    assert_eq!(
        render_wikidot("+ [[=image a.jpg]] [[=image b.jpg]]"),
        "<h1 id=\"toc0\"></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><img src=\"/local--files/test:aligned-image-inline/b.jpg\" alt=\"b.jpg\" class=\"image\"></h1></div></div>",
    );
    assert_eq!(
        render_wikidot("+ a [[=image a.jpg]] b [[=image b.jpg]] c"),
        "<h1 id=\"toc0\"><span>a</span></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1></div><p><span>b</span></p><div class=\"image-container aligncenter\"><span><img src=\"/local--files/test:aligned-image-inline/b.jpg\" alt=\"b.jpg\" class=\"image\"></span></div><p><span>c</span></p>",
    );
    assert_eq!(
        render_wikidot("+ [[span style=\"color:red\"]][[=image a.jpg]][[/span]]"),
        "<h1 id=\"toc0\"></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><span style=\"color:red\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></h1></div>",
    );
    assert_eq!(
        render_wikidot("+ [[=image a.jpg]]\n+ Next"),
        "<h1 id=\"toc0\"></h1><div class=\"image-container aligncenter\"><h1 id=\"toc0\"><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></h1></div><h1 id=\"toc1\"><span>Next</span></h1>",
    );
    assert_eq!(
        render_wikidot("+ [[image a.jpg]]"),
        "<h1 id=\"toc0\"><span><img src=\"/local--files/test:aligned-image-inline/a.jpg\" alt=\"a.jpg\" class=\"image\"></span></h1>",
    );
}
