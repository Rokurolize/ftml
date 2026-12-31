use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::ParseError;
use ftml::render::{Render, html::HtmlRender, text::TextRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::Element;
use std::borrow::Cow;

fn dummy_page_info() -> PageInfo<'static> {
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

#[test]
fn collapsible_hide_location_controls_visible_handles() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let tokenization = ftml::tokenize(
        "[[collapsible folded=\"no\" hideLocation=\"both\"]]Body[[/collapsible]]",
    );
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");
    match tree.elements.as_slice() {
        [Element::Collapsible(collapsible)] => {
            assert!(collapsible.start_open);
            assert!(collapsible.show_top);
            assert!(collapsible.show_bottom);
        }
        other => panic!("expected collapsible element, got {other:?}"),
    }

    let tokenization =
        ftml::tokenize("[[collapsible hideLocation=\"side\"]]Body[[/collapsible]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("+&nbsp;show&nbsp;block"), "{html}");
    assert!(html.contains("–&nbsp;hide&nbsp;block"), "{html}");

    let (html, _, errors) =
        render("[[collapsible hideLocation=\"neither\"]]Body[[/collapsible]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("–&nbsp;hide&nbsp;block"), "{html}");
}

fn render(input: &str) -> (String, String, Vec<ParseError>) {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    let text = TextRender.render(&tree, &page_info, &settings);
    (html, text, errors)
}

#[test]
fn wikidot_crossed_collapsible_with_spaced_closer_stays_literal() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let sources = [
        "[[collapsible show=\"episode\" hide=\"close\"]]\n[[div class=\"content-panel\"]]\nbody\n[[/collapsible ]]\n[[/div]]\noutside\n",
        "> [[=]]\n> [[collapsible show=\"poetry\" hide=\"poetry\"]]\n> [[/=]]\n> originally written here\n> [[/collapsible ]]\noutside\n",
    ];
    for source in sources {
        let mut prepared = source.to_owned();
        ftml::preprocess_for_layout(&mut prepared, settings.layout);
        let tokenization = ftml::tokenize(&prepared);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("[[collapsible show=&quot;"), "{html}");
        assert!(!html.contains("collapsible-block"), "{html}");
    }
}

#[test]
fn wikidot_collapsible_uses_legacy_labels_and_drops_outer_attributes() {
    let (html, _, errors) = render(
        r#"[[collapsible id="hider" class="custom" style="color: teal" data-hider="yes"]]Body[[/collapsible]]"#,
    );

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("+&nbsp;show&nbsp;block"), "{html}");
    assert!(html.contains("–&nbsp;hide&nbsp;block"), "{html}");
    assert!(!html.contains("custom"), "{html}");
    assert!(!html.contains("hider"), "{html}");
    assert!(!html.contains("color: teal"), "{html}");
    assert!(!html.contains("data-hider"), "{html}");

    let (html, _, errors) =
        render(r#"[[collapsible show="" hide="close"]]Body[[/collapsible]]"#);
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("+&nbsp;show&nbsp;block"), "{html}");
}

#[test]
fn quoted_multiline_collapsibles_remain_native_and_bounded() {
    let mut input = String::new();
    for index in 0..24 {
        input.push_str(&format!(
            concat!(
                "> title-{0}\n",
                "> [[collapsible show=\"show-{0}\" hide=\"hide-{0}\"]]\n",
                "> \n",
                "> body-{0}\n",
                "> [[/collapsible]]\n",
                "\n",
            ),
            index,
        ));
    }
    input.push_str("following-page-content\n");

    ftml::reset_work();
    let (html, text, errors) = render(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 24);
    assert_eq!(html.matches("<blockquote>").count(), 24);
    assert!(html.contains("show-0"), "{html}");
    assert!(html.contains("hide-23"), "{html}");
    assert!(html.contains("body-0"), "{html}");
    assert!(html.contains("body-23"), "{html}");
    assert!(html.contains("following-page-content"), "{html}");
    assert!(!html.contains("[[collapsible"), "{html}");
    assert!(!html.contains("[[/collapsible]]"), "{html}");
    assert!(text.contains("body-0"), "{text}");
    assert!(text.contains("body-23"), "{text}");
}

