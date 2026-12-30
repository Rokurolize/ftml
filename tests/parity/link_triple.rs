use ftml::data::PageInfo;
use ftml::layout::Layout;
use ftml::render::{PageExistenceResolver, Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};

fn render(source: &str) -> String {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn star_is_label_syntax_not_new_tab_in_wikidot() {
    let html = render("[[[*SCP-001]]] [[[*some-page|Label]]]");
    assert!(html.contains(r#"href="/scp-001">*SCP-001</a>"#), "{html}");
    assert!(html.contains(r#"href="/some-page">Label</a>"#), "{html}");
    assert!(!html.contains("target="), "{html}");
}

#[test]
fn wikidot_star_external_triple_links_open_a_new_tab() {
    let html = render(concat!(
        "[[[*http://ja.scp-wiki.net/scp-040-jp |ねこでした。]]] ",
        "[[[http://ja.scp-wiki.net/scp-040-jp |ordinary]]]",
    ));

    assert!(
        html.contains(
            r#"<a target="_blank" href="http://ja.scp-wiki.net/scp-040-jp">ねこでした。</a>"#,
        ),
        "{html}",
    );
    assert!(
        html.contains(r#"<a href="http://ja.scp-wiki.net/scp-040-jp">ordinary</a>"#,),
        "{html}",
    );
}

#[test]
fn wikidot_unlabeled_external_triple_links_keep_the_scheme_in_the_label() {
    let html = render(concat!(
        "[[[http://sandbox-for-codex.wikidot.com/example]]] ",
        "[[[*http://sandbox-for-codex.wikidot.com/new-tab]]]",
    ));

    assert!(
        html.contains(concat!(
            r#"<a href="http://sandbox-for-codex.wikidot.com/example">"#,
            "http://sandbox-for-codex.wikidot.com/example</a>",
        )),
        "{html}",
    );
    assert!(
        html.contains(concat!(
            r#"<a target="_blank" href="http://sandbox-for-codex.wikidot.com/new-tab">"#,
            "http://sandbox-for-codex.wikidot.com/new-tab</a>",
        )),
        "{html}",
    );
}

#[test]
fn empty_label_uses_normalized_slug_in_wikidot() {
    let html = render("[[[some-page|]]] [[[:scp-wiki:scp-series|]]]");
    assert!(html.contains(">some-page</a>"), "{html}");
    assert!(html.contains(">scp-wiki:scp-series</a>"), "{html}");
    assert!(!html.contains("<page-title"), "{html}");
}

#[test]
fn wikidot_cross_site_and_subpath_forms_are_local_slugs() {
    let html = render(concat!(
        "[[[:scp-wiki:component:theme|Sigma-9 Theme]]] ",
        "[[[:scp-wiki : system : Recent Changes]]] ",
        "[[[MAIN/#/page|Hash routing]]] ",
        "[[[example/edit|Edit page]]]",
    ));
    assert!(
        html.contains(r#"href="/scp-wiki:component:theme">Sigma-9 Theme</a>"#),
        "{html}",
    );
    assert!(
        html.contains(
            r#"href="/scp-wiki:system:recent-changes">:scp-wiki : system : Recent Changes</a>"#
        ),
        "{html}",
    );
    assert!(
        html.contains(r#"href="/main#/page">Hash routing</a>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"href="/example-edit">Edit page</a>"#),
        "{html}"
    );
}

#[test]
fn wikidot_rejects_malformed_hash_routes_and_treats_spaced_url_as_slug() {
    let html = render(concat!(
        "[[[home###|Home]]] ",
        "[[[MAIN/##/page#toc1|Hash routing]]] ",
        "[[[ https://example.com/ | Example ]]]",
    ));
    assert!(html.contains("[[[home###|Home]]]"), "{html}");
    assert!(
        html.contains("[[[MAIN/##/page#toc1|Hash routing]]]"),
        "{html}"
    );
    assert!(
        html.contains(r#"href="/https:example-com">Example</a>"#),
        "{html}"
    );
}

#[test]
fn wikidot_only_treats_leading_space_before_url_as_slug() {
    let html = render(concat!(
        "[[[https://example.com | Trailing]]] ",
        "[[[ https://example.com|Leading]]] ",
        "[[[ https://example.com | Both]]]",
    ));
    assert!(
        html.contains(r#"href="https://example.com">Trailing</a>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"href="/https:example-com">Leading</a>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"href="/https:example-com">Both</a>"#),
        "{html}"
    );
}

#[test]
fn wikidot_accepts_line_break_before_triple_link_label() {
    let html = render("[[[some-page |\nLabel]]]");
    assert!(html.contains(r#"href="/some-page">Label</a>"#), "{html}");
}

#[test]
fn wikidot_star_with_empty_destination_links_to_root() {
    let html = render("[[[|some-page]]] [[[*|some-page]]]");
    assert!(html.contains("[[[|some-page]]]"), "{html}");
    assert!(
        html.contains(r#"class="newpage" href="/">some-page</a>"#),
        "{html}"
    );
}

struct CallerExistence(bool);

impl PageExistenceResolver for CallerExistence {
    fn page_exists(&self, _site: &str, _page: &str) -> bool {
        self.0
    }
}

fn render_with_existence(source: &str, exists: bool) -> String {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender
        .render_with_page_existence(
            &tree,
            &page_info,
            &settings,
            &CallerExistence(exists),
        )
        .body
}

#[test]
fn wikidot_triple_links_carry_newpage_only_when_caller_marks_target_missing() {
    for source in [
        "[[[!banana:Missing provider]]]",
        "[[[!:missing|Label]]]",
        "[[[scp-055|object]]]",
    ] {
        let missing = render_with_existence(source, false);
        assert!(
            missing.contains(r#"class="newpage""#),
            "{source}: {missing}"
        );
        let present = render_with_existence(source, true);
        assert!(!present.contains("newpage"), "{source}: {present}");
    }

    assert_eq!(
        render_with_existence("[[[!banana:Missing provider]]]", false),
        r#"<p><a class="newpage" href="/banana:missing-provider">Missing provider</a></p>"#,
    );
    assert_eq!(
        render_with_existence("[[[!banana:Missing provider]]]", true),
        r#"<p><a href="/banana:missing-provider">Missing provider</a></p>"#,
    );
    assert_eq!(
        render_with_existence("[[[!:missing|Label]]]", false),
        r#"<p><a class="newpage" href="/missing">Label</a></p>"#,
    );
    assert_eq!(
        render_with_existence("[[[scp-055|object]]]", false),
        r#"<p><a class="newpage" href="/scp-055">object</a></p>"#,
    );
}

#[test]
fn wikidot_uppercase_opaque_scheme_triple_links_carry_newpage() {
    for (source, expected) in [
        (
            "[[[MAILTO:a@b.com]]]",
            r#"<p><a class="newpage" href="/mailto:a-b-com">a@b.com</a></p>"#,
        ),
        (
            "[[[MAILTO:Boss@Example.com]]]",
            r#"<p><a class="newpage" href="/mailto:boss-example-com">Boss@Example.com</a></p>"#,
        ),
        (
            "[[[MAILTO:a@b.com|Email Us]]]",
            r#"<p><a class="newpage" href="/mailto:a-b-com">Email Us</a></p>"#,
        ),
        (
            "[[[Tel:12345]]]",
            r#"<p><a class="newpage" href="/tel:12345">12345</a></p>"#,
        ),
        (
            "[[[NEWS:comp.lang.rust]]]",
            r#"<p><a class="newpage" href="/news:comp-lang-rust">comp.lang.rust</a></p>"#,
        ),
        (
            "[[[SMS:+1234567890]]]",
            r#"<p><a class="newpage" href="/sms:1234567890">+1234567890</a></p>"#,
        ),
        (
            "[[[mailto:a@b.com]]]",
            r#"<p><a href="mailto:a@b.com">mailto:a@b.com</a></p>"#,
        ),
        (
            "[[[foo:bar]]]",
            r#"<p><a class="newpage" href="/foo:bar">bar</a></p>"#,
        ),
        (
            "[[[ MAILTO:a@b.com]]]",
            r#"<p><a class="newpage" href="/mailto:a-b-com">a@b.com</a></p>"#,
        ),
        (
            "[[[*MAILTO:a@b.com]]]",
            r#"<p><a class="newpage" href="/mailto:a-b-com">a@b.com</a></p>"#,
        ),
        (
            "[[[*MAILTO:a@b.com|Email Us]]]",
            r#"<p><a class="newpage" href="/mailto:a-b-com">Email Us</a></p>"#,
        ),
        (
            "[[[ MAILTO:a@b.com|Email Us]]]",
            r#"<p><a class="newpage" href="/mailto:a-b-com">Email Us</a></p>"#,
        ),
    ] {
        assert_eq!(render_with_existence(source, false), expected, "{source}");
    }
}

#[test]
fn wikidot_accepts_line_break_before_triple_link_closer() {
    let html = render("[[[some-page\n]]]some-page");
    assert!(
        html.contains(r#"href="/some-page">some-page</a>some-page"#),
        "{html}"
    );
}

#[test]
fn unclosed_triple_links_keep_the_end_of_input_failure() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[[ x ".repeat(8);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(html.contains("[[[ x "), "{html}");
    let triple_errors: Vec<_> = errors
        .iter()
        .filter(|error| {
            error.kind() == ftml::parsing::ParseErrorKind::EndOfInput
                && error.rule() == "link-triple"
        })
        .collect();
    assert_eq!(triple_errors.len(), 8, "{errors:#?}");
    for error in triple_errors {
        assert_eq!(error.span(), source.len()..source.len(), "{error:#?}");
    }
}

#[test]
fn wikidot_freelink_live_parity_for_fragment_backslash_and_embedded_newlines() {
    let render = |source: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    // #2721: backslashes in freelink fragments normalize to forward slashes.
    assert_eq!(
        render(r#"[[[page#a\b]]]"#),
        r#"<p><a href="/page#a/b">page</a></p>"#,
    );

    // #2724: embedded newlines in freelink page name and custom label collapse to spaces.
    assert_eq!(
        render("[[[page\nname]]]"),
        r#"<p><a href="/page-name">page name</a></p>"#,
    );
    assert_eq!(
        render("[[[page | line1\nline2]]]"),
        r#"<p><a href="/page">line1 line2</a></p>"#,
    );
}

#[test]
fn wikidot_refcorr126_and_refcorr133_triple_link_parity() {
    for (source, expected) in [
        // REFCORR126 #199: exact 13 lowercase external URL schemes
        (
            "[[[HTTP://example.com]]]",
            r#"<p><a class="newpage" href="/http:example-com">//example.com</a></p>"#,
        ),
        (
            "[[[HTTPS://example.com]]]",
            r#"<p><a class="newpage" href="/https:example-com">//example.com</a></p>"#,
        ),
        (
            "[[[svn://example.com]]]",
            r#"<p><a href="svn://example.com">svn://example.com</a></p>"#,
        ),
        (
            "[[[file://foo]]]",
            r#"<p><a class="newpage" href="/file:foo">//foo</a></p>"#,
        ),
        (
            "[[[irc://example.com]]]",
            r#"<p><a class="newpage" href="/irc:example-com">//example.com</a></p>"#,
        ),
        (
            "[[[tel:123]]]",
            r#"<p><a class="newpage" href="/tel:123">123</a></p>"#,
        ),
        (
            "[[[mms:foo]]]",
            r#"<p><a class="newpage" href="/mms:foo">foo</a></p>"#,
        ),
        (
            "[[[news:comp.test]]]",
            r#"<p><a class="newpage" href="/news:comp-test">comp.test</a></p>"#,
        ),
        (
            "[[[http://example.com]]]",
            r#"<p><a href="http://example.com">http://example.com</a></p>"#,
        ),
        (
            "[[[mailto:a@b.com]]]",
            r#"<p><a href="mailto:a@b.com">mailto:a@b.com</a></p>"#,
        ),
        (
            "[[[mms://example.com]]]",
            r#"<p><a href="mms://example.com">mms://example.com</a></p>"#,
        ),
        (
            "[[[news://example.com]]]",
            r#"<p><a href="news://example.com">news://example.com</a></p>"#,
        ),
        // REFCORR126 #200: uppercase/mixed opaque schemes carry class="newpage"
        (
            "[[[FEED:http://example.com]]]",
            r#"<p><a class="newpage" href="/feed:http:example-com">http://example.com</a></p>"#,
        ),
        // REFCORR133 #231: uppercase Ç transliterates to c
        (
            "[[[Çalışma]]]",
            r#"<p><a class="newpage" href="/calisma">Çalışma</a></p>"#,
        ),
        ("[[[Ç]]]", r#"<p><a class="newpage" href="/c">Ç</a></p>"#),
        (
            "[[[çalışma]]]",
            r#"<p><a class="newpage" href="/calisma">çalışma</a></p>"#,
        ),
        (
            "[[[Calisma]]]",
            r#"<p><a class="newpage" href="/calisma">Calisma</a></p>"#,
        ),
        // REFCORR133 #232: leading whitespace before /path normalizes as local page slug
        (
            "[[[  /some-path | label]]]",
            r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
        ),
        (
            "[[[  /Some_Path | label]]]",
            r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
        ),
        (
            "[[[  /some path | label]]]",
            r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
        ),
        (
            "[[[\t/some-path | label]]]",
            r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
        ),
        (
            "[[[  /some-path]]]",
            r#"<p><a class="newpage" href="/some-path">/some-path</a></p>"#,
        ),
        (
            "[[[ */some-path | label]]]",
            r#"<p><a class="newpage" href="/some-path">label</a></p>"#,
        ),
        (
            "[[[/Some_Path | label]]]",
            r#"<p><a href="/Some_Path">label</a></p>"#,
        ),
        (
            "[[[/some path | label]]]",
            r#"<p><a href="/some%20path">label</a></p>"#,
        ),
        (
            "[[[*/some-path | label]]]",
            r#"<p><a href="/some-path" target="_blank">label</a></p>"#,
        ),
    ] {
        assert_eq!(render_with_existence(source, false), expected, "{source:?}");
    }
}

#[test]
fn wikidot_triple_link_multiline_block_head_label_falls_back_to_line_breaks() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (source, expected) in [
        (
            "[[[page|[[=]]\na\n]]]",
            "<p>[[[page|[[=]]<br />\na<br />\n]]]</p>",
        ),
        (
            "[[[page|[[=]]\n**a**\n]]]",
            "<p>[[[page|[[=]]<br />\n<strong>a</strong><br />\n]]]</p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source:?}");
    }
}

#[test]
fn wikidot_refcorr275_to_unix_name_underscore_and_non_ascii_parity() {
    let render = |input: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (source, expected) in [
        (
            "[[[日本語_ページ-テスト]]]",
            r#"<p><a class="newpage" href="/">日本語_ページ-テスト</a></p>"#,
        ),
        (
            "[[[日本語_abc]]]",
            r#"<p><a href="/_abc">日本語_abc</a></p>"#,
        ),
        (
            "[[[_日本語]]]",
            r#"<p><a class="newpage" href="/">_日本語</a></p>"#,
        ),
        (
            "[[[ _日本語]]]",
            r#"<p><a class="newpage" href="/">_日本語</a></p>"#,
        ),
        ("[[[  _abc]]]", r#"<p><a href="/_abc">_abc</a></p>"#),
        (
            "[[[cat:日本語_ページ]]]",
            r#"<p><a href="/cat">日本語_ページ</a></p>"#,
        ),
        ("[[[cat:_ページ]]]", r#"<p><a href="/cat">_ページ</a></p>"#),
        ("[[[cat: _abc]]]", r#"<p><a href="/cat:_abc">_abc</a></p>"#),
        (
            "[[[日本語:ページ]]]",
            r#"<p><a class="newpage" href="/">ページ</a></p>"#,
        ),
        (
            "[[[日本語:_ページ]]]",
            r#"<p><a class="newpage" href="/">_ページ</a></p>"#,
        ),
        ("[[[---_abc]]]", r#"<p><a href="/_abc">---_abc</a></p>"#),
        (
            "[[[日本語---_abc]]]",
            r#"<p><a href="/_abc">日本語---_abc</a></p>"#,
        ),
        ("[[[!!!_abc]]]", r#"<p><a href="/_abc">!!!_abc</a></p>"#),
        (
            "[[[日本語_]]]",
            r#"<p><a class="newpage" href="/">日本語_</a></p>"#,
        ),
        ("[[[_]]]", r#"<p><a href="/_">_</a></p>"#),
        ("[[[abc_def]]]", r#"<p><a href="/abc-def">abc_def</a></p>"#),
        // `_default:` stripping runs after `toUnixName`, preserving `/_default` when the tail collapses.
        (
            "[[[_default:日本語_ページ]]]",
            r#"<p><a href="/_default">日本語_ページ</a></p>"#,
        ),
        (
            "[[[_default:---]]]",
            r#"<p><a href="/_default">---</a></p>"#,
        ),
        ("[[[_default:   ]]]", r#"<p><a href="/_default"></a></p>"#),
        (
            "[[[ _DEFAULT:日本語]]]",
            r#"<p><a href="/_default">日本語</a></p>"#,
        ),
        ("[[[_default:_]]]", r#"<p><a href="/_">_</a></p>"#),
        (
            "[[[_default:_hidden]]]",
            r#"<p><a href="/_hidden">_hidden</a></p>"#,
        ),
    ] {
        assert_eq!(render(source), expected, "{source:?}");
    }
}

#[test]
fn wikidot_refcorr277_and_refcorr279_transliteration_and_leading_colon_default_parity() {
    let render = |input: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for (source, expected) in [
        // REFCORR277 (#773): Cyrillic hard/soft signs delete to empty string.
        (
            "[[[объект-день-семья]]]",
            r#"<p><a href="/obekt-den-sema">объект-день-семья</a></p>"#,
        ),
        (
            "[[[ёжщъьяхїє]]]",
            r#"<p><a href="/ezsahie">ёжщъьяхїє</a></p>"#,
        ),
        (
            "[[[ОБЪЕКТ-ДЕНЬ-СЕМЬЯ]]]",
            r#"<p><a href="/obekt-den-sema">ОБЪЕКТ-ДЕНЬ-СЕМЬЯ</a></p>"#,
        ),
        (
            "[[[ъьЪЬ]]]",
            r#"<p><a class="newpage" href="/">ъьЪЬ</a></p>"#,
        ),
        ("[[[Ъ_Ь_тест]]]", r#"<p><a href="/_test">Ъ_Ь_тест</a></p>"#),
        ("[[[ъ_abc]]]", r#"<p><a href="/_abc">ъ_abc</a></p>"#),
        // REFCORR277 (#775): chained trailing `:_` segments collapse.
        ("[[[a:_:_]]]", r#"<p><a href="/a">_:_</a></p>"#),
        ("[[[a:b:_:_]]]", r#"<p><a href="/a:b">b:_:_</a></p>"#),
        // REFCORR279 (#783): leading colon/punctuation before `_default:`.
        (
            "[[[:_default:a]]]",
            r#"<p><a href="/a">:_default:a</a></p>"#,
        ),
        (
            "[[[::_default:a]]]",
            r#"<p><a href="/a">::_default:a</a></p>"#,
        ),
        ("[[[-_default:a]]]", r#"<p><a href="/a">a</a></p>"#),
        ("[[[日本語_default:a]]]", r#"<p><a href="/a">a</a></p>"#),
        (
            "[[[日本語:_default:a]]]",
            r#"<p><a href="/a">_default:a</a></p>"#,
        ),
        (
            "[[[:_default:_]]]",
            r#"<p><a href="/_default">:_default:_</a></p>"#,
        ),
        ("[[[-_default:_]]]", r#"<p><a href="/_default">_</a></p>"#),
        (
            "[[[:_default:_hidden]]]",
            r#"<p><a href="/_hidden">:_default:_hidden</a></p>"#,
        ),
        ("[[[_default:_]]]", r#"<p><a href="/_">_</a></p>"#),
    ] {
        assert_eq!(render(source), expected, "{source:?}");
    }
}

/// Live-pinned by refcorr354 bh07 (saved page wpr-261215-yrbf-bh-07,
/// source read-back verified): a complete raw pair whose body is a
/// single line feed still counts as a raw span in a triple-link label,
/// so the placeholder breaks the link on live and the whole construct
/// stays literal, the pair rendering as a space.
#[test]
fn wikidot_triple_link_label_crossline_raw_pair_stays_literal() {
    assert_eq!(
        render("[[[muse-probe-r2link-free-exists|q@@\n@@r]]]"),
        "<p>[[[muse-probe-r2link-free-exists|q r]]]</p>",
    );
    // A raw pair whose body crosses a line without being exactly one
    // line feed is not a complete span; the link still forms.
    assert_eq!(
        render("[[[page|a@@x\ny@@b]]]"),
        "<p><a href=\"/page\">a@@x y@@b</a></p>",
    );
}

/// The second bracket of a triple link is not an anchor opener: the
/// reference tokenizes `[[[` as a triple link first, so a following
/// real `[[a href=...]]` still claims its own `[[/a]]` closer.
#[test]
fn wikidot_triple_link_does_not_shadow_following_anchor() {
    let html = render("[[[a b|]]] [[a href=\"stop-me\"]]label[[/a]]");
    assert!(html.contains(r#"href="stop-me">label</a>"#), "{html}");
    assert!(!html.contains("[[a href"), "{html}");
}
