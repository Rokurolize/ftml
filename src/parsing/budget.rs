/*
 * parsing/budget.rs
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
use crate::work::{self, Exhaustion};

pub(crate) fn check() -> Result<(), Exhaustion> {
    match work::exhaustion() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub(super) fn prepare_rewrite(tokens: &Tokenization<'_>) -> bool {
    work::record_work(tokens.full_text().len());
    if work::exhaustion().is_none() {
        tokens.prepare();
    }
    work::exhaustion().is_none()
}

pub(crate) fn admit<T>(
    source: &str,
    settings: &WikitextSettings,
    f: impl FnOnce() -> Result<T, Exhaustion>,
) -> Result<T, Exhaustion> {
    admit_units(source.len(), settings, f)
}

pub(crate) fn admit_units<T>(
    units: usize,
    settings: &WikitextSettings,
    f: impl FnOnce() -> Result<T, Exhaustion>,
) -> Result<T, Exhaustion> {
    let bytes = settings
        .max_parse_bytes
        .unwrap_or(usize::MAX)
        .min(u32::MAX as usize);
    work::with_limits(Some(bytes), settings.max_work_units, || {
        work::observe_input(units);
        check()?;
        work::record_work(units);
        check()?;
        f()
    })?
}

pub(super) fn run<'t>(
    source: &'t str,
    settings: &WikitextSettings,
    f: impl FnOnce() -> Result<ParseOutcome<SyntaxTree<'t>>, Exhaustion>,
) -> ParseOutcome<SyntaxTree<'t>> {
    admit(source, settings, f).unwrap_or_else(|error| {
        let code_blocks = crate::code::scan_code_blocks(source)
            .unwrap_or_default()
            .into_iter()
            .map(|block| CodeBlock {
                contents: block.contents,
                language: block.language.map(Cow::Borrowed),
                name: block.name.map(Cow::Owned),
                ..CodeBlock::default()
            })
            .collect();
        ParseOutcome::new(
            SyntaxTree {
                elements: vec![Element::LiteralText(Cow::Borrowed(source))],
                code_blocks,
                wikitext_len: source.len(),
                ..SyntaxTree::default()
            },
            [ParseError::budget(error)],
        )
    })
}

pub(super) fn rejected_internal<'r, 't>(
    error: Exhaustion,
) -> UnstructuredParseResult<'r, 't> {
    UnstructuredParseResult {
        result: Err(ParseError::budget(error)),
        html_blocks: Vec::new(),
        code_blocks: Vec::new(),
        table_of_contents_depths: Vec::new(),
        toc_label_elements: Vec::new(),
        footnotes: Vec::new(),
        has_footnote_block: false,
        bibliographies: BibliographyList::new(),
        wikidot_row_suffix: false,
    }
}

/// Admit original source before preprocessing, then parse under the same limits.
pub fn preprocess_and_parse<'t>(
    source: &'t str,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
) -> ParseOutcome<SyntaxTree<'t>> {
    preprocess_and_parse_with_user_info(source, page_info, settings, &SHARED_HANDLE)
}

/// Like [`preprocess_and_parse`], using a caller-provided user resolver.
pub fn preprocess_and_parse_with_user_info<'t>(
    source: &'t str,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> ParseOutcome<SyntaxTree<'t>> {
    preprocess_and_parse_with_processed(source, page_info, settings, user_info).0
}

pub(crate) fn preprocess_and_parse_with_processed<'t>(
    source: &'t str,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'static>>, String) {
    let outcome = admit(source, settings, || {
        let mut text = source.to_owned();
        crate::preprocess_for_layout_with_html_blocks(
            &mut text,
            settings.layout,
            settings.enable_html_blocks,
        );
        check()?;
        let tokens = crate::tokenize(&text);
        prepare_rewrite(&tokens);
        check()?;
        let (tree, errors) =
            parse_owned_admitted(tokens, page_info, settings, user_info).into();
        check()?;
        Ok((ParseOutcome::new(tree.to_owned(), errors), text))
    });
    match outcome {
        Ok(pair) => pair,
        Err(error) => (
            ParseOutcome::new(
                SyntaxTree {
                    elements: vec![Element::LiteralText(Cow::Owned(source.to_owned()))],
                    wikitext_len: source.len(),
                    ..SyntaxTree::default()
                },
                [ParseError::budget(error)],
            ),
            String::new(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Layout;
    use crate::settings::WikitextMode;
    use crate::tokenize;

    fn settings() -> WikitextSettings {
        WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
    }

    fn rejected(
        result: &ParseOutcome<SyntaxTree<'_>>,
        input: &str,
        kind: ParseErrorKind,
    ) {
        assert_eq!(result.errors().len(), 1);
        let error = &result.errors()[0];
        assert_eq!(error.kind(), kind);
        assert!(error.kind().is_budget_failure());
        assert!(error.kind().must_close_hidden_body_through_end_of_input());
        assert_eq!(error.token(), Token::InputStart);
        assert_eq!(error.span(), 0..0);
        assert_eq!(
            error
                .to_utf16_indices(&crate::Utf16IndexMap::new(input))
                .span(),
            0..0
        );
        let tree = result.value();
        assert_eq!(tree.wikitext_len, input.len());
        assert_eq!(tree.elements, [Element::LiteralText(Cow::Borrowed(input))]);
        assert!(tree.html_blocks.is_empty());
        assert!(tree.table_of_contents.is_empty());
        assert!(tree.footnotes.is_empty());
        assert!(tree.bibliographies.is_empty());
    }

    #[test]
    fn admission_precedes_lexing_and_preserves_only_complete_metadata() {
        let page = PageInfo::dummy();
        let mut settings = settings();
        let source = "中文😀<script>\r\n[[html]]<b>active</b>[[/html]]\r\n[[code type='Rust' name='Test File']]\r\n木\r\n[[/code]]";
        let tokens = tokenize(source);
        settings.max_parse_bytes = Some(source.len() - 1);
        work::reset_work();
        let outcome = parse(&tokens, &page, &settings);
        assert_eq!(work::work_units(), 0);
        rejected(&outcome, source, ParseErrorKind::InputTooLarge);
        let code = &outcome.value().code_blocks[0];
        assert_eq!(code.contents, "木");
        assert_eq!(code.name.as_deref(), Some("test-file"));
        assert_eq!(code.language.as_deref(), Some("Rust"));
        #[cfg(feature = "html")]
        {
            use crate::render::{Render, html::HtmlRender};
            let html = HtmlRender.render(outcome.value(), &page, &settings);
            assert!(html.body.contains("&lt;script&gt;"), "{}", html.body);
            assert!(!html.body.contains("<b>"));
        }
        let malformed = format!("{source}\n[[code]]");
        let result = parse_owned(tokenize(&malformed), &page, &settings);
        assert!(result.value().code_blocks.is_empty());
        let result = parse_internal(&page, &settings, &tokens);
        assert_eq!(
            result.result.unwrap_err().kind(),
            ParseErrorKind::InputTooLarge
        );
        settings.max_parse_bytes = Some(source.len());
        assert!(parse(&tokens, &page, &settings).errors().is_empty());
        assert!(parse_internal(&page, &settings, &tokens).result.is_ok());
    }

    #[test]
    fn exact_work_includes_lexing_and_same_length_dense_input_costs_more() {
        let page = PageInfo::dummy();
        let mut settings = settings();
        let plain = " ".repeat(256);
        let dense = "x ".repeat(128);
        settings.max_work_units = Some(u64::MAX);
        work::reset_work();
        let tokens = tokenize(&plain);
        let expected = parse(&tokens, &page, &settings);
        assert!(expected.errors().is_empty());
        let cost = work::work_units() as u64;
        settings.max_work_units = Some(cost - 1);
        rejected(
            &parse(&tokens, &page, &settings),
            &plain,
            ParseErrorKind::WorkBudgetExceeded,
        );
        settings.max_work_units = Some(cost);
        assert_eq!(parse(&tokens, &page, &settings), expected);
        assert_eq!(parse_owned(tokenize(&plain), &page, &settings), expected);
        let dense_tokens = tokenize(&dense);
        rejected(
            &parse(&dense_tokens, &page, &settings),
            &dense,
            ParseErrorKind::WorkBudgetExceeded,
        );
        settings.max_work_units = Some(100_000);
        assert_eq!(
            parse(&dense_tokens, &page, &settings),
            parse_owned(tokenize(&dense), &page, &settings)
        );
    }

    #[test]
    fn original_text_survives_preprocessing_and_iftags_failure() {
        let page = PageInfo::dummy();
        let mut settings = settings();
        let source = "[[iftags +missing]]<script>[[/iftags]]\r\n**木**";
        settings.max_parse_bytes = Some(source.len() - 1);
        rejected(
            &preprocess_and_parse(source, &page, &settings),
            source,
            ParseErrorKind::InputTooLarge,
        );
        settings.max_parse_bytes = None;
        settings.max_work_units = Some(u64::MAX);
        work::reset_work();
        let expected = preprocess_and_parse(source, &page, &settings);
        assert!(expected.errors().is_empty());
        let cost = work::work_units() as u64;
        settings.max_work_units = Some(cost - 1);
        rejected(
            &preprocess_and_parse(source, &page, &settings),
            source,
            ParseErrorKind::WorkBudgetExceeded,
        );
        settings.max_work_units = Some(cost);
        assert_eq!(preprocess_and_parse(source, &page, &settings), expected);
    }

    #[test]
    fn depth_retry_spends_the_first_attempt_allowance() {
        let page = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let source = format!("{}leaf{}", "[[div]]".repeat(180), "[[/div]]".repeat(180));
        for owned in [false, true] {
            let run = |settings: &WikitextSettings| {
                let tokens = tokenize(&source);
                if owned {
                    parse_owned(tokens, &page, settings)
                } else {
                    parse(&tokens, &page, settings)
                }
            };
            settings.max_work_units = Some(u64::MAX);
            work::reset_work();
            let expected = run(&settings);
            assert!(expected.errors().is_empty());
            let cost = work::work_units() as u64;
            settings.max_work_units = Some(cost - 1);
            rejected(&run(&settings), &source, ParseErrorKind::WorkBudgetExceeded);
            settings.max_work_units = Some(cost);
            assert_eq!(run(&settings), expected);
        }
    }

    #[test]
    fn exhaustion_stays_fatal_at_every_stage() {
        let page = PageInfo::dummy();
        let mut settings = settings();
        for source in [
            "[[div]]**abc** [[span]]xyz[[/span]][[/div]]",
            "[[iftags +tale]]日本語[[/iftags]]",
            "[[iftags +a]][[iftags +b]]木[[/iftags]][[/iftags]]",
            "[http://example.com[[footnoteblock]] label]",
        ] {
            settings.max_work_units = Some(u64::MAX);
            work::reset_work();
            let _ = parse_owned(tokenize(source), &page, &settings);
            let cost = work::work_units() as u64;
            for limit in 0..cost {
                settings.max_work_units = Some(limit);
                rejected(
                    &parse_owned(tokenize(source), &page, &settings),
                    source,
                    ParseErrorKind::WorkBudgetExceeded,
                );
                rejected(
                    &parse(&tokenize(source), &page, &settings),
                    source,
                    ParseErrorKind::WorkBudgetExceeded,
                );
            }
        }
    }

    #[test]
    fn fallback_and_nested_parses_inherit_remaining_work() {
        let page = PageInfo::dummy();
        let settings = settings();
        let source = "nested **body**";
        let tokens = tokenize(source);
        work::reset_work();
        assert!(parse(&tokens, &page, &settings).errors().is_empty());
        let cost = work::work_units() as u64;
        let outer = work::with_limits(None, Some(cost), || {
            work::record_work(1);
            let nested = crate::tree::run_on_bounded_tree_stack("nested-parse", || {
                parse(&tokens, &page, &settings)
            });
            rejected(&nested, source, ParseErrorKind::WorkBudgetExceeded);
        });
        assert_eq!(outer, Err(Exhaustion::WorkBudgetExceeded));
        for owned in [false, true] {
            let result = work::with_limits(None, Some(1), || {
                work::record_work(1);
                if owned {
                    finish_owned_worker_or_fallback(
                        Err(std::io::Error::other("simulated")),
                        &std::sync::Mutex::new(Some(tokens.clone())),
                        &page,
                        &settings,
                        &SHARED_HANDLE,
                    )
                } else {
                    finish_worker_or_fallback(
                        Err(std::io::Error::other("simulated")),
                        &tokens,
                        &page,
                        &settings,
                        &SHARED_HANDLE,
                    )
                }
            });
            assert_eq!(result, Err(Exhaustion::WorkBudgetExceeded));
        }
        assert!(parse(&tokens, &page, &settings).errors().is_empty());
    }

    #[test]
    fn exhausted_preprocessing_does_not_start_another_stage() {
        let page = PageInfo::dummy();
        let mut settings = settings();
        let source = "前\u{fffd} [[#if 1 | yes | no]] [!--hidden--] [[code]] ``後''";
        settings.max_work_units = Some(u64::MAX);
        work::reset_work();
        let mut text = source.to_owned();
        work::with_limits(None, Some(u64::MAX), || {
            crate::preprocess_for_layout(&mut text, settings.layout)
        })
        .unwrap();
        let work = work::work_units() as u64;
        for units in 0..work {
            settings.max_work_units = Some(source.len() as u64 + units);
            rejected(
                &preprocess_and_parse(source, &page, &settings),
                source,
                ParseErrorKind::WorkBudgetExceeded,
            );
        }
    }

    #[test]
    fn preprocess_admission_blocks_rewrites_before_text_is_touched() {
        fn rewrite(
            text: &mut String,
            settings: &WikitextSettings,
        ) -> Result<(), Exhaustion> {
            crate::preprocess_for_layout_with_html_blocks(
                text,
                settings.layout,
                settings.enable_html_blocks,
            );
            check()
        }
        let source = "[!-- hidden --] 前\r\n";
        let mut text = source.to_owned();
        let mut settings = settings();
        settings.max_parse_bytes = Some(source.len() - 1);
        assert_eq!(
            admit_units(text.len(), &settings, || rewrite(&mut text, &settings)),
            Err(Exhaustion::InputTooLarge)
        );
        assert_eq!(text, source);
        settings.max_parse_bytes = None;
        settings.max_work_units = Some(source.len() as u64 - 1);
        assert_eq!(
            admit_units(text.len(), &settings, || rewrite(&mut text, &settings)),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(text, source);
        settings.max_work_units = Some(u64::MAX);
        assert_eq!(
            admit_units(text.len(), &settings, || rewrite(&mut text, &settings)),
            Ok(())
        );
        assert_ne!(text, source);
    }

    #[test]
    fn token_access_before_parse_retains_lexing_cost() {
        let source = "語👁";
        let tokens = tokenize(source);
        let expected: Vec<ExtractedToken> = tokenize(source).into();
        assert_eq!(tokens.tokens(), expected);
        let cached: Vec<ExtractedToken> = tokens.clone().into();
        assert_eq!(cached, expected);
        let mut settings = settings();
        settings.max_work_units = Some(source.len() as u64);
        rejected(
            &parse_owned(tokens, &PageInfo::dummy(), &settings),
            source,
            ParseErrorKind::WorkBudgetExceeded,
        );
    }

    #[test]
    fn nested_literal_comment_elision_respects_the_work_budget() {
        let page = PageInfo::dummy();
        let mut settings = settings();
        let literal = format!("[[div]]\n[[div]]{}[!--", "x".repeat(16_384));
        settings.max_work_units = Some(u64::MAX);
        work::reset_work();
        let _ = parse_owned(tokenize(&literal), &page, &settings);
        let cost = work::work_units() as u64;
        assert!(cost > literal.len() as u64);
        for limit in [literal.len() as u64, cost - 1] {
            settings.max_work_units = Some(limit);
            rejected(
                &parse(&tokenize(&literal), &page, &settings),
                &literal,
                ParseErrorKind::WorkBudgetExceeded,
            );
            rejected(
                &parse_owned(tokenize(&literal), &page, &settings),
                &literal,
                ParseErrorKind::WorkBudgetExceeded,
            );
        }
        settings.max_work_units = Some(cost);
        let expected = parse_owned(tokenize(&literal), &page, &settings);
        assert_eq!(parse(&tokenize(&literal), &page, &settings), expected);
    }

    #[test]
    fn cancelled_lexing_is_not_cached_and_retries_with_fresh_budget() {
        let source = "x y";
        let page = PageInfo::dummy();
        let mut settings = settings();
        settings.max_work_units = None;

        let tokens = tokenize(source);
        assert_eq!(
            work::with_limits(None, Some(0), || {
                let _ = tokens.tokens();
                crate::work::exhaustion()
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert!(parse_internal(&page, &settings, &tokens).result.is_ok());
        assert_eq!(tokens.tokens().len(), 5);

        let tokens = tokenize(source);
        assert_eq!(
            work::with_limits(None, Some(4), || {
                let _ = tokens.tokens();
                crate::work::exhaustion()
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert!(parse_internal(&page, &settings, &tokens).result.is_ok());
        assert_eq!(tokens.tokens().len(), 5);
    }

    #[test]
    fn direct_token_access_cancels_lexing_under_an_active_budget() {
        let source = "x".repeat(32_768);
        assert_eq!(
            work::with_limits(None, Some(1), || {
                work::record_work(1);
                assert!(tokenize(&source).tokens().is_empty());
                crate::work::exhaustion()
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(
            work::with_limits(None, Some(1), || {
                work::record_work(1);
                let tokens: Vec<ExtractedToken> = tokenize(&source).into();
                assert!(tokens.is_empty());
                crate::work::exhaustion()
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
    }

    #[test]
    fn decomposed_preprocess_and_parse_converts_spans_against_preprocessed_text() {
        let source = "``木'' [[code]]";
        let page = PageInfo::dummy();
        let mut settings = settings();
        settings.max_work_units = Some(u64::MAX);
        let (outcome, processed) =
            preprocess_and_parse_with_processed(source, &page, &settings, &SHARED_HANDLE);
        assert!(processed.len() > source.len());
        let (_, errors) = outcome.into();
        assert!(!errors.is_empty());
        let processed_map = crate::Utf16IndexMap::new(&processed);
        for error in &errors {
            let converted = error.to_utf16_indices(&processed_map);
            assert!(converted.span().start <= converted.span().end);
        }
        assert!(
            std::panic::catch_unwind(|| {
                let original_map = crate::Utf16IndexMap::new(source);
                errors
                    .iter()
                    .for_each(|error| _ = error.to_utf16_indices(&original_map));
            })
            .is_err()
        );
    }

    #[test]
    fn cached_literals_and_typography_do_not_change_request_cost() {
        let source = "``日本語''\n[[math]]\nx + y\n[[/math]]";
        let page = PageInfo::dummy();
        let mut settings = settings();
        settings.max_work_units = Some(u64::MAX);
        let measure = || {
            work::reset_work();
            let result = preprocess_and_parse(source, &page, &settings);
            (result, work::work_units())
        };
        let cold = measure();
        assert!(cold.0.errors().is_empty());
        assert_eq!(cold, measure());
    }

    #[test]
    fn legacy_and_explicit_settings_round_trip() {
        let forum = WikitextSettings::from_mode(WikitextMode::ForumPost, Layout::Wikidot);
        assert_eq!((forum.max_parse_bytes, forum.max_work_units), (None, None));
        let mut settings = settings();
        let mut json = serde_json::to_value(&settings).unwrap();
        assert!(json.get("max-work-units").is_none());
        assert_eq!(
            serde_json::from_value::<WikitextSettings>(json.clone()).unwrap(),
            settings
        );
        json["max_parse_bytes"] = 5.into();
        json["max_work_units"] = 17.into();
        settings.max_parse_bytes = Some(5);
        settings.max_work_units = Some(17);
        assert_eq!(
            serde_json::from_value::<WikitextSettings>(json).unwrap(),
            settings
        );
        let encoded = serde_json::to_value(&settings).unwrap();
        assert_eq!(encoded["max-parse-bytes"], 5);
        assert_eq!(encoded["max-work-units"], 17);
    }
}