#[test]
fn continuous_unclosed_quoted_collapsibles_are_bounded() {
    let mut input = String::new();
    for index in 0..1024 {
        input.push_str(&format!(
            "> [[collapsible show=\"show-{index}\"]]\n> readable-{index}\n",
        ));
    }

    ftml::reset_work();
    let (html, _, _) = render(&input);
    assert!(
        ftml::work_within_quadratic_bound(64, 4096),
        "work {} exceeded quadratic bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 0);
    assert!(html.contains("[[collapsible"), "{html}");
    assert!(html.contains("readable-0"), "{html}");
    assert!(html.contains("readable-1023"), "{html}");
}

#[test]
fn quoted_collapsible_keeps_inline_body_on_generic_path() {
    let input = concat!(
        "> [[collapsible show=\"show\" hide=\"hide\"]]inline body\n",
        "[[/collapsible]]\n",
        "following content\n",
    );
    let (html, _, errors) = render(input);

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert!(html.contains("inline body"), "{html}");
    assert!(
        html.contains("</blockquote><br />\nfollowing content"),
        "{html}"
    );
    assert!(!html.contains("<p>following content</p>"), "{html}");
}

#[test]
fn quoted_multiline_collapsible_allows_immediate_close_and_spaces() {
    let input = concat!(
        "> [[collapsible show=\"show\" hide=\"hide\"]]\n",
        "> [[/collapsible]]   \n",
        "> following quote\n",
    );
    let (html, _, errors) = render(input);

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
    assert!(html.contains("following quote"), "{html}");
    assert!(!html.contains("[[/collapsible]]"), "{html}");
}

#[test]
fn quoted_midline_close_stays_literal_until_standalone_close() {
    let input = concat!(
        "> [[collapsible show=\"show\"]]\n",
        "> before [[/collapsible]] stray\n",
        "> body after false close\n",
        "> [[/collapsible]]\n",
        "> following quote\n",
    );
    let (html, text, _errors) = render(input);

    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
    assert!(
        html.contains(r#"<div class="collapsible-block-content"><p>before</p></div>"#),
        "{html}"
    );
    assert!(
        html.contains("stray<br />\nbody after false close"),
        "{html}"
    );
    assert!(html.contains("[[/collapsible]]<br />"), "{html}");
    assert!(html.contains("body after false close"), "{html}");
    assert!(html.contains("following quote"), "{html}");
    assert!(!text.contains("[[/collapsible]] stray"), "{text}");
    assert!(text.contains("[[/collapsible]]"), "{text}");
    assert!(text.contains("body after false close"), "{text}");
}

#[test]
fn quoted_close_with_trailing_text_closes_before_the_remaining_line() {
    let input = concat!(
        "> [[collapsible show=\"show\" hide=\"hide\"]]\n",
        "> body\n",
        "> [[/collapsible]] still quoted\n",
        "following page\n",
    );
    let (html, _, _) = render(input);

    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert!(!html.contains("[[collapsible"), "{html}");
    assert!(!html.contains("[[/collapsible]]"), "{html}");
    let quoted = html.find("still quoted").expect("quoted text missing");
    let blockquote_end = html
        .find("</blockquote>")
        .expect("blockquote close missing");
    let following = html.find("following page").expect("following text missing");
    assert!(quoted < blockquote_end, "{html}");
    assert!(blockquote_end < following, "{html}");
}

#[test]
fn quoted_collapsible_ends_at_quote_boundary_before_a_later_close() {
    let (html, _, errors) = render(concat!(
        "> [[collapsible show=\"show\"]]\n",
        "unquoted body\n",
        "[[/collapsible]]\n",
        "following page\n",
    ));
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert!(
        html.contains("</blockquote><p>unquoted body</p><br />\nfollowing page"),
        "{html}"
    );
    assert!(!html.contains("[[collapsible"), "{html}");

    let (html, _, errors) = render(concat!(
        "> [[collapsible show=\"show\"]]\n",
        "> body\n",
        "\n",
        "> [[/collapsible]]\n",
        "following page\n",
    ));
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert!(
        html.contains("<div class=\"collapsible-block-content\"><p>body</p></div>"),
        "{html}"
    );
    assert!(html.contains("</blockquote><p>following page"), "{html}");
    assert!(!html.contains("[[collapsible"), "{html}");
}

#[test]
fn nested_span_does_not_hide_an_earlier_collapsible_close() {
    let input = concat!(
        "> [[collapsible show=\"show\"]]\n",
        "> [[span]]\n",
        "> [[/collapsible]]\n",
        "> [[/span]]\n",
        "\n",
        "> escaped page content\n",
        "> [[/collapsible]]\n",
        "following page\n",
    );
    let (html, _, _) = render(input);

    assert_eq!(
        html.matches("class=\"collapsible-block\"").count(),
        1,
        "{html}"
    );
    assert!(!html.contains("[[collapsible show"), "{html}");
    assert!(html.contains("escaped page content"), "{html}");
    assert!(html.contains("following page"), "{html}");
}

#[test]
fn nested_multiline_inline_collector_prepares_each_quote_prefix() {
    let input = concat!(
        "> [[collapsible show=\"show\"]]\n",
        "> **alpha\n",
        "> beta**\n",
        "> [[/collapsible]]\n",
        "> following quote\n",
    );
    let (html, _, errors) = render(input);

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html.matches("class=\"collapsible-block\"").count(),
        1,
        "{html}"
    );
    assert!(
        html.contains("<strong>alpha<br />\nbeta</strong>"),
        "{html}"
    );
    assert!(html.contains("following quote"), "{html}");
    assert!(!html.contains("&gt; beta"), "{html}");
}

#[test]
fn quoted_collapsible_reuses_block_level_paragraph_semantics() {
    let input = concat!(
        "> [[collapsible show=\"show\"]]\n",
        "> text before rule\n",
        "> ----\n",
        "> text after rule\n",
        "> [[/collapsible]]\n",
    );
    let (html, _, errors) = render(input);

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(html.contains("<p>text before rule</p><hr>"), "{html}");
    assert!(html.contains("<p>text after rule</p>"), "{html}");
    assert!(!html.contains("text before rule<br>"), "{html}");
}

#[test]
fn quoted_collapsible_preserves_nested_native_quote_depths() {
    let input = concat!(
        "> [[collapsible show=\"show\"]]\n",
        ">> nested one\n",
        ">>> nested two\n",
        "> [[/collapsible]]\n",
        "> following quote\n",
        "following page\n",
    );
    let (html, _, errors) = render(input);

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert_eq!(html.matches("<blockquote>").count(), 3, "{html}");
    assert!(html.contains("nested one"), "{html}");
    assert!(html.contains("nested two"), "{html}");
    assert!(html.contains("following quote"), "{html}");
    assert!(html.contains("following page"), "{html}");
    assert!(!html.contains("[[collapsible"), "{html}");
}

#[test]
fn nested_quoted_collapsibles_restore_outer_quote_cursor() {
    let input = concat!(
        "> [[collapsible show=\"outer\"]]\n",
        ">> [[collapsible show=\"inner\"]]\n",
        ">> inner body\n",
        ">> [[/collapsible]]\n",
        "> outer body\n",
        "> [[/collapsible]]\n",
        "> following quote\n",
    );
    let (html, _, errors) = render(input);

    assert!(!errors.is_empty());
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert_eq!(html.matches("<blockquote>").count(), 2, "{html}");
    assert!(
        html.contains("[[collapsible show=&quot;inner&quot;]]"),
        "{html}"
    );
    assert!(html.contains("inner body"), "{html}");
    assert!(html.contains("outer body"), "{html}");
    assert!(html.contains("following quote"), "{html}");
    assert!(
        html.contains(
            "</blockquote><p>outer body<br />\n[[/collapsible]]<br />\nfollowing quote</p>"
        ),
        "{html}"
    );
}

#[test]
fn nested_spaced_quote_collapsible_uses_absolute_depth() {
    let input = concat!(
        "> [[collapsible show=\"outer\"]]\n",
        "> > [[collapsible show=\"inner\"]]\n",
        "> > inner body\n",
        "> > [[/collapsible]]\n",
        "> outer body\n",
        "> [[/collapsible]]\n",
        "> following quote\n",
    );
    let (html, _, errors) = render(input);

    assert!(!errors.is_empty());
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
    assert!(
        html.contains("&gt; [[collapsible show=&quot;inner&quot;]]"),
        "{html}"
    );
    assert!(html.contains("inner body"), "{html}");
    assert!(html.contains("outer body"), "{html}");
    assert!(html.contains("following quote"), "{html}");
    assert!(html.contains("[[/collapsible]]"), "{html}");
    assert!(!html.contains("<p>outer body"), "{html}");
}

#[test]
fn quoted_collapsible_scopes_close_policy_away_from_inline_blocks() {
    let input = concat!(
        "> [[collapsible show=\"show\"]]\n",
        "> [[span]]inline span[[/span]]\n",
        "> [[/collapsible]]\n",
    );
    let (html, _, errors) = render(input);

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert!(html.contains("<span>inline span</span>"), "{html}");
    assert!(!html.contains("[[span]]"), "{html}");
}

#[test]
fn quoted_collapsible_keeps_nested_raw_text_block_markers_literal() {
    let input = concat!(
        "> [[collapsible show=\"show\"]]\n",
        "> [[code]]\n",
        "> hello code\n",
        "> [[/collapsible]] literal code text\n",
        "> [[/code]]\n",
        "> [[raw]]\n",
        "> **raw text**\n",
        "> [[/raw]]\n",
        "> [[/collapsible]]\n",
        "> following quote\n",
    );
    let (html, _, _errors) = render(input);

    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
    assert!(html.contains("hello code"), "{html}");
    assert!(
        !html.contains("[[/collapsible]] literal code text"),
        "{html}"
    );
    assert!(html.contains("literal code text"), "{html}");
    assert!(html.contains("<strong>raw text</strong>"), "{html}");
    assert!(html.contains("[[code]]"), "{html}");
    assert!(html.contains("[[/code]]"), "{html}");
    assert!(html.contains("[[raw]]"), "{html}");
    assert!(html.contains("[[/raw]]"), "{html}");
    assert!(!html.contains("&gt; hello code"), "{html}");
    assert!(html.contains("following quote"), "{html}");
}

#[test]
fn quoted_collapsible_with_trailing_opener_content_closes_at_its_quoted_closer() {
    let source = concat!(
        "[[# toc]]\n",
        "> [[size larger]] [[collapsible show=\"Table of Contents\" hide=\"Fold\"]] [[/size]]\n",
        "> = **Table of Contents**\n",
        "> @@ @@[#nexus List of Nexuses]\n",
        "> @@    @@[#esterberg FP-120 | Esterberg]\n",
        "> [[/collapsible]]\n",
        "\n",
        "> Nexus\n",
        "> /ˈnɛksəs/\n",
        "\n",
        "-----\n",
        "\n",
        "[[collapsible show=\"Adding a Nexus to the List?\" hide=\"I am a block of cheese in a Nexus\"]]\n",
        "\n",
        "**Table of Contents**\n",
        "\n",
        "[[code]]\n",
        "> @@    @@[#name Nx-##| Name]\n",
        "[[/code]]\n",
        "-----\n",
        "\n",
        "**For Nexuses:**\n",
        "\n",
        "[[code]]\n",
        "\n",
        "[[# name]]\n",
        "**Area Class:** Insert Area Class\n",
        "[[/code]]\n",
        "\n",
        "-----\n",
        "\n",
        "**For Free Ports:**\n",
        "\n",
        "[[code]]\n",
        "[[# name]]\n",
        "**Area Class:** ##purple|**Free Port**##\n",
        "[[/code]]\n",
        "\n",
        "[[/collapsible]]\n",
        "\n",
        "[[size 200%]]**Documentation of a Nexus**[[/size]]\n",
    );
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize(source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert_eq!(
        html.matches("class=\"collapsible-block\"").count(),
        2,
        "{html}"
    );
    assert_eq!(tree.code_blocks.len(), 3, "{:?}", tree.code_blocks);
    assert_eq!(html.matches("<div class=\"code\">").count(), 3, "{html}");
    assert!(!html.contains("[[collapsible"), "{html}");
    assert!(!html.contains("[[/collapsible]]"), "{html}");
    assert!(!html.contains("[[code]]"), "{html}");
}

#[test]
fn quoted_collapsible_opener_tails_do_not_hide_the_quoted_closer() {
    for tail in [" ", "\t", " x", " [[/size]]"] {
        let source = format!(
            "> [[collapsible show=\"T\" hide=\"F\"]]{tail}\n> body\n> [[/collapsible]]\n\nB\n\n[[collapsible show=\"A\" hide=\"a\"]]\n[[code]]\nx\n[[/code]]\n[[/collapsible]]\n"
        );
        let (html, _, _) = render(&source);
        assert_eq!(
            html.matches("class=\"collapsible-block\"").count(),
            2,
            "{tail:?}: {html}"
        );
        assert_eq!(
            html.matches("<div class=\"code\">").count(),
            1,
            "{tail:?}: {html}"
        );
    }
}

#[test]
fn wikidot_spaced_and_nested_collapsible_openers_remain_literal() {
    let (html, _, errors) = render(concat!(
        "[[ collapsible hideLocation=\"both\" ]]\n",
        "spaced body\n",
        "[[/collapsible]]\n",
        "[[collapsible show=\"outer\"]]\n",
        "outer body\n",
        "[[collapsible show=\"inner\"]]\n",
        "inner body\n",
        "[[/collapsible]]\n",
        "[[/collapsible]]",
    ));

    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert!(html.contains("[[ collapsible hideLocation="), "{html}");
    assert!(html.contains("spaced body"), "{html}");
    assert!(
        html.contains("[[collapsible show=&quot;inner&quot;]]"),
        "{html}"
    );
    assert!(html.contains("inner body"), "{html}");
    assert!(html.contains("[[/collapsible]]"), "{html}");
    assert!(!errors.is_empty());
}

#[test]
fn quoted_raw_markers_retain_physical_line_breaks_in_collapsible_body() {
    let (html, _, _errors) = render(concat!(
        "> [[collapsible]]\n",
        "> [[raw]]\n",
        "> raw body\n",
        "> [[/raw]]\n",
        "> [[/collapsible]]\n",
    ));

    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert!(
        html.contains("<p>[[raw]]<br />\nraw body<br />\n[[/raw]]</p>"),
        "{html}"
    );
}

#[test]
fn repeated_unclosed_quoted_code_blocks_are_bounded() {
    let mut input = String::from("> [[collapsible show=\"show\"]]\n");
    for index in 0..512 {
        input.push_str(&format!("> [[code]]\n> readable-code-{index}\n",));
    }
    input.push_str("> [[/collapsible]]\n");

    ftml::reset_work();
    let (html, _, _errors) = render(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
    assert!(html.contains("[[code]]"), "{html}");
    assert!(html.contains("readable-code-0"), "{html}");
    assert!(html.contains("readable-code-511"), "{html}");
}

#[test]
fn wikidot_span_keeps_doubled_break_before_collapsible() {
    let (html, _, errors) = render(
        "[[ul]]\n[[li]]\n[[span]]\n[[collapsible]]\n[[code]]\nk\n[[/code]]\n[[/collapsible]]\n[[/span]]\n[[/li]]\n[[/ul]]",
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        html.starts_with(
            "<ul>\n<li><span><br />\n<br /></span>\n<div class=\"collapsible-block\">"
        ),
        "{html}"
    );
    assert_eq!(html.matches("class=\"collapsible-block\"").count(), 1);
}

#[test]
fn wikidot_center_memos_after_raw_div_samples_renders_collapsible() {
    let input = include_str!(
        "../../test/collapsible/wikidot-center-after-raw-div-samples-memos/input.ftml"
    );
    let (html, _, _errors) = render(input);
    assert!(
        !html.contains("[[collapsible"),
        "collapsible opener should not render literally: {html}"
    );
    assert!(
        html.contains("More&nbsp;memos"),
        "expected folded label: {html}"
    );
    assert!(html.contains("class=\"collapsible-block\""));
}

#[test]
fn wikidot_same_line_collapsible_relines_pipe_table_body() {
    for source in [
        "[[collapsible show=\"s\" hide=\"h\"]]|||| x ||||||[[/collapsible]]",
        ">  [[collapsible show=\"s\" hide=\"h\"]]|||| x ||||||[[/collapsible]]",
    ] {
        let (html, _, errors) = render(source);
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        assert!(
            html.contains("<table class=\"wiki-content-table\">\n<tr>\n<td colspan=\"2\">x</td>\n</tr>\n</table>"),
            "{source:?}: {html}",
        );
    }
}

#[test]
fn wikidot_collapsible_head_consumes_valid_size_in_quoted_attributes() {
    let (html, _, errors) = render(
        "[[collapsible show=\"+ open\" hide=\"- [[size 150%]]close[[/size]]\"]]\nbody\n[[/collapsible]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;open</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\"></a></div><div class=\"collapsible-block-content\"><p>body</p></div></div></div>",
    );

    let (html_show, _, errors) = render(
        "[[collapsible show=\"+ [[size 150%]]open[[/size]]\" folded=\"no\"]]\nbody\n[[/collapsible]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html_show,
        "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\" style=\"display:none\"><a class=\"collapsible-block-link\" href=\"javascript:;\"></a></div><div class=\"collapsible-block-unfolded\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>body</p></div></div></div>",
    );

    let (html_invalid, _, _) = render(
        "[[collapsible show=\"+ [[size bogus]]open[[/size]]\" hide=\"- close\"]]\nbody\n[[/collapsible]]",
    );
    assert!(
        html_invalid.contains("<div class=\"collapsible-block-content\"><p>open[[/size]]&quot; hide=&quot;- close&quot;]]<br />\nbody</p></div>"),
        "{html_invalid}",
    );

    let (html_unclosed, _, _) = render(
        "[[collapsible show=\"+ [[size 150%]]open\" hide=\"- close\"]]\nbody\n[[/collapsible]]",
    );
    assert!(
        html_unclosed.contains("<div class=\"collapsible-block-content\"><p>open&quot; hide=&quot;- close&quot;]]<br />\nbody</p></div>"),
        "{html_unclosed}",
    );
}

#[test]
fn wikidot_quoted_size_wrapped_collapsible_keeps_body_inside_content() {
    let repro = concat!(
        "> [[size 100%]] [[collapsible show=\"a\" hide=\"b\"]] [[/size]]\n",
        "> body\n",
        "> [[size 100%]] [[/collapsible]] [[/size]]",
    );
    let (html, _, errors) = render(repro);
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        html.contains(
            "<div class=\"collapsible-block-content\"><p><br />\nbody<br /></p></div>"
        ),
        "{html}",
    );
    assert!(!html.contains("</div></div></div> <p>body</p>"), "{html}");

    let multiline = concat!(
        ">> [[size 100%]] [[collapsible show=\"a\" hide=\"b\"]] [[/size]]\n",
        ">> line1\n",
        ">> line2\n",
        ">> [[size 100%]] [[/collapsible]] [[/size]]",
    );
    let (html, _, errors) = render(multiline);
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        html.contains("<div class=\"collapsible-block-content\"><p><br />\nline1<br />\nline2<br /></p></div>"),
        "{html}",
    );
}

/// Live-pinned against saved Wikidot page
/// `https://sandbox-for-codex.wikidot.com/n10-en-triage-20261208-120156-5cf1a104`
/// (rev 0, `revision_id=1548880178`, case `n10_16_bq_collapsible_singleline_table`).
#[test]
fn quoted_collapsible_singleline_explicit_table_renders_table() {
    let source = concat!(
        "> [[collapsible show=\"S\" hide=\"H\"]]\n",
        "> [[table]][[row]][[cell]]\n",
        "> [[/cell]][[/row]][[/table]]\n",
        "> [[/collapsible]]",
    );
    let (html, _, errors) = render(source);
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html,
        concat!(
            "<blockquote>",
            "<div class=\"collapsible-block\">",
            "<div class=\"collapsible-block-folded\">",
            "<a class=\"collapsible-block-link\" href=\"javascript:;\">S</a>",
            "</div>",
            "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
            "<div class=\"collapsible-block-unfolded-link\">",
            "<a class=\"collapsible-block-link\" href=\"javascript:;\">H</a>",
            "</div>",
            "<div class=\"collapsible-block-content\">",
            "<table>\n<tr>\n<td></td>\n</tr>\n</table>",
            "</div>",
            "</div>",
            "</div>",
            "</blockquote>",
        ),
    );
}

