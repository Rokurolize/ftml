use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{Element, FileSource, ImageSize, ImageSource};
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

fn render_image(
    source: &str,
    layout: Layout,
) -> (String, Vec<ftml::parsing::ParseError>) {
    render_image_with_page(source, layout, dummy_page_info())
}

fn render_image_with_page(
    source: &str,
    layout: Layout,
    page_info: PageInfo,
) -> (String, Vec<ftml::parsing::ParseError>) {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    (html, errors)
}

fn render_wikidot_preview(source: &str) -> (String, Vec<ftml::parsing::ParseError>) {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("scp-wiki");
    page_info.page = Cow::Borrowed("");
    page_info.category = None;
    render_image_with_page(source, Layout::Wikidot, page_info)
}

fn escape_html_attribute(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\'' => escaped.push_str("&#39;"),
            '"' => escaped.push_str("&quot;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn escape_html_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn wrap_v7_image(name: &str, image: String) -> String {
    let class = match name {
        "image" => return image,
        "=image" => "image-container aligncenter",
        "<image" => "image-container alignleft",
        ">image" => "image-container alignright",
        "f<image" => "image-container floatleft",
        "f>image" => "image-container floatright",
        _ => panic!("unexpected image spelling {name:?}"),
    };
    format!(r#"<div class="{class}">{image}</div>"#)
}

fn expected_v7_attachment(name: &str, file: &str, alt: &str, class: &str) -> String {
    let file = escape_html_attribute(file);
    let alt = escape_html_attribute(alt);
    let image = if class == "image" {
        format!(
            r#"<img src="/local--resized-images//{file}/medium.jpg" alt="{alt}" class="{class}">"#,
            file = file,
            class = class,
            alt = alt,
        )
    } else {
        format!(
            r#"<img src="/local--resized-images//{file}/medium.jpg" class="{class}" alt="{alt}">"#,
            file = file,
            class = class,
            alt = alt,
        )
    };
    wrap_v7_image(
        name,
        format!(
            r#"<a href="/local--files//{file}">{image}</a>"#,
            file = file,
            image = image,
        ),
    )
}

#[test]
fn wikidot_v7_image_family_matches_all_84_evidence_rows() {
    let families = [
        ("image", "IMAGE"),
        ("=image", "=IMAGE"),
        ("<image", "<IMAGE"),
        (">image", ">IMAGE"),
        ("f<image", "F<IMAGE"),
        ("f>image", "F>IMAGE"),
    ];
    let mut row_count = 0;

    for (name, uppercase_name) in families {
        let literal_cases = [
            (format!("[[{name}]]"), format!("[[{name}]]")),
            (format!("[[{name}"), format!("[[{name}")),
            (
                format!("[[{uppercase_name}]]"),
                format!("[[{uppercase_name}]]"),
            ),
        ];
        for (source, literal) in literal_cases {
            row_count += 1;
            let (html, _) = render_wikidot_preview(&source);
            assert_eq!(
                html,
                format!("<p>{}</p>", escape_html_text(&literal)),
                "{source:?}",
            );
        }

        let literal = format!("[[{name}]]");
        let boundary = format!("start-{literal}-middle\n\n{literal}");
        row_count += 1;
        let (html, _) = render_wikidot_preview(&boundary);
        let literal = escape_html_text(&literal);
        assert_eq!(
            html,
            format!("<p>start-{literal}-middle</p><p>{literal}</p>"),
            "{boundary:?}",
        );

        let attachment_cases = [
            (
                "v7ws=\"alpha\tbeta\u{a0}gamma\"",
                "v7ws=\"alpha",
                "v7ws=\"alpha",
                "image",
            ),
            (
                "v7ser=\"serialized body\"",
                "v7ser=\"serialized",
                "v7ser=\"serialized",
                "image",
            ),
            (
                "v7text=\"visible text\"",
                "v7text=\"visible",
                "v7text=\"visible",
                "image",
            ),
            (
                "class=\"one\" class=\"two\"",
                "class=\"one\"",
                "class=\"one\"",
                "two",
            ),
            ("class=\"\"", "class=\"\"", "class=\"\"", "image"),
            (
                "v7UnknownArgument=\"x\"",
                "v7UnknownArgument=\"x\"",
                "v7UnknownArgument=\"x\"",
                "image",
            ),
            (
                "class='single quoted' data-v7=unquoted",
                "class='single",
                "class='single",
                "image",
            ),
            (
                "srcset=\"javascript:alert(1) 1x\"",
                "srcset=\"javascript:alert(1)",
                "srcset=\"javascript:alert(1)",
                "image",
            ),
            (
                r#"srcset="https:\\example.test\path""#,
                r#"srcset="https://example.test/path""#,
                r#"srcset="https:\\example.test\path""#,
                "image",
            ),
        ];
        for (tail, file, alt, class) in attachment_cases {
            row_count += 1;
            let source = format!("[[{name} {tail}]]");
            let (html, errors) = render_wikidot_preview(&source);
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert_eq!(
                html,
                expected_v7_attachment(name, file, alt, class),
                "{source:?}",
            );
            assert!(!html.contains(r#"href="javascript:"#), "{source:?}: {html}");
            assert!(!html.contains(r#"src="javascript:"#), "{source:?}: {html}");
        }

        let percent_encoded = format!(
            r#"[[{name} srcset="https://example.test/%6a%61vascript%3aalert(1)"]]"#
        );
        row_count += 1;
        let (html, errors) = render_wikidot_preview(&percent_encoded);
        assert!(errors.is_empty(), "{percent_encoded:?}: {errors:#?}");
        let img = concat!(
            r#"<img src="srcset=&quot;https://example.test/%6a%61vascript%3aalert(1)&quot;" "#,
            r#"alt="%6a%61vascript%3aalert(1)&quot;" class="image">"#,
        )
        .to_owned();
        let expected = if name == "image" {
            img
        } else {
            wrap_v7_image(name, img)
        };
        assert_eq!(html, expected, "{percent_encoded:?}");
        assert!(!html.contains("<a "), "{percent_encoded:?}: {html}");
        assert!(!html.contains("javascript:"), "{percent_encoded:?}: {html}");
    }
    assert_eq!(row_count, 84);
}

#[test]
fn wikidot_double_quoted_image_links_preserve_legacy_internal_targets() {
    for (target, expected_href) in [
        ("SCP-002", "/SCP-002"),
        ("scp-002", "/scp-002"),
        ("ScP-002", "/ScP-002"),
        ("Component:Image-Block", "/Component:Image-Block"),
        ("component:image-block", "/component:image-block"),
        ("Foo Bar", "/Foo%20Bar"),
        ("foo_bar", "/foo_bar"),
        ("日本語", "/%E6%97%A5%E6%9C%AC%E8%AA%9E"),
        ("SCP-002/noredirect/true", "/SCP-002/noredirect/true"),
        ("/SCP-002", "/SCP-002"),
        ("#Section", "#Section"),
        (".", "/."),
        ("..", "/.."),
        ("//Example.COM/Path", "/Example.COM/Path"),
        ("mailto:User@Example.COM", "/mailto:User@Example.COM"),
        ("", "/"),
    ] {
        let source = format!(r#"[[image https://example.com/x.png link="{target}"]]"#,);
        let (html, errors) = render_image(&source, Layout::Wikidot);

        assert!(errors.is_empty(), "{target:?}: {errors:#?}");
        assert_eq!(
            html,
            format!(
                r#"<a href="{expected_href}"><img src="https://example.com/x.png" alt="x.png" class="image"></a>"#,
            ),
            "{target:?}",
        );
    }
}

#[test]
fn wikidot_qualified_https_image_link_accepts_uppercase_host_labels() {
    let source = concat!(
        "BEGIN|[[image https://example.com/x.png ",
        r#"link="https://Example.COM/Path?Q=X#Frag"]]|END"#,
    );
    let (html, errors) = render_image(source, Layout::Wikidot);

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        html.contains(
            r#"<a href="https://Example.COM/Path?Q=X#Frag"><img src="https://example.com/x.png""#,
        ),
        "{html}",
    );
}

#[test]
fn wikidot_qualified_https_image_links_accept_host_case_variants() {
    for target in [
        "http://example.com/Path?Q=X#Frag",
        "https://example.com/Path?Q=X#Frag",
        "https://Example.com/path",
        "http://example.COM/path",
        "https://example.COM/path",
        "https://EXAMPLE.COM/path",
    ] {
        let source = format!(r#"[[image https://example.com/x.png link="{target}"]]"#);
        let (html, errors) = render_image(&source, Layout::Wikidot);

        assert!(errors.is_empty(), "{target}: {errors:#?}");
        assert!(
            html.contains(&format!(r#"<a href="{target}"><img "#)),
            "{target}: {html}",
        );
        assert!(!html.contains("[[image "), "{target}: {html}");
    }
}

#[test]
fn wikidot_image_link_with_leading_whitespace_stays_literal() {
    for target in [" https://example.com/", "* https://example.com/"] {
        let (html, _) =
            render_wikidot_preview(&format!("[[image foo.gif link=\"{target}\"]]"));
        assert!(html.contains("[[image foo.gif"), "{html}");
        assert!(!html.contains("<img"), "{html}");
    }
    let (html, _) =
        render_wikidot_preview("[[image foo.gif link=\"*https://example.com/\"]]");
    assert!(html.contains("target=\"_blank\""), "{html}");
}

#[test]
fn wikidot_single_quoted_and_bare_image_links_remain_inert() {
    for target in [
        "SCP-002",
        "scp-002",
        "ScP-002",
        "Component:Image-Block",
        "component:image-block",
        "Foo Bar",
        "foo_bar",
        "日本語",
        "/SCP-002",
        "SCP-002/noredirect/true",
        "#Section",
        ".",
        "..",
        "https://Example.COM/Path?Q=X#Frag",
        "//Example.COM/Path",
        "mailto:User@Example.COM",
        "",
    ] {
        for argument in [format!("link='{target}'"), format!("link={target}")] {
            let source = format!("[[image https://example.com/x.png {argument}]]");
            let (html, errors) = render_image(&source, Layout::Wikidot);

            assert!(errors.is_empty(), "{argument}: {errors:#?}");
            assert_eq!(
                html,
                r#"<img src="https://example.com/x.png" alt="x.png" class="image">"#,
                "{argument}",
            );
        }
    }
}

#[test]
fn malformed_qualified_image_link_target_stays_literal_and_inert() {
    let source = concat!(
        "[[image https://example.com/x.png ",
        r#"link="https://"]]tail"#,
    );
    let (html, errors) = render_image(source, Layout::Wikidot);

    assert!(!errors.is_empty());
    assert!(!html.contains("<img"), "{html}");
    assert!(!html.contains("<a href=\"https://\"><img"));
    assert!(html.contains("[[image "), "{html}");
    assert!(html.contains("]]tail"), "{html}");
}

#[test]
fn repeated_malformed_qualified_image_links_stay_bounded_and_inert() {
    const CANDIDATE_COUNT: usize = 128;
    let candidate = concat!(
        "[[image https://example.com/x.png ",
        r#"link="https://"]]"#,
        "\n",
    );
    let source = candidate.repeat(CANDIDATE_COUNT);
    ftml::reset_work();
    let (html, errors) = render_image(&source, Layout::Wikidot);

    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    assert!(!errors.is_empty());
    assert_eq!(html.matches("[[image ").count(), CANDIDATE_COUNT);
    assert_eq!(html.matches("<img").count(), 0);
}

#[test]
fn wikijump_image_link_behavior_is_unchanged() {
    let source = concat!(
        "[[image https://example.com/x.png ",
        r#"link="https://Example.COM/Path?Q=X#Frag"]]"#,
    );
    let (html, errors) = render_image(source, Layout::Wikijump);

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains(r#"href="https://Example.COM/Path?Q=X#Frag""#));
    assert!(html.contains("<img"));
}

#[test]
fn wikijump_relative_image_behavior_is_unchanged() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = ftml::tokenize("[[=image photo.png]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    let [Element::Image(image)] = tree.elements.as_slice() else {
        panic!("expected direct image element, got {:?}", tree.elements);
    };
    assert_eq!(
        image.source,
        ImageSource::Direct(FileSource::File1 {
            file: Cow::Borrowed("photo.png"),
        }),
    );

    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;
    assert_eq!(
        html,
        concat!(
            r#"<div class="wj-image-container wj-align-center">"#,
            r#"<img class="wj-image" src="https://sandbox.wjfiles.com/local--files/some-page/photo.png">"#,
            "</div>",
        ),
    );
    assert!(!html.contains("local--resized-images"));
    assert!(!html.contains("<a "));
}

#[test]
fn wikidot_image_accepts_multi_segment_local_source() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[image a/b/c/d.png]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let [Element::Image(image)] = tree.elements.as_slice() else {
        panic!("expected direct image element, got {:?}", tree.elements);
    };
    assert_eq!(
        image.source,
        ImageSource::Direct(FileSource::File2 {
            page: Cow::Borrowed("a/b/c"),
            file: Cow::Borrowed("d.png"),
        }),
    );
}

#[test]
fn wikidot_root_file_source_has_one_path_separator() {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("sandbox");
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[image /my-picture.png]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<img src=\"/local--files/my-picture.png\" alt=\"my-picture.png\" class=\"image\">",
    );
}

#[test]
fn wikidot_unsaved_preview_links_relative_images_to_medium_resizes() {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("sandbox-for-codex");
    page_info.page = Cow::Borrowed("");
    page_info.category = None;
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[image fog-green.svg]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<a href=\"/local--files//fog-green.svg\">",
            "<img src=\"/local--resized-images//fog-green.svg/medium.jpg\" alt=\"fog-green.svg\" class=\"image\">",
            "</a>",
        ),
    );
}

#[test]
fn wikidot_local_image_size_variants_match_live_resize_boundary() {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("sandbox-for-codex");
    page_info.page = Cow::Borrowed("");
    page_info.category = None;
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for (size, suffix) in [
        ("square", "square.jpg"),
        ("thumbnail", "thumbnail.jpg"),
        ("small", "small.jpg"),
        ("medium", "medium.jpg"),
    ] {
        for name in ["f=image", "=image"] {
            let source = format!(r#"[[{name} photo.png size="{size}"]]"#);
            let tokenization = ftml::tokenize(&source);
            let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
            let html = ftml::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;

            assert!(errors.is_empty(), "{source}: {errors:#?}");
            assert!(
                html.contains(&format!("/local--resized-images//photo.png/{suffix}")),
                "{source}: {html}",
            );
            assert!(
                html.contains("href=\"/local--files//photo.png\""),
                "{source}: {html}",
            );
        }
    }
}

#[test]
fn wikidot_invalid_empty_and_unquoted_local_image_size_stay_unresized() {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("sandbox-for-codex");
    page_info.page = Cow::Borrowed("");
    page_info.category = None;
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for size_argument in [r#"size="bogus""#, r#"size="""#, "size=small"] {
        for name in ["f=image", "=image"] {
            let source = format!("[[{name} photo.png {size_argument}]]");
            let tokenization = ftml::tokenize(&source);
            let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
            let html = ftml::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body;

            assert!(errors.is_empty(), "{source}: {errors:#?}");
            assert!(!html.contains("local--resized-images"), "{source}: {html}");
            assert!(!html.contains("<a "), "{source}: {html}");
            assert!(
                html.contains("src=\"/local--files//photo.png\""),
                "{source}: {html}",
            );
        }
    }
}

#[test]
fn wikidot_size_lookalikes_outside_bare_pairs_keep_file_type_default() {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("sandbox-for-codex");
    page_info.page = Cow::Borrowed("");
    page_info.category = None;
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for source in [
        r#"[[f=image photo.png alt="a size=b"]]"#,
        "[[f=image photo.png [!-- size=small --]]]",
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{source}: {errors:#?}");
        assert!(!html.contains("local--resized-images"), "{source}: {html}");
        assert!(
            html.contains("src=\"/local--files//photo.png\""),
            "{source}: {html}",
        );
    }
}

#[test]
fn wikidot_20260913_image_argument_boundaries_match_live() {
    for (source, expected_fragment, forbidden_fragment, expect_errors) in [
        (
            r#"[[f=image https://example.com/a.png width="200px"]]"#,
            r#"width="200px""#,
            "__never__",
            false,
        ),
        (
            r#"[[f=image https://example.com/a.png width="200"]]"#,
            r#"width="200""#,
            "__never__",
            false,
        ),
        (
            r#"[[f=image https://example.com/a.png width="50%"]]"#,
            r#"width="50%""#,
            "__never__",
            false,
        ),
        (
            r#"[[f=image https://example.com/a.png width=""]]"#,
            "<img",
            "width=\"200",
            false,
        ),
        (
            "[[f=image https://example.com/a.png width=200px]]",
            "<img",
            " width=",
            false,
        ),
        (
            "[[f=image https://example.com/a.png width=200]]",
            "<img",
            " width=",
            false,
        ),
        (
            "[[f<image https://example.com/a.png]]",
            "image-container floatleft",
            "__never__",
            false,
        ),
        (
            "[[f>image https://example.com/a.png]]",
            "image-container floatright",
            "__never__",
            false,
        ),
        (
            "[[ff<image https://example.com/a.png]]",
            "[[ff&lt;image ",
            "<img",
            true,
        ),
        (
            "[[f >image https://example.com/a.png]]",
            "[[f &gt;image ",
            "<img",
            true,
        ),
        (
            "[[= image https://example.com/a.png]]",
            "[[= image ",
            "<img",
            true,
        ),
        (
            "[[== image https://example.com/a.png]]",
            "[[== image ",
            "<img",
            true,
        ),
    ] {
        let (html, errors) = render_image(source, Layout::Wikidot);
        assert_eq!(!errors.is_empty(), expect_errors, "{source}: {errors:#?}");
        assert!(html.contains(expected_fragment), "{source}: {html}");
        assert!(!html.contains(forbidden_fragment), "{source}: {html}");
    }
}

#[test]
fn wikidot_implicit_attachment_preserves_typed_current_page_provenance() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[=image fog-green.svg class=\"hero\"]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    let [Element::Image(image)] = tree.elements.as_slice() else {
        panic!("expected direct image element, got {:?}", tree.elements);
    };
    assert_eq!(
        image.source,
        ImageSource::ImplicitAttachment {
            file: Cow::Borrowed("fog-green.svg"),
            page: None,
            alt: Cow::Borrowed("fog-green.svg"),
            size: ImageSize::Medium,
        },
    );

    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;
    assert_eq!(
        html,
        concat!(
            "<div class=\"image-container aligncenter\">",
            "<a href=\"/local--files/some-page/fog-green.svg\">",
            "<img src=\"/local--resized-images/some-page/fog-green.svg/medium.jpg\" class=\"hero\" alt=\"fog-green.svg\">",
            "</a></div>",
        ),
    );
}

#[test]
fn wikidot_page_qualified_attachment_uses_owning_page_for_resize() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[image other-page/photo.jpeg]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    let [Element::Image(image)] = tree.elements.as_slice() else {
        panic!("expected direct image element, got {:?}", tree.elements);
    };
    assert_eq!(
        image.source,
        ImageSource::ImplicitAttachment {
            file: Cow::Borrowed("photo.jpeg"),
            page: Some(Cow::Borrowed("other-page")),
            alt: Cow::Borrowed("photo.jpeg"),
            size: ImageSize::Medium,
        },
    );

    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;
    assert_eq!(
        html,
        concat!(
            "<a href=\"/local--files/other-page/photo.jpeg\">",
            "<img src=\"/local--resized-images/other-page/photo.jpeg/medium.jpg\" alt=\"photo.jpeg\" class=\"image\">",
            "</a>",
        ),
    );

    let (html, errors) = render_image("[[image other-page/photo.png]]", Layout::Wikidot);
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        r#"<img src="/local--files/other-page/photo.png" alt="photo.png" class="image">"#,
    );
}

#[test]
fn wikidot_non_current_page_image_sources_remain_static_controls() {
    for (source, expected) in [
        (
            "[[image other-page/photo.png]]",
            r#"<img src="/local--files/other-page/photo.png" alt="photo.png" class="image">"#,
        ),
        (
            "[[image /photo.png]]",
            r#"<img src="/local--files/photo.png" alt="photo.png" class="image">"#,
        ),
        (
            "[[image /local--files/source-page/photo.png]]",
            r#"<img src="/local--files/local--files/source-page/photo.png" alt="photo.png" class="image">"#,
        ),
        (
            "[[image https://example.com/photo.png]]",
            r#"<img src="https://example.com/photo.png" alt="photo.png" class="image">"#,
        ),
    ] {
        let (html, errors) = render_image(source, Layout::Wikidot);
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert_eq!(html, expected, "{source:?}");
        assert!(
            !html.contains("local--resized-images"),
            "{source:?}: {html}"
        );
        assert!(!html.contains("<a "), "{source:?}: {html}");
    }
}

#[test]
fn wikidot_explicit_image_link_overrides_implicit_attachment_link() {
    let (html, errors) = render_image(
        r#"[[image photo.jpeg link="Target Page"]]"#,
        Layout::Wikidot,
    );

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            r#"<a href="/Target%20Page">"#,
            r#"<img src="/local--resized-images/some-page/photo.jpeg/medium.jpg" alt="photo.jpeg" class="image">"#,
            "</a>",
        ),
    );
    assert_eq!(html.matches("<a ").count(), 1);
    assert!(!html.contains("local--files/some-page/photo.jpeg"));

    let (html, errors) =
        render_image(r#"[[image photo.png link="Target Page"]]"#, Layout::Wikidot);

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            r#"<a href="/Target%20Page">"#,
            r#"<img src="/local--files/some-page/photo.png" alt="photo.png" class="image">"#,
            "</a>",
        ),
    );
}

#[test]
fn wikidot_implicit_attachment_obeys_disabled_local_path_boundary() {
    let page_info = dummy_page_info();
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    settings.allow_local_paths = false;
    let tokenization = ftml::tokenize("[[image private.png]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        r#"<div class="wj-error-block">No images in this context</div>"#,
    );
    assert!(!html.contains("private.png"));
}

#[test]
fn malformed_implicit_attachment_candidates_stay_literal_and_inert() {
    for source in ["[[image]]", "[[=image]]"] {
        let (html, errors) = render_image(source, Layout::Wikidot);
        assert!(!errors.is_empty(), "{source:?}");
        assert!(!html.contains("<img"), "{source:?}: {html}");
        assert!(!html.contains("<a "), "{source:?}: {html}");
        assert!(html.contains("[["), "{source:?}: {html}");
    }

    let source = r#"[[f>image "../private/image.png"]]"#;
    let (html, errors) = render_image(source, Layout::Wikidot);
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("local--resized-images"), "{html}");
    assert!(html.contains("&quot;../private/image.png&quot;"), "{html}");
}

