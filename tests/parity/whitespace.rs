#[test]
fn wikidot_preserves_ascii_padding_on_nonblank_internal_lines() {
    let mut text = "A\n ====\nB\n".to_owned();

    ftml::preprocess_for_layout(&mut text, ftml::layout::Layout::Wikidot);

    assert_eq!(text, "A\n ====\nB");
}

#[test]
fn preserves_indented_markers_exposed_by_document_leading_comment_elision() {
    let mut literal = "[!-- c --]\n * a".to_owned();
    ftml::preprocess_for_layout(&mut literal, ftml::layout::Layout::Wikidot);
    assert_eq!(literal, " * a");

    let mut list = "[!-- c --]\n* a".to_owned();
    ftml::preprocess_for_layout(&mut list, ftml::layout::Layout::Wikidot);
    assert_eq!(list, "* a");

    let mut native = " * a".to_owned();
    ftml::preprocess(&mut native);
    assert_eq!(native, "* a");
}

#[test]
fn character_filter_preserves_a_control_as_a_line_continuation_barrier() {
    let mut text = "A\\\u{0001}\rB".to_owned();

    ftml::preprocess_for_layout(&mut text, ftml::layout::Layout::Wikidot);

    assert_eq!(text, "A\\\u{0001}\nB");
}

#[test]
fn control_barrier_prevents_late_leading_whitespace_trimming() {
    let mut text = "\u{0001}\tA".to_owned();

    ftml::preprocess_for_layout(&mut text, ftml::layout::Layout::Wikidot);

    assert_eq!(text, "\u{0001} A");
}

#[test]
fn wikidot_math_bodies_are_exempt_from_line_continuation() {
    use ftml::layout::Layout;

    let mut wikidot = "a \\\nb\n[[math]]\nx \\\\\ny \\\n[[/math]]\nc \\\nd".to_owned();
    ftml::preprocess_for_layout(&mut wikidot, Layout::Wikidot);
    assert_eq!(wikidot, "a b\n[[math]]\nx \\\\\ny \\\n[[/math]]\nc d");

    let mut unclosed = "[[math]]\nx \\\ny".to_owned();
    ftml::preprocess_for_layout(&mut unclosed, Layout::Wikidot);
    assert_eq!(unclosed, "[[math]]\nx y");

    let mut in_code =
        "[[code]]\n[[math]]\nx \\\ny\n[[/math]]\n[[/code]]\nu \\\nv".to_owned();
    ftml::preprocess_for_layout(&mut in_code, Layout::Wikidot);
    assert_eq!(
        in_code,
        "[[code]]\n[[math]]\nx \\\ny\n[[/math]]\n[[/code]]\nu v"
    );

    let mut native = "[[math]]\nx \\\ny\n[[/math]]".to_owned();
    ftml::preprocess_for_layout(&mut native, Layout::Wikijump);
    assert!(native.contains("x y"), "{native}");
}

#[test]
fn wikijump_math_bodies_keep_latex_row_breaks_at_line_ends() {
    use ftml::layout::Layout;

    let mut text = concat!(
        "a \\\\\nb\n",
        "[[math]]\nw \\\\\nx \\\\\\\ny \\\nz\n[[/math]]\n",
        "[[code]]\n[[math]]\nc \\\\\nd\n[[/math]]\n[[/code]]",
    )
    .to_owned();
    ftml::preprocess_for_layout(&mut text, Layout::Wikijump);
    assert_eq!(
        text,
        concat!(
            "a \\b\n",
            "[[math]]\nw \\\\\nx \\\\y z\n[[/math]]\n",
            "[[code]]\n[[math]]\nc \\d\n[[/math]]\n[[/code]]",
        ),
    );
}

#[test]
fn wikidot_doubles_lone_tab_after_line_math_closer_before_tab_replacement() {
    use ftml::layout::Layout;

    let mut text = "[[math]]\nx\n[[/math]]\t\n\ntail\n".to_owned();
    ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
    let closer_line = text
        .lines()
        .find(|line| line.to_ascii_lowercase().contains("[[/math]]"))
        .expect("math closer line");
    let suffix = closer_line
        .split_once("[[/math]]")
        .or_else(|| closer_line.split_once("[[/MATH]]"))
        .map(|(_, rest)| rest)
        .expect("split closer");
    assert_eq!(
        suffix, "  ",
        "tab doubled then expanded to two spaces: {text:?}"
    );
}