#[test]
fn wikidot_collapsible_empty_raw_span_labels_render_empty_links() {
    for source in [
        "[[collapsible show=\"@@@@\" hide=\"@@@@\"]]\nhi\n[[/collapsible]]",
        "[[collapsible show=\"@@@@@\" hide=\"@@@@@@\"]]\nhi\n[[/collapsible]]",
        "[[collapsible show=\"@@@@hi\" hide=\"hi@@@@\"]]\nhi\n[[/collapsible]]",
        "[[collapsible show=\" @@@@ \" hide=\"@@@@ @@@@\"]]\nhi\n[[/collapsible]]",
    ] {
        let (html, _, errors) = render(source);
        assert!(errors.is_empty(), "{source}: {errors:#?}");
        assert_eq!(
            html,
            concat!(
                "<div class=\"collapsible-block\">",
                "<div class=\"collapsible-block-folded\">",
                "<a class=\"collapsible-block-link\" href=\"javascript:;\"></a>",
                "</div>",
                "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
                "<div class=\"collapsible-block-unfolded-link\">",
                "<a class=\"collapsible-block-link\" href=\"javascript:;\"></a>",
                "</div>",
                "<div class=\"collapsible-block-content\"><p>hi</p></div>",
                "</div>",
                "</div>",
            ),
            "{source}",
        );
    }

    let (only_show, _, errors) =
        render("[[collapsible show=\"@@@@\"]]\nhi\n[[/collapsible]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        only_show.contains("<div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\"></a></div>"),
        "{only_show}",
    );
    assert!(
        only_show.contains("–&nbsp;hide&nbsp;block</a>"),
        "{only_show}"
    );

    let (only_hide, _, errors) =
        render("[[collapsible hide=\"@@@@\"]]\nhi\n[[/collapsible]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        only_hide.contains("+&nbsp;show&nbsp;block</a>"),
        "{only_hide}"
    );
    assert!(
        only_hide.contains("<div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\"></a></div>"),
        "{only_hide}",
    );

    let (literal_three, _, errors) =
        render("[[collapsible show=\"@@@\"]]\nhi\n[[/collapsible]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(literal_three.contains(">@@@</a>"), "{literal_three}");
}