#[test]
fn repeated_implicit_attachment_candidates_stay_bounded_and_inert() {
    const CANDIDATE_COUNT: usize = 512;
    let source = "[[=image srcset=\"javascript:alert(1) 1x\"]]\n".repeat(CANDIDATE_COUNT);
    ftml::reset_work();
    let (html, errors) = render_wikidot_preview(&source);

    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html.matches("local--resized-images").count(),
        CANDIDATE_COUNT
    );
    assert_eq!(html.matches("local--files").count(), CANDIDATE_COUNT);
    assert_eq!(html.matches("<img").count(), CANDIDATE_COUNT);
    assert!(!html.contains(r#"href="javascript:"#));
    assert!(!html.contains(r#"src="javascript:"#));
    assert!(!html.contains(" onerror="));
}

#[test]
fn wikidot_quoted_absolute_image_sources_keep_their_quotes() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (source, expected) in [
        (
            r#"[[image "https://example.com/a.png"]]"#,
            r#"<img src="&quot;https://example.com/a.png&quot;" alt="a.png&quot;" class="image">"#,
        ),
        (
            "[[image 'https://example.com/a.png']]",
            r#"<img src="&#39;https://example.com/a.png&#39;" alt="a.png&#39;" class="image">"#,
        ),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{source}: {errors:#?}");
        assert_eq!(html, expected, "{source}");
    }
}

#[test]
fn wikidot_structural_quoted_local_paths_remain_typed_attachment_data() {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("sandbox-for-codex");
    page_info.page = Cow::Borrowed("");
    page_info.category = None;
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = r#"[[image "/local--files/source-page/image.png"]]"#;
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        matches!(tree.elements.as_slice(), [Element::Image(_)]),
        "{tree:#?}"
    );
    assert!(html.contains("local--resized-images"), "{html}");
    assert!(
        html.contains("&quot;/local--files/source-page/image.png&quot;"),
        "{html}",
    );
}

#[test]
fn image_block_resolves_canonical_wikidot_local_files_path_as_page_file() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization =
        ftml::tokenize("[[image /local--files/source-page/assets/charts/image.png]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let [Element::Image(image)] = tree.elements.as_slice() else {
        panic!("expected direct image element, got {:?}", tree.elements);
    };

    assert_eq!(
        image.source,
        ImageSource::Direct(FileSource::File2 {
            page: Cow::Borrowed("local--files/source-page/assets/charts"),
            file: Cow::Borrowed("image.png"),
        }),
    );
}

#[test]
fn unaligned_image_suppresses_the_contiguous_paragraph_wrapper() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization =
        ftml::tokenize("BASIC [[image /local--files/source-page/filename.png]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "\n\nBASIC <img src=\"/local--files/local--files/source-page/filename.png\" alt=\"filename.png\" class=\"image\">",
    );
}

