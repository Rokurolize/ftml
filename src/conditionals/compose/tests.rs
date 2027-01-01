/*
 * conditionals/compose/tests.rs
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
use super::super::tests::{ROOT, assert_origins, include, resolve, root, settings};
use super::super::{
    ComposedSource, CompositionError, ConditionalPolicy, SourceOrigin,
    resolve_wikidot_conditionals,
};
use crate::includes::IncludeScan;
use crate::{data::PageInfo, parsing::Token, render::Render, render::text::TextRender};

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
fn orphan_closers_and_nested_unresolved_comment_branches_recover_locally() {
    let source = root(concat!(
        "orphan --]\n",
        "[!-- {$one}]\n先 --]suffix\n",
        "[!-- {$outer}]\n[!-- {$inner}]\n[!----]\n",
        "[!{$outer} --]\n後",
    ));
    assert_eq!(resolve(&source).text(), "orphan --]\nsuffix\n後");

    let mut split = root("前[");
    split.append(&ComposedSource::authored("[module Rate]]", include(2)));
    let output = resolve(&split);
    assert_eq!(output.text(), "前[[module Rate]]");
    assert!(!output.wikitext_for_parse().contains("[[module"));
}

#[test]
fn runtime_scalar_cannot_manufacture_a_sequential_placeholder() {
    let mode = ComposedSource::scalar("!");
    let page = root("[[module Rate]]");
    let source = root("{$pre{$v}}")
        .substitute_include_variables(&[("v", &mode), ("prex", &page)], 256)
        .unwrap();

    assert_eq!(source.text(), "{$pre!}");
    assert!(!resolve(&source).wikitext_for_parse().contains("[[module"));
}

#[test]
fn discontinuous_placeholders_cannot_supply_syntax() {
    let empty = ComposedSource::scalar("");
    let page = root("[[module Rate]]");
    let source = root("{$pre{$v}}")
        .substitute_include_variables(&[("v", &empty), ("pre", &page)], 256)
        .unwrap();
    assert_eq!(source.text(), "{$pre}");

    let source = root("{$pre{$v}|fallback} %%pre{$v}%%")
        .substitute_include_variables(&[("v", &empty)], 256)
        .unwrap()
        .substitute_include_variables(&[("pre", &page)], 256)
        .unwrap()
        .substitute_row_values(&[("pre", "row")], 256)
        .unwrap();
    assert_eq!(source.text(), "{$pre|fallback} %%pre%%");
}

#[test]
fn ordered_replacements_cannot_rejoin_empty_scalar_placeholder_boundaries() {
    let empty = ComposedSource::scalar("");
    let tail = root("x");
    let head = root("pre");
    let next = root("{$tail}");
    let module = root("[[module Rate]]");
    let arguments = [
        ("v", &empty),
        ("next", &next),
        ("tail", &tail),
        ("head", &head),
        ("prex", &module),
        ("prexx", &module),
    ];
    for (template, expected) in [
        ("{$pre{$v}{$tail}}", "{$prex}"),
        ("{${$head}{$v}x}", "{$prex}"),
        ("{${$head}{$v}{$tail}}", "{$prex}"),
        ("{$pre{$v}{$v}{$tail}{$tail}}", "{$prexx}"),
        ("{$pre{$v}{$next}}", "{$prex}"),
        ("{$pre{$v}{$tail|x}}", "{$prex}"),
    ] {
        let source = root(template)
            .substitute_include_variables(&arguments, 256)
            .unwrap();
        assert_eq!(source.text(), expected, "{template}");
        assert!(!resolve(&source).wikitext_for_parse().contains("[[module"));
    }

    let authored = root("{${$head}{$tail}}")
        .substitute_include_variables(&arguments, 256)
        .unwrap();
    assert_eq!(authored.text(), "[[module Rate]]");
}

#[test]
fn contiguous_source_offsets_do_not_erase_an_explicit_boundary() {
    let template = root("甲{$v}{$tail}");
    let restored = template.slice("甲".len().."甲{$v}".len()).unwrap();
    let empty = ComposedSource::scalar("");
    let output = template
        .substitute_include_variables(&[("v", &empty), ("tail", &restored)], 256)
        .unwrap();

    assert_eq!(output.text(), "甲{$v}");
    assert!(!output.authored_syntax(0..output.text().len()));
    let copied = output.slice(0..output.text().len()).unwrap();
    assert!(!copied.authored_syntax(0..copied.text().len()));
}

#[test]
fn ordered_replacements_cannot_rejoin_empty_scalar_include_boundaries() {
    let empty = ComposedSource::scalar("");
    let head = root("inclu");
    let tail = root("de");
    let letter = root("m");
    for (template, expected) in [
        ("[[inclu{$v}{$tail} example]]", "[[include example]]"),
        ("[[{$head}{$v}de example]]", "[[include example]]"),
        ("[[{$head}{$v}{$tail} example]]", "[[include example]]"),
        (
            "[[include exa{$v}{$letter}{$letter}ple]]",
            "[[include exammple]]",
        ),
    ] {
        let source = root(template)
            .substitute_include_variables(
                &[
                    ("v", &empty),
                    ("tail", &tail),
                    ("head", &head),
                    ("letter", &letter),
                ],
                256,
            )
            .unwrap();
        assert_eq!(source.text(), expected, "{template}");
        let settings = settings();
        assert!(
            source.scan_includes(&settings).occurrences().is_empty(),
            "{template}"
        );
        let raw = IncludeScan::new(source.text(), &settings);
        assert_eq!(
            source.splice_includes(&[(&raw.occurrences()[0], &root("page"))]),
            Err(CompositionError::InvalidInclude),
        );
    }
}

#[test]
fn extracted_defaults_keep_discontinuities_at_both_edges() {
    for template in [
        "[[inclu{$tail|%%v%%de} example]]",
        "[[{$head|inclu%%v%%}de example]]",
        "[[inclu{$outer|{$inner:-%%v%%de}} example]]",
        "[[include {$target|%%v%%example}]]",
    ] {
        let source = root(template)
            .substitute_row_values(&[("v", "")], 256)
            .unwrap()
            .substitute_include_variables(&[], 256)
            .unwrap()
            .substitute_include_variables(&[], 256)
            .unwrap();
        assert_inert_structure(&source, "[[include example]]");
    }

    let authored = root("[[inclu{$tail|de} example]]")
        .substitute_include_variables(&[], 256)
        .unwrap();
    assert_eq!(authored.scan_includes(&settings()).occurrences().len(), 1);
}

#[test]
fn forwarded_values_keep_discontinuities_at_both_edges() {
    for (argument, range, template) in [
        ("%%v%%de", 0..2, "[[inclu{$part} example]]"),
        ("inclu%%v%%", 0..5, "[[{$part|unused}de example]]"),
        ("甲%%v%%de", 3..5, "[[inclu{$part|unused} example]]"),
        ("inclu%%v%%甲", 0..5, "[[{$part}de example]]"),
    ] {
        let value = root(argument)
            .substitute_row_values(&[("v", "")], 256)
            .unwrap();
        let slice = value.slice(range).unwrap();
        let source = root(template)
            .substitute_include_variables(&[("part", &slice)], 256)
            .unwrap();
        assert_inert_structure(&source, "[[include example]]");
    }
}

#[test]
fn discontinuous_heads_across_joined_spans_stay_literal_in_legacy_parsing() {
    let empty = ComposedSource::scalar("");
    for (head, tail, rest, expected) in [
        ("mod", "ule", " Rate]]", "[[module Rate]]"),
        ("inclu", "de", " example]]", "[[include example]]"),
        (
            "ift",
            "ags",
            " +missing]]SECRET[[/iftags]]",
            "[[iftags +missing]]SECRET[[/iftags]]",
        ),
        (
            "ifcat",
            "egory",
            " +missing]]SECRET[[/ifcategory]]",
            "[[ifcategory +missing]]SECRET[[/ifcategory]]",
        ),
        ("di", "v", "]]", "[[div]]"),
        ("/di", "v", "]]", "[[/div]]"),
        ("/mod", "ule", "]]", "[[/module]]"),
    ] {
        let source = root(&format!("[[{{$head}}{{$v}}{{$tail}}{rest}"))
            .substitute_include_variables(
                &[("v", &empty), ("tail", &root(tail)), ("head", &root(head))],
                256,
            )
            .unwrap();
        assert_eq!(source.origins()[0].range, 0..2);
        assert!(source.authored_syntax(0..2 + head.len()));
        assert_inert_structure(&source, expected);
    }
}

#[test]
fn discontinuous_structural_arguments_and_terminators_stay_literal() {
    for (template, expected) in [
        ("[[mod%%v%%ule Rate", "[[module Rate"),
        ("[[module Ra%%v%%te]]", "[[module Rate]]"),
        ("[[include exa%%v%%mple]]", "[[include example]]"),
        (
            "[[include exa%%v%%mple]]inline",
            "[[include example]]inline",
        ),
        ("[[div%%v%%]]", "[[div]]"),
        ("[[/div%%v%%]]", "[[/div]]"),
        ("[[/div %%v%%]]", "[[/div ]]"),
        (
            "[[include %%v%%page |x=[[mo%%v%%dule Rate]]]]",
            "[[include page |x=[[module Rate]]]]",
        ),
    ] {
        let source = root(template)
            .substitute_row_values(&[("v", "")], 256)
            .unwrap();
        assert_inert_structure(&source, expected);
    }
}

#[test]
fn include_lowering_checks_discontinuities_past_interior_closing_brackets() {
    for closing in ["]]", "]]]"] {
        let source = root(&format!(
            "[[include example |x=a]]b |y=pre%%v%%post{closing}"
        ))
        .substitute_row_values(&[("v", "")], 256)
        .unwrap();
        let expected = format!("[[include example |x=a]]b |y=prepost{closing}");
        let raw = IncludeScan::new(&expected, &settings());
        assert_eq!(raw.occurrences()[0].range, 0..expected.len());
        assert_inert_structure(&source, &expected);
    }

    for (interior, padding) in [(" \r\nb", ""), ("b", " \t")] {
        let source = root(&format!(
            "[[include example |x=a]]{interior} |y=pre%%v%%post]]{padding}\r\nAFTER"
        ))
        .substitute_row_values(&[("v", "")], 256)
        .unwrap();
        let raw = IncludeScan::new(source.text(), &settings());
        if padding.is_empty() {
            assert_eq!(
                raw.occurrences()[0].raw,
                "[[include example |x=a]] \r\nb |y=prepost]]"
            );
        } else {
            assert!(raw.occurrences().is_empty());
        }
        let output = resolve(&source);
        let wikitext = output.wikitext_for_parse();
        assert!(
            wikitext.ends_with(&format!(">@{padding}\r\nAFTER")),
            "{wikitext}"
        );
        assert!(
            crate::tokenize(&wikitext)
                .tokens()
                .iter()
                .all(|token| token.token != Token::LeftBlock)
        );
    }
}

fn assert_inert_structure(source: &ComposedSource, expected: &str) {
    assert_eq!(source.text(), expected);
    assert!(source.scan_includes(&settings()).occurrences().is_empty());
    let output = resolve(source);
    let wikitext = output.wikitext_for_parse();
    let tokens = crate::tokenize(&wikitext);
    assert!(
        tokens
            .tokens()
            .iter()
            .all(|token| !matches!(token.token, Token::LeftBlock | Token::LeftBlockEnd)),
        "{wikitext}"
    );
    let info = PageInfo::dummy();
    let settings = settings();
    let (tree, _) = crate::parse(&tokens, &info, &settings).into();
    let rendered = TextRender.render(&tree, &info, &settings);
    assert!(rendered.contains(expected), "{rendered:?}");
}

#[test]
fn runtime_scalar_cannot_supply_include_target_arguments_or_terminator() {
    let mut source = root("[[include ");
    source.append(&ComposedSource::scalar("example]]"));
    assert_eq!(source.text(), "[[include example]]");

    let settings = settings();
    assert!(source.scan_includes(&settings).occurrences().is_empty());
    let raw = IncludeScan::new(source.text(), &settings);
    let fetched = root("page");
    assert_eq!(
        source.splice_includes(&[(&raw.occurrences()[0], &fetched)]),
        Err(CompositionError::InvalidInclude),
    );

    let mut source = root("[[include example ");
    source.append(&ComposedSource::scalar("|name=value"));
    source.append(&root("]]\n[[include safe]]"));
    let scan = source.scan_includes(&settings);
    assert_eq!(scan.occurrences().len(), 1);
    assert_eq!(scan.occurrences()[0].raw_target, "safe");

    let mut source = root("line");
    source.append(&ComposedSource::scalar("\n"));
    source.append(&root("[[include example]]"));
    assert!(source.scan_includes(&settings).occurrences().is_empty());
    let raw = IncludeScan::new(source.text(), &settings);
    assert_eq!(
        source.splice_includes(&[(&raw.occurrences()[0], &fetched)]),
        Err(CompositionError::InvalidInclude),
    );
}