#[test]
fn wikidot_collapsible_preserves_paragraphs_around_and_inside_scored_list() {
    let (html, _, errors) = render(
        "[[collapsible]]\ngamma212\n[[ol_]]\n\n[[li]]\na\n\nb[[/li]]\n[[/ol]]\n[[/collapsible]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    // Superseded by REFCORR363 (dh01): scoped scored item blank runs collapse.
    assert!(
        html.contains(
            "<div class=\"collapsible-block-content\"><p>gamma212</p><ol>\n<li>ab</li>\n</ol></div>"
        ),
        "{html}",
    );
}

#[test]
fn wikidot_refcorr172_size_collapsible_trailing_whitespace_preserves_leading_break() {
    let expected_with_trailing_span = concat!(
        "<div class=\"collapsible-block\">",
        "<div class=\"collapsible-block-folded\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">o</a></span></div>",
        "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
        "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">c</a></span></div>",
        "<div class=\"collapsible-block-content\"><p><span style=\"font-size:90%;\"><br />\ninside</span></p></div>",
        "</div></div><span style=\"font-size:90%;\"><br /></span>",
    );
    let (tab_html, _, errors) = render(
        "[[size 90%]]\n[[collapsible show=\"o\" hide=\"c\"]]\t\ninside\n[[/collapsible]]\n[[/size]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(tab_html, expected_with_trailing_span);

    let (space_html, _, errors) = render(
        "[[size 90%]]\n[[collapsible show=\"o\" hide=\"c\"]] \ninside\n[[/collapsible]]\n[[/size]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(space_html, expected_with_trailing_span);

    let (inner_close_html, _, errors) = render(
        "[[size 90%]]\n[[collapsible show=\"o\" hide=\"c\"]]\t\ninside[[/size]]\n[[/collapsible]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        inner_close_html,
        concat!(
            "<div class=\"collapsible-block\">",
            "<div class=\"collapsible-block-folded\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">o</a></span></div>",
            "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
            "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">c</a></span></div>",
            "<div class=\"collapsible-block-content\"><p><span style=\"font-size:90%;\"><br />\ninside</span></p></div>",
            "</div></div>",
        ),
    );

    let (plain_html, _, errors) = render(
        "[[size 90%]]\n[[collapsible show=\"o\" hide=\"c\"]]\ninside\n[[/collapsible]]\n[[/size]]",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        plain_html,
        concat!(
            "<div class=\"collapsible-block\">",
            "<div class=\"collapsible-block-folded\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">o</a></span></div>",
            "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
            "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:90%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">c</a></span></div>",
            "<div class=\"collapsible-block-content\"><p><span style=\"font-size:90%;\">inside</span></p></div>",
            "</div></div><span style=\"font-size:90%;\"><br /></span>",
        ),
    );
}

#[test]
fn heading_line_second_collapsible_parses_as_collapsible_block() {
    let (html, _, errors) =
        render("+ [[collapsible]]x[[/collapsible]] [[collapsible]]y[[/collapsible]]");
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        html.matches("class=\"collapsible-block\"").count(),
        2,
        "{html}",
    );
    assert!(
        html.contains(
            "<div class=\"collapsible-block-content\"><p><span>y</span></p></div>"
        ),
        "{html}",
    );
}

#[test]
fn wikidot_refcorr242_parity() {
    const COLL_OPEN: &str = concat!(
        "<div class=\"collapsible-block\">",
        "<div class=\"collapsible-block-folded\"><span style=\"font-size:110%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;S</a></span></div>",
        "<div class=\"collapsible-block-unfolded\" style=\"display:none\">",
        "<div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:110%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;H</a></span></div>",
        "<div class=\"collapsible-block-content\">",
    );
    let cases: &[(&str, &str, String)] = &[
        (
            "rc242-01",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]x[[/size]]\n[[/collapsible]]\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div></div></div><br />\nAfter<br />\n"),
        ),
        (
            "rc242-03",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]x[[/size]] tail-in-coll\n[[/collapsible]]\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span> tail-in-coll</span></p></div></div></div><br />\nAfter<br />\n"),
        ),
        (
            "rc242-04",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]a[[/size]] [[size 80%]]b[[/size]]\n[[/collapsible]]\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">a</span> <span style=\"font-size:80%;\">b</span></span></p></div></div></div><br />\nAfter<br />\n"),
        ),
        (
            "rc242-05",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\nline1\n[[size 90%]]x[[/size]]\nline3\n[[/collapsible]]\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\">line1<br />\n<span style=\"font-size:90%;\">x</span><br />\nline3</span></p></div></div></div><br />\nAfter<br />\n"),
        ),
        (
            "rc242-06",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[span class=\"b\"]]x[[/span]]\n[[/collapsible]]\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span class=\"b\">x</span></span></p></div></div></div><br />\nAfter<br />\n"),
        ),
        (
            "rc242-07",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\" hideLocation=\"both\"]]\n[[size 90%]]x[[/size]]\n[[/collapsible]]\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;H</a></div></div></div><br />\nAfter<br />\n"),
        ),
        (
            "rc242-08",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]x[[/size]]\n[[/collapsible]]\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div></div></div><br />\n"),
        ),
        (
            "rc242-09",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\nlead [[size 90%]]x[[/size]]\n[[/collapsible]]\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\">lead <span style=\"font-size:90%;\">x</span></span></p></div></div></div><br />\nAfter<br />\n"),
        ),
        (
            "rc242-10",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]x[[/size]]\n[[/collapsible]]\n\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div></div></div><p>After<br /></p>"),
        ),
        (
            "rc242-11",
            "[[size 110%]]\n[[collapsible show=\"+ S\" hide=\"- H\"]]\nx\n[[/collapsible]]\nAfter\n[[/size]]",
            format!("{COLL_OPEN}<p><span style=\"font-size:110%;\">x</span></p></div></div></div><span style=\"font-size:110%;\"><br />\nAfter<br /></span>"),
        ),
        (
            "rc242-12",
            "[[size 110%]]\n[[div]]\n[[size 90%]]x[[/size]]\n[[/div]]\nAfter\n[[/size]]",
            "<div><p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">x</span></span></p></div><br />\nAfter<br />\n".to_string(),
        ),
    ];
    for (name, input, expected) in cases {
        let (html, _, _) = render(input);
        assert_eq!(html, *expected, "case: {name}");
    }
    let (rc02_html, _, _) = render(
        "[[size 110%]]  \n[[collapsible show=\"+ S\" hide=\"- H\"]]\n[[size 90%]]inside coll[[/size]]  \n[[/collapsible]]  \n[[tabview]]\n[[tab T]]\n[[size 130%]]inside tab[[/size]]  \n[[/tab]]\n[[/tabview]]\n[[/size]]\n[[size 140%]]unclosed-at-eof",
    );
    assert!(
        rc02_html.starts_with(&format!(
            "{COLL_OPEN}<p><span style=\"font-size:110%;\"><span style=\"font-size:90%;\">inside coll</span></span></p></div></div></div><br />\n"
        )),
        "rc242-02 prefix: {rc02_html}",
    );
    assert!(
        rc02_html.contains("<p><span style=\"font-size:130%;\">inside tab</span></p>")
            && rc02_html.ends_with("<br />\n<br />\n[[size 140%]]unclosed-at-eof"),
        "rc242-02 tail: {rc02_html}",
    );
}

