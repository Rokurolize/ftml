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

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_html_blocks_break_the_paragraph_only_after_a_finished_line() {
    for (source, paragraphs) in [
        ("a\n[[html]]x[[/html]]", 2),
        ("a\n[[html]]x[[/html]]\n[[html]]y[[/html]]", 3),
        ("a\n[[html]]\n[[html]]\nx\n[[/html]]\nb", 2),
        ("a\n\n[[html]]x[[/html]]", 2),
        ("a _\n[[html]]x[[/html]]", 1),
        ("a [[html]]x[[/html]]", 1),
        ("a\n[[html]]x[[/html]]b", 1),
        ("a\n[[html]]x", 1),
        ("a\n[[html", 1),
        ("a\n[[htmlx]]x[[/html]]", 1),
        ("a\n[[html b]c]]x[[/html]]", 1),
    ] {
        let html = render_wikidot(source);
        assert_eq!(
            html.matches("<p>").count(),
            paragraphs,
            "{source:?}: {html}"
        );
    }

    for literal in [
        "[[code]]\na\n[[html]]x[[/html]]\n[[/code]]",
        "[[form]]\na\n[[html]]x[[/html]]\n[[/form]]",
    ] {
        let mut source = literal.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        assert_eq!(source, literal);
    }
}

#[test]
fn wikidot_module_opener_drops_vertical_tabs_and_form_feeds() {
    let plain = render_wikidot("[[module Rate]]");
    assert!(!plain.contains("[[module"), "{plain}");
    assert_eq!(render_wikidot("[[module Rate]]\u{b}\u{c}"), plain);
    assert!(render_wikidot("[[size 80%]]\u{b}").contains("[[size 80%]]"));
}

#[test]
fn wikidot_heading_error_block_reopens_the_heading_inside_itself() {
    let error_block = |label: &str, id: &str| {
        let html = render_wikidot(label);
        let (before, after) = html.split_once("<div class=\"error-block\">").unwrap();
        assert!(after.starts_with(&format!("<h1 id=\"{id}\">")), "{html}");
        before.to_owned()
    };
    assert_eq!(
        error_block("+ [[button tag]] z", "toc0"),
        "<h1 id=\"toc0\"></h1>"
    );
    assert_eq!(
        error_block("+ b [[button tag]]\nz", "toc0"),
        "<h1 id=\"toc0\"><span>b</span></h1>"
    );
    let untitled = render_wikidot("+* [[button tag]]");
    assert!(
        untitled.starts_with("<div class=\"error-block\"><h1>"),
        "{untitled}"
    );
    let embed = render_wikidot("+ [[embed]]http://x.y[[/embed]]");
    assert!(
        embed.starts_with(
            "<h1 id=\"toc0\"></h1><div class=\"error-block\"><h1 id=\"toc0\">"
        ),
        "{embed}"
    );
    let twice = render_wikidot("+ [[button tag]] a [[button tag]] b");
    assert_eq!(twice.matches("<h1 id=\"toc0\">").count(), 3, "{twice}");
    assert_eq!(twice.matches("<div class=\"error-block\">").count(), 2);
}

#[test]
fn wikidot_line_break_quote_and_math_edges_match_the_reference() {
    for (source, expected) in [
        (
            " _\n====",
            "<p><br />\n<br /></p><div class=\"content-separator\" style=\"display: none:\"></div>",
        ),
        ("{{ _\n}}", "<p><tt><br /></tt></p>"),
        ("[[span]] _\nb[[/span]]", "<p><span><br />\nb</span></p>"),
        ("* `` _\n''", "<ul>\n<li>&#8220;<br />\n&#8221;</li>\n</ul>"),
        (
            "* `` _\nb _\n''",
            "<ul>\n<li>&#8220;<br />\nb<br />\n&#8221;</li>\n</ul>",
        ),
        ("* ``\n''", "<ul>\n<li>``</li>\n</ul><p>''</p>"),
        (
            "[[[sandbox:page|a [[span]]b[[/span]]]]]",
            "<p>[[[sandbox:page|a <span>b</span>]]]</p>",
        ),
        (
            "[[[sandbox:page|a [[iftags +x]]b[[/iftags]]]]]",
            "<p><a href=\"/sandbox:page\">a</a></p>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{source:?}");
    }
    assert_eq!(
        render_wikidot("|| [[[$ a || b $]] ||"),
        render_wikidot("|| [[$ a || b $]] ||").replace("<td>", "<td>[")
    );
    let url = render_wikidot("https://example.com/[[[$x$]]");
    assert!(url.contains("href=\"https://example.com/\""), "{url}");
}

#[test]
fn wikidot_rawold_hides_block_pairs_in_heading() {
    assert_eq!(
        render_wikidot("+ ``[[collapsible]]\nb\n[[/collapsible]]`` z"),
        "<h1 id=\"toc0\"><span>[[collapsible]] b [[/collapsible]] z</span></h1>"
    );
    let normal = render_wikidot("+ [[collapsible]]\nb\n[[/collapsible]] z");
    assert!(normal.contains("collapsible-block"), "{normal}");
}