#[test]
fn wikidot_backslash_split_pre_concatlines_blocks_stay_literal() {
    use ftml::data::PageInfo;
    use ftml::layout::Layout;
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;
    use ftml::settings::{WikitextMode, WikitextSettings};

    let info = PageInfo::dummy();
    let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &info, &legacy).into();
        Render::render(&HtmlRender, &tree, &info, &legacy).body
    };

    // 1. [[html]] split by \\\n
    assert_eq!(
        render("[[ht\\\nml]]\n<p>hi</p>\n[[/html]]").trim(),
        "<p>[[html]]<br />\n&lt;p&gt;hi&lt;/p&gt;<br />\n[[/html]]</p>",
    );
    assert_eq!(
        render("[[html]]\n<p>hi</p>\n[[/ht\\\nml]]").trim(),
        "<p>[[html]]<br />\n&lt;p&gt;hi&lt;/p&gt;<br />\n[[/html]]</p>",
    );
    assert_eq!(
        render("[[h\\\nt\\\nml]]\n<p>hi</p>\n[[/html]]").trim(),
        "<p>[[html]]<br />\n&lt;p&gt;hi&lt;/p&gt;<br />\n[[/html]]</p>",
    );
    assert_eq!(
        render("[\\\n[html]]\n<p>hi</p>\n[[/html]]").trim(),
        "<p>[[html]]<br />\n&lt;p&gt;hi&lt;/p&gt;<br />\n[[/html]]</p>",
    );
    assert_eq!(
        render("[[\\\nhtml]]\n<p>hi</p>\n[[/html]]").trim(),
        "<p>[[html]]<br />\n&lt;p&gt;hi&lt;/p&gt;<br />\n[[/html]]</p>",
    );
    assert_eq!(
        render("[[html\\\n]]\n<p>hi</p>\n[[/html]]").trim(),
        "<p>[[html]]<br />\n&lt;p&gt;hi&lt;/p&gt;<br />\n[[/html]]</p>",
    );
    assert_eq!(
        render("[[html]\\\n]\n<p>hi</p>\n[[/html]]").trim(),
        "<p>[[html]]<br />\n&lt;p&gt;hi&lt;/p&gt;<br />\n[[/html]]</p>",
    );
    assert_eq!(
        render("[[html]]\n<p>hi</p>\n[[/\\\nhtml]]").trim(),
        "<p>[[html]]<br />\n&lt;p&gt;hi&lt;/p&gt;<br />\n[[/html]]</p>",
    );

    // 2. [[math]] split by \\\n
    assert_eq!(
        render("[[ma\\\nth]]\nx^2\n[[/math]]").trim(),
        "<p>[[math]]<br />\nx^2<br />\n[[/math]]</p>",
    );
    assert_eq!(
        render("[[math]]\nx^2\n[[/ma\\\nth]]").trim(),
        "<p>[[math]]<br />\nx^2<br />\n[[/math]]</p>",
    );

    // 3. [[form]] split by \\\n
    assert_eq!(
        render("[[fo\\\nrm]]\nfields:\n[[/form]]").trim(),
        "<p>[[form]]<br />\nfields:<br />\n[[/form]]</p>",
    );
    assert_eq!(
        render("[[form]]\nfields:\n[[/fo\\\nrm]]").trim(),
        "<p>[[form]]<br />\nfields:<br />\n[[/form]]</p>",
    );

    // 4. [[iframe]] split by \\\n
    let iframe_html = render("[[if\\\nrame https://example.com]]");
    assert!(
        !iframe_html.contains("<iframe"),
        "split iframe must stay literal: {iframe_html}"
    );
    assert!(
        iframe_html.contains("[[iframe ") && iframe_html.contains("https://example.com"),
        "split iframe should render literal tag and link: {iframe_html}"
    );

    // 5. [[date]] split by \\\n
    assert_eq!(
        render("[[da\\\nte 1700000000]]").trim(),
        "<p>[[date 1700000000]]</p>",
    );
    assert_eq!(
        render("[[date\\\n 1700000000]]").trim(),
        "<p>[[date 1700000000]]</p>",
    );

    // 6. [[iftags]] split by \\\n
    assert_eq!(
        render("[[if\\\ntags -nonexistent]]\nVISIBLE\n[[/iftags]]").trim(),
        "<p>[[iftags -nonexistent]]<br />\nVISIBLE<br />\n[[/iftags]]</p>",
    );
    assert_eq!(
        render("[[iftags -nonexistent]]\nVISIBLE\n[[/if\\\ntags]]").trim(),
        "<p>[[iftags -nonexistent]]<br />\nVISIBLE<br />\n[[/iftags]]</p>",
    );
    assert_eq!(
        render("[[if\\\ntags\n-nonexistent]]\nVISIBLE\n[[/iftags]]").trim(),
        "<p>[[iftags<br />\n-nonexistent]]<br />\nVISIBLE<br />\n[[/iftags]]</p>",
    );

    // 7. Valid post-Concatlines continuations and normal text continuations stay intact
    assert_eq!(
        render("[[di\\\nv]]\nhi\n[[/div]]").trim(),
        "<div><p>hi</p></div>",
    );
    assert_eq!(render("hello \\\nworld").trim(), "<p>hello world</p>",);
    assert!(
        render("[[math]]\nx^2\n[[/math]]").contains("math-equation"),
        "unsplit math block must still parse"
    );
    assert!(
        render("[[iftags -nonexistent]]\nVISIBLE\n[[/iftags]]")
            .trim()
            .eq("<p>VISIBLE</p>"),
        "unsplit iftags block must still evaluate"
    );
}

