use ftml::data::{PageInfo, PageRef, ScoreValue};
use ftml::delayed::{
    DelayedInput, GeneratedInput, GeneratedKind, GeneratedValue, InputSegment,
    SlotBindings, SlotId, TextOrigin, parse_delayed_list,
};
use ftml::layout::Layout;
use ftml::parsing::{ParseError, ParseErrorKind};
use ftml::render::{Render, html::HtmlRender, text::TextRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("raw-ownership"),
        category: None,
        site: Cow::Borrowed("syntax-differential"),
        title: Cow::Borrowed("Raw ownership"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    }
}

fn render(source: &str) -> (String, String, Vec<ParseError>) {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    let text = TextRender.render(&tree, &page_info, &settings);
    (html, text, errors)
}

fn render_clean(source: &str) -> (String, String) {
    let (html, text, errors) = render(source);
    assert!(errors.is_empty(), "{source:?}: {errors:#?}");
    (html, text)
}

fn assert_owner_rollback(errors: &[ParseError], source: &str) {
    assert!(
        errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::RuleFailed),
        "{source:?}: {errors:#?}",
    );
    assert!(
        errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::NoRulesMatch),
        "{source:?}: {errors:#?}",
    );
}

#[test]
fn evidenced_raw_delimiter_and_owner_matrix_matches_wikidot() {
    for (source, expected_html, expected_text, rolls_back) in [
        (
            "@@A@@@@B@@",
            r#"<p><span style="white-space: pre-wrap;">A</span>@@B@@</p>"#,
            "A@@B@@",
            true,
        ),
        (
            "@@<b>A&B</b>@@",
            r#"<p>@<span style="white-space: pre-wrap;">b&gt;A&amp;B&lt;/b</span>@</p>"#,
            "@b>A&B</b@",
            false,
        ),
        (
            "[[[scp-002|@@A@@]]]",
            r#"<p>[[[scp-002|<span style="white-space: pre-wrap;">A</span>]]]</p>"#,
            "[[[scp-002|A]]]",
            true,
        ),
        (
            r#"[[span title="@@A@@"]]X[[/span]]"#,
            "<p><span>X</span></p>",
            "X",
            false,
        ),
    ] {
        let (html, text, errors) = render(source);
        assert_eq!(
            (html, text),
            (expected_html.to_owned(), expected_text.to_owned())
        );
        if rolls_back {
            assert_owner_rollback(&errors, source);
        } else {
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        }
    }
}

#[test]
fn raw_precedence_controls_keep_their_existing_owners() {
    for (source, expected_html) in [
        (
            "@@A@@ @@B@@",
            concat!(
                r#"<p><span style="white-space: pre-wrap;">A</span> "#,
                r#"<span style="white-space: pre-wrap;">B</span></p>"#,
            ),
        ),
        (
            "[https://example.com @@A@@]",
            concat!(
                r#"<p>[<a href="https://example.com">https://example.com</a> "#,
                r#"<span style="white-space: pre-wrap;">A</span>]</p>"#,
            ),
        ),
        (
            "+ @@A@@",
            concat!(
                r#"<h1 id="toc0"><span>"#,
                r#"<span style="white-space: pre-wrap;">A</span></span></h1>"#,
            ),
        ),
        (
            "||@@A@@||",
            concat!(
                "<table class=\"wiki-content-table\">\n<tr>\n<td>",
                r#"<span style="white-space: pre-wrap;">A</span>"#,
                "</td>\n</tr>\n</table>",
            ),
        ),
        (
            "@@[[#if 1 | A | B ]]@@",
            r#"<p><span style="white-space: pre-wrap;">[[#if&#32;1&#32;|&#32;A&#32;|&#32;B&#32;]]</span></p>"#,
        ),
        (
            "[[code]]\n@@A@@\n[[/code]]",
            "<div class=\"code\">\n<pre><code>@@A@@</code></pre></div>",
        ),
    ] {
        assert_eq!(render_clean(source).0, expected_html, "{source:?}");
    }
}

#[test]
fn malformed_and_angle_boundary_controls_preserve_exact_residual_text() {
    for (source, expected_html, expected_text) in [
        ("@@A", "<p>@@A</p>", "@@A"),
        ("@@A\nB@@", "<p>@@A<br />\nB@@</p>", "@@A\nB@@"),
        (
            "@<&amp;>@",
            r#"<p><span style="white-space: pre-wrap;">&amp;</span></p>"#,
            "&",
        ),
        (
            "@@&amp;@@",
            r#"<p><span style="white-space: pre-wrap;">&amp;amp;</span></p>"#,
            "&amp;",
        ),
    ] {
        let (html, text, errors) = render(source);
        assert_eq!(html, expected_html, "{source:?}");
        assert_eq!(text, expected_text, "{source:?}");
        if source.starts_with("@@A") {
            assert!(
                errors.iter().any(|error| matches!(
                    error.kind(),
                    ParseErrorKind::EndOfInput | ParseErrorKind::RuleFailed
                )),
                "{source:?}: {errors:#?}",
            );
        } else {
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        }
    }
}