#[test]
fn wikidot_refcorr289_827_crossed_collapsible_sibling_li_tail() {
    let (html, _, _) = render(
        "[[collapsible]]\n[[ol_]][[li]][[collapsible]]c1[[/collapsible]][[/li]][[li]]i2[[/li]]\n\ntail1[[/ol]]\n[[/collapsible]]\n\npara",
    );
    assert!(
        html.contains("<ol>\n<li>[[collapsible]]c1</li>\n</ol></div></div></div><ul>\n<li>i2tail1</li>\n<li style=\"list-style: none\">[[/collapsible]]</li>\n</ul><p>para</p>"),
        "rc289-09 html: {html}",
    );
}

#[test]
fn wikidot_email_placeholder_counter_tabview() {
    let page_info = dummy_page_info();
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

    let cases: &[(&str, &str, usize)] = &[
        (
            "basic",
            "[[tabview]]\n[[tab 1]]\nval\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "two_tabs",
            "[[tabview]]\n[[tab 1]]\na\n[[/tab]]\n[[tab 2]]\nb\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "tabs_alias",
            "[[tabs]]\n[[tab 1]]\na\n[[/tab]]\n[[/tabs]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "mixed_alias",
            "[[tabview]]\n[[tab 1]]\na\n[[/tab]]\n[[/tabs]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "case_ci",
            "[[TaBvIeW]]\n[[TAB X]]\na\n[[/TAB]]\n[[/TaBvIeW]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "attrs",
            "[[tabview class=\"w\"]]\n[[tab X]]\na\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "trailing_spaces",
            "[[tabview]]\n[[tab X]]\na\n[[/tab]]\n[[/tabview]]   \n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "empty_body",
            "[[tabview]]\n[[tab X]]\n\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            8,
        ),
        (
            "adjacent",
            "[[tabview]]\n[[tab 1]]\na\n[[/tab]]\n[[/tabview]]\n[[tabview]]\n[[tab 2]]\nb\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            18,
        ),
        (
            "with_list",
            "[[tabview]]\n[[tab X]]\n* a\n* b\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            14,
        ),
        (
            "with_bq",
            "[[tabview]]\n[[tab X]]\n> a\n> b\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "with_divalign",
            "[[tabview]]\n[[tab X]]\n[[=]]\nY\n[[/=]]\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            16,
        ),
        (
            "email_before",
            "[reader@example.org [[$first$]]]\n\n[[tabs]]\n[[tab X]]\nw\n[[/tab]]\n[[/tabs]]",
            10,
        ),
        (
            "prot_tabview",
            "@@[[tabview]]\n[[tab X]]\nw\n[[/tab]]\n[[/tabview]]@@\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "prot_tab_close",
            "[[tabview]]\n[[tab X]]\n@@[[/tab]]@@\nw\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "prot_closer",
            "[[tabview]]\n[[tab X]]\nw\n[[/tab]]\n@@[[/tabview]]@@\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "bad_opener",
            "[[tabviewx]]\n[[tab X]]\nw\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "tab_bare",
            "[[tabview]]\n[[tab]]\nw\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "no_closer",
            "[[tabview]]\n[[tab X]]\nw\n[[/tab]]\n\n[reader@example.org [[$x$]]]",
            8,
        ),
        (
            "closer_at_eof",
            "[reader@example.org [[$x$]]]\n[[tabview]]\n[[tab X]]\nw\n[[/tab]]\n[[/tabview]]",
            9,
        ),
        (
            "no_tab_inside",
            "[[tabview]]\nplain\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "mid_line_skip",
            "x [[tabview]]\n[[tab X]]\nw\n[[/tab]]\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "tab_no_close",
            "[[tabview]]\n[[tab X]]\nw\n[[/tabview]]\n\n[reader@example.org [[$x$]]]",
            8,
        ),
        (
            "closer_bad",
            "[[tabview]]\n[[tab X]]\nw\n[[/tab]]\n[[/tabviewx]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "closer_eof_after_tab",
            "[reader@example.org [[$x$]]]\n[[tabview]]\n[[tab X]]\nw\n[[/tab]]",
            7,
        ),
        (
            "tab_short_at_eof",
            "[reader@example.org [[$x$]]]\n[[tabview]]\n[[tab",
            5,
        ),
    ];
    for &(id, source, expected) in cases {
        assert_eq!(counter(source), expected, "case {id}");
    }
}

