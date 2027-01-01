/*
 * conditionals/tests.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU Affero General Public License for more details.
 *
 * You should have received a copy of the GNU Affero General Public License
 * along with this program. If not, see <http://www.gnu.org/licenses/>.
 */
use super::*;
use crate::data::PageInfo;
use crate::layout::Layout;
use crate::preproc::WikidotZeroOperatorPolicy;
use crate::render::{Render, html::HtmlRender};
use crate::settings::{WikitextMode, WikitextSettings};

pub(super) const ROOT: SourceIdentity = SourceIdentity {
    source: 1,
    occurrence: 0,
    owner: SourceOwner::Root,
};

pub(super) fn include(occurrence: u64) -> SourceIdentity {
    SourceIdentity {
        source: 2,
        occurrence,
        owner: SourceOwner::Include(occurrence),
    }
}

pub(super) fn root(text: &str) -> ComposedSource {
    ComposedSource::authored(text, ROOT)
}

pub(super) fn settings() -> WikitextSettings {
    WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
}

pub(super) fn assert_origins(composed: &ComposedSource) {
    let mut end = 0;
    for span in composed.origins() {
        assert_eq!(span.range.start, end);
        assert!(!span.range.is_empty());
        assert!(composed.text().get(span.range.clone()).is_some());
        assert_eq!(
            span.source_start.is_some(),
            matches!(span.origin, SourceOrigin::Authored(_))
        );
        end = span.range.end;
    }
    assert_eq!(end, composed.text().len());
}

pub(super) fn resolve(source: &ComposedSource) -> ComposedSource {
    let output = resolve_wikidot_conditionals(source, ConditionalPolicy::default());
    assert_origins(&output);
    output
}

#[test]
fn parser_functions_bind_central_parade_totals_and_keep_comment_delimiter_origins() {
    let source = root(concat!(
        "[!-- [[#ifexpr %%total%% < {$total} | --] | ]]\n",
        "結果\n[!-- --]\n",
        "[[#expr %%rating%% / %%total%%]] [[#if %%title%% | 已選 | 空]]",
    ));
    let threshold = ComposedSource::scalar("10");
    let prepared = source
        .substitute_include_variables(&[("total", &threshold)], 512)
        .unwrap();
    let hit = prepared
        .substitute_row_values(&[("total", "2"), ("rating", "6"), ("title", "文章")], 512)
        .unwrap();
    let output = resolve(&hit);
    assert!(output.text().contains("結果"));
    assert!(output.text().ends_with("3 已選"));
    let generated = output
        .origins()
        .iter()
        .find(|span| span.origin == SourceOrigin::Generated)
        .unwrap();
    assert_eq!(&output.text()[generated.range.clone()], "3");
    let miss = prepared
        .substitute_row_values(&[("total", "12"), ("rating", "6"), ("title", "")], 512)
        .unwrap();
    assert_eq!(resolve(&miss).text(), "\n0.5 空");
    assert_eq!(
        prepared.substitute_row_values(&[("title", "文章")], 2),
        Err(CompositionError::OutputTooLarge)
    );
}

#[test]
fn parser_function_errors_zero_operator_and_whitespace_keep_policy() {
    let source = root(concat!(
        "[[#ifexpr 1 / 0 | yes | no]]\n",
        "[[#expr 1%0]]\n",
        "[[#ifexpr () 1 | yes | no]]\n",
        "[[iftags -missing]] \t[[/iftags]]\n終",
    ));
    let generic = resolve(&source);
    assert!(generic.text().contains("division by zero"));
    assert!(generic.text().contains("[[#ifexpr () 1 | yes | no]]"));
    let options = WikidotParserFunctionOptions {
        zero_operator_policy: WikidotZeroOperatorPolicy::ReplaceOperationWithZero,
    };
    let resolved = resolve_wikidot_conditionals(
        &source,
        ConditionalPolicy {
            parser_functions: options,
            ..Default::default()
        },
    );
    assert_eq!(
        resolved.text(),
        "no\n0\n[[#ifexpr () 1 | yes | no]]\n\0\n終"
    );
    let held = resolved.origins().last_chunk::<2>().unwrap();
    assert_eq!(held[0].origin, SourceOrigin::Generated);
}

