use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

const C3_LIVE_PIN: &str = "LIVE_PIN:wikidot-php-reference:conformance/refcorr87/captures.json:2190-image-link-leading-space";
const C3_SOURCE: &str = "[[image a.jpg link=\" x\"]]";

fn render(source: &str, layout: Layout, site: &str, page: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed(page),
        category: None,
        site: Cow::Borrowed(site),
        title: Cow::Borrowed("probe"),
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
    assert!(errors.is_empty(), "{errors:#?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn c3_live_pin_names_the_exact_saved_capture() {
    assert!(C3_LIVE_PIN.ends_with(":2190-image-link-leading-space"));
    assert_eq!(C3_SOURCE, "[[image a.jpg link=\" x\"]]");
}

#[test]
fn wikidot_bare_image_src_is_relative_with_empty_page_context() {
    let html = render(C3_SOURCE, Layout::Wikidot, "sandbox-for-codex", "");
    assert_eq!(
        html,
        r#"<a href="/%20x"><img src="/local--files//a.jpg" alt="a.jpg" class="image"></a>"#,
        "{html}",
    );
}

#[test]
fn wikidot_bare_image_src_is_relative_with_saved_page_context() {
    let html = render(
        "[[image a.png link=\"x\"]]",
        Layout::Wikidot,
        "sandbox-for-codex",
        "ak-wave-master-clean-20261209-031720-3f42f440",
    );
    assert_eq!(
        html,
        r#"<a href="/x"><img src="/local--files/ak-wave-master-clean-20261209-031720-3f42f440/a.png" alt="a.png" class="image"></a>"#,
        "{html}",
    );
}

#[test]
fn wikidot_page_qualified_and_resized_image_srcs_are_relative() {
    let html = render(
        "[[image other-page/a.png]]",
        Layout::Wikidot,
        "sandbox",
        "some-page",
    );
    assert_eq!(
        html, r#"<img src="/local--files/other-page/a.png" alt="a.png" class="image">"#,
        "{html}",
    );

    let html = render(
        "[[image other-page/a.jpeg]]",
        Layout::Wikidot,
        "sandbox",
        "some-page",
    );
    assert_eq!(
        html,
        r#"<a href="/local--files/other-page/a.jpeg"><img src="/local--resized-images/other-page/a.jpeg/medium.jpg" alt="a.jpeg" class="image"></a>"#,
        "{html}",
    );

    let html = render(
        "[[image /my-picture.png]]",
        Layout::Wikidot,
        "sandbox",
        "some-page",
    );
    assert_eq!(
        html,
        r#"<img src="/local--files/my-picture.png" alt="my-picture.png" class="image">"#,
        "{html}",
    );
}

#[test]
fn wikijump_image_srcs_keep_absolute_wjfiles_urls() {
    let html = render(C3_SOURCE, Layout::Wikijump, "sandbox", "some-page");
    assert!(
        html.contains(
            r#"src="https://sandbox.wjfiles.com/local--files/some-page/a.jpg""#
        ),
        "{html}",
    );
    assert!(!html.contains(r#"src="/local--files/"#), "{html}");

    let html = render(
        "[[image other-page/a.png]]",
        Layout::Wikijump,
        "sandbox",
        "some-page",
    );
    assert!(
        html.contains(
            r#"src="https://sandbox.wjfiles.com/local--files/other-page/a.png""#
        ),
        "{html}",
    );
}

#[test]
fn wikidot_image_crossline_empty_raw_matches_refcorr121() {
    assert_eq!(
        render(
            "[[image http://e/\n@@\n@@]]",
            Layout::Wikidot,
            "sandbox",
            ""
        ),
        r#"<img src="http://e/" alt=" " class="image">"#,
    );
    assert_eq!(
        render(
            "[[image http://e/\n@@\n@@ width=\"100\"]]",
            Layout::Wikidot,
            "sandbox",
            "",
        ),
        r#"<img src="http://e/" width="100" alt=" " class="image">"#,
    );
    assert_eq!(
        render(
            "[[f<image http://e/\n@@\n@@]]",
            Layout::Wikidot,
            "sandbox",
            "",
        ),
        r#"<div class="image-container floatleft"><img src="http://e/" alt=" " class="image"></div>"#,
    );
    assert_eq!(
        render(
            "[[image http://e/a@@\n@@b]]",
            Layout::Wikidot,
            "sandbox",
            "",
        ),
        r#"<img src="http://e/a%20b" alt="a b" class="image">"#,
    );
    assert_eq!(
        render("[[image foo.png\n@@\n@@]]", Layout::Wikidot, "sandbox", "",),
        r#"<a href="/local--files//foo.png%20"><img src="/local--resized-images//foo.png%20/medium.jpg" alt="foo.png " class="image"></a>"#,
    );
    assert_eq!(
        render(
            "[[image http://e/a.png alt=\"x@@\n@@y\" link=\"http://e/x@@\n@@y\"]]",
            Layout::Wikidot,
            "sandbox",
            "",
        ),
        r#"<a href="http://e/x%20y"><img src="http://e/a.png" alt="x y" class="image"></a>"#,
    );
}
