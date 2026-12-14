use ftml::data::PageInfo;
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::Element;

#[test]
fn html_block_tracks_body_and_element_contents_in_wikijump() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = ftml::tokenize("[[html]]\n<strong>raw</strong>\n[[/html]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    let [
        Element::Html {
            contents,
            attributes,
        },
    ] = tree.elements.as_slice()
    else {
        panic!("expected one HTML block element, got {:?}", tree.elements);
    };
    let [tracked_html] = tree.html_blocks.as_slice() else {
        panic!(
            "expected one tracked HTML block, got {:?}",
            tree.html_blocks
        );
    };

    assert_eq!(contents, "<strong>raw</strong>");
    assert!(attributes.get().is_empty());
    assert_eq!(tracked_html, "<strong>raw</strong>");
}

#[test]
fn wikidot_html_block_tracks_body_for_hosted_iframe() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[html]]\n<strong>isolated</strong>\n[[/html]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(tree.html_blocks, ["\n<strong>isolated</strong>\n"]);

    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;
    assert_eq!(
        html,
        r#"<p><iframe src="/some-page/html/192f738832220fb9e781e19eaf16cab317921431-192722171301703714" allowtransparency="true" frameborder="0" class="html-block-iframe"></iframe></p>"#,
    );
}

#[test]
fn wikidot_inline_html_block_does_not_gain_boundary_newlines() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[html]]<strong>inline</strong>[[/html]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(tree.html_blocks, ["<strong>inline</strong>"]);
}