#[test]
fn blank_line_after_unaligned_image_drops_wikidot_separator() {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("sandbox");
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("BASIC [[image filename.png]]\n\nLEFT");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "\n\nBASIC <img src=\"/local--files/some-page/filename.png\" alt=\"filename.png\" class=\"image\">",
            "<p>LEFT</p>",
        ),
    );
}

#[test]
fn image_breaks_a_contiguous_div_paragraph_like_wikidot() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        "[[div class=\"name\"]]\n",
        "NFSI\n",
        "[[image /local--files/scp-9506/NFSI.png]]\n",
        "[[span style=\"font-size:2rem\"]]National Fog Safety Initiative[[/span]]\n",
        "[[/div]]\n",
    );
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        html.contains("<div class=\"name\">\n\nNFSI<br />"),
        "{html}"
    );
    assert!(
        html.contains("NFSI.png\" alt=\"NFSI.png\" class=\"image\"><br />\n<span"),
        "{html}",
    );
    assert!(!html.contains("<div class=\"name\"><p>"), "{html}");
}

#[test]
fn blank_line_keeps_text_paragraph_separate_from_naked_image() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        "[[div class=\"picture\"]]\n",
        "[[span class=\"heading2\"]]BREAKING[[/span]]\n",
        "\n",
        "[[image /local--files/scp-9506/fog.jpg]]\n",
        "[[/div]]\n",
    );
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<div class=\"picture\"><p><span class=\"heading2\">BREAKING</span></p><img src=\"/local--files/local--files/scp-9506/fog.jpg\" alt=\"fog.jpg\" class=\"image\"></div>",
    );
}

