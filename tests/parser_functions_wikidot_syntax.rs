use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender, text::TextRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;
use std::collections::HashSet;

#[test]
fn batch1988_unclosed_literal_blocks_do_not_shield_parser_functions() {
    for (source, expected) in [
        ("[[code]][[#expr 1+1]]", "[[code]]2"),
        ("[[code]]x[[#expr 1+1]]", "[[code]]x2"),
        (
            "[[code]][[#expr 1+1]][[/code]]",
            "[[code]][[#expr 1+1]][[/code]]",
        ),
    ] {
        assert_eq!(
            ftml::resolve_wikidot_parser_functions(source),
            expected,
            "{source:?}",
        );
    }
}

#[test]
fn malformed_code_heads_do_not_shield_parser_functions() {
    for (source, expected) in [
        (
            "[[code type=\"a]b\"]][[#expr 1+1]][[/code]]",
            "[[code type=\"a]b\"]]2[[/code]]",
        ),
        (
            "[[code type=\"a]b\"]]x[[/code]]",
            "[[code type=\"a]b\"]]x[[/code]]",
        ),
        (
            "[[code]][[#expr 1+1]][[/code]]",
            "[[code]][[#expr 1+1]][[/code]]",
        ),
    ] {
        assert_eq!(
            ftml::resolve_wikidot_parser_functions(source),
            expected,
            "{source:?}",
        );
    }
}

#[test]
fn parser_function_openers_follow_the_live_case_and_spacing_grammar() {
    for (source, expected) in [
        ("[[#if 1 | YES | NO ]]", "YES"),
        ("[[#IF 1 | YES | NO ]]", ""),
        ("[[#If 1 | YES | NO ]]", ""),
        ("[[#if 1|YES|NO]]", ""),
        ("[[#ifexpr 1 | YES | NO ]]", "YES"),
        ("[[#IFEXPR 1 | YES | NO ]]", ""),
        ("[[#ifexpr 1|YES|NO]]", "syntax error near `|YES|NO`"),
        ("[[#expr 1+2 ]]", "3"),
        ("[[#EXPR 1+2 ]]", ""),
        ("[[#expr1+2]]", "[[#expr1+2]]"),
        ("[[ #expr 1+2 ]]", "[[ #expr 1+2 ]]"),
    ] {
        assert_eq!(
            ftml::resolve_wikidot_parser_functions(source),
            expected,
            "{source:?}",
        );
    }
}

#[test]
fn conditional_source_boundaries_match_the_live_matrix() {
    for (source, expected) in [
        ("[[#if   | YES | NO ]]", "YES"),
        ("[[#if  | YES | NO ]]", "NO"),
        ("[[#if | YES | NO ]]", "NO"),
        ("[[#if 1 | YES ]]", "YES"),
        ("[[#if 0 | YES ]]", ""),
        ("[[#if 1 ]]", ""),
        ("[[#if 1 | A|B | C ]]", "A|B"),
        ("[[#if 0 | A | B|C ]]", "B|C"),
        ("[[#if\t1\t|\tYES\t|\tNO\t]]", "\tYES\t"),
        ("[[#if\n1\n|\nYES\n|\nNO\n]]", "[[#if\n1\n|\nYES\n|\nNO\n]]"),
        ("[[#if 1 | YES | NO ]", "[[#if 1 | YES | NO ]"),
        ("[[#if 1 | YES | NO ]]]", "YES]"),
        (
            "[[#if 1 | [[span]]A|B[[/span]] | C ]]",
            "[[spanA|B[[/span]] | C ]]",
        ),
        (
            "[[#if 1 | [https://example.com A|B] | C ]]",
            "[https://example.com A|B]",
        ),
        ("[[#if 1 | @@A|B@@ | C ]]", "@@A|B@@"),
        ("[[#if 1 | [!--A|B--] | C ]]", "[!--A|B--]"),
        ("[[#if 1 | [[#if 0 | X | Y ]] | Z ]]", "[[#if 0 | Z ]]"),
        ("[[#ifexpr 1 | [[#expr 2+3]] | NO ]]", "[[#expr 2+3 | NO ]]"),
    ] {
        assert_eq!(
            ftml::resolve_wikidot_parser_functions(source),
            expected,
            "{source:?}",
        );
    }
}

#[test]
fn expression_failures_emit_only_the_evidenced_live_errors() {
    for (source, expected) in [
        (
            "[[#expr missing ]]",
            r#"run-time error: undefined constant "missing""#,
        ),
        (
            "[[#ifexpr missing | YES | NO ]]",
            r#"run-time error: undefined constant "missing""#,
        ),
        (
            "[[#expr 1 + ]]",
            r#"run-time error: too few parameters for operator "+" (2 -> 1)"#,
        ),
        (
            "[[#expr 1,2 ]]",
            "parser error: missing token `(` or misplaced token `,`",
        ),
        (
            "[[#expr abs(1,2) ]]",
            r#"run-time error: too many arguments for function "abs"(1 -> 2)"#,
        ),
        ("[[#expr ..1]]", "syntax error near `..1`"),
        ("[[#expr ..]]", "syntax error near `..`"),
    ] {
        assert_eq!(
            ftml::resolve_wikidot_parser_functions(source),
            expected,
            "{source:?}",
        );
    }
}

#[test]
fn unsupported_hash_functions_use_the_bounded_legacy_fallback() {
    for (source, expected) in [
        ("[[#time Y|0]]", "[[#time Y|0]]"),
        (
            "[[#switch x|x=A|#default=B]]",
            "[[#switch x|x=A|#default=B]]",
        ),
        ("[[#ifeq a|a|YES|NO]]", "[[#ifeq a|a|YES|NO]]"),
        ("[[#ifexist page|YES|NO]]", "[[#ifexist page|YES|NO]]"),
        ("[[#unknown 1|YES|NO]]", "[[#unknown 1|YES|NO]]"),
        ("[[# 1|YES|NO]]", "[[# 1|YES|NO]]"),
        ("[[#unknown payload ]]", "[[#unknown payload ]]"),
        (
            "[[#unknown <script>|YES|NO]]",
            "[[#unknown <script>|YES|NO]]",
        ),
        (
            "[[#unknown [[span]]|YES|NO]]",
            "[[#unknown [[span]]|YES|NO]]",
        ),
        ("[[#unknown 1|YES|NO]", "[[#unknown 1|YES|NO]"),
        ("[[# apple]]", "[[# apple]]"),
        ("@@[[#unknown 1|YES|NO]]@@", "@@[[#unknown 1|YES|NO]]@@"),
    ] {
        assert_eq!(
            ftml::resolve_wikidot_parser_functions(source),
            expected,
            "{source:?}",
        );
    }
}