#[test]
fn wikidot_collapsible_keeps_trailing_break_before_indented_comment_or_empty_list() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render_prepped = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for source in [
        "[[collapsible]]\n[[image a.png]]\n [!-- c --]\n[[/collapsible]]",
        "[[collapsible]]\n[[image a.png]]\n[[ul]][[/ul]]\n[[/collapsible]]",
    ] {
        let html = render_prepped(source);
        assert!(html.contains("class=\"image\"><br />"), "{source}: {html}");
    }
    let after_div = render_prepped(
        "[[collapsible]]\n[[div]]\nx\n[[/div]]\n [!-- c --]\n[[/collapsible]]",
    );
    assert!(
        after_div.contains("<div><p>x</p></div><br />\n</div>"),
        "{after_div}"
    );
    let quoted = render_prepped(
        "> [[collapsible]]\n> [[div]]\n> x\n> [[/div]]\n>  [!-- c --]\n> [[/collapsible]]",
    );
    assert!(
        quoted.contains("<div><p>x</p></div><br />\n</div>"),
        "{quoted}"
    );
    let align_html = render_prepped("[[=]]\n[[div]]\nx\n[[/div]]\n [[/=]]");
    assert_eq!(
        align_html,
        "<div style=\"text-align: center;\"><div><p>x</p></div><br /></div>"
    );
    let note_html = render_prepped("[[note]]\n[[div]]\nx\n[[/div]]\n [[/note]]");
    assert_eq!(
        note_html,
        "<div class=\"wiki-note\"><div><p>x</p></div><br /></div>"
    );
}