#[test]
fn expressions_preserve_multiple_authored_pieces_during_legacy_residual_recovery() {
    let mut source = root("[[#if true | [[#expr 1]]");
    source.append(&ComposedSource::authored("+2]]", include(1)));
    let output = resolve(&source);
    assert_eq!(output.text(), "[[#expr 1+2]]");
    assert_eq!(
        output.origins()[1].origin,
        SourceOrigin::Authored(include(1))
    );
    let generated = resolve(&output);
    assert_eq!(generated.text(), "3");
}

#[test]
fn runtime_scalar_cannot_manufacture_a_parser_function_name() {
    let source = root("[[#e%%v%%pr 2+3]]")
        .substitute_row_values(&[("v", "!")], 256)
        .unwrap();
    let output = resolve(&source);
    assert_eq!(output.text(), "[[#e!pr 2+3]]");
    assert!(!output.wikitext_for_parse().contains("[[#expr"));

    let mut source = root("[[#expr");
    source.append(&root(" 2+3]]"));
    assert_eq!(resolve(&source).text(), "[[#expr 2+3]]");
}

#[test]
fn authored_syntax_cannot_extend_past_the_end_of_the_composition() {
    let source = root("前");
    assert!(source.authored_syntax(0..source.text().len()));
    assert!(!source.authored_syntax(0..source.text().len() + 1));
}

fn parse_and_render_raw(
    source: &ComposedSource,
    layout: Layout,
    allow_errors: bool,
) -> (String, String, String, String) {
    let output = resolve(source);
    let lowered = output.wikitext_for_parse().into_owned();
    let mut text = lowered.clone();
    crate::preprocess_for_layout(&mut text, layout);
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let info = PageInfo::dummy();
    let tokenization = crate::tokenize(&text);
    let (tree, errors) = crate::parse(&tokenization, &info, &settings).into();
    assert!(
        allow_errors || errors.is_empty(),
        "{layout:?}: {lowered:?} -> {text:?}: {errors:?}"
    );
    let plain = crate::render::Render::render(
        &crate::render::text::TextRender,
        &tree,
        &info,
        &settings,
    );
    let html = Render::render(&HtmlRender, &tree, &info, &settings).body;
    (lowered, text, plain, html)
}

fn parse_and_render(
    source: &ComposedSource,
    layout: Layout,
) -> (String, String, String, String) {
    parse_and_render_raw(source, layout, false)
}

#[test]
fn authored_raw_spans_keep_substituted_scalars_as_literal_data() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for (template, value, expected) in [
            ("@<%%v%%[[module Rate]]>@", "x", "x[[module Rate]]"),
            (
                "@<%%v%%[[module Rate]]>@",
                ">@[[module Rate]]",
                ">@[[module Rate]][[module Rate]]",
            ),
            ("@<%%v%%[[module Rate]]>@", "@<", "@<[[module Rate]]"),
            ("@<%%v%%[[module Rate]]>@", "&amp;", "&amp;[[module Rate]]"),
            (
                "@<%%v%%[[module Rate]]>@",
                "[[/code]]日本語>@テスト",
                "[[/code]]日本語>@テスト[[module Rate]]",
            ),
            ("@@%%v%%[[module Rate]]@@", "x", "x[[module Rate]]"),
            ("@@%%v%%[[module Rate]]@@", "@", "@[[module Rate]]"),
            ("@@%%v%%[[module Rate]]@@", "@x", "@x[[module Rate]]"),
            ("@@%%v%%[[module Rate]]@@", "a@b", "a@b[[module Rate]]"),
            (
                "@@%%v%%[[module Rate]]@@",
                "@@[[module Rate]]",
                "@@[[module Rate]][[module Rate]]",
            ),
            ("@@%%v%%[[module Rate]]@@", "@<x>@", "@<x>@[[module Rate]]"),
            (
                "@@%%v%%[[module Rate]]@@",
                "[[/code]]日本語@@テスト>@漢字",
                "[[/code]]日本語@@テスト>@漢字[[module Rate]]",
            ),
            ("@@%%v%%@@", "@", "@"),
            ("@@%%v%%@@", "a@", "a@"),
            ("@@ %%v%%@@", "@", " @"),
            ("@@%%v%%@@@", "a@", "a@@"),
            ("@<x>@@@%%v%%[[module Rate]]@@", "@", "x@[[module Rate]]"),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !lowered.contains('\0'),
                "{layout:?} {template:?} {value:?}: unexpected NUL in {lowered:?}"
            );
            assert_eq!(
                plain, expected,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?} {value:?}: {html:?}"
            );
        }
    }
}