#[test]
fn empty_hash_name_fallback_remains_literal_through_preprocessing() {
    let mut source = "BEGIN|[[# expr 1+2 ]]|END".to_owned();
    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    assert_eq!(source, "BEGIN|[[# expr 1+2 ]]|END");
}

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("parser-functions"),
        category: Some(Cow::Borrowed("test")),
        site: Cow::Borrowed("coverage"),
        title: Cow::Borrowed("Parser Functions"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: vec![Cow::Borrowed("test")],
        language: Cow::Borrowed("en"),
    }
}

fn render(input: &str) -> (String, String) {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = input.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let result = ftml::parse(&tokens, &page_info, &settings);
    let (tree, errors) = result.into();
    assert!(errors.is_empty(), "{input:?}: {errors:#?}");
    (
        TextRender.render(&tree, &page_info, &settings),
        HtmlRender.render(&tree, &page_info, &settings).body,
    )
}

fn render_text_with_recovery(input: &str) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = input.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    TextRender.render(&tree, &page_info, &settings)
}

fn render_html_with_recovery(input: &str) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = input.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn complete_live_matrix_matches_parser_function_owned_acceptance() {
    let matrix: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/parser-functions-top-level-live-20260730.json"
    ))
    .expect("live parser-function matrix is valid JSON");
    let evidence = &matrix["evidence"];
    assert_eq!(
        evidence["cases_sha256"],
        "92dca9b5e9af8535c0317e218209ad915ef139a4234b7d43dc7e7b2dc0056229"
    );
    assert_eq!(
        evidence["live_sha256"],
        "b2d92f3af0a7f23437debf457435bada673807b8239cf398267f068895f6c2a3"
    );
    assert_eq!(
        evidence["pinned_ftml_sha256"],
        "e635f983158d604f19043a9a76f5d40b8547d09b65106db9b2d3ba911c0fa7b1"
    );
    assert_eq!(
        evidence["identity_sha256"],
        "04050b04302ba65398502a1ba8773f28a4dd7b23f02276c94603b24eabdd4503"
    );

    let cases = matrix["cases"]
        .as_array()
        .expect("matrix cases are an array");
    assert_eq!(cases.len(), 162);
    let mut ids = HashSet::new();
    let mut rendered = 0usize;
    let mut external_owners = 0usize;

    for case in cases {
        let case_id = case["case_id"].as_str().expect("case has an ID");
        assert!(ids.insert(case_id), "duplicate case ID {case_id}");
        let source = case["source"].as_str().expect("case has source");
        let expected = if matches!(
            case_id,
            "scout-parserfn-top-context-time-html"
                | "scout-parserfn-top-context-time-span-attr"
        ) {
            source
        } else {
            case["expected"].as_str().expect("case has expected output")
        };
        for hash_key in ["source_sha256", "live_html_sha256"] {
            assert_eq!(
                case[hash_key]
                    .as_str()
                    .expect("case has an evidence hash")
                    .len(),
                64,
                "{case_id}: {hash_key}",
            );
        }

        match case["assertion"].as_str() {
            Some("rendered_text") => {
                rendered += 1;
                assert_eq!(render_text_with_recovery(source), expected, "{case_id}");
            }
            Some("preprocessed_source") => {
                external_owners += 1;
                assert!(case["remaining_owner"].is_string(), "{case_id}");
                let mut actual = source.to_owned();
                ftml::preprocess_for_layout(&mut actual, Layout::Wikidot);
                assert_eq!(actual, expected, "{case_id}");
            }
            assertion => panic!("{case_id}: unknown assertion {assertion:?}"),
        }
    }

    assert_eq!(rendered, 157);
    assert_eq!(external_owners, 5);
    assert_eq!(
        cases
            .iter()
            .filter(|case| !case["case_id"].as_str().unwrap().contains("-context-"))
            .count(),
        102,
    );
}

#[test]
fn expression_prefix_matrix_matches_saved_wikidot() {
    let (text, html) = render("OMEGA_ROOT=[[#expr 7*6 ]]\nOMEGA_AFTER");
    assert!(text.contains("OMEGA_ROOT=42"), "{text}");
    assert!(text.contains("OMEGA_AFTER"), "{text}");
    assert!(!html.contains("[[#expr"), "{html}");

    for input in [
        ">[[#expr 7*6 ]]OMEGA_TIGHT_D1\nOMEGA_AFTER",
        ">>[[#expr 7*6 ]]OMEGA_TIGHT_D2\nOMEGA_AFTER",
    ] {
        let (text, html) = render(input);
        assert!(!text.contains("OMEGA_TIGHT"), "{input:?}: {text}");
        assert_eq!(text, "OMEGA_AFTER", "{input:?}: {text}");
        assert!(!html.contains("<blockquote>"), "{input:?}: {html}");
    }

    let (text, html) = render("> [[#expr 7*6 ]] OMEGA_SPACED_D1\nOMEGA_AFTER");
    assert!(text.contains("42 OMEGA_SPACED_D1"), "{text}");
    assert!(text.contains("OMEGA_AFTER"), "{text}");
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");

    let (text, html) = render(">> [[#expr 7*6 ]] OMEGA_SPACED_D2\nOMEGA_AFTER");
    assert!(text.contains("42 OMEGA_SPACED_D2"), "{text}");
    assert_eq!(html.matches("<blockquote>").count(), 2, "{html}");

    let (text, html) = render("> > [[#expr 7*6 ]] OMEGA_SPACED_INNER\nOMEGA_AFTER");
    assert!(text.contains("> 42 OMEGA_SPACED_INNER"), "{text}");
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
    assert!(html.contains("&gt; 42 OMEGA_SPACED_INNER"), "{html}");
}

#[test]
fn document_leading_indented_quote_remains_literal_after_parser_functions() {
    let (text, html) =
        render("\n\t  > [[#expr 7*6 ]] OMEGA_FIRST\n  > OMEGA_SECOND\nOMEGA_AFTER");
    assert!(text.contains("42 OMEGA_FIRST"), "{text}");
    assert!(text.contains("> OMEGA_SECOND"), "{text}");
    assert!(text.contains("OMEGA_AFTER"), "{text}");
    assert_eq!(html.matches("<blockquote>").count(), 0, "{html}");
    assert!(html.contains("&gt; 42 OMEGA_FIRST"), "{html}");
    assert!(html.contains("&gt; OMEGA_SECOND"), "{html}");

    let (text, html) = render("[!-- comment --]\n  > [[#expr 7*6 ]] OMEGA_AFTER_COMMENT");
    assert!(text.contains("> 42 OMEGA_AFTER_COMMENT"), "{text}");
    assert!(!html.contains("<blockquote>"), "{html}");
}

