/*
 * parsing/token/test.rs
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
use crate::utf16::Utf16IndexMap;
use proptest::prelude::*;
use std::fs;
use std::path::Path;

#[test]
fn extracted_token_to_utf16_indices_converts_span() {
    let text = "a🦀bc";
    let map = Utf16IndexMap::new(text);
    let token = ExtractedToken::new(Token::Identifier, "🦀b", 1..6);

    let converted = token.to_utf16_indices(text, &map);

    assert_eq!(converted.token, Token::Identifier);
    assert_eq!(converted.slice, "🦀b");
    assert_eq!(converted.span, 1..4);
    assert_eq!(token.span(), 1..6);
}

#[test]
fn token_names_match_variant_names() {
    assert_eq!(Token::LeftBracketStar.name(), "LeftBracketStar");
    assert_eq!(Token::ParagraphBreak.name(), "ParagraphBreak");
    assert_eq!(Token::InputEnd.name(), "InputEnd");
}

fn assert_fast_tokens_match_pest(input: &str) {
    let fast = Token::extract_all(input);
    let pest = Token::extract_all_pest(input);
    assert_eq!(
        fast, pest,
        "fast tokenizer differed from pest for {input:?}"
    );
}

#[test]
fn fast_tokenizer_matches_pest_on_adversarial_inputs() {
    for input in [
        "",
        "\n",
        "\r",
        "\r\n",
        "\n\n",
        "\r\n\r\n",
        "[[[[quadLinkTest]]]]",
        "[[[[[",
        "[[[[[[",
        "]]]]]",
        "]]]]]]",
        "[[[*user]]] [[[* user]]]",
        "[[include component:start]] {$title} [[/include]]",
        "abc@example.com foo%bar@example.com",
        "a@|.A",
        "a@b|.A",
        "a@b.A|tail",
        "mailto:User@example.com|END",
        "BEGIN|mailto:User@example.com|END",
        "BEGIN|(http://example.com/path|END)",
        "BEGIN|[http://example.com/path\tEND]",
        "https://example.com/video[[/embedvideo]]",
        "{{abc@example.com}}",
        "http://example.com/a|b https://example.com/[x]",
        "@<https://example.com/raw>@ https://example.com/a>b https://example.com/a>@b",
        "url(@<https://example.com/raw>@)",
        "ftp://example.com/path \"quoted\"",
        "+* heading\n+** not-starred\n+++++++ seven",
        "* item\n**bold**\n# item\n##color##",
        "~~~<\n~~~>\n~~~~\n~~\n~",
        "--- -- --] ---]",
        "@@ @< >@ [!-- comment --]",
        "[!--x--]]",
        "[!--x--]]]",
        "[!--x--]]]]",
        "[!--x---]]",
        "[!--x----]]]",
        "[!----]]]",
        "[!--a--b--]]]",
        "[!--a[!--b--]]]c",
        "[!-- http://example.com/a--]",
        "[!-- http://example.com/a--]]",
        "[!-- http://example.com/a--]]]",
        "[!-- a@b.c--]]]",
        "[!-- *http://example.com/a--]]]",
        "[[iftags +fruit [!--x--]]]KEPT[[/iftags]]",
        "[[iftags -fruit[!--x--]]]KEPT[[/iftags]]",
        "\\\" \\\\ \\x",
        "line\\\ncontinued",
        "\\",
        "terminal\\",
        "escaped\\\\",
        "odd\\\\\\",
        "雪 & 火",
        "abc@example.com",
        "foo%bar@example.com",
        "abc.def@example.com",
        "abc@example.com]",
        "abc@",
        "abc@example",
        "abc@.com",
        "abc@example.",
        "abc.def no-at",
        "A\0>\u{0006}name@\u{000b}site.com\u{001f}B",
    ] {
        assert_fast_tokens_match_pest(input);
    }
}

#[test]
fn fast_tokenizer_matches_pest_for_bracket_runs_through_sixty_four() {
    for length in 0..=64 {
        for bracket in ['[', ']'] {
            let run = bracket.to_string().repeat(length);
            assert_fast_tokens_match_pest(&run);
            assert_fast_tokens_match_pest(&format!("A{run}B"));
        }
    }
}

#[test]
fn continued_line_is_one_line_break_token() {
    let input = "\\\n";
    assert_fast_tokens_match_pest(input);
    assert_eq!(
        Token::extract_all_pest(input),
        vec![
            ExtractedToken::new(Token::InputStart, "", 0..0),
            ExtractedToken::new(Token::LineBreak, input, 0..2),
            ExtractedToken::new(Token::InputEnd, "", 2..2),
        ],
    );
}

#[test]
fn comma_run_three_or_more_is_a_single_other_token() {
    let input = "a,,,b";
    assert_fast_tokens_match_pest(input);
    let tokens = Token::extract_all(input);
    let middle = tokens
        .iter()
        .find(|token| {
            token.token == Token::Other && token.slice_in(input).starts_with(',')
        })
        .expect("comma run token");
    assert_eq!(middle.slice_in(input), ",,,");
    assert_eq!(middle.span(), 1..4);
}

#[test]
fn fast_tokenizer_matches_pest_on_fixture_inputs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("test");
    let mut inputs = Vec::new();
    collect_fixture_inputs(&root, &mut inputs);
    inputs.sort();
    assert!(!inputs.is_empty());

    const GRAB_SIZE: usize = 32;
    let worker_count = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .min(inputs.len());
    let chunk_count = inputs.len().div_ceil(GRAB_SIZE);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count)
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        let index =
                            next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if index >= chunk_count {
                            break;
                        }
                        let start = index * GRAB_SIZE;
                        let end = (start + GRAB_SIZE).min(inputs.len());
                        for path in &inputs[start..end] {
                            let input = fs::read_to_string(path)
                                .expect("fixture input should be readable");
                            let fast = Token::extract_all(&input);
                            let pest = Token::extract_all_pest(&input);
                            assert_eq!(
                                fast,
                                pest,
                                "fast tokenizer differed from pest for fixture {}",
                                path.display(),
                            );
                        }
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("tokenizer fixture worker panicked");
        }
    });
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn fast_tokenizer_matches_pest_for_short_random_inputs(input in ".{0,128}") {
        assert_fast_tokens_match_pest(&input);
    }
}

fn collect_fixture_inputs(path: &Path, inputs: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(path).expect("fixture directory should be readable") {
        let entry = entry.expect("fixture directory entry should be readable");
        let file_type = entry
            .file_type()
            .expect("fixture directory entry type should be readable");
        let path = entry.path();

        if file_type.is_dir() {
            collect_fixture_inputs(&path, inputs);
        } else if path.file_name().is_some_and(|name| name == "input.ftml") {
            inputs.push(path);
        }
    }
}

#[test]
fn lexer_error_tokens_return_input_as_other_token() {
    let tokens = lexer_error_tokens("bad input", "synthetic lexer error");

    assert_eq!(
        tokens,
        vec![ExtractedToken::new(Token::Other, "bad input", 0..9)],
    );
}

#[test]
fn token_extraction_falls_back_on_lexer_error() {
    let result: Result<Pairs<'_, Rule>, &str> = Err("synthetic lexer error");
    let tokens = Token::extract_tokens_from_pairs("bad input", result);

    assert_eq!(
        tokens,
        vec![ExtractedToken::new(Token::Other, "bad input", 0..9)],
    );
}

#[test]
#[should_panic(expected = "Received invalid pest rule")]
fn get_from_rule_rejects_document_rule() {
    Token::get_from_rule(Rule::document);
}

#[test]
#[should_panic(expected = "Received invalid pest rule")]
fn get_from_rule_rejects_token_rule() {
    Token::get_from_rule(Rule::token);
}

#[test]
fn tokens() {
    macro_rules! test {
        ($input:expr, $expected:expr $(,)?) => {{
            debug!("Testing tokens! Input: {}", $input);

            let expected: Vec<ExtractedToken> = $expected;
            let result = {
                let tokenization = crate::tokenize($input);
                let mut tokens: Vec<ExtractedToken> = tokenization.into();

                let first = tokens.remove(0);
                let last = tokens.pop().expect("No final element in resultant tokens");

                assert_eq!(first.token, Token::InputStart, "First token wasn't Token::InputStart");
                assert_eq!(first.slice_in($input), "", "First slice wasn't an empty string");

                assert_eq!(last.token, Token::InputEnd, "Final token wasn't Token::InputEnd");
                assert_eq!(last.slice_in($input), "", "Final slice wasn't an empty string");

                tokens
            };


            if result != expected {
                panic!(
                    "Extracted tokens from lexer do not match expected!\n\nExpected: {:#?}\nActual: {:#?}",
                    result,
                    expected,
                );
            }
        }};
    }

    test!("", vec![]);

    test!(
        "text",
        vec![ExtractedToken::new(Token::Identifier, "text", 0..4)],
    );

    test!(
        "-- doubleDash",
        vec![
            ExtractedToken::new(Token::DoubleDash, "--", 0..2),
            ExtractedToken::new(Token::Whitespace, " ", 2..3),
            ExtractedToken::new(Token::Identifier, "doubleDash", 3..13),
        ],
    );

    test!(
        "--doubleDash",
        vec![
            ExtractedToken::new(Token::DoubleDash, "--", 0..2),
            ExtractedToken::new(Token::Identifier, "doubleDash", 2..12),
        ],
    );

    test!(
        "__[[*user }}",
        vec![
            ExtractedToken::new(Token::Underline, "__", 0..2),
            ExtractedToken::new(Token::LeftBlockStar, "[[*", 2..5),
            ExtractedToken::new(Token::Identifier, "user", 5..9),
            ExtractedToken::new(Token::Whitespace, " ", 9..10),
            ExtractedToken::new(Token::RightMonospace, "}}", 10..12),
        ],
    );

    test!(
        r#"[[> unsure = "malformed \string"#,
        vec![
            ExtractedToken::new(Token::LeftBlock, "[[", 0..2),
            ExtractedToken::new(Token::Quote, ">", 2..3),
            ExtractedToken::new(Token::Whitespace, " ", 3..4),
            ExtractedToken::new(Token::Identifier, "unsure", 4..10),
            ExtractedToken::new(Token::Whitespace, " ", 10..11),
            ExtractedToken::new(Token::Equals, "=", 11..12),
            ExtractedToken::new(Token::Whitespace, " ", 12..13),
            ExtractedToken::new(Token::DoubleQuote, "\"", 13..14),
            ExtractedToken::new(Token::Identifier, "malformed", 14..23),
            ExtractedToken::new(Token::Whitespace, " ", 23..24),
            ExtractedToken::new(Token::Other, "\\", 24..25),
            ExtractedToken::new(Token::Identifier, "string", 25..31),
        ],
    );

    test!(
        r#"\""#,
        vec![ExtractedToken::new(
            Token::EscapedDoubleQuote,
            r#"\""#,
            0..2
        )],
    );

    test!(
        "[[[[quadLinkTest]]]]",
        vec![
            ExtractedToken::new(Token::LeftBracket, "[", 0..1),
            ExtractedToken::new(Token::LeftLink, "[[[", 1..4),
            ExtractedToken::new(Token::Identifier, "quadLinkTest", 4..16),
            ExtractedToken::new(Token::RightLink, "]]]", 16..19),
            ExtractedToken::new(Token::RightBracket, "]", 19..20),
        ],
    );

    test!(
        "abc@example.com foo%bar@example.com",
        vec![
            ExtractedToken::new(Token::Email, "abc@example.com", 0..15),
            ExtractedToken::new(Token::Whitespace, " ", 15..16),
            ExtractedToken::new(Token::Identifier, "foo", 16..19),
            ExtractedToken::new(Token::Other, "%", 19..20),
            ExtractedToken::new(Token::Email, "bar@example.com", 20..35),
        ],
    );

    test!(
        "{{abc@example.com}}",
        vec![
            ExtractedToken::new(Token::LeftMonospace, "{{", 0..2),
            ExtractedToken::new(Token::Email, "abc@example.com", 2..17),
            ExtractedToken::new(Token::RightMonospace, "}}", 17..19),
        ],
    );

    test!(
        "@<https://example.com/raw>@",
        vec![
            ExtractedToken::new(Token::LeftRaw, "@<", 0..2),
            ExtractedToken::new(Token::Url, "https://example.com/raw", 2..25),
            ExtractedToken::new(Token::RightRaw, ">@", 25..27),
        ],
    );

    test!(
        "https://example.com/a>b",
        vec![ExtractedToken::new(
            Token::Url,
            "https://example.com/a>b",
            0..23
        )],
    );

    test!(
        "https://example.com/a>@b",
        vec![
            ExtractedToken::new(Token::Url, "https://example.com/a", 0..21),
            ExtractedToken::new(Token::RightRaw, ">@", 21..23),
            ExtractedToken::new(Token::Identifier, "b", 23..24),
        ],
    );

    test!(
        "url(@<https://example.com/raw>@)",
        vec![
            ExtractedToken::new(Token::Identifier, "url", 0..3),
            ExtractedToken::new(Token::Other, "(", 3..4),
            ExtractedToken::new(Token::LeftRaw, "@<", 4..6),
            ExtractedToken::new(Token::Url, "https://example.com/raw", 6..29),
            ExtractedToken::new(Token::RightRaw, ">@", 29..31),
            ExtractedToken::new(Token::Other, ")", 31..32),
        ],
    );
}

#[test]
fn double_bracket_before_color_is_not_an_anchor_opener() {
    for input in [
        "##darkred|[[##",
        "**##darkred|[[##**",
        "##darkred|[[####blue|div##",
        "[[# anchor]]",
        "[[#if true | yes]]",
        "[[#anchor]]",
    ] {
        assert_fast_tokens_match_pest(input);
    }

    let input = "##darkred|[[##";
    let tokens = Token::extract_all(input);
    let pairs: Vec<(Token, &str)> = tokens
        .iter()
        .map(|token| (token.token, token.slice_in(input)))
        .collect();
    assert_eq!(
        pairs,
        vec![
            (Token::InputStart, ""),
            (Token::Color, "##"),
            (Token::Identifier, "darkred"),
            (Token::Pipe, "|"),
            (Token::LeftBlock, "[["),
            (Token::Color, "##"),
            (Token::InputEnd, ""),
        ],
    );

    assert_eq!(
        Token::extract_all("[[# anchor]]")[1].token,
        Token::LeftBlockAnchor
    );
    assert_eq!(
        Token::extract_all("[[#if true | yes]]")[1].token,
        Token::LeftBlockAnchor
    );
}

#[test]
fn bracket_star_before_bold_is_not_a_new_tab_opener() {
    for input in [
        "[**text**]",
        "[**",
        "[*",
        "[*https://example.com Label]",
        "**[**text**]**",
        "[***text***]",
    ] {
        assert_fast_tokens_match_pest(input);
    }

    let input = "[**text**]";
    let tokens = Token::extract_all(input);
    let pairs: Vec<(Token, &str)> = tokens
        .iter()
        .map(|token| (token.token, token.slice_in(input)))
        .collect();
    assert_eq!(
        pairs,
        vec![
            (Token::InputStart, ""),
            (Token::LeftBracket, "["),
            (Token::Bold, "**"),
            (Token::Identifier, "text"),
            (Token::Bold, "**"),
            (Token::RightBracket, "]"),
            (Token::InputEnd, ""),
        ],
    );

    assert_eq!(
        Token::extract_all("[*https://example.com Label]")[1].token,
        Token::LeftBracketStar,
    );
}

#[test]
fn extracted_token_size_and_span_helpers() {
    assert_eq!(std::mem::size_of::<ExtractedToken>(), 9);
    let mut token = ExtractedToken::new(Token::Identifier, "abc", 2..5);
    token.set_span(10..13);
    assert_eq!(token.span(), 10..13);
    token.shift_span(5);
    assert_eq!(token.span(), 15..18);
}

#[test]
#[should_panic]
fn extracted_token_new_rejects_inverted_span() {
    let _ =
        ExtractedToken::new(Token::Identifier, "", std::ops::Range { start: 5, end: 4 });
}

#[test]
#[should_panic]
fn extracted_token_set_span_rejects_inverted_span() {
    let mut token = ExtractedToken::new(Token::Identifier, "a", 0..1);
    token.set_span(std::ops::Range { start: 5, end: 4 });
}

#[test]
#[should_panic(expected = "token span exceeds 4 GiB")]
fn extracted_token_shift_span_rejects_overflow() {
    let mut token = ExtractedToken::new(Token::Identifier, "a", 1..2);
    token.shift_span(usize::MAX);
}
