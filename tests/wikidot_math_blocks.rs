use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::ParseError;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::Element;
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("wikidot-math-blocks"),
        category: None,
        site: Cow::Borrowed("compatibility"),
        title: Cow::Borrowed("Wikidot math blocks"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: vec![],
        language: Cow::Borrowed("en"),
    }
}

fn render(source: &str) -> (String, Vec<ParseError>) {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    (html, errors)
}

#[test]
fn complete_v7_math_family_matches_live_dom_and_recovery() {
    let cases = [
        (
            "math-canonical-valid",
            "[[math]]\nv7 body\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} v7 body \\end{equation}</div>",
            ),
        ),
        ("math-incomplete-opening", "[[math", "<p>[[math</p>"),
        (
            "math-case-variation-name",
            "[[MATH]]\nv7 body\n[[/MATH]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} v7 body \\end{equation}</div>",
            ),
        ),
        (
            "math-whitespace-control",
            "[[math]]\nalpha\tbeta\u{00A0}gamma\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} alpha beta&#160;gamma \\end{equation}</div>",
            ),
        ),
        (
            "math-boundary",
            "start-[[math]]\nv7 body\n[[/math]]-middle\n\n[[math]]\nend\n[[/math]]",
            concat!(
                "<p>start-[[math]]<br />\nv7 body<br />\n[[/math]]-middle</p>",
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} end \\end{equation}</div>",
            ),
        ),
        (
            "math-serialization-source-preservation",
            "[[math]]\nserialized body\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} serialized body \\end{equation}</div>",
            ),
        ),
        (
            "math-text-renderer-relevance",
            "[[math]]\nvisible text\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} visible text \\end{equation}</div>",
            ),
        ),
        (
            "math-missing-close",
            "[[math]]\nunterminated body",
            "<p>[[math]]<br />\nunterminated body</p>",
        ),
        (
            "math-nesting-same-feature",
            "[[math]]\n[[math]]\nnested\n[[/math]]\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} [[math]] nested \\end{equation}</div>",
                "<p>[[/math]]</p>",
            ),
        ),
        (
            "math-nesting-different-feature",
            "[[math]]\n[[bold]]nested[[/bold]]\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} [[bold]]nested[[/bold]] \\end{equation}</div>",
            ),
        ),
        (
            "math-invalid-overlap",
            "[[math]]\nouter [[bold]]inner\n[[/math]][[/bold]]",
            "<p>[[math]]<br />\nouter [[bold]]inner<br />\n[[/math]][[/bold]]</p>",
        ),
        (
            "math-duplicate-arguments",
            "[[math v7arg=\"one\" v7arg=\"two\"]]\nv7 body\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} v7 body \\end{equation}</div>",
            ),
        ),
        (
            "math-empty-arguments",
            "[[math v7arg=\"\"]]\nv7 body\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} v7 body \\end{equation}</div>",
            ),
        ),
        (
            "math-unknown-argument",
            "[[math v7UnknownArgument=\"x\"]]\nv7 body\n[[/math]]",
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">",
                "\\begin{equation} v7 body \\end{equation}</div>",
            ),
        ),
        (
            "math-quote-variation",
            "[[math v7arg='single quoted' data-v7=unquoted]]\nv7 body\n[[/math]]",
            concat!(
                "<p>[[math v7arg='single quoted' data-v7=unquoted]]<br />\n",
                "v7 body<br />\n[[/math]]</p>",
            ),
        ),
    ];

    for (property, source, expected) in cases {
        let (html, _) = render(source);
        assert_eq!(html, expected, "{property}");
    }
}

#[test]
fn malformed_and_bare_math_heads_remain_literal() {
    for source in [
        "[[math invalid-name]]\nbody\n[[/math]]",
        "[[math name=bare]]\nbody\n[[/math]]",
        "[[math name=bare name=\"quoted\"]]\nbody\n[[/math]]",
        "[[math name=\"unterminated]]\nbody\n[[/math]]",
        "[[math name='single quoted']]\nbody\n[[/math]]",
    ] {
        let (html, _) = render(source);
        assert!(!html.contains("math-equation"), "{source:?}: {html}");
        assert!(html.contains("[[math"), "{source:?}: {html}");
        assert!(html.contains("[[/math]]"), "{source:?}: {html}");
    }
}

