use ftml::data::PageInfo;
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};

#[test]
fn wikijump_single_bracket_interwiki_resolves_known_prefixes() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let html = render("[wikipedia:Mallard The duck] [https://example.com/ Plain]");
    assert!(
        html.contains(r#"href="https://wikipedia.org/wiki/Mallard">The duck</a>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"href="https://example.com/">Plain</a>"#),
        "{html}"
    );

    let html = render("[nosuchwiki:Mallard The duck]");
    assert!(!html.contains("<a "), "{html}");
}

#[test]
fn wikidot_layout_does_not_weaken_dangerous_single_link_sanitization() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization =
        ftml::tokenize("[javascript:alert(1) XSS] [data:text/html,alert(2) XSS]");
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(!html.contains("[javascript:alert(1) XSS]"), "{html}");
    assert!(html.contains("XSS"), "{html}");
    assert!(html.contains("[data:text/html,alert(2) XSS]"), "{html}");
    assert!(!html.contains("href=\"javascript:"), "{html}");
    assert!(!html.contains("href=\"data:"), "{html}");
}

#[test]
fn wikidot_single_link_labels_with_complete_blocks_do_not_form() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let html = render("[https://example.com/ [[span class=\"c\"]]Y[[/span]] end]");
    assert_eq!(
        html,
        "<p>[<a href=\"https://example.com/\">https://example.com/</a> <span class=\"c\">Y</span> end]</p>",
    );

    for (source, corrupt) in [
        (
            "[https://example.com [[image foo.gif]]]",
            "[[image foo.gif</a>",
        ),
        (
            "[https://example.com/ [[size 120%]]big[[/size]]]",
            "[[size 120%</a>",
        ),
        (
            "[https://example.com/ [[user SomeUser]]]",
            "[[user SomeUser</a>",
        ),
    ] {
        let html = render(source);
        assert!(!html.contains(corrupt), "{source} => {html}");
        assert!(
            html.contains("[<a href=\"https://example.com"),
            "{source} => {html}"
        );
    }

    let html = render("[https://example.com [[div]]A[[/div]]]");
    assert_eq!(
        html,
        "<p><a href=\"https://example.com\">[[div</a>]A[[/div]]]</p>",
    );

    let html = render("[https://example.com/ [[span class=\"c\"]]Y]");
    assert_eq!(
        html,
        "<p><a href=\"https://example.com/\">[[span class=&quot;c&quot;</a>]Y]</p>",
    );
}