#[test]
fn inline_math_and_raw_composition_matches_live_owner_transfer() {
    for (source, expected_html, expected_text, rolls_back) in [
        (
            "[[$OUTER @@INNER@@ TAIL$]]",
            r#"<p><span class="math-inline">$$</span></p>"#,
            "",
            false,
        ),
        (
            "[[$@@INNER@@$]]",
            r#"<p><span class="math-inline">$$</span></p>"#,
            "",
            false,
        ),
        (
            "[[$OUTER @@INNER$]] TAIL@@",
            concat!(
                r#"<p>[[$OUTER <span style="white-space: pre-wrap;">"#,
                "INNER$]]&#32;TAIL</span></p>",
            ),
            "[[$OUTER INNER$]] TAIL",
            true,
        ),
    ] {
        let (html, text, errors) = render(source);
        assert_eq!(html, expected_html, "{source:?}");
        assert_eq!(text, expected_text, "{source:?}");
        if rolls_back {
            assert_owner_rollback(&errors, source);
        } else {
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        }
    }
}

#[test]
fn incomplete_raw_marker_inside_math_does_not_gain_owner_authority() {
    assert_eq!(
        render_clean("[[$A @@ B$]]"),
        (
            r#"<p><span class="math-inline">$A @@ B$</span></p>"#.to_owned(),
            String::new(),
        ),
    );
}

#[test]
fn rawold_wrapped_code_block_renders_empty_like_wikidot() {
    let (html, _text, _errors) = render("``\n[[code]]\n**x**\n[[/code]]\n``");
    assert_eq!(html, "");
}

#[test]
fn long_closed_runs_and_unclosed_candidates_remain_bounded() {
    let closed_run = "@".repeat(65_536);
    let unclosed = format!("@@{}", "A@".repeat(32_768));
    ftml::reset_work();

    let (closed_html, _, _) = render(&closed_run);
    let (unclosed_html, unclosed_text, errors) = render(&unclosed);

    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
    assert!(closed_html.len() <= closed_run.len() + 16);
    assert_eq!(unclosed_text, unclosed);
    assert!(unclosed_html.len() <= unclosed.len() * 2 + 16);
    assert!(
        errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::RuleFailed)
    );
}

#[test]
fn continuation_before_crossline_close_preserves_raw_span() {
    let (html, text) = render_clean("@@x\\\n@@");
    assert_eq!(
        html,
        r#"<p><span style="white-space: pre-wrap;">x\</span></p>"#,
    );
    assert_eq!(text, "x\\");
}

#[test]
fn raw_escapes_preserve_literal_replacement_character_in_wikidot() {
    for (source, expected_html, expected_text) in [
        (
            "@@raw \u{fffd} text@@",
            "<p><span style=\"white-space: pre-wrap;\">raw&#32;\u{fffd}&#32;text</span></p>",
            "raw \u{fffd} text",
        ),
        (
            "@@a\u{fffd}\u{fffd}b@@",
            "<p><span style=\"white-space: pre-wrap;\">a\u{fffd}\u{fffd}b</span></p>",
            "a\u{fffd}\u{fffd}b",
        ),
        (
            "@@\u{fffd}@@",
            "<p><span style=\"white-space: pre-wrap;\">\u{fffd}</span></p>",
            "\u{fffd}",
        ),
        (
            "@@raw @\u{fffd}@ text@@",
            "<p><span style=\"white-space: pre-wrap;\">raw&#32;@\u{fffd}@&#32;text</span></p>",
            "raw @\u{fffd}@ text",
        ),
        (
            "@<raw \u{fffd} text>@",
            "<p><span style=\"white-space: pre-wrap;\">raw&#32;\u{fffd}&#32;text</span></p>",
            "raw \u{fffd} text",
        ),
        (
            "``raw \u{fffd} text``",
            "<p>raw \u{fffd} text</p>",
            "raw \u{fffd} text",
        ),
        (
            "before \u{fffd} after",
            "<p>before after</p>",
            "before after",
        ),
    ] {
        let (html, text) = render_clean(source);
        assert_eq!(html, expected_html, "{source:?}");
        assert_eq!(text, expected_text, "{source:?}");
    }
}

