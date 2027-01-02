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
#[cfg(feature = "html")]
use crate::render::html::HtmlRender;
use crate::render::{
    ModuleRenderContext, ModuleRenderOutcome, ModuleRenderer, PageExistenceResolver,
    Render, ResourcePolicyResolver, UserInfoResolver,
};
use crate::settings::{WikitextMode, WikitextSettings};
use crate::tree::{Module, SyntaxTree};

#[cfg(feature = "html")]
#[path = "tests/controls/tests.rs"]
mod controls;
#[cfg(feature = "html")]
#[path = "tests/linear_and_crossing/tests.rs"]
mod linear_and_crossing;
#[cfg(feature = "html")]
#[path = "tests/opaque_blocks/tests.rs"]
mod opaque_blocks;
#[cfg(feature = "html")]
#[path = "tests/parser_boundaries/tests.rs"]
mod parser_boundaries;
#[cfg(feature = "html")]
#[path = "tests/raw_spans/tests.rs"]
mod raw_spans;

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

struct ConditionalModuleHandle;

impl PageExistenceResolver for ConditionalModuleHandle {
    fn page_exists(&self, _site: &str, _page: &str) -> bool {
        false
    }
}

impl UserInfoResolver for ConditionalModuleHandle {
    fn user_info(&self, _name: &str) -> Option<crate::data::UserInfo<'static>> {
        None
    }
}

impl ModuleRenderer for ConditionalModuleHandle {
    fn render_module(
        &self,
        module: &Module<'_>,
        _context: &mut ModuleRenderContext<'_>,
    ) -> ModuleRenderOutcome {
        match module {
            Module::Rate { .. } => ModuleRenderOutcome::Html(
                r#"<span class="page-rate-widget-box"></span>"#.into(),
            ),
            _ => ModuleRenderOutcome::Unhandled,
        }
    }
}

impl ResourcePolicyResolver for ConditionalModuleHandle {}

#[cfg(feature = "html")]
fn render_test_html(
    tree: &SyntaxTree<'_>,
    info: &PageInfo<'_>,
    settings: &WikitextSettings,
) -> String {
    HtmlRender
        .render_with_handle(tree, info, settings, &ConditionalModuleHandle)
        .body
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

#[cfg(feature = "html")]
pub(super) fn parse_tree_raw<'a>(
    source: &ComposedSource,
    layout: Layout,
    allow_errors: bool,
) -> (String, String, SyntaxTree<'a>, String, String)
where
    'a: 'static,
{
    let output = resolve(source);
    let lowered = output.wikitext_for_parse_for_layout(layout).into_owned();
    let mut text = lowered.clone();
    crate::preprocess_for_layout(&mut text, layout);
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let info = PageInfo::dummy();
    let leaked_text: &'static str = Box::leak(text.clone().into_boxed_str());
    let tokenization = crate::tokenize(leaked_text);
    let (tree, errors) = crate::parse(&tokenization, &info, &settings).into();
    assert!(
        allow_errors || errors.is_empty(),
        "{layout:?}: {lowered:?} -> {text:?}: {errors:?}"
    );
    let plain = Render::render(&crate::render::text::TextRender, &tree, &info, &settings);
    let html = render_test_html(&tree, &info, &settings);
    (lowered, text, tree, plain, html)
}

#[cfg(feature = "html")]
pub(super) fn parse_and_render_raw(
    source: &ComposedSource,
    layout: Layout,
    allow_errors: bool,
) -> (String, String, String, String) {
    let output = resolve(source);
    let lowered = output.wikitext_for_parse_for_layout(layout).into_owned();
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
    let plain = Render::render(&crate::render::text::TextRender, &tree, &info, &settings);
    let html = render_test_html(&tree, &info, &settings);
    (lowered, text, plain, html)
}

#[cfg(feature = "html")]
pub(super) fn parse_and_render(
    source: &ComposedSource,
    layout: Layout,
) -> (String, String, String, String) {
    parse_and_render_raw(source, layout, false)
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
