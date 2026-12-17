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

#[test]
fn wikidot_refcorr354_email_label_two_pass_raw_parity() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (id, source, expected) in [
        (
            "refcorr354-be01",
            "[reader@example.org @@x@@@@<<>>@@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#|\u{fffd}4\u{fffd}|\u{fffd}3\u{fffd}</span></p>",
        ),
        (
            "refcorr354-be02",
            "[reader@example.org @@x@@@@<z>@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd}|\u{fffd}3\u{fffd}</span></p>",
        ),
        (
            "refcorr354-be03",
            "[reader@example.org @@foo @<x>@ bar@@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}2\u{fffd}</span></p>",
        ),
        (
            "refcorr354-be04",
            "[reader@example.org @@hello@@ @<there>@ //other//]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#//rehto// \u{fffd}4\u{fffd} \u{fffd}3\u{fffd}</span></p>",
        ),
        (
            "refcorr354-be06",
            "[reader@example.org @@x@@@<q>@ @@y@@@<p>@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}8\u{fffd}\u{fffd}7\u{fffd} \u{fffd}6\u{fffd}\u{fffd}5\u{fffd}</span></p>",
        ),
        (
            "refcorr354-be07",
            "[reader@example.org @@one @<nested>@ and @<inside>@ two@@ @@@@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd} \u{fffd}3\u{fffd}</span></p>",
        ),
        (
            "refcorr354-be08",
            "[reader@example.org @@@<a>@@@ @@ok@@ @<b>@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}6\u{fffd} \u{fffd}5\u{fffd} \u{fffd}4\u{fffd}</span></p>",
        ),
        (
            "refcorr354-bg27",
            "[reader@example.org @@a\n@@ @<x>@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}2\u{fffd} \u{fffd}1\u{fffd}</span></p>",
        ),
        (
            "refcorr354-bg28",
            "[reader@example.org @@\n@@ @@abc@@ @<end>@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd} \u{fffd}3\u{fffd} \u{fffd}2\u{fffd}</span></p>",
        ),
        (
            "refcorr354-bf14",
            "[[module EchoBox]]\n\n@@a @<one>@ b@@\n\n[[/module]]\n\n[reader@example.org @@pre@@ @<post>@]\n\n[reader@example.org [[$m$]]]",
            "<div class=\"error-block\">[[module <em>EchoBox</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd} \u{fffd}4\u{fffd}</span></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}41\u{fffd}</span></p>",
        ),
        (
            "refcorr354-bg07",
            "@@@@@<@@@--<\n@@@@@@@<\n\n[reader@example.org [[$c$]]]",
            "<p>@&lt;<span style=\"white-space: pre-wrap;\">@--&lt;</span> @@@@@&lt;</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}8\u{fffd}</span></p>",
        ),
        (
            "refcorr354-bg19",
            "a@<\n>@b\n\n[reader@example.org [[$c$]]]",
            "<p>a@&lt;</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        ),
        (
            "refcorr354-bg20",
            "a@<q\n>@b\n\n[reader@example.org [[$c$]]]",
            "<p>a@&lt;q</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        ),
        (
            "angle-single",
            "[reader@example.org @<x>@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}2\u{fffd}</span></p>",
        ),
        (
            "multi-raw",
            "[reader@example.org @@a@@ b @@c@@]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}4\u{fffd} b \u{fffd}3\u{fffd}</span></p>",
        ),
        (
            "unclosed-double-at",
            "[reader@example.org @@x]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#x||</span></p>",
        ),
        (
            "unclosed-angle",
            "[reader@example.org @<x]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#x&lt;|</span></p>",
        ),
        (
            "unclosed-double-at-newline",
            "[reader@example.org @@x\n]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}1\u{fffd}x||</span></p>",
        ),
        (
            "raw-before-label-newline",
            "[reader@example.org @@a@@ b\nc]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#c\u{fffd}2\u{fffd}b \u{fffd}2\u{fffd}</span></p>",
        ),
        (
            "crossline-raw-before-math-email",
            "@@\n@@\n[reader@example.org [[$c$]]]",
            "<p><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}5\u{fffd}</span></p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{id}: {source:?}");
    }
}