#[test]
fn wikidot_float_center_image_uses_plain_image_container() {
    let mut page_info = dummy_page_info();
    page_info.site = Cow::Borrowed("sandbox-for-codex");
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("FLOAT CENTER [[f=image landscape.jpg]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<p>FLOAT CENTER</p>",
            "<div class=\"image-container\">",
            "<img src=\"/local--files/some-page/landscape.jpg\" alt=\"landscape.jpg\" class=\"image\">",
            "</div>",
        ),
    );
}

#[test]
fn wikidot_flickr_and_first_special_source_edges() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let tokenization = ftml::tokenize(input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{input}: {errors:#?}");
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    assert_eq!(
        render("[[image flickr:51150934201_abc123 size=\"medium\"]]"),
        "<span class=\"error-inline\">Cannot fetch Flickr photo (id: 51150934201). The photo either does not exist, or is private</span>",
    );
    assert_eq!(
        render("[[=image flickr:51150934201]]"),
        "<span class=\"error-inline\">Cannot fetch Flickr photo (id: 51150934201). The photo either does not exist, or is private</span>",
    );
    assert_eq!(
        render("[[image foo/flickr:123]]"),
        "<span class=\"error-inline\">Cannot fetch Flickr photo (id: ). The photo either does not exist, or is private</span>",
    );
    assert_eq!(
        render("[[image flickr:abc]]"),
        "<span class=\"error-inline\">Cannot fetch Flickr photo (id: ). The photo either does not exist, or is private</span>",
    );
    assert!(render("[[image FLICKR:123]]").contains("/local--resized-images/"));

    assert_eq!(render("[[=image :first]]"), "");
    assert_eq!(render("[[image :first-extra]]"), "");
    assert!(render("[[image :FIRST]]").contains("/local--resized-images/"));
    assert_eq!(render("before [[image :first]] after"), "before after");
    assert_eq!(
        render("[[div class=\"case-r2-22\"]]\nbefore [[image :first]] after\n[[/div]]"),
        "<div class=\"case-r2-22\">before after</div>",
    );
    assert_eq!(render("[[image :first]] after"), "after");
    assert_eq!(
        render(concat!(
            "[[image *https://example.com/a.png link=\"#sec\"]]\n",
            "[[image https://example.com/b.png link=\"#\"]]\n",
            "[[image https://example.com/c.png link=\"*https://example.com/go\"]]",
        ))
        .trim_start_matches('\n'),
        concat!(
            "<a href=\"#sec\" target=\"_blank\"><img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\"></a><br />\n",
            "<a href=\"javascript:;\"><img src=\"https://example.com/b.png\" alt=\"b.png\" class=\"image\"></a><br />\n",
            "<a href=\"https://example.com/go\" target=\"_blank\"><img src=\"https://example.com/c.png\" alt=\"c.png\" class=\"image\"></a>",
        ),
    );
}

#[test]
fn wikidot_image_crossline_raw_stays_literal() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let tokenization = ftml::tokenize(input);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    assert_eq!(
        render("[[image http://e/\n@@\n@@]]"),
        "<p>[[image <a href=\"http://e/\">http://e/</a><br />\n]]</p>",
    );
    assert_eq!(
        render("[[image http://e/\n@@\n@@ width=\"100\"]]"),
        "<p>[[image <a href=\"http://e/\">http://e/</a><br />\nwidth=&quot;100&quot;]]</p>",
    );
    assert_eq!(
        render("[[f<image http://e/\n@@\n@@]]"),
        "<p>[[f&lt;image <a href=\"http://e/\">http://e/</a><br />\n]]</p>",
    );
    assert_eq!(
        render("[[image http://e/@@\n@@]]"),
        "<p>[[image <a href=\"http://e/\">http://e/</a> ]]</p>",
    );
    assert_eq!(
        render("[[image http://e/a@@\n@@b]]"),
        "<p>[[image <a href=\"http://e/a\">http://e/a</a> b]]</p>",
    );
    assert_eq!(
        render("[[image http://e/\n@@\n@@@]]"),
        "<p>[[image <a href=\"http://e/\">http://e/</a><br />\n@]]</p>",
    );
    assert_eq!(
        render("[[image http://e/\n@@@\n@@]]"),
        "<p>[[image <a href=\"http://e/\">http://e/</a><br />\n<span style=\"white-space: pre-wrap;\">@</span> ]]</p>",
    );
    assert_eq!(
        render("[[image http://e/\n@@\n@@\n@@\n@@]]"),
        "<p>[[image <a href=\"http://e/\">http://e/</a><br />\n<br />\n]]</p>",
    );
    assert_eq!(
        render("[[image http://e/a.png\n@@\n@@]]"),
        "<p>[[image <a href=\"http://e/a.png\">http://e/a.png</a><br />\n]]</p>",
    );
    assert_eq!(
        render("[[image http://e/a.png alt=\"x@@\n@@y\"]]"),
        "<p>[[image <a href=\"http://e/a.png\">http://e/a.png</a> alt=&quot;x y&quot;]]</p>",
    );
    assert_eq!(
        render("[[image http://e/a.png title=\"x@@\n@@y\"]]"),
        "<p>[[image <a href=\"http://e/a.png\">http://e/a.png</a> title=&quot;x y&quot;]]</p>",
    );
    assert_eq!(
        render("[[image http://e/a.png link=\"http://e/x@@\n@@y\"]]"),
        "<p>[[image <a href=\"http://e/a.png\">http://e/a.png</a> link=&quot;<a href=\"http://e/x\">http://e/x</a> y&quot;]]</p>",
    );
    assert_eq!(
        render("[[image http://e/\n@@x\n@@]]"),
        "<p>[[image <a href=\"http://e/\">http://e/</a><br />\n<span style=\"white-space: pre-wrap;\">x</span> ]]</p>",
    );
    assert_eq!(
        render("[[image http://e/ @@\n@@]]"),
        "<p>[[image <a href=\"http://e/\">http://e/</a> ]]</p>",
    );
}