#[test]
fn generated_slots_over_raw_delimiters_are_not_delimiters() {
    let page_info = page_info();
    let mut sources = vec![String::new()];
    for _ in 0..3 {
        let longest = sources.last().map_or(0, String::len);
        let grown = sources
            .iter()
            .filter(|source| source.len() == longest)
            .flat_map(|source| ['@', '<', '>', 'a'].map(|next| format!("{source}{next}")))
            .collect::<Vec<_>>();
        sources.extend(grown);
    }
    sources.extend(
        [
            "@@@@@",
            "@@a@@",
            "@<a>@",
            "@@<<>>@@\n",
            "@@a@@@@b@@",
            "@@@a@@@",
            "@<a>@@<b>@",
        ]
        .map(str::to_owned),
    );
    for source in sources.iter().filter(|source| source.contains('@')) {
        for first in 0..source.len() {
            for second in first..source.len() {
                let mut slots = vec![first, second];
                slots.dedup();
                assert_slots_survive(source, &slots, &page_info);
            }
        }
    }
}

fn assert_slots_survive(source: &str, slots: &[usize], page_info: &PageInfo<'_>) {
    let mut segments = Vec::new();
    let mut cursor = 0;
    for (index, &slot) in slots.iter().enumerate() {
        segments.push(InputSegment::text(cursor..slot, TextOrigin::Authored));
        segments.push(InputSegment::generated(GeneratedInput {
            source_range: slot..slot + 1,
            id: SlotId::new(1),
            kind: GeneratedKind::PageLink,
            occurrence: index as u32,
        }));
        cursor = slot + 1;
    }
    segments.push(InputSegment::text(
        cursor..source.len(),
        TextOrigin::Authored,
    ));
    let input = DelayedInput::new(source, segments).expect("ordered segments");
    let bindings = SlotBindings::new(vec![(
        SlotId::new(1),
        GeneratedValue::PageLink {
            page: PageRef::page_only("slot-target"),
            label: Cow::Borrowed("Slot"),
        },
    )])
    .expect("one binding");
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let settings = WikitextSettings::from_mode(WikitextMode::List, layout);
        let delayed = parse_delayed_list(&input, page_info, &settings)
            .unwrap_or_else(|error| panic!("{source:?} {slots:?}: {error:?}"));
        let bound = delayed.bind(&bindings).expect("matching binding");
        let html = bound.render_html(page_info, &settings).body().to_owned();
        assert!(
            html.contains("Slot"),
            "{layout:?} {source:?} {slots:?}: {html}"
        );
    }
}

#[test]
fn generated_slot_over_second_raw_span_closer_stops_the_raw_run() {
    // An angle raw immediately followed by a `@@...@@` raw. A generated
    // slot over the second span's closing delimiter means those bytes
    // cannot delimit a raw span: the raw run stops after the angle raw,
    // the `@@b` tail is ordinary text, and the slot renders in place.
    let page_info = page_info();
    let source = "@<a>@\u{40}@b@@";
    let input = DelayedInput::new(
        source,
        vec![
            InputSegment::text(0..8, TextOrigin::Authored),
            InputSegment::generated(GeneratedInput {
                source_range: 8..9,
                id: SlotId::new(1),
                kind: GeneratedKind::PageLink,
                occurrence: 0,
            }),
            InputSegment::text(9..10, TextOrigin::Authored),
        ],
    )
    .expect("ordered segments");
    let bindings = SlotBindings::new(vec![(
        SlotId::new(1),
        GeneratedValue::PageLink {
            page: PageRef::page_only("slot-target"),
            label: Cow::Borrowed("Slot"),
        },
    )])
    .expect("one binding");
    for (layout, expected) in [
        (
            Layout::Wikidot,
            "<p><span style=\"white-space: pre-wrap;\">a</span>@@b<a href=\"/slot-target\">Slot</a>@</p>",
        ),
        (
            Layout::Wikijump,
            "<p><span class=\"wj-raw\">a</span>@@b<a class=\"wj-link wj-link-internal\" data-link-type=\"page\" href=\"/slot-target\">Slot</a>@</p>",
        ),
    ] {
        let settings = WikitextSettings::from_mode(WikitextMode::List, layout);
        let delayed = parse_delayed_list(&input, &page_info, &settings)
            .unwrap_or_else(|error| panic!("{layout:?}: {error:?}"));
        let bound = delayed.bind(&bindings).expect("matching binding");
        let html = bound.render_html(&page_info, &settings);
        assert_eq!(html.body(), expected, "{layout:?}");
    }
}
