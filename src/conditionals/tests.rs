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
use crate::includes::IncludeScan;
use crate::preproc::WikidotZeroOperatorPolicy;
use crate::settings::{WikitextMode, WikitextSettings};
use crate::{data::PageInfo, layout::Layout, render::Render, render::text::TextRender};

const ROOT: SourceIdentity = SourceIdentity {
    source: 1,
    occurrence: 0,
    owner: SourceOwner::Root,
};

fn include(occurrence: u64) -> SourceIdentity {
    SourceIdentity {
        source: 2,
        occurrence,
        owner: SourceOwner::Include(occurrence),
    }
}

fn root(text: &str) -> ComposedSource {
    ComposedSource::authored(text, ROOT)
}

fn settings() -> WikitextSettings {
    WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
}

fn assert_origins(composed: &ComposedSource) {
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

fn resolve(source: &ComposedSource) -> ComposedSource {
    let output = resolve_wikidot_conditionals(source, ConditionalPolicy::default());
    assert_origins(&output);
    output
}

#[test]
fn zh_tr_split_iftags_keep_distinct_occurrence_ids_and_exhibit_nested_tokens() {
    let caller = root("前\n[[include custom:start]]\n本體\n[[include custom:end]]\n後");
    let suppress = ConditionalPolicy {
        defer_unmatched_boundaries: true,
        ..Default::default()
    };
    let prefix = ComposedSource::authored(
        "[[iftags -_禁黑]]\n開始 [[iftags +公開]]內部[[/iftags]]",
        include(1),
    );
    let suffix = ComposedSource::authored("完了\n[[/iftags]]", include(2));
    let prefix = resolve_wikidot_conditionals(&prefix, suppress);
    let suffix = resolve_wikidot_conditionals(&suffix, suppress);
    assert!(!prefix.origins().iter().any(SourceSpan::is_literal));
    assert!(!suffix.origins().iter().any(SourceSpan::is_literal));
    let scan = IncludeScan::new(caller.text(), &settings());
    let expanded = caller
        .splice_includes(&[
            (&scan.occurrences()[0], &prefix),
            (&scan.occurrences()[1], &suffix),
        ])
        .unwrap();
    let resolved = resolve(&expanded);
    assert!(
        resolved
            .text()
            .contains("開始 [[iftags +公開]]內部[[/iftags]]")
    );
    assert!(resolved.text().contains("\n本體\n"));
    assert!(resolved.text().contains("完了"));
    assert!(!resolved.text().contains("-_禁黑"));
    assert!(
        resolved
            .origins()
            .iter()
            .any(|span| span.origin == SourceOrigin::Generated)
    );
    for identity in [ROOT, include(1), include(2)] {
        assert!(
            resolved
                .origins()
                .iter()
                .any(|span| span.origin == SourceOrigin::Authored(identity))
        );
    }
    let tags = [Cow::Borrowed("公開")];
    let second = resolve_wikidot_conditionals(
        &resolved,
        ConditionalPolicy {
            tags: &tags,
            ..Default::default()
        },
    );
    assert_eq!(second, resolved);
    let displayed = second.wikitext_for_parse();
    let tokens = crate::tokenize(&displayed);
    let mut info = PageInfo::dummy();
    info.tags = tags.to_vec();
    let (tree, _) = crate::parse(&tokens, &info, &settings()).into();
    let text = TextRender.render(&tree, &info, &settings());
    assert!(text.contains("[[iftags +公開]]"), "{text:?}");
    let hidden = resolve_wikidot_conditionals(
        &expanded,
        ConditionalPolicy {
            tags: &[Cow::Borrowed("_禁黑")],
            ..Default::default()
        },
    );
    assert!(hidden.text().contains('前') && hidden.text().contains('後'));
    assert!(!hidden.text().contains("本體") && !hidden.text().contains("內部"));
}

#[test]
fn final_unmatched_boundaries_are_literal_and_partial_pair_recovers() {
    let source = root("[[/iftags]]前[[iftags +公開]]後");
    let output = resolve(&source);
    assert_eq!(output.text(), source.text());
    assert!(output.origins().first().unwrap().is_literal());
    assert!(
        output
            .origins()
            .iter()
            .any(|span| span.is_literal() && span.range.start == "[[/iftags]]前".len())
    );
    assert_eq!(resolve(&output), output);
    let unbalanced = root("[[iftags -x]]before [[iftags +x]]nested[[/iftags]] after");
    let recovered = resolve(&unbalanced);
    assert_eq!(recovered.text(), "before [[iftags +x]]nested after");
    assert!(recovered.origins().iter().any(SourceSpan::is_literal));
    assert_eq!(resolve(&recovered), recovered);
}

#[test]
fn saved_empty_tags_preview_omission_and_category_facts() {
    let source = root(concat!(
        "[[IFTAGS -x,+]]negative[[/IFTAGS]][[iftags +x]]positive[[/iftags]]",
        "[[iftags]]empty[[/iftags]][[ifcategory +Theme Other -draft]]category[[/ifcategory]]",
        "[[ifcategory +]]invalid[[/ifcategory]][[iftags , ]]comma[[/iftags]]",
    ));
    assert_eq!(resolve(&source).text(), "negative");
    let policy = ConditionalPolicy {
        category: Some("theme"),
        ..Default::default()
    };
    assert_eq!(
        resolve_wikidot_conditionals(&source, policy).text(),
        "negativecategory"
    );
    let policy = ConditionalPolicy {
        preview_omit_branches: true,
        ..policy
    };
    assert_eq!(resolve_wikidot_conditionals(&source, policy).text(), "");
    let negative_category =
        root("[[ifcategory -]]bad[[/ifcategory]][[ifcategory -theme]]bad[[/ifcategory]]");
    assert_eq!(
        resolve_wikidot_conditionals(
            &negative_category,
            ConditionalPolicy {
                category: Some("theme"),
                ..Default::default()
            }
        )
        .text(),
        ""
    );
}

#[test]
fn basalt_bare_and_paired_rate_do_not_own_gate_or_next_module() {
    for rate in ["[[module Rate]]\n", "[[module rAtE]]\n內容\n[[/module]]\n"] {
        let source = root(&format!(
            "前[[iftags -hide]]\n{rate}[[module CSS]]\n[[iftags +nested]]\n[[/module]]\n可見[[/iftags]]後"
        ));
        let shown = resolve(&source);
        assert!(shown.text().contains("可見後"));
        assert!(shown.text().contains("[[module CSS]]\n[[iftags +nested]]"));
        let hidden = resolve_wikidot_conditionals(
            &source,
            ConditionalPolicy {
                tags: &[Cow::Borrowed("hide")],
                ..Default::default()
            },
        );
        assert_eq!(hidden.text(), "前後");
    }
    let unpaired = root("[[module Rate]]\n[[iftags -x]]內容[[/iftags]]\n[[/module]]");
    assert_eq!(
        resolve(&unpaired).text(),
        "[[module Rate]]\n內容\n[[/module]]"
    );
}

#[test]
fn div_heads_select_partial_syntax_and_keep_quoted_exhibits() {
    let source = root(concat!(
        "[[div [[iftags -テーマ]]style=\"display:none\"[[/iftags]]]]\n",
        "[[div_ [[iftags -テーマ]]style=\"display:none\"[[/iftags]] class=\"x\"]]\n",
        "[[div class=\"modal [[iftags -テーマ]]hidden[[/iftags]]\"]]\n",
    ));
    let tags = [Cow::Borrowed("テーマ")];
    let hidden = resolve_wikidot_conditionals(
        &source,
        ConditionalPolicy {
            tags: &tags,
            ..Default::default()
        },
    );
    assert_eq!(
        hidden.text(),
        "[[div]]\n[[div_ class=\"x\"]]\n[[div class=\"modal [[iftags -テーマ]]hidden[[/iftags]]\"]]\n"
    );
    let retained_attr = resolve(&source);
    assert!(
        retained_attr
            .text()
            .starts_with("[[div style=\"display:none\"]]")
    );
    assert!(matches!(hidden.wikitext_for_parse(), Cow::Owned(_)));
    let simple = resolve(&root("普通"));
    assert!(matches!(simple.wikitext_for_parse(), Cow::Borrowed("普通")));
}

const DOCUMENTATION: &str = concat!(
    "[!-- Begin metacomponent context detection --]\n",
    "[!-- -[[iftags +コンポーネント]]-][[/iftags]]\n",
    "說明\n",
    "[[code]]\n樣式\n[[/code]]\n",
    "[[iftags +コンポーネント]][!-[[/iftags]]- --]\n",
    "[!-- End metacomponent context detection --]\n",
);

#[test]
fn metacomponent_documentation_root_hit_root_miss_and_included() {
    let fragment = root(DOCUMENTATION);
    let tags = [Cow::Borrowed("コンポーネント")];
    let policy = ConditionalPolicy {
        tags: &tags,
        ..Default::default()
    };
    let selected = resolve_wikidot_conditionals(&fragment, policy);
    assert_eq!(selected.text(), "說明\n[[code]]\n樣式\n[[/code]]\n");
    assert_eq!(
        selected.origins()[0].source_start,
        DOCUMENTATION.find("說明")
    );
    assert_eq!(
        selected.origins().last().unwrap().origin,
        SourceOrigin::Generated
    );
    assert_eq!(resolve(&fragment).text(), "");
    let mut caller = root("前\n");
    caller.append(&ComposedSource::authored(DOCUMENTATION, include(1)));
    caller.append(&root("後"));
    assert_eq!(
        resolve_wikidot_conditionals(&caller, policy).text(),
        "前\n後"
    );
    let preview = ConditionalPolicy {
        preview_omit_branches: true,
        ..policy
    };
    assert_eq!(resolve_wikidot_conditionals(&fragment, preview).text(), "");
    let in_code = format!("[[code]]\n{DOCUMENTATION}[[/code]]");
    let result = resolve_wikidot_conditionals(&root(&in_code), policy);
    assert!(
        result
            .text()
            .contains("Begin metacomponent context detection")
    );
}

#[test]
fn forwarded_arguments_and_defaults_preserve_utf8_offsets() {
    let template = ComposedSource::authored(
        "甲{$value|既定}乙{$other:-預設}丙{$copy}丁",
        include(1),
    );
    let caller = root("前{$forward}後");
    assert!(caller.slice(0..1).is_none());
    assert!(caller.slice(0..caller.text().len() + 1).is_none());
    let forwarded = caller.slice(3..13).unwrap();
    assert_eq!(forwarded.text(), "{$forward}");
    let value = ComposedSource::authored("火🔥", include(2));
    let result = template
        .substitute_include_variables(
            &[
                ("value", &forwarded),
                ("copy", &forwarded),
                ("forward", &value),
            ],
            256,
        )
        .unwrap();
    assert_eq!(result.text(), "甲火🔥乙預設丙火🔥丁");
    assert_origins(&result);
    assert_eq!(
        result.origins()[1].origin,
        SourceOrigin::Authored(include(2))
    );
    let fallback_index = result.text().find("預設").unwrap();
    let fallback = result
        .slice(fallback_index..fallback_index + "預設".len())
        .unwrap();
    assert_eq!(
        fallback.origins()[0].source_start,
        template.text().find("預設")
    );
    assert_eq!(
        fallback.origins()[0].origin,
        SourceOrigin::Authored(include(1))
    );
    let forwarded_only = template
        .substitute_include_variables(&[("copy", &forwarded)], 256)
        .unwrap();
    assert!(
        forwarded_only
            .origins()
            .iter()
            .any(|span| span.origin == SourceOrigin::Authored(ROOT)
                && span.source_start == Some(3))
    );
    assert_eq!(
        template.substitute_include_variables(&[("value", &value)], 2),
        Err(CompositionError::OutputTooLarge)
    );
}

#[test]
fn split_comment_arguments_drop_payload_and_keep_post_closer_owner() {
    let opener = ComposedSource::authored("[!--", ROOT);
    let closer = ComposedSource::authored("--]可見", include(2));
    let skeleton = ComposedSource::authored("前{$open}隱藏{$close}後", include(1));
    let combined = skeleton
        .substitute_include_variables(&[("open", &opener), ("close", &closer)], 256)
        .unwrap();
    let output = resolve(&combined);
    assert_eq!(output.text(), "前可見後");
    assert_eq!(
        output.origins()[1].origin,
        SourceOrigin::Authored(include(2))
    );
    assert_eq!(output.origins()[1].source_start, Some(3));

    let unresolved = root(concat!(
        "前\n[!-- {$optional}]\n隱藏\n[!{$optional} --]\n",
        "[!-- --]\n顯示\n[!-- {$unpaired}]\n[!----]\n",
        "@@[!-- literal --]@@\n後",
    ));
    assert_eq!(
        resolve(&unresolved).text(),
        "前\n顯示\n@@[!-- literal --]@@\n後"
    );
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
fn untrusted_scalars_and_generated_seams_are_never_modules_or_gates() {
    let mut source = root("前\n[[#if %%value%% | 選択 | 空]]\n");
    source.append(&ComposedSource::scalar(
        "[[module Rate]] [[iftags +x]]見える[[/iftags]]",
    ));
    source.append(&root("\n[[[[iftags +x]]discard[[/iftags]]module Rate]]\n"));
    source.append(&ComposedSource::generated("[!--"));
    source.append(&root("後--]"));
    let source = source
        .substitute_row_values(&[("value", " | forged | ]]")], 512)
        .unwrap();
    let output = resolve(&source);
    assert!(output.text().contains("選択"));
    assert!(output.text().contains("[[module Rate]]"));
    assert!(output.text().contains("[!--後--]"));
    let wikitext = output.wikitext_for_parse();
    assert!(!wikitext.contains("[[module"), "{wikitext}");
    assert!(!wikitext.contains("[[iftags"), "{wikitext}");
    let (tree, _) =
        crate::parse_owned(crate::tokenize(&wikitext), &PageInfo::dummy(), &settings())
            .into();
    let rendered = TextRender.render(&tree, &PageInfo::dummy(), &settings());
    assert!(rendered.contains("[[module Rate]]"), "{rendered:?}");
    assert!(rendered.contains("見える"), "{rendered:?}");
}

#[test]
fn authored_splices_can_complete_comment_and_gate_heads() {
    let fragment = ComposedSource::authored(
        "[!-- {$comment}]顯示\n[[ift{$gate}gs -x]]保留[[/ift{$gate}gs]]",
        include(1),
    );
    let dashes = root("--");
    let letter = root("a");
    let source = fragment
        .substitute_include_variables(&[("comment", &dashes), ("gate", &letter)], 256)
        .unwrap();
    assert_eq!(resolve(&source).text(), "顯示\n保留");

    let value = ComposedSource::scalar("{$markup}");
    let markup = root("[[module Rate]]");
    let source = root("{$value}")
        .substitute_include_variables(&[("value", &value), ("markup", &markup)], 256)
        .unwrap();
    assert_eq!(source.text(), "{$markup}");
    assert_eq!(source.origins()[0].origin, SourceOrigin::RuntimeScalar);
}

#[test]
fn include_replacements_validate_scan_and_keep_physical_line_padding() {
    let source = root("[[include start]]\r\n[[include end]]");
    let scan = IncludeScan::new(source.text(), &settings());
    let first = &scan.occurrences()[0];
    let second = &scan.occurrences()[1];
    let a = ComposedSource::authored("頭", include(1));
    let b = ComposedSource::authored("尾", include(2));
    let output = source
        .splice_includes(&[(first, &a), (second, &b)])
        .unwrap();
    assert_eq!(output.text(), "頭\r\n\r\n\r\n尾");
    assert_origins(&output);
    assert_eq!(output.origins()[1].origin, SourceOrigin::Generated);
    assert_eq!(
        source.splice_includes(&[(second, &b), (first, &a)]),
        Err(CompositionError::InvalidInclude)
    );
    assert_eq!(
        source
            .splice_includes(&[(first, &ComposedSource::default())])
            .unwrap()
            .text(),
        "\r\n[[include end]]"
    );
    assert_eq!(
        root("wrong").splice_includes(&[(first, &a)]),
        Err(CompositionError::InvalidInclude)
    );
    assert_eq!(
        ComposedSource::scalar(source.text()).splice_includes(&[(first, &a)]),
        Err(CompositionError::InvalidInclude)
    );
}

#[test]
fn deferred_comments_and_whitespace_seams_survive_source_local_pass() {
    let defer = ConditionalPolicy {
        defer_unmatched_boundaries: true,
        ..Default::default()
    };
    let branch = root("[!-- {$optional}]\n[[include component:sample]]\n[!-- --]\n後");
    let prepared = resolve_wikidot_conditionals(&branch, defer);
    assert_eq!(prepared.text(), branch.text());
    let boundary = root("[!-- --]\n");
    let boundary = resolve_wikidot_conditionals(&boundary, defer);
    assert_eq!(boundary.text(), "[!-- --]\n");
    let mut opener = root("前[!-- 柔\n");
    opener.append(&boundary);
    opener.append(&root("後"));
    assert_eq!(resolve(&opener).text(), "前\n後");

    let mut raw = root("@");
    raw.append(&ComposedSource::scalar("字"));
    raw.append(&root("@"));
    raw.append(&ComposedSource::generated("終"));
    let output = resolve(&raw);
    assert_eq!(
        output.wikitext_for_parse(),
        "@\0@<&#23383;>@\0@\0@<&#32066;>@"
    );
}

#[test]
#[should_panic(expected = "resolve the composition before parsing")]
fn unfinalized_text_cannot_be_lowered_for_parsing() {
    let _ = root("[[iftags -x]]").wikitext_for_parse();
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
fn complex_gates_preserve_malformed_and_opaque_boundaries() {
    let source = root(concat!(
        "@@[[iftags +x]]@@[[/iftags invalid]]\n",
        "[[iftags -x]]first[[/ifcategory]]last[[/iftags]]\n",
        "[[div [[iftags -x]]\nstyle=\"x\"[[/iftags]]]]\n",
        "[[iftags +x]]hidden[[/iftags]] ",
    ));
    let output = resolve(&source);
    assert_eq!(
        output.text(),
        concat!(
            "@@[[iftags +x]]@@[[/iftags invalid]]\n",
            "first[[/ifcategory]]last\n",
            "[[div [[iftags -x]]\nstyle=\"x\"[[/iftags]]]]\n",
            "\0",
        )
    );
    let blocked = root("[[iftags -x,-]]one[[/iftags]][[iftags a;b]]two[[/iftags]]");
    assert_eq!(resolve(&blocked).text(), "one");
}