/// Live-pinned in N10 (`n10_06_unclosed_img_user`, `n10_07_unclosed_img_newline`):
/// `https://sandbox-for-codex.wikidot.com/n10-en-triage-20261208-120156-5cf1a104`,
/// rev 0 (`revision_id=1548880178`).
#[test]
fn wikidot_spare_bracket_stays_before_an_avatar_user_block() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[[*user Example]] text");
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;
    assert!(
        html.starts_with("<p>[<span class=\"printuser avatarhover\""),
        "{html}"
    );
    assert!(html.ends_with("</span> text</p>"), "{html}");
}

#[test]
fn wikidot_unclosed_image_does_not_swallow_following_user_block() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for source in [
        "> **Source:** [[image https://example.com/a\n> **Author:** [[*user DrDapper]]",
        "> **Source:** [[image https://example.com/a\n> **Author:** [[user DrDapper]]",
        "> **Source:** [[image https://example.com/a width=\"100px\"\n> **Author:** [[*user DrDapper]]",
        "[[image https://example.com/a [[*user DrDapper]]",
        "[[image https://example.com/a [[*user DrDapper]] ]]",
        "[[image https://example.com/a alt=\"[[*user DrDapper]]\"]]",
        "[[image https://example.com/a[[*user DrDapper]]",
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert!(html.contains("[[image "), "{source:?} => {html}");
        assert!(html.contains("class=\"printuser"), "{source:?} => {html}");
        assert!(!html.contains("class=\"image\""), "{source:?} => {html}");
    }

    let tokenization = ftml::tokenize("[[image https://example.com/a\n]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        html.contains("<img src=\"https://example.com/a\""),
        "{html}",
    );
}