#[test]
fn wikidot_refcorr108_109_ufffd_raw_ctrl_and_tab_size_parity() {
    use ftml::data::PageInfo;
    use ftml::layout::Layout;
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;
    use ftml::settings::{WikitextMode, WikitextSettings};

    let info = PageInfo::dummy();
    let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &info, &legacy).into();
        Render::render(&HtmlRender, &tree, &info, &legacy).body
    };

    // U+FFFD structural barriers (refcorr108 ak-072..ak-076) and attribute value preservation (ak-085)
    assert_eq!(render("\u{fffd}+ Title"), "<p>+ Title</p>");
    assert_eq!(render("\u{fffd}\u{fffd}+ Title"), "<p>+ Title</p>");
    assert_eq!(render("\u{fffd}* Item"), "<p>* Item</p>");
    assert_eq!(
        render("[[size 120\u{fffd}%]]x[[/size]]"),
        "<p>[[size 120%]]x[[/size]]</p>",
    );
    assert_eq!(
        render("[[div \u{fffd}class=\"a\"]]\nx\n[[/div]]"),
        "<div><p>x</p></div>",
    );
    assert_eq!(
        render("[[div cl\u{fffd}ass=\"a\"]]\nx\n[[/div]]"),
        "<div><p>x</p></div>",
    );
    assert_eq!(
        render("[[div class=\"a\u{fffd}b\"]]\nx\n[[/div]]"),
        "<div class=\"a\u{fffd}b\"><p>x</p></div>",
    );
    assert_eq!(
        render("[[span class=\"a\u{fffd}b\"]]x[[/span]]"),
        "<p><span class=\"a\u{fffd}b\">x</span></p>",
    );
    assert_eq!(
        render("[[div \u{fffd}class=\"a\u{fffd}b\"]]\nx\n[[/div]]"),
        "<div><p>x</p></div>",
    );

    // Authored US (\x1f) stripped and NUL (\x00) converted to space in inline raw spans
    // (refcorr108 ak-078/ak-079, refcorr109 ak-078_ctrl_raw_nul_to_space), while
    // line-continuation barriers and code/rawold controls keep their live behavior.
    assert_eq!(
        render("@@a\u{001f}b@@"),
        "<p><span style=\"white-space: pre-wrap;\">ab</span></p>",
    );
    assert_eq!(
        render("@<a\u{001f}b>@"),
        "<p><span style=\"white-space: pre-wrap;\">ab</span></p>",
    );
    assert_eq!(
        render("@@a\0b@@"),
        "<p><span style=\"white-space: pre-wrap;\">a&#32;b</span></p>",
    );
    assert_eq!(
        render("@<a\0b>@"),
        "<p><span style=\"white-space: pre-wrap;\">a&#32;b</span></p>",
    );
    assert_eq!(render("``a\0b``"), "<p>ab</p>");
    assert_eq!(
        render("[[code]]\na\0b\n[[/code]]"),
        "<div class=\"code\">\n<pre><code>ab</code></pre></div>",
    );
    assert_eq!(render("@<a\\\nb>@"), "<p>@&lt;ab&gt;@</p>");
    assert_eq!(render("@\\\n@x@@"), "<p>@@x@@</p>");

    // Tab after digit in malformed block head keeps plain ASCII space (refcorr108 ak-088),
    // while valid tabbed size openers still parse.
    assert_eq!(
        render("[[size 120\t%]]x[[/size]]"),
        "<p>[[size 120 %]]x[[/size]]</p>",
    );
    assert_eq!(
        render("[[size\t120%]]x[[/size]]"),
        "<p><span style=\"font-size:120%;\">x</span></p>",
    );
    assert_eq!(
        render("[[size 120%\t]]x[[/size]]"),
        "<p><span style=\"font-size:120%;\">x</span></p>",
    );
}