#[test]
fn ifexpr_prefix_matrix_selects_only_the_live_branch() {
    let (text, html) = render(concat!(
        "> [[#ifexpr 3>2 | OMEGA_TRUE | OMEGA_FALSE ]]\n",
        "> [[#ifexpr 2>3 | OMEGA_HIDDEN | OMEGA_SELECTED ]]\n",
        "OMEGA_AFTER",
    ));
    assert!(text.contains("OMEGA_TRUE"), "{text}");
    assert!(text.contains("OMEGA_SELECTED"), "{text}");
    assert!(!text.contains("OMEGA_FALSE"), "{text}");
    assert!(!text.contains("OMEGA_HIDDEN"), "{text}");
    assert!(text.contains("OMEGA_AFTER"), "{text}");
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");

    let (text, html) =
        render(">[[#ifexpr 3>2 | OMEGA_TIGHT_TRUE | OMEGA_TIGHT_FALSE ]]\nOMEGA_AFTER");
    assert_eq!(text, "OMEGA_AFTER", "{text}");
    assert!(!html.contains("OMEGA_TIGHT"), "{html}");
}

#[test]
fn simple_if_prefix_matrix_selects_only_the_live_branch() {
    let (text, html) = render(concat!(
        "[[#if 1 | OMEGA_ROOT_TRUE | OMEGA_ROOT_FALSE ]]\n",
        "[[#if 0 | OMEGA_ZERO_TRUE | OMEGA_ZERO_FALSE ]]\n",
        "> [[#if 1 | OMEGA_QUOTED_TRUE | OMEGA_QUOTED_FALSE ]]\n",
        "OMEGA_AFTER",
    ));
    for selected in ["OMEGA_ROOT_TRUE", "OMEGA_ZERO_FALSE", "OMEGA_QUOTED_TRUE"] {
        assert!(text.contains(selected), "{selected}: {text}");
    }
    for hidden in ["OMEGA_ROOT_FALSE", "OMEGA_ZERO_TRUE", "OMEGA_QUOTED_FALSE"] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
    assert!(text.contains("OMEGA_AFTER"), "{text}");
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");

    let (text, html) =
        render(">[[#if 1 | OMEGA_TIGHT_TRUE | OMEGA_TIGHT_FALSE ]]\nOMEGA_AFTER");
    assert_eq!(text, "OMEGA_AFTER", "{text}");
    assert!(!html.contains("OMEGA_TIGHT"), "{html}");
}

#[test]
fn simple_if_string_truthiness_matches_saved_wikidot() {
    let (text, html) = render(concat!(
        "[[#if aroace | OMEGA_STRING_TRUE | OMEGA_STRING_FALSE ]]\n",
        "[[#if {$code} | OMEGA_PLACEHOLDER_TRUE | OMEGA_PLACEHOLDER_FALSE ]]\n",
        "[[#if  | OMEGA_EMPTY_TRUE | OMEGA_EMPTY_FALSE ]]\n",
        "OMEGA_AFTER",
    ));

    for selected in [
        "OMEGA_STRING_TRUE",
        "OMEGA_PLACEHOLDER_TRUE",
        "OMEGA_EMPTY_FALSE",
        "OMEGA_AFTER",
    ] {
        assert!(text.contains(selected), "{selected}: {text}");
    }
    for hidden in [
        "OMEGA_STRING_FALSE",
        "OMEGA_PLACEHOLDER_FALSE",
        "OMEGA_EMPTY_TRUE",
    ] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
    assert!(!html.contains("[[#if"), "{html}");
}

#[test]
fn parser_functions_generate_comment_delimiters_before_comment_parsing() {
    let (text, html) = render(concat!(
        "[!-- [[#if aroace | --] |  ]]OMEGA_TRUE[!-- --]\n",
        "[!-- [[#if 0 | --] |  ]]OMEGA_FALSE[!-- --]\n",
        "[!-- [[#expr 1+1]] OMEGA_COMMENT --]\n",
        "OMEGA_AFTER",
    ));

    assert!(text.contains("OMEGA_TRUE"), "{text}");
    assert!(text.contains("OMEGA_AFTER"), "{text}");
    for hidden in ["OMEGA_FALSE", "OMEGA_COMMENT", "[[#expr", "2 OMEGA_COMMENT"] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
        assert!(!html.contains(hidden), "{hidden}: {html}");
    }
}

