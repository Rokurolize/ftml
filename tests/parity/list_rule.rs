use ftml::data::PageInfo;
use ftml::layout::Layout;
use ftml::settings::{WikitextMode, WikitextSettings};

#[test]
fn wikidot_quoted_list_underscore_continuation_stays_at_same_depth() {
    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = ftml::tokenize(&text);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    }

    let same_depth =
        render("> Intro\n> # Item 1 _\n> Cont 1 _\n> Cont 2\n> # Item 2\n> Outro\n");
    assert_eq!(
        same_depth.matches("<blockquote>").count(),
        1,
        "{same_depth}"
    );
    assert_eq!(same_depth.matches("<ol>").count(), 1, "{same_depth}");
    assert_eq!(
        same_depth,
        "<blockquote><p>Intro</p><ol>\n<li>Item 1<br />\nCont 1<br />\nCont 2</li>\n<li>Item 2</li>\n</ol><p>Outro</p></blockquote>"
    );

    let depth_two = render(">> # Item 1 _\n>> Cont 1\n>> # Item 2\n");
    assert_eq!(depth_two.matches("<blockquote>").count(), 2, "{depth_two}");
    assert_eq!(depth_two.matches("<ol>").count(), 1, "{depth_two}");

    let shallower = render(">> # Item 1 _\n> Shallower\n");
    assert_eq!(
        shallower,
        "<blockquote><blockquote><ol>\n<li>Item 1<br /></li>\n</ol></blockquote><p>Shallower</p></blockquote>"
    );

    let deeper = render("> # Item 1 _\n>> Deeper\n");
    assert_eq!(
        deeper,
        "<blockquote><ol>\n<li>Item 1<br /></li>\n</ol><blockquote><p>Deeper</p></blockquote></blockquote>"
    );

    let unquoted = render("> # Item 1 _\nUnquoted\n");
    assert_eq!(
        unquoted,
        "<blockquote><ol>\n<li>Item 1<br /></li>\n</ol></blockquote><p>Unquoted</p>"
    );

    let across_bare_quote = render("> * Item 1 _\n>\n> * Item 2\n");
    assert_eq!(
        across_bare_quote,
        "<blockquote><ul>\n<li>Item 1<br />\n* Item 2</li>\n</ul></blockquote>"
    );

    let blank_after_continued = render("> # Item 1 _\n> Cont 1\n\n> Separate\n");
    assert_eq!(
        blank_after_continued,
        "<blockquote><ol>\n<li>Item 1<br />\nCont 1</li>\n</ol></blockquote><blockquote><p>Separate</p></blockquote>"
    );
}

#[test]
fn wikidot_aligned_images_in_blockquotes_and_lists_match_parity() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        ftml::render::Render::render(
            &ftml::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    };

    for head in ["=image", "<image", ">image", "f<image", "f>image"] {
        let quote = render(&format!("> [[{head} https://example.com/a.png]]\n> text"));
        assert!(!quote.contains("<br />"), "{head}: {quote}");
        assert!(quote.contains("<p>text</p>"), "{head}: {quote}");

        let item = render(&format!("* item [[{head} https://example.com/a.png]] text"));
        assert!(item.contains("<li>item\n<div "), "{head}: {item}");
        assert!(item.contains("</div>\ntext</li>"), "{head}: {item}");
        assert!(!item.contains("<p>text</p>"), "{head}: {item}");

        let two = render(&format!(
            "* [[{head} https://example.com/a.png]] mid [[f>image https://example.com/b.png]] end"
        ));
        assert!(two.contains("<li>\n<div "), "{head}: {two}");
        assert!(two.contains("</div>\n<p>mid</p>\n<div "), "{head}: {two}");
        assert!(two.contains("</div>\nend</li>"), "{head}: {two}");
    }
}