#[test]
fn wikidot_image_rejects_earlier_rule_constructs_in_head() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    assert_eq!(
        render(r#"[[image a.jpg alt="[[date 1234567890]]"]]"#),
        r#"<p>[[image a.jpg alt=&quot;<span class="odate time_1234567890">13 Feb 2009 23:31</span>&quot;]]</p>"#,
    );
    assert_eq!(
        render(r#"[[image a.jpg title="[[date 1234567890]]"]]"#),
        r#"<p>[[image a.jpg title=&quot;<span class="odate time_1234567890">13 Feb 2009 23:31</span>&quot;]]</p>"#,
    );
    assert_eq!(
        render(r#"[[image a.jpg alt="[[date 1234567890]]" title="ok"]]"#),
        r#"<p>[[image a.jpg alt=&quot;<span class="odate time_1234567890">13 Feb 2009 23:31</span>&quot; title=&quot;ok&quot;]]</p>"#,
    );
    assert_eq!(
        render(r#"[[image a.jpg alt="[[iframe https://example.com]]"]]"#),
        r#"<p>[[image a.jpg alt=&quot;<iframe src="https://example.com" align="" frameborder="" height="" scrolling="" width="" class="" style=""></iframe>&quot;]]</p>"#,
    );
    assert_eq!(
        render(r#"[[image a.jpg alt="[[span]]hi[[/span]]"]]"#),
        r#"<p>[[image a.jpg alt=&quot;<span>hi</span>&quot;]]</p>"#,
    );
    assert_eq!(
        render(r#"[[image a.jpg alt="[[size 120%]]hi[[/size]]"]]"#),
        r#"<p>[[image a.jpg alt=&quot;<span style="font-size:120%;">hi</span>&quot;]]</p>"#,
    );
    assert_eq!(
        render(r#"[[image a.jpg alt="[[[some-page]]]"]]"#),
        r#"<p>[[image a.jpg alt=&quot;<a href="/some-page">some-page</a>&quot;]]</p>"#,
    );
    assert_eq!(
        render(r#"[[image a.jpg alt="[[button edit]]"]]"#),
        r#"<p>[[image a.jpg alt=&quot;<a class="wiki-standalone-button" href="javascript:;" onclick="WIKIDOT.page.listeners.editClick(event)">edit</a>&quot;]]</p>"#,
    );
    assert_eq!(
        render("[[image [[date 1234567890]] ]]"),
        r#"<p>[[image <span class="odate time_1234567890">13 Feb 2009 23:31</span> ]]</p>"#,
    );

    for source in [
        r#"[[image a.jpg alt="[[file a.txt]]"]]"#,
        r#"[[image a.jpg alt="[[date abc]]"]]"#,
        r#"[[image a.jpg alt="[[iframe not-a-url]]"]]"#,
    ] {
        let html = render(source);
        assert!(html.contains("<img src="), "{source:?} => {html}");
        assert!(html.ends_with("&quot;]]"), "{source:?} => {html}");
    }
}

#[test]
fn wikidot_image_with_extra_closers_after_earlier_brackets_parses() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    assert_eq!(
        render("[[[page|[[image https://a.com/img.png]]]]]"),
        "\n\n[[[page|<img src=\"https://a.com/img.png\" alt=\"img.png\" class=\"image\">]]]",
    );
    assert_eq!(
        render("[[span]]x[[/span]] [[image https://a.com/img.png]]]"),
        "\n\n<span>x</span> <img src=\"https://a.com/img.png\" alt=\"img.png\" class=\"image\">]",
    );
    assert_eq!(
        render("[[[page|[[f<image https://a.com/img.png]]]]]"),
        "<p>[[[page|</p><div class=\"image-container floatleft\"><img src=\"https://a.com/img.png\" alt=\"img.png\" class=\"image\"></div><p>]]]</p>",
    );
    assert_eq!(
        render("[[[page|[[=image https://a.com/img.png]]]]]"),
        "<p>[[[page|</p><div class=\"image-container aligncenter\"><img src=\"https://a.com/img.png\" alt=\"img.png\" class=\"image\"></div><p>]]]</p>",
    );
}

#[test]
fn wikidot_image_live_parity_for_srcset_backslash_unicode_ws_quoted_and_multiline() {
    let (html, errors) =
        render_wikidot_preview(r#"[[image srcset="https://example.test/a.png"]]"#);
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        r#"<img src="srcset=&quot;https://example.test/a.png&quot;" alt="a.png&quot;" class="image">"#,
    );

    let (html, errors) =
        render_wikidot_preview(r#"[[image https://example.com/a\b.png]]"#);
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        r#"<img src="https://example.com/a/b.png" alt="a\b.png" class="image">"#,
    );

    for (ws, encoded, alt_expected) in [
        ('\u{0085}', "%C2%85", "alt\u{0085}x"),
        ('\u{00a0}', "%C2%A0", "alt\u{00a0}x"),
        ('\u{3000}', "%E3%80%80", "alt\u{3000}x"),
    ] {
        let input = format!("[[image https://example.com/a{ws}b.png alt=\"alt{ws}x\"]]");
        let (html, errors) = render_wikidot_preview(&input);
        assert!(errors.is_empty(), "{input:?}: {errors:#?}");
        assert_eq!(
            html,
            format!(
                r#"<img src="https://example.com/a{encoded}b.png" alt="{alt_expected}" class="image">"#
            ),
            "{input:?}",
        );
    }

    let (html, errors) =
        render_wikidot_preview(r#"[[image "https://example.com/a b.png"]]"#);
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        r#"<img src="&quot;https://example.com/a" alt="a" class="image">"#,
    );

    let (html, errors) = render_wikidot_preview(
        "[[image https://example.com/a.png\nwidth=\"100px\"\nalt=\"multi\"]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        r#"<img src="https://example.com/a.pngwidth=&quot;100px&quot;alt=&quot;multi&quot;" alt="a.png width=&quot;100px&quot; alt=&quot;multi&quot;" class="image">"#,
    );
}

#[test]
fn wikidot_image_link_collapses_horizontal_whitespace() {
    for (source, expected) in [
        (
            r#"[[image https://example.com/a.png link="  foo"]]"#,
            r#"<a href="/%20foo"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
        ),
        (
            r#"[[image https://example.com/a.png link="foo  bar"]]"#,
            r#"<a href="/foo%20bar"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
        ),
        (
            r#"[[image https://example.com/a.png link="https://example.com/a  b"]]"#,
            r#"<a href="https://example.com/a%20b"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
        ),
        (
            r##"[[image https://example.com/a.png link="#a  b"]]"##,
            r##"<a href="#a%20b"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"##,
        ),
        (
            "[[image https://example.com/a.png link=\"foo\tbar\"]]",
            r#"<a href="/foo%20bar"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
        ),
        (
            r#"[[image https://example.com/a.png link="foo bar"]]"#,
            r#"<a href="/foo%20bar"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
        ),
        (
            "[[image https://example.com/a.png link=\"foo\nbar\"]]",
            r#"<a href="/foobar"><img src="https://example.com/a.png" alt="a.png" class="image"></a>"#,
        ),
    ] {
        let (html, errors) = render_wikidot_preview(source);
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert_eq!(html, expected, "{source:?}");
    }
}

#[test]
fn wikidot_image_link_rejects_leading_newline_vt_and_ff() {
    let render = |input: &str| {
        let page_info = dummy_page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    assert_eq!(
        render("[[image a.jpg link=\"\rx\"]]"),
        "<p>[[image a.jpg link=&quot;<br />\nx&quot;]]</p>",
    );
    assert_eq!(
        render("[[image a.jpg link=\"\nx\"]]"),
        "<p>[[image a.jpg link=&quot;<br />\nx&quot;]]</p>",
    );
    assert_eq!(
        render("[[image a.jpg link=\"\u{000b}x\"]]"),
        "<a href=\"/x\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></a>",
    );
    assert_eq!(
        render("[[image a.jpg link=\"\u{000c}x\"]]"),
        "<a href=\"/x\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></a>",
    );
    assert_eq!(
        render("[[image p.png link=\"\u{000c}/dest\"]]"),
        "<a href=\"//dest\"><img src=\"/local--files/some-page/p.png\" alt=\"p.png\" class=\"image\"></a>",
    );
    assert_eq!(
        render("[[image p.png link=\"\u{000b}/dest\"]]"),
        "<a href=\"//dest\"><img src=\"/local--files/some-page/p.png\" alt=\"p.png\" class=\"image\"></a>",
    );
    assert_eq!(
        render("[[image p.png link=\"\u{000b}\u{000c}/dest\"]]"),
        "<a href=\"//dest\"><img src=\"/local--files/some-page/p.png\" alt=\"p.png\" class=\"image\"></a>",
    );
    assert_eq!(
        render("[[image p.png link=\"a\u{000c}b\"]]"),
        "<a href=\"/ab\"><img src=\"/local--files/some-page/p.png\" alt=\"p.png\" class=\"image\"></a>",
    );
    assert_eq!(
        render("[[image a.jpg link=\" x\"]]"),
        "<a href=\"/%20x\"><img src=\"/local--files/some-page/a.jpg\" alt=\"a.jpg\" class=\"image\"></a>",
    );
}

#[test]
fn wikidot_image_head_with_complete_raw_stays_literal() {
    for (source, expected) in [
        (
            "[[image http://e/\n@@\n@@]]",
            "<p>[[image <a href=\"http://e/\">http://e/</a><br />\n]]</p>",
        ),
        (
            "[[image https://example.org/a.png\n@@\n@@]]",
            "<p>[[image <a href=\"https://example.org/a.png\">https://example.org/a.png</a><br />\n]]</p>",
        ),
        (
            "[[image https://example.org/a.png\n@@@@]]",
            "<p>[[image <a href=\"https://example.org/a.png\">https://example.org/a.png</a><br />\n]]</p>",
        ),
        (
            "[[image https://example.org/photo.png @@\n@@]]",
            "<p>[[image <a href=\"https://example.org/photo.png\">https://example.org/photo.png</a> ]]</p>",
        ),
    ] {
        let (html, _) = render_image(source, Layout::Wikidot);
        assert_eq!(html, expected, "{source}");
    }
}

#[test]
fn wikidot_image_head_trailing_break_run_alt_keeps_one_space() {
    let (html, _) = render_image(
        "[[image https://example.org/photo.png\n \n ]]",
        Layout::Wikidot,
    );
    assert_eq!(
        html,
        "<img src=\"https://example.org/photo.png\" alt=\"photo.png \" class=\"image\">",
    );
}

#[test]
fn wikidot_image_unpaired_cross_line_raw_markers_in_alt_still_render() {
    let (html, _) = render_image("[[image photo.png alt=\"@@x\ny@@\"]]", Layout::Wikidot);
    assert_eq!(
        html,
        "<img src=\"/local--files/some-page/photo.png\" alt=\"@@x y@@\" class=\"image\">",
    );
}

#[test]
fn wikidot_image_break_before_closer_keeps_original_attachment() {
    let (html, _) = render_image("[[image photo.png\n ]]", Layout::Wikidot);
    assert_eq!(
        html,
        "<img src=\"/local--files/some-page/photo.png\" alt=\"photo.png \" class=\"image\">",
    );
}