#[test]
fn wikidot_continuation_singleline_div_and_iframe_parity() {
    use ftml::data::PageInfo;
    use ftml::layout::Layout;
    use ftml::render::Render;
    use ftml::render::html::HtmlRender;
    use ftml::settings::{WikitextMode, WikitextSettings};

    let info = PageInfo::dummy();
    let legacy = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &info, &legacy).into();
        Render::render(&HtmlRender, &tree, &info, &legacy).body
    };

    for (name, source, expected) in [
        (
            "refcorr183::i410-min-singleline-div",
            "a\\\n[[div class=\"d\"]]x[[/div]]",
            "<p>a[[div class=&quot;d&quot;]]x[[/div]]</p>",
        ),
        (
            "refcorr183::i410-min-singleline-div-scored",
            "a\\\n[[div_ class=\"d_\"]]x[[/div]]",
            "<p>a[[div_ class=&quot;d_&quot;]]x[[/div]]</p>",
        ),
        (
            "refcorr183::i410-var-style-singleline-div",
            "a\\\n[[div style=\"color:red\"]]x[[/div]]",
            "<p>a[[div style=&quot;color:red&quot;]]x[[/div]]</p>",
        ),
        (
            "refcorr183::i410-var-div-then-span-on-line",
            "a\\\n[[div class=\"d\"]][[span]]x[[/span]]",
            "<p>a[[div class=&quot;d&quot;]]<span>x</span></p>",
        ),
        (
            "control-unclosed-standalone-div",
            "a\\\n[[div class=\"d\"]]",
            "<p>a [[div class=&quot;d&quot;]]</p>",
        ),
        (
            "refcorr303::rc303-09-unclosed-continued-div-with-body",
            "foo\\\n[[div]]\n[[span_]]bar[[/span]]\n[[/div]]\n\nbaz\\\n[[div]]\nunclosed",
            "<p>foo[[div]]<span>bar</span>[[/div]]</p><p>baz[[div]]<br />\nunclosed</p>",
        ),
        (
            "refcorr115::ao4-z2-concat-vs-iframe",
            "[[iframe \\\nhttps://example.com]]",
            "<p>[[iframe <a href=\"https://example.com\">https://example.com</a>]]</p>",
        ),
    ] {
        assert_eq!(render(source).trim(), expected, "{name}");
    }

    let multiline_div = render("a\\\n[[div class=\"d\"]]\nx\n[[/div]]");
    assert!(
        multiline_div.contains("<div class=\"d\">"),
        "multiline div control must remain a block: {multiline_div}"
    );
    let attr_iframe = render("[[iframe https://example.com \\\nwidth=\"100\"]]");
    assert!(
        attr_iframe.contains("<iframe "),
        "attribute-line continuation inside iframe must still render iframe: {attr_iframe}"
    );
}

#[test]
fn wikidot_continuation_before_footnote_and_non_nesting_math() {
    use ftml::prelude::*;
    use ftml::render::html::HtmlRender;

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut text = source.to_string();
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let fn_out = render("x\\\n[[footnote]]f[[/footnote]]");
    assert!(
        fn_out.contains("<p>x<sup class=\"footnoteref\">"),
        "continuation before footnote should join and trim space: {fn_out}"
    );
    let math_out = render("[[math]]\nx\n[[/math]]\\\n[[math]]\ny\n[[/math]]");
    assert!(
        math_out.contains("\\begin{align} x [[/math]]\\ [[math]] y \\end{align}"),
        "continued math blocks must not nest: {math_out}"
    );
}