#[test]
fn adjacent_and_nested_raw_spans_lower_without_nul_or_breakout() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for (template, v, w, expected) in [
            ("%%v%%@<%%w%%>@", "x", "y", "xy"),
            ("%%v%%@@%%w%%@@", "x", "y", "xy"),
            ("@<%%v%%>@@@%%w%%@@", "a", "b", "ab"),
            ("@@%%v%%@@@<%%w%%>@", "a@", "b", "a@b"),
            ("@@%%v%%@@ @@%%w%%@@", "a", "b", "a b"),
            ("@<%%v%%>@ @<%%w%%>@", "a", "b", "a b"),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", v), ("w", w)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !lowered.contains('\0'),
                "{layout:?} {template:?} {v:?} {w:?}: {lowered:?}"
            );
            assert_eq!(
                plain, expected,
                "{layout:?} {template:?} {v:?} {w:?}: {lowered:?} -> {text:?}"
            );
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?} {v:?} {w:?}: {html:?}"
            );
        }

        for (
            template,
            value,
            expected_plain_wikidot,
            expected_html_wikidot,
            expected_plain_wikijump,
            expected_html_wikijump,
        ) in [
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                "x",
                "",
                "",
                "a@<x>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;x&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                "[[module Rate]]",
                "",
                "",
                "a@<[[module Rate]]>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;[[module Rate]]&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                ">@",
                "a@<>@>@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a@&lt;&gt;@&gt;@[[module&#32;Rate]]</span></p>",
                "a@<>@>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;&gt;@&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                "@@",
                "a@<@@>@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a@&lt;@@&gt;@[[module&#32;Rate]]</span></p>",
                "a@<@@>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;@@&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                "&amp;@",
                "a@<&amp;@>@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a@&lt;&amp;amp;@&gt;@[[module&#32;Rate]]</span></p>",
                "a@<&amp;@>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;&amp;amp;@&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<x>@%%v%%@@",
                "@",
                "a@<x>@@",
                "<p><span style=\"white-space: pre-wrap;\">a@&lt;x&gt;@@</span></p>",
                "a@<x>@@",
                "<p><span class=\"wj-raw\">a@&lt;x&gt;@@</span></p>",
            ),
            (
                "@@%%v%%@<z>@w@@",
                "@",
                "@@<z>@w",
                "<p><span style=\"white-space: pre-wrap;\">@@&lt;z&gt;@w</span></p>",
                "@@<z>@w",
                "<p><span class=\"wj-raw\">@@&lt;z&gt;@w</span></p>",
            ),
            (
                "@@@%%v%%@@",
                "@",
                "@@",
                "<p><span style=\"white-space: pre-wrap;\">@@</span></p>",
                "@@",
                "<p><span class=\"wj-raw\">@@</span></p>",
            ),
            (
                "@@x@%%v%%@@",
                "@",
                "x@@",
                "<p><span style=\"white-space: pre-wrap;\">x@@</span></p>",
                "x@@",
                "<p><span class=\"wj-raw\">x@@</span></p>",
            ),
            (
                "@@%%v%%\n@@b",
                "@",
                "@ b",
                "<p><span style=\"white-space: pre-wrap;\">@</span> b</p>",
                "@ b",
                "<p><span class=\"wj-raw\">@</span> b</p>",
            ),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !lowered.contains('\0'),
                "{layout:?} {template:?} {value:?}: {lowered:?}"
            );
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            let (expected_plain, expected_html) = match layout {
                Layout::Wikidot => (expected_plain_wikidot, expected_html_wikidot),
                Layout::Wikijump => (expected_plain_wikijump, expected_html_wikijump),
            };
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert_eq!(
                html, expected_html,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
        }

        let trailing_double = root("@@%%v%%@@@@b@@")
            .substitute_row_values(&[("v", "@")], 256)
            .unwrap();
        let (lowered, text, plain, html) =
            parse_and_render_raw(&trailing_double, layout, true);
        assert!(!lowered.contains('\0'), "{layout:?}: {lowered:?}");
        assert_eq!(plain, "@@@b@@", "{layout:?}: {lowered:?} -> {text:?}");
        let expected_html = match layout {
            Layout::Wikidot => {
                "<p><span style=\"white-space: pre-wrap;\">@</span>@@b@@</p>"
            }
            Layout::Wikijump => "<p><span class=\"wj-raw\">@</span>@@b@@</p>",
        };
        assert_eq!(html, expected_html, "{layout:?}: {lowered:?} -> {text:?}");
    }
    let non_raw = root("%%v%%@")
        .substitute_row_values(&[("v", "x")], 256)
        .unwrap();
    assert_eq!(resolve(&non_raw).wikitext_for_parse(), "@<&#120;>@\0@");

    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for (value, wikidot_plain, wikidot_html, wikijump_plain, wikijump_html) in [
            (
                "x",
                "@x@@",
                "<p>@<span style=\"white-space: pre-wrap;\">x</span>@@</p>",
                "@ x @@",
                "<p>@ <span class=\"wj-raw\">x</span> @@</p>",
            ),
            (
                "[[module Rate]]",
                "@[[module Rate]]@@",
                "<p>@<span style=\"white-space: pre-wrap;\">[[module&#32;Rate]]</span>@@</p>",
                "@ [[module Rate]] @@",
                "<p>@ <span class=\"wj-raw\">[[module Rate]]</span> @@</p>",
            ),
        ] {
            let source = root("@@@@@%%v%%@@")
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) =
                parse_and_render_raw(&source, layout, true);
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {value:?}: {lowered:?} -> {html:?}"
            );
            let (expected_plain, expected_html) = match layout {
                Layout::Wikidot => (wikidot_plain, wikidot_html),
                Layout::Wikijump => (wikijump_plain, wikijump_html),
            };
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert_eq!(
                html, expected_html,
                "{layout:?} {value:?}: {lowered:?} -> {text:?}"
            );
        }
    }
}

