use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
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

fn render_with_layout(source: &str, layout: Layout) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn render(source: &str) -> String {
    render_with_layout(source, Layout::Wikidot)
}

#[test]
fn wikidot_scored_anchor_counts_toward_nested_closer_budget() {
    assert_eq!(
        render(r#"[[a_ href="/1"]]a [[span]]x[[/span]] [[a href="/2"]]b[[/a]]"#),
        r#"<a href="/1">a <span>x</span> [[a href=&quot;/2&quot;]]b</a>"#,
    );
    assert_eq!(
        render(r#"[[a_ href="/1"]]a [[a href="/2"]]b[[/a]] c[[/a]]"#),
        r#"<p><a href="/1">a</a> <a href="/2">b</a> c</p>"#,
    );
}

#[test]
fn wikidot_plain_anchor_adopts_unclosed_nested_opener() {
    assert_eq!(
        render(r#"[[a href="/A"]]x[[a href="/B"]]y[[/a]]"#),
        r#"<p><a href="/A">x[[a href=&quot;/B&quot;]]y</a></p>"#,
    );
}

#[test]
fn wikidot_plain_anchor_adopts_only_first_nested_opener() {
    assert_eq!(
        render(
            r#"[[a href="/1"]]a [[a href="/2"]]b [[a href="/3"]]c[[/a]] d[[/a]] e[[/a]]"#
        ),
        r#"<p><a href="/1">a</a> <a href="/2">b</a> <a href="/3">c</a> d e</p>"#,
    );
    assert_eq!(
        render(r#"[[a href="/1"]]a [[a_ href="/2"]]b[[/a]] c[[/a]]"#),
        r#"<a href="/1">a</a> <a href="/2">b</a> c"#,
    );
}

#[test]
fn wikidot_anchor_preserves_relative_href() {
    assert_eq!(
        render(r#"[[a href="some-page"]]click[[/a]]"#),
        r#"<p><a href="some-page">click</a></p>"#,
    );
}

#[test]
fn wikidot_anchor_moves_authored_boundary_whitespace_outside() {
    let cases = [
        (
            "leading space inside second anchor",
            "[[a]]one[[/a]][[a]] two[[/a]]",
            "<p><a href=\"\">one</a> <a href=\"\">two</a></p>",
        ),
        (
            "leading space after text",
            "x[[a]] one[[/a]]y",
            "<p>x <a href=\"\">one</a>y</p>",
        ),
        (
            "leading space merges with authored space",
            "x [[a]]  two[[/a]]",
            "<p>x <a href=\"\">two</a></p>",
        ),
        (
            "leading space at line start is dropped",
            "[[a]] one [[/a]]",
            "<p><a href=\"\">one</a></p>",
        ),
        (
            "trailing space before text",
            "x [[a]]one [[/a]]y",
            "<p>x <a href=\"\">one</a> y</p>",
        ),
        (
            "repeated trailing whitespace collapses once",
            "x [[a]]one \t[[/a]]y",
            "<p>x <a href=\"\">one</a> y</p>",
        ),
        (
            "trailing space merges with authored space",
            "x [[a]]one [[/a]] y",
            "<p>x <a href=\"\">one</a> y</p>",
        ),
        (
            "trailing space at line end is dropped",
            "x [[a]]one [[/a]]\ny",
            "<p>x <a href=\"\">one</a><br />\ny</p>",
        ),
        (
            "adjacent anchors share one separator",
            "[[a]]x[[/a]][[a]] one [[/a]][[a]] two [[/a]]",
            "<p><a href=\"\">x</a> <a href=\"\">one</a> <a href=\"\">two</a></p>",
        ),
        (
            "space between anchors",
            "[[a]]one[[/a]] [[a]]two[[/a]]",
            "<p><a href=\"\">one</a> <a href=\"\">two</a></p>",
        ),
        (
            "truly adjacent anchors",
            "[[a]]one[[/a]][[a]]two[[/a]]",
            "<p><a href=\"\">one</a><a href=\"\">two</a></p>",
        ),
        (
            "formatting before trailing space",
            "x [[a]]**one** [[/a]]y",
            "<p>x <a href=\"\"><strong>one</strong></a> y</p>",
        ),
        (
            "nested formatting after leading space",
            "x[[a]] **two**[[/a]]",
            "<p>x <a href=\"\"><strong>two</strong></a></p>",
        ),
        (
            "CJK label after leading space",
            "x[[a]] 日本語[[/a]]",
            "<p>x <a href=\"\">日本語</a></p>",
        ),
        (
            "whitespace-only body",
            "x [[a]] [[/a]]y",
            "<p>x <a href=\"\"></a>y</p>",
        ),
        (
            "nonbreaking spaces stay inside",
            "x [[a]]\u{a0}two\u{a0}[[/a]]y",
            "<p>x <a href=\"\">&nbsp;two&nbsp;</a>y</p>",
        ),
        (
            "tab",
            "x[[a]]\ttwo\t[[/a]]y",
            "<p>x <a href=\"\">two</a> y</p>",
        ),
    ];

    for (case, source, expected) in cases {
        assert_eq!(render(source), expected, "{case}");
    }
}

#[test]
fn wikidot_anchor_discards_title_attribute() {
    let source = r#"[[a href="https://example.com/" title="Label"]]Label[[/a]]"#;
    assert_eq!(
        render(source),
        r#"<p><a href="https://example.com/">Label</a></p>"#,
    );
    assert_eq!(
        render_with_layout(source, Layout::Wikijump),
        r#"<p><a class="wj-anchor" href="https://example.com/" title="Label">Label</a></p>"#,
    );
}

#[test]
fn wikijump_anchor_alias_remains_active() {
    assert_eq!(
        render_with_layout(
            r#"[[anchor href="some-page"]]click[[/anchor]]"#,
            Layout::Wikijump,
        ),
        r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
    );
    assert_eq!(
        render_with_layout(
            r#"[[a href="some-page"]]click[[/anchor]]"#,
            Layout::Wikijump,
        ),
        r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
    );
    assert_eq!(
        render_with_layout(
            r#"[[anchor href="some-page"]]click[[/a]]"#,
            Layout::Wikijump,
        ),
        r#"<p><a class="wj-anchor" href="/some-page">click</a></p>"#,
    );
}

#[test]
fn wikidot_canonical_anchor_rejects_alias_closer() {
    assert_eq!(
        render(r#"[[a href="https://example.com"]]Canonical opener[[/anchor]]"#),
        concat!(
            r#"<p>[[a href=&quot;<a href="https://example.com">https://example.com</a>"#,
            r#"&quot;]]Canonical opener[[/anchor]]</p>"#,
        ),
    );
}

#[test]
fn wikidot_star_anchor_stays_literal() {
    let html = render(r#"[[*a href="some-page"]]click[[/a]]"#);
    assert!(
        html.contains("[[*a href=&quot;some-page&quot;]]click[[/a]]"),
        "{html}"
    );
}

#[test]
fn wikidot_anchor_preserves_live_dangerous_href_normalization() {
    for (href, expected) in [
        ("javascript:alert(1)", "javascript:alert-1"),
        ("javascript: alert(1)", "javascript:alert-1"),
        ("javascript : alert(1)", "javascript:alert-1"),
        ("java script:alert(1)", "java-script:alert-1"),
    ] {
        assert_eq!(
            render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
            format!(r#"<p><a href="{expected}">click</a></p>"#),
        );
    }
}

#[test]
fn wikidot_anchor_star_href_verbatim_opens_new_tab() {
    assert_eq!(
        render(
            r#"[[a href="*https://creativecommons.org/licenses/by-sa/3.0/deed.ja" class="cc cc-by-sa"]]@@@@[[/a]]"#,
        ),
        r#"<p><a class="cc cc-by-sa" href="https://creativecommons.org/licenses/by-sa/3.0/deed.ja" target="_blank"></a></p>"#,
    );
    for (href, expected_href) in [
        ("*#frag", "#frag"),
        ("*/some-path", "/some-path"),
        ("*mailto:someone@example.com", "mailto:someone@example.com"),
        ("*ftp://example.com/f", "ftp://example.com/f"),
    ] {
        assert_eq!(
            render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
            format!(r#"<p><a href="{expected_href}" target="_blank">click</a></p>"#),
            "{href}",
        );
    }
}

#[test]
fn wikidot_anchor_star_href_non_verbatim_gets_no_target() {
    for (href, expected_href) in [
        ("*some-page", "some-page"),
        ("*javascript:alert(1)", "javascript:alert-1"),
        ("*page name with spaces", "page-name-with-spaces"),
        ("**https://example.com/", "https:example-com"),
        ("*", ""),
    ] {
        assert_eq!(
            render(&format!(r#"[[a href="{href}"]]click[[/a]]"#)),
            format!(r#"<p><a href="{expected_href}">click</a></p>"#),
            "{href}",
        );
    }
}

#[test]
fn wikidot_anchor_star_href_yields_to_authored_target() {
    assert_eq!(
        render(r#"[[a href="*https://example.com/" target="_self"]]click[[/a]]"#),
        r#"<p><a href="https://example.com/" target="_self">click</a></p>"#,
    );
}

#[test]
fn wikidot_score_anchor_consumes_following_newlines() {
    let html = render(concat!(
        "EMPTY [[a_]][[/a]]\n",
        "BASIC [[a_ href=\"some-page\"]]\nclick\n[[/a]]\n",
        "ATTRS [[a_ href=\"https://example.com\"]]my link[[/a]]\n\n",
        "**BOTH**",
    ));
    assert_eq!(
        html,
        concat!(
            "<p>EMPTY <a href=\"\"></a>",
            "BASIC <a href=\"some-page\">click</a>",
            "ATTRS <a href=\"https://example.com\">my link</a>",
            "<strong>BOTH</strong></p>",
        ),
    );
}

#[test]
fn wikidot_score_anchor_multiline_blank_line_and_div_body() {
    assert_eq!(
        render("[[a_ href=\"/my-page\"]]\nLine 1\n\nLine 2\n[[/a]]"),
        "<p><a href=\"/my-page\">Line 1</a></p><a href=\"/my-page\">Line 2</a>",
    );
    assert_eq!(
        render("[[a_ href=\"/x\"]]\n[[div]]\nhi\n[[/div]]\n[[/a]]"),
        "<a href=\"/x\"></a><div><p>hi</p></div>",
    );
}

#[test]
fn wikidot_inline_delimiters_wrapping_literal_div() {
    let cases = [
        (
            "monospace",
            "{{a\n[[div]]b[[/div]]\nc}}",
            "<p><tt>a<br />\n[[div]]b[[/div]]<br />\nc</tt></p>",
        ),
        (
            "superscript",
            "^^a\n[[div]]b[[/div]]\nc^^",
            "<p><sup>a<br />\n[[div]]b[[/div]]<br />\nc</sup></p>",
        ),
        (
            "subscript",
            ",,a\n[[div]]b[[/div]]\nc,,",
            "<p><sub>a<br />\n[[div]]b[[/div]]<br />\nc</sub></p>",
        ),
        (
            "color",
            "##red|a\n[[div]]b[[/div]]\nc##",
            "<p><span style=\"color: red\">a<br />\n[[div]]b[[/div]]<br />\nc</span></p>",
        ),
        (
            "strikethrough",
            "--\n[[div]]b[[/div]]\n--",
            "<p><span style=\"text-decoration: line-through;\"><br />\n[[div]]b[[/div]]<br /></span></p>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_anchor_wrapping_literal_div() {
    let cases = [
        (
            "adjacent divs",
            "[[a href=\"http://example.com\"]]\n[[div]]one[[/div]]\n[[div]]two[[/div]]\n[[/a]]",
            "<p><a href=\"http://example.com\"><br />\n[[div]]one[[/div]][[div]]two[[/div]]<br /></a></p>",
        ),
        (
            "nested link inside literal div",
            "[[a href=\"http://a.com\"]]\n[[div]]pre [http://b.com mid] post[[/div]]\n[[/a]]",
            "<p><a href=\"http://a.com\"><br />\n[[div]]pre</a> <a href=\"http://b.com\">mid</a> post[[/div]]<br /></p>",
        ),
        (
            "crossed span and anchor around literal div",
            "[[span class=\"x\"]]a [[a href=\"http://example.com\"]]b\n[[div]]c[[/div]]\nd[[/span]] e[[/a]]",
            "<p><span class=\"x\">a <a href=\"http://example.com\">b<br />\n[[div]]c[[/div]]<br />\nd e</a></span></p>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr158_nested_and_scored_anchor_parity() {
    let cases = [
        (
            "i306-live-witness-note-nested-anchor-closer",
            "[[note]] \n[[a href=\"#a\"]]\n\n[[a href=\"#b\"]]x[[/a]]\n[[/a]]\n[[/note]]",
            "<p>[[note]]<br />\n<a href=\"#a\"></a></p><p><a href=\"#a\"></a><a href=\"#b\">x</a><br />\n<br />\n[[/note]]</p>",
        ),
        (
            "i307-live-witness-ol-scored-nested-a-blank-size",
            "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#a\"]]\n\n[[a href=\"#b\"]]b[[/a]]\n[[/a]]\n\n[[size 120%]]x[[/size]]",
            "<ol>\n<li>a</li>\n</ol><a href=\"#a\"></a><a href=\"#b\">b</a><p><span style=\"font-size:120%;\">x</span></p>",
        ),
        (
            "i307-live-witness-ol-scored-nested-a-pipe-table",
            "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#a\"]]\n\n[[a href=\"#b\"]]b[[/a]]\n[[/a]] \n||||||",
            "<ol>\n<li>a</li>\n</ol><a href=\"#a\"></a><a href=\"#b\">b</a><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td></td>\n</tr>\n</table>",
        ),
        (
            "i307-probe-scored-nested-a-blank-size-no-ol",
            "[[a_ href=\"#a\"]]\n\n[[a href=\"#b\"]]b[[/a]]\n[[/a]]\n\n[[size 120%]]x[[/size]]",
            "<p><a href=\"#a\"></a><a href=\"#b\">b</a></p><p><span style=\"font-size:120%;\">x</span></p>",
        ),
        (
            "ctrl-i307-probe-ol-scored-nested-a-single-nl-size",
            "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#a\"]]\n\n[[a href=\"#b\"]]b[[/a]]\n[[/a]]\n[[size 120%]]x[[/size]]",
            "<ol>\n<li>a</li>\n</ol><a href=\"#a\"></a><a href=\"#b\">b</a><br />\n<span style=\"font-size:120%;\">x</span>",
        ),
        (
            "i309-live-witness-anchor-raw-scored-anchor-blank",
            "[[a]]  @@ @<bar>@ @@  [[/a]]\n[[a_]]  \n\ny\n[[/a]]",
            "<a href=\"\"></a><br />\n<a href=\"\">y</a>",
        ),
        (
            "i309-probe-empty-anchor-scored-anchor-blank",
            "[[a]]    [[/a]]\n[[a_]]  \n\ny\n[[/a]]",
            "<a href=\"\"></a><br />\n<a href=\"\">y</a>",
        ),
        (
            "i309-probe-text-anchor-scored-anchor-blank",
            "[[a]]x[[/a]]\n[[a_]]  \n\ny\n[[/a]]",
            "<a href=\"\">x</a><br />\n<a href=\"\">y</a>",
        ),
        (
            "i309-probe-standalone-scored-anchor-blank",
            "[[a_]]  \n\ny\n[[/a]]",
            "<a href=\"\">y</a>",
        ),
        (
            "i309-probe-text-anchor-scored-anchor-no-blank",
            "[[a]]x[[/a]]\n[[a_]]y[[/a]]",
            "<a href=\"\">x</a><br />\n<a href=\"\">y</a>",
        ),
        (
            "i309-probe-prose-scored-anchor-blank",
            "foo\n[[a_]]  \n\ny\n[[/a]]",
            "foo<a href=\"\">y</a>",
        ),
        (
            "i309-probe-text-anchor-blank-scored-anchor-blank",
            "[[a]]x[[/a]]\n\n[[a_]]  \n\ny\n[[/a]]",
            "<p><a href=\"\">x</a></p><a href=\"\">y</a>",
        ),
        (
            "ctrl-i309-prose-scored-anchor-single-nl",
            "foo\n[[a_]]y[[/a]]",
            "foo<a href=\"\">y</a>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr125_anchor_leftovers() {
    let render_preprocessed = |input: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    let cases = [
        (
            "i195-scored-anchor-after-blank-split",
            "[[a href=\"https://example.com\"]][[/a]]\n\n[[a href=\"https://example.com\"]]   [[/a]]\n\n[[a href=\"https://example.com\"]]\n\n[[/a]]\n\n[[a_ href=\"https://example.com\"]][[/a]]",
            "<p><a href=\"https://example.com\"></a></p><p><a href=\"https://example.com\"></a></p><p><a href=\"https://example.com\"></a></p><p><a href=\"https://example.com\"></a></p><a href=\"https://example.com\"></a>",
        ),
        (
            "i198-three-deep-midline-nested-anchor",
            "[[a href=\"https://example.com\" data-Foo=\"  bar  \" id=\"my id\"]]link[[/a]]\n\nmid [[a href=\"#1\"]]a [[a href=\"#2\"]]b [[a href=\"#3\"]]c[[/a]][[/a]][[/a]] end\n\n[[a_ href=\"#1\"]]a[[/a]]\n[[a_ href=\"#2\"]]b[[/a]]",
            "<p><a id=\"u-my id\" data-foo=\"bar\" href=\"https://example.com\">link</a></p>\nmid <a href=\"#1\">a</a> <a href=\"#2\">b</a> <a href=\"#3\">c</a> end<a href=\"#1\">a</a><a href=\"#2\">b</a>",
        ),
        (
            "i195-ctrl-scored-anchor-after-text",
            "hello\n\n[[a_ href=\"https://example.com\"]]x[[/a]]",
            "hello<a href=\"https://example.com\">x</a>",
        ),
        (
            "i198-ctrl-three-deep-midline-text-between-closers",
            "x [[a href=\"/1\"]]a [[a href=\"/2\"]]b [[a href=\"/3\"]]c[[/a]] d[[/a]] e[[/a]]",
            "<p>x <a href=\"/1\">a</a> <a href=\"/2\">b</a> <a href=\"/3\">c</a> d e</p>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render_preprocessed(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr162_nested_scored_inner_anchor() {
    let cases = [
        (
            "i327-live-witness-nested-a-scored-inner",
            "[[a]]one[[a_]]two[[/a]]\n[[/a]]\nthree",
            "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
        ),
        (
            "i327-live-witness-nested-a-scored-inner-trail-ws",
            "[[a]]one[[a_]]two[[/a]]\t \n[[/a]]\nthree",
            "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
        ),
        (
            "i327-probe-nested-a-scored-inner-blank-before-close",
            "[[a]]one[[a_]]two[[/a]]\n\n[[/a]]\nthree",
            "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
        ),
        (
            "i327-probe-nested-a-scored-inner-blank-after-close",
            "[[a]]one[[a_]]two[[/a]]\n[[/a]]\n\nthree",
            "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
        ),
        (
            "i327-probe-nested-a-scored-inner-mid-text",
            "[[a]]one[[a_]]two[[/a]]mid\n[[/a]]\nthree",
            "<p><a href=\"\">one</a><a href=\"\">two</a>midthree</p>",
        ),
        (
            "ctrl-i327-nested-a-both-unscored",
            "[[a]]one[[a]]two[[/a]]\n[[/a]]\nthree",
            "<p><a href=\"\">one</a><a href=\"\">two</a><br />\n<br />\nthree</p>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr158_list_heading_anchor_cross() {
    // Reconciled by REFCORR364 (dn01/dn02/dn05/dn06/dn10): keep both split-anchor
    // line breaks before the literal closing tags instead of stripping them.
    // The trailing </div> pin was corrected by the refcorr362 change: the
    // heading line carries the div closer, so the frame is flushed unclosed
    // at end of input (refcorr158 capture and the PHP reference agree).
    let source = "[[div]]\n[[ul]]\n[[li]]\nx\n[[a href=\"http://example.org\"]]\n\n[[a href=\"http://example.org\"]]\n+ h[[/div]]\n[[/a]]\n[[/a]]\n[[/li]]\n[[/ul]]\n[[/div]]\n";
    assert_eq!(
        render(source),
        concat!(
            "<div><ul>\n",
            "<li>x<br />\n",
            "<a href=\"http://example.org\"><br />\n",
            "<br /></a>\n",
            "<p><a href=\"http://example.org\"></a></p>\n",
            "<h1 id=\"toc0\"><a href=\"http://example.org\"><span>h</span></a></h1>\n",
            "<p><a href=\"http://example.org\"></a><br />\n",
            "<br /></p>\n",
            "</li>\n",
            "</ul>\n",
            "[[/div]]",
        ),
    );
}

#[test]
fn wikidot_refcorr169_nested_scored_anchor_and_footnoteblock_anchor() {
    let cases = [
        (
            "i348-w55-s3-min-06-table-nested-scored-anchor",
            "[[table]][[row]][[cell]]c1[[/cell]][[/row]][[/table]]\n[[a href=\"#1\"]]a1[[a_ href=\"#2\"]]a2[[/a]][[/a]]",
            "<table>\n<tr>\n<td>c1</td>\n</tr>\n</table><a href=\"#1\">a1</a><a href=\"#2\">a2</a>",
        ),
        (
            "i348-w56-s4-var-standalone-nested-scored-anchor",
            "[[a href=\"#1\"]]a1[[a_ href=\"#2\"]]a2[[/a]][[/a]]",
            "<a href=\"#1\">a1</a><a href=\"#2\">a2</a>",
        ),
        (
            "ctrl-i348-nested-a-scored-inner-with-tail",
            "[[a]]one[[a_]]two[[/a]]\n[[/a]]\nthree",
            "<p><a href=\"\">one</a><a href=\"\">two</a>three</p>",
        ),
        (
            "i351-w55-s3-min-09-footnoteblock-blank-scored-anchor",
            "[[footnoteblock]]\n\n[[a_ href=\"#r1\"]]a[[/a]]\n\nx[[footnote]]f[[/footnote]]",
            "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div><a href=\"#r1\">a</a>x<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>",
        ),
        (
            "ctrl-i351-footnoteblock-singlenl-scored-anchor",
            "[[footnoteblock]]\n[[a_ href=\"#r1\"]]a[[/a]]\n\nx[[footnote]]f[[/footnote]]",
            "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f</div></div><a href=\"#r1\">a</a>x<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>",
        ),
        (
            "empty-footnoteblock-blank-scored-anchor-keeps-paragraph",
            "[[footnoteblock]]\n\n[[a_ href=\"#r1\"]]a[[/a]]\n\nx",
            "<p><a href=\"#r1\">a</a>x</p>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_historical_refcorr85_refcorr94_refcorr119_live_anchor_parity() {
    let cases = [
        // refcorr85 (superseded by refcorr87 / refcorr96 live captures)
        (
            "1897-strikethrough-span-end-after-opener",
            "[[span]]a --[[/span]]b--\n",
            "<p><span>a b</span></p>",
        ),
        (
            "1951-anchor-scored-two-openers-two-closers",
            "[[a_ href=\"/1\"]]a [[a href=\"/2\"]]b[[/a]] c[[/a]]",
            "<p><a href=\"/1\">a</a> <a href=\"/2\">b</a> c</p>",
        ),
        // refcorr94 (superseded by refcorr96 standalone live captures)
        (
            "i2458-anchor-one-close",
            "[[a href=\"/A\"]]x[[a href=\"/B\"]]y[[/a]]",
            "<p><a href=\"/A\">x[[a href=&quot;/B&quot;]]y</a></p>",
        ),
        (
            "i2458-anchor-space-one-close",
            "[[a href=\"/A\"]]x [[a href=\"/B\"]]y[[/a]]",
            "<p><a href=\"/A\">x [[a href=&quot;/B&quot;]]y</a></p>",
        ),
        // refcorr119 (live reopens anchor across blockquote blank line; no digit leak)
        (
            "leak-minimal",
            "> [[a]]\n> \n> [[ul]]\n> [[/ul]]\n> [[/a]]",
            "<blockquote><p><a href=\"\"></a></p><p><a href=\"\"></a></p></blockquote>",
        ),
        (
            "corpus-quote-row-anchor",
            "> [[a href=\"#x\"]]\n> \n> [[ul]]\n> [[li]]x[[/li]]\n> [[/ul]]\n> [[/a]]",
            "<blockquote><p><a href=\"#x\"></a></p><p><a href=\"#x\"></a></p><ul>\n<li>x</li>\n</ul></blockquote>",
        ),
        (
            "ak002-shape",
            "> [[a href=\"#x\"]]\n> [[ul]]\n> [[li]]i[[/li]]\n> [[/ul]]\n> [[/a]]",
            "<blockquote><p><a href=\"#x\"><br /></a></p><ul>\n<li>i</li>\n</ul></blockquote>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr176_scored_anchor_before_table() {
    let page_info = page_info();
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
            "i388-w61-s3-min-04-scored-anchor-before-table",
            "hello[[a_ href=\"#1\"]]g[[/a]]\n[[table]][[row]][[cell]]i[[/cell]][[/row]][[/table]]",
            "<p>hello<a href=\"#1\">g</a></p><table>\n<tr>\n<td>i</td>\n</tr>\n</table>",
        ),
        (
            "i388-var-standalone-scored-anchor-before-table",
            "[[a_ href=\"#1\"]]g[[/a]]\n[[table]][[row]][[cell]]i[[/cell]][[/row]][[/table]]",
            "<p><a href=\"#1\">g</a></p><table>\n<tr>\n<td>i</td>\n</tr>\n</table>",
        ),
        (
            "i388-var-scored-anchor-blank-line-before-table",
            "hello[[a_ href=\"#1\"]]g[[/a]]\n\n[[table]][[row]][[cell]]i[[/cell]][[/row]][[/table]]",
            "<p>hello<a href=\"#1\">g</a></p><table>\n<tr>\n<td>i</td>\n</tr>\n</table>",
        ),
        (
            "ctrl-i388-scored-anchor-eof-no-table",
            "hello[[a_ href=\"#1\"]]g[[/a]]",
            "hello<a href=\"#1\">g</a>",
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

/// Refcorr184 (#413): scored `[[a_ ...]]` wrapping native `*`/`#` list items.
#[test]
fn wikidot_refcorr184_scored_anchor_native_lists() {
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess(&mut text);
        let tokens = ftml::tokenize(&text);
        let page = page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        let (tree, _) = ftml::parse(&tokens, &page, &settings).into();
        use ftml::render::Render;
        ftml::render::html::HtmlRender
            .render(&tree, &page, &settings)
            .body
    };
    let cases = [
        (
            "i413-ul-eof",
            "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]",
            "<a href=\"https://example.org\">* item A<br />\n* item B</a>",
        ),
        (
            "i413-ol-eof",
            "[[a_ href=\"https://example.org\"]]\n# item A\n# item B\n[[/a]]",
            "<a href=\"https://example.org\"># item A<br />\n# item B</a>",
        ),
        (
            "i413-24-before-span-table",
            "[[a href=\"https://example.com\"]]\n|| link1 || link2 ||\n[[/a]]\n\n[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]\n\n[[span_ class=\"x\"]]\n[[table]][[row]][[cell]]inside[[/cell]][[/row]][[/table]]\n[[/span]]",
            "<a href=\"https://example.com\"><br /></a><table class=\"wiki-content-table\">\n<tr>\n<td>link1</td>\n<td>link2</td>\n</tr>\n</table><p><a href=\"https://example.org\">* item A<br />\n* item B</a></p><table>\n<tr>\n<td>inside</td>\n</tr>\n</table>",
        ),
        (
            "i413-same-line-span-table",
            "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]][[span_ class=\"x\"]]\n[[table]][[row]][[cell]]inside[[/cell]][[/row]][[/table]]\n[[/span]]",
            "<p><a href=\"https://example.org\">* item A<br />\n* item B</a></p><table>\n<tr>\n<td>inside</td>\n</tr>\n</table>",
        ),
        (
            "i413-before-span-text-eof",
            "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]\n\n[[span_ class=\"x\"]]hello[[/span]]",
            "<a href=\"https://example.org\">* item A<br />\n* item B</a><span class=\"x\">hello</span>",
        ),
        (
            "i413-before-direct-table",
            "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]\n\n[[table]][[row]][[cell]]inside[[/cell]][[/row]][[/table]]",
            "<p><a href=\"https://example.org\">* item A</a></p><ul>\n<li><a href=\"https://example.org\">item B</a><table>\n<tr>\n<td>inside</td>\n</tr>\n</table></li>\n</ul>",
        ),
        (
            "i413-three-items-eof",
            "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n* item C\n[[/a]]",
            "<a href=\"https://example.org\">* item A<br />\n* item B<br />\n* item C</a>",
        ),
        (
            "i413-ol-before-span-table",
            "[[a_ href=\"https://example.org\"]]\n# item A\n# item B\n[[/a]]\n\n[[span_ class=\"x\"]]\n[[table]][[row]][[cell]]inside[[/cell]][[/row]][[/table]]\n[[/span]]",
            "<p><a href=\"https://example.org\"># item A<br />\n# item B</a></p><table>\n<tr>\n<td>inside</td>\n</tr>\n</table>",
        ),
        (
            "ctrl-three-items-tail",
            "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n* item C\n[[/a]]\n\ntail",
            "<p><a href=\"https://example.org\">* item A</a></p><ul>\n<li><a href=\"https://example.org\">item B</a></li>\n<li><a href=\"https://example.org\">item C</a>tail</li>\n</ul>",
        ),
        (
            "ctrl-before-span-text-tail",
            "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[/a]]\n\n[[span_ class=\"x\"]]hello[[/span]]\n\ntail",
            "<p><a href=\"https://example.org\">* item A</a></p><ul>\n<li><a href=\"https://example.org\">item B</a><span class=\"x\">hello</span>tail</li>\n</ul>",
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

/// Refcorr185 (#415): scored `[[a_ ...]]` inner newlines for headings, `----`, `~~~~`, and `[[toc]]`.
#[test]
fn wikidot_refcorr185_scored_anchor_blocks() {
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess(&mut text);
        let tokens = ftml::tokenize(&text);
        let page = page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        let (tree, _) = ftml::parse(&tokens, &page, &settings).into();
        use ftml::render::Render;
        ftml::render::html::HtmlRender
            .render(&tree, &page, &settings)
            .body
    };
    let cases = [
        (
            "i415-min-01-scored-anchor-heading",
            "[[a_ href=\"https://example.com/1\"]]\n+ Heading inside a_\n[[/a]]",
            "<h1 id=\"toc0\"><a href=\"https://example.com/1\"><span>Heading inside a_</span></a></h1>",
        ),
        (
            "i415-min-02-scored-anchor-horiz",
            "[[a_ href=\"https://example.com/4\"]]\n----\n[[/a]]",
            "<a href=\"https://example.com/4\"></a><hr>",
        ),
        (
            "i415-min-03-mid-doc-heading",
            "before\n\n[[a_ href=\"https://example.com/1\"]]\n++ Subheading\n[[/a]]\n\nafter",
            "before <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>Subheading</span></a></h2>\nafter",
        ),
        (
            "i415-min-04-mid-doc-horiz",
            "before\n\n[[a_ href=\"https://example.com/4\"]]\n----\n[[/a]]\n\nafter",
            "before<a href=\"https://example.com/4\"></a><hr>after",
        ),
        (
            "i415-min-05-clearfloat-and-toc",
            "[[a_ href=\"https://example.com/5\"]]\n~~~~\n[[/a]]\n\n+ Top\n\n[[a_ href=\"https://example.com/6\"]]\n[[toc]]\n[[/a]]",
            "<a href=\"https://example.com/5\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><h1 id=\"toc0\"><span>Top</span></h1><a href=\"https://example.com/6\"></a><table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">Top</a></div></div></div></td></tr></table>",
        ),
        (
            "i415-var-01-mid-doc-clearfloat",
            "before\n\n[[a_ href=\"https://example.com/5\"]]\n~~~~<\n[[/a]]\n\nafter",
            "before<a href=\"https://example.com/5\"></a><div style=\"clear:left; height: 0px; font-size: 1px\"></div>after",
        ),
        (
            "i415-var-02-mid-doc-toc",
            "+ Top\n\nbefore\n\n[[a_ href=\"https://example.com/6\"]]\n[[f>toc]]\n[[/a]]\n\nafter",
            "<h1 id=\"toc0\"><span>Top</span></h1>\nbefore<a href=\"https://example.com/6\"></a><div id=\"toc\" class=\"floatright\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">Top</a></div></div></div>after",
        ),
        (
            "i415-var-03-heading-notoc-and-order",
            "+ First\n\n[[a_ href=\"https://example.com/1\"]]\n+* NoToc\n++ Second\n[[/a]]\n\n[[toc]]",
            "<h1 id=\"toc0\"><span>First</span></h1><h1><a href=\"https://example.com/1\"><span>NoToc</span></a></h1><h2 id=\"toc1\"><a href=\"https://example.com/1\"><span>Second</span></a></h2><table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">First</a></div><div style=\"margin-left: 2em;\"><a href=\"#toc1\">Second</a></div></div></div></td></tr></table>",
        ),
        (
            "i415-var-04-scored-anchor-lead-text-and-heading",
            "[[a_ href=\"https://example.com/1\"]]\nlead\n+ Heading after lead\n[[/a]]",
            "<p><a href=\"https://example.com/1\">lead</a></p><h1 id=\"toc0\"><a href=\"https://example.com/1\"><span>Heading after lead</span></a></h1>",
        ),
        (
            "i415-var-05-scored-anchor-heading-and-tail",
            "[[a_ href=\"https://example.com/1\"]]\n+ Heading before tail\ntail\n[[/a]]",
            "<h1 id=\"toc0\"><a href=\"https://example.com/1\"><span>Heading before tail</span></a></h1><a href=\"https://example.com/1\">tail</a>",
        ),
        (
            "i415-ctrl-01-scored-anchor-pipe-table-and-deflist",
            "[[a_ href=\"https://example.com/2\"]]\n|| cell1 || cell2 ||\n[[/a]]\n\n[[a_ href=\"https://example.com/3\"]]\n: term : def\n[[/a]]",
            "<a href=\"https://example.com/2\">|| cell1 || cell2 ||</a><a href=\"https://example.com/3\">: term : def</a>",
        ),
        (
            "i415-ctrl-02-scored-anchor-same-line-heading-horiz",
            "[[a_ href=\"https://example.com/1\"]]+ Not a heading[[/a]]\n\n[[a_ href=\"https://example.com/4\"]]----[[/a]]",
            "<a href=\"https://example.com/1\">+ Not a heading</a><a href=\"https://example.com/4\">&#8212;&#8212;</a>",
        ),
    ];
    let mut failures = Vec::new();
    for (name, source, expected) in cases {
        let actual = render(source);
        if actual != expected {
            failures.push(format!(
                "{name}:\n  actual:   {actual:?}\n  expected: {expected:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
}

#[test]
fn wikidot_refcorr61_opaque_module_close_unknown() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = String::from(
        "L-MC1-UNKNOWN-CONTROL\n\n[[module NoSuchModule]]\n\n----\n\n\
         L-MC2-PROPER-WRAP-CONTROL\n\n[[a href=\"/target\"]]before\n\
         [[module NoSuchModule]]\nafter[[/a]]\n\n----\n\n\
         L-MC3-TEXT-CONTROL\n\nplain before\n[[module NoSuchModule]]\n\
         plain after\n\n----\n\nL-MC4-UNKNOWN-CLOSE-INSIDE\n\n\
         [[a href=\"/target\"]]before\n[[module NoSuchModule]]\n\
         inside-before [[/a]] inside-after\n[[/module]]\ntrailing text",
    );
    ftml::preprocess(&mut input);
    let tokens = ftml::tokenize(&input);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    let err = "<div class=\"error-block\">[[module <em>NoSuchModule</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div>";
    let wrapped_err = "<div class=\"error-block\"><a href=\"/target\">[[module <em>NoSuchModule</em>]] No such module, please</a><a href=\"/target\"></a> <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div>";
    assert_eq!(
        html,
        format!(
            "<p>L-MC1-UNKNOWN-CONTROL</p>{err}<hr>\
             <p>L-MC2-PROPER-WRAP-CONTROL</p><p><a href=\"/target\">before</a></p>\n\
             {wrapped_err}<p>after</p><hr>\
             <p>L-MC3-TEXT-CONTROL</p><p>plain before</p>{err}<p>plain after</p><hr>\
             <p>L-MC4-UNKNOWN-CLOSE-INSIDE</p><p>[[a href=&quot;/target&quot;]]before</p>{err}<p>trailing text</p>"
        )
    );
}

#[test]
fn wikidot_refcorr188_nested_scored_anchor_trailing_ws() {
    const A1: &str = r#"[[a href="http://example.com/1"]]"#;
    const A1S: &str = r#"[[a_ href="http://example.com/1"]]"#;
    const A2: &str = r#"[[a href="http://example.com/2"]]"#;
    const A2S: &str = r#"[[a_ href="http://example.com/2"]]"#;
    const H12: &str = r#"<a href="http://example.com/1">outer</a> <a href="http://example.com/2">inner</a>"#;
    let cases = [
        (
            "i422-min-03-single-line-trail-space",
            format!("{A1}outer {A2S}inner[[/a]] between [[/a]]after"),
            format!("<p>{H12} betweenafter</p>"),
        ),
        (
            "i422-min-02-newline-after-outer-close",
            format!("{A1}outer {A2S}inner[[/a]] between [[/a]]\nafter"),
            format!("<p>{H12} betweenafter</p>"),
        ),
        (
            "i422-min-01-size-after-newline",
            format!("{A1}outer {A2S}inner[[/a]] between [[/a]]\n[[size 80%]]s[[/size]]"),
            format!(r#"<p>{H12} between<span style="font-size:80%;">s</span></p>"#),
        ),
        (
            "i422-var-01-tabs-spaces-before-close",
            format!("{A1}outer {A2S}inner[[/a]] between \t [[/a]]after"),
            format!("<p>{H12} betweenafter</p>"),
        ),
        (
            "i422-var-02-only-horiz-ws-between-closes",
            format!("{A1}outer {A2S}inner[[/a]]   [[/a]]after"),
            format!("<p>{H12}after</p>"),
        ),
        (
            "i422-var-03-newline-then-spaces-before-close",
            format!("{A1}outer {A2S}inner[[/a]] between\n  [[/a]]after"),
            format!("<p>{H12} betweenafter</p>"),
        ),
        (
            "i422-var-04-both-outer-inner-scored",
            format!("{A1S}outer {A2S}inner[[/a]] between [[/a]]after"),
            format!("<p>{H12} betweenafter</p>"),
        ),
        (
            "i422-ctrl-01-space-after-outer-close",
            format!("{A1}outer {A2S}inner[[/a]] between [[/a]] after"),
            format!("<p>{H12} between after</p>"),
        ),
        (
            "i422-ctrl-02-trail-space-at-eof",
            format!("{A1}outer {A2S}inner[[/a]] between [[/a]]"),
            format!("{H12} between"),
        ),
        (
            "i422-ctrl-03-both-unscored-nested",
            format!("{A1}outer {A2}inner[[/a]] between [[/a]]after"),
            format!("<p>{H12} between after</p>"),
        ),
        (
            "i422-ctrl-04-outer-scored-inner-unscored",
            format!("{A1S}outer {A2}inner[[/a]] between [[/a]]after"),
            format!("<p>{H12} between after</p>"),
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(&source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr190_scored_anchor_trailing_ws_before_break() {
    const A: &str = r#"[[a href="http://example.com"]]"#;
    const AS: &str = r#"[[a_ href="http://example.com"]]"#;
    const HA: &str = r#"<a href="http://example.com">"#;
    let cases = [
        (
            "i425-min-02-scored-anchor-before-newline",
            format!("[[div_ class=\"a\"]]\nd\n[[/div]]\n{AS}  link inner  [[/a]]\nafter"),
            format!("<div class=\"a\">d</div>{HA}link inner</a>after"),
        ),
        (
            "i425-var-02-scored-anchor-tabs-blank-line",
            format!("{AS}\tlink inner\t[[/a]]\n\nafter"),
            format!("<p>{HA}link inner</a>after</p>"),
        ),
        (
            "i425-var-05-scored-anchor-newline-strong",
            format!("{AS}inner [[/a]]\n**after**"),
            format!("<p>{HA}inner</a><strong>after</strong></p>"),
        ),
        (
            "i425-ctrl-02-unscored-anchor-before-newline",
            format!("[[div_ class=\"a\"]]\nd\n[[/div]]\n{A}  link inner  [[/a]]\nafter"),
            format!("<div class=\"a\">d</div><br />\n{HA}link inner</a><br />\nafter"),
        ),
        (
            "i425-ctrl-04-scored-anchor-outer-space-before-newline",
            format!(
                "[[div_ class=\"a\"]]\nd\n[[/div]]\n{AS}  link inner  [[/a]] \nafter"
            ),
            format!("<div class=\"a\">d</div>{HA}link inner</a><br />\nafter"),
        ),
        (
            "i425-ctrl-05-scored-anchor-blank-line-math",
            format!(
                "[[code]]\nx\n[[/code]]\n\n{AS}s [[/a]]\n\n[[math]]\ny = 1\n[[/math]]"
            ),
            format!(
                "<div class=\"code\">\n<pre><code>x</code></pre></div>{HA}s</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{{equation}} y = 1 \\end{{equation}}</div>"
            ),
        ),
    ];
    for (name, source, expected) in cases {
        assert_eq!(render(&source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr192_anchor_div_tabview_and_lead_ws() {
    const A: &str = "[[a href=\"https://example.com\"]]";
    const AS: &str = "[[a_ href=\"https://example.com\"]]";
    const HA: &str = "<a href=\"https://example.com\">";
    let page_info = page_info();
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
            "i436-min-01-scored-anchor-oneline-div-scored",
            format!("{AS}c[[/a]]\n[[div_]]d[[/div]]"),
            format!("<p>{HA}c</a>[[div_]]d[[/div]]</p>"),
        ),
        (
            "i436-var-01-scored-anchor-oneline-div-plain",
            format!("{AS}c[[/a]]\n[[div]]d[[/div]]"),
            format!("<p>{HA}c</a>[[div]]d[[/div]]</p>"),
        ),
        (
            "i436-var-02-scored-anchor-blank-oneline-div",
            format!("{AS}c[[/a]]\n\n[[div_]]d[[/div]]"),
            format!("<p>{HA}c</a>[[div_]]d[[/div]]</p>"),
        ),
        (
            "i436-ctrl-01-scored-anchor-multiline-div",
            format!("{AS}c[[/a]]\n[[div_]]\nd\n[[/div]]"),
            format!("{HA}c</a><div>d</div>"),
        ),
        (
            "i438-min-01-span-nl-scored-anchor-lead-ws",
            format!("[[span_]]a[[/span]]\n{AS}  x  [[/a]]"),
            format!("<span>a</span>{HA}x</a>"),
        ),
        (
            "i438-var-01-text-nl-scored-anchor-lead-ws",
            format!("a\n{AS}  x  [[/a]]"),
            format!("a{HA}x</a>"),
        ),
        (
            "i438-ctrl-01-unscored-anchor-lead-ws",
            format!("a{A}  x  [[/a]]"),
            format!("<p>a {HA}x</a></p>"),
        ),
        (
            "i439-min-01-scored-anchor-blank-tabview",
            format!(
                "{AS}\nLink\n[[/a]]\n\n[[tabview]]\n[[tab T1]]\nBody\n[[/tab]]\n[[/tabview]]"
            ),
            format!(
                "<p>{HA}Link</a>[[tabview]]<br />\n[[tab T1]]<br />\nBody<br />\n[[/tab]]<br />\n[[/tabview]]</p>"
            ),
        ),
    ] {
        assert_eq!(render(&source), expected, "{name}");
    }

    let ctrl_tabview = render(&format!(
        "{A}Link[[/a]]\n\n[[tabview]]\n[[tab T1]]\nBody\n[[/tab]]\n[[/tabview]]"
    ));
    assert!(
        ctrl_tabview.starts_with(&format!("<p>{HA}Link</a></p><div id=\"wiki-tabview-")),
        "i439-ctrl-01-plain-anchor-blank-tabview: {ctrl_tabview:?}"
    );
    assert!(
        ctrl_tabview.contains("class=\"yui-navset\""),
        "i439-ctrl-01-plain-anchor-blank-tabview: {ctrl_tabview:?}"
    );
}

#[test]
fn wikidot_refcorr200_scored_anchor_eof_spaces_parity() {
    let render = |source: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    const COLLAPSIBLE_EXPECTED: &str = concat!(
        "<div class=\"collapsible-block\">",
        "<div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div>",
        "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
        "<div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div>",
        "<div class=\"collapsible-block-content\"><p><a href=\"#e\">body</a></p></div>",
        "</div>",
        "</div>",
    );

    let cases: [(&str, &str, &str); 12] = [
        (
            "i462-witness-eof-spaces",
            "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   ",
            "<a href=\"#e\">body</a>",
        ),
        (
            "i462-witness-lead-line",
            "Lead\n[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   ",
            "Lead<a href=\"#e\">body</a>",
        ),
        (
            "i462-var-single-line-eof-spaces",
            "[[a_ href=\"#e\"]]body[[/a]]   ",
            "<a href=\"#e\">body</a>",
        ),
        (
            "i462-var-eof-tabs",
            "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]\t\t",
            "<a href=\"#e\">body</a>",
        ),
        (
            "i462-var-eof-spaces-and-nl",
            "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   \n\n",
            "<a href=\"#e\">body</a>",
        ),
        (
            "i462-var-lead-single-line-eof-space",
            "Lead\n[[a_ href=\"#e\"]]body[[/a]] ",
            "Lead<a href=\"#e\">body</a>",
        ),
        (
            "i462-var-multiline-no-blank-eof-spaces",
            "[[a_ href=\"#e\"]]\nbody\n[[/a]]   ",
            "<a href=\"#e\">body</a>",
        ),
        (
            "i462-var-bq-eof-spaces",
            "> [[a_ href=\"#e\"]]body[[/a]]   ",
            "<blockquote><a href=\"#e\">body</a></blockquote>",
        ),
        (
            "i462-ctrl-spaces-before-single-nl-text",
            "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   \nAfter",
            "<p><a href=\"#e\">body</a><br />\nAfter</p>",
        ),
        (
            "i462-ctrl-spaces-before-blank-line-text",
            "[[a_ href=\"#e\"]]\nbody\n\n[[/a]]   \n\nAfter",
            "<p><a href=\"#e\">body</a></p><p>After</p>",
        ),
        (
            "i462-ctrl-unscored-eof-spaces",
            "[[a href=\"#e\"]]\nbody\n\n[[/a]]   ",
            "<p><a href=\"#e\"><br />\nbody</a></p><p><a href=\"#e\"></a></p>",
        ),
        (
            "i462-ctrl-collapsible-eof-spaces",
            "[[collapsible show=\"s\" hide=\"h\"]]\n[[a_ href=\"#e\"]]body[[/a]]   \n[[/collapsible]]",
            COLLAPSIBLE_EXPECTED,
        ),
    ];

    let mut failures = Vec::new();
    for (id, source, expected) in cases {
        let actual = render(source);
        if actual != expected {
            failures.push(format!(
                "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr200 mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn wikidot_refcorr203_clearfloat_scored_anchor_parity() {
    let render = |source: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokens = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    const CF_BOTH: &str = "<div style=\"clear:both; height: 0px; font-size: 1px\"></div>";
    const CF_LEFT: &str = "<div style=\"clear:left; height: 0px; font-size: 1px\"></div>";
    const CF_RIGHT: &str =
        "<div style=\"clear:right; height: 0px; font-size: 1px\"></div>";

    let cases: [(&str, &str, String); 12] = [
        (
            "i472-witness",
            "[[span_]]s[[/span]]\n~~~~\n[[a_ href=\"#f\"]]f[[/a]]",
            format!("<span>s</span>{CF_BOTH}<a href=\"#f\">f</a>"),
        ),
        (
            "i472-var-clearfloat-before-anchor",
            "~~~~\n[[a_ href=\"#f\"]]f[[/a]]",
            format!("{CF_BOTH}<a href=\"#f\">f</a>"),
        ),
        (
            "i472-var-clearfloat-left-before-anchor",
            "~~~~<\n[[a_ href=\"#f\"]]f[[/a]]",
            format!("{CF_LEFT}<a href=\"#f\">f</a>"),
        ),
        (
            "i472-var-clearfloat-right-before-anchor",
            "~~~~>\n[[a_ href=\"#f\"]]f[[/a]]",
            format!("{CF_RIGHT}<a href=\"#f\">f</a>"),
        ),
        (
            "i472-var-clearfloat-blank-before-anchor",
            "~~~~\n\n[[a_ href=\"#f\"]]f[[/a]]",
            format!("{CF_BOTH}<a href=\"#f\">f</a>"),
        ),
        (
            "i472-var-between-two-anchors",
            "[[a_ href=\"#a\"]]a[[/a]]\n~~~~\n[[a_ href=\"#b\"]]b[[/a]]",
            format!("<a href=\"#a\">a</a>{CF_BOTH}<a href=\"#b\">b</a>"),
        ),
        (
            "i472-var-span-clearfloat-left-anchor",
            "[[span_]]s[[/span]]\n~~~~<\n[[a_ href=\"#f\"]]f[[/a]]",
            format!("<span>s</span>{CF_LEFT}<a href=\"#f\">f</a>"),
        ),
        (
            "i472-var-nested-anchor-after-clearfloat",
            "~~~~\n[[a_ href=\"#outer\"]]o[[a_ href=\"#inner\"]]i[[/a]][[/a]]",
            format!("{CF_BOTH}<a href=\"#outer\">o</a><a href=\"#inner\">i</a>"),
        ),
        (
            "i472-var-nested-anchor-before-clearfloat",
            "[[a_ href=\"#outer\"]]o[[a_ href=\"#inner\"]]i[[/a]][[/a]]\n~~~~\nAfter",
            format!(
                "<a href=\"#outer\">o</a><a href=\"#inner\">i</a>{CF_BOTH}<p>After</p>"
            ),
        ),
        (
            "i472-ctrl-between-two-spans",
            "[[span_]]s[[/span]]\n~~~~\n[[span_]]t[[/span]]",
            format!("<span>s</span>{CF_BOTH}<span>t</span>"),
        ),
        (
            "i472-ctrl-three-tildes",
            "[[span_]]s[[/span]]\n~~~\n[[a_ href=\"#f\"]]f[[/a]]",
            "<span>s</span>~~~<a href=\"#f\">f</a>".to_owned(),
        ),
        (
            "i472-ctrl-clearfloat-before-unscored-anchor",
            "~~~~\n[[a href=\"#f\"]]f[[/a]]",
            format!("{CF_BOTH}<p><a href=\"#f\">f</a></p>"),
        ),
    ];

    let mut failures = Vec::new();
    for (id, source, expected) in cases {
        let actual = render(source);
        if actual != expected {
            failures.push(format!(
                "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr203 mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn wikidot_refcorr207_scored_anchor_after_hr_clearfloat_parity() {
    const CF_BOTH: &str = "<div style=\"clear:both; height: 0px; font-size: 1px\"></div>";
    let render = |source: &str| {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let page_info = page_info();
        let tokens = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, String)] = &[
        (
            "rc207-480-witness",
            "----\n[[a_ href=\"#y\"]]y[[/a]]\n[[/div]]",
            "<hr><a href=\"#y\">y</a>[[/div]]".to_owned(),
        ),
        (
            "rc207-480-var-plain-tail",
            "----\n[[a_ href=\"#y\"]]y[[/a]]\nTail",
            "<hr><a href=\"#y\">y</a>Tail".to_owned(),
        ),
        (
            "rc207-480-var-non-eof",
            "----\n[[a_ href=\"#y\"]]y[[/a]]\nTail\n\nAfter",
            "<hr><a href=\"#y\">y</a>Tail<p>After</p>".to_owned(),
        ),
        (
            "rc207-480-var-same-line-tail",
            "----\n[[a_ href=\"#y\"]]y[[/a]]Tail",
            "<hr><a href=\"#y\">y</a>Tail".to_owned(),
        ),
        (
            "rc207-480-var-clearfloat",
            "~~~~\n[[a_ href=\"#y\"]]y[[/a]]\nTail",
            format!("{CF_BOTH}<a href=\"#y\">y</a>Tail"),
        ),
        (
            "rc207-480-ctrl-bof-tail",
            "[[a_ href=\"#y\"]]y[[/a]]\nTail",
            "<p><a href=\"#y\">y</a>Tail</p>".to_owned(),
        ),
        (
            "rc207-480-ctrl-bof-divclose",
            "[[a_ href=\"#y\"]]y[[/a]]\n[[/div]]",
            "<p><a href=\"#y\">y</a>[[/div]]</p>".to_owned(),
        ),
        (
            "rc207-480-ctrl-after-para",
            "Before\n\n[[a_ href=\"#y\"]]y[[/a]]\nTail",
            "<p>Before<a href=\"#y\">y</a>Tail</p>".to_owned(),
        ),
        (
            "rc207-480-ctrl-unscored",
            "----\n[[a href=\"#y\"]]y[[/a]]\n[[/div]]",
            "<hr><p><a href=\"#y\">y</a><br />\n[[/div]]</p>".to_owned(),
        ),
    ];

    let mut failures = Vec::new();
    for (id, source, expected) in cases {
        let actual = render(source);
        if actual != *expected {
            failures.push(format!(
                "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr207 mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn wikidot_refcorr209_anchor_bibliography_explicit_list_parity() {
    const BIB: &str = concat!(
        "<div class=\"bibitems\">",
        "<div class=\"title\">Bibliography</div>",
        "<div class=\"bibitem\" id=\"bibitem-1\">1. Item</div>",
        "</div>"
    );
    const FN_REF: &str = concat!(
        "<sup class=\"footnoteref\">",
        "<a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" ",
        "onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a>",
        "</sup>"
    );
    const FN_BLK: &str = concat!(
        "<div class=\"footnotes-footer\">",
        "<div class=\"title\">Footnotes</div>",
        "<div class=\"footnote-footer\" id=\"footnote-1\">",
        "<a href=\"javascript:;\" ",
        "onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn",
        "</div></div>"
    );
    let render = |source: &str| {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let page_info = page_info();
        let tokens = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, String)] = &[
        (
            "i487-witness",
            "Ref\n[[a_ href=\"#b1\"]]B1[[/a]]\n[[bibliography]]\n: k : Item\n[[/bibliography]]\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
            format!("Ref<a href=\"#b1\">B1</a>{BIB}<a href=\"#b2\">B2</a>After"),
        ),
        (
            "i487-no-after-anchor",
            "Ref\n[[a_ href=\"#b1\"]]B1[[/a]]\n[[bibliography]]\n: k : Item\n[[/bibliography]]\nAfter",
            format!("Ref<a href=\"#b1\">B1</a>{BIB}<p>After</p>"),
        ),
        (
            "i487-no-before-anchor",
            "Ref\n[[bibliography]]\n: k : Item\n[[/bibliography]]\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
            format!("<p>Ref</p>{BIB}<a href=\"#b2\">B2</a>After"),
        ),
        (
            "i487-blank-lines-around-bib",
            "Ref\n[[a_ href=\"#b1\"]]B1[[/a]]\n\n[[bibliography]]\n: k : Item\n[[/bibliography]]\n\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
            format!("Ref<a href=\"#b1\">B1</a>{BIB}<a href=\"#b2\">B2</a>After"),
        ),
        (
            "i487-footnoteblock-variant",
            "Ref[[footnote]]fn[[/footnote]]\n[[a_ href=\"#b1\"]]B1[[/a]]\n[[footnoteblock]]\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
            format!("Ref{FN_REF}<a href=\"#b1\">B1</a>{FN_BLK}<a href=\"#b2\">B2</a>After"),
        ),
        (
            "i487-div-control",
            "Ref\n[[a_ href=\"#b1\"]]B1[[/a]]\n[[div]]\nBody\n[[/div]]\n[[a_ href=\"#b2\"]]B2[[/a]]\nAfter",
            "Ref<a href=\"#b1\">B1</a><div><p>Body</p></div><a href=\"#b2\">B2</a>After"
                .to_owned(),
        ),
        (
            "i487-plain-anchor-control",
            "Ref\n[[a href=\"#b1\"]]B1[[/a]]\n[[bibliography]]\n: k : Item\n[[/bibliography]]\n[[a href=\"#b2\"]]B2[[/a]]\nAfter",
            format!(
                "<p>Ref<br />\n<a href=\"#b1\">B1</a></p>{BIB}<p><a href=\"#b2\">B2</a><br />\nAfter</p>"
            ),
        ),
        (
            "i493-witness",
            "[[a_ href=\"#1\"]]a1[[/a]]\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]\n: dt : dd",
            "<p><a href=\"#1\">a1</a></p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>: dt : dd"
                .to_owned(),
        ),
        (
            "i493-ul-plain-text",
            "[[a_ href=\"#1\"]]a1[[/a]]\n[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]\n[[a_ href=\"#2\"]]a2[[/a]]\nAfter",
            "<p><a href=\"#1\">a1</a></p><ul>\n<li>x</li>\n</ul><a href=\"#2\">a2</a>After"
                .to_owned(),
        ),
        (
            "i493-prose-before-ol",
            "Before\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]\nAfter",
            "<p>Before</p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>After"
                .to_owned(),
        ),
        (
            "i493-no-after-text",
            "[[a_ href=\"#1\"]]a1[[/a]]\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]",
            "<a href=\"#1\">a1</a><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>"
                .to_owned(),
        ),
        (
            "i493-unscored-ol-control",
            "[[a_ href=\"#1\"]]a1[[/a]]\n[[ol]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]\n: dt : dd",
            "<p><a href=\"#1\">a1</a></p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>: dt : dd"
                .to_owned(),
        ),
        (
            "i493-inside-note-control",
            "[[note]]\n[[a_ href=\"#1\"]]a1[[/a]]\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n[[a_ href=\"#2\"]]a2[[/a]]\nAfter\n[[/note]]",
            "<p>[[note]]<a href=\"#1\">a1</a></p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>After<br />\n[[/note]]"
                .to_owned(),
        ),
        (
            "i493-blank-line-after-ol",
            "[[a_ href=\"#1\"]]a1[[/a]]\n[[ol_]]\n[[li]]x[[/li]]\n[[/ol]]\n\n[[a_ href=\"#2\"]]a2[[/a]]\nAfter",
            "<p><a href=\"#1\">a1</a></p><ol>\n<li>x</li>\n</ol><a href=\"#2\">a2</a>After"
                .to_owned(),
        ),
    ];

    let mut failures = Vec::new();
    for (id, source, expected) in cases {
        let actual = render(source);
        if actual != *expected {
            failures.push(format!(
                "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr209 mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn wikidot_refcorr216_div_anchor_raw_note_parity() {
    let page_info = page_info();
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
            "517-witness-trail-comment",
            "[[div_ class=\"a\"]]\nline\n   [!-- end --]\n[[/div]]",
            "<div class=\"a\">line</div>",
        ),
        (
            "517-var-lead-trail-spaces",
            "[[div_ class=\"b\"]]\n   [!-- trail --]   \nline2\n[[/div]]",
            "<div class=\"b\">line2</div>",
        ),
        (
            "517-var-two-comments-line",
            "[[div_ class=\"c\"]]\n   [!-- c1 --]   [!-- c2 --]\nline3\n[[/div]]",
            "<div class=\"c\">line3</div>",
        ),
        (
            "517-var-both-ends",
            "[[div_ class=\"d\"]]\n   [!-- s --]\nmid\n   [!-- e --]\n[[/div]]",
            "<div class=\"d\">mid</div>",
        ),
        (
            "517-ctrl-unscored-two-comments",
            "[[div class=\"u\"]]\n   [!-- c1 --]   [!-- c2 --]\nline\n[[/div]]",
            "<div class=\"u\"><p><br />\nline</p></div>",
        ),
        (
            "517-ctrl-mid-body-comment",
            "[[div_ class=\"m\"]]\nline1\n   [!-- mid --]\nline2\n[[/div]]",
            "<div class=\"m\">line1<br />\n<br />\nline2</div>",
        ),
        (
            "518-witness-a-lead",
            "[[a_ href=\"#x\"]]\n   [!-- in a --]\na\n[[/a]]",
            "<a href=\"#x\">a</a>",
        ),
        (
            "518-var-a-trail",
            "[[a_ href=\"#x\"]]\na\n   [!-- end a --]\n[[/a]]",
            "<a href=\"#x\">a</a>",
        ),
        (
            "518-var-a-both",
            "[[a_ href=\"#x\"]]\n   [!-- s --]\na\n   [!-- e --]\n[[/a]]",
            "<a href=\"#x\">a</a>",
        ),
        (
            "518-ctrl-unscored-a",
            "[[a href=\"#x\"]]\n   [!-- in a --]\na\n[[/a]]",
            "<p><a href=\"#x\"><br />\n<br />\na<br /></a></p>",
        ),
        (
            "519-witness-note-empty-raw",
            "[[note]]\nx\n[[/note]]\n[[a_ href=\"#r\"]]\n@@@@ @@a@@\n[[/a]]",
            "<div class=\"wiki-note\"><p>x</p></div><a href=\"#r\"> <span style=\"white-space: pre-wrap;\">a</span></a>",
        ),
        (
            "519-var-div-empty-raw",
            "[[div class=\"d\"]]\nx\n[[/div]]\n[[a_ href=\"#r\"]]\n@@@@ @@a@@\n[[/a]]",
            "<div class=\"d\"><p>x</p></div><a href=\"#r\"> <span style=\"white-space: pre-wrap;\">a</span></a>",
        ),
        (
            "519-ctrl-bof-empty-raw",
            "[[a_ href=\"#r\"]]\n@@@@ @@a@@\n[[/a]]",
            "<a href=\"#r\"><span style=\"white-space: pre-wrap;\">a</span></a>",
        ),
        (
            "520-witness-invalid-note-a",
            "[[a_ href=\"#1\"]]\n[[note]]\nin\n[[/note]]\n[[/a]]\n[[note]]\n[[a_ href=\"#2\"]]b[[/a]]\n[[/note]]",
            "<a href=\"#1\"></a><div class=\"wiki-note\"><p>in</p></div>\n[[note]]<a href=\"#2\">b</a>[[/note]]",
        ),
        (
            "520-var-invalid-note-unclosed",
            "[[a_ href=\"#1\"]]\n[[note]]\nin\n[[/note]]\n[[/a]]\n[[note]]\nno close",
            "<a href=\"#1\"></a><div class=\"wiki-note\"><p>in</p></div>\n[[note]]<br />\nno close",
        ),
        (
            "520-ctrl-valid-second-note",
            "[[a_ href=\"#1\"]]\n[[note]]\nin\n[[/note]]\n[[/a]]\n[[note]]\nvalid\n[[/note]]",
            "<a href=\"#1\"></a><div class=\"wiki-note\"><p>in</p></div><div class=\"wiki-note\"><p>valid</p></div>",
        ),
    ];

    let mut failures = Vec::new();
    for (id, source, expected) in cases {
        let actual = render(source);
        if actual != expected {
            failures.push(format!(
                "{id}:\n  actual:   {actual:?}\n  expected: {expected:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "refcorr216 mismatches:\n{}",
        failures.join("\n")
    );
}

#[test]
fn wikidot_refcorr219_anchor_div_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "i533-live-witness-scored-nested-a-tail-next-scored",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\n[[a_ href=\"http://example.com/3\"]]\nnext\n[[/a]]",
            "<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<a href=\"http://example.com/3\">next</a>",
        ),
        (
            "i533-live-witness-scored-nested-a-tail-plain",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\nplain",
            "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<br />\nplain</p>",
        ),
        (
            "i533-var-scored-nested-a-tail-blank-plain",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\n\nplain",
            "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n</p><p>plain</p>",
        ),
        (
            "i533-var-scored-nested-a-tail-eof",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]",
            "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n</p>",
        ),
        (
            "i533-var-scored-nested-a-tail-inside-div",
            "[[div class=\"w\"]]\n[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\n[[/div]]",
            "<p>[[div class=&quot;w&quot;]]<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<br />\n[[/div]]</p>",
        ),
        (
            "i533-var-scored-nested-a-multiline-opener-next",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\n[[a_ href=\"http://example.com/3\"\nclass=\"ml\"]]\nnext\n[[/a]]",
            "<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<a class=\"ml\" href=\"http://example.com/3\">next</a>",
        ),
        (
            "i533-var-scored-nested-a-no-tail-next-scored",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]]\n[[/a]]\n[[a_ href=\"http://example.com/3\"]]\nnext\n[[/a]]",
            "<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a><a href=\"http://example.com/3\">next</a>",
        ),
        (
            "ctrl-i533-scored-nested-a-inner-scored-tail",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a_ href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\nplain",
            "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tailplain</p>",
        ),
        (
            "i534-live-witness-div-swallows-scored-a-note",
            "[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n@@@@ pre\n[[note]]\nbody\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]",
            "<div class=\"l2\"><p>body<br />\n[[/note]]<br />\npost</p></div>",
        ),
        (
            "i534-var-nested-scored-div-outer-unscored-swallows-a",
            "[[div_ class=\"l1\"]]\n[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n@@@@ pre\n[[note]]\nbody\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]\n[[/div]]",
            "<div class=\"l1\"><div class=\"l2\"><p>body<br />\n[[/note]]<br />\npost</p></div></div>",
        ),
        (
            "i534-var-div-swallows-scored-a-with-comment",
            "[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n  [!-- c --]\n@@@@ pre\n[[note]]\nbody\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]",
            "<div class=\"l2\"><p>body<br />\n[[/note]]<br />\npost</p></div>",
        ),
        (
            "i534-var-div-swallows-scored-a-multi-para",
            "[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n@@@@ pre\n[[note]]\npara1\n\npara2\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]",
            "<div class=\"l2\"><p>para1</p><p>para2<br />\n[[/note]]<br />\npost</p></div>",
        ),
        (
            "ctrl-i534-scored-div-swallows-scored-a",
            "[[div_ class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\n@@@@ pre\n[[note]]\nbody\n[[/note]]\npost @@@@\n[[/a]]\n[[/div]]",
            "<div class=\"l2\">body<br />\n[[/note]]<br />\npost</div>",
        ),
        (
            "ctrl-i534-unscored-div-normal-scored-a",
            "[[div class=\"l2\"]]\n[[a_ href=\"http://example.com/d\"]]\nbody\n[[/a]]\n[[/div]]",
            "<p>[[div class=&quot;l2&quot;]]<a href=\"http://example.com/d\">body</a>[[/div]]</p>",
        ),
    ];

    for (id, source, expected) in cases {
        assert_eq!(render(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr222_anchor_div_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "548-witness",
            "[[a_ href=\"http://example.com/1\"]]\nL1 [[a_ href=\"http://example.com/2\"]]\nL2 [[a href=\"http://example.com/3\"]]L3[[/a]] tail2\n[[/a]] tail1\n[[/a]]\n[[a_ href=\"http://example.com/4\"]]\nafter\n[[/a]]",
            "<a href=\"http://example.com/1\">L1</a> <a href=\"http://example.com/2\">L2</a> <a href=\"http://example.com/3\">L3</a> tail2 tail1<br />\n<a href=\"http://example.com/4\">after</a>",
        ),
        (
            "548-var-plain-after",
            "[[a_ href=\"http://example.com/1\"]]\nL1 [[a_ href=\"http://example.com/2\"]]\nL2 [[a href=\"http://example.com/3\"]]L3[[/a]] tail2\n[[/a]] tail1\n[[/a]]\nplain",
            "<p><a href=\"http://example.com/1\">L1</a> <a href=\"http://example.com/2\">L2</a> <a href=\"http://example.com/3\">L3</a> tail2 tail1<br />\n<br />\nplain</p>",
        ),
        (
            "548-ctrl-unscored-mid",
            "[[a_ href=\"http://example.com/1\"]]\nL1 [[a href=\"http://example.com/2\"]]\nL2 [[a href=\"http://example.com/3\"]]L3[[/a]] tail2\n[[/a]] tail1\n[[/a]]\nplain",
            "<p><a href=\"http://example.com/1\">L1</a> <a href=\"http://example.com/2\"><br />\nL2</a> <a href=\"http://example.com/3\">L3</a> tail2<br />\ntail1<br />\n<br />\nplain</p>",
        ),
        (
            "549-witness",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n\n[[/a]]\nplain",
            "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail</p><p><br />\nplain</p>",
        ),
        (
            "549-var-next-scored",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n\n[[/a]]\n[[a_ href=\"http://example.com/3\"]]\nnext\n[[/a]]",
            "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail</p><a href=\"http://example.com/3\">next</a>",
        ),
        (
            "549-ctrl-single-nl",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n[[/a]]\nplain",
            "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail<br />\n<br />\nplain</p>",
        ),
        (
            "550-witness",
            "[[a href=\"http://example.com/1\"]]\nouter [[a_ href=\"http://example.com/2\"]]\ninner\n[[/a]] tail\n[[/a]]",
            "<a href=\"http://example.com/1\"><br />\nouter</a> <a href=\"http://example.com/2\">inner<br /></a> tail",
        ),
        (
            "550-var-no-tail",
            "[[a href=\"http://example.com/1\"]]\nouter [[a_ href=\"http://example.com/2\"]]\ninner\n[[/a]]\n[[/a]]",
            "<a href=\"http://example.com/1\"><br />\nouter</a> <a href=\"http://example.com/2\">inner<br /></a>",
        ),
        (
            "550-ctrl-both-scored",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a_ href=\"http://example.com/2\"]]\ninner\n[[/a]] tail\n[[/a]]",
            "<a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">inner</a> tail",
        ),
        (
            "551-witness",
            "[[div_ class=\"ic\"]]\n    [!-- lead --]\n[[div_ class=\"ic1\"]]one[[/div]]\n  [!-- mid --]\n[[div_ class=\"ic2\"]]two[[/div]]\n[[/div]]",
            "<div class=\"ic\">[[div_ class=&quot;ic1&quot;]]one</div><div class=\"ic2\"></div>",
        ),
        (
            "551-var-unscored-outer",
            "[[div class=\"ic\"]]\n    [!-- lead --]\n[[div_ class=\"ic1\"]]one[[/div]]\n  [!-- mid --]\n[[div_ class=\"ic2\"]]two[[/div]]\n[[/div]]",
            "<div class=\"ic\"><p><br />\n[[div_ class=&quot;ic1&quot;]]one</p></div><div class=\"ic2\"></div>",
        ),
        (
            "551-ctrl-normal-nested",
            "[[div_ class=\"ic\"]]\n    [!-- lead --]\n[[div_ class=\"ic1\"]]\none\n[[/div]]\n  [!-- mid --]\n[[div_ class=\"ic2\"]]\ntwo\n[[/div]]\n[[/div]]",
            "<div class=\"ic\"><div class=\"ic1\">one</div><div class=\"ic2\">two</div></div>",
        ),
        (
            "552-witness",
            "[[a_ href=\"http://example.com/adj\"]]\nline2\n  [!-- f --][[/a]]",
            "<a href=\"http://example.com/adj\">line2</a>",
        ),
        (
            "552-var-multi-comment",
            "[[a_ href=\"http://example.com/adj\"]]\nline1\n  [!-- c1 --]\n  [!-- c2 --][[/a]]",
            "<a href=\"http://example.com/adj\">line1</a>",
        ),
        (
            "552-ctrl-text-before-comment",
            "[[a_ href=\"http://example.com/adj\"]]\nline1\nkeep [!-- f --][[/a]]",
            "<a href=\"http://example.com/adj\">line1<br />\nkeep</a>",
        ),
        (
            "554-witness",
            "[[div class=\"o2\"]]\n[[div_ class=\"i2\"]]\n[[a_ href=\"http://example.com/p2\"]]\npara3\n\npara4\n[[/a]]\n[[/div]]\n[[/div]]",
            "<div class=\"o2\"><p>[[div_ class=&quot;i2&quot;]]<a href=\"http://example.com/p2\">para3</a></p><p><a href=\"http://example.com/p2\">para4</a></p></div><br />\n[[/div]]",
        ),
        (
            "554-var-direct-unscored-div",
            "[[div class=\"o2\"]]\n[[a_ href=\"http://example.com/p2\"]]\npara3\n\npara4\n[[/a]]\n[[/div]]",
            "<p>[[div class=&quot;o2&quot;]]<a href=\"http://example.com/p2\">para3</a></p><p><a href=\"http://example.com/p2\">para4</a>[[/div]]</p>",
        ),
        (
            "554-ctrl-scored-div",
            "[[div_ class=\"o2\"]]\n[[a_ href=\"http://example.com/p2\"]]\npara3\n\npara4\n[[/a]]\n[[/div]]",
            "<p>[[div_ class=&quot;o2&quot;]]<a href=\"http://example.com/p2\">para3</a></p><p><a href=\"http://example.com/p2\">para4</a>[[/div]]</p>",
        ),
        (
            "555-witness",
            "[[DIV_ class=\"u1\"]]\n  [!-- uc --]\n[[A_ href=\"http://example.com/u1\"]]\nupper1 [[A href=\"http://example.com/u2\"]]in[[/a]] tail\n[[/a]]\n[[NoTe]]\nmixed note\n[[/note]]\n[[CoDe]]\nmixed code\n[[/code]]\n[[MaTh]]\nx+1\n[[/math]]\n[[/div]]",
            "<div class=\"u1\">mixed note<br />\n[[/note]]\n<div class=\"code\">\n<pre><code>mixed code</code></pre></div>\n<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x+1 \\end{equation}</div></div>",
        ),
        (
            "555-var-single-anchor",
            "[[div_ class=\"u1\"]]\n  [!-- uc --]\n[[a_ href=\"http://example.com/u1\"]]\nsingle\n[[/a]]\n[[note]]\nnote body\n[[/note]]\n[[/div]]",
            "<div class=\"u1\">note body<br />\n[[/note]]</div>",
        ),
        (
            "555-ctrl-no-comment",
            "[[div_ class=\"u1\"]]\n[[a_ href=\"http://example.com/u1\"]]\nupper1 [[a href=\"http://example.com/u2\"]]in[[/a]] tail\n[[/a]]\n[[note]]\nnote body\n[[/note]]\n[[/div]]",
            "<div class=\"u1\">note body<br />\n[[/note]]</div>",
        ),
    ];

    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn wikidot_refcorr225_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "561-witness",
            "[[a_ href=\"https://example.com/a1\"]]\nouter1\n[[a_ href=\"https://example.com/a2\"]]\ninner2\n[[/a]]\nouter-tail\n[[/a]]",
            "<a href=\"https://example.com/a1\">outer1</a><a href=\"https://example.com/a2\">inner2</a>outer-tail",
        ),
        (
            "561-var-blank-tail",
            "[[a_ href=\"https://example.com/a1\"]]\nouter1\n[[a_ href=\"https://example.com/a2\"]]\ninner2\n[[/a]]\n\nouter-tail\n[[/a]]",
            "<a href=\"https://example.com/a1\">outer1</a><a href=\"https://example.com/a2\">inner2</a>outer-tail",
        ),
        (
            "561-var-block-tail",
            "[[a_ href=\"https://example.com/a1\"]]\nouter1\n[[a_ href=\"https://example.com/a2\"]]\ninner2\n[[/a]]\n----\nouter-tail\n[[/a]]",
            "<a href=\"https://example.com/a1\">outer1</a><a href=\"https://example.com/a2\">inner2</a><hr>outer-tail",
        ),
        (
            "561-ctrl-unscored-inner",
            "[[a_ href=\"https://example.com/a1\"]]\nouter1\n[[a href=\"https://example.com/a2\"]]\ninner2\n[[/a]]\nouter-tail\n[[/a]]",
            "<p><a href=\"https://example.com/a1\">outer1<br /></a> <a href=\"https://example.com/a2\"><br />\ninner2</a>outer-tail<br />\n</p>",
        ),
        (
            "562-witness",
            "[[a_ href=\"https://example.com/a3\"]]\n+ Heading inside a_\n[[a href=\"https://example.com/a4\"]]nested unscored[[/a]]\n[[/a]]",
            "<h1 id=\"toc0\"><a href=\"https://example.com/a3\"><span>Heading inside a_</span></a></h1><p><a href=\"https://example.com/a3\"></a><a href=\"https://example.com/a4\">nested unscored</a></p>",
        ),
        (
            "562-var-h2-star",
            "[[a_ href=\"https://example.com/a3\"]]\n++* Sub Heading\n[[a href=\"https://example.com/a4\"]]nested unscored[[/a]]\n[[/a]]",
            "<h2><a href=\"https://example.com/a3\"><span>Sub Heading</span></a></h2><p><a href=\"https://example.com/a3\"></a><a href=\"https://example.com/a4\">nested unscored</a></p>",
        ),
        (
            "562-var-bq-nested-a",
            "[[a_ href=\"https://example.com/a3\"]]\n> Quoted line\n[[a href=\"https://example.com/a4\"]]nested unscored[[/a]]\n[[/a]]",
            "<a href=\"https://example.com/a3\"></a><blockquote><p>Quoted line</p></blockquote><p><a href=\"https://example.com/a4\">nested unscored</a></p>",
        ),
        (
            "562-ctrl-heading-only",
            "[[a_ href=\"https://example.com/a3\"]]\n+ Heading inside a_\n[[/a]]",
            "<h1 id=\"toc0\"><a href=\"https://example.com/a3\"><span>Heading inside a_</span></a></h1>",
        ),
        (
            "563-witness",
            "[[a_ href=\"#e2\"]][[/a]]\n[[a_ href=\"#e3\"]]   [[/a]]",
            "<a href=\"#e2\"></a><a href=\"#e3\"></a>",
        ),
        (
            "563-var-nonempty-lead-space",
            "[[a_ href=\"#e2\"]]foo[[/a]]\n[[a_ href=\"#e3\"]] bar[[/a]]",
            "<a href=\"#e2\">foo</a><a href=\"#e3\">bar</a>",
        ),
        (
            "563-var-three-chained",
            "[[a_ href=\"#e1\"]][[/a]]\n[[a_ href=\"#e2\"]]   [[/a]]\n[[a_ href=\"#e3\"]] tail[[/a]]",
            "<a href=\"#e1\"></a><a href=\"#e2\"></a><a href=\"#e3\">tail</a>",
        ),
        (
            "563-ctrl-same-line-space",
            "[[a_ href=\"#e2\"]]foo[[/a]][[a_ href=\"#e3\"]] bar[[/a]]",
            "<a href=\"#e2\">foo</a><a href=\"#e3\">bar</a>",
        ),
        (
            "564-witness",
            "[[div class=\"inner\"]]\n[[a_ href=\"https://example.com/ks3\"]]\n[[image https://example.com/ks2.png]]\n@@[[/a]] ---- ~~~~@@\n[[/a]]\n----\n[[/div]]",
            "<div class=\"inner\"><span style=\"white-space: pre-wrap;\">[[/a]]&#32;----&#32;~~~~</span><hr></div>",
        ),
        (
            "564-var-plain-text-hr",
            "[[div class=\"inner\"]]\n[[a_ href=\"https://example.com/ks3\"]]\n[[image https://example.com/ks2.png]]\nhello\n[[/a]]\n----\n[[/div]]",
            "<div class=\"inner\">hello<hr></div>",
        ),
        (
            "564-var-raw-no-hr",
            "[[div class=\"inner\"]]\n[[a_ href=\"https://example.com/ks3\"]]\n[[image https://example.com/ks2.png]]\n@@[[/a]] ---- ~~~~@@\n[[/a]]\n[[/div]]",
            "<div class=\"inner\"><p><span style=\"white-space: pre-wrap;\">[[/a]]&#32;----&#32;~~~~</span></p></div>",
        ),
        (
            "564-ctrl-no-swallow-hr",
            "[[div class=\"inner\"]]\n@@[[/a]] ---- ~~~~@@\n----\n[[/div]]",
            "<div class=\"inner\"><p><span style=\"white-space: pre-wrap;\">[[/a]]&#32;----&#32;~~~~</span></p><hr></div>",
        ),
    ];

    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn wikidot_refcorr228_parity() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases: &[(&str, &str, &str)] = &[
        (
            "569-witness-all-scored",
            "[[a_ href=\"#1\"]]\nL1\n[[a_ href=\"#2\"]]\nL2\n[[a_ href=\"#3\"]]\nL3\n[[/a]]\ntail2\n[[/a]]\ntail1\n[[/a]]",
            "<a href=\"#1\">L1</a><a href=\"#2\">L2</a><a href=\"#3\">L3</a>tail2tail1",
        ),
        (
            "569-witness-mixed-mid-scored",
            "[[a href=\"#1\"]]\nu-outer\n[[a_ href=\"#2\"]]\ns-mid\n[[a href=\"#3\"]]\nu-inner\n[[/a]]\ns-tail\n[[/a]]\nu-tail\n[[/a]]",
            "<p><a href=\"#1\"><br />\nu-outer</a><a href=\"#2\">s-mid<br /></a> <a href=\"#3\"><br />\nu-inner<br /></a><br />\ns-tailu-tail<br /></p>",
        ),
        (
            "569-var-4deep-all-scored",
            "[[a_ href=\"#1\"]]\nA\n[[a_ href=\"#2\"]]\nB\n[[a_ href=\"#3\"]]\nC\n[[a_ href=\"#4\"]]\nD\n[[/a]]\nt3\n[[/a]]\nt2\n[[/a]]\nt1\n[[/a]]",
            "<a href=\"#1\">A</a><a href=\"#2\">B</a><a href=\"#3\">C</a><a href=\"#4\">D</a>t3t2t1",
        ),
        (
            "570-witness",
            "[[a_ href=\"#1\"]]\nouter\n[[a href=\"#2\"]]\nmid\n[[a_ href=\"#3\"]]\ninner\n[[/a]]\nmid-tail\n[[/a]]\nouter-tail\n[[/a]]",
            "<a href=\"#1\">outer<br /></a> <a href=\"#2\"><br />\nmid</a><a href=\"#3\">inner</a>mid-tail<br />\n<br />\nouter-tail",
        ),
        (
            "570-var-with-following-line",
            "[[a_ href=\"#1\"]]\nouter\n[[a href=\"#2\"]]\nmid\n[[a_ href=\"#3\"]]\ninner\n[[/a]]\nmid-tail\n[[/a]]\nouter-tail\n[[/a]]\nnext",
            "<p><a href=\"#1\">outer<br /></a> <a href=\"#2\"><br />\nmid</a><a href=\"#3\">inner</a>mid-tail<br />\n<br />\nouter-tailnext</p>",
        ),
        (
            "572-witness",
            "[[a_ href=\"#h1\"]]\n+ Heading Before Scored Inner\n[[a_ href=\"#h2\"]]\ninner scored\n[[/a]]\ntail after inner\n[[/a]]",
            "<h1 id=\"toc0\"><a href=\"#h1\"><span>Heading Before Scored Inner</span></a></h1><a href=\"#h1\"></a><a href=\"#h2\">inner scored</a>tail after inner",
        ),
        (
            "572-var-h2-star",
            "[[a_ href=\"#h1\"]]\n++* Starred Before Scored Inner\n[[a_ href=\"#h2\"]]\ninner scored\n[[/a]]\n[[/a]]",
            "<h2><a href=\"#h1\"><span>Starred Before Scored Inner</span></a></h2><a href=\"#h1\"></a><a href=\"#h2\">inner scored</a>",
        ),
        (
            "572-ctrl-unscored-inner",
            "[[a_ href=\"#h1\"]]\n+ Heading Before Unscored\n[[a href=\"#h2\"]]inner unscored[[/a]]\n[[/a]]",
            "<h1 id=\"toc0\"><a href=\"#h1\"><span>Heading Before Unscored</span></a></h1><p><a href=\"#h1\"></a><a href=\"#h2\">inner unscored</a></p>",
        ),
        (
            "574-witness",
            "[[a_ href=\"#r1\"]]\n----\n[[a href=\"#r2\"]]after hr[[/a]]\n[[/a]]\n[[a_ href=\"#r3\"]]\n~~~~\n[[a_ href=\"#r4\"]]after clear[[/a]]\n[[/a]]",
            "<a href=\"#r1\"></a><hr><a href=\"#r2\">after hr</a><a href=\"#r3\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><a href=\"#r4\">after clear</a>",
        ),
        (
            "574-var-hr-before-scored",
            "[[a_ href=\"#r1\"]]\n----\n[[a_ href=\"#r2\"]]after hr scored[[/a]]\n[[/a]]",
            "<a href=\"#r1\"></a><hr><a href=\"#r2\">after hr scored</a>",
        ),
        (
            "574-var-clear-before-unscored",
            "[[a_ href=\"#r3\"]]\n~~~~\n[[a href=\"#r4\"]]after clear unscored[[/a]]\n[[/a]]",
            "<a href=\"#r3\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p><a href=\"#r4\">after clear unscored</a></p>",
        ),
        (
            "575-witness-clear-heading",
            "[[div class=\"sw1\"]]\n[[a_ href=\"#s1\"]]\n[[image https://example.com/a.png]]\ntext before clear\n[[/a]]\n~~~~\n[[/div]]\n[[div class=\"sw2\"]]\n[[a_ href=\"#s2\"]]\n[[image https://example.com/b.png]]\ntext before heading\n[[/a]]\n+ Heading After\n[[/div]]",
            "<div class=\"sw1\">text before clear<div style=\"clear:both; height: 0px; font-size: 1px\"></div></div>\n\n<div class=\"sw2\">text before heading<h1 id=\"toc0\"><span>Heading After</span></h1></div>",
        ),
        (
            "575-witness-code-math",
            "[[div class=\"sw3\"]]\n[[a_ href=\"#s3\"]]\n[[image https://example.com/c.png]]\n@@raw@@\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/div]]\n[[div class=\"sw4\"]]\n[[a_ href=\"#s4\"]]\n[[image https://example.com/d.png]]\n@@raw2@@\n[[/a]]\n[[math]]\ny = 2\n[[/math]]\n[[/div]]",
            "<div class=\"sw3\"><span style=\"white-space: pre-wrap;\">raw</span><div class=\"code\">\n<pre><code>x = 1</code></pre></div></div>\n\n<div class=\"sw4\"><span style=\"white-space: pre-wrap;\">raw2</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 2 \\end{equation}</div></div>",
        ),
        (
            "575-var-raw-before-clear-hr",
            "[[div class=\"ks-in\"]]\n[[a_ href=\"#k3\"]]\n[[=image https://example.com/k.png]]\n@@[[/a]]@@\n[[/a]]\n~~~~\n----\n[[/div]]",
            "<div class=\"ks-in\"><span style=\"white-space: pre-wrap;\">[[/a]]</span><div style=\"clear:both; height: 0px; font-size: 1px\"></div><hr></div>",
        ),
        (
            "575-ctrl-no-block-after",
            "[[div class=\"sw5\"]]\n[[a_ href=\"#s5\"]]\n[[image https://example.com/e.png]]\nplain inside div\n[[/a]]\n[[/div]]",
            "<div class=\"sw5\"><p>plain inside div</p></div>",
        ),
        (
            "578-witness",
            "[[a_ href=\"#mp1\"]]\npara1\n\n[[a_ href=\"#mp2\"]]\npara2\n[[/a]]\n\n+ Heading In Tail\n[[/a]]\nafter all",
            "<a href=\"#mp1\">para1</a><a href=\"#mp2\">para2</a><h1 id=\"toc0\"><span>Heading In Tail</span></h1>\nafter all",
        ),
        (
            "578-var-hr-in-tail",
            "[[a_ href=\"#mp1\"]]\npara1\n\n[[a_ href=\"#mp2\"]]\npara2\n[[/a]]\n\n----\n[[/a]]\nafter hr",
            "<a href=\"#mp1\">para1</a><a href=\"#mp2\">para2</a><hr>after hr",
        ),
        (
            "578-var-clear-in-tail",
            "[[a_ href=\"#mp1\"]]\npara1\n\n[[a_ href=\"#mp2\"]]\npara2\n[[/a]]\n\n~~~~\n[[/a]]\nafter clear",
            "<a href=\"#mp1\">para1</a><a href=\"#mp2\">para2</a><div style=\"clear:both; height: 0px; font-size: 1px\"></div>after clear",
        ),
        (
            "580-witness",
            "[[note]]\n[[a_ href=\"#k1\"]]\nouter\n[[a_ href=\"#k2\"]]\ninner\n[[/a]]\ntail\n[[/a]]\n[[/note]]",
            "<p>[[note]]<a href=\"#k1\">outer</a><a href=\"#k2\">inner</a>tail[[/note]]</p>",
        ),
        (
            "580-ctrl-valid-note",
            "[[note]]\nintro\n[[a_ href=\"#k1\"]]\nouter\n[[a_ href=\"#k2\"]]\ninner\n[[/a]]\ntail\n[[/a]]\n[[/note]]",
            "<div class=\"wiki-note\"><p>intro<a href=\"#k1\">outer</a><a href=\"#k2\">inner</a>tail</p></div>",
        ),
    ];

    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn wikidot_refcorr231_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "594-witness-heading",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n+ Heading\n[[/a]]",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><h1 id=\"toc0\"><span>Heading</span></h1>",
        ),
        (
            "594-witness-horiz",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n----\nTail\n[[/a]]",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><hr><p>Tail<br />\n</p>",
        ),
        (
            "594-var-clearfloat",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n~~~~\nTail\n[[/a]]",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>Tail<br />\n</p>",
        ),
        (
            "594-var-heading-after-line",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n+ Heading\n[[/a]]\nAfter",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><h1 id=\"toc0\"><span>Heading</span></h1><p><br />\nAfter</p>",
        ),
        (
            "594-var-blockquote",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n> Quote\n[[/a]]",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><blockquote><p>Quote</p></blockquote>",
        ),
        (
            "594-var-h2-notoc",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n++* NoToc\n[[/a]]",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><h2><span>NoToc</span></h2>",
        ),
        (
            "594-ctrl-plain-tail",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\nPlain tail\n[[/a]]",
            "<p><a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a>Plain tail<br />\n</p>",
        ),
        (
            "595-witness-clearfloat",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n~~~~\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><div style=\"clear:both; height: 0px; font-size: 1px\"></div></div>",
        ),
        (
            "595-witness-heading",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n+ H\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><h1 id=\"toc0\"><span>H</span></h1></div>",
        ),
        (
            "595-witness-horiz",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n----\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><hr></div>",
        ),
        (
            "595-var-heading-notoc",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n+* H\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><h1><span>H</span></h1></div>",
        ),
        (
            "595-var-code",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><div class=\"code\">\n<pre><code>x = 1</code></pre></div></div>",
        ),
        (
            "595-var-math",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[math]]\ny = 2\n[[/math]]\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 2 \\end{equation}</div></div>",
        ),
        (
            "595-ctrl-unscored-a",
            "[[div]]\nBefore\n[[a href=\"#x\"]]\nLink\n[[/a]]\n~~~~\n[[/div]]",
            "<div><p>Before<br />\n<a href=\"#x\"><br />\nLink<br /></a></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div></div>",
        ),
    ];

    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn wikidot_refcorr233_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "589-var-lower",
            "[[ul_]]**a[[/ul]]\n* b**\n[[ol_]]^^c[[/ol]]\n# d^^",
            "<ul>\n<li style=\"list-style: none\"><strong>a</strong></li>\n</ul><ul>\n<li><strong>b</strong></li>\n</ul><ol>\n<li style=\"list-style: none\"><sup>c</sup></li>\n</ol><ol>\n<li><sup>d</sup></li>\n</ol>",
        ),
        (
            "600-witness-note",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[note]]\nN\n[[/note]]\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><div class=\"wiki-note\"><p>N</p></div></div>",
        ),
        (
            "600-witness-div-scored",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[div_]]\nD\n[[/div]]\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><div>D</div></div>",
        ),
        (
            "600-witness-toc",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[toc]]\n[[/div]]\n+ H1",
            "<div>Before<a href=\"#x\">Link</a><table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">H1</a></div></div></div></td></tr></table></div><h1 id=\"toc0\"><span>H1</span></h1>",
        ),
        (
            "600-ctrl-html",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[html]]\n<p>hi</p>\n[[/html]]\n[[/div]]",
            "<div><p>Before<a href=\"#x\">Link</a><iframe src=\"/some-page/html/99942e96c7967d45f878e4a00f0b1a5f8598e85a-745138217514769860\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe></p></div>",
        ),
        (
            "601-witness",
            "[[a_ href=\"#1\"]]\nL1\n[[a href=\"#2\"]]\nL2\n[[a_ href=\"#3\"]]\nL3\n[[/a]]\n+ Heading after 3-deep\n[[/a]]\n----\nTail\n[[/a]]",
            "<a href=\"#1\">L1<br /></a> <a href=\"#2\"><br />\nL2</a><a href=\"#3\">L3</a><h1 id=\"toc0\"><span>Heading after 3-deep</span></h1><hr>Tail",
        ),
        (
            "601-var-horiz-inter",
            "[[a_ href=\"#1\"]]\nL1\n[[a href=\"#2\"]]\nL2\n[[a_ href=\"#3\"]]\nL3\n[[/a]]\n----\n[[/a]]\nTail\n[[/a]]",
            "<a href=\"#1\">L1<br /></a> <a href=\"#2\"><br />\nL2</a><a href=\"#3\">L3</a><hr><br />\nTail",
        ),
        (
            "602-witness",
            "[[a href=\"#1\"]]\nUnscored outer\n[[a_ href=\"#2\"]]\nScored inner\n[[/a]]\n+ Heading after scored inner\n[[/a]]\nAfter all",
            "<p><a href=\"#1\"><br />\nUnscored outer</a><a href=\"#2\">Scored inner<br /></a></p><h1 id=\"toc0\"><span>Heading after scored inner</span></h1>\nAfter all",
        ),
        (
            "602-var-horiz",
            "[[a href=\"#1\"]]\nUnscored outer\n[[a_ href=\"#2\"]]\nScored inner\n[[/a]]\n----\n[[/a]]\nAfter all",
            "<p><a href=\"#1\"><br />\nUnscored outer</a><a href=\"#2\">Scored inner<br /></a></p><hr>After all",
        ),
        (
            "603-witness",
            "[[a href=\"#1\"]]\nUnscored outer\n[[a href=\"#2\"]]\nUnscored inner\n[[/a]]\n+ Heading after unscored inner\n----\n[[/a]]\nAfter all",
            "<p><a href=\"#1\"><br />\nUnscored outer<br /></a> <a href=\"#2\"><br />\nUnscored inner<br /></a></p><h1 id=\"toc0\"><span>Heading after unscored inner</span></h1><hr><p><br />\nAfter all</p>",
        ),
        (
            "603-var-clearfloat",
            "[[a href=\"#1\"]]\nUnscored outer\n[[a href=\"#2\"]]\nUnscored inner\n[[/a]]\n~~~~\n[[/a]]\nAfter all",
            "<p><a href=\"#1\"><br />\nUnscored outer<br /></a> <a href=\"#2\"><br />\nUnscored inner<br /></a></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p><br />\nAfter all</p>",
        ),
        (
            "604-witness",
            "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n----\n[[/a]]",
            "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><hr>",
        ),
        (
            "605-witness-horiz",
            "[[a_ href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n+ H\n[[/a]]\n----",
            "<a href=\"#1\">Outer<br /></a> <a href=\"#2\"><br />\nInner</a><h1 id=\"toc0\"><span>H</span></h1><hr>",
        ),
        (
            "605-witness-heading",
            "[[a_ href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n+ H\n[[/a]]\n+ H2",
            "<a href=\"#1\">Outer<br /></a> <a href=\"#2\"><br />\nInner</a><h1 id=\"toc0\"><span>H</span></h1><h1 id=\"toc1\"><span>H2</span></h1>",
        ),
        (
            "606-witness-code-math",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/a]]\nAfter code\n\n[[a_ href=\"#outer2\"]]\nOuter2\n[[a href=\"#mid2\"]]\nMid2\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><div class=\"code\">\n<pre><code>x = 1</code></pre></div><br />\n<br />\nAfter code<a href=\"#outer2\">Outer2<br /></a> <a href=\"#mid2\"><br />\nMid2</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p><br />\nAfter math</p>",
        ),
        (
            "606-witness-html",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n[[html]]\n<em>hi</em>\n[[/html]]\n[[/a]]\nAfter html",
            "<p><a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><iframe src=\"/some-page/html/08d17fbbfdaf45eaba029df564bbff8fa41f9eb9-1140561923066980029\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe><br />\n<br />\nAfter html</p>",
        ),
    ];

    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn wikidot_refcorr236_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc236_01_612_3deep_unscored_h1_hr",
            "[[a href=\"#1\"]]\nL1\n[[a_ href=\"#2\"]]\nL2\n[[a href=\"#3\"]]\nL3\n[[/a]]\n+ H1\n[[/a]]\n----\nTail\n[[/a]]",
            "<p><a href=\"#1\"><br />\nL1</a><a href=\"#2\">L2<br /></a> <a href=\"#3\"><br />\nL3<br /></a></p><h1 id=\"toc0\"><span>H1</span></h1><hr><p>Tail<br />\n</p>",
        ),
        (
            "rc236_02_612_3deep_scored_h1_hr",
            "[[a_ href=\"#1\"]]\nL1\n[[a_ href=\"#2\"]]\nL2\n[[a href=\"#3\"]]\nL3\n[[/a]]\n+ H1\n[[/a]]\n----\nTail\n[[/a]]",
            "<a href=\"#1\">L1</a><a href=\"#2\">L2<br /></a> <a href=\"#3\"><br />\nL3</a><h1 id=\"toc0\"><span>H1</span></h1><hr><p>Tail<br />\n</p>",
        ),
        (
            "rc236_03_612_3deep_h2_quote",
            "[[a href=\"#1\"]]\nL1\n[[a_ href=\"#2\"]]\nL2\n[[a href=\"#3\"]]\nL3\n[[/a]]\n++ H2\n[[/a]]\n> Quote\nTail\n[[/a]]",
            "<p><a href=\"#1\"><br />\nL1</a><a href=\"#2\">L2<br /></a> <a href=\"#3\"><br />\nL3<br /></a></p><h2 id=\"toc0\"><span>H2</span></h2><blockquote><p>Quote</p></blockquote><p>Tail<br />\n</p>",
        ),
        (
            "rc236_04_613_unscored_scored_code",
            "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/a]]\nAfter code",
            "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><div class=\"code\">\n<pre><code>x = 1</code></pre></div>\nAfter code",
        ),
        (
            "rc236_05_613_unscored_scored_math",
            "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
            "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div>After math",
        ),
        (
            "rc236_06_613_unscored_scored_html",
            "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[html]]\n<b>h</b>\n[[/html]]\n[[/a]]\nAfter html",
            "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><p><iframe src=\"/some-page/html/8d4b6f861ffd996b8cdb0f623f7c4f9aeff25190-560131560476368607\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe>After html</p>",
        ),
        (
            "rc236_07_613_unscored_scored_note",
            "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[note]]\nNote body\n[[/note]]\n[[/a]]\nAfter note",
            "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><div class=\"wiki-note\"><p>Note body</p></div>\nAfter note",
        ),
        (
            "rc236_08_613_unscored_scored_div_",
            "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[div_]]\nDiv body\n[[/div]]\n[[/a]]\nAfter div",
            "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><div>Div body</div>\nAfter div",
        ),
        (
            "rc236_09_614_unscored_unscored_math_tail",
            "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
            "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p><br />\nAfter math</p>",
        ),
        (
            "rc236_10_614_unscored_unscored_math_blank",
            "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\n\nAfter blank",
            "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p>After blank</p>",
        ),
        (
            "rc236_11_615_scored_unscored_toc",
            "[[a_ href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[toc]]\n[[/a]]\n+ Real H",
            "<a href=\"#1\">Outer<br /></a> <a href=\"#2\"><br />\nInner</a><table style=\"margin:0; padding:0\"><tr><td style=\"margin:0; padding:0\"><div id=\"toc\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">Real H</a></div></div></div></td></tr></table><h1 id=\"toc0\"><span>Real H</span></h1>",
        ),
        (
            "rc236_12_615_scored_unscored_fltoc",
            "[[a_ href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[f<toc]]\n[[/a]]\n+ Real H",
            "<a href=\"#1\">Outer<br /></a> <a href=\"#2\"><br />\nInner</a><div id=\"toc\" class=\"floatleft\"><div id=\"toc-action-bar\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.foldToc(event)\">Fold</a><a style=\"display: none\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.unfoldToc(event)\">Unfold</a></div><div class=\"title\">Table of Contents</div><div id=\"toc-list\"><div style=\"margin-left: 1em;\"><a href=\"#toc0\">Real H</a></div></div></div><h1 id=\"toc0\"><span>Real H</span></h1>",
        ),
        (
            "rc236_13_619_scored_h1_unscored_code",
            "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/a]]\nAfter",
            "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><div class=\"code\">\n<pre><code>x = 1</code></pre></div><br />\n<br />\nAfter",
        ),
        (
            "rc236_14_619_scored_h1_unscored_math",
            "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n[[math]]\nx = 1\n[[/math]]\n[[/a]]\nAfter",
            "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x = 1 \\end{equation}</div><p><br />\nAfter</p>",
        ),
        (
            "rc236_15_620_div_scored_anchor_inner_div",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[div class=\"inner\"]]\nInner unscored\n[[/div]]\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><div class=\"inner\"><p>Inner unscored</p></div></div>",
        ),
        (
            "rc236_16_620_div_scored_anchor_blockquote",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n> Quote inside div\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><blockquote><p>Quote inside div</p></blockquote></div>",
        ),
        (
            "rc236_17_621_unscored_h1_before_hr",
            "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n+ H\n[[/a]]\n----",
            "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><h1 id=\"toc0\"><span>H</span></h1><hr>",
        ),
        (
            "rc236_18_621_unscored_h1_before_text",
            "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n+ H\n[[/a]]\nPlain text",
            "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><h1 id=\"toc0\"><span>H</span></h1><p><br />\nPlain text</p>",
        ),
    ];

    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn nested_anchor_unclosed_and_sibling_scored_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc268_13_scored_outer_sibling_scored_wraps_p",
            "[[a_ href=\"#1\"]]Out [[a href=\"#2\"]]In1[[/a]] [[a_ href=\"#3\"]]In2[[/a]]\n[[/a]]",
            "<p><a href=\"#1\">Out</a> <a href=\"#2\">In1</a> <a href=\"#3\">In2</a></p>",
        ),
        (
            "rc268_15_unscored_outer_sibling_scored_wraps_p",
            "[[a href=\"#1\"]]One[[a href=\"#2\"]]Two[[/a]][[a_ href=\"#3\"]]Three[[/a]][[/a]]",
            "<p><a href=\"#1\">One</a><a href=\"#2\">Two</a><a href=\"#3\">Three</a></p>",
        ),
        (
            "rc268_18_scored_outer_scored_inner_unscored_sibling_bare",
            "[[a_ href=\"#1\"]]Out [[a_ href=\"#2\"]]In1[[/a]] Mid [[a href=\"#3\"]]In2[[/a]]\n[[/a]]",
            "<a href=\"#1\">Out</a> <a href=\"#2\">In1</a> Mid <a href=\"#3\">In2</a>",
        ),
        (
            "rc270_01_unclosed_inners_keep_sibling_closed",
            "[[a href=\"https://x.test/1\"]]Out [[a href=\"https://x.test/2\"]]U1 [[a href=\"https://x.test/3\"]]U2 [[a href=\"https://x.test/4\"]]C1[[/a]] Mid [[a href=\"https://x.test/5\"]]C2[[/a]] End[[/a]]",
            "<p><a href=\"https://x.test/1\">Out</a> <a href=\"https://x.test/2\">U1 [[a href=&quot;</a><a href=\"https://x.test/3\">https://x.test/3</a>&quot;]]U2 [[a href=&quot;<a href=\"https://x.test/4\">https://x.test/4</a>&quot;]]C1 Mid <a href=\"https://x.test/5\">C2</a> End</p>",
        ),
        (
            "rc270_11_list_sibling_scored_keeps_next_item",
            "# [[a_ href=\"#1\"]]Out [[a href=\"#2\"]]In1[[/a]] [[a_ href=\"#3\"]]In2[[/a]][[/a]]\n# Next",
            "<ol>\n<li><a href=\"#1\">Out</a> <a href=\"#2\">In1</a> <a href=\"#3\">In2</a></li>\n<li>Next</li>\n</ol>",
        ),
        (
            "rc271_01_consecutive_outer_unclosed_no_steal",
            "[[a href=\"https://x.test/1\"]]A [[a href=\"https://x.test/2\"]]U1 [[a href=\"https://x.test/3\"]]C1[[/a]] E1[[/a]] [[a href=\"https://x.test/4\"]]B [[a href=\"https://x.test/5\"]]U2 [[a href=\"https://x.test/6\"]]C2[[/a]] E2[[/a]]",
            "<p><a href=\"https://x.test/1\">A</a> <a href=\"https://x.test/2\">U1 [[a href=&quot;</a><a href=\"https://x.test/3\">https://x.test/3</a>&quot;]]C1 E1 <a href=\"https://x.test/4\">B</a> <a href=\"https://x.test/5\">U2 [[a href=&quot;</a><a href=\"https://x.test/6\">https://x.test/6</a>&quot;]]C2 E2</p>",
        ),
        (
            "rc271_16_sibling_scored_preserves_underscore_break",
            "[[a_ href=\"#1\"]]Out [[a href=\"#2\"]]In1[[/a]] [[a_ href=\"#3\"]]In2[[/a]] _\n[[/a]]\nNext",
            "<p><a href=\"#1\">Out</a> <a href=\"#2\">In1</a> <a href=\"#3\">In2</a><br />\n<br />\nNext</p>",
        ),
        (
            "rc302_05_list_split_scored_anchor_post_br",
            "# x\n[[a_ href=\"#1\"]]\n[[a href=\"#2\"]]lnk[[/a]]\nbar\n[[/a]]\nafter",
            "<ol>\n<li>x<a href=\"#1\"></a><a href=\"#2\">lnk</a>bar</li>\n</ol><p><br />\nafter</p>",
        ),
        (
            "rc302_09_unscored_outer_unsplit_scored_inner_eof",
            "[[a href=\"https://x.test\"]]u\n[[a_ href=\"https://x.test\"]]\n[[a href=\"https://x.test\"]]lnk[[/a]]\na\n[[/a]]",
            "<a href=\"https://x.test\">u</a><a href=\"https://x.test\">[[a href=&quot;</a><a href=\"https://x.test\">https://x.test</a>&quot;]]lnk<br />\na",
        ),
        (
            "rc302_12_unscored_outer_scored_inner_multiline_tail",
            "[[a href=\"#1\"]]u\n[[a_ href=\"#2\"]]\nlnk[[/a]]\na\n[[/a]]",
            "<a href=\"#1\">u</a><a href=\"#2\">lnk</a><br />\na",
        ),
        (
            "rc303_05_scored_outer_bq_inner_anchor",
            "[[a_ href=\"#1\"]]\n> [[a href=\"#2\"]]lnk[[/a]]\n[[/a]]",
            "<a href=\"#1\"></a><blockquote><a href=\"#2\">lnk</a></blockquote>",
        ),
        (
            "rc303_11_unscored_outer_scored_inner_distant_close",
            "[[a href=\"#1\"]]u [[a_ href=\"#2\"]]s[[/a]]\n\npara\n\n[[/a]]",
            "<p><a href=\"#1\">u</a> <a href=\"#2\">s</a></p>\npara",
        ),
        (
            "rc303_14_unscored_outer_scored_inner_missing_close",
            "[[a href=\"https://x.test\"]]u [[a_ href=\"https://x.test\"]]s[[/a]]\n\npara",
            "<p><a href=\"https://x.test\">u [[a_ href=&quot;</a><a href=\"https://x.test\">https://x.test</a>&quot;]]s</p><p>para</p>",
        ),
        (
            "rc252_07_nested_anchor_inline_tail_before_align",
            "[[a_ href=\"#o\"]]outer [[a href=\"#i\"]]inner[[/a]] tail[[/a]]\n[[=]]\ncentered\n[[/=]]",
            "<p><a href=\"#o\">outer</a> <a href=\"#i\">inner</a> tail<br />\n</p><div style=\"text-align: center;\"><p>centered</p></div>",
        ),
        (
            "rc259_05_demoted_div_scored_anchor_before_explicit_list",
            "[[div]]\n[[a_ href=\"#x\"]]x[[/a]]\n\n[[ul]][[li]]item[[/li]][[/ul]]\n[[/div]]",
            "<p>[[div]]<a href=\"#x\">x</a></p><ul>\n<li>item</li>\n</ul>\n[[/div]]",
        ),
        (
            "rc259_08_invalid_table_cell_before_scored_ul",
            "[[table]][[row]][[cell]]\n[[ul_]][[li]]A[[/li]][[/ul]]\n[[/cell]][[/row]]",
            "<p>[[table]][[row]][[cell]]</p><ul>\n<li>A</li>\n</ul>\n[[/cell]][[/row]]",
        ),
        (
            "rc270_07_sibling_scored_anchor_native_list",
            "[[a_ href=\"#1\"]]Out [[a href=\"#2\"]]In1[[/a]] [[a_ href=\"#3\"]]In2[[/a]]\n* Item1\n* Item2\n[[/a]]",
            "<p><a href=\"#1\">Out</a> <a href=\"#2\">In1</a> <a href=\"#3\">In2</a>* Item1</p><ul>\n<li>Item2</li>\n</ul>",
        ),
        (
            "rc274_08_scored_anchor_wrapping_scored_ul_blank",
            "[[a_ href=\"#1\"]]\n[[ul_]][[li]]a[[/li]]\n\ntail[[/ul]]\n[[/a]]",
            "<a href=\"#1\"></a><ul>\n<li>atail</li>\n</ul>",
        ),
        (
            "rc278_13_unscored_anchor_wrapping_scored_ol",
            "[[a href=\"#1\"]]\n[[ol_]][[li]]a[[/li]]\ntail[[/ol]]\n[[/a]]",
            "<p><a href=\"#1\"></a></p><ol>\n<li>atail</li>\n</ol>",
        ),
        (
            "rc302_02_scored_anchor_before_demoted_div",
            "[[a_ href=\"#1\"]]\nfoo\n[[/a]]\n[[div]]\n[[a_ href=\"#1\"]]\nbar\n[[a_ href=\"#1\"]]baz[[/a]]\n[[/a]]\n[[/div]]",
            "<p><a href=\"#1\">foo</a>[[div]]<a href=\"#1\">bar</a><a href=\"#1\">baz</a>[[/div]]</p>",
        ),
        (
            "rc307_10_scored_anchor_blank_comment_lead_space",
            "foo\n\n[[a_ href=\"#1\"]]\n[!-- c --] x\n[[/a]]",
            "foo<a href=\"#1\">x</a>",
        ),
        (
            "rc303_06_continued_demoted_div_with_scored_anchor",
            "foo\\\n[[div]]\n[[a_ href=\"#1\"]]bar[[/a]]\n[[/div]]",
            "<p>foo[[div]]<a href=\"#1\">bar</a>[[/div]]</p>",
        ),
        (
            "rc303_07_outer_div_continued_demoted_div_with_scored_anchor",
            "[[div]]\nfoo\\\n[[div]]\n[[a_ href=\"#1\"]]bar[[/a]]\n[[/div]]",
            "<div><p>foo[[div]]<a href=\"#1\">bar</a></p></div>",
        ),
        (
            "rc308_03_scored_anchor_nested_unscored_leading_space",
            "foo[[a_ href=\"#1\"]] [[a href=\"#2\"]]lk[[/a]][[/a]]",
            "<p>foo<a href=\"#1\"></a><a href=\"#2\">lk</a></p>",
        ),
        (
            "rc308_12_scored_anchor_same_line_leading_space",
            "foo[[a_ href=\"#1\"]] x[[/a]]",
            "foo<a href=\"#1\">x</a>",
        ),
        (
            "rc308_14_scored_anchor_same_line_leading_tab",
            "foo[[a_ href=\"#1\"]]\tx[[/a]]",
            "foo<a href=\"#1\">x</a>",
        ),
        (
            "rc309_11_unscored_anchor_nested_scored_inline_tail_before_blank",
            "[[a href=\"#1\"]]\n[[a_ href=\"#2\"]]in[[/a]]\ntail\n[[/a]]\n\nbar",
            "<p><a href=\"#1\"></a><a href=\"#2\">in</a><br />\ntailbar</p>",
        ),
        (
            "rc312_11_scored_anchor_hr_mid_clearfloat_after",
            "before\n[[a_ href=\"https://example.com\"]]\n----\nmid\n~~~~\n[[/a]]\n\nafter",
            "before<a href=\"https://example.com\"></a><hr><p>mid</p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>after",
        ),
        (
            "rc312_12_scored_anchor_hr_mid_joins_after",
            "before\n[[a_ href=\"https://example.com\"]]\n----\nmid\n[[/a]]\n\nafter",
            "before<a href=\"https://example.com\"></a><hr><p>midafter</p>",
        ),
        (
            "rc312_13_scored_anchor_clearfloat_mid_hr_after",
            "before\n[[a_ href=\"https://example.com\"]]\n~~~~\nmid\n----\n[[/a]]\n\nafter",
            "before<a href=\"https://example.com\"></a><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>mid</p><hr>after",
        ),
        (
            "rc312_14_scored_anchor_start_hr_mid_clearfloat_after",
            "[[a_ href=\"https://example.com\"]]\n----\nmid\n~~~~\n[[/a]]\n\nafter",
            "<a href=\"https://example.com\"></a><hr><p>mid</p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>after",
        ),
        (
            "rc312_15_scored_anchor_line_start_blockquote_after",
            "before\n[[a_ href=\"https://example.com\"]]\n> quoted\n[[/a]]\n\nafter",
            "before<a href=\"https://example.com\"></a><blockquote><p>quoted</p></blockquote>\nafter",
        ),
    ];
    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn deferred_outer_anchor_list_blockquote_and_sibling_scored_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc325_11_unscored_outer_list_scored_inner_bare",
            "[[a href=\"#a1\"]]\n* item1\n* [[a_ href=\"#k\"]]sa[[/a]] tail\n[[/a]]",
            "<a href=\"#a1\"><br />\n* item1<br />\n*</a> <a href=\"#k\">sa</a> tail",
        ),
        (
            "rc325_12_unscored_outer_list_unscored_inner_dup_prefix",
            "[[a href=\"#a1\"]]\n# item1\n# [[a href=\"#k\"]]ua[[/a]] tail\n[[/a]]",
            "<p><a href=\"#a1\"></a></p><ol>\n<li><a href=\"#a1\">item1</a></li>\n<li><a href=\"#a1\"></a><a href=\"#a1\"></a><a href=\"#k\">ua</a> tail</li>\n</ol>",
        ),
        (
            "rc326_01_unscored_outer_list_deep_scored_inner_bare",
            "[[a href=\"#a1\"]]\n# item1\n# [[a href=\"#k1\"]]k1 [[a_ href=\"#k2\"]]k2[[/a]][[/a]] tail\n[[/a]]",
            "<a href=\"#a1\"><br />\n# item1<br />\n#</a> <a href=\"#k1\">k1</a> <a href=\"#k2\">k2</a> tail",
        ),
        (
            "rc326_14_unscored_outer_single_bq_scored_inner_dup_prefix",
            "[[a href=\"#a0\"]]\n> [[a_ href=\"#k\"]]sa[[/a]]\n[[/a]]",
            "<p><a href=\"#a0\"></a></p><blockquote><a href=\"#a0\"></a><a href=\"#a0\"></a><a href=\"#k\">sa</a></blockquote>",
        ),
        (
            "rc327_01_deferred_outer_list_sibling_scored_collapses_next_item",
            "[[a href=\"#a0\"]]\n* [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n* a _\nb\n[[/a]]",
            "<p><a href=\"#a0\"></a></p><ul>\n<li><a href=\"#a0\"></a><a href=\"#a0\"></a><a href=\"#u\">ua</a> <a href=\"#k\">sa</a>* a<br />\nb</li>\n</ul>",
        ),
        (
            "rc327_04_deferred_outer_deflist_sibling_scored_collapses_next_item",
            "[[a href=\"#a0\"]]\n: t1 : [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n: t2 : d2\n[[/a]]",
            "<a href=\"#a0\"><br /></a><dl>\n<dt>t1</dt>\n<dd><a href=\"#u\">ua</a> <a href=\"#k\">sa</a>: t2 : d2</dd>\n</dl>\n",
        ),
        (
            "rc327_08_scored_outer_list_sibling_scored_collapses_nl",
            "[[a_ href=\"#a0\"]]\n* [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n* item2\n[[/a]]",
            "<p><a href=\"#a0\">*</a> <a href=\"#u\">ua</a> <a href=\"#k\">sa</a>* item2<br /></p>",
        ),
        (
            "rc327_10_unscored_outer_list_two_scored_siblings_bare",
            "[[a href=\"#a0\"]]\n* [[a_ href=\"#u\"]]s1[[/a]] [[a_ href=\"#k\"]]s2[[/a]]\n* item2\n[[/a]]",
            "<a href=\"#a0\"><br />\n*</a> <a href=\"#u\">s1</a> <a href=\"#k\">s2</a>* item2",
        ),
        (
            "rc327_14_deferred_outer_list_sibling_scored_preserves_third_item",
            "[[a href=\"#a0\"]]\n* [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n* item2\n* item3\n[[/a]]",
            "<p><a href=\"#a0\"></a></p><ul>\n<li><a href=\"#a0\"></a><a href=\"#a0\"></a><a href=\"#u\">ua</a> <a href=\"#k\">sa</a>* item2</li>\n<li>item3</li>\n</ul>",
        ),
    ];
    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn nested_anchor_table_blockquote_list_deflist_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc328_16_unscored_outer_bq_scored_inner_nested_bq",
            "[[a]]p1\n\n> [[a_ href=\"#y\"]]lk_[[/a]]\n>> ^^sup^^[[/a]]",
            "<p><a href=\"\">p1</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"#y\">lk_</a><blockquote><sup>sup</sup></blockquote></blockquote>",
        ),
        (
            "rc328_18_unscored_outer_bq_scored_inner_cont_line",
            "[[a]]p1\n\n> [[a_]]x[[/a]]\n> q2[[/a]]",
            "<p><a href=\"\">p1</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"\">x</a><br />\nq2</blockquote>",
        ),
        (
            "rc330_08_scored_outer_dissolved_tabview_inner_anchor_no_br",
            "[[a_]][[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[/tabview]]\n\ntrail[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br /></a> <a href=\"#a\">lk</a>[[/tab]]<br />\n[[/tabview]]</p><p>trail</p>",
        ),
        (
            "rc330_10_scored_outer_table_inner_anchor_trail_para",
            "[[a_]][[table]][[row]][[cell]][[a href=\"#a\"]]lk[[/a]][[/cell]][[/row]][[/table]]\n\ntrail[[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td><a href=\"#a\">lk</a></td>\n</tr>\n</table><p>trail</p>",
        ),
        (
            "rc330_13_unscored_outer_table_inner_anchor_bare_before_dl",
            "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[[a]]x\n: k : v\n[[/a]]\npost[[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><a href=\"\"></a><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<p><br />\npost</p>",
        ),
        (
            "rc332_09_scored_outer_deflist_sibling_glued_in_dd",
            "[[a_]][[a]]pre\n: k : v\n[[/a]]\n\n[[a_]]sib[[/a]][[/a]]",
            "<a href=\"\"></a><a href=\"\">pre<br /></a><dl>\n<dt>k</dt>\n<dd>v<a href=\"\">sib</a></dd>\n</dl>\n",
        ),
        (
            "rc332_12_scored_outer_nested_unscored_blank_native_list",
            "[[a_]][[a]]x[[/a]]\n\n* a\n# [[span_]]sp_[[/span]][[/a]]",
            "<p><a href=\"\"></a><a href=\"\">x</a>* a</p><ol>\n<li><span>sp_</span></li>\n</ol>",
        ),
    ];
    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn wikidot_scored_anchor_heading_void_block_and_footnoteblock() {
    let render = |input: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokens = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    let cases = &[
        (
            "scored_anchor_heading_hr_in_div",
            "[[div]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n[[/div]]\n\nend",
            "<div>line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr></div><p>end</p>",
        ),
        (
            "scored_anchor_hr_before_heading_in_align",
            "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n----\n++ Head\n[[/a]]\n[[/>]]\n\nend",
            "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><hr><h2 id=\"toc0\"><span>Head</span></h2></div><p>end</p>",
        ),
        (
            "scored_anchor_heading_hr_trail_in_align",
            "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\ntrail\n[[/a]]\n[[/>]]\n\nend",
            "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr><p><a href=\"https://example.com\">trail</a></p></div><p>end</p>",
        ),
        (
            "scored_anchor_footnoteblock_bare_follower",
            "> q1[[footnote]]f1[[/footnote]]\n[[a_ href=\"https://example.com\"]]\n[[footnoteblock]]\n[[/a]]\n\nend",
            "<blockquote><p>q1<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p></blockquote><a href=\"https://example.com\"></a><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</div></div>end",
        ),
    ];
    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn wikidot_post_block_scored_anchor_and_nested_deflist_multi_sibling() {
    let render = |input: &str| {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokens = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    let cases = &[
        (
            "rc315_18_heading_scored_anchor_deflist_blank_tail",
            "+ Head\n[[a_ href=\"https://example.com\"]]\n: t : d\n[[/a]]\n\nend",
            "<h1 id=\"toc0\"><span>Head</span></h1><a href=\"https://example.com\">: t : d</a>end",
        ),
        (
            "heading_scored_anchor_deflist_blank_tail_followed_by_para",
            "+ Head\n[[a_ href=\"https://example.com\"]]\n: t : d\n[[/a]]\n\nend\n\nmore",
            "<h1 id=\"toc0\"><span>Head</span></h1><a href=\"https://example.com\">: t : d</a>end<p>more</p>",
        ),
        (
            "heading_scored_anchor_deflist_followed_by_heading",
            "+ Head\n[[a_ href=\"https://example.com\"]]\n: t : d\n[[/a]]\n\n++ Sub",
            "<h1 id=\"toc0\"><span>Head</span></h1><a href=\"https://example.com\">: t : d</a><h2 id=\"toc1\"><span>Sub</span></h2>",
        ),
        (
            "rc332_08_scored_outer_deflist_multi_sibling_and_trailing_lists",
            "[[a_]][[a]],,sub,,\n: k : v\n[[/a]]\n\n[[a_]]{{mono}}\n* a\n[[/a]]\n\n[[a_]][[a href=\"#a\"]]lk[[/a]]\n* a\n[[/a]]\n\n* @@**lit**@@\n# [[span_]]sp_[[/span]][[/a]]",
            "<a href=\"\"></a><a href=\"\"><sub>sub</sub><br /></a><dl>\n<dt>k</dt>\n<dd>v<a href=\"\"><tt>mono</tt></a></dd>\n</dl>\n<ul>\n<li><a href=\"\">a</a><a href=\"\"></a><a href=\"#a\">lk</a>* a</li>\n</ul><ul>\n<li><span style=\"white-space: pre-wrap;\">**lit**</span></li>\n</ul><ol>\n<li><span>sp_</span></li>\n</ol>",
        ),
        (
            "rc336_05_three_deep_midline_nested_anchor_with_text_between_closers",
            "pre [[a href=\"#1\"]]a[[a href=\"#2\"]]b[[a href=\"#3\"]]c[[/a]]d[[/a]]e[[/a]] post",
            "<p>pre <a href=\"#1\">a</a><a href=\"#2\">b</a><a href=\"#3\">c</a>de post</p>",
        ),
        (
            "rc307_14_scored_anchor_blank_lead_comment_space",
            "foo\n\n[[a_ href=\"https://example.com\"]][!-- c --] x[[/a]]",
            "foo<a href=\"https://example.com\">x</a>",
        ),
        (
            "rc326_15_unscored_outer_code_before_list_scored_inner_no_dup",
            "[[a href=\"#a0\"]]\n[[code]]\nx = 1\n[[/code]]\n# [[a_ href=\"#k\"]]sa[[/a]]\n[[/a]]",
            "<p><a href=\"#a0\"></a></p><div class=\"code\">\n<a href=\"#a0\"></a><pre><code>x = 1</code></pre></div><br />\n# <a href=\"#k\">sa</a>",
        ),
    ];
    for &(name, input, expected) in cases {
        assert_eq!(render(input), expected, "case: {name}");
    }
}

#[test]
fn wikidot_refcorr350_authored_anchor_boundaries() {
    let cases = [
        (
            "refcorr350-b12",
            "[[a href=\"#top\"]]start\n\n[[code]]\nfoo **bar**\n[[/code]]\n\nend[[/a]]\n\n[[a_ href=\"#b\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
            "<p><a href=\"#top\">start</a></p><div class=\"code\">\n<a href=\"#top\"></a><pre><code>foo **bar**</code></pre></div><p>end</p><a href=\"#b\"></a><div class=\"code\">\n<pre><code>x</code></pre></div>",
        ),
        (
            "refcorr350-e10",
            "[[a href=\"#same\"]]before[[/a]]\n\n[[a_ href=\"#same\"]]\n[[code]]\ncode\n[[/code]]\n[[/a]]",
            "<p><a href=\"#same\">before</a></p><a href=\"#same\"></a><div class=\"code\">\n<pre><code>code</code></pre></div>",
        ),
        (
            "refcorr350-f07",
            "[[a href=\"/one\"]][[/a]]\n\n[[a_ href=\"/one\"]]\n[[code]]\nT\n[[/code]]\n[[/a]]\n\n----\n\n[[a href=\"/one\"]]ordered[[/a]]\n\n[[a_ href=\"/one\"]]\n[[code]]\nT\n[[/code]]\n\ntail[[/a]]\n\n----\n\n[[a_ href=\"/one\"]]prev[[/a]]\n\n[[a_ href=\"/one\"]]\n[[code]]\nT\n[[/code]]\n[[/a]]",
            "<p><a href=\"/one\"></a></p><a href=\"/one\"></a><div class=\"code\">\n<pre><code>T</code></pre></div><hr><p><a href=\"/one\">ordered</a></p><a href=\"/one\"></a><div class=\"code\">\n<pre><code>T</code></pre></div>\ntail<hr><a href=\"/one\">prev</a><a href=\"/one\"></a><div class=\"code\">\n<pre><code>T</code></pre></div>",
        ),
    ];
    for (id, input, expected) in cases {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        assert_eq!(render(&source), expected, "{id}");
    }
}

#[test]
fn wikidot_refcorr368_deferred_outer_anchor_tails() {
    let cases = [
        (
            "rc308-01",
            "foo\n\n[[a_ href=\"https://example.com\"]]\n [[a href=\"https://example.com\"]]lk[[/a]]\n[[/a]]",
            "<p>foo<a href=\"https://example.com\"></a><a href=\"https://example.com\">lk</a></p>",
        ),
        (
            "rc308-05",
            "foo\n\n[[a_ href=\"https://example.com\"]]\nbar [[a href=\"https://example.com\"]]lk[[/a]]\n[[/a]]",
            "<p>foo<a href=\"https://example.com\">bar</a> <a href=\"https://example.com\">lk</a></p>",
        ),
        (
            "refcorr368-cj08",
            "[[DIV_ class=\"u1\"]]\n  [!-- uc --]\n[[A_ href=\"http://example.com/u1\"]]\nupper1 [[A href=\"http://example.com/u2\"]]in[[/a]] tail\n[[/a]]\n\nmixed note\n[[/note]]\n[[CoDe]]\nmixed code\n[[/code]]\n[[MaTh]]\nx+1\n[[/math]]\n[[/div]]\n\nprobe",
            "<div class=\"u1\"><div class=\"code\">\n<pre><code>mixed code</code></pre></div>\n<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x+1 \\end{equation}</div></div><p>probe</p>",
        ),
        (
            "refcorr368-cm28",
            "* a\n[[a_ href=\"#u\"]]\nouter [[a href=\"#i\"]]inner[[/a]] tail\n[[/a]]\n* b\n\nprobe",
            "<ul>\n<li>a<a href=\"#u\">outer</a> <a href=\"#i\">inner</a> tail</li>\n</ul><ul>\n<li>b</li>\n</ul><p>probe</p>",
        ),
        (
            "refcorr368-cm32",
            "[[div class=\"x\"]]\n[[a_ href=\"#u\"]]\nouter [[a href=\"#i\"]]inner[[/a]] tail\n[[/a]]\n[[div]]\ny\n[[/div]]\n[[/div]]\n\nprobe",
            "<div class=\"x\"><p>y</p></div><br />\n[[/div]]\n<p>probe</p>",
        ),
        (
            "refcorr368-ee14",
            "# x\n[[a_ href=\"#a\"]]\nalpha [[a href=\"#b\"]]beta[[/a]] tail\n[[/a]]\n# y\n\nprobe",
            "<ol>\n<li>x<a href=\"#a\">alpha</a> <a href=\"#b\">beta</a> tail</li>\n</ol><ol>\n<li>y</li>\n</ol><p>probe</p>",
        ),
        (
            "refcorr368-ee16",
            "* x\n[[a_ href=\"#a\"]]\nalpha [[a href=\"#b\"]]beta[[/a]] tail\n[[/a]]\n> q\n\nprobe",
            "<ul>\n<li>x<a href=\"#a\">alpha</a> <a href=\"#b\">beta</a> tail</li>\n</ul><blockquote><p>q</p></blockquote><p>probe</p>",
        ),
        (
            "refcorr368-ee17",
            "* x\n[[a_ href=\"#a\"]]\nalpha [[a href=\"#b\"]]beta[[/a]] tail\n[[/a]]\n----\n\nprobe",
            "<ul>\n<li>x<a href=\"#a\">alpha</a> <a href=\"#b\">beta</a> tail</li>\n</ul><hr><p>probe</p>",
        ),
        (
            "refcorr368-ee19",
            "* x\n[[a_ href=\"#a\"]]\nalpha [[a href=\"#b\"]]beta[[/a]] tail\n[[/a]]\n[[note]]\nhi\n[[/note]]\n\nprobe",
            "<ul>\n<li>x<a href=\"#a\">alpha</a> <a href=\"#b\">beta</a> tail</li>\n</ul><div class=\"wiki-note\"><p>hi</p></div><p>probe</p>",
        ),
        (
            "refcorr368-ef04",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]] \n[[/a]]\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a><br />\n</p><p>probe</p>",
        ),
        (
            "refcorr368-ef06",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]]\t\n[[/a]]\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a><br />\n</p><p>probe</p>",
        ),
        (
            "refcorr368-ef14",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]]\n\n[[/a]]\n[[a_ href=\"#x\"]]next[[/a]]\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a><a href=\"#x\">next</a>probe</p>",
        ),
        (
            "refcorr368-ef15",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]] \n[[/a]]\n[[a_ href=\"#x\"]]next[[/a]]\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a><br />\n<a href=\"#x\">next</a>probe</p>",
        ),
        (
            "refcorr368-ef17",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]]\n\n[[/a]]\nafter\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a><br />\nafter</p><p>probe</p>",
        ),
        (
            "refcorr368-ef18",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]] \n[[/a]]\nafter\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a><br />\n<br />\nafter</p><p>probe</p>",
        ),
        (
            "refcorr368-ef21",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]] \n[[/a]]\n* item\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a><br />\n</p><ul>\n<li>item</li>\n</ul><p>probe</p>",
        ),
        (
            "refcorr368-ef24",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]] \n[[/a]]\n> b\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a><br />\n</p><blockquote><p>b</p></blockquote><p>probe</p>",
        ),
        (
            "refcorr368-eh24",
            "[[a_ href=\"https://example.com\"]]\n> [[a href=\"https://example.com\"]]lnk[[/a]]\n[[/a]]\n\nprobe",
            "<a href=\"https://example.com\"></a><blockquote><a href=\"https://example.com\">lnk</a></blockquote><p>probe</p>",
        ),
        (
            "refcorr368-ei01",
            "[[a_ href=\"#out\"]]x [[a href=\"#in\"]]y[[/a]]\n[[span]]\nvalue\n[[/span]][[/a]]\n\nprobe",
            "<p><a href=\"#out\">x</a> <a href=\"#in\">y</a><span><br />\nvalue<br /></span></p><p>probe</p>",
        ),
        (
            "refcorr368-ei02",
            "[[a_ href=\"#out\"]]x [[a href=\"#in\"]]y[[/a]]\n[[span_]]\nvalue\n[[/span]][[/a]]\n\nprobe",
            "<p><a href=\"#out\">x</a> <a href=\"#in\">y</a><span>value</span></p><p>probe</p>",
        ),
        (
            "refcorr368-ei13",
            "[[a_ href=\"#out\"]]x [[a href=\"#in\"]]y[[/a]]\n[[=]]\nitem\n[[/=]]\ntail[[/a]]\n\nprobe",
            "<p><a href=\"#out\">x</a> <a href=\"#in\">y</a>[[=]]<br />\nitem<br />\n[[/=]]<br />\ntail</p><p>probe</p>",
        ),
        (
            "refcorr368-ei16",
            "[[a_ href=\"#out\"]]x [[a href=\"#in\"]]y[[/a]]\n# [[span_]]word[[/span]][[/a]]\n\nprobe",
            "<p><a href=\"#out\">x</a> <a href=\"#in\">y</a># <span>word</span></p><p>probe</p>",
        ),
        (
            "refcorr368-ei17",
            "[[a_ href=\"#out\"]]x [[a href=\"#in\"]]y[[/a]]\n* text\n# [[span_]]word[[/span]][[/a]]\n\nprobe",
            "<p><a href=\"#out\">x</a> <a href=\"#in\">y</a>* text</p><ol>\n<li><span>word</span></li>\n</ol><p>probe</p>",
        ),
        (
            "refcorr368-ei18",
            "[[a_ href=\"#out\"]]x [[a href=\"#in\"]]y[[/a]]\n[[a href=\"#z\"]]inn[[/a]] tail\n\n* x\n# [[span_]]word[[/span]][[/a]]\n\nprobe",
            "<p><a href=\"#out\">x</a> <a href=\"#in\">y</a><a href=\"#z\">inn</a> tail</p><ul>\n<li>x</li>\n</ul><ol>\n<li><span>word</span></li>\n</ol><p>probe</p>",
        ),
        (
            "refcorr368-ek13",
            "[[a_ href=\"#lead\"]]L [[a href=\"#in\"]]I[[/a]]\n[[ul]]\n[[li]]it[[/li]]\n[[/ul]]\nafter\n[[/a]]\n\nprobe",
            "<p><a href=\"#lead\">L</a> <a href=\"#in\">I</a></p><ul>\n<li>it</li>\n</ul>\nafter<br />\n<p>probe</p>",
        ),
        (
            "refcorr368-cm02",
            "[[div_ class=\"s\"]]\n [!--z--]\n[[a_ href=\"#u\"]]\nouter [[a href=\"#i\"]]inner[[/a]] tail\n[[/a]]\n[[span]]\nbody\n[[/span]]\n[[/div]]\n\nprobe",
            "<p>[[div_ class=&quot;s&quot;]]<a href=\"#u\">outer</a> <a href=\"#i\">inner</a> tail<br />\n<br />\n<span><br />\nbody<br /></span><br />\n[[/div]]</p><p>probe</p>",
        ),
        (
            "refcorr368-cm15",
            "[[div_  ]]\n [!--z--]\n[[a_ href=\"#u\"]]\nouter [[a href=\"#i\"]]inner[[/a]] tail\n[[/a]]\nplain\n[[/div]]\n\nprobe",
            "<p>[[div_ ]]<a href=\"#u\">outer</a> <a href=\"#i\">inner</a> tail<br />\n<br />\nplain<br />\n[[/div]]</p><p>probe</p>",
        ),
        (
            "refcorr368-cm29",
            "> q\n[[a_ href=\"#u\"]]\nouter [[a href=\"#i\"]]inner[[/a]] tail\n[[/a]]\n> r\n\nprobe",
            "<blockquote><p>q</p></blockquote><a href=\"#u\">outer</a> <a href=\"#i\">inner</a> tail<br />\n<blockquote><p>r</p></blockquote><p>probe</p>",
        ),
        (
            "refcorr368-ee06",
            "[[a_ href=\"http://example.com/1\"]]\nouter [[a href=\"http://example.com/2\"]]in[[/a]] tail\n\n[[/a]]\n[[a_ href=\"http://example.com/3\"]]\nnext\n[[/a]]\n\nprobe",
            "<p><a href=\"http://example.com/1\">outer</a> <a href=\"http://example.com/2\">in</a> tail</p><p><a href=\"http://example.com/3\">next</a>probe</p>",
        ),
        (
            "refcorr368-ee11",
            "* **bold**\n\n[[a_ href=\"https://example.com\"]]\n [[a href=\"https://example.com\"]]lk[[/a]]\n[[/a]]\n\nprobe",
            "<ul>\n<li><strong>bold</strong><a href=\"https://example.com\"></a><a href=\"https://example.com\">lk</a></li>\n</ul><p>probe</p>",
        ),
        (
            "refcorr368-ee25",
            "[[a_ href=\"#a\"]]\nalpha [[a href=\"#b\"]]beta[[/a]]  [[/a]]\n* item\n\nprobe",
            "<p><a href=\"#a\">alpha</a> <a href=\"#b\">beta</a></p><ul>\n<li>item</li>\n</ul><p>probe</p>",
        ),
        (
            "refcorr368-ek05",
            "[[a_ href=\"#lead\"]]L [[a href=\"#in\"]]I[[/a]]\n[[div]]\nbody\n[[/div]]\nafter\n[[/a]]\n\nprobe",
            "<a href=\"#lead\">L</a> <a href=\"#in\">I</a><div><p>body</p></div><br />\nafter<br />\n<p>probe</p>",
        ),
        (
            "refcorr368-ek15",
            "[[a_ href=\"#lead\"]]L [[a href=\"#in\"]]I[[/a]]\n[[ol_]]\n[[li]]it[[/li]]\n[[/ol]]\nafter\n[[/a]]\n\nprobe",
            "<p><a href=\"#lead\">L</a> <a href=\"#in\">I</a></p><ol>\n<li>it</li>\n</ol>\nafter<br />\n<p>probe</p>",
        ),
        (
            "refcorr368-ek19",
            "[[a_ href=\"#lead\"]]L [[a href=\"#in\"]]I[[/a]]\n> quote\nafter\n[[/a]]\n\nprobe",
            "<a href=\"#lead\">L</a> <a href=\"#in\">I</a><blockquote><p>quote</p></blockquote><p>after<br />\n</p><p>probe</p>",
        ),
        (
            "refcorr368-ek21",
            "[[a_ href=\"#lead\"]]L [[a href=\"#in\"]]I[[/a]]\n+ Heading\nafter\n[[/a]]\n\nprobe",
            "<a href=\"#lead\">L</a> <a href=\"#in\">I</a><h1 id=\"toc0\"><span>Heading</span></h1><p>after<br />\n</p><p>probe</p>",
        ),
        (
            "refcorr368-ek23",
            "[[a_ href=\"#lead\"]]L [[a href=\"#in\"]]I[[/a]]\n* item\nafter\n[[/a]]\n\nprobe",
            "<p><a href=\"#lead\">L</a> <a href=\"#in\">I</a>* item<br />\nafter<br />\n</p><p>probe</p>",
        ),
        (
            "refcorr368-ek25",
            "[[a_ href=\"#lead\"]]L [[a href=\"#in\"]]I[[/a]]\n|| cell ||\nafter\n[[/a]]\n\nprobe",
            "<p><a href=\"#lead\">L</a> <a href=\"#in\">I</a>|| cell ||<br />\nafter<br />\n</p><p>probe</p>",
        ),
        (
            "refcorr368-ee26",
            "[[a_ href=\"#a\"]]\nalpha [[a href=\"#b\"]]beta[[/a]] tail[[/a]]\n* item\n\nprobe",
            "<p><a href=\"#a\">alpha</a> <a href=\"#b\">beta</a> tail</p><ul>\n<li>item</li>\n</ul><p>probe</p>",
        ),
        (
            "refcorr368-ef01",
            "[[a_ href=\"#outer\"]]\nx [[a href=\"#inner\"]]y[[/a]]\n[[/a]]\n\nprobe",
            "<p><a href=\"#outer\">x</a> <a href=\"#inner\">y</a></p><p>probe</p>",
        ),
    ];
    for (id, input, expected) in cases {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        assert_eq!(render(&source), expected, "{id}");
    }
}

#[test]
fn scored_anchor_without_an_inner_link_keeps_inline_div_text() {
    let html =
        render("[[div class=\"x\"]]\n[[a_ href=\"#u\"]]outer[[/a]]\n[[div]]y\n[[/div]]");
    assert!(html.contains(r##"<a href="#u">outer</a>[[div]]y"##));
}

#[test]
fn wikidot_email_placeholder_counter_anchorlink() {
    let counter = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let html = render(&source);
        let marker = html.find("#\u{fffd}").expect("placeholder marker");
        let rest = &html[marker + "#\u{fffd}".len()..];
        let end = rest.find('\u{fffd}').expect("placeholder end");
        rest[..end]
            .chars()
            .rev()
            .collect::<String>()
            .parse::<usize>()
            .expect("placeholder counter")
    };
    let tail = "\n\n[a@b.org [[$x$]]]";
    let cases = [
        ("single_plain", "[[a href=\"#u\"]]hi[[/a]]", 7),
        ("single_unattr_sp", "[[a ]]hi[[/a]]", 5),
        ("single_unclosed", "[[a href=\"#u\"]]hi", 5),
        (
            "single_scored_mid",
            "pre [[a_ href=\"#u\"]]hi[[/a]]\npost",
            7,
        ),
        (
            "single_scored_indent",
            "pre\n  [[a_ href=\"#u\"]]hi[[/a]]\npost",
            7,
        ),
        (
            "single_scored_comment_same",
            "pre\n  [!--c--][[a_ href=\"#u\"]]hi[[/a]]\npost",
            7,
        ),
        (
            "single_scored_div_comment",
            "[[div_ class=\"s\"]]\n [!--c--]\n[[a_ href=\"#u\"]]\nhi\n[[/a]]\n[[note]]\nb\n[[/note]]\n[[/div]]",
            8,
        ),
        (
            "single_scored_body_trim",
            "[[a_ href=\"#u\"]]\n\nhi\n\n[[/a]]",
            5,
        ),
        (
            "single_scored_note_next",
            "[[a_ href=\"#u\"]]hi[[/a]]\n[[note]]\nb\n[[/note]]",
            9,
        ),
        (
            "single_scored_note_bad",
            "[[a_ href=\"#u\"]]hi[[/a]]\n[[note]]\n[[a_ href=\"#v\"]]z[[/a]]\n[[/note]]",
            9,
        ),
        (
            "single_scored_div_next",
            "[[a_ href=\"#u\"]]hi[[/a]]\n[[div_ class=\"x\"]]\nb\n[[/div]]",
            7,
        ),
        (
            "single_scored_div_bad",
            "[[a_ href=\"#u\"]]hi[[/a]]\n[[div_ class=\"x\"]]\n[[span_]]z[[/span]]\n[[/div]]",
            9,
        ),
        (
            "single_scored_after_pre",
            "+ H\n[[a_ href=\"#u\"]]hi[[/a]]",
            5,
        ),
        (
            "single_scored_after_bq",
            "> q\n[[a_ href=\"#u\"]]hi[[/a]]",
            7,
        ),
        (
            "single_scored_after_anchor",
            "[[a href=\"#1\"]]x[[/a]]\n[[a_ href=\"#2\"]]y[[/a]]",
            8,
        ),
        (
            "single_scored_to_code",
            "[[a_ href=\"#u\"]]hi[[/a]]\n[[code]]\nx\n[[/code]]",
            6,
        ),
        (
            "nested_div_note",
            "[[div_ class=\"s\"]]\n [!--z--]\n[[a_ href=\"#u\"]]\no [[a href=\"#i\"]]i[[/a]] t\n[[/a]]\n[[note]]\nb\n[[/note]]\n[[/div]]",
            10,
        ),
        (
            "nested_div_span",
            "[[div_ class=\"s\"]]\n [!--z--]\n[[a_ href=\"#u\"]]\no [[a href=\"#i\"]]i[[/a]] t\n[[/a]]\n[[span]]\nb\n[[/span]]\n[[/div]]",
            16,
        ),
        (
            "nested_div_size",
            "[[div_ class=\"s\"]]\n[[a_ href=\"#u\"]]\no [[a href=\"#i\"]]i[[/a]] t\n[[/a]]\n[[size 90%]]\nb\n[[/size]]\n[[/div]]",
            16,
        ),
        (
            "nested_div_note_unscored",
            "[[div_ class=\"s\"]]\n[[a href=\"#u\"]]\no [[a href=\"#i\"]]i[[/a]] t\n[[/a]]\n[[note]]\nb\n[[/note]]\n[[/div]]",
            15,
        ),
        (
            "nested_div_coll_unscored",
            "[[div_]]\n[[collapsible show=\"S\" hide=\"H\"]]\nb\n[[/collapsible]]\n[[/div]]",
            9,
        ),
        (
            "nested_div_div_unscored",
            "[[div_]]\n[[div]]\nb\n[[/div]]\n[[/div]]",
            9,
        ),
        (
            "nested_div_div_scored",
            "[[div_]]\n[[div_]]\nb\n[[/div]]\n[[/div]]",
            7,
        ),
        (
            "nested_after_ol",
            "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#k\"]]\n\ng\n\n[[a href=\"#y\"]]e[[/a]]  \n\n[[/a]]",
            17,
        ),
        (
            "nested_break_in_div",
            "[[div_ class=\"b\"]]\n[[a_ href=\"#u\"]]\no [[a href=\"#i\"]]i[[/a]] t _\n[[/a]]\n[[note]]\nb\n[[/note]]\n[[/div]]",
            11,
        ),
        (
            "nested_break_top",
            "[[a_ href=\"#u\"]]\nx [[a href=\"#i\"]]y[[/a]] z _\n[[/a]]",
            10,
        ),
        (
            "nested_break_list",
            "[[a_ href=\"#u\"]]\nx [[a href=\"#i\"]]y[[/a]] z _\n[[/a]]\n* i",
            14,
        ),
        (
            "nested_sib_pass",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\n[[collapsible show=\"S\" hide=\"H\"]]\nb\n[[/collapsible]]\n[[/a]]",
            14,
        ),
        (
            "nested_sib_note",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\n[[note]]\nb\n[[/note]]\n[[/a]]",
            14,
        ),
        (
            "nested_sib_div",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\n[[div]]\nb\n[[/div]]\n[[/a]]",
            16,
        ),
        (
            "nested_sib_ul",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\n* i\n[[/a]]",
            12,
        ),
        (
            "nested_heading_lead",
            "[[a_ href=\"#o\"]]\n+ H\n[[a href=\"#i\"]]\nI\n[[/a]]\n----\n[[/a]]",
            13,
        ),
        (
            "nested_heading_math",
            "[[a_ href=\"#o\"]]\n+ H\n[[a href=\"#i\"]]\nI\n[[/a]]\n[[math]]\nx=1\n[[/math]]\n[[/a]]\nA",
            14,
        ),
        (
            "nested_heading_code",
            "[[a_ href=\"#o\"]]\n+ H\n[[a href=\"#i\"]]\nI\n[[/a]]\n[[code]]\nx=1\n[[/code]]\n[[/a]]\nA",
            13,
        ),
        (
            "nested_heading_tail",
            "[[a_ href=\"#o\"]]\nO\n[[a href=\"#m\"]]\nM\n[[/a]]\n+ H\n[[/a]]",
            13,
        ),
        (
            "nested_heading_notoc",
            "[[a_ href=\"#o\"]]\nO\n[[a href=\"#m\"]]\nM\n[[/a]]\n++* H\n[[/a]]",
            13,
        ),
        (
            "nested_toc",
            "[[a_ href=\"#1\"]]\nO\n[[a href=\"#2\"]]\nI\n[[/a]]\n[[toc]]\n[[/a]]\n+ R",
            17,
        ),
        (
            "nested_ftoc",
            "[[a_ href=\"#1\"]]\nO\n[[a href=\"#2\"]]\nI\n[[/a]]\n[[f<toc]]\n[[/a]]\n+ R",
            17,
        ),
        (
            "nested_bq",
            "[[a_ href=\"#1\"]]\nO\n[[a href=\"#2\"]]\nI\n[[/a]]\n> Q\n[[/a]]",
            15,
        ),
        (
            "nested_bq_wrap",
            "[[a_ href=\"#1\"]]\n> [[a href=\"#2\"]]l[[/a]]\n[[/a]]",
            11,
        ),
        (
            "nested_bq_between",
            "> q\n[[a_ href=\"#u\"]]\no [[a href=\"#i\"]]i[[/a]] t\n[[/a]]\n> r",
            16,
        ),
        (
            "nested_list_between",
            "* a\n[[a_ href=\"#u\"]]\no [[a href=\"#i\"]]i[[/a]] t\n[[/a]]\n* b",
            17,
        ),
        (
            "nested_list_defer",
            "[[a href=\"#1\"]]* [[a href=\"#2\"]]x[[/a]][[/a]]",
            9,
        ),
        (
            "nested_def_defer",
            "[[a href=\"#1\"]]: k : [[a href=\"#2\"]]x[[/a]][[/a]]",
            9,
        ),
        (
            "nested_unsc_nl_nl",
            "[[a href=\"#1\"]]x [[a href=\"#2\"]]y[[/a]]\n[[/a]]",
            10,
        ),
        (
            "nested_unsc_pre_nl",
            "[[a href=\"#1\"]]x [[a href=\"#2\"]]y[[/a]]\n+ H\n[[/a]]",
            11,
        ),
        (
            "nested_unsc_pre_nl2",
            "[[a href=\"#1\"]]x [[a href=\"#2\"]]y[[/a]]\n+ H\n[[/a]]\nz",
            14,
        ),
        (
            "nested_unsc_inner_nl",
            "[[a href=\"#1\"]]x [[a href=\"#2\"]]y[[/a]]\nz\n[[/a]]",
            11,
        ),
        (
            "nested_unsc_sc_inner",
            "[[a href=\"#1\"]]x [[a_ href=\"#2\"]]y[[/a]]\n\n[[/a]]",
            7,
        ),
        (
            "nested_unsc_sc_inner_nl",
            "[[a href=\"#1\"]]x\n\n[[a_ href=\"#2\"]]y[[/a]][[/a]]",
            7,
        ),
        (
            "nested_3deep_sc",
            "[[a_ href=\"#1\"]]a [[a_ href=\"#2\"]]b\n[[a_ href=\"#3\"]]c[[/a]]\nd\n[[/a]]\ne\n[[/a]]",
            9,
        ),
        (
            "nested_3deep_unsc",
            "[[a href=\"#1\"]]a [[a href=\"#2\"]]b\n[[a href=\"#3\"]]c[[/a]]\nd\n[[/a]]\ne\n[[/a]]",
            16,
        ),
        (
            "nested_divalign_end",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\n[[=]]\nb\n[[/=]][[/a]]",
            11,
        ),
        (
            "nested_span_end",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\n[[span]]\nb\n[[/span]][[/a]]",
            13,
        ),
        (
            "nested_divalign_after",
            "[[a_ href=\"#1\"]]L [[a href=\"#2\"]]I[[/a]]\n[[=]]\nb\n[[/=]]\na\n[[/a]]",
            13,
        ),
        (
            "nested_only_nl_tail",
            "[[a_ href=\"#1\"]]x [[a href=\"#2\"]]y[[/a]]\n\n[[/a]]\n[[a_ href=\"#3\"]]n[[/a]]",
            9,
        ),
        (
            "nested_unclosed_inner",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]u [[a_ href=\"#3\"]]c[[/a]][[/a]]",
            9,
        ),
        (
            "nested_lead_space_sc",
            "[[a_ href=\"#1\"]] [[a href=\"#2\"]]i[[/a]][[/a]]",
            9,
        ),
        (
            "nested_lead_space_unsc",
            "x[[a href=\"#1\"]] [[a href=\"#2\"]]i[[/a]][[/a]]",
            9,
        ),
        (
            "nested_sc_after_a",
            "[[a_ href=\"#1\"]]x [[a href=\"#2\"]]y[[/a]][[/a]]\n[[a_ href=\"#3\"]]z[[/a]]",
            9,
        ),
        (
            "nested_unsc_sc_block",
            "[[a href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]]\n+ H\n[[/a]]",
            10,
        ),
        (
            "nested_sc_div_close",
            "[[div_]]\n[[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]][[/a]]\n[[/div]]",
            9,
        ),
        (
            "nested_bib",
            "[[bibliography]]\n: k : ref\n[[/bibliography]]\n[[a_ href=\"#1\"]]x[[/a]]",
            7,
        ),
        (
            "nested_prot_close",
            "[[a href=\"#1\"]]x @@[[/a]]@@ y[[/a]]",
            8,
        ),
        (
            "nested_math_inline_nonb",
            "[[a href=\"#1\"]]x[[/a]] [[math]]\ny",
            8,
        ),
        (
            "nested_div_span_lit",
            "[[div_ class=\"s\"]][[span]]x[[/span]][[/div]]",
            7,
        ),
        (
            "nested_sc_inter_block",
            "[[a href=\"#1\"]]a [[a href=\"#2\"]]b\n[[a href=\"#3\"]]c[[/a]]\n+ H\n[[/a]]\nZ\n[[/a]]",
            18,
        ),
        (
            "nested_3deep_sc_nl",
            "[[a_ href=\"#1\"]]a [[a href=\"#2\"]]b\n[[a_ href=\"#3\"]]c[[/a]]\nd\n[[/a]]\ne\n[[/a]]",
            12,
        ),
        (
            "u_ul_after_sc",
            "[[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]][[/a]]\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]",
            13,
        ),
        (
            "u_coll_close",
            "[[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]][[/a]]\n[[/collapsible]]",
            10,
        ),
        (
            "u_pass1_cross",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a href=\"#3\"]]s[[/a]] [[a_ href=\"#4\"]]t[[/a]][[/a]]",
            13,
        ),
        (
            "u_pass1_cross2",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a href=\"#3\"]][[a href=\"#4\"]]x[[/a]][[/a]][[/a]]",
            13,
        ),
        (
            "u_pass1_nl",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\nnext\n[[/a]]",
            12,
        ),
        (
            "u_ol_adj",
            "[[ol]]\n[[li]]a[[/li]]\n[[/ol]][[a_ href=\"#k\"]]g\n\n[[a href=\"#y\"]]e[[/a]][[/a]]",
            15,
        ),
        (
            "u_sc_divalign_end",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[=]]x[[/=]][[/a]]",
            9,
        ),
        (
            "u_sc_span_end",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] x[[span]]y[[/span]][[/a]]",
            11,
        ),
        (
            "u_sc_trail_code",
            "[[a_ href=\"#1\"]]x[[/a]]\n\n\n[[code]]\ny\n[[/code]]",
            6,
        ),
        (
            "u_sc_div_sc",
            "[[div_ class=\"s\"]][[span_]]x[[/span]][[/div]]",
            7,
        ),
        (
            "u_math_attr",
            "[[a href=\"#1\"]]x[[/a]]\n[[math eq]]\ny=1\n[[/math]]",
            8,
        ),
        (
            "u_math_word",
            "[[a href=\"#1\"]]x[[/a]] [[mathx]] [[/math]]",
            7,
        ),
        ("u_math_unclosed", "[[a href=\"#1\"]]x[[/a]] [[math]] y", 7),
        (
            "u_math_prot",
            "[[a href=\"#1\"]]x[[/a]] @@[[math]]y[[/math]]@@",
            8,
        ),
        (
            "u_sc_last_div_after",
            "* [[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]]\n+ H\n[[/a]]\n[[div_]]\nb\n[[/div]]",
            16,
        ),
        (
            "u_sc_last_break",
            "[[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]] x _\n[[/a]]",
            8,
        ),
        (
            "u_sc_last_pre_nl_after",
            "[[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]]\nx\n[[/a]]\n\n\n[[code]]\ny\n[[/code]]",
            8,
        ),
        (
            "u_no_close_a",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]",
            7,
        ),
        (
            "u_unsc_no_nl_after",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\n[[/a]]\n\nx",
            12,
        ),
        (
            "u_nested_pass_open",
            "[[a_ href=\"#1\"]]a [[a href=\"#2\"]]b[[/a]] [[a_ href=\"#3\"]]c[[/a]] d[[/a]]",
            11,
        ),
        (
            "u_nested_cross_anc",
            "[[a href=\"#1\"]]a [[a href=\"#2\"]]b[[/a]] [[a href=\"#3\"]]c[[/a]] [[a href=\"#4\"]]d[[/a]]",
            11,
        ),
        (
            "u_nested_in_sc_span",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\n[[span]]s[[/span]]\n[[/a]]",
            12,
        ),
        ("c_unattr_a_", "[[a_]]hi[[/a]]", 5),
        ("c_bad_attr_rb", "[[a ]x]]hi[[/a]]", 7),
        (
            "c_pass1_cross",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a href=\"#3\"]]m [[a href=\"#4\"]]n[[/a]][[/a]] [[a href=\"#5\"]]z[[/a]][[/a]]",
            15,
        ),
        (
            "c_div_bad_rb",
            "[[a_ href=\"#1\"]]x[[/a]]\n[[div_ class=\"a]]b",
            7,
        ),
        (
            "c_div_ws_nl",
            "[[a_ href=\"#1\"]]x[[/a]]\n[[div_ class=\"a\"]]  \nb\n[[/div]]",
            7,
        ),
        (
            "c_note_bad_span",
            "[[a_ href=\"#1\"]]x[[/a]]\n[[note]]\n[[span_ class=\"z\"]]x[[/span]]\n[[/note]]",
            9,
        ),
        (
            "c_ol_after_sc",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]][[/a]]\n[[ol]]\n[[li]]x[[/li]]\n[[/ol]]",
            13,
        ),
        (
            "c_deflist_sc",
            ": k : [[a_ href=\"#1\"]]x[[/a]]\n[[a_ href=\"#2\"]]y[[/a]]",
            11,
        ),
        (
            "c_unsc_only_nn",
            "[[a href=\"#1\"]]\n\n[[a_ href=\"#2\"]]y[[/a]][[/a]]",
            7,
        ),
        (
            "c_empty_ec_sc",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]][[/a]]\n[[a_ href=\"#3\"]]n[[/a]]",
            9,
        ),
        ("c_sc_lead_sp_nl", "[[a_ href=\"#1\"]]  \nhi\n[[/a]]", 5),
        (
            "c_pass1_sp_coll",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\n  [[collapsible show=\"S\" hide=\"H\"]]\nb\n[[/collapsible]]\n[[/a]]",
            15,
        ),
        (
            "c_pass1_sp_note",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\n  [[note]]\nb\n[[/note]]\n[[/a]]",
            15,
        ),
        (
            "c_pass1_nl_after",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\nnext\n[[/a]]",
            12,
        ),
        (
            "c_pass1_code_after",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\n\n\n[[code]]\ny\n[[/code]]\n[[/a]]",
            11,
        ),
        (
            "c_div_non_span",
            "[[div_ class=\"s\"]]x\n[[b]]y[[/b]]\n[[/div]]",
            5,
        ),
        (
            "c_div_prot_span",
            "[[div_ class=\"s\"]]x\n@@[[span]]@@\n[[/div]]",
            8,
        ),
        (
            "c_div_span_sc",
            "[[div_ class=\"s\"]]x\n[[span_]]y[[/span]]\n[[/div]]",
            7,
        ),
        (
            "c_math_rev",
            "[[a href=\"#1\"]]x[[/a]]\n[[/math]]\n[[math]]y",
            9,
        ),
        ("c_head_trail_sp", "[[a href=\"#1\"]]x[[/a]]\n+ H  ", 9),
        ("c_div_table", "[[div]]\n|| a ||\n[[/div]]", 11),
        ("c_div_sc_table", "[[div_]]\n|| a ||\n[[/div]]", 5),
        ("c_sc_toc_in", "[[a_ href=\"#1\"]]x[[/a]]\n[[toc]]\n+ H", 11),
        (
            "c_span_sc_end",
            "[[a_ href=\"#1\"]]x[[/a]]\n[[note]]\n[[a_ href=\"#2\"]]y[[/a]]\n[[/note]]",
            9,
        ),
        (
            "c_div_note_a_",
            "[[a_ href=\"#1\"]]x[[/a]]\n[[div_]]\n[[a_ href=\"#2\"]]y[[/a]]\n[[/div]]",
            9,
        ),
        (
            "c_pass1_list_sc",
            "* [[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\nnext\n[[/a]]",
            15,
        ),
        (
            "c_pass1_bq_mid",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\n[[a_ href=\"#3\"]]s[[/a]]\nz\n[[/a]]",
            12,
        ),
        ("c_note_unclosed", "[[note]]\n[[a_ href=\"#1\"]]x[[/a]]", 5),
        ("c_div_unclosed_a", "[[div_]]\n[[a href=\"#1\"]]x[[/a]]", 8),
        (
            "cov_cross_p1",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i [[a href=\"#3\"]]j[[/a]][[/a]] [[a href=\"#4\"]]k[[/a]][[/a]]",
            13,
        ),
        (
            "cov_cross_p2",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a href=\"#3\"]]j [[a href=\"#4\"]]k[[/a]][[/a]] [[a href=\"#5\"]]m[[/a]][[/a]]",
            15,
        ),
        (
            "cov_div_cl_ws",
            "[[div_]]\n[[a_ href=\"#1\"]]o [[a_ href=\"#2\"]]i[[/a]][[/a]]\n  [[/div]]",
            9,
        ),
        ("cov_sc_nl_sp", "[[a_ href=\"#1\"]]\n  hi\n[[/a]]", 5),
        (
            "cov_p1_sc_nl",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\nnext[[/a]]",
            11,
        ),
        (
            "cov_p1_sc_nn",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a_ href=\"#3\"]]s[[/a]]\n\nnext[[/a]]",
            13,
        ),
        (
            "cov_div_span_nl",
            "[[div_ class=\"s\"]]x\n[[span_]]\ny\n[[/span]]\n[[/div]]",
            7,
        ),
        (
            "cov_div_span_ws",
            "[[div_ class=\"s\"]]x\n[[span class=\"y\"]]\ny\n[[/span]]\n[[/div]]",
            11,
        ),
        (
            "cov_div_size_ws",
            "[[div_ class=\"s\"]]x\n[[size 90%]]\ny\n[[/size]]\n[[/div]]",
            11,
        ),
        (
            "cov_empty_ec_nl_sc",
            "[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\n[[/a]]\n[[a_ href=\"#3\"]]n[[/a]]",
            9,
        ),
        ("cov_div_unsc_body", "[[div]]\nhello\n[[/div]]", 7),
        (
            "cov_size_unsc_close",
            "[[div_ class=\"s\"]]x\n[[size 90%]]y[[/size]]\n[[/div]]",
            9,
        ),
        (
            "cov_p1_cross_real",
            "[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]] [[a href=\"#3\"]]a [[a href=\"#4\"]]b[[/a]][[/a]] [[a href=\"#5\"]]c[[/a]][[/a]]",
            15,
        ),
        (
            "cov_div_attr_span",
            "[[div_ class=\"s\"]]x\n[[span class=\"y\"]]z[[/span]]\n[[/div]]",
            9,
        ),
    ];
    for (id, body, expected) in cases {
        let input = format!("{body}{tail}");
        assert_eq!(counter(&input), expected, "{id}");
    }
    let _ = render("[a@b.org [[$x$]]]\n\n[[a_ href=\"#1\"]]x[[/a]]  \n");
    let _ = render("[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\n[[/a]]\n");
    let _ = render("[[a href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]]\nz\n[[/a]]\n");
    let _ = render("[[a href=\"#1\"]]x [[a href=\"#2\"]]y[[/a]]\n+ H\n[[/a]]\n\n");
    let _ = render("[[a href=\"x");
    let _ = render(
        "[[div_]]\n[[a_ href=\"#1\"]]o [[a href=\"#2\"]]i[[/a]][[/a]]\n  [[/div]]\n\n[a@b.org [[$x$]]]",
    );
}