#[test]
fn wikidot_heading_continuation_before_div_and_html_and_math_before_code() {
    let render = |source: &str| {
        use ftml::render::Render;
        let mut text = source.to_string();
        let page_info = ftml::data::PageInfo::dummy();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokens = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };
    assert_eq!(
        render("+* Head 1\\\n[[div_]]\nbody\n[[/div]]\n\nafter"),
        "<h1><span>Head 1[[div_]]</span></h1><p>body<br />\n[[/div]]</p><p>after</p>"
    );
    assert_eq!(
        render("++* Subhead\\\n[[div class=\"x\"]]\nbody\n[[/div]]"),
        "<h2><span>Subhead[[div class=&quot;x&quot;]]</span></h2><p>body<br />\n[[/div]]</p>"
    );
    assert_eq!(
        render("+* Head 1 \\\n[[div_]]\nbody\n[[/div]]"),
        "<h1><span>Head 1 [[div_]]</span></h1><p>body<br />\n[[/div]]</p>"
    );
    let html_after_head = render("+ Head\\\n[[html]]\n<b>x</b>\n[[/html]]");
    assert!(
        html_after_head.contains("</h1>\n<p><iframe ")
            || html_after_head.contains("</h1><p><iframe "),
        "heading continuation before html block should not insert leading <br />: {html_after_head}"
    );
    let math_before_code =
        render("[[math e1]]\nx^2\n[[/math]]\\\n[[code]]\ncode\n[[/code]]");
    assert!(
        math_before_code.contains("<p>[[math e1]]<br />\nx^2<br />\n[[/math]]</p>")
            && math_before_code.contains("<div class=\"code\">"),
        "math closer continued into code block should keep math literal: {math_before_code}"
    );
}

#[test]
fn wikidot_unclosed_comment_code_and_math_continuations_join() {
    let render = |source: &str| {
        use ftml::render::Render;
        let mut text = source.to_string();
        let page_info = ftml::data::PageInfo::dummy();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokens = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };
    assert_eq!(render("a\\\n[!-- uncl"), "<p>a[!&#8212; uncl</p>");
    assert_eq!(render("a\\\n[!-- c --]\nb"), "<p>ab</p>");
    assert_eq!(
        render("---- \\\n[[code]]\nuncl"),
        "<p>&#8212;&#8212; [[code]]<br />\nuncl</p>"
    );
    assert_eq!(
        render("+ Head\\\n[[math]]\nuncl"),
        "<h1 id=\"toc0\"><span>Head[[math]]</span></h1><p>uncl</p>"
    );
}

#[test]
fn wikidot_continued_math_closer_with_trailing_text_stays_protected() {
    let render = |source: &str| {
        use ftml::render::Render;
        let mut text = source.to_string();
        let page_info = ftml::data::PageInfo::dummy();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            ftml::layout::Layout::Wikidot,
        );
        ftml::preprocess_for_layout(&mut text, settings.layout);
        let tokens = ftml::tokenize(&text);
        let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };
    let html = render("a \\\n[[math e1]]\nx=1\n[[/math]] plain");
    assert!(
        html.contains("id=\"equation-1\"") && html.contains("<p>a</p>"),
        "continued math with trailing text on closer should still form math block: {html}"
    );
    let math_tab_tabview = render(
        "[[math eq1]]\nx = 1\n[[/math]]\t[[tabview]]\n[[tab A]]\nhi\n[[/tab]]\n[[/tabview]]",
    );
    assert!(
        !math_tab_tabview.contains("yui-navset")
            && math_tab_tabview.contains("<p>[[tabview]]<br />"),
        "tab after [[/math]] keeps [[tabview]] literal: {math_tab_tabview}"
    );
    let fused_code = render(
        "[[code type=\"html\"]]\n<b>x</b>\n[[/code]]\\\n[[code]]\n[[/code]]**tail**",
    );
    assert!(
        !fused_code.contains("class=\"code\"")
            && fused_code.contains("[[/code]][[code]]"),
        "continued unclosed code closer must stay joined and literal: {fused_code}"
    );
    let hr_html = render("----\\\n[[html]]\n<b>hi</b>\n[[/html]]");
    assert!(
        hr_html.contains("<hr") && hr_html.contains("<iframe"),
        "continued horizontal rule before [[html]] renders <hr>: {hr_html}"
    );
    let tbl_html = render("|| a || b || \\\n[[html]]\n<b>hi</b>\n[[/html]]");
    assert!(
        tbl_html.contains("wiki-content-table")
            && !tbl_html.contains("<br />")
            && tbl_html.contains("<iframe"),
        "continued simple table before [[html]] omits stray <br />: {tbl_html}"
    );
}