#[test]
fn wikidot_list_item_scored_and_plain_div_openers_preserve_list_shell() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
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

    assert_eq!(render("* [[div]]\nx\n[[/div]]"), "<p>x</p>");
    assert_eq!(
        render("* [[div class=\"foo\"]]\nx\n[[/div]]"),
        "<ul>\n<li>\n<div class=\"foo\"></div></li>\n</ul><p>x</p>"
    );
    assert_eq!(
        render("* [[div_]]\nx\n[[/div]]"),
        "<ul>\n<li>\n<div>x</div></li>\n</ul>"
    );
    assert_eq!(
        render("* [[div_ class=\"foo\"]]\nx\n[[/div]]"),
        "<ul>\n<li>\n<div class=\"foo\">x</div></li>\n</ul>"
    );
    assert_eq!(
        render("* a [[div_]]\nx\n[[/div]]"),
        "<ul>\n<li>a\n<div>x</div></li>\n</ul>"
    );
    assert_eq!(
        render("# a [[div_]]\nc\n[[/div]]\n# b"),
        "<ol>\n<li>a\n<div>c</div></li>\n<li>b</li>\n</ol>"
    );
    assert_eq!(
        render(": t1 : [[span_]]x[[/span]]\n[[note]]\nn\n[[/note]]\n: t2 : y"),
        "<dl>\n<dt>t1</dt>\n<dd><span>x</span><div class=\"wiki-note\"></div></dd>\n</dl>\n<p>n</p><br />\n<dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n"
    );
    assert_eq!(
        render("* [[div_]]\nx\ny\n[[/div]]"),
        "<ul>\n<li>\n<div>x</div></li>\n</ul>\ny"
    );
    assert_eq!(
        render("# [[div_]]\nx\n[[/div]]"),
        "<ol>\n<li>\n<div>x</div></li>\n</ol>"
    );
    assert_eq!(
        render("* [[div_]]\n* x\n[[/div]]"),
        "<ul>\n<li>\n<div>* x</div></li>\n</ul>"
    );
    assert_eq!(
        render("* [[div_]]\nx\n* y\n[[/div]]"),
        "<ul>\n<li>\n<div>x</div></li>\n<li>y</li>\n</ul>"
    );
}

/// Refcorr108 (`ak-064`): multiline `[[embed]]` in a native list item leaves the list unclosed.
#[test]
fn wikidot_refcorr108_multiline_embed_leaves_native_list_unclosed() {
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess(&mut text);
        let tokens = ftml::tokenize(&text);
        let page = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let (tree, _) = ftml::parse(&tokens, &page, &settings).into();
        use ftml::render::Render;
        ftml::render::html::HtmlRender
            .render(&tree, &page, &settings)
            .body
    };
    assert_eq!(
        render("* [[embed]]\n[[/embed]]"),
        "<ul>\n<li><div class=\"error-block\">Sorry, no match for the embedded content.</div>\n"
    );
    assert_eq!(
        render("* [[embed]][[/embed]]"),
        "<ul>\n<li><div class=\"error-block\">Sorry, no match for the embedded content.</div></li>\n</ul>"
    );
    assert_eq!(
        render("* [[embed]]\n[[/embed]]\n* b"),
        "<ul>\n<li><div class=\"error-block\">Sorry, no match for the embedded content.</div>\n<ul>\n<li>b</li>\n</ul>"
    );
}