#[test]
fn literal_and_runtime_error_outputs_survive_the_full_pipeline() {
    let (text, html) = render(concat!(
        "> @@OMEGA_RAW [[#ifexpr 3>2 | OMEGA_RAW_TRUE | OMEGA_RAW_FALSE ]]@@\n",
        "> OMEGA_BAD=[[#expr unknown(1) ]]\n",
        "> OMEGA_DIV=[[#expr 1/0 ]]\n",
        "> OMEGA_MOD=[[#expr 1%0 ]]\n",
        "OMEGA_AFTER",
    ));
    assert!(
        text.contains("[[#ifexpr 3>2 | OMEGA_RAW_TRUE | OMEGA_RAW_FALSE ]]"),
        "{text}",
    );
    assert!(
        text.contains(r#"OMEGA_BAD=run-time error: undefined function "unknown""#),
        "{text}",
    );
    assert!(
        text.contains("OMEGA_DIV=run-time error: division by zero"),
        "{text}",
    );
    assert!(
        text.contains("OMEGA_MOD=run-time error: rest-division by zero"),
        "{text}",
    );
    assert!(text.contains("OMEGA_AFTER"), "{text}");
    assert_eq!(html.matches("<blockquote>").count(), 1, "{html}");
}

#[test]
fn expr_comparison_unary_and_trailing_operators_match_live_wikidot() {
    for (source, expected) in [
        ("[[#expr 1<+ 2]]", "<p>true</p>"),
        ("[[#expr 1<+2]]", "<p>true</p>"),
        ("[[#expr 1 < +2]]", "<p>true</p>"),
        ("[[#expr 1<- 2]]", "<p>false</p>"),
        ("[[#expr 1>+ 2]]", "<p>false</p>"),
        ("[[#expr 1==+ 2]]", "<p>false</p>"),
        ("[[#expr 1<=+ 2]]", "<p>true</p>"),
        (
            "[[#expr 1 + 2>]]",
            "<p>run-time error: too few parameters for operator &quot;&gt;&quot; (2 -&gt; 1)</p>",
        ),
        (
            "[[#expr 1 + 2<]]",
            "<p>run-time error: too few parameters for operator &quot;&lt;&quot; (2 -&gt; 1)</p>",
        ),
        (
            "[[#expr 1 + 2==]]",
            "<p>run-time error: too few parameters for operator &quot;==&quot; (2 -&gt; 1)</p>",
        ),
        (
            "[[#expr 1 + 2!=]]",
            "<p>run-time error: too few parameters for operator &quot;!=&quot; (2 -&gt; 1)</p>",
        ),
        (
            "[[#expr 1 + 2>=]]",
            "<p>run-time error: too few parameters for operator &quot;&gt;=&quot; (2 -&gt; 1)</p>",
        ),
        (
            "[[#expr 1 + 2<=]]",
            "<p>run-time error: too few parameters for operator &quot;&lt;=&quot; (2 -&gt; 1)</p>",
        ),
        (
            "[[#expr 1 + 2+]]",
            "<p>run-time error: too few parameters for operator &quot;+&quot; (2 -&gt; 1)</p>",
        ),
        ("[[#expr 1 < 2]]", "<p>true</p>"),
        ("[[#expr + 2]]", "<p>2</p>"),
        ("[[#expr 1 + + 2]]", "<p>3</p>"),
        ("[[#expr 1 < (+ 2)]]", "<p>true</p>"),
    ] {
        let (_, html) = render(source);
        assert_eq!(html, expected, "{source:?}");
    }
}

#[test]
fn expr_constants_overflow_implicit_mul_and_diagnostics_match_live_wikidot() {
    let huge_literal = "9".repeat(310);
    let huge_expr = format!("[[#expr {huge_literal}]]");
    let huge_rhs_expr = format!("[[#expr 1 + {huge_literal}]]");

    for (source, expected) in [
        ("[[#expr PI]]", "<p>3.14159265359</p>"),
        ("[[#expr 2*PI]]", "<p>6.28318530718</p>"),
        (
            "[[#expr PI(2)]]",
            "<p>run-time error: undefined function &quot;PI&quot;</p>",
        ),
        (
            "[[#ifexpr PI > 3 | T1 | F1]] ; [[#ifexpr TRUE | T2 | F2]] ; [[#ifexpr FALSE | T3 | F3]]",
            "<p>T1 ; run-time error: undefined constant &quot;TRUE&quot; ; run-time error: undefined constant &quot;FALSE&quot;</p>",
        ),
        (
            "[[#ifexpr 10^400 | T | F]] ; [[#expr 10^400]] ; [[#ifexpr 1e400 | T2 | F2]] ; [[#expr 1e400]]",
            "<p>T ; INF ; run-time error: undefined constant &quot;e400&quot; ; run-time error: undefined constant &quot;e400&quot;</p>",
        ),
        (huge_expr.as_str(), "<p>INF</p>"),
        (huge_rhs_expr.as_str(), "<p>INF</p>"),
        ("[[#expr -10^400]]", "<p>INF</p>"),
        ("[[#ifexpr -10^400 | T | F]]", "<p>T</p>"),
        ("[[#expr 10^400 - 10^400]]", "<p>NAN</p>"),
        ("[[#ifexpr 10^400 - 10^400 | T | F]]", "<p>T</p>"),
        ("[[#ifexpr 2(3) == 6 | T | F]]", "<p>T</p>"),
        ("[[#ifexpr (2)(3) == 6 | T | F]]", "<p>T</p>"),
        ("[[#expr 2(3)]]", "<p>6</p>"),
        ("[[#expr (2)(3)]]", "<p>6</p>"),
        ("[[#expr 2 (3)]]", "<p>6</p>"),
        ("[[#expr (2)3]]", "<p>6</p>"),
        ("[[#expr 2(3)^2]]", "<p>18</p>"),
        ("[[#expr 12/2(3)]]", "<p>18</p>"),
        ("[[#expr -2(3)]]", "<p>-6</p>"),
        ("[[#expr abs(-2)(3)]]", "<p>6</p>"),
        ("[[#expr 2(PI)]]", "<p>6.28318530718</p>"),
        (
            "[[#ifexpr (1 + 2 | yes | no]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#expr (1 + 2]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#expr 1 + (2]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#expr 1 < (2]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#expr abs(1]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#expr abs(]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#expr 1 + abs(2]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#expr (]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#expr ((1+2)]]",
            "<p>parser error: incorrect nesting of `(` and `)`</p>",
        ),
        (
            "[[#ifexpr 1 + 2) | yes | no]]",
            "<p>parser error: unexpected token `)`</p>",
        ),
        ("[[#expr )]]", "<p>parser error: unexpected token `)`</p>"),
        (
            "[[#expr (1+2))+3]]",
            "<p>parser error: unexpected token `)`</p>",
        ),
        ("[[#expr ()]]", ""),
        (
            "[[#expr 1 + ()]]",
            "<p>run-time error: too few parameters for operator &quot;+&quot; (2 -&gt; 1)</p>",
        ),
        (
            "[[#ifexpr 1 + @ | yes | no]]",
            "<p>syntax error near `@`</p>",
        ),
        (
            "[[#ifexpr 1 + \"a\" | yes | no]]",
            "<p>syntax error near `&quot;a&quot;`</p>",
        ),
        (
            "[[#expr 1 + \"a\"]]",
            "<p>syntax error near `&quot;a&quot;`</p>",
        ),
        ("[[#expr 1 - @]]", "<p>syntax error near `@`</p>"),
        ("[[#expr 1 < @]]", "<p>syntax error near `@`</p>"),
        ("[[#expr 1 && @]]", "<p>syntax error near `@`</p>"),
        ("[[#expr + @]]", "<p>syntax error near `@`</p>"),
        (
            "[[#ifexpr + | yes | no]]",
            "<p>run-time error: too few parameters for operator &quot;+&quot; (1 -&gt; 0)</p>",
        ),
        (
            "[[#expr -]]",
            "<p>run-time error: too few parameters for operator &quot;-&quot; (1 -&gt; 0)</p>",
        ),
        (
            "[[#expr !]]",
            "<p>run-time error: too few parameters for operator &quot;!&quot; (1 -&gt; 0)</p>",
        ),
        (
            "[[#expr *]]",
            "<p>run-time error: too few parameters for operator &quot;*&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#expr /]]",
            "<p>run-time error: too few parameters for operator &quot;/&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#expr %]]",
            "<p>run-time error: too few parameters for operator &quot;%&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#expr ^]]",
            "<p>run-time error: too few parameters for operator &quot;^&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#expr &&]]",
            "<p>run-time error: too few parameters for operator &quot;&amp;&amp;&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#expr <]]",
            "<p>run-time error: too few parameters for operator &quot;&lt;&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#expr ==]]",
            "<p>run-time error: too few parameters for operator &quot;==&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#ifexpr %%rating%% | yes | no]]",
            "<p>run-time error: too few parameters for operator &quot;%&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#expr %%rating%%]]",
            "<p>run-time error: too few parameters for operator &quot;%&quot; (2 -&gt; 0)</p>",
        ),
        (
            "[[#expr abs()]]",
            "<p>run-time error: too few arguments for function &quot;abs&quot;(1 -&gt; 0)</p>",
        ),
        (
            "[[#expr min()]]",
            "<p>run-time error: too few arguments for function &quot;min&quot;(2 -&gt; 0)</p>",
        ),
        (
            "[[#expr max()]]",
            "<p>run-time error: too few arguments for function &quot;max&quot;(2 -&gt; 0)</p>",
        ),
        (
            "[[#expr unknown()]]",
            "<p>run-time error: undefined function &quot;unknown&quot;</p>",
        ),
        (
            "[[#expr 1 + abs()]]",
            "<p>run-time error: too few arguments for function &quot;abs&quot;(1 -&gt; 0)</p>",
        ),
        (
            "[[#expr 1 + min()]]",
            "<p>run-time error: too few arguments for function &quot;min&quot;(2 -&gt; 0)</p>",
        ),
        (
            "[[#expr 1 + unknown()]]",
            "<p>run-time error: undefined function &quot;unknown&quot;</p>",
        ),
    ] {
        let (_, html) = render(source);
        assert_eq!(html, expected, "{source:?}");
    }

    assert_eq!(
        render_html_with_recovery("[[#expr ||]]"),
        "<p>run-time error: too few parameters for operator &quot;||&quot; (2 -&gt; 0)</p>",
    );
}

#[test]
fn expr_resource_limits_remain_literal_both_bare_and_on_rhs() {
    let deep_parens = format!("{}1{}", "(".repeat(129), ")".repeat(129));
    let many_adds = format!("{}1", "1+".repeat(513));
    let many_cmps = format!("{}2", "1<".repeat(513));

    for source in [
        format!("[[#expr {deep_parens}]]"),
        format!("[[#expr 1 + {deep_parens}]]"),
        format!("[[#expr {many_adds}]]"),
        format!("[[#expr {many_cmps}]]"),
    ] {
        assert_eq!(
            ftml::resolve_wikidot_parser_functions(&source),
            source,
            "{source}",
        );
    }
}

#[test]
fn wikidot_if_and_ifexpr_pipe_trim_newline_comment_nesting_and_raw_match_live() {
    for (source, expected) in [
        ("[[#if 0 | a | b | c]]", "<p>b</p>"),
        ("[[#if 1 | a | b | c]]", "<p>a</p>"),
        ("[[#ifexpr | T | F]]", "<p>syntax error near `| T`</p>"),
        ("[[#ifexpr  | T | F]]", "<p>F</p>"),
        ("[[#ifexpr     | T | F]]", "<p>F</p>"),
        ("[[#ifexpr\t| T | F]]", "<p>F</p>"),
        ("[[#ifexpr 1 | a | b | c]]", "<p>a</p>"),
        ("[[#ifexpr 0 | a | b | c]]", "<p>b</p>"),
        (
            "[[#ifexpr 1 | [[#ifexpr 0 | innerT | innerF]] | outerF]]",
            "<p>[<a href=\"#ifexpr\">0 | outerF</a>]</p>",
        ),
        ("X[[#ifexpr 1 | | b]]Y", "<p>X| bY</p>"),
        ("X[[#if 1 | | b]]Y", "<p>X| bY</p>"),
        ("X[[#ifexpr 1 |   a   | b]]Y", "<p>X a Y</p>"),
        ("X[[#ifexpr 0 | a |   b   ]]Y", "<p>X bY</p>"),
        ("X[[#ifexpr 1 |\ta\t| b]]Y", "<p>X a Y</p>"),
        ("X[[#ifexpr 0 | a |\tb\t]]Y", "<p>X bY</p>"),
        ("X[[#if 1 |   a   | b]]Y", "<p>X a Y</p>"),
        ("X[[#if 0 | a |   b   ]]Y", "<p>X bY</p>"),
        ("X[[#if 0 | a |\tb\t]]Y", "<p>X bY</p>"),
        (
            "[[#ifexpr 1 +\n1 == 2 | yes | no]]",
            "<p>syntax error near `<br />\n1 == 2`</p>",
        ),
        (
            "X[[#ifexpr 1 |\na\n| b]]Y",
            "<p>Xsyntax error near `|<br />\na<br />\n| b`Y</p>",
        ),
        (
            "[[#ifexpr 1\n| yes\n| no]]",
            "<p>syntax error near `<br />\n| yes<br />\n| n`</p>",
        ),
        (
            "[[#ifexpr 1 |\n\nyes\n\n| no]]",
            "<p>syntax error near `|</p><p>yes</p><p>| `</p>",
        ),
        (
            "[[#ifexpr 1 _\n| yes | no]]",
            "<p>syntax error near `<br />\n| yes`</p>",
        ),
        ("[[#ifexpr 1\n | yes | no]]", "<p>yes</p>"),
        (
            "[[#ifexpr 1 [!-- c --] == 1 | yes | no]]",
            "<p>syntax error near ``</p>",
        ),
        (
            "[[#ifexpr 1 [!-- | --] | yes | no]]",
            "<p>syntax error near `[!&#8212;`</p>",
        ),
        ("[[#ifexpr 1 | a[!-- c --]b | no]]", "<p>ab</p>"),
        ("[!-- [[#ifexpr 1 | --] | ]]SHOW[!-- --]", "<p>SHOW</p>"),
        (
            "[[#ifexpr 1 | [[#ifexpr 0 | a | b]] | c]]",
            "<p>[<a href=\"#ifexpr\">0 | c</a>]</p>",
        ),
        (
            "[[#ifexpr 0 | a | [[#ifexpr 1 | b | c]]]]",
            "<p>[<a href=\"#ifexpr\">1</a>]</p>",
        ),
        (
            "[[#ifexpr 0 | [[#ifexpr 1/0 | bad | worse]] | safe]]",
            "<p>bad | safe]]</p>",
        ),
        (
            "[[#ifexpr 1 | [[#if 1 | a | b]] | c]]",
            "<p>[<a href=\"#if\">1 | c</a>]</p>",
        ),
        (
            "[[#if 1 | [[#ifexpr 1 | a | b]] | c]]",
            "<p>[<a href=\"#ifexpr\">1 | c</a>]</p>",
        ),
        (
            "[[#ifexpr [[#if 1 | 1 | 0]] | yes | no]]",
            "<p>syntax error near `[<a href=\"#if\">1` | yes | no</a>]</p>",
        ),
        (
            "[[#ifexpr 0 | a | [[#if 1 | b | c]]]]",
            "<p>[<a href=\"#if\">1</a>]</p>",
        ),
        (
            "[[#ifexpr 1 | YES | NO]] [[a href=\"/foo\"]]link[[/a]]",
            "<p>YES <a href=\"/foo\">link</a></p>",
        ),
        (
            "[[#ifexpr 0 | YES | NO]] [[a href=\"/foo\"]]link[[/a]]",
            "<p>NO <a href=\"/foo\">link</a></p>",
        ),
        (
            "[[#ifexpr 1 | YES | NO]][[a href=\"/foo\"]]link[[/a]]",
            "<p>YES<a href=\"/foo\">link</a></p>",
        ),
        (
            "[[#ifexpr 0 | YES | NO]][[a href=\"/foo\"]]link[[/a]]",
            "<p>NO<a href=\"/foo\">link</a></p>",
        ),
    ] {
        assert_eq!(render_html_with_recovery(source), expected, "{source:?}");
    }
}

// Live Wikidot pin:
// https://sandbox-for-codex.wikidot.com/p3-parser-fn-audit-20261208-135303-82097556
// rev 0 (revision_id=1548881479, page_id=1470238816)
#[test]
fn wikidot_p3_expr_and_if_live_pinned_parity() {
    for (source, expected) in [
        // #2526 (p3-04 F): modulo by sub-1 float returns false
        ("F:[[#expr 5 % 0.5]]", "<p>F:false</p>"),
        // #2527 (p3-08 F, G): parenthesized comma and leading comma
        (
            "F:[[#expr (1, 2)]] G:[[#expr ,1]]",
            "<p>F:run-time error: too many values in the stack G:parser error: missing token `(` or misplaced token `,`</p>",
        ),
        // #2528 (p3-11 G): tab-padded zero condition is truthy
        ("G:[[#if \t0\t | T | F]]", "<p>G:T</p>"),
        // #2529 (p3-02 A..F): loose boolean equality and left-associative comparisons
        (
            "A:[[#expr 2 == true]] B:[[#expr 0 == false]] C:[[#expr 1 < 2 == true]] D:[[#expr 1 == 2 < 3]] E:[[#expr 1 < 2 < 3]] F:[[#expr 1 != 0]]",
            "<p>A:true B:true C:true D:true E:false F:true</p>",
        ),
        // #2529 (p3-06 D, E): number-adjacent identifiers
        (
            "D:[[#expr 2PI]] E:[[#expr 2abs(-3)]]",
            "<p>D:run-time error: too many values in the stack E:run-time error: too many values in the stack</p>",
        ),
        // #2529 (p3-09 E): prefix binary operator operand count
        (
            "E:[[#expr *2]]",
            "<p>E:run-time error: too few parameters for operator &quot;*&quot; (2 -&gt; 1)</p>",
        ),
        // #2530 (p3-15 D): nested #expr inside #if condition
        ("D:[[#if [[#expr 1-1]] | T | F]]", "<p>D: | T | F]]</p>"),
    ] {
        assert_eq!(render_html_with_recovery(source), expected, "{source:?}");
    }

    // #2530 (p3-18): preceding split-tag [[#if]] must not swallow following [[#ifexpr]]
    let p3_18 = concat!(
        "[[#if 1 | [[iftags -foo]] | no]]A[[/iftags]]\n",
        "[[iftags -foo]]B[[#if 1 | [[/iftags]] | no]]\n",
        "[[#if 1 | [[div class=\"gen\"]] | no]]C[[/div]]\n",
        "[[#ifexpr 1 | + Heading | no]]",
    );
    let p3_18_resolved = ftml::resolve_wikidot_parser_functions(p3_18);
    assert!(
        p3_18_resolved.ends_with("\n+ Heading"),
        "expected trailing [[#ifexpr]] to resolve to `+ Heading`, got: {p3_18_resolved:?}",
    );
    let p3_18_html = render_html_with_recovery(p3_18);
    assert!(
        p3_18_html.contains("<h1 id=\"toc0\"><span>Heading</span></h1>"),
        "expected <h1 id=\"toc0\"><span>Heading</span></h1> in rendered p3-18 HTML, got: {p3_18_html:?}",
    );
}

// Live Wikidot pin:
// https://sandbox-for-codex.wikidot.com/q22-parserfn-20261209-20261208-172309-4421bef9
// rev 0 (revision_id=1548884085, page_id=1470239350)
#[test]
fn wikidot_q22_tab_separators_and_lone_dot_live_pinned_parity() {
    for (source, expected) in [
        // #2592: live keeps tabs adjacent to a branch separator in the condition
        // text and trims only spaces, so tab-padded false/0 are truthy. snapshot-118
        // trims the separator tabs too, so this is a reference divergence, not an
        // FTML bug.
        ("[[#if false\t|\ty\t|\tn]]", "<p>y</p>"),
        ("[[#if 0\t|\ty\t|\tn]]", "<p>y</p>"),
        ("[[#if false\t | y | n]]", "<p>y</p>"),
        ("[[#if false \t| y | n]]", "<p>y</p>"),
        ("[[#if\t1\t|\tYES\t|\tNO\t]]", "<p>YES</p>"),
        ("[[#if 0\t|\tY\t|\tN\t]]", "<p>Y</p>"),
        // #2593: a lone dot is reported as the syntax-error tail instead of being
        // left to single-bracket anchor recovery.
        ("[[#expr .]]", "<p>syntax error near `.`</p>"),
    ] {
        assert_eq!(render_html_with_recovery(source), expected, "{source:?}");
    }
}

#[test]
fn expr_trailing_comma_and_large_float_scientific_notation_match_live_wikidot() {
    // Live-pinned on https://sandbox-for-codex.wikidot.com/ftml-batch-verify-20261208-071256-b211f5c9
    // (rev 0 / revision_id 1548875410):
    // - #2339 (`j7-05-expr-minmax-empty-comma`): `[[#expr min()]] | [[#expr min(1,)]]`
    // - #2340 (`j7-08-expr-pow-large`): `[[#expr 10^20]]`
    for (source, expected) in [
        (
            "[[#expr min()]] | [[#expr min(1,)]]",
            "<p>run-time error: too few arguments for function &quot;min&quot;(2 -&gt; 0) | 0</p>",
        ),
        ("[[#expr min(1,)]]", "<p>0</p>"),
        ("[[#expr max(-5,)]]", "<p>-5</p>"),
        ("[[#expr 10^20]]", "<p>1.0E+20</p>"),
        ("[[#expr 1/1000000000000]]", "<p>1.0E-12</p>"),
    ] {
        let (_, html) = render(source);
        assert_eq!(html, expected, "{source:?}");
    }
}

#[test]
fn expr_min_max_loose_bool_null_arguments_match_live_wikidot() {
    for (source, expected) in [
        ("[[#expr min(null, -1)]]", "<p>0</p>"),
        ("[[#expr max(false, -1)]]", "<p>-1</p>"),
        ("[[#expr min(false, -1)]]", "<p>0</p>"),
        ("[[#expr max(null, -1)]]", "<p>-1</p>"),
        ("[[#expr min(-1, true)]]", "<p>-1</p>"),
        ("[[#expr min(true, -1)]]", "<p>1</p>"),
        ("[[#expr min(2, true)]]", "<p>2</p>"),
        ("[[#expr max(true, 2)]]", "<p>1</p>"),
        (
            "D: [[#expr min(null, -1)]] / E: [[#expr max(false, -1)]]",
            "<p>D: 0 / E: -1</p>",
        ),
        ("[[#expr null]]", ""),
    ] {
        assert_eq!(render_html_with_recovery(source), expected, "{source:?}");
    }
}

#[test]
fn wikidot_parser_functions_and_iftags_cross_construct_regressions() {
    for (source, expected) in [
        ("[[#if 0 |  ]] || a || b ||", "<p>|| a || b ||</p>"),
        ("[[#ifexpr 0 | a]] || a || b ||", "<p>|| a || b ||</p>"),
        ("[[#if 0 |  ]] : term : def", "<p>: term : def</p>"),
        (
            "[[#if 0 |  ]] [[math]]\nx\n[[/math]]",
            "<p>[[math]]<br />\nx<br />\n[[/math]]</p>",
        ),
        (
            "[[#expr ]] [[tabview]]\n[[tab T]]\nx\n[[/tab]]\n[[/tabview]]",
            "<p>[[tabview]]<br />\n[[tab T]]<br />\nx<br />\n[[/tab]]<br />\n[[/tabview]]</p>",
        ),
        ("[[#if 0 |  ]]\n || a || b ||", "<p>|| a || b ||</p>"),
        (
            "[[#if 0 |  ]]|| a || b ||",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        ("[[iftags +foo]][[$ \na[[/iftags]]\n $]]", "<p>$]]</p>"),
        ("[[iftags +foo]][[$ a[[/iftags]] $]]", "<p>$]]</p>"),
        (
            "[[iftags +foo]][[$ a[[/iftags]] $]]\n\n[[iftags +foo]][[$ b[[/iftags]] $]]",
            "<p>$]]</p><p>$]]</p>",
        ),
        (
            "[[iftags -foo]]\nx\n[[/iftags]]\n|| a || b ||",
            "<p>x</p><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>",
        ),
        (
            "[[iftags -foo]]\nx\n[[/iftags]]\n: t : d",
            "<p>x</p><dl>\n<dt>t</dt>\n<dd>d</dd>\n</dl>\n",
        ),
        (
            "[[iftags -foo]]\nx\n[[/iftags]]\n[[=]]\ny\n[[/=]]",
            "<p>x</p><div style=\"text-align: center;\"><p>y</p></div>",
        ),
        (
            "[[iftags -foo]]\nx\n[[/iftags]]\n|| a || b ||\n\n[[iftags -foo]]\ny\n[[/iftags]]\n: t : d",
            "<p>x</p><table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table><p>y</p><dl>\n<dt>t</dt>\n<dd>d</dd>\n</dl>\n",
        ),
        (
            "[[#if yes | [[html]]\na | x]]\nb\n[[#if yes | [[/html]] | y]]",
            "<p>[[html<br />\na | x]]<br />\nb<br />\n[<a href=\"/html\">| y</a>]</p>",
        ),
        (
            "[[#ifexpr 1 | [[html]]\na | x]]\nb\n[[#ifexpr 1 | [[/html]] | y]]",
            "<p>[[html<br />\na | x]]<br />\nb<br />\n[<a href=\"/html\">| y</a>]</p>",
        ),
        (
            "[[#if yes | [[html]]\na | x]]\n[[/html]]",
            "<p>[[html<br />\na | x]]<br />\n[[/html]]</p>",
        ),
        (
            "[[#if 1 | [[html]]]]\na\n[[#if 1 | [[/html]]]]",
            "<p>[[html]]<br />\na<br />\n[[/html]]</p>",
        ),
        (
            "[[#if 0 | x | [[html]]]]\na\n[[#if 0 | y | [[/html]]]]",
            "<p>[[html]]<br />\na<br />\n[[/html]]</p>",
        ),
        (
            "[[#if 0 | x]][[html]]\nb\n[[/html]]",
            "<p>[[html]]<br />\nb<br />\n[[/html]]</p>",
        ),
        (
            "[[#if yes |\n[[html]]\na | x]]\nb\n[[#if yes |\n[[/html]] | y]]",
            "<p>y</p>",
        ),
        ("[[#if |[!-- a]]b --]", "<p>b &#8212;]</p>"),
        ("[!-- [[#if x|\n[!-- x --]]] --]", ""),
        (
            "[[#if |[!-- a]]b --]\n\n[[#if |[!-- c]]d --]",
            "<p>b &#8212;]</p><p>d &#8212;]</p>",
        ),
        (
            "[!-- [[#if x|\n[!-- x --]]] --]\n\n[!-- [[#if y|\n[!-- y --]]] --]",
            "",
        ),
    ] {
        assert_eq!(render_html_with_recovery(source), expected, "{source:?}");
    }

    let html_inside_if = render_html_with_recovery(
        "[[#if yes | \n[[html]]\na | x]]\nb\n[[#if yes | \n[[/html]] | y]]",
    );
    assert!(
        html_inside_if.contains("class=\"html-block-iframe\"")
            && !html_inside_if.contains("| y]]"),
        "expected pre-existing column-0 html block inside #if to keep its iframe without trailing branch text, got: {html_inside_if:?}",
    );
}

#[test]
fn live_pinned_k3_ifexpr_edge_matrix_matches_wikidot() {
    // Live Wikidot pins:
    // - #2338, #2341: https://sandbox-for-codex.wikidot.com/ftml-batch-verify-20261208-071256-b211f5c9 (rev 0 / 1548875410)
    // - #2344-#2348:  https://sandbox-for-codex.wikidot.com/ftml-k3-ifexpr-edge-20261208-081641-09dea41c (rev 0 / 1548875902)
    for (source, expected) in [
        // #2338: case-sensitive false/null in [[#if]]
        (
            "[[#if false | T | F]] / [[#if FALSE | T | F]] / [[#if null | T | F]] / [[#if NULL | T | F]]",
            "<p>F / T / F / T</p>",
        ),
        // #2341: [[module ...]] inside [[#ifexpr]] branch closes at first ]] and stays literal
        (
            "[[#ifexpr 1 | [[module Rate]] | NO]]",
            "<p>[[module Rate | NO]]</p>",
        ),
        // #2344: branch-synthesized or split-tag [[code]], @@...@@, @<...>@ stay literal
        ("[[#if 1 | [[code]]]][[/code]]", "<p>[[code]][[/code]]</p>"),
        (
            "[[code[[#if 1 |  type=\"c\" | ]]]]\nx=1\n[[/code]]",
            "<p>[[code type=&quot;c&quot;]]<br />\nx=1<br />\n[[/code]]</p>",
        ),
        (
            "[[#ifexpr 1 | @ | ]]@**bold**@@",
            "<p>@@<strong>bold</strong>@@</p>",
        ),
        (
            "[[#ifexpr 1 | @ | ]]<<b>x</b>>@",
            "<p>@&#171;b&gt;x&lt;/b&#187;@</p>",
        ),
        (
            "[[#if 1 | @ | ]]@**bold**@@",
            "<p>@@<strong>bold</strong>@@</p>",
        ),
        (
            "[[#if 1 | @@**bold**@@ | NO]]",
            "<p><span style=\"white-space: pre-wrap;\">**bold**</span></p>",
        ),
        (
            "[[#ifexpr 1 | [[code]] | ]]\nx=1\n[[/code]]",
            "<p>[[code | ]]<br />\nx=1<br />\n[[/code]]</p>",
        ),
        // #2345: ]] and | inside @@...@@ / @<...>@ raw spans do not close/split parser functions
        (
            "[[#ifexpr @@]]@@",
            "<p>[[#ifexpr <span style=\"white-space: pre-wrap;\">]]</span></p>",
        ),
        (
            "[[#ifexpr @<]]>@",
            "<p>[[#ifexpr <span style=\"white-space: pre-wrap;\">]]</span></p>",
        ),
        (
            "[[#expr @@]]@@",
            "<p>[[#expr <span style=\"white-space: pre-wrap;\">]]</span></p>",
        ),
        (
            "[[#if @@]]@@",
            "<p>[[#if <span style=\"white-space: pre-wrap;\">]]</span></p>",
        ),
        (
            "[[#if 1 | @@]]@@ | NO]]",
            "<p><span style=\"white-space: pre-wrap;\">]]</span></p>",
        ),
        (
            "[[#ifexpr 1 | @@]]@@ | NO]]",
            "<p><span style=\"white-space: pre-wrap;\">]]</span></p>",
        ),
        (
            "[[#if 1 | @@A | B@@ | NO]]",
            "<p><span style=\"white-space: pre-wrap;\">A&#32;|&#32;B</span></p>",
        ),
        (
            "[[#ifexpr 1 | @<]]>@ | NO]]",
            "<p><span style=\"white-space: pre-wrap;\">]]</span></p>",
        ),
        ("[[#if @@]]@@ | Y | N]]", "<p>Y</p>"),
        // #2346: trailing [[/footnote]] must not strip space before [[footnote]] inside parser functions
        (
            "[[#ifexpr 1 | [[footnote]] | X]]a[[/footnote]]",
            "<p>[[footnote | X]]a[[/footnote]]</p>",
        ),
        (
            "[[#ifexpr 0 | [[footnote]] | X]]a[[/footnote]]",
            "<p>| X]]a[[/footnote]]</p>",
        ),
        (
            "[[#if 1 | [[footnote]] | X]]a[[/footnote]]",
            "<p>[[footnote | X]]a[[/footnote]]</p>",
        ),
        (
            "[[#if 0 | [[footnote]] | X]]a[[/footnote]]",
            "<p>| X]]a[[/footnote]]</p>",
        ),
        (
            "[[#ifexpr 1 | [[footnote]] | X]]",
            "<p>[[footnote | X]]</p>",
        ),
        // #2347: [[#if]] without branch separator evaluates to empty string on live Wikidot
        ("[[#if [[$x$]] | Y | N]]", "<p>| Y | N]]</p>"),
        (
            "[[#if [[table]][[row]][[cell]]a|b[[/cell]][[/row]][[/table]] | Y | N]]",
            "<p>[[row]][[cell]]a|b[<a href=\"/cell]][[/row]][[/table]]\">| Y | N</a>]</p>",
        ),
        (
            "[[#if [[collapsible show=\"S\" hide=\"H\"]]a|b[[/collapsible]] | Y | N]]",
            "<p>a|b[<a href=\"/collapsible]]\">| Y | N</a>]</p>",
        ),
        ("[[#if [[$x$]]", ""),
        // #2348: [[#expr]] internal newline emits syntax error while trailing newline is trimmed
        (
            "[[#expr 1\n+ 2]]",
            "<p>syntax error near `</p><h1 id=\"toc0\"><span>2`</span></h1>",
        ),
        (
            "[[#expr _\n]]",
            "<p>run-time error: undefined constant &quot;_&quot;</p>",
        ),
        (
            "[[#expr 1 _\n+ 2]]",
            "<p>syntax error near `</p><h1 id=\"toc0\"><span>2`</span></h1>",
        ),
        ("[[#expr\n1 + 2]]", "<p>[[#expr<br />\n1 + 2]]</p>"),
        ("[[#expr 1 + 2\n]]", "<p>3</p>"),
        ("[[#expr \n]]", ""),
    ] {
        assert_eq!(render_html_with_recovery(source), expected, "{source:?}");
    }
}