#[test]
fn wikidot_empty_footnoteblock_removes_emptied_inline_containers() {
    for (source, expected) in [
        (
            "[[[sandbox:page|//[[footnoteblock]]//\nz]]]",
            "<p>[[[sandbox:page|<br />\nz]]]</p>",
        ),
        (
            "[[[sandbox:page|--[[footnoteblock]]--\nz]]]",
            "<p>[[[sandbox:page|&#8212;&#8212;<br />\nz]]]</p>",
        ),
        (
            "[[[sandbox:page|##red|[[footnoteblock]]##\nz]]]",
            "<p>[[[sandbox:page|##red|##<br />\nz]]]</p>",
        ),
        (
            "[[[sandbox:page|//[[footnoteblock]]//]]]",
            "<p>[[[sandbox:page|]]]</p>",
        ),
        (
            "[[$[[footnoteblock]]$]]",
            "<p><span class=\"math-inline\">$$</span></p>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{source:?}");
    }
    let with_fn = render_wikidot(
        "[[[sandbox:page|//[[footnoteblock]]//\nz]]]\n[[footnote]]f[[/footnote]]",
    );
    assert!(with_fn.contains("footnotes-footer"), "{with_fn}");
}

#[test]
fn wikidot_heading_footnoteblock_preserves_toc_heading() {
    let with_toc =
        render_wikidot("[[toc]]\n+ [[footnoteblock]][[footnote]]b[[/footnote]]");
    assert!(with_toc.contains("<a href=\"#toc0\"></a>"), "{with_toc}");
    assert!(
        with_toc.contains("<h1 id=\"toc0\"></h1><div class=\"footnotes-footer\">"),
        "{with_toc}"
    );
    let notoc = render_wikidot("+* [[footnoteblock]][[footnote]]b[[/footnote]]");
    assert!(!notoc.contains("<h1"), "{notoc}");
    assert!(
        notoc.starts_with("<div class=\"footnotes-footer\">"),
        "{notoc}"
    );
}

#[test]
fn wikidot_heading_collapsible_keeps_leaked_wrapper_across_scored_span() {
    let plain =
        render_wikidot("+ [[collapsible]]\n[[span_]]b[[/span]]\n[[/collapsible]] z");
    assert!(
        plain.ends_with("</div><span><span>b</span>z</span>"),
        "{plain}"
    );
    let with_next = render_wikidot(
        "+ [[collapsible]]\n[[span_]]b[[/span]]\n[[/collapsible]] z\n\nnext",
    );
    assert!(
        with_next.ends_with("</div><span><span>b</span>z</span><p>next</p>"),
        "{with_next}"
    );
    let unscored =
        render_wikidot("+ [[collapsible]]\n[[span]]b[[/span]]\n[[/collapsible]] z");
    assert!(
        unscored.ends_with("</div><p><span><span>b</span></span></p>\nz"),
        "{unscored}"
    );
}

#[test]
fn wikidot_vanishing_deflist_before_closer_and_scored_div_marker_trim() {
    for (source, expected) in [
        (
            "[[>]]\nx\n: [[/>]]",
            "<div style=\"text-align: right;\">x<br /></div>",
        ),
        (
            "[[=]]\n[http://a b]\n: [[/=]]",
            "<div style=\"text-align: center;\"><a href=\"http://a\">b</a><br /></div>",
        ),
        (
            "[[=]]\n+ h\n[[=image a.png]]\n: [[/=]]",
            "<div style=\"text-align: center;\"><h1 id=\"toc0\"><span>h</span></h1><div class=\"image-container aligncenter\"><img src=\"/local--files/some-page/a.png\" alt=\"a.png\" class=\"image\"></div></div>",
        ),
        (
            "[[div]]\n+ h\nx\n: [[/div]]",
            "<div><h1 id=\"toc0\"><span>h</span></h1>\nx<br />\n</div>",
        ),
        (
            "[[div]]\n+ h\n: a : b[[/div]]",
            "<div><h1 id=\"toc0\"><span>h</span></h1><dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</div>",
        ),
        (
            "[[>]]\nx\n\n: [[/>]]",
            "<div style=\"text-align: right;\"><p>x</p></div>",
        ),
        ("[[div_]]\nx\n: [[/div]]", "<div>x<br />\n:</div>"),
        (
            "[[div_ class=\"c\"]]\n[[html]]x[[/html]]\n# [[/div]]",
            "<div class=\"c\"><iframe src=\"/some-page/html/11f6ad8ec52a2984abaafd7c3b516503785c2072-204651429991967492\" allowtransparency=\"true\" frameborder=\"0\" class=\"html-block-iframe\"></iframe><br />\n#</div>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "{source:?}");
    }
}