#[test]
fn wikidot_scored_alias_prespan_eof_and_crossed_containers() {
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokens = ftml::tokenize(&text);
        let page = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let (tree, _) = ftml::parse(&tokens, &page, &settings).into();
        use ftml::render::Render;
        ftml::render::html::HtmlRender
            .render(&tree, &page, &settings)
            .body
    };
    // EOF scored anchor void-block list suppression
    assert_eq!(
        render("* li1 [[a_ href=\"#a1\"]]\n----\n[[/a]]"),
        "* li1 <a href=\"#a1\"></a><hr>"
    );
    // Pre-Span heading/hr/clearfloat after scored alias terminates list run
    assert_eq!(
        render("* item1 [[span_]]x[[/span]]\n+* H\n* item2"),
        "<ul>\n<li>item1 <span>x</span><h1><span>H</span></h1></li>\n</ul><ul>\n<li>item2</li>\n</ul>"
    );
    assert_eq!(
        render("* i1 [[span_]]x[[/span]]\n----\n* i2"),
        "<ul>\n<li>i1 <span>x</span><hr></li>\n</ul><ul>\n<li>i2</li>\n</ul>"
    );
    assert_eq!(
        render("# li1 [[a_ href=\"#a1\"]]\n----\n~~~~\n[[/a]]"),
        "<ol>\n<li>li1 <a href=\"#a1\"></a><hr></li>\n</ol><div style=\"clear:both; height: 0px; font-size: 1px\"></div>"
    );
    // Crossed unscored div/note/blockquote after scored alias
    assert_eq!(
        render("* a [[a_ href=\"https://example.com\"]]b[[/a]]\n\n[[div]]\nx\n[[/div]]"),
        "<ul>\n<li>a <a href=\"https://example.com\">b</a></li>\n</ul><p>x</p>"
    );
    assert_eq!(
        render("* li1\n[[a_ href=\"https://example.com\"]]\n> quoted\n[[/a]]\n\nend"),
        "<ul>\n<li>li1<a href=\"https://example.com\"></a></li>\n</ul><p>quoted</p>\nend"
    );
    // Backslash-continued multiline scored anchor inside native list item
    assert_eq!(
        render(
            "* item 1\\\n[[a_ href=\"https://example.com\"]]\nin-a\n[[/a]]\n\n[[code]]\nline 1\n[[/code]]"
        ),
        "<ul>\n<li>item 1<a href=\"https://example.com\">in-a</a><div class=\"code\">\n<pre><code>line 1</code></pre></div></li>\n</ul>"
    );
    assert_eq!(
        render(
            "* li1\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n\nend"
        ),
        "<ul>\n<li>li1 <a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2></li>\n</ul><hr>end",
    );
    assert_eq!(
        render(
            "* li1\n[[a_ href=\"https://example.com\"]]\n++ Head\n~~~~\n[[/a]]\n\nend"
        ),
        "<ul>\n<li>li1 <a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2></li>\n</ul><div style=\"clear:both; height: 0px; font-size: 1px\"><a href=\"https://example.com\"></a></div>\nend",
    );
    assert_eq!(
        render(
            "# li1\n[[a_ href=\"https://example.com/1\"]]\n++ H1\n[[/a]]\n[[a_ href=\"https://example.com/2\"]]\n++ H2\n----\n[[/a]]\n\nend"
        ),
        "<ol>\n<li>li1 <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>H1</span></a></h2><h2 id=\"toc1\"><a href=\"https://example.com/2\"><span>H2</span></a></h2></li>\n</ol><hr>end",
    );

    assert_eq!(
        render(
            "* a\n[[a_ href=\"https://example.com\"]]\n[[a_ href=\"https://example.com\"]]b[[/a]] x\n[[/a]]\n[[div]]\ny\n[[/div]]"
        ),
        "<ul>\n<li>a<a href=\"https://example.com\"></a><a href=\"https://example.com\">b</a> x</li>\n</ul><p>y</p>",
    );
    assert_eq!(
        render(
            "# a\n[[a_ href=\"https://example.com\"]]\n[[a_ href=\"https://example.com\"]]b[[/a]] x\n[[/a]]\n\n~~~~"
        ),
        "<ol>\n<li>a<a href=\"https://example.com\"></a><a href=\"https://example.com\">b</a> x<div style=\"clear:both; height: 0px; font-size: 1px\"></div></li>\n</ol>",
    );
    assert_eq!(
        render(
            "[[a href=\"#a0\"]]\n* [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n[[div]]\nd\n[[/div]]\n[[/a]]"
        ),
        "<p><a href=\"#a0\"></a></p><ul>\n<li><a href=\"#a0\"></a><a href=\"#a0\"></a><a href=\"#u\">ua</a> <a href=\"#k\">sa</a></li>\n</ul><p>d</p><br />\n",
    );
    // Unscored outer anchor wrapping [[code]] + list item whose first nested
    // anchor chain ends in scored [[a_]] before EOF [[/a]] keeps `# ` literal.
    let rc326_15 = render(
        "[[a href=\"#a0\"]]\n[[code]]\nx = 1\n[[/code]]\n# [[a_ href=\"#k\"]]sa[[/a]]\n[[/a]]",
    );
    assert!(
        !rc326_15.contains("<ol>") && rc326_15.contains("<br />\n# "),
        "expected literal `# ` after code inside outer anchor, got: {rc326_15}"
    );
    // Negative control: first nested anchor chain is unscored (sibling [[a_]] follows).
    let sibling_after_code = render(
        "[[a href=\"#a0\"]]\n[[code]]\nx = 1\n[[/code]]\n# [[a href=\"#u\"]]ua[[/a]] [[a_ href=\"#k\"]]sa[[/a]]\n[[/a]]",
    );
    assert!(
        sibling_after_code.contains("<ol>\n<li>"),
        "expected `<ol><li>` when first nested anchor is unscored, got: {sibling_after_code}"
    );
    // Native lists ending in scored [[span_]]...[[/span]] at EOF stay literal.
    assert_eq!(
        render("# bar\n# [[span_]]baz[[/span]]"),
        "# bar<br />\n# <span>baz</span>",
    );
    assert_eq!(render("* [[span_]]x[[/span]]"), "* <span>x</span>");
}