#[test]
fn formula_wikitext_stays_inert_and_html_escaped() {
    let source = concat!(
        "[[math probe=\"ignored\"]]\n",
        "[[include :system:danger]] [[html]]<script>alert(1)</script>[[/html]]\n",
        "[[/math]]",
    );
    let (html, errors) = render(source);

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("math-equation").count(), 1, "{html}");
    assert!(html.contains("[[include :system:danger]]"), "{html}");
    assert!(
        html.contains("[[html]]&lt;script&gt;alert(1)&lt;/script&gt;[[/html]]"),
        "{html}"
    );
    assert!(!html.contains("<script>"), "{html}");
}

#[test]
fn formula_body_preserves_literal_bytes_in_the_math_element() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[math]]\nA  [[bold]]B[[/bold]]\tC\n[[/math]]";
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    let [
        Element::Math {
            name,
            latex_source,
            environment,
            wikidot_block_open_elements,
            wikidot_label_spans,
            ..
        },
    ] = tree.elements.as_slice()
    else {
        panic!("expected one math element, got {:#?}", tree.elements);
    };
    assert!(wikidot_block_open_elements.is_empty());
    assert!(wikidot_label_spans.is_empty());
    assert!(name.is_none());
    assert!(environment.is_none());
    assert_eq!(latex_source, "A  [[bold]]B[[/bold]]\tC");
}

#[test]
fn crossed_owner_waits_for_later_standalone_closer() {
    let source = concat!(
        "[[math]]\nouter [[bold]]inner\n[[/math]][[/bold]]\n\n",
        "AFTER\n\n",
        "[[math duplicate=\"one\" duplicate=\"two\"]]\nlater\n[[/math]]",
    );
    let (html, _) = render(source);

    assert_eq!(html.matches("math-equation").count(), 1, "{html}");
    assert!(html.contains("id=\"equation-1\""), "{html}");
    assert!(!html.contains("id=\"equation-2\""), "{html}");
    assert!(
        html.contains("outer [[bold]]inner [[/math]][[/bold]]"),
        "{html}"
    );
    assert!(
        html.contains(
            "AFTER [[math duplicate=&quot;one&quot; duplicate=&quot;two&quot;]] later"
        ),
        "{html}"
    );
}

#[test]
fn classed_div_owned_by_forward_paired_math_keeps_the_page_body() {
    const EQUATION_PREFIX: &str =
        "\\begin{equation} i [[/math]][[/footnote]] [[math]] y ";
    let page_context = concat!(
        "[[footnote]]\n[[math]]i\n[[/math]][[/footnote]]\n[[math]]\ny\n[[/math]]\n\n",
        "[[div class=\"c\"]]\n",
        "[[footnote]]\n[[math]]\n[[/math]][[/footnote]]\n[[math]]\n[[/math]]\n",
        "[[/div]]",
    );
    let (html, _) = render(page_context);
    assert_eq!(html.matches("math-equation").count(), 1, "{html}");
    assert!(html.contains(EQUATION_PREFIX), "{html}");
    assert!(html.contains("<p>[[/div]]</p>"), "{html}");

    let div_first = concat!(
        "[[div class=\"c\"]]\n",
        "[[footnote]]\n[[math]]i\n[[/math]][[/footnote]]\n[[math]]\ny\n[[/math]]\n\n",
        "[[footnote]]\n[[math]]\n[[/math]][[/footnote]]\n[[math]]\n[[/math]]\n",
        "[[/div]]",
    );
    let (html, _) = render(div_first);
    assert_eq!(html.matches("math-equation").count(), 1, "{html}");
    assert!(html.contains(EQUATION_PREFIX), "{html}");

    let (html, _) = render(
        "[[footnote]]\n[[math]]i\n[[/math]][[/footnote]]\n[[math]]\ny\n[[/math]]\n",
    );
    assert!(html.starts_with("<p>[[footnote]]</p>"), "{html}");
    assert!(html.contains(EQUATION_PREFIX), "{html}");

    let (html, _) = render("[[div class=c]]\n[[footnote]][[/footnote]]\nplain\n[[/div]]");
    assert_eq!(html.matches("math-equation").count(), 0, "{html}");
    assert!(!html.contains("plain"), "{html}");
    assert!(html.contains("footnote-footer"), "{html}");
}