#[test]
fn wikidot_collapsible_trailing_space_break_matrix() {
    let page_info = dummy_page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render_prepped = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for suppressed in [
        "[[collapsible]] \n[[div]]\nx\n[[/div]]\n[[/collapsible]]",
        "[[collapsible]] \n[[note]]\nx\n[[/note]]\n[[/collapsible]]",
        "[[collapsible]] \n[[code]]\nx\n[[/code]]\n[[/collapsible]]",
        "[[collapsible]] \n[[=image a.png]]\n[[/collapsible]]",
        "[[collapsible]] \n[[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]]\n[[/collapsible]]",
        "[[collapsible]] \n[[math]]\nx\n[[/math]]\n[[/collapsible]]",
        "[[collapsible]] \n~~~~\n[[/collapsible]]",
        "[[collapsible]] \n[[toc]]\n[[/collapsible]]",
        "[[collapsible]] \n[[footnoteblock]]\n[[/collapsible]]",
        "[[collapsible]] \n[[bibliography]]\n: a : b\n[[/bibliography]]\n[[/collapsible]]",
        "[[collapsible]] \n[[gallery]]\n[[/gallery]]\n[[/collapsible]]",
        "> [[collapsible]] \n> \n> hello\n> [[/collapsible]]",
        ">> [[collapsible]] \n>> \n>> hello\n>> [[/collapsible]]",
    ] {
        let html = render_prepped(suppressed);
        assert!(
            !html.contains("<div class=\"collapsible-block-content\"><br />")
                && !html.contains("<div class=\"collapsible-block-content\"><p><br />"),
            "{suppressed}: {html}"
        );
    }

    for kept in [
        "[[collapsible]] \n[[image a.png]]\n[[/collapsible]]",
        "[[collapsible]] \n|| a || b ||\n[[/collapsible]]",
        "[[collapsible]] \n: a : b\n[[/collapsible]]",
        "[[collapsible]] \n[[tabview]]\n[[tab a]]\nx\n[[/tab]]\n[[/tabview]]\n[[/collapsible]]",
        "> [[collapsible]] \n>  \n> hello\n> [[/collapsible]]",
    ] {
        let html = render_prepped(kept);
        assert!(
            html.contains("<div class=\"collapsible-block-content\"><br />")
                || html.contains("<div class=\"collapsible-block-content\"><p><br />"),
            "{kept}: {html}"
        );
    }
}
