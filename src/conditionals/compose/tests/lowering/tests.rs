/*
 * conditionals/compose/tests/lowering/tests.rs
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
use super::{resolve, root, settings};
use crate::conditionals::ComposedSource;
use crate::includes::IncludeScan;
use crate::{data::PageInfo, parsing::Token, render::Render, render::text::TextRender};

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
        (
            "[[module CSS x=\"a]]b\" show=\"tr%%v%%ue\"]]",
            "[[module CSS x=\"a]]b\" show=\"true\"]]",
        ),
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

#[test]
fn include_lowering_advances_past_earlier_line_terminators() {
    let source = root(concat!(
        "[[include example |label=first%%v%%row]]\n",
        "[[include example |label=second%%v%%row]]\r\n",
        "[[include example |label=third%%v%%row]] \t\n",
        "[[include example |label=fourth%%v%%row]] \t",
    ))
    .substitute_row_values(&[("v", "")], 512)
    .unwrap();
    assert!(source.scan_includes(&settings()).occurrences().is_empty());
    let output = resolve(&source);
    let wikitext = output.wikitext_for_parse();
    let tokens = crate::tokenize(&wikitext);
    assert!(
        tokens
            .tokens()
            .iter()
            .all(|token| token.token != Token::LeftBlock),
        "{wikitext}"
    );
    let info = PageInfo::dummy();
    let settings = settings();
    let (tree, _) = crate::parse(&tokens, &info, &settings).into();
    let text = TextRender.render(&tree, &info, &settings);
    for label in ["firstrow", "secondrow", "thirdrow", "fourthrow"] {
        assert!(
            text.contains(&format!("[[include example |label={label}]]")),
            "{text:?}"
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