#[test]
fn wikidot_described_email_lazy_math_close_and_newline_placeholders() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // #2047 / refcorr258: Mathinline runs before Email in PHP, so complete
    // same-line `[[$...$]]` spans become token placeholders inside the label.
    assert_eq!(
        render("[a@example.com [[$x$]] label]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#lebal \u{fffd}3\u{fffd}</span></p>",
    );
    assert_eq!(
        render("[a@example.com [[$x$]]]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}3\u{fffd}</span></p>",
    );
    assert_eq!(
        render("[[$y$]] [a@example.com [[$x$]] label]"),
        "<p><span class=\"math-inline\">$y$</span> <span class=\"wiki-email\">moc.elpmaxe|a#lebal \u{fffd}4\u{fffd}</span></p>",
    );
    assert_eq!(
        render("[a@example.com [[$x$]] [[$y$]] label]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#lebal \u{fffd}4\u{fffd} \u{fffd}3\u{fffd}</span></p>",
    );
    // Unclosed `[[$` and stray `$]]` are not tokenized by Mathinline.
    assert_eq!(
        render("[a@example.com [[$x]]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#x$[[</span>]</p>",
    );
    assert_eq!(
        render("[a@example.com x$]]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#$x</span>]</p>",
    );
    assert_eq!(
        render("@@raw@@ [a@example.com [[$x$]]]"),
        "<p><span style=\"white-space: pre-wrap;\">raw</span> <span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}4\u{fffd}</span></p>",
    );
    assert_eq!(
        render("p1\n\n[a@example.com [[$x$]]]"),
        "<p>p1</p><p><span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}5\u{fffd}</span></p>",
    );
    // Negative control: ordinary single links still defer to complete inline math.
    assert_eq!(
        render("[http://example.com [[$x$]] label]"),
        "<p>[<a href=\"http://example.com\">http://example.com</a> <span class=\"math-inline\">$x$</span> label]</p>",
    );

    // #2034: Single newline tokens inside described-email labels remain placeholders.
    assert_eq!(
        render("[a@example.com a\nb]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span></p>",
    );
    assert_eq!(
        render("[a@example.com a\nb\nc]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#c\u{fffd}2\u{fffd}b\u{fffd}1\u{fffd}a</span></p>",
    );
    assert_eq!(
        render("x\ny\n[a@example.com a\nb]"),
        "<p>x<br />\ny<br />\n<span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}3\u{fffd}a</span></p>",
    );
    assert_eq!(
        render("p1\n\n[a@example.com a\nb]"),
        "<p>p1</p><p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span></p>",
    );
    assert_eq!(
        render("@@raw@@\n[a@example.com a\nb]"),
        "<p><span style=\"white-space: pre-wrap;\">raw</span><br />\n<span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}3\u{fffd}a</span></p>",
    );
    assert_eq!(
        render("[a@example.com \n]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}1\u{fffd}</span></p>",
    );
    assert_eq!(
        render("[a@example.com a\r\nb]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span></p>",
    );
    assert_eq!(
        render("[a@example.com a\n[[$x$]] b]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#b \u{fffd}4\u{fffd}\u{fffd}1\u{fffd}a</span></p>",
    );
    assert_eq!(
        render("[a@example.com a\nb]\n[c@example.com d\ne]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span><br />\n<span class=\"wiki-email\">moc.elpmaxe|c#e\u{fffd}3\u{fffd}d</span></p>",
    );
    assert_eq!(
        render("[a@example.com a\nb]\n@@raw@@"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}2\u{fffd}a</span><br />\n<span style=\"white-space: pre-wrap;\">raw</span></p>",
    );
    assert_eq!(
        render("[!-- x\ny --]\n[a@example.com a\nb]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}1\u{fffd}a</span></p>",
    );
    assert_eq!(
        render("[a@example.com あ\nい]"),
        "<p><span class=\"wiki-email\">moc.elpmaxe|a#\u{fffd}\u{fffd}\u{fffd}\u{fffd}1\u{fffd}\u{fffd}\u{fffd}\u{fffd}</span></p>",
    );
    assert_eq!(
        render("||[a@example.com [[$x$]] label]||c||"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td><span class=\"wiki-email\">moc.elpmaxe|a#lebal \u{fffd}9\u{fffd}</span></td>\n<td>c</td>\n</tr>\n</table>",
    );
    let twelve_lines = (0..12)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        render(&format!("{twelve_lines}\n[a@example.com a\nb]")).contains(
            "<span class=\"wiki-email\">moc.elpmaxe|a#b\u{fffd}31\u{fffd}a</span>"
        ),
    );
    // Negative controls: paragraph break and empty single-space label still decline.
    assert_eq!(
        render("[a@example.com a\n\nb]"),
        "<p>[<span class=\"wiki-email\">moc.elpmaxe|a#moc.elpmaxe|a</span> a</p><p>b]</p>",
    );
    assert_eq!(
        render("[a@example.com ]"),
        "<p>[<span class=\"wiki-email\">moc.elpmaxe|a#moc.elpmaxe|a</span> ]</p>",
    );
}

#[test]
fn wikidot_stray_size_closer_forms_local_path_single_link() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (source, expected) in [
        (
            "[[/size]][[size 120%]]",
            "<p>[<a href=\"/size]][[size\">120%</a>]</p>",
        ),
        (
            "x[[/size]][[size 120%]]",
            "<p>x[<a href=\"/size]][[size\">120%</a>]</p>",
        ),
        ("[[/size]] label]", "<p>[<a href=\"/size]]\">label</a></p>"),
        (
            "[[/size]]foo label]",
            "<p>[<a href=\"/size]]foo\">label</a></p>",
        ),
        (
            "[[/size_]][[size 120%]]",
            "<p>[<a href=\"/size_]][[size\">120%</a>]</p>",
        ),
        (
            "[[/SIZE]][[size 120%]]",
            "<p>[<a href=\"/SIZE]][[size\">120%</a>]</p>",
        ),
        (
            "[[size 120%]]a[[/size]][[/size]][[size 120%]]",
            "<p><span style=\"font-size:120%;\">a</span>[<a href=\"/size]][[size\">120%</a>]</p>",
        ),
        (
            "[[size bad]]a[[/size]] label]",
            "<p>[[size bad]]a[<a href=\"/size]]\">label</a></p>",
        ),
        (
            "[[/size]][[size 120%]]x[[/size]]",
            "<p>[[/size]]<span style=\"font-size:120%;\">x</span></p>",
        ),
        (
            "[[size 120%]]a[[/size]] label]",
            "<p><span style=\"font-size:120%;\">a</span> label]</p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source}");
    }

    let code_html = render("[[code]]\n[[size 120%]]\n[[/code]]\n[[/size]][[size 120%]]");
    assert!(
        code_html.contains("[<a href=\"/size]][[size\">120%</a>]"),
        "{code_html}",
    );
}

#[test]
fn wikidot_nonexact_footnote_does_not_shield_single_link_or_tabview() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokenization = ftml::tokenize(&preprocessed);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (source, expected) in [
        (
            "[/a [[FOOTNOTE]]x[[/FOOTNOTE]]",
            "<p><a href=\"/a\">[[FOOTNOTE</a>]x[[/FOOTNOTE]]</p>",
        ),
        (
            "[/a [[Footnote]]x[[/Footnote]]",
            "<p><a href=\"/a\">[[Footnote</a>]x[[/Footnote]]</p>",
        ),
        (
            "[/a [[footnote]]x[[/FOOTNOTE]]",
            "<p><a href=\"/a\">[[footnote</a>]x[[/FOOTNOTE]]</p>",
        ),
        (
            "[/a [[FOOTNOTE]]x[[/footnote]]",
            "<p><a href=\"/a\">[[FOOTNOTE</a>]x[[/footnote]]</p>",
        ),
        (
            "[/a [[footnote ]]x[[/footnote]]",
            "<p><a href=\"/a\">[[footnote</a> ]x[[/footnote]]</p>",
        ),
        (
            "[/a [[FOOTNOTE]]x[[/FOOTNOTE]]]",
            "<p><a href=\"/a\">[[FOOTNOTE</a>]x[[/FOOTNOTE]]]</p>",
        ),
        (
            "[/a label [[FOOTNOTE]]x[[/FOOTNOTE]]",
            "<p><a href=\"/a\">label [[FOOTNOTE</a>]x[[/FOOTNOTE]]</p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source}");
    }

    let valid = render("[/a [[footnote]]x[[/footnote]]");
    assert!(
        valid.starts_with("<p>[/a<sup class=\"footnoteref\">"),
        "{valid}",
    );
    assert!(valid.contains("class=\"footnotes-footer\""), "{valid}");

    let valid_with_label = render("[/a label [[footnote]]x[[/footnote]]");
    assert!(
        valid_with_label.starts_with("<p>[/a label<sup class=\"footnoteref\">"),
        "{valid_with_label}",
    );
    assert!(
        valid_with_label.contains("class=\"footnotes-footer\""),
        "{valid_with_label}",
    );

    let valid_extra_bracket = render("[/a [[footnote]]]x[[/footnote]]");
    assert!(
        valid_extra_bracket.starts_with("<p>[/a<sup class=\"footnoteref\">"),
        "{valid_extra_bracket}",
    );

    let tabview = render(
        "[[FOOTNOTE]]\n[[tabview]]\n[[tab a]]\nx\n[[/tab]]\n[[/tabview]]\n[[/FOOTNOTE]]",
    );
    assert!(tabview.contains("class=\"yui-navset\""), "{tabview}");
    assert!(!tabview.contains("class=\"footnoteref\""), "{tabview}");
}

#[test]
fn wikidot_described_url_yields_on_unclosed_inline_math_opener_in_label() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("[https://example.com pre [[$x post]"),
        "<p>[<a href=\"https://example.com\">https://example.com</a> pre [[$x post]</p>",
    );
    assert_eq!(
        render("[*https://example.com pre [[$x post]"),
        "<p>[<a href=\"https://example.com\" target=\"_blank\">https://example.com</a> pre [[$x post]</p>",
    );
    assert_eq!(
        render("[/page pre [[$x post]"),
        "<p>[/page pre [[$x post]</p>",
    );
    assert_eq!(
        render("[https://example.com pre [[[$x post]"),
        "<p>[<a href=\"https://example.com\">https://example.com</a> pre [[[$x post]</p>",
    );
    assert_eq!(
        render("[https://example.com pre $x post]"),
        "<p><a href=\"https://example.com\">pre $x post</a></p>",
    );
    assert_eq!(
        render("[https://example.com pre [[x post]"),
        "<p><a href=\"https://example.com\">pre [[x post</a></p>",
    );
    assert_eq!(
        render("[https://example.com/[[$x label]"),
        "<p><a href=\"https://example.com/[[$x\">label</a></p>",
    );
}

#[test]
fn wikidot_described_url_yields_on_target_inline_math_closer() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("[https://example.com/[[$x$]] label]"),
        "<p>[<a href=\"https://example.com/\">https://example.com/</a><span class=\"math-inline\">$x$</span> label]</p>",
    );
    assert_eq!(
        render("[*https://example.com/[[$x$]] label]"),
        "<p>[<a href=\"https://example.com/\" target=\"_blank\">https://example.com/</a><span class=\"math-inline\">$x$</span> label]</p>",
    );
    assert_eq!(
        render("[/page/[[$x$]] label]"),
        "<p>[/page/<span class=\"math-inline\">$x$</span> label]</p>",
    );
    // REFCORR253 (#681): without an unclosed `[[$` earlier on the same line,
    // described URLs containing `]]` and `$]` / `$]]` are claimed normally.
    assert_eq!(
        render("[https://example.com/a$]] label]"),
        "<p><a href=\"https://example.com/a$]]\">label</a></p>",
    );
    assert_eq!(
        render("[https://example.com/a]] label$]"),
        "<p><a href=\"https://example.com/a]]\">label$</a></p>",
    );
    assert_eq!(
        render("[http://example.com/a]]b foo$]]"),
        "<p><a href=\"http://example.com/a]]b\">foo$</a>]</p>",
    );
    assert_eq!(
        render("[*/a]]b foo$]"),
        "<p><a href=\"/a]]b\" target=\"_blank\">foo$</a></p>",
    );
    // With an unclosed `[[$` earlier on the same line, `$]]` still yields to Mathinline.
    assert_eq!(
        render("[[$ [http://example.com/a]]b foo$]]"),
        "<p><span class=\"math-inline\">$[http://example.com/a]]b foo$</span></p>",
    );
    assert_eq!(
        render("[https://example.com/a$ label]"),
        "<p><a href=\"https://example.com/a$\">label</a></p>",
    );
    assert_eq!(
        render("[https://example.com/a]] label]"),
        "<p><a href=\"https://example.com/a]]\">label</a></p>",
    );
    assert_eq!(
        render("[https://example.com/a]] label$ ]"),
        "<p><a href=\"https://example.com/a]]\">label$</a></p>",
    );
}

#[test]
fn wikidot_described_url_yields_on_earlier_rule_constructs_in_target_or_label() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("[https://example.com/[[date 0]] label]"),
        "<p>[<a href=\"https://example.com/\">https://example.com/</a><span class=\"odate time_0\">01 Jan 1970 00:00</span> label]</p>",
    );
    assert_eq!(
        render("[https://example.com pre [[date 0]] post]"),
        "<p>[<a href=\"https://example.com\">https://example.com</a> pre <span class=\"odate time_0\">01 Jan 1970 00:00</span> post]</p>",
    );
    assert_eq!(
        render("[https://example.com/[[span]]x[[/span]] label]"),
        "<p>[<a href=\"https://example.com/\">https://example.com/</a><span>x</span> label]</p>",
    );
    let footnote_html = render("[https://example.com/[[footnote]]N[[/footnote]] label]");
    assert!(
        footnote_html.contains(
            "<p>[<a href=\"https://example.com/\">https://example.com/</a><sup class=\"footnoteref\">"
        ),
        "{footnote_html}",
    );
    assert!(footnote_html.contains("label]</p>"), "{footnote_html}");
    assert_eq!(
        render("[/page/[[date 0]] label]"),
        "<p>[/page/<span class=\"odate time_0\">01 Jan 1970 00:00</span> label]</p>",
    );
    assert_eq!(
        render("[https://example.com/a][[date 0]] label]"),
        "<p>[<a href=\"https://example.com/a\">https://example.com/a</a>]<span class=\"odate time_0\">01 Jan 1970 00:00</span> label]</p>",
    );
    assert_eq!(
        render("[https://example.com/[[x]] label]"),
        "<p><a href=\"https://example.com/[[x]]\">label</a></p>",
    );
    assert_eq!(
        render("[https://example.com/[[date]] label]"),
        "<p><a href=\"https://example.com/[[date]]\">label</a></p>",
    );
    assert_eq!(
        render("[https://example.com/[[date notanumber]] label]"),
        "<p><a href=\"https://example.com/[[date\">notanumber</a>] label]</p>",
    );
    assert_eq!(
        render("[https://example.com/[[span]]x label]"),
        "<p><a href=\"https://example.com/[[span]]x\">label</a></p>",
    );
}

#[test]
fn wikidot_single_link_live_parity_for_backslashes_spaces_raw_and_trailing_space() {
    let render = |source: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // #2721: backslashes normalize to forward slashes in described, star, and relative URLs.
    assert_eq!(
        render(r#"[https://example.com/a\b\c Backslash]"#),
        r#"<p><a href="https://example.com/a/b/c">Backslash</a></p>"#,
    );
    assert_eq!(
        render(r#"[*https://example.com/a\b StarBS]"#),
        r#"<p><a href="https://example.com/a/b" target="_blank">StarBS</a></p>"#,
    );
    assert_eq!(
        render(r#"[/a\b RelBS]"#),
        r#"<p><a href="/a/b">RelBS</a></p>"#,
    );

    // #2722: multiple spaces and tabs in described URL labels collapse to a single space.
    assert_eq!(
        render("[https://example.com   Example  Text ]"),
        r#"<p><a href="https://example.com">Example Text</a></p>"#,
    );
    assert_eq!(
        render("[https://example.com a\tb]"),
        r#"<p><a href="https://example.com">a b</a></p>"#,
    );

    // #2723: @<...>@ angle-raw runs before described URL parsing.
    assert_eq!(
        render("[https://example.com @<<b>raw</b>>@]"),
        r#"<p>[<a href="https://example.com">https://example.com</a> <span style="white-space: pre-wrap;">&lt;b&gt;raw&lt;/b&gt;</span>]</p>"#,
    );

    // #2747: single-bracket link with trailing space inside [[/ code ]] preserves space before ].
    assert_eq!(
        render("[[ code ]]\nhello\n[[/ code ]]"),
        "<p>[[ code ]]<br />\nhello<br />\n[<a href=\"/\">code</a> ]</p>",
    );
}

#[test]
fn wikidot_single_link_discarded_c0_control_only_labels_still_form_links() {
    let render = |source: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // VT, FF, SOH, BS, FS, and US strip from href and label, while a
    // control-only label still recognizes the bracketed link.
    for ctrl in [
        '\u{000b}', '\u{000c}', '\u{0001}', '\u{0008}', '\u{001c}', '\u{001f}',
    ] {
        assert_eq!(
            render(&format!("[http://a{ctrl} x]")),
            r#"<p><a href="http://a">x</a></p>"#,
            "href control {ctrl:?}",
        );
        assert_eq!(
            render(&format!("[http://a x{ctrl}y]")),
            r#"<p><a href="http://a">xy</a></p>"#,
            "label control {ctrl:?}",
        );
        assert_eq!(
            render(&format!("[http://a {ctrl}]")),
            r#"<p><a href="http://a"></a></p>"#,
            "control-only label {ctrl:?}",
        );
    }

    // Controls: single trailing space without a control still stays literal,
    // double space still forms an empty-label link, and new-tab/non-discarded
    // controls preserve their existing semantics.
    assert_eq!(
        render("[http://a ]"),
        r#"<p>[<a href="http://a">http://a</a> ]</p>"#,
    );
    assert_eq!(render("[http://a  ]"), r#"<p><a href="http://a"></a></p>"#,);
    assert_eq!(
        render("[*http://a \u{000b}]"),
        r#"<p><a href="http://a" target="_blank"></a></p>"#,
    );
    assert_eq!(
        render("[http://a \u{001b}]"),
        "<p><a href=\"http://a\">\u{001b}</a></p>",
    );
    assert_eq!(
        render("[http://a \u{007f}]"),
        "<p><a href=\"http://a\">\u{007f}</a></p>",
    );
}

#[test]
fn wikidot_refcorr75_labeled_link_refused_on_empty_raw_owner() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokenization = ftml::tokenize(&preprocessed);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "1104-labeled-link-refused",
            "[http://x/ @@@@x@@]",
            r#"<p>[<a href="http://x/">http://x/</a> x@@]</p>"#,
        ),
        (
            "1104-labeled-link-three-at-closer",
            "[http://x/ @@@@x@@@]",
            r#"<p>[<a href="http://x/">http://x/</a> x@@@]</p>"#,
        ),
        (
            "1104-labeled-link-four-at-closer",
            "[http://x/ @@@@x@@@@]",
            r#"<p>[<a href="http://x/">http://x/</a> x]</p>"#,
        ),
        (
            "1104-described-email-refused",
            "[mailto:a@b.com @@@@x@@]",
            r#"<p>[<a href="mailto:a@b.com">mailto:a@b.com</a> x@@]</p>"#,
        ),
        (
            "control-labeled-link",
            "[http://x/ x]",
            r#"<p><a href="http://x/">x</a></p>"#,
        ),
        (
            "control-unclosed-double-at",
            "[http://x/ @@x]",
            r#"<p><a href="http://x/">@@x</a></p>"#,
        ),
        (
            "control-unclosed-triple-at",
            "[http://x/ @@@x]",
            r#"<p><a href="http://x/">@@@x</a></p>"#,
        ),
    ];

    for (name, source, expected) in cases {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_described_link_percent_encodes_esc_in_href() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        use ftml::render::Render;
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    for (name, source, expected) in [
        (
            "refcorr109::ak-080_ctrl_url_described_esc",
            "[http://example.com/a\u{1b}b label]",
            "<p><a href=\"http://example.com/a%1Bb\">label</a></p>",
        ),
        (
            "described-esc-new-tab",
            "[*http://example.com/a\u{1b}b label]",
            "<p><a href=\"http://example.com/a%1Bb\" target=\"_blank\">label</a></p>",
        ),
        (
            "control-plain-described",
            "[http://example.com/ab label]",
            "<p><a href=\"http://example.com/ab\">label</a></p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_refcorr257_described_and_double_bracket_links_yield_to_inline_math() {
    let render = |input: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        use ftml::render::Render;
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    for (name, source, expected) in [
        (
            "rc257-05",
            "[http://example.com/[[$x y$]] label]",
            r#"<p>[<a href="http://example.com/">http://example.com/</a><span class="math-inline">$x y$</span> label]</p>"#,
        ),
        (
            "rc257-13",
            "[[http://example.com/[[$x$]] label]]",
            r#"<p>[[<a href="http://example.com/">http://example.com/</a><span class="math-inline">$x$</span> label]]</p>"#,
        ),
    ] {
        assert_eq!(render(source), expected, "{name}");
    }
}

#[test]
fn wikidot_block_star_falls_back_to_new_tab_single_link() {
    let render = |input: &str| {
        let mut source = input.to_string();
        use ftml::prelude::{Layout, PageInfo, WikitextMode, WikitextSettings};
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        use ftml::render::Render;
        ftml::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    for (source, expected) in [
        (
            "[[*https://example.com/b New]]",
            r#"<p>[<a href="https://example.com/b" target="_blank">New</a>]</p>"#,
        ),
        (
            "[[*https://example.com/b]]",
            r#"<p>[[<a href="https://example.com/b" target="_blank">https://example.com/b</a>]]</p>"#,
        ),
        (
            "[[*#anchor New]]",
            r##"<p>[<a href="#anchor" target="_blank">New</a>]</p>"##,
        ),
    ] {
        assert_eq!(render(source), expected, "{source}");
    }
}

/// Companion to the refcorr354 described-email raw-label fixtures: a
/// surplus closer after a raw-labelled described email stays as literal
/// text after the email element.
#[test]
fn wikidot_described_email_raw_label_keeps_residual_closer() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[reader@example.org @@\n@@]]]");
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}1\u{fffd}</span>]]</p>",
    );
}

#[test]
fn wikidot_email_placeholder_counter_divalign() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let counter = |source: &str| {
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let start = html.find('#').expect("email placeholder") + 1;
        let rest = &html[start..];
        let first = rest.find('\u{fffd}').expect("opening fffd") + "\u{fffd}".len();
        let digits = &rest[first..];
        let second = digits.find('\u{fffd}').expect("closing fffd");
        let reversed: String = digits[..second].chars().rev().collect();
        reversed.parse::<usize>().expect("numeric token index")
    };

    assert_eq!(
        counter("[[=]]\ninside\n[[/=]]\n\n[reader@example.org [[$x$]]]"),
        11
    );
    assert_eq!(
        counter("[[<]]\ninside\n[[/<]]\n\n[reader@example.org [[$x$]]]"),
        11
    );
    assert_eq!(
        counter("[[>]]\ninside\n[[/>]]\n\n[reader@example.org [[$x$]]]"),
        11
    );
    assert_eq!(
        counter("[[==]]\ninside\n[[/==]]\n\n[reader@example.org [[$x$]]]"),
        11
    );
    assert_eq!(
        counter(
            "[[ul]]\n[[li]]\n[[=]]\ninside\n[[/=]]\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$nc$]]]"
        ),
        15
    );
    assert_eq!(
        counter(
            "[[ol_]]\n[[li]]\n[[=]]\ninside\n[[/=]]\n[[/li]]\n[[/ol]]\n\n[reader@example.org [[$nc$]]]"
        ),
        14
    );
    assert_eq!(
        counter("[[=]]\n[[=]]\ninside\n[[/=]]\n[[/=]]\n\n[reader@example.org [[$x$]]]"),
        17
    );
    assert_eq!(
        counter("[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]\n\n[reader@example.org [[$x$]]]"),
        18
    );
    assert_eq!(
        counter("[[=]]\n[[=]]\nA\n[[/=]]\n\n[reader@example.org [[$x$]]]"),
        12
    );
    assert_eq!(
        counter("> [[>]]\n> right in bq\n[[/>]]\n\n[reader@example.org [[$x$]]]"),
        13
    );
    assert_eq!(
        counter("> [[>]]\n>> deep\n> back\n[[/>]]\n\n[reader@example.org [[$x$]]]"),
        17
    );
    assert_eq!(
        counter("> plain\n\n> [[>]]\n> inner\n[[/>]]\n\n[reader@example.org [[$x$]]]"),
        17
    );
    assert_eq!(counter("[[=]]\na\n[[/=]]\n\n[reader@example.org x\ny]"), 3);
    assert_eq!(
        counter("[[=]]\na\n[[/=]]\n[[=]]\nb\n[[/=]]\n\n[reader@example.org [[$x$]]]"),
        18
    );
    assert_eq!(
        counter("[[=]]\n@@[[/=]]@@\n[[/=]]\n\n[reader@example.org [[$x$]]]"),
        12
    );
    assert_eq!(
        counter("[[=]]\n@<[[/=]]>@\n[[/=]]\n\n[reader@example.org [[$x$]]]"),
        12
    );
    assert_eq!(
        counter("[!--\n[[=]]\ninside\n[[/=]]\n--]\n\n[reader@example.org [[$x$]]]"),
        3
    );
    assert_eq!(
        counter(
            "[[math]]\n[[=]]\ninside\n[[/=]]\n[[/math]]\n\n[reader@example.org [[$x$]]]"
        ),
        4
    );
    assert_eq!(counter("[[=]]\ninside\n\n[reader@example.org [[$x$]]]"), 6);
    assert_eq!(
        counter(" [[=]]\ninside\n[[/=]]\n\n[reader@example.org [[$x$]]]"),
        7
    );
    assert_eq!(
        counter("[[=]]\ninside[[/=]]\n\n[reader@example.org [[$x$]]]"),
        11
    );
    assert_eq!(
        counter("[[=]]\nbody\n[[/=]]\n: a : b\n\n[reader@example.org [[$x$]]]"),
        16
    );
    assert_eq!(
        counter("[[=]]\nbody\n[[/=]]\n----\n\n[reader@example.org [[$x$]]]"),
        12
    );
    assert_eq!(
        counter(
            "[[a href=\"#x\"]]\n[[=]]\nbody\n[[/=]]\n[[/a]]\n\n[reader@example.org [[$x$]]]"
        ),
        15
    );
    assert_eq!(
        counter("[[=]]\n> a\n[[/=]]\n\n[reader@example.org [[$x$]]]"),
        13
    );
    assert_eq!(
        counter(">[[>]]\n> a\n[[/>]]\n\n[reader@example.org [[$x$]]]"),
        9
    );
    assert_eq!(
        counter("@@> [[>]]@@\n> a\n[[/>]]\n\n[reader@example.org [[$x$]]]"),
        12
    );
    assert_eq!(
        counter(
            "[[=]]\n[[>]]\n[[>]]\na\n[[/>]]\n[[/>]]\n[[/=]]\n[[=]]\n[[/==]]\n\n[reader@example.org [[$x$]]]"
        ),
        25
    );
    assert_eq!(
        counter(
            "[[span]]\n[[==]]\ntext\n[[/==]]\n[[/span]]\n\n[reader@example.org [[$x$]]]"
        ),
        15
    );
}

