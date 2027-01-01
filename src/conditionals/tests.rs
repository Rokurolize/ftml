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

fn parse_and_render(
    source: &ComposedSource,
    layout: Layout,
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
        errors.is_empty(),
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

        for value in ["x", ">@", "@@", "[[module Rate]]"] {
            let source = root("@@a@<%%v%%>@[[module Rate]]@@")
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !lowered.contains('\0'),
                "{layout:?} nested {value:?}: {lowered:?}"
            );
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} nested {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            if layout == Layout::Wikijump {
                assert!(
                    plain.contains("[[module Rate]]"),
                    "{layout:?} nested {value:?}: {plain:?}"
                );
            }
        }
    }
    let non_raw = root("%%v%%@")
        .substitute_row_values(&[("v", "x")], 256)
        .unwrap();
    assert_eq!(resolve(&non_raw).wikitext_for_parse(), "@<&#120;>@\0@");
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
fn opaque_blocks_are_not_treated_as_authored_raw_spans_during_lowering() {
    let source = root("[[code]]\n@<%%v%%>@\n[[/code]]")
        .substitute_row_values(&[("v", "x")], 256)
        .unwrap();
    let output = resolve(&source);
    let wikitext = output.wikitext_for_parse();
    assert!(wikitext.contains("@<&#120;>@"), "{wikitext}");
}
