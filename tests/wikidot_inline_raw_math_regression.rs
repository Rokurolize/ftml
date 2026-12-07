use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("inline-raw-math-regression"),
        category: None,
        site: Cow::Borrowed("syntax-differential"),
        title: Cow::Borrowed("Inline raw math regression"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    }
}

fn render(source: &str) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn color_stops_at_single_line_construct_boundaries() {
    for (source, expected) in [
        (
            "+ ##red|head1\nbody##",
            "<h1 id=\"toc0\"><span>##red|head1</span></h1><p>body##</p>",
        ),
        (
            "* ##red|item1\nbody##",
            "<ul>\n<li>##red|item1</li>\n</ul><p>body##</p>",
        ),
        (
            ": term : ##red|def1\nbody##",
            "<dl>\n<dt>term</dt>\n<dd>##red|def1</dd>\n</dl>\n<p>body##</p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source:?}");
    }
}

#[test]
fn color_requires_its_own_closer_in_simple_tables() {
    for source in ["|| ##red|c1 ||", "|| ##red|c1 || c2 ||"] {
        let html = render(source);
        assert!(html.contains("##red|c1"), "{source:?}: {html}");
        assert!(!html.contains("color: red"), "{source:?}: {html}");
    }

    let html = render("|| ##red|A||B## || C ||");
    assert!(
        html.contains("<span style=\"color: red\">A</span>"),
        "{html}"
    );
    assert!(html.contains("<td>B</td>"), "{html}");
}

#[test]
fn whitespace_preceded_delimiter_runs_close_inline_formats() {
    for (source, expected) in [
        ("**a *** b**", "<p><strong>a *</strong> b**</p>"),
        ("//a /// b//", "<p><em>a /</em> b//</p>"),
        (
            "__a ___ b__",
            "<p><span style=\"text-decoration: underline;\">a _</span> b__</p>",
        ),
        ("^^a ^^^ b^^", "<p><sup>a ^</sup> b^^</p>"),
        (",,a ,,, b,,", "<p><sub>a ,</sub> b,,</p>"),
        ("**a **** b**", "<p><strong>a *</strong>* b**</p>"),
        (
            "**a** *** b**",
            "<p><strong>a</strong> <strong>* b</strong></p>",
        ),
        ("a****b", "<p>ab</p>"),
        ("***a***", "<p><strong>*a</strong>*</p>"),
    ] {
        assert_eq!(render(source), expected, "{source:?}");
    }
}

#[test]
fn glued_at_runs_preserve_angle_raw_ownership() {
    let raw =
        |text: &str| format!("<span style=\"white-space: pre-wrap;\">{text}</span>");
    for (source, expected) in [
        ("@@@@<**bold**>@", format!("<p>@@@{}</p>", raw("**bold**"))),
        (
            "@@@@@<**bold**>@",
            format!("<p>@@@@{}</p>", raw("**bold**")),
        ),
        (
            "@@x@@@@<**b**>@",
            format!("<p>{}@{}</p>", raw("x"), raw("**b**")),
        ),
        (
            "@@a@@ @@<**b**>@",
            format!("<p>{} @{}</p>", raw("a"), raw("**b**")),
        ),
        (
            "@<**a**>@@@**b**@@",
            format!("<p>{}{}</p>", raw("**a**"), raw("**b**")),
        ),
        (
            "@<**a**>@@@@**b**@@",
            format!("<p>{}{}</p>", raw("**a**"), raw("@**b**")),
        ),
    ] {
        assert_eq!(render(source), expected, "{source:?}");
    }
}

#[test]
fn angle_raw_serializes_nbsp_without_changing_double_at_raw() {
    for source in ["@<&nbsp;>@", "@<&#160;>@", "@<&#xA0;>@"] {
        assert_eq!(
            render(source),
            "<p><span style=\"white-space: pre-wrap;\">&nbsp;</span></p>",
            "{source:?}",
        );
    }
    assert_eq!(
        render("@<a\u{a0}b>@"),
        "<p><span style=\"white-space: pre-wrap;\">a&nbsp;b</span></p>",
    );
    assert_eq!(
        render("@@&nbsp;@@"),
        "<p><span style=\"white-space: pre-wrap;\">&amp;nbsp;</span></p>",
    );
    assert_eq!(
        render("@@\u{a0}@@"),
        "<p><span style=\"white-space: pre-wrap;\">\u{a0}</span></p>",
    );
}

#[test]
fn legacy_eref_requires_a_horizontal_separator() {
    let prefix = "[[math e1]]\nx=1\n[[/math]]\n\n";
    let literal = render(&format!("{prefix}[[eref\ne1]]"));
    assert!(literal.contains("[[eref<br />\ne1]]"), "{literal}");

    let valid = render(&format!("{prefix}[[eref e1]]"));
    assert!(valid.contains("<a class=\"eref\""), "{valid}");
}

#[test]
fn earlier_wikidot_rules_are_elided_from_inline_math() {
    for (source, expected) in [
        (
            "[[$ x @<y>@ z $]]",
            "<p><span class=\"math-inline\">$$</span></p>",
        ),
        (
            "[[$ x _\ny $]]",
            "<p><span class=\"math-inline\">$xy$</span></p>",
        ),
        (
            "[[$ x [[# a]] y $]]",
            "<p><span class=\"math-inline\">$x  y$</span></p>",
        ),
        (
            "[[$ x [[eref e1]] y $]]",
            "<p><span class=\"math-inline\">$x  y$</span></p>",
        ),
        (
            "[[$ x ((bibcite b1)) y $]]",
            "<p><span class=\"math-inline\">$x  y$</span></p>",
        ),
        (
            "[[$ x [[user alice]] y $]]",
            "<p><span class=\"math-inline\">$x  y$</span></p>",
        ),
        (
            "[[$ x [[button edit]] y $]]",
            "<p><span class=\"math-inline\">$x  y$</span></p>",
        ),
        (
            "[[$ x || y $]]",
            "<p><span class=\"math-inline\">$x || y$</span></p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source:?}");
    }
}

#[test]
fn footnote_state_survives_math_placeholder_elision() {
    let html = render("[[$ x [[footnote]]fn[[/footnote]] y $]]");
    assert!(
        html.contains("<span class=\"math-inline\">$x y$</span>"),
        "{html}"
    );
    assert!(html.contains("class=\"footnotes-footer\""), "{html}");
    assert!(html.contains("1</a>. fn"), "{html}");
    assert!(!html.contains("footnoteref-1\""), "{html}");

    let crossing = render("[[footnote]]a [[$ x[[/footnote]] y $]]");
    assert!(crossing.contains("footnoteref-1"), "{crossing}");
    assert!(crossing.contains(" y $]]"), "{crossing}");
    assert!(crossing.contains("a [[$ x"), "{crossing}");
}

#[test]
fn unresolved_bibcite_remains_visible_in_toc_labels() {
    let html = render("[[toc]]\n\n+ Heading ((bibcite missing))");
    assert!(
        html.contains("Heading Bibliography item missing not found.</a>"),
        "{html}",
    );
    assert!(
        html.contains("Bibliography item <em>missing</em> not found."),
        "{html}",
    );
}