#[test]
fn wikidot_email_placeholder_counter_block_rewrites() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let counter = |source: &str| {
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let start = html.rfind('#').expect("email placeholder") + 1;
        let rest = &html[start..];
        let first = rest.find('\u{fffd}').expect("opening fffd") + "\u{fffd}".len();
        let digits = &rest[first..];
        let second = digits.find('\u{fffd}').expect("closing fffd");
        let reversed: String = digits[..second].chars().rev().collect();
        reversed.parse::<usize>().expect("numeric token index")
    };

    assert_eq!(
        counter(
            "[[bibliography]]\nintro\n: k1 : Ref\ntail\n[[/bibliography]]\n\n[reader@example.org [[$x$]]]"
        ),
        10
    );
    assert_eq!(
        counter(
            "[[bibliography]]\nhello\nworld\n[[/bibliography]]\n\n[reader@example.org [[$x$]]]"
        ),
        6
    );
    assert_eq!(
        counter(
            "[[bibliography]]\n: k1 : [[$a$]]\n[[/bibliography]]\n\n[reader@example.org [[$x$]]]"
        ),
        8
    );
    assert_eq!(
        counter(
            "[[bibliography]]\n: k1 : Ref1\n: k2 : Ref2\n[[/bibliography]]\n\n[reader@example.org [[$x$]]]"
        ),
        9
    );
    assert_eq!(
        counter("[[bibliography]]\n[[/bibliography]]\n\n[reader@example.org [[$x$]]]"),
        5
    );
    assert_eq!(
        counter("[[bibliography]]\n: k1 : Ref\n\n[reader@example.org [[$x$]]]"),
        10
    );
    assert_eq!(
        counter(
            "[[bibliography]]\n: : Ref\n:k1: Ref\n[[/bibliography]]\n\n[reader@example.org [[$x$]]]"
        ),
        9
    );
    assert_eq!(
        counter(
            "[[span_]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]\n\n[reader@example.org [[$x$]]]"
        ),
        9
    );
    assert_eq!(
        counter("[[div]]\nhello\n[[/div]]\n\n[reader@example.org [[$x$]]]"),
        7
    );
    assert_eq!(
        counter("[[div_]]\nhello\n[[/div]]\n\n[reader@example.org [[$x$]]]"),
        5
    );
    assert_eq!(
        counter(
            "[[div_]]\n [!-- c --]\na\n [!-- d --]\n[[/div]]\n\n[reader@example.org [[$x$]]]"
        ),
        5
    );
    assert_eq!(
        counter("[[div_]]\n|| a ||\n[[/div]]\n\n[reader@example.org [[$x$]]]"),
        5
    );
    assert_eq!(
        counter("[[div_]]\n[[=]]\na\n[[/=]]\n[[/div]]\n\n[reader@example.org [[$x$]]]"),
        7
    );
    assert_eq!(
        counter(
            "[[div]]\na\n[[/div]]\n [!-- c --]\n[[div]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]"
        ),
        11
    );
    assert_eq!(
        counter(
            "[[div]]\n[[div class=\"a\n[[/div]]\n\"]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]"
        ),
        9
    );
    assert_eq!(
        counter(
            "[[div]]\n[[div class=\"a[[/div]]\n\"]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]"
        ),
        9
    );
    assert_eq!(
        counter("|| [[div_]]\na\n[[/div]] ||\n\n[reader@example.org [[$x$]]]"),
        11
    );
    assert_eq!(
        counter("* [[div_]]\na\n[[/div]]\n\n[reader@example.org [[$x$]]]"),
        9
    );
    assert_eq!(
        counter(
            "[[div class=\"x\"]]\n[[a_ href=\"#u\"]]\nouter [[a href=\"#i\"]]inner[[/a]] tail\n[[/a]]\n[[note]]\nx\n[[/note]]\n[[/div]]\n\n[reader@example.org [[$ac$]]]"
        ),
        12
    );
    assert_eq!(
        counter(
            "[[div class=\"x\"]]\n[[a_ href=\"#u\"]]\nouter [[a href=\"#i\"]]inner[[/a]] tail\n[[/a]]\n[[div]]\ny\n[[/div]]\n[[/div]]\n\n[reader@example.org [[$ac$]]]"
        ),
        12
    );
    assert_eq!(
        counter(
            "[[div_]]\n[[ol]][[li]][[div_]]d1[[/div]][[/li]]\n\ntail1[[/ol]]\n[[/div]]\n\npara\n\n[reader@example.org [[$pmd$]]]"
        ),
        11
    );
    assert_eq!(
        counter(
            "[[div]]\n[[ul]]\n[[li]]a\n|| 1 || 2 ||\n[[/li]]\n[[/ul]]\n[[/div]]\n\n[reader@example.org [[$lo$]]]"
        ),
        20
    );
    assert_eq!(
        counter(
            "[[ul]]\n[[li]]\n[[note]]\n[[ol_]]\n[[li_]]k[[/li_]]\n[[/ol_]]\n[[/note]]\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$zc$]]]"
        ),
        13
    );
    assert_eq!(
        counter(
            "[[div_]]\n[[ul]][[li]]a\n\nb[[/li]][[/ul]]\n[[/div]]\n\n[reader@example.org [[$leadB$]]]"
        ),
        9
    );
    assert_eq!(
        counter(
            "[[div]]\n[[ol_]][[li]]a\n\nb[[/li]][[/ol]]\n[[/div]]\n\n[reader@example.org [[$leadB$]]]"
        ),
        9
    );
    assert_eq!(
        counter(
            "[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n\n[[div]]\nD\n[[/div]]\n\n[reader@example.org [[$Dv$]]]"
        ),
        13
    );
    assert_eq!(
        counter(
            "[[collapsible]]\nhello\n[[/collapsible]]\n\n[reader@example.org [[$x$]]]"
        ),
        7
    );
    assert_eq!(
        counter(
            "a\n[[collapsible show=\"x\"]]hello[[/collapsible]] b\n\n[reader@example.org [[$x$]]]"
        ),
        9
    );
    assert_eq!(
        counter(
            "@@[[collapsible]]hello[[/collapsible]]@@\n\n[reader@example.org [[$x$]]]"
        ),
        6
    );
    assert_eq!(
        counter("[[collapsible]]hello\n\n[reader@example.org [[$x$]]]"),
        5
    );
    assert_eq!(
        counter("[[collapsiblex]]hello[[/collapsible]]\n\n[reader@example.org [[$x$]]]"),
        5
    );
    assert_eq!(
        counter("[[note]]\nhello\n[[/note]]\n\n[reader@example.org [[$x$]]]"),
        7
    );
    assert_eq!(
        counter("a\n[[note]]\nhello\n[[/note]]\nb\n\n[reader@example.org [[$x$]]]"),
        10
    );
    assert_eq!(
        counter("@@[[note]]\nhello\n[[/note]]@@\n\n[reader@example.org [[$x$]]]"),
        7
    );
    assert_eq!(
        counter("[[note]]\nhello\n\n[reader@example.org [[$x$]]]"),
        6
    );
    assert_eq!(
        counter(
            "[[span]]\n[[==]]\ntext\n[[/==]]\n[[/span]]\n\n[[span_]]\n[[note]]\nhello\n[[/note]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]"
        ),
        19
    );
    assert_eq!(
        counter("[[div]]a[[/div]]\n\n[reader@example.org [[$x$]]]"),
        5
    );
    assert_eq!(
        counter("[[div]] \na\n[[/div]] \n\n[reader@example.org [[$x$]]]"),
        7
    );
    assert_eq!(
        counter("@@[[div]]\na\n[[/div]]@@\n\n[reader@example.org [[$x$]]]"),
        7
    );
    assert_eq!(
        counter(
            "[[div]]\n[[div class=\"a[[/div\n\"]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]"
        ),
        9
    );
    assert_eq!(
        counter("[[div]]\n[[div]]a[[/div]]\n[[/div]]\n\n[reader@example.org [[$x$]]]"),
        8
    );
    assert_eq!(
        counter(
            "[[span]]\n[[==]]\ntext\n[[/==]]\n[[/span]]\n[[span_]]\n[[collapsible]]\nhello\n[[/collapsible]]\n[[/span]]\n\n[reader@example.org [[$asm$]]]"
        ),
        18
    );
}

