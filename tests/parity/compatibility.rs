use ftml::data::PageInfo;
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};

#[test]
fn repeated_empty_head_crossed_center_collapsibles_stay_bounded() {
    const COUNT: usize = 128;
    let mut source =
        "[[=]]\n[[collapsible]]\nBODY\n[[/=]]\n[[/collapsible]]\n".repeat(COUNT);
    ftml::reset_work();

    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), COUNT);
}

#[test]
fn wikidot_footnoteblock_toc_split_and_math_closer_guard() {
    let page_info = ftml::data::PageInfo::dummy();
    let settings = ftml::settings::WikitextSettings::from_mode(
        ftml::settings::WikitextMode::Page,
        ftml::layout::Layout::Wikidot,
    );
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };
    let toc_after = render("p[[footnote]]f[[/footnote]] [[footnoteblock]][[f<toc]]");
    assert!(
        toc_after.contains("<div id=\"toc\" class=\"floatleft\">")
            && !toc_after.starts_with("<p>"),
        "adjacent toc after footnoteblock should parse without wrapping lead: {toc_after}"
    );
    let math_fnb = render("[[math eq1]]\nx=1\n[[/math]][[footnoteblock]]");
    assert!(
        !math_fnb.contains("math-equation") && math_fnb.contains("[[/math]]"),
        "empty footnoteblock fused to math closer must not close math: {math_fnb}"
    );

    let fnb_hr = render("[[footnoteblock]] \\\n----");
    assert_eq!(fnb_hr, "<p>&#8212;&#8212;</p>");

    let math_head = render("[[math]]\na+b\n[[/math]] +* Hidden");
    assert!(
        math_head.ends_with("<h1><span>Hidden</span></h1>"),
        "single space after [[/math]] lets following heading start a line: {math_head}"
    );
    let math_two_spaces = render("[[math]]\na+b\n[[/math]]  + Head1");
    assert!(
        math_two_spaces.ends_with("<p>+ Head1</p>"),
        "two spaces after [[/math]] keep following heading indented: {math_two_spaces}"
    );
    let math_same_line_math =
        render("[[math]]\na + b\n[[/math]] [[math]]\nc + d\n[[/math]]");
    assert!(
        math_same_line_math.contains("id=\"equation-1\"")
            && !math_same_line_math.contains("id=\"equation-2\"")
            && math_same_line_math.contains("<p>[[math]]<br />"),
        "same-line [[math]] after [[/math]] stays literal: {math_same_line_math}"
    );
    let math_same_line_code =
        render("[[math eq1]]\nx = 1\n[[/math]] [[code]]\nfoo\n[[/code]]");
    assert!(
        !math_same_line_code.contains("class=\"code\"")
            && math_same_line_code.contains("<p>[[code]]<br />"),
        "same-line [[code]] after [[/math]] stays literal: {math_same_line_code}"
    );
    let math_same_line_html =
        render("[[math eq1]]\nx = 1\n[[/math]] [[html]]\n<b>hi</b>\n[[/html]]");
    assert!(
        !math_same_line_html.contains("<iframe")
            && math_same_line_html.contains("<p>[[html]]<br />"),
        "same-line [[html]] after [[/math]] stays literal: {math_same_line_html}"
    );
}

#[test]
fn wikidot_empty_footnoteblock_before_code_and_math_stays_literal() {
    let render = |input: &str| {
        let page_info = ftml::data::PageInfo::dummy();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        let mut text = input.to_owned();
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };
    assert_eq!(
        render(r#"[[footnoteblock title=""]][[code]]inline[[/code]]"#),
        "<p>[[code]]inline[[/code]]</p>"
    );
    assert_eq!(
        render("[[footnoteblock]] [[code]]inline[[/code]]"),
        "<p>[[code]]inline[[/code]]</p>"
    );
    let math = render("[[footnoteblock]][[math]]\nx\n[[/math]]");
    assert!(
        !math.contains("math-equation") && math.contains("<p>[[math]]<br />"),
        "same-line [[math]] after empty [[footnoteblock]] stays literal: {math}"
    );
}

#[test]
fn wikidot_line_rules_match_right_after_a_table_of_contents() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let after_toc = |follower: &str| {
        let mut source = format!("[[toc]]{follower}");
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        html.rsplit_once("</table>").unwrap().1.to_owned()
    };

    for (follower, expected) in [
        ("# b", "<ol>\n<li>b</li>\n</ol>"),
        ("* b", "<ul>\n<li>b</li>\n</ul>"),
        (": t : d", "<dl>\n<dt>t</dt>\n<dd>d</dd>\n</dl>\n"),
        ("----\nz", "<hr><p>z</p>"),
        ("= b\nz", "<p style=\"text-align: center;\">b</p><p>z</p>"),
        (" _", "\n<br />\n<br />\n"),
        ("+ b", "<p>+ b</p>"),
        ("> b", "<p>&gt; b</p>"),
    ] {
        assert_eq!(after_toc(follower), expected, "{follower:?}");
    }

    let mut code = "[[code]]\n[[toc]]* b\n[[toc title=\"x\"]]* b\n[[/code]]".to_owned();
    let literal = code.clone();
    ftml::preprocess_for_layout(&mut code, settings.layout);
    assert_eq!(code, literal);
}