#[test]
fn tab_cr_and_undecodable_controls_preserve_parity_without_entity_leaks() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for (template, value, authored) in [
            ("@<%%v%%>@", "\t", "@<\t>@"),
            ("@<a%%v%%b>@", "\t", "@<a\tb>@"),
            ("@@%%v%%@@", "\t", "@@\t@@"),
            (
                "@<%%v%%[[module Rate]]>@",
                "\x00",
                "@<\x00[[module Rate]]>@",
            ),
            (
                "@<%%v%%[[module Rate]]>@",
                "\x01\x0b\x7f\u{80}",
                "@<\x01\x0b\x7f\u{80}[[module Rate]]>@",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "\x00\x01\x0b\x7f\u{80}",
                "@@\x00\x01\x0b\x7f\u{80}[[module Rate]]@@",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "@\x01\x0b\x7f\u{80}",
                "@@@\x01\x0b\x7f\u{80}[[module Rate]]@@",
            ),
            ("@@<%%v%%>@@", "\x1f", "@@<\x1f>@@"),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            let (_, _, expected_plain, expected_html) =
                parse_and_render(&root(authored), layout);
            assert!(
                !html.contains("page-rate-widget-box") && !html.contains("&amp;#"),
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert_eq!(
                html, expected_html,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
        }

        for (
            template,
            value,
            wikidot_plain,
            wikidot_html,
            wikijump_plain,
            wikijump_html,
        ) in [
            (
                "@<%%v%%>@",
                "\r",
                "",
                "",
                "",
                "<p><span class=\"wj-raw\">\n</span></p>",
            ),
            (
                "@<a%%v%%b[[module Rate]]>@",
                "\r\n",
                "a\0b[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a b[[module&#32;Rate]]</span></p>",
                "a\nb[[module Rate]]",
                "<p><span class=\"wj-raw\">a\nb[[module Rate]]</span></p>",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "\r",
                "[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">[[module&#32;Rate]]</span></p>",
                "[[module Rate]]",
                "<p><span class=\"wj-raw\">\n[[module Rate]]</span></p>",
            ),
            (
                "%%v%%",
                "\t\r\n\x01\x0b\x7f\u{80}",
                "    \0\x7f\u{80}",
                "<p><span style=\"white-space: pre-wrap;\">&#32;&#32;&#32;&#32; \x7f\u{80}</span></p>",
                "    \n\x01\x0b\x7f\u{80}",
                "<p><span class=\"wj-raw\">    \n\x01\x0b\x7f\u{80}</span></p>",
            ),
            (
                "@<%%v%%>@",
                "\x1f",
                "",
                "",
                "\x1f",
                "<p><span class=\"wj-raw\">\x1f</span></p>",
            ),
            (
                "@<a%%v%%b>@",
                "\x1f\x1f",
                "ab",
                "<p><span style=\"white-space: pre-wrap;\">ab</span></p>",
                "a\x1f\x1fb",
                "<p><span class=\"wj-raw\">a\x1f\x1fb</span></p>",
            ),
            (
                "%%v%%@%%w%%@@z@@",
                "\x1f\x1f",
                "@z",
                "<p>@<span style=\"white-space: pre-wrap;\">z</span></p>",
                "\x1f\x1f @ \x1f\x1fz",
                "<p><span class=\"wj-raw\">\x1f\x1f</span> @ <span class=\"wj-raw\">\x1f\x1f</span><span class=\"wj-raw\">z</span></p>",
            ),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value), ("w", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !html.contains("page-rate-widget-box")
                    && !html.contains("&amp;#13;")
                    && !html.contains("&amp;#31;")
                    && !html.contains("&amp;#1;")
                    && !html.contains("&amp;#127;")
                    && !html.contains("&amp;#128;"),
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            let (expected_plain, expected_html) = match layout {
                Layout::Wikidot => (wikidot_plain, wikidot_html),
                Layout::Wikijump => (wikijump_plain, wikijump_html),
            };
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert_eq!(
                html, expected_html,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
        }
    }
}

#[test]
fn typography_sentinels_never_activate_modules_or_rewrite_to_guillemets() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for sentinel in '\u{fdd0}'..='\u{fddb}' {
            let value = sentinel.to_string();
            for template in ["@<%%v%%[[module Rate]]>@", "@@%%v%%[[module Rate]]@@"] {
                let source = root(template)
                    .substitute_row_values(&[("v", &value)], 256)
                    .unwrap();
                let (lowered, text, plain, html) = parse_and_render(&source, layout);
                assert!(
                    !html.contains("page-rate-widget-box"),
                    "{layout:?} {template:?} U+{:04X}: {lowered:?} -> {text:?} -> {html:?}",
                    u32::from(sentinel),
                );
                assert!(
                    !html.contains("&amp;#649"),
                    "{layout:?} {template:?} U+{:04X}: {html:?}",
                    u32::from(sentinel),
                );
                assert!(
                    !plain.contains("<<") && !plain.contains(">>"),
                    "{layout:?} {template:?} U+{:04X}: {plain:?}",
                    u32::from(sentinel),
                );
                assert!(
                    plain.ends_with("[[module Rate]]"),
                    "{layout:?} {template:?} U+{:04X}: {plain:?}",
                    u32::from(sentinel),
                );
            }
        }

        for (
            template,
            value,
            wikidot_plain,
            wikidot_html,
            wikijump_plain,
            wikijump_html,
        ) in [
            (
                "@@%%v%%[[module Rate]]@@",
                "\u{fdd0}",
                "\u{ab}[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">\u{fdd0}[[module&#32;Rate]]</span></p>",
                "\u{ab}[[module Rate]]",
                "<p><span class=\"wj-raw\">\u{fdd0}[[module Rate]]</span></p>",
            ),
            (
                "@@a@%%v%%[[module Rate]]@@",
                "\u{fdd0}x>@",
                "a@\u{ab}x>@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a@\u{fdd0}x&gt;@[[module&#32;Rate]]</span></p>",
                "a@\u{ab}x>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@\u{fdd0}x&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@<%%v%%[[module Rate]]>@",
                "\u{fdd1}@",
                "\u{bb}@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">\u{fdd1}@[[module&#32;Rate]]</span></p>",
                "\u{bb}@[[module Rate]]",
                "<p><span class=\"wj-raw\">\u{fdd1}@[[module Rate]]</span></p>",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "\u{fdd5}",
                "\u{fdd5}[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">\u{fdd5}[[module&#32;Rate]]</span></p>",
                "\u{fdd5}[[module Rate]]",
                "<p><span class=\"wj-raw\">\u{fdd5}[[module Rate]]</span></p>",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "\u{fffd}",
                "\u{fffd}[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">\u{fffd}[[module&#32;Rate]]</span></p>",
                "\u{fffd}[[module Rate]]",
                "<p><span class=\"wj-raw\">\u{fffd}[[module Rate]]</span></p>",
            ),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            let (expected_plain, expected_html) = match layout {
                Layout::Wikidot => (wikidot_plain, wikidot_html),
                Layout::Wikijump => (wikijump_plain, wikijump_html),
            };
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {template:?}: {lowered:?}"
            );
            assert_eq!(html, expected_html, "{layout:?} {template:?}: {lowered:?}");
        }
    }
}

#[test]
fn double_at_raw_breakers_on_control_characters_stay_literal() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let source = root("@@%%v%%[[module Rate]]@@")
            .substitute_row_values(&[("v", "a\nb\rc\x1fd@@\n@")], 256)
            .unwrap();
        let (lowered, text, plain, html) = parse_and_render(&source, layout);
        assert!(!lowered.contains('\0'), "{layout:?}: {lowered:?}");
        assert!(
            !html.contains("&amp;#13;") && !html.contains("&amp;#31;"),
            "{layout:?}: {lowered:?} -> {html:?}"
        );
        assert!(
            plain.contains("d@@"),
            "{layout:?}: {lowered:?} -> {text:?} -> {plain:?}"
        );
        assert!(plain.contains("[[module Rate]]"), "{layout:?}: {plain:?}");
        assert!(
            !html.contains("page-rate-widget-box"),
            "{layout:?}: {html:?}"
        );
    }
}

#[test]
fn opaque_blocks_preserve_inner_raw_text_and_block_breakouts() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let code = root("[[code]]\n@<%%v%%>@\n[[/code]]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&code, layout);
        assert_eq!(lowered, "[[code]]\n@<x>@\n[[/code]]");
        assert_eq!(plain, "@<x>@", "{layout:?}");
        assert!(
            html.contains("<code>@&lt;x&gt;@</code>"),
            "{layout:?}: {html:?}"
        );

        let raw = root("[[raw]]\n@<%%v%%>@\n[[/raw]]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) =
            parse_and_render_raw(&raw, layout, layout == Layout::Wikidot);
        assert_eq!(lowered, "[[raw]]\n@<x>@\n[[/raw]]");
        match layout {
            Layout::Wikidot => {
                assert_eq!(plain, "[[raw]]\nx\n[[/raw]]");
                assert_eq!(
                    html,
                    "<p>[[raw]]<br />\n<span style=\"white-space: pre-wrap;\">x</span><br />\n[[/raw]]</p>"
                );
            }
            Layout::Wikijump => {
                assert_eq!(plain, "@<x>@");
                assert_eq!(html, "<p><span class=\"wj-raw\">@&lt;x&gt;@</span></p>");
            }
        }

        let html_block = root("[[html class=\"box\"]]\n@<%%v%%>@\n[[/html]]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&html_block, layout);
        assert_eq!(lowered, "[[html class=\"box\"]]\n@<x>@\n[[/html]]");
        assert_eq!(plain, "");
        assert!(
            !html.contains("&#120;") && !html.contains("&amp;#120;"),
            "{layout:?}: {html:?}"
        );

        let form = root("[[form]]\n@<%%v%%>@\n[[/form]]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&form, layout);
        assert_eq!(lowered, "[[form]]\n@<x>@\n[[/form]]");
        assert_eq!(plain, "[[form]]\n@<x>@\n[[/form]]", "{layout:?}");
        assert!(
            html.contains("@&lt;x&gt;@") && !html.contains("&#120;"),
            "{layout:?}: {html:?}"
        );

        let comment = root("[!-- {$outer}]\n[!-- {$inner}]\n@<%%v%%>@\n--]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&comment, layout);
        assert_eq!(lowered, "[!-- {$outer}]\n[!-- {$inner}]\n@<x>@\n--]");
        assert_eq!(plain, "", "{layout:?}");
        assert_eq!(html, "", "{layout:?}");

        for (template, value) in [
            (
                "[[code]]\n@@%%v%%@@\n[[/code]]",
                "[[/code]]\n[[module Rate]]",
            ),
            ("[[code]]\n[[/co%%v%%]]\n[[/code]]", "de"),
            ("[[code]]\n[[/co%%v%%[[/code]]", "de"),
            ("[[raw]]\n@<%%v%%>@\n[[/raw]]", "[[/raw]][[module Rate]]"),
            ("[[raw]]\n@@%%v%%@@\n[[/raw]]", "[[/raw]][[module Rate]]"),
            ("[[raw]]\n@<%%v%%>@\n[[/raw]]", ">@[[module Rate]]"),
            (
                "[[html]]\n@@%%v%%@@\n[[/html]]",
                "[[/html]]\n[[module Rate]]",
            ),
            ("[[form]]\n%%v%%\n[[/form]]", "\n[[/form]]\n[[module Rate]]"),
            (
                "[!-- {$outer}]\n[!-- {$inner}]\n@@%%v%%@@\n--]",
                "--][[module Rate]]",
            ),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let allow_errors =
                layout == Layout::Wikidot && template.starts_with("[[raw]]");
            let (lowered, text, _, html) =
                parse_and_render_raw(&source, layout, allow_errors);
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
        }
    }
}

#[test]
fn opaque_block_scanner_handles_nested_and_edge_delimiters() {
    for (template, value, expected_contains) in [
        (
            "[[bibliography]]\n[[html]]\n@<%%v%%>@\n[[/html]]\n[[/bibliography]]",
            ">@",
            "@<&#62;&#64;>@",
        ),
        ("[[htmlx]]\n@<%%v%%>@\n[[/html]]", ">@", "@<&#62;&#64;>@"),
        ("[[html a]b]]\n@<%%v%%>@\n[[/html]]", ">@", "@<&#62;&#64;>@"),
        (
            "[[form]] extra\n[[form]] \na\n[[/code]]\n[[/form]]x\n@<%%v%%>@\n[[/form]]",
            "x",
            "@<x>@",
        ),
        ("[[form]]\n@<%%v%%>@", ">@", "@<&#62;&#64;>@"),
        (
            "[[code]]\n--]\n[[/code]]\n[!-- {$a}]\n[!-- {$b}]\n@<%%v%%>@\n--]",
            "x",
            "@<x>@",
        ),
        (
            "[!-- {$a}]\n[!-- {$b}]\n[[code]]\n--]\n[[/code]]\n@<%%v%%>@\n--]",
            "x",
            "@<x>@",
        ),
        (
            "@<[!-- %%v%% --]>@ @@[!-- %%v%% --]@@ @@[!-- %%v%%\n@@ [!-- unclosed @<%%v%%>@",
            ">@",
            "&#62;&#64;",
        ),
        (
            "@<unclosed\n[!-- {$a}]\n[!-- {$b}]\n@<%%v%%>@\n--]",
            "x",
            "@<x>@",
        ),
        (
            "@@unclosed\n[!-- {$a}]\n[!-- {$b}]\n@<%%v%%>@\n--]",
            "x",
            "@<x>@",
        ),
        (
            "[[raw ]]\n@<%%v%%>@\n[[/raw]]",
            "[[/ raw]][[module Rate]]",
            "&#91;",
        ),
        (
            "[[code]]\n[[raw]]\n[[/code]]\n[[raw]]\n@<%%v%%>@",
            ">@",
            "@<&#62;&#64;>@",
        ),
        (
            "@@[[raw]]@@ [[other]] [[raw]]\n@<%%v%%>@\n[[/raw]]",
            "x",
            "@<x>@",
        ),
        (
            "@\u{fdd0}%%v%%\u{fdd1}@",
            ">@",
            "@\u{fdd0}&#62;&#64;\u{fdd1}@",
        ),
        ("@<%%v%%>@", "", "@<>@"),
        ("%%v%%", "\r", "@<&#10;>@"),
        ("%%v%%", "\n", "@<&#10;>@"),
        (
            "[[form]]\nx\n[[/form]]\n[[form]]\n@<%%v%%>@",
            ">@",
            "@<&#62;&#64;>@",
        ),
        ("[[code]]\n[[ /%%v%%]]\n[[/code]]", "code", "&#99;"),
        ("[!-- {$a}]\n[!-- {$b}]\n--%%v%%\n--]\n@<eof", "]", "&#93;"),
        (
            "[!-- {$a}]\n[!-- {$b}]\n@<%%v%%>@\n--]\n@@eof",
            "x",
            "@<x>@",
        ),
        (
            "[[raw]]\n@<%%v%%>@\n[[/raw]]\n[[raw]]\n@<%%v%%>@",
            "x",
            "@<x>@",
        ),
        ("@%%v%%", "\x1f", "@\0@<\x1f>@"),
        ("%%v%%a", "x\x1fy", "@<&#120;\x1f&#121;>@a"),
    ] {
        let source = root(template)
            .substitute_row_values(&[("v", value)], 256)
            .unwrap();
        let output = resolve(&source);
        let lowered = output.wikitext_for_parse();
        assert!(
            lowered.contains(expected_contains),
            "{template:?} {value:?}: expected {expected_contains:?} in {lowered:?}"
        );
    }
}
