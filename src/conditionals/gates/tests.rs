/*
 * conditionals/gates/tests.rs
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
use super::super::tests::ROOT;
use super::super::tests::{assert_origins, include, resolve, root, settings};
use super::super::{
    ComposedSource, ConditionalPolicy, SourceOrigin, SourceSpan,
    resolve_wikidot_conditionals,
};
use crate::{data::PageInfo, parsing::Token, render::Render, render::text::TextRender};
use std::borrow::Cow;

const DOCUMENTATION: &str = concat!(
    "[!-- Begin metacomponent context detection --]\n",
    "[!-- -[[iftags +コンポーネント]]-][[/iftags]]\n",
    "說明\n",
    "[[code]]\n樣式\n[[/code]]\n",
    "[[iftags +コンポーネント]][!-[[/iftags]]- --]\n",
    "[!-- End metacomponent context detection --]\n",
);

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
    let scan = caller.scan_includes(&settings());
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
        "[[IFTAGS -x]]negative[[/IFTAGS]][[iftags +x]]positive[[/iftags]]",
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
fn discontinuous_opaque_openers_do_not_shield_inactive_includes() {
    let branch = "[[iftags +missing]]\n[[include example]]\n[[/iftags]]\n";
    for (open, close) in [
        ("[[module C%%v%%SS]]\n", "[[/module]]"),
        (
            "[[module CSS x=\"a]]b\" show=\"tr%%v%%ue\"]]\n",
            "[[/module]]",
        ),
        (
            "[[module CSS x=\"a]]b\" show=\"tr%%v%%ue\"]] \t\r\n",
            "[[/module]]",
        ),
        ("[[co%%v%%de]]\n", "[[/code]]"),
        ("[[ht%%v%%ml]]\n", "[[/html]]"),
        ("[[code type=\"ht%%v%%ml\"]]\n", "[[/code]]"),
        ("[[module\u{b}C%%v%%SS]]\n", "[[/module]]"),
        ("[!%%v%%--\nPUBLIC\n", "--]"),
        ("@%%v%%@\nPUBLIC\n", "@@"),
        ("@%%v%%<\nPUBLIC\n", ">@"),
    ] {
        let source = root(&format!("{open}{branch}{close}"))
            .substitute_row_values(&[("v", "")], 256)
            .unwrap();
        let output = resolve(&source);
        assert!(!output.text().contains("[[iftags"), "{open}");
        assert!(!output.text().contains("[[include example]]"), "{open}");
        if open.contains("PUBLIC") {
            assert!(output.text().contains("PUBLIC"), "{open}");
        }
        assert!(output.scan_includes(&settings()).occurrences().is_empty());
    }

    for (open, close) in [
        ("[[module CSS]]", "[[/module]]"),
        ("[[module CSS x=\"a]]b\"]]", "[[/module]]"),
        ("[[code type=\"html\"]]", "[[/code]]"),
        ("[[html]]", "[[/html]]"),
    ] {
        let source = root(&format!("{open}\n{branch}{close}"));
        assert_eq!(resolve(&source).text(), source.text());
    }
}

#[test]
fn bare_module_headers_keep_their_immediate_terminator() {
    let source = root(concat!(
        "[[module CSS]]ta%%v%%il]]\n",
        "[[iftags +missing]]\n[[include example]]\n[[/iftags]]\n[[/module]]",
    ))
    .substitute_row_values(&[("v", "")], 256)
    .unwrap();
    let output = resolve(&source);
    assert!(!output.text().contains("[[include example]]"));
    assert!(
        output
            .wikitext_for_parse()
            .starts_with("[[module CSS]]tail]]")
    );
}

#[test]
fn masking_a_discontinuous_module_opener_keeps_its_placeholders_available() {
    let source = root(concat!(
        "[[module C%%v%%{$tail}]]\n",
        "[[iftags +missing]]\n[[include example]]\n[[/iftags]]\n[[/module]]",
    ))
    .substitute_row_values(&[("v", "")], 256)
    .unwrap()
    .substitute_include_variables(&[("tail", &root("SS"))], 256)
    .unwrap();
    assert!(source.text().starts_with("[[module CSS]]\n"));
    assert!(!resolve(&source).text().contains("[[include example]]"));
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
    assert!(
        hidden
            .wikitext_for_parse()
            .starts_with("[[div]]\n[[div_ class=\"x\"]]\n")
    );
    let missing_separator = resolve(&root(
        "[[div [[iftags +missing]]style=\"x\"[[/iftags]]class=\"y\"]]",
    ));
    assert_eq!(missing_separator.text(), "[[divclass=\"y\"]]");
    assert!(!missing_separator.wikitext_for_parse().contains("[[div"));
    let simple = resolve(&root("普通"));
    assert!(matches!(simple.wikitext_for_parse(), Cow::Borrowed("普通")));
}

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

#[test]
fn ambiguous_documentation_reveal_preserves_the_region_before_comment_pruning() {
    let mismatched =
        DOCUMENTATION.replace("[[iftags +コンポーネント]][!-", "[[iftags +other]][!-");
    let mut input = ComposedSource::generated("前");
    input.append(&root("\n"));
    input.append(&root(&mismatched));
    let selected = super::super::comments::select_documentation(
        &input,
        ConditionalPolicy::default(),
    );
    assert_eq!(selected.text(), input.text());
    assert_origins(&selected);
}

#[test]
fn invalid_module_heads_stay_available_to_the_gate_scanner() {
    let input = root(concat!(
        "[[iftags -hide]]\n",
        "[[module ]]\n",
        "[[module name?]]\n",
        "[[module example]]  \n",
        "[[module Rate]] inline\n",
        "[[module example]] inline\n",
        "可見[[/iftags]]",
    ));
    let output = resolve(&input);
    assert!(output.text().ends_with("可見"));
    assert!(!output.text().contains("[[iftags"));
}

#[test]
fn composed_iftags_use_legacy_multiline_heads_and_empty_conditions() {
    for (input, expected) in [
        ("[[iftags\n+missing]]SECRET[[/iftags]]", ""),
        ("[[iftags\n-missing]]visible[[/iftags]]", "visible"),
        ("[[iftags +]]X[[/iftags]]", ""),
    ] {
        assert_eq!(resolve(&root(input)).text(), expected);
    }
}

#[test]
fn discontinuous_gate_heads_and_closers_are_inert() {
    let mut opener = root("[[iftags");
    opener.append(&root(" +missing]]SECRET[[/iftags]]"));
    assert_literal_gate(&opener);

    let mut closer = root("[[iftags +missing]]SECRET[[/iftags");
    closer.append(&root("]]"));
    assert_literal_gate(&closer);
}

#[test]
fn lowering_masks_rejected_boundaries_and_keeps_authored_ones() {
    let authored = "[[iftags -keep]]visible[[/iftags]]";
    let mut source = root(&format!("{authored}\n[[iftags"));
    source.append(&root(" +missing]]SECRET[[/iftags"));
    source.append(&root("]]"));

    let mut syntax = source.syntax();
    super::mask_rejected_boundaries(&source, &mut syntax);
    let (_, rejected) = syntax.split_once('\n').unwrap();
    assert!(syntax.starts_with(authored));
    assert!(!rejected.contains("[["));
    assert!(rejected.contains("SECRET"));
}

fn assert_literal_gate(source: &ComposedSource) {
    let output = resolve(source);
    assert_eq!(output.text(), source.text());
    let wikitext = output.wikitext_for_parse();
    let tokens = crate::tokenize(&wikitext);
    assert!(
        tokens
            .tokens()
            .iter()
            .all(|token| !matches!(token.token, Token::LeftBlock | Token::LeftBlockEnd)),
        "{wikitext}",
    );
    let info = PageInfo::dummy();
    let settings = settings();
    let (tree, _) = crate::parse(&tokens, &info, &settings).into();
    let rendered = TextRender.render(&tree, &info, &settings);
    assert!(rendered.contains(source.text()), "{rendered:?}");
}

#[test]
fn empty_row_values_cannot_reactivate_gate_syntax_in_the_legacy_parse() {
    for input in [
        "[[iftags%%v%% +missing]]SECRET[[/iftags%%v%%]]",
        "[[IFTAGS%%v%% +欠落]]SECRET[[/IFTAGS]]",
        "[[iftags +missing]]SECRET[[/iftags%%v%%]]",
        "[[iftags%%v%%]]SECRET[[/iftags]]",
        "[%%v%%[iftags +missing]]SECRET[[/iftags]]",
        "[[if%%v%%tags +missing]]SECRET[[/iftags]]",
        "[[iftags +missing]%%v%%]SECRET[[/iftags]]",
        "[[iftags +missing]]SECRET[[/iftags]%%v%%]",
        "[[ifcategory%%v%% +missing]]SECRET[[/ifcategory%%v%%]]",
    ] {
        let source = root(input)
            .substitute_row_values(&[("v", "")], 256)
            .unwrap();
        assert_literal_gate(&source);
    }

    let trusted_head = root("[[iftags %%v%%-missing]]VISIBLE[[/iftags]]")
        .substitute_row_values(&[("v", "")], 256)
        .unwrap();
    assert_eq!(resolve(&trusted_head).text(), "VISIBLE");
}

#[test]
fn malformed_gate_heads_do_not_create_overlapping_boundaries() {
    let nested_prefix = "[[iftags [[iftags -off]]body[[/iftags]]";
    assert_eq!(resolve(&root(nested_prefix)).text(), "");

    let single_bracket = "[[iftags +off]body[[/iftags]]";
    assert_eq!(resolve(&root(single_bracket)).text(), single_bracket);
}