#[test]
fn wikidot_email_placeholder_counter_block_rewrite_edges() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let counter = |source: &str| {
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let start = html.rfind('#').expect("email placeholder") + 1;
        let rest = &html[start..];
        let first = rest.find('\u{fffd}').expect("opening fffd") + "\u{fffd}".len();
        let digits = &rest[first..];
        let second = digits.find('\u{fffd}').expect("closing fffd");
        let reversed: String = digits[..second].chars().rev().collect();
        reversed.parse::<usize>().expect("numeric token index")
    };
    let cases = [
        (
            "[[bibliography title=\"B\"]]\n: k1 : Ref\n[[/bibliography]] \n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "[[bibliography]]\n: k1\n: k2 :x\n: k3 : Ref\n[[/bibliography]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "@@[[/div]]@@\n[[div]]\n@@[[div]]@@\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "[[div]]\n[[div class=\"a[[/div]]\n\"]]\nb\n[[/div]]\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "[[div]]\n[[div class=\"a[[/div]]\n\"]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "[[div]]\n[[div class=\"a[[/div]] b\"]]\nc\n[[/div]]\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "[[div]]\n[[div class=\"a[[/div]] b\"]]\nc\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "[[div class=\"x\n[[div]]\na\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "[[div_]]\n\n\na\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "[[div]]\na\n[[/div]]\n\t[[ul_]][[li]]b[[/li]][[/ul]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "[[collapsible]]a[[/collapsible]]\n[[collapsible x\n\n[reader@example.org [[$x$]]]",
            8,
        ),
        (
            "[[collapsible]]a[[/collapsible]]\n[[collapsible]]b\n\n[reader@example.org [[$x$]]]",
            8,
        ),
        (
            "@@[[note]]\nx[[/note]]@@\n[[note]]\ny\n[[/note]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "[[note]]\na\n[[/note]]\n[[note]]\nb\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "[[=]]\n[[=]]\n[[=]]\na\n[[/=]]\n[[/=]]\n\n[reader@example.org [[$x$]]]",
            18,
        ),
        (
            "[[=]]\n[[=]]\n[[>]]\na\n[[/>]]\n[[/=]]\n[[=]]\nb\n[[/=]]\n\n[reader@example.org [[$x$]]]",
            25,
        ),
        (
            "@@[[=]]\n@@\n[[=]]\na\n[[/=]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "> [[>]]\n> a\n>[[>]]\n[[/>]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        ("> [[>]]\n> [reader@example.org [[$x$]]]", 6),
        (
            "> [[>]]\n> [[>]]\n> a\n[[/>]]\n\n[reader@example.org [[$x$]]]",
            14,
        ),
        (
            "[[div]]\na\n[[/div]]\n\n[[span_]]\nx\n[[/span]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[div]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[div_]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "[[ol_]]\n[[li_]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]\n> q\n[[/li_]]\n[[/ol]]\n\n[[div]]\nz\n[[/div]]\n\n[reader@example.org [[$k$]]]",
            18,
        ),
        (
            "[[ol_]]\n[[li]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]\n[[/li]]\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
            11,
        ),
        (
            "[[div]]\n[[a_ href=\"#u\"]]\nx\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            8,
        ),
        (
            "[[bibliography]]\n: k1 : Ref\n[[/bibliography]]x\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "[[div class=\"x\n[[div]]\na\n[[/div]]x\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "[[div]]\na\n[[/div]]\n\t[[ol_]][[li]]b[[/li]][[/ol]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "[[collapsible]]a[[/collapsible]]\n\n[reader@example.org [[$x$]]]\n[[collapsible x",
            8,
        ),
        (
            "[!--\n[[note]]\nx\n[[/note]]\n--]\n\n[reader@example.org [[$x$]]]",
            3,
        ),
        (
            "[!--\n[[=]]\na\n[[/=]]\n--]\n\n[reader@example.org [[$x$]]]",
            3,
        ),
        (
            "[[=]]\n[[>]]\na\n[[=]]\nb\n[[/=]]\n[[/=]]\n\n[reader@example.org [[$x$]]]",
            19,
        ),
        (
            "[[=]]\n[[=]]\n[[>]]\na\n[[/=]]\n[[/=]]\n\n[reader@example.org [[$x$]]]",
            18,
        ),
        (
            "[[ul]][[li]]a[[/li]][[/ul]][[div]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            11,
        ),
        (
            "[[ul]][[li]]a[[/li]][[/ul]][[div_]]\nb\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "[[math]]\n[[note]]\nx\n[[/note]]\n[[/math]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "[[math]]\n[[=]]\na\n[[/=]]\n[[/math]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "[[ol_]][[li]]a[[/li]]\n[[ul]][[li]]y[[/li]][[/ul]]\ntail[[/ol]]\n\n[reader@example.org [[$k$]]]",
            11,
        ),
        ("[[div class=\"x\n[[/div]] [reader@example.org [[$x$]]]", 4),
        (
            "[[=]]\n[[=]]\n[[=]]\na\n[[/=]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "[[=]]\n[[>]]\n[[=]]\na\n[[/=]]\n[[=]]\nb\n[[/=]]\n\n[reader@example.org [[$x$]]]",
            20,
        ),
        (
            "[[ol_]]\n[[li]]a[[/li]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]\n\ntail\n[[/ol]]\n\n[reader@example.org [[$k$]]]",
            12,
        ),
        (
            "[[=]]\n[[>]]\na\n[[/>]]\n[[/=]]x\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "[reader@example.org [[$x$]]]\n\n[[=]]\n[[=]]\nA\n[[/=]]",
            12,
        ),
        (
            "[[div]]\n[!--\na\n[[/div]]\n\n[reader@example.org [[$x$]]]",
            8,
        ),
        (
            "[[ul]]\n[[li]]a[[/li]]\n[[ol]]\n[[li]]y[[/li]]\n[[/ol]]\ntail\n[[/ul]]\n\n[reader@example.org [[$k$]]]",
            12,
        ),
    ];
    for (src, exp) in cases {
        assert_eq!(counter(src), exp, "{src:?}");
    }
}