#[test]
fn wikidot_html_block_captures_raw_body_boundaries() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for (source, expected_blocks) in [
        (r#"[[html]]   [[/html]]"#, vec!["   "]),
        (r#"[[html]] y [[/html]]"#, vec![" y "]),
        (r#"[[html]]y [[/html]]"#, vec!["y "]),
        ("[[html]] \n [[/html]]", vec![" \n "]),
        ("[[html]]\n\n[[/html]]", vec!["\n\n"]),
        (r#"[[html]]a [[/html]] b[[/html]]"#, vec!["a "]),
        (r#"[[html]]x[[/html]][[/html]]"#, vec!["x[[/html]]"]),
        (r#"[[html]]x[[/html]]y[[/html]]"#, vec!["x[[/html]]y"]),
        (r#"[[html]]x[[/html]] y[[/html]]"#, vec!["x"]),
        ("[[html]]x[[/html]]\n[[/html]]", vec!["x"]),
        (r#"[[html]]a[[html]]b[[/html]]"#, vec!["a[[html]]b"]),
        (
            r#"[[html]]x[[/html]][[/html]][[/html]]"#,
            vec!["x[[/html]][[/html]]"],
        ),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(tree.html_blocks, expected_blocks, "{source:?}: {errors:?}");
    }

    for (source, expected_html) in [
        (r#"[[html]]x[[/html]]y"#, "<p>[[html]]x[[/html]]y</p>"),
        (
            r#"[[html]]x[[/html]][[/html]]y"#,
            "<p>[[html]]x[[/html]][[/html]]y</p>",
        ),
        (r#"[[html]]x[[/html]]]"#, "<p>[[html]]x[[/html]]]</p>"),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(tree.html_blocks.is_empty(), "{source:?}: {tree:#?}");
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert_eq!(html, expected_html, "{source:?}");
    }
}

#[test]
fn wikidot_html_block_with_head_arguments_renders_styled_iframe() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for (source, body, expected_attributes) in [
        (r#"[[html]]y[[/html]]"#, "y", r#"class="html-block-iframe""#),
        (
            r#"[[html class="c"]]y[[/html]]"#,
            "y",
            r#"class="c html-block-iframe""#,
        ),
        (
            r#"[[html class="a b"]]y[[/html]]"#,
            "y",
            r#"class="a b html-block-iframe""#,
        ),
        (
            r#"[[html style="color:red"]]y[[/html]]"#,
            "y",
            r#"style="color:red" class="html-block-iframe""#,
        ),
        (
            r#"[[html class="c" style="color:red"]]y[[/html]]"#,
            "y",
            r#"class="c html-block-iframe" style="color:red""#,
        ),
        (
            r#"[[html style="color:red" class="c"]]y[[/html]]"#,
            "y",
            r#"class="c html-block-iframe" style="color:red""#,
        ),
        (
            r#"[[html class="" style="color:red"]]y[[/html]]"#,
            "y",
            r#"style="color:red" class="html-block-iframe""#,
        ),
        (
            r#"[[html class="c" style=""]]y[[/html]]"#,
            "y",
            r#"class="c html-block-iframe""#,
        ),
        (
            r#"[[html id="i"]]y[[/html]]"#,
            "y",
            r#"class="html-block-iframe""#,
        ),
        (
            r#"[[html width="100" height="50"]]y[[/html]]"#,
            "y",
            r#"class="html-block-iframe""#,
        ),
        (
            r#"[[html align="left" scrolling="no" frameborder="1"]]y[[/html]]"#,
            "y",
            r#"class="html-block-iframe""#,
        ),
        (
            r#"[[html ]]x[[/html]]"#,
            "x",
            r#"class="html-block-iframe""#,
        ),
        ("[[html\n]]x[[/html]]", "x", r#"class="html-block-iframe""#),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(errors.is_empty(), "{source:?}: {errors:?}");
        assert_eq!(tree.html_blocks, [body], "{source:?}: {tree:#?}");
        let src = match body {
            "y" => {
                "/some-page/html/95cb0bfd2977c761298d9624e4b4d4c72a39974a-729528453485121528"
            }
            "x" => {
                "/some-page/html/11f6ad8ec52a2984abaafd7c3b516503785c2072-204651429991967492"
            }
            _ => unreachable!("fixture bodies are y or x"),
        };
        assert_eq!(
            html,
            format!(
                r#"<p><iframe src="{src}" allowtransparency="true" frameborder="0" {expected_attributes}></iframe></p>"#,
            ),
            "{source:?}",
        );
    }
}

#[test]
fn wikidot_html_blocks_can_be_kept_literal_by_the_caller() {
    let page_info = PageInfo::dummy();
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    settings.enable_html_blocks = false;
    let tokenization = ftml::tokenize("[[html]]\n<strong>isolated</strong>\n[[/html]]");
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(tree.html_blocks.is_empty(), "{tree:#?}");
    assert_eq!(
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body,
        "<p>[[html]]<br />\n&lt;strong&gt;isolated&lt;/strong&gt;<br />\n[[/html]]</p>",
    );
}

#[test]
fn disabled_wikidot_html_blocks_keep_preview_shapes_literal() {
    let page_info = PageInfo::dummy();
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    settings.enable_html_blocks = false;

    for (source, expected) in [
        (
            "[[html]]<b>X</b>[[/html]]",
            "<p>[[html]]&lt;b&gt;X&lt;/b&gt;[[/html]]</p>",
        ),
        (
            "BEFORE|[[html]]\n<b>X</b>\n[[/html]]|AFTER",
            "<p>BEFORE|[[html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]|AFTER</p>",
        ),
        (
            " [[html]]\n<b>X</b>\n[[/html]]",
            "<p>[[html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]</p>",
        ),
        (
            "> [[html]]\n> <b>X</b>\n> [[/html]]",
            "<blockquote><p>[[html]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]</p></blockquote>",
        ),
        (
            "[[html class=\"probe\"]]\n<b>X</b>\n[[/html]]",
            "<p>[[html class=&quot;probe&quot;]]<br />\n&lt;b&gt;X&lt;/b&gt;<br />\n[[/html]]</p>",
        ),
        (
            "[[html]]\n<b>unclosed</b>",
            "<p>[[html]]<br />\n&lt;b&gt;unclosed&lt;/b&gt;</p>",
        ),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(tree.html_blocks.is_empty(), "{source:?}: {tree:#?}");
        assert_eq!(html, expected, "{source:?}");
    }
}

#[test]
fn disabled_wikidot_html_blocks_keep_nested_modules_literal() {
    let page_info = PageInfo::dummy();
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    settings.enable_html_blocks = false;
    let source = concat!(
        "[[html]]\n",
        "[[module ListPages]]\n",
        "%%title%%\n",
        "[[/module]]\n",
        "[[/html]]",
    );
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = ftml::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;

    assert!(tree.html_blocks.is_empty(), "{tree:#?}");
    assert_eq!(
        html,
        "<p>[[html]]<br />\n[[module ListPages]]<br />\n%%title%%<br />\n[[/module]]<br />\n[[/html]]</p>",
    );
}

#[test]
fn wikidot_midline_html_markers_stay_literal_inside_span() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("prefix [[span]] [[html]] [[/span]] [[/html]]");
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(tree.html_blocks.is_empty(), "{tree:#?}");
    assert_eq!(
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body,
        "<p>prefix <span>[[html]]</span> [[/html]]</p>",
    );
}

#[test]
fn wikidot_midline_html_markers_stay_literal() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for (source, expected) in [
        (
            "prefix [[html]] [[/html]]",
            "<p>prefix [[html]] [[/html]]</p>",
        ),
        (
            "prefix [[html]]x[[/html]] tail",
            "<p>prefix [[html]]x[[/html]] tail</p>",
        ),
    ] {
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;

        assert!(tree.html_blocks.is_empty(), "{source:?}: {tree:#?}");
        assert_eq!(html, expected, "{source:?}");
    }
}

#[test]
fn wikidot_saved_page_html_tails() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let iframe = |url: &str| {
        format!(
            r#"<iframe src="{url}" allowtransparency="true" frameborder="0" class="html-block-iframe">"#
        )
    };
    let iframe_a = iframe(
        "/some-page/html/4e2bb450073e5cddf13bcad8adb4f14eb0f3eefd-786350679917290310",
    );
    let iframe_b = iframe(
        "/some-page/html/dfbf60ae0d2ecd5d1e852640888486cffc573c04-799851863001845757",
    );
    let iframe_c = iframe(
        "/some-page/html/395df8f7c51f007019cb30201c49e884b46b92fa-402198165203817234",
    );

    let cases = [
        (
            "[[html]]\n[[bibliography]]\n: a : A\n[[/bibliography]]\n[[/html]]\nafter",
            vec!["\n[[bibliography]]\n: a : A\n[[/bibliography]]\n"],
            format!("<p>{iframe_a}</iframe><br />\nafter</p>"),
        ),
        (
            "[[html]]\n[[bibliography]]\nu0\n[[/html]]\nafter",
            vec!["\n[[bibliography]]\nu0\n"],
            format!("<p>{iframe_b}</iframe><br />\nafter</p>"),
        ),
        (
            "[[html]]\n[[bibliography]]\nu0\n[[/html]]\n: a : A\n[[/bibliography]]\nafter",
            vec!["\n[[bibliography]]\nu0\n"],
            format!(
                "{iframe_b}</iframe><br />\n<dl>\n<dt>a</dt>\n<dd>A</dd>\n</dl>\n<p>[[/bibliography]]<br />\nafter</p>"
            ),
        ),
        (
            "[[size 120%]]\n[[html]]z[[/html]]\n[[/size]]",
            vec!["z"],
            format!(
                "<p><span style=\"font-size:120%;\">{iframe_c}<br /></iframe></span></p>"
            ),
        ),
        (
            "[[size 120%]]\n[[html]]z[[/html]]\nafter\n[[/size]]",
            vec!["z"],
            format!(
                "<p><span style=\"font-size:120%;\">{iframe_c}<br />\nafter<br /></iframe></span></p>"
            ),
        ),
        (
            "[[span]]\n[[html]]z[[/html]]\n[[/span]]",
            vec!["z"],
            format!("<p><span>{iframe_c}<br /></iframe></span></p>"),
        ),
        (
            "[[size 120%]]\nbefore\n[[html]]z[[/html]]\nafter\n[[/size]]",
            vec!["z"],
            format!(
                "<p><span style=\"font-size:120%;\"><br />\nbefore</span></p><p><span style=\"font-size:120%;\">{iframe_c}<br />\nafter<br /></iframe></span></p>"
            ),
        ),
    ];

    for (source, expected_blocks, expected_html) in cases {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert_eq!(tree.html_blocks, expected_blocks, "{source:?}\n{html}");
        assert_eq!(html, expected_html, "{source:?}: {errors:?}");
    }

    for (source, expected_body) in [
        ("[[html]]\ty\t[[/html]]", "    y    "),
        ("[[html]]\t[[/html]]", "    "),
        ("[[html]] \t [[/html]]", "      "),
    ] {
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = ftml::tokenize(&text);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(
            tree.html_blocks,
            [expected_body],
            "{source:?} preprocessed {text:?}: {errors:?}"
        );
    }
}

#[test]
fn wikidot_html_block_at_line_start_after_text_still_parses() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("prefix\n[[html]]\nx\n[[/html]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(tree.html_blocks.len(), 1, "{tree:#?}");
    assert!(
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
            .contains("html-block-iframe"),
    );
}

#[test]
fn wikidot_html_crossing_earlier_code_and_form_blocks() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        (
            tree.html_blocks.len(),
            ftml::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body,
        )
    };

    let (blocks, html) = render("[[html]]\n[[code]]\n[[/html]]\n**bold**\n[[/code]]");
    assert_eq!(blocks, 0, "{html}");
    assert_eq!(
        html,
        "<p>[[html]]</p><div class=\"code\">\n<pre><code>[[/html]]\n**bold**</code></pre></div>",
    );

    let (blocks, html) = render("[[html]]\n[[form]]\n[[/html]]\n**bold**\n[[/form]]");
    assert_eq!(blocks, 0, "{html}");
    assert_eq!(
        html,
        "<p>[[html]]<br />\n<span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/html]]</span><br />\n<span style=\"white-space: pre-wrap;\">**bold**</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
    );

    let (blocks, html) = render("[[html]]\n[[FORM]]\n[[/html]]\n**bold**\n[[/FORM]]");
    assert_eq!(blocks, 0, "{html}");
    assert_eq!(
        html,
        "<p>[[html]]<br />\n<span style=\"white-space: pre-wrap;\">[[FORM]]</span><br />\n<span style=\"white-space: pre-wrap;\">[[/html]]</span><br />\n<span style=\"white-space: pre-wrap;\">**bold**</span><br />\n<span style=\"white-space: pre-wrap;\">[[/FORM]]</span></p>",
    );

    let (blocks, html) =
        render("[[html]]\n[[form]]\n[[code]]\n[[/form]]\n[[/html]]\n[[/code]]");
    assert_eq!(blocks, 0, "{html}");
    assert_eq!(
        html,
        "<p>[[html]]<br />\n[[form]]</p><div class=\"code\">\n<pre><code>[[/form]]\n[[/html]]</code></pre></div>",
    );

    let (blocks, html) =
        render("[[html]]\n[[code]]\n[[/html]]\n**bold**\n[[/code]]\n[[/html]]");
    assert_eq!(blocks, 1, "{html}");
    assert!(!html.contains("<strong>"), "{html}");
    assert!(!html.contains("[[/code]]"), "{html}");

    let (blocks, html) = render("[[html]]\n[[code]]\n[[/html]]\n**bold**");
    assert_eq!(blocks, 1, "{html}");
    assert!(html.contains("<strong>bold</strong>"), "{html}");

    let (blocks, html) = render("[[html]]\n[[form]]\n[[/html]]\n**bold**");
    assert_eq!(blocks, 1, "{html}");
    assert!(html.contains("<strong>bold</strong>"), "{html}");
}

#[test]
fn wikidot_html_refcorr51_head_arg_rejection_and_controls() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    // REFCORR51: malformed leading token contaminates key, uppercase attribute names ignored.
    for source in [
        r#"[[html stray class="a"]]y[[/html]]"#,
        r#"[[html style=color:red class="a"]]y[[/html]]"#,
        r#"[[html CLASS="a"]]y[[/html]]"#,
        r#"[[html STYLE="color:red"]]y[[/html]]"#,
        r#"[[html style='color:red' class="a"]]y[[/html]]"#,
    ] {
        let html = render(source);
        assert!(
            html.contains(r#"class="html-block-iframe""#),
            "{source}: {html}"
        );
        assert!(
            !html.contains(r#"class="a html-block-iframe""#),
            "{source}: {html}"
        );
        assert!(!html.contains(r#"style="color:red""#), "{source}: {html}");
    }

    // Controls: valid leading class/style, trailing malformed tokens, last-wins duplicates,
    // and inline comments inside valid attribute values still work.
    for (source, expected_attr) in [
        (
            r#"[[html class="a"]]y[[/html]]"#,
            r#"class="a html-block-iframe""#,
        ),
        (
            r#"[[html class="a" stray]]y[[/html]]"#,
            r#"class="a html-block-iframe""#,
        ),
        (
            r#"[[html class="a" style=color:red]]y[[/html]]"#,
            r#"class="a html-block-iframe""#,
        ),
        (
            r#"[[html data-x="a" class="c"]]y[[/html]]"#,
            r#"class="c html-block-iframe""#,
        ),
        (
            r#"[[html class="a" class="b"]][[/html]]"#,
            r#"class="b html-block-iframe""#,
        ),
        (
            r#"[[html class="a[!--x--]b"]]y[[/html]]"#,
            r#"class="ab html-block-iframe""#,
        ),
    ] {
        let html = render(source);
        assert!(html.contains(expected_attr), "{source}: {html}");
    }
}

/// Refcorr113 (`an2_p2_html_block_cross_hide`): `[[/iftags]]` inside `[[html]]` does not trigger inline boundary.
#[test]
fn wikidot_refcorr113_html_block_cross_iftags_splits_paragraph() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess(&mut text);
        let tokens = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };
    let html = render("[[iftags +missing]]pre\n[[html]]\nin1[[/iftags]]in2\n[[/html]]");
    assert!(
        html.starts_with("<p>[[iftags +missing]]pre</p><p><iframe "),
        "{html}",
    );
    let ctrl = render("[[div]]\n[[html]][[/div]][[/html]]");
    assert!(ctrl.starts_with("<p>[[div]]<br />\n<iframe "), "{ctrl}");
}

#[test]
fn wikidot_html_block_after_line_continuation_and_underscore_break() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokens = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };
    let cont = render("foo \\\n[[html]]\n<b>h</b>\n[[/html]]");
    assert!(
        cont.starts_with("<p>foo<br />\n<iframe "),
        "line continuation before [[html]] keeps single <br /> in paragraph: {cont}"
    );
    let und = render("foo _\n[[html]]\n<b>h</b>\n[[/html]]");
    assert!(
        und.starts_with("<p>foo<br />\n<br />\n<iframe "),
        "underscore break before [[html]] emits double <br /> in paragraph: {und}"
    );
}