#[test]
fn dense_valid_and_crossed_math_candidates_stay_bounded() {
    const ROW_COUNT: usize = 1_024;
    let mut source = String::new();
    for _ in 0..ROW_COUNT {
        source.push_str("[[math probe=\"x\"]]\nactive\n[[/math]]\n");
        source.push_str("[[math]]\n[[bold]]crossed\n[[/math]][[/bold]]\n");
        source.push_str("[[math probe='malformed value']]\nliteral\n[[/math]]\n");
    }
    ftml::reset_work();

    let (html, _) = render(&source);

    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    let expected = ROW_COUNT * 2;
    assert_eq!(html.matches("math-equation").count(), expected, "{html}");
    assert!(
        html.contains(&format!("id=\"equation-{expected}\"")),
        "{html}"
    );
    assert!(
        !html.contains(&format!("id=\"equation-{}\"", expected + 1)),
        "{html}"
    );
}

#[test]
fn wikidot_math_environment_gate_matches_live_allowlist_and_counter() {
    let environments = [
        "equation",
        "align",
        "gather",
        "eqnarray",
        "multline",
        "split",
        "alignat",
        "gathered",
        "aligned",
        "alignedat",
        "cases",
        "matrix",
        "pmatrix",
        "bmatrix",
        "smallmatrix",
        "array",
        "Bmatrix",
        "vmatrix",
        "Vmatrix",
    ];
    for env in environments {
        let by_type = format!("[[math type=\"{env}\"]]\nx=1\n[[/math]]");
        let (type_html, _) = render(&by_type);
        assert_eq!(
            type_html,
            format!(
                "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{{{env}}} x=1 \\end{{{env}}}</div>"
            ),
            "type={env}"
        );

        let by_body = format!("[[math]]\n\\begin{{{env}}}x=1\\end{{{env}}}\n[[/math]]");
        let (body_html, _) = render(&by_body);
        assert_eq!(
            body_html,
            format!(
                "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{{{env}}} x=1 \\end{{{env}}}</div>"
            ),
            "body={env}"
        );
    }

    let neg = concat!(
        "[[math type=\"flalign\"]]\nx=1\n[[/math]]\n\n",
        "[[math type=\"align \"]]\nx=1\n[[/math]]\n\n",
        "[[math type=\"align*\"]]\nx=1\n[[/math]]\n\n",
        "[[math type=\"a*b\"]]\nx=1\n[[/math]]\n\n",
        "[[math]]\n\\begin{align*}x=1\\end{align*}\n[[/math]]\n\n",
        "[[math type=\"align\"]]\n\\begin{flalign}x=1\\end{flalign}\n[[/math]]\n\n",
        "[[math type=\"equation\"]]\na & b\n[[/math]]",
    );
    let (neg_html, _) = render(neg);
    assert_eq!(
        neg_html,
        concat!(
            "<div class=\"error-block\">Unsupported math environment \"flalign\"</div>",
            "<div class=\"error-block\">Unsupported math environment \"align \"</div>",
            "<span class=\"equation-number\">(3)</span>\n",
            "<div class=\"math-equation\" id=\"equation-3\">\\begin{align} x=1 \\end{align}</div>",
            "<div class=\"error-block\">Unsupported math environment \"ab\"</div>",
            "<span class=\"equation-number\">(5)</span>\n",
            "<div class=\"math-equation\" id=\"equation-5\">\\begin{align} x=1 \\end{align}</div>",
            "<div class=\"error-block\">Unsupported math environment \"flalign\"</div>",
            "<span class=\"equation-number\">(7)</span>\n",
            "<div class=\"math-equation\" id=\"equation-7\">\\begin{align} a &amp; b \\end{align}</div>",
        )
    );
}

#[test]
fn wikidot_math_rejects_latex_include_and_input_commands() {
    for source in [
        "[[math]]\n\\include{x}\n[[/math]]",
        "[[math]]\n\\input{x}\n[[/math]]",
        "[[math]]\n\\INCLUDE{x}\n[[/math]]",
        "[[math]]\nx \\include{x} y\n[[/math]]",
        "[[math]]\n\\include {x}\n[[/math]]",
        "[[math]]\ninclude{x}\n[[/math]]",
        "[[math]]\ninput\t{x}\n[[/math]]",
    ] {
        let (html, errors) = render(source);
        assert!(!errors.is_empty(), "{source:?}: {html}");
        assert!(!html.contains("math-equation"), "{source:?}: {html}");
        assert!(!html.contains("equation-number"), "{source:?}: {html}");
    }

    let (html, errors) = render(concat!(
        "[[math]]\ninclude x\n[[/math]]\n\n",
        "[[math]]\ninput x\n[[/math]]\n\n",
        "[[$ \\include{x} $]]",
    ));
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("math-equation").count(), 2, "{html}");
    assert!(
        html.contains(r#"<span class="math-inline">$\include{x}$</span>"#),
        "{html}"
    );
}
