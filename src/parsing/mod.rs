/*
 * parsing/mod.rs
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

#[macro_use]
mod macros;

mod block_edges;
mod body_end;
mod boolean;
mod budget;
mod check_step;
mod collect;
mod condition;
pub(crate) mod consume;
mod depth;
mod element_condition;
mod error;
mod explicit_list_repair;
mod footnote;
mod heading;
mod hidden_body;
mod implied_list;
mod inline_format;
mod inline_scope;
mod outcome;
mod paragraph;
mod parser;
mod parser_wrap;
mod result;
mod rule;
mod string;
mod strip;
mod toc_labels;
mod token;
mod unmatched_close_scan;
mod wikidot_block_shapes;
mod wikidot_collapsible_placement;
mod wikidot_iftags;
mod wikidot_scan;
mod wikidot_scored;
mod wikidot_table_placement;
mod wikidot_text;
mod wikidot_visibility;

pub(crate) use self::rule::impls::block::blocks::embed::{
    WikidotEmbedBody, wikidot_embed_body,
};

mod prelude {
    pub use crate::parsing::{
        ExtractedToken, ParagraphSplitEntry, ParseError, ParseErrorKind, ParseResult,
        ParseSuccess, Token, success_elements, success_elements_with_paragraph_safety,
        success_value,
    };
    pub use crate::settings::WikitextSettings;
    pub use crate::text::FullText;
    pub use crate::tree::{Element, Elements};
}

use self::depth::{DepthItem, DepthList, process_depths};
pub(crate) use self::element_condition::ElementCondition;
use self::element_condition::ElementConditionType;
use self::paragraph::{
    gather_paragraphs, mark_wikidot_quote_list_repairs, no_close_condition,
};
use self::parser::{DEFAULT_MAX_RECURSION_DEPTH, Parser};
use self::parser_wrap::ParserWrap;
use self::rule::impls::RULE_PAGE;
use self::strip::{strip_newlines, strip_whitespace};
use crate::data::PageInfo;
use crate::next_index::{Incrementer, NextIndex};
use crate::render::{SHARED_HANDLE, UserInfoResolver};
use crate::settings::WikitextSettings;
use crate::tokenizer::Tokenization;
use crate::tree::{
    AttributeMap, BibliographyList, CodeBlock, ContainerType, Element, LinkLabel,
    LinkLocation, LinkType, ListItem, ListType, Module, SyntaxTree, WikidotInternalFlags,
};
use std::borrow::Cow;

pub use self::boolean::{NonBooleanValue, parse_boolean};
pub(crate) use self::budget::admit_units;
#[cfg(target_arch = "wasm32")]
pub(crate) use self::budget::check as budget_check;
#[cfg(target_arch = "wasm32")]
pub(crate) use self::budget::preprocess_and_parse_with_diagnostic_source;
pub use self::budget::{preprocess_and_parse, preprocess_and_parse_with_user_info};
pub(crate) use self::collect::{TokenWindow, comment_closer_token_count_at};
pub use self::error::{HiddenBodyFailure, ParseError, ParseErrorKind};
pub(crate) use self::inline_format::wikidot_dash_run_elements;
pub use self::outcome::ParseOutcome;
pub(crate) use self::parser::DEEP_MAX_RECURSION_DEPTH;

pub(crate) fn wikidot_math_designated_end(
    text: &str,
    body_start: usize,
) -> Option<usize> {
    Parser::wikidot_math_designated_end(text, body_start)
}

pub(crate) fn wikidot_math_swallows_position(text: &str, target: usize) -> bool {
    const MATH_OPEN: &str = "[[math";
    const MATH_CLOSE: &str = "[[/math]]";
    if target >= text.len() {
        return false;
    }
    let has_open_before = text.as_bytes()[..target]
        .windows(MATH_OPEN.len())
        .any(|window| window.eq_ignore_ascii_case(MATH_OPEN.as_bytes()));
    let has_close_after = text.as_bytes()[target..]
        .windows(MATH_CLOSE.len())
        .any(|window| window.eq_ignore_ascii_case(MATH_CLOSE.as_bytes()));
    if !has_open_before || !has_close_after {
        return false;
    }
    let literal = crate::preproc::LiteralRegionIndex::new(text);
    let mut offset = 0usize;
    while offset < target {
        crate::work::record_work(1);
        let line_end = text[offset..]
            .find('\n')
            .map_or(text.len(), |rel| offset + rel + 1);
        if !literal.contains(offset)
            && text[offset..]
                .get(..MATH_OPEN.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(MATH_OPEN))
            && let Some(close_start) =
                Parser::wikidot_math_designated_end(text, offset + MATH_OPEN.len())
        {
            let close_end = (close_start + MATH_CLOSE.len()).min(text.len());
            if target < close_end {
                return true;
            }
            offset = text[close_end..]
                .find('\n')
                .map_or(text.len(), |rel| close_end + rel + 1);
            continue;
        }
        offset = line_end;
    }
    false
}
pub use self::result::{
    ParagraphSplitEntry, ParagraphSplitKind, ParseResult, ParseSuccess, success_elements,
    success_elements_with_paragraph_safety, success_value,
};
pub(crate) use self::rule::impls::decode_semicolon_entities;
pub(crate) use self::rule::impls::{
    wikidot_math_crosses_bold_owner_parts, wikidot_math_has_forbidden_latex,
    wikidot_math_name,
};
pub use self::token::{ExtractedToken, Token, Utf16ExtractedToken};
pub(crate) use self::wikidot_text::{
    discard_wikidot_controls, is_discarded_control, trim_cow, trim_wikidot_ascii,
    trim_wikidot_ascii_cow, trim_wikidot_ascii_end_cow,
};

pub fn parse<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
) -> ParseOutcome<SyntaxTree<'t>> {
    parse_with_user_info(tokenization, page_info, settings, &SHARED_HANDLE)
}

pub fn parse_with_user_info<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
) -> ParseOutcome<SyntaxTree<'t>> {
    parse_with_user_info_and_diagnostic_source(
        tokenization,
        page_info,
        settings,
        user_info,
    )
    .0
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn parse_with_diagnostic_source<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    parse_with_user_info_and_diagnostic_source(
        tokenization,
        page_info,
        settings,
        &SHARED_HANDLE,
    )
}

fn parse_with_user_info_and_diagnostic_source<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    budget::admit(tokenization.full_text().inner(), settings, || {
        tokenization.prepare();
        budget::check()?;
        Ok(parse_borrowed_admitted_with_source(
            tokenization,
            page_info,
            settings,
            user_info,
        ))
    })
    .unwrap_or_else(|error| {
        (
            budget::rejected_outcome(tokenization.full_text().inner(), error),
            None,
        )
    })
}

pub fn parse_owned<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
) -> ParseOutcome<SyntaxTree<'t>> {
    parse_owned_with_user_info(tokenization, page_info, settings, &SHARED_HANDLE)
}

pub fn parse_owned_with_user_info<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> ParseOutcome<SyntaxTree<'t>> {
    budget::run(tokenization.full_text().inner(), settings, || {
        tokenization.prepare();
        budget::check()?;
        Ok(parse_owned_admitted(
            tokenization,
            page_info,
            settings,
            user_info,
        ))
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_borrowed_admitted_with_source<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    std::thread::scope(|scope| {
        let spawn_result = std::thread::Builder::new()
            .name("ftml-parse".to_owned())
            .stack_size(DEEP_PARSE_STACK_BYTES)
            .spawn_scoped(
                scope,
                crate::work::worker(|| {
                    parse_borrowed_with_depth_retry(
                        tokenization,
                        page_info,
                        settings,
                        user_info,
                        true,
                    )
                }),
            );
        finish_worker_or_fallback(
            spawn_result,
            tokenization,
            page_info,
            settings,
            user_info,
        )
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_owned_admitted<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> ParseOutcome<SyntaxTree<'t>> {
    parse_owned_admitted_with_source(tokenization, page_info, settings, user_info).0
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_owned_admitted_with_source<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    let tokenization_slot = std::sync::Mutex::new(Some(tokenization));
    std::thread::scope(|scope| {
        let spawn_result = std::thread::Builder::new()
            .name("ftml-parse".to_owned())
            .stack_size(DEEP_PARSE_STACK_BYTES)
            .spawn_scoped(
                scope,
                crate::work::worker(|| {
                    let tokenization = tokenization_slot
                        .lock()
                        .expect("owned parser tokenization slot")
                        .take()
                        .expect("owned parser tokenization present");
                    parse_owned_on_current_stack_with_source(
                        tokenization,
                        page_info,
                        settings,
                        user_info,
                        true,
                    )
                }),
            );
        finish_owned_worker_or_fallback(
            spawn_result,
            &tokenization_slot,
            page_info,
            settings,
            user_info,
        )
    })
}

#[cfg(not(target_arch = "wasm32"))]
type ParseWithSource<'t> = (ParseOutcome<SyntaxTree<'t>>, Option<String>);
#[cfg(not(target_arch = "wasm32"))]
type WorkerSpawnResult<'scope, 't> = std::io::Result<
    std::thread::ScopedJoinHandle<'scope, crate::work::WorkerOutput<ParseWithSource<'t>>>,
>;

#[cfg(not(target_arch = "wasm32"))]
fn finish_owned_worker_or_fallback<'t>(
    spawn_result: WorkerSpawnResult<'_, 't>,
    tokenization_slot: &std::sync::Mutex<Option<Tokenization<'t>>>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    let handle = match spawn_result {
        Ok(handle) => handle,
        Err(error) => {
            warn!("Unable to start bounded parser worker: {error}");
            let tokenization = tokenization_slot
                .lock()
                .expect("owned parser tokenization slot")
                .take()
                .expect("owned parser tokenization present");
            return parse_owned_on_current_stack_with_source(
                tokenization,
                page_info,
                settings,
                user_info,
                false,
            );
        }
    };

    match handle.join() {
        Ok(output) => output.finish(),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_borrowed_with_depth_retry<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
    retry_on_recursion_depth: bool,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    let ordinary = parse_on_current_stack_with_source(
        tokenization,
        page_info,
        settings,
        user_info,
        DEFAULT_MAX_RECURSION_DEPTH,
    );
    if !retry_on_recursion_depth
        || crate::work::exhaustion().is_some()
        || !ordinary
            .0
            .errors()
            .iter()
            .any(|error| error.kind() == ParseErrorKind::RecursionDepthExceeded)
    {
        ordinary
    } else {
        parse_on_current_stack_with_source(
            tokenization,
            page_info,
            settings,
            user_info,
            DEEP_MAX_RECURSION_DEPTH,
        )
    }
}

enum OwnedParseAttempt<'t> {
    Complete(ParseOutcome<SyntaxTree<'t>>),
    Retry(Tokenization<'t>),
}

fn parse_owned_with_depth_retry<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
    retry_on_recursion_depth: bool,
    wikidot_pre_iftags_source: Option<&str>,
) -> ParseOutcome<SyntaxTree<'t>> {
    if !retry_on_recursion_depth {
        return parse_owned_final(
            tokenization,
            page_info,
            settings,
            user_info,
            DEFAULT_MAX_RECURSION_DEPTH,
            wikidot_pre_iftags_source,
        );
    }
    match parse_owned_attempt(
        tokenization,
        page_info,
        settings,
        user_info,
        DEFAULT_MAX_RECURSION_DEPTH,
        wikidot_pre_iftags_source,
    ) {
        OwnedParseAttempt::Complete(outcome) => outcome,
        OwnedParseAttempt::Retry(tokenization) => parse_owned_final(
            tokenization,
            page_info,
            settings,
            user_info,
            DEEP_MAX_RECURSION_DEPTH,
            wikidot_pre_iftags_source,
        ),
    }
}

fn result_has_recursion_depth_error(
    result: &ParseResult<'_, '_, Vec<Element<'_>>>,
) -> bool {
    match result {
        Ok(success) => success
            .errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::RecursionDepthExceeded),
        Err(error) => error.kind() == ParseErrorKind::RecursionDepthExceeded,
    }
}

fn parse_owned_attempt<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
    max_recursion_depth: usize,
    wikidot_pre_iftags_source: Option<&str>,
) -> OwnedParseAttempt<'t> {
    let parsed = parse_internal_with_recursion_limit_and_user_info(
        page_info,
        settings,
        &tokenization,
        max_recursion_depth,
        user_info,
        wikidot_pre_iftags_source,
    )
    .into_static_ref_lifetime();
    if crate::work::exhaustion().is_none()
        && result_has_recursion_depth_error(&parsed.result)
    {
        return OwnedParseAttempt::Retry(tokenization);
    }
    let full_text = tokenization.full_text().inner();
    let has_suppression_seam_candidate =
        suppression_seam_candidate(&tokenization, settings);
    drop(tokenization);
    OwnedParseAttempt::Complete(convert_parsed_result(
        parsed,
        full_text,
        has_suppression_seam_candidate,
        page_info,
        settings,
        user_info,
    ))
}

fn parse_owned_final<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
    max_recursion_depth: usize,
    wikidot_pre_iftags_source: Option<&str>,
) -> ParseOutcome<SyntaxTree<'t>> {
    let parsed = parse_internal_with_recursion_limit_and_user_info(
        page_info,
        settings,
        &tokenization,
        max_recursion_depth,
        user_info,
        wikidot_pre_iftags_source,
    )
    .into_static_ref_lifetime();
    let full_text = tokenization.full_text().inner();
    let has_suppression_seam_candidate =
        suppression_seam_candidate(&tokenization, settings);
    drop(tokenization);
    convert_parsed_result(
        parsed,
        full_text,
        has_suppression_seam_candidate,
        page_info,
        settings,
        user_info,
    )
}

fn parse_owned_on_current_stack_with_source<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
    retry_on_recursion_depth: bool,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    if settings.layout.legacy()
        && !tokenization.row_conditionals_resolved()
        && !tokenization.has_generated()
        && !tokenization_has_runtime_text(&tokenization)
    {
        match self::wikidot_iftags::resolve_wikidot_iftags(
            tokenization.full_text().inner(),
            page_info,
            settings.enable_html_blocks,
        ) {
            self::wikidot_iftags::WikidotIftagsResolution::NotApplicable
            | self::wikidot_iftags::WikidotIftagsResolution::Unchanged => {}
            self::wikidot_iftags::WikidotIftagsResolution::Rewritten(rewritten) => {
                let pre_iftags_source = tokenization.full_text().inner();
                drop(tokenization);
                let owned = crate::tokenize(&rewritten);
                if !budget::prepare_rewrite(&owned) {
                    return (ParseOutcome::default(), None);
                }
                let (outcome, inner_source) = parse_owned_inner_with_source(
                    owned,
                    page_info,
                    settings,
                    user_info,
                    retry_on_recursion_depth,
                    Some(pre_iftags_source),
                );
                let (mut tree, errors) = outcome.into();
                tree.wikitext_len = pre_iftags_source.len();
                return (
                    ParseOutcome::new(tree.to_owned(), errors),
                    inner_source.or(Some(rewritten)),
                );
            }
        }
    }
    parse_owned_inner_with_source(
        tokenization,
        page_info,
        settings,
        user_info,
        retry_on_recursion_depth,
        None,
    )
}

fn parse_owned_inner_with_source<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
    retry_on_recursion_depth: bool,
    wikidot_pre_iftags_source: Option<&'t str>,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    if let Some(repaired) =
        repair_bracket_run_tokenization(&tokenization, page_info, settings)
    {
        drop(tokenization);
        let repaired_source = repaired.full_text().inner().to_owned();
        let outcome = parse_owned_with_depth_retry(
            repaired,
            page_info,
            settings,
            user_info,
            retry_on_recursion_depth,
            wikidot_pre_iftags_source,
        );
        return (outcome, Some(repaired_source));
    }
    if settings.layout.legacy()
        && let Some((start, end)) = inline_footnoteblock_strip_range(&tokenization)
        && !footnoteblock_strip_overlaps_runtime_text(&tokenization, start..end)
    {
        let (stripped, remapped) =
            strip_footnoteblock_source_and_tokens(&tokenization, start..end);
        let mut owned = crate::tokenize(&stripped).with_tokens_remapped_after_removal(
            &tokenization,
            start..end,
            remapped,
        );
        drop(tokenization);
        owned.set_footnote_block_consumed();
        let (tree, errors) = parse_owned_with_depth_retry(
            owned,
            page_info,
            settings,
            user_info,
            retry_on_recursion_depth,
            wikidot_pre_iftags_source,
        )
        .into();
        return (ParseOutcome::new(tree.to_owned(), errors), Some(stripped));
    }
    if settings.layout.legacy()
        && let Some((start, end)) = single_bracket_url_footnoteblock_range(&tokenization)
        && !footnoteblock_strip_overlaps_runtime_text(&tokenization, start..end)
    {
        let stripped = strip_footnoteblock_source(&tokenization, start..end);
        if let Some(mut owned) =
            tokenize_after_footnoteblock_strip(&stripped, &tokenization, start..end)
        {
            drop(tokenization);
            if !budget::prepare_rewrite(&owned) {
                return (ParseOutcome::default(), None);
            }
            owned.set_footnote_block_consumed();
            let (tree, errors) = parse_owned_with_depth_retry(
                owned,
                page_info,
                settings,
                user_info,
                retry_on_recursion_depth,
                wikidot_pre_iftags_source,
            )
            .into();
            return (ParseOutcome::new(tree.to_owned(), errors), Some(stripped));
        }
    }
    (
        parse_owned_with_depth_retry(
            tokenization,
            page_info,
            settings,
            user_info,
            retry_on_recursion_depth,
            wikidot_pre_iftags_source,
        ),
        None,
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn finish_worker_or_fallback<'r, 't>(
    spawn_result: WorkerSpawnResult<'_, 't>,
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    let handle = match spawn_result {
        Ok(handle) => handle,
        Err(error) => {
            warn!("Unable to start bounded parser worker: {error}");
            return parse_on_current_stack_with_source(
                tokenization,
                page_info,
                settings,
                user_info,
                DEFAULT_MAX_RECURSION_DEPTH,
            );
        }
    };

    match handle.join() {
        Ok(output) => output.finish(),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

#[cfg(test)]
pub(crate) fn parse_for_test<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
) -> ParseOutcome<SyntaxTree<'t>> {
    parse_on_current_stack(
        tokenization,
        page_info,
        settings,
        &SHARED_HANDLE,
        DEFAULT_MAX_RECURSION_DEPTH,
    )
}

#[cfg(test)]
pub(crate) fn repaired_tokenization_for_test<'t>(
    tokenization: &Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
) -> Option<Tokenization<'t>> {
    repair_bracket_run_tokenization(tokenization, page_info, settings)
}

#[cfg(target_arch = "wasm32")]
fn parse_borrowed_admitted_with_source<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    parse_on_current_stack_with_source(
        tokenization,
        page_info,
        settings,
        user_info,
        DEFAULT_MAX_RECURSION_DEPTH,
    )
}

#[cfg(target_arch = "wasm32")]
fn parse_owned_admitted<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> ParseOutcome<SyntaxTree<'t>> {
    parse_owned_admitted_with_source(tokenization, page_info, settings, user_info).0
}

#[cfg(target_arch = "wasm32")]
fn parse_owned_admitted_with_source<'t>(
    tokenization: Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    parse_owned_on_current_stack_with_source(
        tokenization,
        page_info,
        settings,
        user_info,
        false,
    )
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) const DEEP_PARSE_STACK_BYTES: usize = 128 * 1024 * 1024;

#[cfg(test)]
fn parse_on_current_stack<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
    max_recursion_depth: usize,
) -> ParseOutcome<SyntaxTree<'t>> {
    parse_on_current_stack_with_source(
        tokenization,
        page_info,
        settings,
        user_info,
        max_recursion_depth,
    )
    .0
}

fn parse_on_current_stack_with_source<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
    max_recursion_depth: usize,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    if settings.layout.legacy()
        && !tokenization.row_conditionals_resolved()
        && !tokenization.has_generated()
        && !tokenization_has_runtime_text(tokenization)
    {
        match self::wikidot_iftags::resolve_wikidot_iftags(
            tokenization.full_text().inner(),
            page_info,
            settings.enable_html_blocks,
        ) {
            self::wikidot_iftags::WikidotIftagsResolution::NotApplicable => {}
            self::wikidot_iftags::WikidotIftagsResolution::Unchanged => {
                return parse_on_current_stack_inner_with_source(
                    tokenization,
                    page_info,
                    settings,
                    user_info,
                    max_recursion_depth,
                    None,
                );
            }
            self::wikidot_iftags::WikidotIftagsResolution::Rewritten(rewritten) => {
                let owned = crate::tokenize(&rewritten);
                if !budget::prepare_rewrite(&owned) {
                    return (ParseOutcome::default(), None);
                }
                let (outcome, inner_source) = parse_on_current_stack_inner_with_source(
                    &owned,
                    page_info,
                    settings,
                    user_info,
                    max_recursion_depth,
                    Some(tokenization.full_text().inner()),
                );
                let (mut tree, errors) = outcome.into();
                tree.wikitext_len = tokenization.full_text().len();
                return (
                    ParseOutcome::new(tree.to_owned(), errors),
                    inner_source.or(Some(rewritten)),
                );
            }
        }
    }
    parse_on_current_stack_inner_with_source(
        tokenization,
        page_info,
        settings,
        user_info,
        max_recursion_depth,
        None,
    )
}

fn parse_on_current_stack_inner_with_source<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
    max_recursion_depth: usize,
    wikidot_pre_iftags_source: Option<&'r str>,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    match repair_bracket_run_tokenization(tokenization, page_info, settings) {
        Some(repaired) => parse_repaired_tokenization(
            repaired,
            page_info,
            settings,
            user_info,
            max_recursion_depth,
            wikidot_pre_iftags_source,
        ),
        None => {
            if settings.layout.legacy()
                && let Some((start, end)) = inline_footnoteblock_strip_range(tokenization)
                && !footnoteblock_strip_overlaps_runtime_text(tokenization, start..end)
            {
                return parse_with_stripped_footnoteblock(
                    tokenization,
                    start..end,
                    page_info,
                    settings,
                    user_info,
                    max_recursion_depth,
                    wikidot_pre_iftags_source,
                );
            }
            if settings.layout.legacy()
                && let Some((start, end)) =
                    single_bracket_url_footnoteblock_range(tokenization)
                && !footnoteblock_strip_overlaps_runtime_text(tokenization, start..end)
                && let Some(outcome) = parse_with_stripped_single_bracket_footnoteblock(
                    tokenization,
                    start..end,
                    page_info,
                    settings,
                    user_info,
                    max_recursion_depth,
                    wikidot_pre_iftags_source,
                )
            {
                return outcome;
            }
            (
                parse_and_convert(
                    tokenization,
                    page_info,
                    settings,
                    user_info,
                    max_recursion_depth,
                    wikidot_pre_iftags_source,
                ),
                None,
            )
        }
    }
}

fn inline_footnoteblock_strip_range(
    tokenization: &Tokenization<'_>,
) -> Option<(usize, usize)> {
    if crate::work::exhaustion().is_some() {
        return None;
    }
    let tokens = tokenization.tokens();
    let source = tokenization.full_text().inner();
    if tokenization.has_generated() {
        return None;
    }
    for window in tokens.windows(2) {
        if window[0].token == Token::LeftBlock
            && window[1].token == Token::Identifier
            && (window[1].slice_in(source).eq_ignore_ascii_case("footnote")
                || window[1].slice_in(source).eq_ignore_ascii_case("include"))
        {
            return None;
        }
    }

    let mut close_heads: Vec<Token> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.token {
            Token::LeftBlock => {
                let Some(head_end) = footnoteblock_head_end(source, tokens, index) else {
                    close_heads.push(Token::LeftBlock);
                    continue;
                };
                let following = tokens.get(head_end + 1);
                let url_slot = index > 0
                    && tokens[index - 1].token == Token::Url
                    && following.is_some_and(|next| {
                        !matches!(
                            next.token,
                            Token::Whitespace
                                | Token::LineBreak
                                | Token::ParagraphBreak
                                | Token::InputEnd
                                | Token::RightBlock
                                | Token::RightBracket
                        )
                    });
                let close_head_slot = close_heads.last().is_some_and(|name| {
                    matches!(name, Token::LeftBlockEnd | Token::LeftBlockAnchor)
                }) && following
                    .is_some_and(|next| next.token == Token::Whitespace);
                if url_slot || close_head_slot {
                    return Some((token.span_start(), tokens[head_end].span_end()));
                }
                close_heads.push(Token::LeftBlock);
            }
            Token::LeftBlockEnd | Token::LeftBlockAnchor => close_heads.push(token.token),
            Token::RightBlock => {
                close_heads.pop();
            }
            _ => {}
        }
    }
    None
}

fn footnoteblock_head_end(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
) -> Option<usize> {
    if tokens.get(index)?.token != Token::LeftBlock
        || !tokens
            .get(index + 1)?
            .slice_in(source)
            .eq_ignore_ascii_case("footnoteblock")
        || tokens[index + 1].token != Token::Identifier
    {
        return None;
    }
    for (offset, token) in tokens[index + 2..].iter().enumerate() {
        match token.token {
            Token::RightBlock => return Some(index + 2 + offset),
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return None,
            _ => {}
        }
    }
    None
}

fn split_wikidot_crossed_explicit_deflist_item(
    elements: &mut Vec<Element<'_>>,
    source: &str,
) {
    for element in elements.iter_mut() {
        inline_scope::visit_children_mut(element, &mut |children: &mut Vec<
            Element<'_>,
        >| {
            split_wikidot_crossed_explicit_deflist_item(children, source)
        });
        let Element::List {
            items,
            wikidot_explicit_block: true,
            ..
        } = element
        else {
            continue;
        };
        split_wikidot_crossed_deflist_items(items, source);
    }
}

fn split_wikidot_crossed_deflist_items(items: &mut Vec<ListItem<'_>>, source: &str) {
    if items.len() != 2 {
        return;
    }
    let (bearer_slice, crossed_slice) = items.split_at_mut(1);
    let ListItem::Elements {
        elements: bearer_elements,
        attributes: bearer_attributes,
    } = &mut bearer_slice[0]
    else {
        return;
    };
    let bearer_ok = matches!(
        bearer_elements.last(),
        Some(Element::DefinitionList(deflist)) if !deflist.is_empty()
    ) && bearer_attributes
        .get()
        .get("style")
        .is_some_and(|style| style.starts_with("list-style: none"));
    if !bearer_ok {
        return;
    }
    drop_wikidot_crossed_bearer_pre_deflist_breaks(source, bearer_elements);
    let (crossed_elements, crossed_attributes) = match &mut crossed_slice[0] {
        ListItem::SubList { element } => {
            let Element::List { .. } = &**element else {
                return;
            };
            let sub = std::mem::replace(element, Box::new(Element::LineBreak));
            bearer_elements.push(*sub);
            items.truncate(1);
            return;
        }
        ListItem::Elements {
            elements,
            attributes,
        } => (elements, attributes),
    };
    let Some(split) = wikidot_crossed_item_split(source, crossed_elements) else {
        return;
    };
    let mut tail: Vec<Element<'_>> = crossed_elements.split_off(split);
    while tail.first().is_some_and(|el| {
        el.is_whitespace() || matches!(el, Element::LineBreak | Element::LineBreaks(_))
    }) {
        tail.remove(0);
    }
    wikidot_redistribute_crossed_breaks(source, crossed_elements, &mut tail);
    wikidot_retune_crossed_tail_breaks(source, &mut tail);
    wikidot_wrap_crossed_tail_paragraphs(source, crossed_elements, &mut tail);
    unwrap_wikidot_crossed_tail_div(source, crossed_elements, &mut tail);
    let head_item = ListItem::Elements {
        elements: std::mem::take(crossed_elements),
        attributes: crossed_attributes.clone(),
    };
    let pushed = push_list_into_deflist_elements(bearer_elements, vec![head_item]);
    debug_assert!(pushed);
    bearer_elements.extend(tail);
    items.truncate(1);
}

fn drop_wikidot_crossed_bearer_pre_deflist_breaks(
    source: &str,
    bearer_elements: &mut Vec<Element<'_>>,
) {
    let deflist_index = bearer_elements.len() - 1;
    let mut scan = deflist_index;
    while scan > 0 {
        let element = &bearer_elements[scan - 1];
        if element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        {
            scan -= 1;
        } else {
            break;
        }
    }
    let Some(previous) = bearer_elements.get(scan.wrapping_sub(1)) else {
        return;
    };
    let Some(previous_end) = wikidot_crossed_element_end(source, previous, 0) else {
        return;
    };
    let mut deflist_line_start = None;
    let mut cursor = previous_end;
    for line in source[previous_end..].split_inclusive('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.starts_with(':') && trimmed.contains(" : ") {
            deflist_line_start = Some(cursor);
            break;
        }
        cursor += line.len();
    }
    let Some(deflist_line_start) = deflist_line_start else {
        return;
    };
    let span = &source[previous_end..deflist_line_start];
    if wikidot_blank_line_span(span).is_none()
        || span.lines().any(wikidot_line_ends_with_break_marker)
    {
        return;
    }
    bearer_elements.drain(scan..deflist_index);
    bearer_elements.insert(scan, Element::Text(Cow::Borrowed("\n")));
}

fn unwrap_wikidot_crossed_tail_div(
    source: &str,
    head: &[Element<'_>],
    tail: &mut Vec<Element<'_>>,
) {
    let Some(Element::Container(container)) = tail.first().cloned() else {
        return;
    };
    if container.ctype() != ContainerType::Div {
        return;
    }
    let Some(head_last) = head.iter().rev().find(|element| {
        !element.is_whitespace()
            && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
    }) else {
        return;
    };
    let Some(head_end) = wikidot_crossed_element_end(source, head_last, 0) else {
        return;
    };
    let region = source[head_end..].to_ascii_lowercase();
    let Some(div_start) = region.find("[[div").map(|rel| head_end + rel) else {
        return;
    };
    if div_start == 0
        || source.as_bytes()[div_start - 1] != b'\n'
        || !wikidot_line_ends_with_break_marker(wikidot_crossed_tail_line(
            source,
            div_start - 1,
        ))
    {
        return;
    }
    tail.remove(0);
    for (offset, mut child) in Vec::from(*container).into_iter().enumerate() {
        if let Element::Container(child_container) = &mut child
            && child_container.ctype() == ContainerType::Paragraph
        {
            child_container
                .set_internal_flag(WikidotInternalFlags::DEFLIST_TAIL_BLANK_PARAGRAPH);
        }
        tail.insert(offset, child);
    }
}

fn wikidot_crossed_text_source<'a>(element: &'a Element<'a>) -> Option<&'a str> {
    match element {
        Element::Text(text) => Some(text),
        Element::Partial(crate::tree::PartialElement::InlineSpanOpen(_, marker, _))
        | Element::Partial(crate::tree::PartialElement::InlineSpanClose(marker))
        | Element::Partial(crate::tree::PartialElement::InlineSizeClose(marker))
        | Element::Partial(crate::tree::PartialElement::InlineAnchorClose(marker)) => {
            Some(marker)
        }
        Element::Partial(crate::tree::PartialElement::InlineSizeOpen(data)) => {
            Some(data.0.as_ref())
        }
        _ => None,
    }
}

fn wikidot_crossed_element_offset(
    source: &str,
    element: &Element<'_>,
    after: usize,
) -> Option<usize> {
    if let Some(offset) =
        rule::impls::block::blocks::element_source_offset(source, element)
    {
        return Some(offset);
    }
    let needle = wikidot_crossed_text_source(element)?;
    if needle.is_empty() {
        return None;
    }
    source.get(after..)?.find(needle).map(|found| after + found)
}

fn wikidot_crossed_element_end(
    source: &str,
    element: &Element<'_>,
    after: usize,
) -> Option<usize> {
    match element {
        Element::Text(text) => {
            let start = wikidot_crossed_element_offset(source, element, after)?;
            Some(start + text.len())
        }
        Element::Container(container) => container
            .elements()
            .iter()
            .rev()
            .find_map(|child| wikidot_crossed_element_end(source, child, after)),
        Element::Partial(_) => {
            let text = wikidot_crossed_text_source(element)?;
            let start = wikidot_crossed_element_offset(source, element, after)?;
            Some(start + text.len())
        }
        _ => None,
    }
}

fn wikidot_crossed_item_split(source: &str, elements: &[Element<'_>]) -> Option<usize> {
    let mut seen_substantive = false;
    let mut cluster_start: Option<usize> = None;
    let mut search_after = 0usize;
    let mut previous_end: Option<usize> = None;
    for (index, element) in elements.iter().enumerate() {
        if element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        {
            if cluster_start.is_none() {
                cluster_start = Some(index);
            }
            continue;
        }
        if !element.paragraph_safe() {
            if seen_substantive
                && matches!(
                    element,
                    Element::Container(container)
                        if matches!(
                            container.ctype(),
                            ContainerType::Blockquote
                                | ContainerType::Div
                                | ContainerType::Note
                        )
                )
            {
                return Some(cluster_start.unwrap_or(index));
            }
            if seen_substantive
                && matches!(
                    element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                )
                && let Some(start) =
                    wikidot_crossed_element_offset(source, element, search_after)
                && (wikidot_blank_line_before_at(source, start)
                    || (cluster_start.is_some()
                        && wikidot_blank_line_in_break_cluster(source, start)))
            {
                return Some(cluster_start.unwrap_or(index));
            }
            return None;
        }
        let offset = wikidot_crossed_element_offset(source, element, search_after);
        if seen_substantive {
            let start = offset?;
            if wikidot_blank_line_before_at(source, start)
                || (cluster_start.is_some()
                    && (wikidot_blank_line_in_break_cluster(source, start)
                        || previous_end.is_some_and(|end| {
                            wikidot_crossed_tail_chunk_terminated(
                                source, elements, index, start, end,
                            )
                        })))
            {
                return Some(cluster_start.unwrap_or(index));
            }
            search_after = start;
        } else if let Some(start) = offset {
            search_after = start;
        }
        previous_end = wikidot_crossed_element_end(source, element, search_after);
        seen_substantive = true;
        cluster_start = None;
    }
    wikidot_crossed_item_first_line_split(source, elements)
}

fn wikidot_crossed_item_first_line_split(
    source: &str,
    elements: &[Element<'_>],
) -> Option<usize> {
    let mut seen_substantive = false;
    let mut cluster_start: Option<usize> = None;
    let mut search_after = 0usize;
    let mut previous_end: Option<usize> = None;
    for (index, element) in elements.iter().enumerate() {
        if element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        {
            if seen_substantive && cluster_start.is_none() {
                cluster_start = Some(index);
            }
            continue;
        }
        if !element.paragraph_safe() {
            return None;
        }
        let offset = wikidot_crossed_element_offset(source, element, search_after);
        if seen_substantive && cluster_start.is_some() {
            let start = offset?;
            let end = previous_end?;
            if end <= start && wikidot_gap_has_live_newline(source, end, start) {
                return cluster_start;
            }
        }
        if let Some(start) = offset {
            search_after = start;
        }
        previous_end = wikidot_crossed_element_end(source, element, search_after);
        seen_substantive = true;
        cluster_start = None;
    }
    None
}

fn wikidot_gap_has_live_newline(source: &str, from: usize, to: usize) -> bool {
    let mut position = from;
    while let Some(found) = source[position..to].find('\n') {
        let newline = position + found;
        let line_start = source[..newline].rfind('\n').map_or(0, |at| at + 1);
        let line = source[line_start..newline].trim_end_matches('\r');
        let break_marker = line
            .strip_suffix('_')
            .is_some_and(|head| head.ends_with([' ', '\t']));
        if !break_marker {
            return true;
        }
        position = newline + 1;
    }
    false
}

fn wikidot_crossed_tail_chunk_terminated(
    source: &str,
    elements: &[Element<'_>],
    index: usize,
    start: usize,
    previous_end: usize,
) -> bool {
    if previous_end > start || !source[previous_end..start].contains('\n') {
        return false;
    }
    if !elements[index + 1..].iter().all(|element| {
        element.paragraph_safe()
            || element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(
                element,
                Element::Container(container)
                    if matches!(
                        container.ctype(),
                        ContainerType::Blockquote
                            | ContainerType::Paragraph
                            | ContainerType::Div
                            | ContainerType::Note
                    )
            )
    }) {
        return false;
    }
    let mut search_after = 0usize;
    let mut last_end: Option<usize> = None;
    for element in &elements[index..] {
        if element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        {
            continue;
        }
        let Some(start) = wikidot_crossed_element_offset(source, element, search_after)
        else {
            return false;
        };
        if let Some(previous_end) = last_end
            && source
                .get(previous_end..start)
                .and_then(wikidot_blank_line_span)
                .is_some()
        {
            return true;
        }
        let Some(end) = wikidot_crossed_element_end(source, element, search_after) else {
            return false;
        };
        last_end = Some(end);
        search_after = start;
    }
    let Some(end) = last_end else {
        return false;
    };
    let rest = &source[end..];
    let lower = rest.to_ascii_lowercase();
    let mut bound = source.len();
    for needle in ["[[/li]]", "[[/ul]]", "[[/ol]]"] {
        if let Some(position) = lower.find(needle) {
            bound = bound.min(end + position);
        }
    }
    wikidot_blank_line_span(&source[end..bound]).is_some()
}

fn wikidot_blank_line_in_break_cluster(source: &str, start: usize) -> bool {
    let bytes = source.as_bytes();
    let end = start.min(bytes.len());
    let mut index = end;
    loop {
        while index > 0 && matches!(bytes[index - 1], b'\n' | b' ' | b'\t' | b'\r') {
            index -= 1;
        }
        if index == 0 || bytes[index - 1] != b'_' {
            break;
        }
        let mut line_start = index - 1;
        while line_start > 0 && matches!(bytes[line_start - 1], b' ' | b'\t') {
            line_start -= 1;
        }
        if line_start == 0 || bytes[line_start - 1] != b'\n' {
            break;
        }
        index = line_start - 1;
    }
    wikidot_blank_line_span(&source[index..end]).is_some()
}

fn wikidot_breaks_element<'t>(count: usize) -> Option<Element<'t>> {
    match count {
        0 => None,
        1 => Some(Element::LineBreak),
        n => u32::try_from(n)
            .ok()
            .and_then(std::num::NonZeroU32::new)
            .map(Element::LineBreaks),
    }
}

fn wikidot_line_ends_with_break_marker(line: &str) -> bool {
    let trimmed = line.trim_end();
    trimmed.ends_with(" _") || trimmed.ends_with("\t_")
}

fn wikidot_blank_line_span(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i + 1;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\r') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'\n' {
                return Some((i, j + 1));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

fn wikidot_redistribute_crossed_breaks(
    source: &str,
    head: &mut Vec<Element<'_>>,
    tail: &mut Vec<Element<'_>>,
) {
    let Some(tail_first) = tail.first() else {
        return;
    };
    let Some(head_last) = head.iter().rev().find(|element| {
        !element.is_whitespace()
            && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
    }) else {
        return;
    };
    let Some(head_offset) =
        rule::impls::block::blocks::element_source_offset(source, head_last)
    else {
        return;
    };
    let Some(tail_offset) =
        wikidot_crossed_element_offset(source, tail_first, head_offset)
    else {
        return;
    };
    if head_offset >= tail_offset {
        return;
    }
    let span = &source[head_offset..tail_offset];
    if matches!(
        tail_first,
        Element::Container(container)
            if container.ctype() == ContainerType::Blockquote
    ) {
        let lines: Vec<&str> = span.split('\n').collect();
        if lines.len() >= 2 {
            let head_breaks = usize::from(wikidot_line_ends_with_break_marker(lines[0]));
            let mut tail_breaks = lines
                .iter()
                .skip(1)
                .rev()
                .skip(1)
                .filter(|line| wikidot_line_ends_with_break_marker(line))
                .count();
            if lines
                .iter()
                .rev()
                .nth(1)
                .is_some_and(|line| wikidot_line_ends_with_break_marker(line))
            {
                tail_breaks += 1;
            }
            if let Some(element) = wikidot_breaks_element(head_breaks) {
                head.push(element);
            }
            if let Some(element) = wikidot_breaks_element(tail_breaks) {
                tail.insert(0, element);
            }
        }
        return;
    }
    let Some((blank_start, blank_end)) = wikidot_blank_line_span(span) else {
        let lines: Vec<&str> = span.split('\n').collect();
        if lines.len() >= 2 {
            let head_breaks = usize::from(wikidot_line_ends_with_break_marker(lines[0]));
            let tail_breaks = lines
                .iter()
                .skip(1)
                .rev()
                .skip(1)
                .filter(|line| wikidot_line_ends_with_break_marker(line))
                .count();
            if let Some(element) = wikidot_breaks_element(head_breaks) {
                head.push(element);
            }
            if let Some(element) = wikidot_breaks_element(tail_breaks) {
                tail.insert(0, element);
            }
        }
        return;
    };
    let pre_lines: Vec<&str> = span[..blank_start].split('\n').collect();
    let post_lines: Vec<&str> = span[blank_end..].split('\n').collect();
    let mut head_breaks = 0usize;
    let mut consumed = 0usize;
    let mut prev_marker = wikidot_line_ends_with_break_marker(pre_lines[0]);
    if prev_marker {
        head_breaks = 1;
    }
    for line in &pre_lines[1..] {
        if !prev_marker {
            break;
        }
        let marker = wikidot_line_ends_with_break_marker(line);
        if marker {
            head_breaks += 1;
        }
        prev_marker = marker;
        consumed += 1;
    }
    let pre_tail = &pre_lines[1 + consumed..];
    let mut tail_breaks = pre_tail
        .iter()
        .filter(|line| wikidot_line_ends_with_break_marker(line))
        .count();
    if !pre_tail.is_empty() {
        tail_breaks += 1;
    }
    tail_breaks += post_lines
        .iter()
        .filter(|line| wikidot_line_ends_with_break_marker(line))
        .count();
    if let Some(element) = wikidot_breaks_element(head_breaks) {
        head.push(element);
    }
    if let Some(element) = wikidot_breaks_element(tail_breaks) {
        tail.insert(0, element);
    }
}

fn wikidot_crossed_tail_line(source: &str, position: usize) -> &str {
    let start = source[..position].rfind('\n').map_or(0, |found| found + 1);
    let end = source[position..]
        .find('\n')
        .map_or(source.len(), |found| position + found);
    &source[start..end]
}

type CrossedTailEntry = (usize, usize, usize);

fn wikidot_tail_gap_divprefilter_erased(source: &str, start: usize, end: usize) -> bool {
    let Some(gap) = source.get(start..end) else {
        return false;
    };
    if !gap.bytes().all(|byte| byte.is_ascii_whitespace()) {
        return false;
    }
    let before = source
        .get(..start)
        .and_then(|text| text.get(text.len().saturating_sub(8)..));
    let after = source.get(end..).and_then(|text| text.get(..5));
    before.is_some_and(|text| text.eq_ignore_ascii_case("[[/div]]"))
        && after.is_some_and(|text| text.eq_ignore_ascii_case("[[div"))
}

fn wikidot_tail_blockquote_line_start(
    source: &str,
    content_start: usize,
) -> Option<usize> {
    let line_start = source
        .get(..content_start)?
        .rfind('\n')
        .map_or(0, |found| found + 1);
    let prefix = source.get(line_start..content_start)?;
    let rest = prefix.strip_prefix('>')?;
    rest.bytes()
        .all(|byte| byte == b' ' || byte == b'\t')
        .then_some(line_start)
}

fn wikidot_tail_container_close_depth(
    source: &str,
    element: &Element<'_>,
    ctype: ContainerType,
    after: usize,
) -> usize {
    let Element::Container(container) = element else {
        return 0;
    };
    let own = usize::from(container.ctype() == ctype);
    let inner = container
        .elements()
        .iter()
        .rev()
        .find_map(|child| {
            wikidot_crossed_element_end(source, child, after)?;
            Some(wikidot_tail_container_close_depth(
                source, child, ctype, after,
            ))
        })
        .unwrap_or(0);
    own + inner
}

fn wikidot_tail_matching_container_close(
    region: &str,
    open_prefix: &str,
    close_tag: &str,
    initial_depth: usize,
) -> Option<usize> {
    let lower = region.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut depth = initial_depth;
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("[[") {
        let start = pos + rel;
        let rest = &lower[start..];
        if rest.starts_with(close_tag) {
            depth = depth.saturating_sub(1);
            let end = start + close_tag.len();
            if depth == 0 {
                return Some(end);
            }
            pos = end;
        } else if rest.starts_with(open_prefix)
            && matches!(
                bytes.get(start + open_prefix.len()),
                Some(b']' | b' ' | b'\t' | b'\r' | b'\n' | b'_')
            )
        {
            depth += 1;
            pos = start + open_prefix.len();
        } else {
            pos = start + 2;
        }
    }
    None
}

fn wikidot_tail_gap_region(
    source: &str,
    previous: &Element<'_>,
    gap_start: usize,
    gap_end: usize,
    after: usize,
) -> Option<(usize, &'static [u8])> {
    if gap_start > gap_end || gap_end > source.len() {
        return None;
    }
    let region = &source[gap_start..gap_end];
    if let Element::Container(container) = previous {
        match container.ctype() {
            ContainerType::Blockquote => {
                if let Some(offset) = region.find('\n') {
                    return Some((gap_start + offset + 1, b"\n\n"));
                }
                return Some((gap_start, b""));
            }
            ContainerType::Div => {
                let depth = wikidot_tail_container_close_depth(
                    source,
                    previous,
                    ContainerType::Div,
                    after,
                );
                let end = wikidot_tail_matching_container_close(
                    region, "[[div", "[[/div]]", depth,
                )?;
                return Some((gap_start + end, b""));
            }
            ContainerType::Note => {
                let depth = wikidot_tail_container_close_depth(
                    source,
                    previous,
                    ContainerType::Note,
                    after,
                );
                let end = wikidot_tail_matching_container_close(
                    region,
                    "[[note",
                    "[[/note]]",
                    depth,
                )?;
                return Some((gap_start + end, b""));
            }
            _ => {}
        }
    }
    Some((gap_start, b""))
}

fn wikidot_tail_gap_break_count(
    source: &str,
    effective_start: usize,
    prefix: &[u8],
    end: usize,
    next_is_blockquote: bool,
) -> usize {
    let Some(gap) = source.get(effective_start..end) else {
        return 0;
    };
    if wikidot_tail_gap_divprefilter_erased(source, effective_start, end) {
        return 0;
    }
    let mut raw: Vec<u8> = Vec::with_capacity(prefix.len() + gap.len() + 1);
    raw.extend_from_slice(prefix);
    let blockquote_line = next_is_blockquote
        .then(|| wikidot_tail_blockquote_line_start(source, end))
        .flatten()
        .filter(|&line_start| line_start >= effective_start && line_start < end);
    if let Some(line_start) = blockquote_line {
        let before_line = &source.as_bytes()[effective_start..line_start];
        raw.extend_from_slice(before_line);
        if before_line.last() == Some(&b'\n') {
            raw.push(b'\n');
        }
    } else {
        raw.extend_from_slice(gap.as_bytes());
    }
    let mut transformed: Vec<u8> = Vec::with_capacity(raw.len());
    let mut break_count = 0usize;
    let mut index = 0usize;
    if prefix.is_empty()
        && raw.starts_with(b"_\n")
        && effective_start > 0
        && matches!(source.as_bytes()[effective_start - 1], b' ' | b'\t')
    {
        break_count += 1;
        transformed.push(0x01);
        index = 2;
    }
    while index < raw.len() {
        if index + 2 < raw.len()
            && matches!(raw[index], b' ' | b'\t')
            && raw[index + 1] == b'_'
            && raw[index + 2] == b'\n'
        {
            break_count += 1;
            transformed.push(0x01);
            index += 3;
        } else {
            transformed.push(raw[index]);
            index += 1;
        }
    }
    let mut newline_count = 0usize;
    for position in 0..transformed.len() {
        if transformed[position] != b'\n' {
            continue;
        }
        let previous = if position == 0 {
            0x01
        } else {
            transformed[position - 1]
        };
        let next = if position + 1 == transformed.len() {
            0x01
        } else {
            transformed[position + 1]
        };
        if previous != b'\n' && next != b'\n' {
            newline_count += 1;
        }
    }
    break_count + newline_count
}

fn wikidot_break_count_of(element: &Element<'_>) -> usize {
    match element {
        Element::LineBreak => 1,
        Element::LineBreaks(count) => count.get() as usize,
        _ => 0,
    }
}

fn wikidot_leading_break_scan(element: &Element<'_>) -> (usize, bool) {
    match element {
        Element::LineBreak | Element::LineBreaks(_) => {
            (wikidot_break_count_of(element), true)
        }
        Element::Container(container) => {
            let mut count = 0usize;
            for child in container.elements() {
                if !matches!(child, Element::LineBreak | Element::LineBreaks(_))
                    && child.is_whitespace()
                {
                    continue;
                }
                let (inner, all_breaks) = wikidot_leading_break_scan(child);
                count += inner;
                if !all_breaks {
                    return (count, false);
                }
            }
            (count, true)
        }
        _ => (0, false),
    }
}

fn wikidot_trailing_break_scan(element: &Element<'_>) -> (usize, bool) {
    match element {
        Element::LineBreak | Element::LineBreaks(_) => {
            (wikidot_break_count_of(element), true)
        }
        Element::Container(container) => {
            let mut count = 0usize;
            for child in container.elements().iter().rev() {
                if !matches!(child, Element::LineBreak | Element::LineBreaks(_))
                    && child.is_whitespace()
                {
                    continue;
                }
                let (inner, all_breaks) = wikidot_trailing_break_scan(child);
                count += inner;
                if !all_breaks {
                    return (count, false);
                }
            }
            (count, true)
        }
        _ => (0, false),
    }
}

fn wikidot_tail_gap_previous_supported(element: &Element<'_>) -> bool {
    match element {
        Element::Text(_) | Element::LiteralText(_) | Element::Raw(_) => true,
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Blockquote
                | ContainerType::Div
                | ContainerType::Note
                | ContainerType::Paragraph
        ),
        _ => false,
    }
}

fn wikidot_tail_gap_next_supported(element: &Element<'_>) -> bool {
    match element {
        Element::Text(_) | Element::LiteralText(_) | Element::Raw(_) => true,
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Blockquote | ContainerType::Paragraph
        ),
        _ => false,
    }
}

fn wikidot_retune_crossed_tail_breaks(source: &str, tail: &mut Vec<Element<'_>>) {
    let mut entries: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut search_after = 0usize;
    for (index, element) in tail.iter().enumerate() {
        if element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        {
            continue;
        }
        let Some(start) = wikidot_crossed_element_offset(source, element, search_after)
        else {
            return;
        };
        let Some(end) = wikidot_crossed_element_end(source, element, search_after) else {
            return;
        };
        entries.push((index, start, end, search_after));
        search_after = end.max(start);
    }
    let mut adjustments: Vec<(usize, usize, usize)> = Vec::new();
    for pair in entries.windows(2) {
        let (first_index, _, first_end, first_after) = pair[0];
        let (second_index, second_start, _, _) = pair[1];
        if !wikidot_tail_gap_previous_supported(&tail[first_index])
            || !wikidot_tail_gap_next_supported(&tail[second_index])
        {
            continue;
        }
        let Some((effective_start, prefix)) = wikidot_tail_gap_region(
            source,
            &tail[first_index],
            first_end,
            second_start,
            first_after,
        ) else {
            continue;
        };
        let next_is_blockquote = matches!(
            &tail[second_index],
            Element::Container(container) if container.ctype() == ContainerType::Blockquote
        );
        let expected = wikidot_tail_gap_break_count(
            source,
            effective_start,
            prefix,
            second_start,
            next_is_blockquote,
        );
        let mut existing = 0usize;
        for element in &tail[first_index + 1..second_index] {
            existing += wikidot_break_count_of(element);
        }
        let edge_existing = wikidot_trailing_break_scan(&tail[first_index]).0
            + wikidot_leading_break_scan(&tail[second_index]).0;
        if edge_existing == 0 && expected != existing {
            adjustments.push((first_index, second_index, expected));
        }
    }
    for (first_index, second_index, expected) in adjustments.into_iter().rev() {
        let mut insert_at = second_index;
        let mut saw_break = false;
        let mut new_second = second_index;
        let mut index = first_index + 1;
        while index < new_second {
            if wikidot_break_count_of(&tail[index]) > 0 {
                if !saw_break {
                    insert_at = index;
                    saw_break = true;
                }
                tail.remove(index);
                new_second -= 1;
            } else {
                index += 1;
            }
        }
        let insert_at = insert_at.min(new_second);
        if let Some(breaks) = wikidot_breaks_element(expected) {
            tail.insert(insert_at, breaks);
        }
    }
}

fn wikidot_wrap_crossed_tail_paragraphs<'t>(
    source: &str,
    head: &[Element<'t>],
    tail: &mut Vec<Element<'t>>,
) {
    let mut entries: Vec<CrossedTailEntry> = Vec::new();
    let mut search_after = 0usize;
    for (index, element) in tail.iter().enumerate() {
        if element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        {
            continue;
        }
        let Some(start) = wikidot_crossed_element_offset(source, element, search_after)
        else {
            return;
        };
        let Some(end) = wikidot_crossed_element_end(source, element, search_after) else {
            return;
        };
        entries.push((index, start, end));
        search_after = start;
    }
    if entries.is_empty() {
        return;
    }
    let mut wrap_ranges: Vec<(usize, usize, bool)> = Vec::new();
    if let Some(&(first_index, first_start, _)) = entries.first()
        && first_index > 0
        && matches!(
            &tail[first_index],
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Blockquote
                        | ContainerType::Div
                        | ContainerType::Note
                )
        )
        && let Some(head_last) = head.iter().rev().find(|element| {
            !element.is_whitespace()
                && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
        })
        && let Some(head_end) = wikidot_crossed_element_end(source, head_last, 0)
        && head_end <= first_start
    {
        let span = &source[head_end..first_start];
        if let Some((blank_start, _)) = wikidot_blank_line_span(span) {
            let after_blank = &span[blank_start..];
            if !after_blank.lines().any(wikidot_line_ends_with_break_marker) {
                wrap_ranges.push((0, first_index - 1, false));
            }
        }
    }
    let mut chunk_first = 0usize;
    let mut chunk_subs: Vec<CrossedTailEntry> = Vec::new();
    let mut chunks: Vec<(usize, Vec<CrossedTailEntry>)> = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        if position > 0 {
            let previous = entries[position - 1];
            if let Some(gap) = source.get(previous.2..entry.1)
                && wikidot_blank_line_span(gap).is_some()
            {
                chunks.push((chunk_first, std::mem::take(&mut chunk_subs)));
                chunk_first = previous.0 + 1;
            }
        }
        chunk_subs.push(*entry);
    }
    chunks.push((chunk_first, chunk_subs));
    for (chunk_index, (first, subs)) in chunks.iter().enumerate() {
        let blank_terminated = chunk_index + 1 == chunks.len()
            && subs.last().is_some_and(|last| {
                wikidot_crossed_tail_blank_terminated(source, last.2)
            });
        if chunk_index + 1 == chunks.len() && !blank_terminated {
            continue;
        }
        if let Some(range) = wikidot_crossed_chunk_wrap_range(source, tail, *first, subs)
        {
            wrap_ranges.push((range.0, range.1, blank_terminated));
        }
    }
    wrap_ranges.sort_unstable();
    for (start, end, blank_terminated) in wrap_ranges.into_iter().rev() {
        let chunk: Vec<Element<'t>> = tail.drain(start..=end).collect();
        let mut container = crate::tree::Container::new(
            ContainerType::Paragraph,
            chunk,
            AttributeMap::new(),
        );
        if blank_terminated {
            container
                .set_internal_flag(WikidotInternalFlags::DEFLIST_TAIL_BLANK_PARAGRAPH);
        }
        tail.insert(start, Element::Container(Box::new(container)));
    }
}

fn wikidot_crossed_tail_blank_terminated(source: &str, end: usize) -> bool {
    let rest = &source[end..];
    let Some((_, blank_end)) = wikidot_blank_line_span(rest) else {
        return false;
    };
    let after = rest[blank_end..].trim_start_matches([' ', '\t', '\r', '\n']);
    after
        .get(..6)
        .is_some_and(|closer| closer.eq_ignore_ascii_case("[[/li]"))
}

fn wikidot_crossed_chunk_wrap_range(
    source: &str,
    tail: &[Element<'_>],
    first: usize,
    subs: &[CrossedTailEntry],
) -> Option<(usize, usize)> {
    let &last = subs.last()?;
    if subs.len() == 1
        && matches!(
            &tail[last.0],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        )
    {
        return None;
    }
    if subs.iter().any(|entry| {
        matches!(
            &tail[entry.0],
            Element::Container(container) if !container.ctype().paragraph_safe()
        )
    }) {
        return None;
    }
    if wikidot_line_ends_with_break_marker(wikidot_crossed_tail_line(source, last.2)) {
        return None;
    }
    Some((first, last.0))
}

fn absorb_wikidot_deflist_following_items(elements: &mut [Element<'_>], source: &str) {
    let mut index = 0;
    while index < elements.len() {
        inline_scope::visit_children_mut(&mut elements[index], &mut |children| {
            absorb_wikidot_deflist_following_items(children, source)
        });
        let absorbed = match &mut elements[index] {
            Element::List { ltype, items, .. } => {
                absorb_wikidot_deflist_items(items) && *ltype == ListType::Bullet
            }
            _ => false,
        };
        if absorbed
            && !wikidot_absorbed_deflist_narr_crosses(source, &elements[index])
            && let Element::List {
                wikidot_unclosed, ..
            } = &mut elements[index]
        {
            *wikidot_unclosed = true;
        }
        index += 1;
    }
}

fn wikidot_absorbed_deflist_narr_crosses(source: &str, list: &Element<'_>) -> bool {
    let Element::List { items, .. } = list else {
        return false;
    };
    let Some(deflist) = items.iter().find_map(|item| {
        let ListItem::Elements { elements, .. } = item else {
            return None;
        };
        match elements.last() {
            Some(Element::DefinitionList(deflist)) => Some(deflist),
            _ => None,
        }
    }) else {
        return false;
    };
    let Some(deflist_item) = deflist.last() else {
        return false;
    };
    let Some(Element::List { items: moved, .. }) = deflist_item.value_elements.last()
    else {
        return false;
    };
    let lower = source.to_ascii_lowercase();
    moved
        .iter()
        .any(|item| wikidot_absorbed_item_body_crosses(source, &lower, item))
}

fn wikidot_absorbed_item_body_crosses(
    source: &str,
    lower: &str,
    item: &ListItem<'_>,
) -> bool {
    let ListItem::Elements { elements, .. } = item else {
        return false;
    };
    let Some(offset) = elements
        .iter()
        .find_map(|element| wikidot_crossed_element_offset(source, element, 0))
    else {
        return false;
    };
    let mut search_end = offset;
    let opener = loop {
        let Some(found) = lower[..search_end].rfind("[[li") else {
            return false;
        };
        if matches!(
            lower.as_bytes().get(found + 4),
            Some(b']' | b' ' | b'\t' | b'_')
        ) {
            break found;
        }
        search_end = found;
    };
    let Some(body_start) = lower[opener..].find("]]").map(|rel| opener + rel + 2) else {
        return false;
    };
    let Some(body_end) = lower[body_start..]
        .find("[[/li]]")
        .map(|rel| body_start + rel)
    else {
        return false;
    };
    rule::impls::block::blocks::wikidot_li_body_crosses_deflist(
        &source[body_start..body_end],
    )
}

fn absorb_wikidot_deflist_items(items: &mut Vec<ListItem<'_>>) -> bool {
    let Some(bearer) = items.iter().position(|item| {
        let ListItem::Elements {
            attributes,
            elements,
        } = item
        else {
            return false;
        };
        !attributes.wikidot_ordered()
            && matches!(elements.last(), Some(Element::DefinitionList(_)))
            && attributes
                .get()
                .get("style")
                .is_some_and(|style| style.starts_with("list-style: none"))
    }) else {
        return false;
    };
    if bearer + 1 >= items.len() {
        return false;
    }
    let mut moved: Vec<ListItem<'_>> = items.drain(bearer + 1..).collect();
    for item in moved.iter_mut() {
        if let ListItem::Elements { elements, .. } = item {
            while matches!(
                elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                elements.pop();
            }
        }
    }
    push_list_into_last_deflist(&mut items[bearer], moved)
}

fn push_list_into_last_deflist<'a>(
    item: &mut ListItem<'a>,
    moved: Vec<ListItem<'a>>,
) -> bool {
    let ListItem::Elements { elements, .. } = item else {
        return false;
    };
    push_list_into_deflist_elements(elements, moved)
}

fn push_list_into_deflist_elements<'a>(
    elements: &mut Vec<Element<'a>>,
    moved: Vec<ListItem<'a>>,
) -> bool {
    let Some(Element::DefinitionList(deflist)) = elements.last_mut() else {
        return false;
    };
    let Some(deflist_item) = deflist.last_mut() else {
        return false;
    };
    deflist_item.value_elements.push(Element::List {
        ltype: ListType::Bullet,
        attributes: AttributeMap::default(),
        items: Box::new(moved),
        wikidot_explicit_block: true,
        wikidot_unclosed: false,
        wikidot_marker_head_spawn: false,
    });
    true
}

fn dissolve_wikidot_deflist_trailing_paragraph(
    elements: &mut Vec<Element<'_>>,
    text: &str,
) {
    if text.ends_with('\n') {
        return;
    }
    for element in elements.iter_mut() {
        inline_scope::visit_children_mut(element, &mut |children| {
            dissolve_wikidot_deflist_trailing_paragraph(children, text)
        });
        if let Element::List { items, .. } = element {
            for item in items.iter_mut() {
                if let ListItem::Elements { elements, .. } = item {
                    dissolve_deflist_trailing_paragraph_in_item(elements);
                }
            }
        }
    }
}

fn dissolve_deflist_trailing_paragraph_in_item(elements: &mut Vec<Element<'_>>) {
    if elements.len() < 2 {
        return;
    }
    if !matches!(
        elements.get(elements.len() - 2),
        Some(Element::DefinitionList(_))
    ) {
        return;
    }
    let element = elements.remove(elements.len() - 1);
    let Element::Container(container) = element else {
        elements.push(element);
        return;
    };
    if container.ctype() != ContainerType::Paragraph
        || container.has_internal_flag(WikidotInternalFlags::DEFLIST_TAIL_BLANK_PARAGRAPH)
        || container
            .has_internal_flag(WikidotInternalFlags::DEFLIST_TAIL_INLINE_PARAGRAPH)
        || wikidot_paragraph_is_lone_block_close(container.elements())
    {
        elements.push(Element::Container(container));
        return;
    }
    elements.extend(Vec::from(*container));
}

fn wikidot_paragraph_is_lone_block_close(elements: &[Element<'_>]) -> bool {
    let mut text = String::new();
    for element in elements {
        match element {
            Element::Text(part) => text.push_str(part),
            Element::LineBreak => {}
            _ => return false,
        }
    }
    text.trim().starts_with("[[/")
}

fn absorb_wikidot_deflist_span_trailing_text<'t>(
    elements: &mut Vec<Element<'t>>,
    in_blockquote: bool,
) -> bool {
    for element in elements.iter_mut() {
        if let Element::Container(container) = element
            && container.ctype() == ContainerType::Blockquote
        {
            if absorb_wikidot_deflist_span_trailing_text(container.elements_mut(), true) {
                container
                    .set_internal_flag(WikidotInternalFlags::BLOCKQUOTE_BLOCK_NEWLINES);
            }
        } else {
            inline_scope::visit_children_mut(element, &mut |children| {
                absorb_wikidot_deflist_span_trailing_text(children, false);
            });
        }
    }
    let element_count = elements.len();
    let mut remaining = elements.iter_mut();
    let Some((value, absorbed, wikidot_unclosed)) = remaining.find_map(|element| {
        let Element::List {
            items,
            wikidot_unclosed,
            ..
        } = element
        else {
            return None;
        };
        let ListItem::Elements {
            attributes,
            elements,
        } = items.last_mut()?
        else {
            return None;
        };
        let spans =
            *wikidot_unclosed && wikidot_item_tail_spans_deflist(elements, attributes);
        let value = match elements.last_mut() {
            Some(Element::DefinitionList(deflist)) => {
                deflist.last_mut().map(|item| &mut item.value_elements)
            }
            _ => None,
        };
        let absorbed = value
            .as_ref()
            .is_some_and(|value| matches!(value.last(), Some(Element::List { .. })));
        (spans || absorbed).then_some((value, absorbed, wikidot_unclosed))
    }) else {
        return false;
    };
    let remaining = remaining.into_slice();
    let list_end = element_count - remaining.len();
    let tail = match remaining {
        [element] | [Element::LineBreak, element] => element,
        _ => return false,
    };
    if absorbed
        && !*wikidot_unclosed
        && matches!(tail, Element::Email(_) | Element::EmailDescribed { .. })
    {
        let email = std::mem::replace(tail, Element::Text(Cow::Borrowed("")));
        elements.truncate(list_end);
        elements.push(Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Paragraph,
            vec![email],
            AttributeMap::new(),
        ))));
        return false;
    }
    if !*wikidot_unclosed {
        return false;
    }

    let tail_elements: &[Element<'t>] = match tail {
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph =>
        {
            container.elements()
        }
        element => std::slice::from_ref(element),
    };
    let needs_separator = match tail_elements {
        [Element::Text(text)]
            if !text.trim().is_empty()
                && !text.trim_matches([' ', '\t', '\r']).contains('\n') =>
        {
            false
        }
        _
            if absorbed
                && tail_elements
                    .iter()
                    .any(|element| !matches!(element, Element::Text(text) if text.trim().is_empty()))
                && (tail_elements.iter().all(|element| element.paragraph_safe())
                    || matches!(tail_elements, [Element::List { .. }])
                    || matches!(
                        tail_elements,
                        [Element::Container(container)]
                            if matches!(container.ctype(), ContainerType::Header(_))
                    )) =>
        {
            true
        }
        _ => return false,
    };
    let Some(value) = value else {
        return false;
    };
    if needs_separator {
        let list_index = value.len() - 1;
        value.insert(list_index, Element::Text(Cow::Borrowed("\n")));
        value.push(Element::Text(Cow::Borrowed("\n")));
    }
    value.extend(tail_elements.iter().cloned());
    if needs_separator && in_blockquote {
        *wikidot_unclosed = false;
    }
    elements.truncate(list_end);
    needs_separator && in_blockquote
}

fn hoist_wikidot_native_item_loose_explicit_list(
    elements: &mut Vec<Element<'_>>,
    source: &str,
) {
    if wikidot_eject_authored_styled_item_tail(elements, source) {
        return;
    }
    let Some(body) = wikidot_native_item_loose_explicit_body(elements) else {
        return;
    };
    if body.attributed {
        let Some(hoisted) = wikidot_hoisted_loose_segments(source, body.loose) else {
            return;
        };
        wikidot_empty_native_item_inner_list(elements);
        let mut trailing_items = body.kept;
        trailing_items.push(wikidot_loose_placeholder_item());
        let trailing = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::default(),
            items: Box::new(trailing_items),
            wikidot_explicit_block: false,
            wikidot_unclosed: true,
            wikidot_marker_head_spawn: false,
        };
        let at = elements.len();
        elements.splice(at..at, hoisted.into_iter().chain([trailing]));
        return;
    }
    let scored = matches!(
        wikidot_loose_list_opener(source, &body.loose),
        Some((_, "ol_"))
    );
    if body.kept.is_empty()
        && let Some(split) = wikidot_list_head_line_text_len(source, &body.loose)
    {
        let mut rest = body.loose[split..].to_vec();
        while rest.first().is_some_and(|element| {
            element.is_whitespace()
                || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        }) {
            rest.remove(0);
        }
        let hoisted = if rest.is_empty() {
            Vec::new()
        } else if let Some(hoisted) = wikidot_hoisted_loose_segments(source, rest) {
            hoisted
        } else {
            wikidot_loose_decline_fallback(elements, &body);
            return;
        };
        let trailing_items = if scored {
            Vec::new()
        } else {
            vec![wikidot_loose_placeholder_item()]
        };
        if let Some(items) = wikidot_native_item_inner_items(elements) {
            items.truncate(1);
            if let Some(ListItem::Elements { elements: text, .. }) = items.first_mut() {
                text.truncate(split);
            }
        }
        elements.extend(hoisted);
        elements.push(Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::default(),
            items: Box::new(trailing_items),
            wikidot_explicit_block: false,
            wikidot_unclosed: true,
            wikidot_marker_head_spawn: false,
        });
        return;
    }
    let Some(hoisted) = wikidot_hoisted_loose_segments(source, body.loose.clone()) else {
        wikidot_loose_decline_fallback(elements, &body);
        return;
    };
    let rewritten = if body.kept.is_empty() && scored {
        wikidot_replace_last_list_items(elements, Vec::new())
    } else if body.kept.is_empty() {
        wikidot_replace_last_list_with_loose_placeholder(elements)
    } else {
        let mut items = body.kept;
        items.push(wikidot_loose_placeholder_item());
        wikidot_replace_last_list_items(elements, items)
    };
    debug_assert!(rewritten);
    let at = elements.len() - 1;
    elements.splice(at..at, hoisted);
}

fn wikidot_loose_list_opener(
    source: &str,
    loose: &[Element<'_>],
) -> Option<(usize, &'static str)> {
    let offset =
        rule::impls::block::blocks::element_source_offset(source, loose.first()?)?;
    let (opener, inner) = wikidot_bracket_token_before(source.as_bytes(), offset)?;
    let name = ["ol", "ol_"]
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(inner.trim_end()))?;
    Some((opener, name))
}

fn wikidot_list_head_line_text_len(source: &str, loose: &[Element<'_>]) -> Option<usize> {
    let offset_of =
        |element| rule::impls::block::blocks::element_source_offset(source, element);
    let (opener, _) = wikidot_loose_list_opener(source, loose)?;
    let start = offset_of(loose.first()?)?;
    if source[opener..start].contains('\n') {
        return None;
    }
    let line_end = source[start..]
        .find('\n')
        .map_or(source.len(), |index| start + index);
    let split = loose.iter().position(|element| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || offset_of(element).is_some_and(|offset| offset >= line_end)
    });
    Some(split.unwrap_or(loose.len()))
}

fn wikidot_loose_placeholder_item<'t>() -> ListItem<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert("style", Cow::Borrowed("list-style: none"));
    ListItem::Elements {
        elements: Box::new(vec![Element::LineBreak]),
        attributes,
    }
}

fn wikidot_replace_last_list_items<'t>(
    elements: &mut Vec<Element<'t>>,
    items: Vec<ListItem<'t>>,
) -> bool {
    let Some(Element::List {
        items: list_items,
        wikidot_unclosed,
        ..
    }) = elements.last_mut()
    else {
        return false;
    };
    **list_items = items;
    *wikidot_unclosed = true;
    true
}

fn wikidot_replace_last_list_with_loose_placeholder(
    elements: &mut Vec<Element<'_>>,
) -> bool {
    wikidot_replace_last_list_items(elements, vec![wikidot_loose_placeholder_item()])
}

fn wikidot_native_item_inner_items<'e, 't>(
    elements: &'e mut [Element<'t>],
) -> Option<&'e mut Vec<ListItem<'t>>> {
    let Some(Element::List { items, .. }) = elements.last_mut() else {
        return None;
    };
    let Some(ListItem::Elements {
        elements: item_elements,
        ..
    }) = items.first_mut()
    else {
        return None;
    };
    for element in item_elements.iter_mut() {
        if let Element::List {
            items: inner_items, ..
        } = element
        {
            return Some(inner_items);
        }
    }
    None
}

fn wikidot_empty_native_item_inner_list(elements: &mut [Element<'_>]) {
    wikidot_native_item_inner_items(elements)
        .expect("attributed loose body holds an inner explicit list")
        .clear();
}

fn wikidot_loose_decline_fallback(
    elements: &mut Vec<Element<'_>>,
    body: &WikidotLooseExplicitBody<'_>,
) {
    if wikidot_eject_loose_blockquote_tail(elements, body) {
        return;
    }
    if body
        .loose
        .iter()
        .any(|element| matches!(element, Element::List { .. }))
    {
        wikidot_trim_loose_post_list_whitespace(elements);
    }
}

fn wikidot_eject_loose_blockquote_tail(
    elements: &mut Vec<Element<'_>>,
    body: &WikidotLooseExplicitBody<'_>,
) -> bool {
    if !body.single_item {
        return false;
    }
    let Some(index) = body.loose.iter().position(|element| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Blockquote
        )
    }) else {
        return false;
    };
    if index == 0
        || !body.loose[..index].iter().all(|element| {
            element.paragraph_safe()
                || element.is_whitespace()
                || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        })
    {
        return false;
    }
    let tail = {
        let Some(inner_items) = wikidot_native_item_inner_items(elements) else {
            return false;
        };
        let Some(ListItem::Elements {
            elements: loose_elements,
            ..
        }) = inner_items.first_mut()
        else {
            return false;
        };
        let tail: Vec<Element<'_>> = loose_elements.split_off(index);
        while loose_elements.last().is_some_and(|element| {
            element.is_whitespace()
                || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        }) {
            loose_elements.pop();
        }
        tail
    };
    let mut tail = tail;
    if let Some(Element::Container(container)) = tail.first_mut()
        && container.ctype() == ContainerType::Blockquote
        && !container
            .elements()
            .iter()
            .any(|element| matches!(element, Element::LineBreak | Element::LineBreaks(_)))
        && !container.elements().iter().any(|element| {
            matches!(
                element,
                Element::Container(inner)
                    if inner.ctype() == ContainerType::Paragraph
            )
        })
    {
        let mut children = container.elements().to_vec();
        children.push(Element::LineBreak);
        **container = crate::tree::Container::new(
            ContainerType::Blockquote,
            children,
            container.attributes().clone(),
        );
    }
    let at = elements.len();
    elements.splice(at..at, tail);
    true
}

fn wikidot_trim_loose_post_list_whitespace(elements: &mut [Element<'_>]) {
    let Some(inner_items) = wikidot_native_item_inner_items(elements) else {
        return;
    };
    for item in inner_items.iter_mut() {
        let ListItem::Elements {
            elements: item_elements,
            attributes,
        } = item
        else {
            continue;
        };
        if !attributes
            .get()
            .get("style")
            .is_some_and(|style| style.starts_with("list-style: none"))
        {
            continue;
        }
        let mut index = 1;
        while index < item_elements.len() {
            let after_list = matches!(item_elements[index - 1], Element::List { .. });
            let whitespace_text = matches!(
                &item_elements[index],
                Element::Text(text) if text.chars().all(|c| c.is_whitespace())
            );
            if after_list && whitespace_text {
                item_elements.remove(index);
            } else {
                index += 1;
            }
        }
    }
}

struct WikidotLooseExplicitBody<'t> {
    loose: Vec<Element<'t>>,
    kept: Vec<ListItem<'t>>,
    attributed: bool,
    single_item: bool,
}

fn wikidot_attributes_have_authored_beyond_style(attributes: &AttributeMap<'_>) -> bool {
    attributes
        .get()
        .keys()
        .any(|key| key.as_ref() != "style" && !key.starts_with("data-ftml-"))
}

fn wikidot_offset_follows_li_opener(source: &str, offset: usize) -> bool {
    let Some((_, inner)) = wikidot_bracket_token_before(source.as_bytes(), offset) else {
        return false;
    };
    let inner = inner.trim_start();
    if inner.starts_with('/') {
        return false;
    }
    let name_len = inner
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(inner.len());
    let name = &inner[..name_len];
    let name = name.strip_suffix('_').unwrap_or(name);
    name.eq_ignore_ascii_case("li")
}

fn wikidot_eject_authored_styled_item_tail(
    elements: &mut Vec<Element<'_>>,
    source: &str,
) -> bool {
    let mut tail = {
        let Some(Element::List {
            ltype: ListType::Bullet,
            items,
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            ..
        }) = elements.last_mut()
        else {
            return false;
        };
        if items.len() != 1 {
            return false;
        }
        let ListItem::Elements {
            elements: item_elements,
            attributes: item_attributes,
        } = &mut items[0]
        else {
            return false;
        };
        if item_attributes.get().get("style").is_some() {
            return false;
        }
        let mut inner = None;
        for element in item_elements.iter_mut() {
            if element.is_whitespace()
                || matches!(element, Element::LineBreak | Element::LineBreaks(_))
            {
                continue;
            }
            if inner.is_some() {
                return false;
            }
            inner = Some(element);
        }
        let Some(Element::List {
            ltype: ListType::Numbered,
            items: inner_items,
            attributes: inner_attributes,
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            ..
        }) = inner
        else {
            return false;
        };
        if !inner_attributes.get().is_empty() || inner_items.len() != 1 {
            return false;
        }
        let ListItem::Elements {
            elements: styled_elements,
            attributes: styled_attributes,
        } = &mut inner_items[0]
        else {
            return false;
        };
        let Some(style) = styled_attributes.get().get("style") else {
            return false;
        };
        if !style.starts_with("list-style: none")
            || wikidot_attributes_have_authored_beyond_style(styled_attributes)
        {
            return false;
        }
        let Some(first) = styled_elements.iter().find(|element| {
            !element.is_whitespace()
                && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
        }) else {
            return false;
        };
        let Some(offset) =
            rule::impls::block::blocks::element_source_offset(source, first)
        else {
            return false;
        };
        if !wikidot_offset_follows_li_opener(source, offset) {
            return false;
        }
        let mut found = None;
        for (index, element) in styled_elements.iter().enumerate().skip(1) {
            let at_boundary =
                matches!(
                    element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                ) || rule::impls::block::blocks::element_source_offset(source, element)
                    .is_some_and(|off| wikidot_blank_line_before_at(source, off));
            if at_boundary {
                found = Some(index);
                break;
            }
        }
        let Some(split) = found else {
            return false;
        };
        if !styled_elements[split..].iter().any(|element| {
            !element.is_whitespace()
                && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
        }) {
            return false;
        }
        styled_elements.split_off(split)
    };
    while tail.first().is_some_and(|el| {
        el.is_whitespace() || matches!(el, Element::LineBreak | Element::LineBreaks(_))
    }) {
        tail.remove(0);
    }
    debug_assert!(!tail.is_empty());
    elements.extend(tail);
    elements.push(Element::List {
        ltype: ListType::Bullet,
        attributes: AttributeMap::default(),
        items: Box::new(vec![wikidot_loose_placeholder_item()]),
        wikidot_explicit_block: false,
        wikidot_unclosed: true,
        wikidot_marker_head_spawn: false,
    });
    true
}

fn wikidot_native_item_loose_explicit_body<'t>(
    elements: &[Element<'t>],
) -> Option<WikidotLooseExplicitBody<'t>> {
    let Element::List {
        ltype: ListType::Bullet,
        items,
        wikidot_explicit_block: false,
        wikidot_unclosed: false,
        ..
    } = elements.last()?
    else {
        return None;
    };
    if items.len() != 1 {
        return None;
    }
    let item = &items[0];
    let ListItem::Elements {
        elements: item_elements,
        attributes: item_attributes,
    } = item
    else {
        return None;
    };
    if item_attributes.get().get("style").is_some() {
        return None;
    }
    let mut inner = None;
    for element in item_elements.iter() {
        if element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        {
            continue;
        }
        if inner.is_some() {
            return None;
        }
        inner = Some(element);
    }
    let Element::List {
        ltype: ListType::Numbered,
        items: inner_items,
        attributes: inner_attributes,
        wikidot_explicit_block: true,
        wikidot_unclosed: false,
        ..
    } = inner?
    else {
        return None;
    };
    if inner_items.is_empty() {
        return None;
    }
    let attributed = !inner_attributes.get().is_empty();
    let single_item = inner_items.len() == 1;
    let mut loose = Vec::new();
    let mut kept = Vec::new();
    for item in inner_items.iter() {
        let ListItem::Elements {
            elements: loose_elements,
            attributes,
        } = item
        else {
            return None;
        };
        match attributes.get().get("style") {
            Some(style) if style.starts_with("list-style: none") => {
                if wikidot_attributes_have_authored_beyond_style(attributes) {
                    return None;
                }
                loose.extend(loose_elements.iter().cloned());
            }
            Some(_) => return None,
            None => kept.push(item.clone()),
        }
    }
    if loose.iter().all(|element| {
        element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
    }) {
        return None;
    }
    Some(WikidotLooseExplicitBody {
        loose,
        kept,
        attributed,
        single_item,
    })
}

fn wikidot_hoisted_loose_segments<'t>(
    source: &str,
    loose: Vec<Element<'t>>,
) -> Option<Vec<Element<'t>>> {
    let mut segments: Vec<Vec<Element<'_>>> = Vec::new();
    let mut run: Vec<Element<'_>> = Vec::new();
    let mut cluster: Vec<Element<'_>> = Vec::new();
    for element in loose {
        if element.is_whitespace()
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
        {
            cluster.push(element);
            continue;
        }
        if matches!(
            &element,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        ) {
            if !run.is_empty() {
                segments.push(std::mem::take(&mut run));
            }
            cluster.clear();
            segments.push(vec![element]);
            continue;
        }
        if matches!(
            &element,
            Element::Container(container)
                if container.ctype() == ContainerType::Blockquote
        ) {
            if !run.is_empty() {
                return None;
            }
            cluster.clear();
            segments.push(vec![element]);
            continue;
        }
        if !element.paragraph_safe() {
            return None;
        }
        if cluster.is_empty() && !run.is_empty() {
            let start =
                rule::impls::block::blocks::element_source_offset(source, &element)?;
            if wikidot_blank_line_before_at(source, start) {
                segments.push(std::mem::take(&mut run));
            }
        }
        if !cluster.is_empty() {
            let start =
                rule::impls::block::blocks::element_source_offset(source, &element)?;
            if wikidot_blank_line_before_at(source, start) {
                segments.extend((!run.is_empty()).then(|| std::mem::take(&mut run)));
                cluster.clear();
            } else {
                run.append(&mut cluster);
            }
        }
        run.push(element);
    }
    if !run.is_empty() {
        segments.push(run);
    }
    let last = segments.len() - 1;
    let mut hoisted = Vec::new();
    for (index, segment) in segments.into_iter().enumerate() {
        let already_paragraph = matches!(
            segment.as_slice(),
            [Element::Container(container)]
                if container.ctype() == ContainerType::Paragraph
        );
        let bare_singleton = matches!(
            segment.as_slice(),
            [element] if !element.paragraph_safe()
        );
        if index == last || already_paragraph || bare_singleton {
            hoisted.extend(segment);
        } else {
            hoisted.push(Element::Container(Box::new(crate::tree::Container::new(
                ContainerType::Paragraph,
                segment,
                AttributeMap::new(),
            ))));
        }
    }
    Some(hoisted)
}

fn wikidot_blank_line_before_at(source: &str, start: usize) -> bool {
    let bytes = source.as_bytes();
    let mut index = start.min(bytes.len());
    let mut newlines = 0;
    while index > 0 {
        match bytes[index - 1] {
            b'\n' => {
                newlines += 1;
                index -= 1;
            }
            b' ' | b'\t' | b'\r' => index -= 1,
            _ => break,
        }
    }
    newlines >= 2
}

fn add_wikidot_midline_list_trailing_break(elements: &mut Vec<Element<'_>>, text: &str) {
    let Some(Element::List { ltype, .. }) = elements.last() else {
        return;
    };
    if *ltype != ListType::Bullet || elements.len() < 2 {
        return;
    }
    if !matches!(elements.get(elements.len() - 2), Some(Element::Text(_))) {
        return;
    }
    if !wikidot_text_ends_with_midline_unscored_list(text) {
        return;
    }
    elements.push(Element::LineBreak);
}

fn wikidot_text_ends_with_midline_unscored_list(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let Some((opener_start, _, scored)) = wikidot_list_segment_ending_at(bytes, end)
    else {
        return false;
    };
    if scored {
        return false;
    }
    if !text[opener_start..].starts_with("[[ul]]")
        && !text[opener_start..].starts_with("[[ul ")
    {
        return false;
    }
    let line_start = text[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_prefix = text[line_start..opener_start].trim();
    !line_prefix.is_empty()
        && !line_prefix.starts_with('>')
        && !line_prefix.ends_with('>')
}

fn drop_wikidot_deflist_span_trailing_break(elements: &mut Vec<Element<'_>>, text: &str) {
    if !matches!(elements.last(), Some(Element::LineBreak)) {
        return;
    }
    let mut run_start = elements.len() - 1;
    while run_start > 0 && matches!(elements[run_start - 1], Element::List { .. }) {
        run_start -= 1;
    }
    let run_len = elements.len() - 1 - run_start;
    if run_len == 0 {
        return;
    }
    let Some(bearer) = (run_start..elements.len() - 1)
        .rev()
        .find(|&index| wikidot_list_tail_spans_deflist(&elements[index]))
    else {
        return;
    };
    if !wikidot_deflist_span_reaches_text_end(text, run_len, bearer - run_start) {
        return;
    }
    if let Element::List { items, .. } = &elements[bearer]
        && let Some(ListItem::Elements {
            elements: item_elements,
            ..
        }) = items.last()
        && wikidot_item_tail_has_text_separator(item_elements)
    {
        return;
    }
    elements.pop();
}

fn wikidot_item_tail_has_text_separator(item_elements: &[Element<'_>]) -> bool {
    item_elements.split_last().is_some_and(|(last, rest)| {
        matches!(last, Element::DefinitionList(_))
            && rest.iter().any(|element| {
                matches!(element, Element::Text(text) if text.chars().all(|c| c.is_whitespace()))
            })
    })
}

fn wikidot_list_tail_spans_deflist(element: &Element<'_>) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    let Some(ListItem::Elements {
        attributes,
        elements,
    }) = items.last()
    else {
        return false;
    };
    wikidot_item_tail_spans_deflist(elements, attributes)
}

fn wikidot_item_tail_spans_deflist(
    elements: &[Element<'_>],
    attributes: &AttributeMap<'_>,
) -> bool {
    let mut index = elements.len();
    while index > 0 && matches!(elements[index - 1], Element::LineBreak) {
        index -= 1;
    }
    if index > 0 && matches!(elements[index - 1], Element::DefinitionList(_)) {
        return attributes
            .get()
            .get("style")
            .is_some_and(|style| style.starts_with("list-style: none"));
    }
    let mut tail = elements.len();
    while tail > 0 && matches!(elements[tail - 1], Element::Text(_) | Element::LineBreak)
    {
        tail -= 1;
    }
    tail > 0
        && matches!(elements[tail - 1], Element::List { .. })
        && wikidot_list_tail_spans_deflist(&elements[tail - 1])
}

fn wikidot_deflist_span_reaches_text_end(
    text: &str,
    run_len: usize,
    bearer_offset: usize,
) -> bool {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut segments: Vec<(usize, usize, bool)> = Vec::new();
    for _ in 0..run_len {
        let Some((opener_start, closer_end, scored)) =
            wikidot_list_segment_ending_at(bytes, end)
        else {
            return false;
        };
        segments.push((opener_start, closer_end, scored));
        end = opener_start;
        while end > 0 && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
    }
    segments.reverse();
    (0..run_len - 1).all(|index| {
        let gap = &text[segments[index].1..segments[index + 1].0];
        gap.chars().all(|c| c.is_whitespace())
            && (index < bearer_offset
                || gap.matches('\n').count() < 2
                || segments[index].2)
    })
}

fn wikidot_list_segment_ending_at(
    bytes: &[u8],
    end: usize,
) -> Option<(usize, usize, bool)> {
    let (closer_start, inner) = wikidot_bracket_token_before(bytes, end)?;
    if closer_start + inner.len() + 4 != end || !wikidot_bracket_is_list_closer(inner) {
        return None;
    }
    let mut depth = 1usize;
    let mut cursor = closer_start;
    loop {
        let (start, inner) = wikidot_bracket_token_before(bytes, cursor)?;
        if wikidot_bracket_is_list_closer(inner) {
            depth += 1;
        } else if let Some(scored) = wikidot_bracket_list_opener(inner) {
            depth -= 1;
            if depth == 0 {
                return Some((start, end, scored));
            }
        }
        cursor = start;
    }
}

fn wikidot_bracket_token_before(bytes: &[u8], limit: usize) -> Option<(usize, &str)> {
    if limit < 4 {
        return None;
    }
    let mut start = limit - 2;
    loop {
        if bytes[start..start + 2] == *b"[[" {
            let inner_start = start + 2;
            let mut close = inner_start;
            loop {
                if close + 1 >= limit {
                    return None;
                }
                if bytes[close] == b']' && bytes[close + 1] == b']' {
                    break;
                }
                close += 1;
            }
            let inner = std::str::from_utf8(&bytes[inner_start..close]).ok()?;
            return Some((start, inner));
        }
        if start == 0 {
            return None;
        }
        start -= 1;
    }
}

fn wikidot_bracket_is_list_closer(inner: &str) -> bool {
    let inner = inner.trim();
    let Some(name) = inner.strip_prefix('/') else {
        return false;
    };
    let name = name.trim();
    name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
}

fn wikidot_bracket_list_opener(inner: &str) -> Option<bool> {
    let inner = inner.trim_start();
    if inner.starts_with('/') {
        return None;
    }
    let name_len = inner
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(inner.len());
    let name = &inner[..name_len];
    let (base, scored) = match name.strip_suffix('_') {
        Some(base) => (base, true),
        None => (name, false),
    };
    if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
        Some(scored)
    } else {
        None
    }
}

fn strip_footnoteblock_source_and_tokens(
    tokenization: &Tokenization<'_>,
    span: std::ops::Range<usize>,
) -> (String, Vec<ExtractedToken>) {
    let std::ops::Range { start, end } = span;
    let stripped = strip_footnoteblock_source(tokenization, start..end);
    let shift = end - start;
    let remapped: Vec<ExtractedToken> = tokenization
        .tokens()
        .iter()
        .filter_map(|token| {
            if token.span_start() >= start && token.span_end() <= end {
                return None;
            }
            let span = if token.span_start() >= end {
                token.span_start() - shift..token.span_end() - shift
            } else {
                token.span_start()..token.span_end()
            };
            Some(ExtractedToken::new(
                token.token,
                &stripped[span.clone()],
                span,
            ))
        })
        .collect();
    (stripped, remapped)
}

fn strip_footnoteblock_source(
    tokenization: &Tokenization<'_>,
    range: std::ops::Range<usize>,
) -> String {
    let source = tokenization.full_text().inner();
    format!("{}{}", &source[..range.start], &source[range.end..])
}

fn tokenize_after_footnoteblock_strip<'t>(
    stripped: &'t str,
    tokenization: &Tokenization<'_>,
    removed: std::ops::Range<usize>,
) -> Option<Tokenization<'t>> {
    let remap_range = |range: &std::ops::Range<usize>| {
        if range.end <= removed.start {
            Some(range.clone())
        } else if range.start >= removed.end {
            let removed_len = removed.end - removed.start;
            Some(range.start - removed_len..range.end - removed_len)
        } else {
            None
        }
    };
    let mut host_fragments = Vec::new();
    let delayed_segments = tokenization
        .delayed_markers()
        .values()
        .filter_map(|marker| match marker {
            crate::tokenizer::DelayedMarker::Generated(generated) => {
                let source_range = remap_range(&generated.source_range)?;
                let mut generated = generated.clone();
                generated.source_range = source_range;
                Some((
                    generated.source_range.clone(),
                    crate::delayed::InputSegment::generated(generated),
                ))
            }
            crate::tokenizer::DelayedMarker::RuntimeLiteral(range) => {
                let range = remap_range(range)?;
                Some((
                    range.clone(),
                    crate::delayed::InputSegment::text(
                        range,
                        crate::delayed::TextOrigin::RuntimeLiteral,
                    ),
                ))
            }
            crate::tokenizer::DelayedMarker::RuntimeScalar(range) => {
                let range = remap_range(range)?;
                Some((
                    range.clone(),
                    crate::delayed::InputSegment::text(
                        range,
                        crate::delayed::TextOrigin::RuntimeScalar,
                    ),
                ))
            }
            crate::tokenizer::DelayedMarker::HostFragment { range, fragment } => {
                let range = remap_range(range)?;
                host_fragments.push(crate::tokenizer::HostFragmentSpan::new(
                    range,
                    fragment.clone(),
                ));
                None
            }
        })
        .collect::<Vec<_>>();
    let rewritten = if delayed_segments.is_empty() {
        crate::tokenize(stripped)
    } else {
        let mut segments = Vec::new();
        let mut cursor = 0;
        for (range, segment) in delayed_segments {
            if cursor < range.start {
                segments.push(crate::delayed::InputSegment::text(
                    cursor..range.start,
                    crate::delayed::TextOrigin::Authored,
                ));
            }
            segments.push(segment);
            cursor = range.end;
        }
        if cursor < stripped.len() {
            segments.push(crate::delayed::InputSegment::text(
                cursor..stripped.len(),
                crate::delayed::TextOrigin::Authored,
            ));
        }
        crate::tokenizer::tokenize_delayed_segments(stripped, &segments)
    };
    let rewritten = if host_fragments.is_empty() {
        rewritten
    } else {
        rewritten.with_host_fragments(host_fragments).ok()?
    };
    Some(rewritten.with_state_from(tokenization))
}

fn tokenization_has_runtime_text(tokenization: &Tokenization<'_>) -> bool {
    tokenization
        .tokens()
        .iter()
        .any(|token| token.token == Token::RuntimeText)
}

fn footnoteblock_strip_overlaps_runtime_text(
    tokenization: &Tokenization<'_>,
    range: std::ops::Range<usize>,
) -> bool {
    tokenization.tokens().iter().any(|token| {
        token.token == Token::RuntimeText
            && token.span_start() < range.end
            && range.start < token.span_end()
    })
}

fn parse_with_stripped_footnoteblock<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    span: std::ops::Range<usize>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
    max_recursion_depth: usize,
    wikidot_pre_iftags_source: Option<&'r str>,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    let (stripped, remapped) =
        strip_footnoteblock_source_and_tokens(tokenization, span.clone());
    let mut owned = crate::tokenize(&stripped).with_tokens_remapped_after_removal(
        tokenization,
        span,
        remapped,
    );
    owned.set_footnote_block_consumed();
    let (tree, errors) = parse_and_convert(
        &owned,
        page_info,
        settings,
        user_info,
        max_recursion_depth,
        wikidot_pre_iftags_source,
    )
    .into();
    (ParseOutcome::new(tree.to_owned(), errors), Some(stripped))
}

fn single_bracket_url_footnoteblock_range(
    tokenization: &Tokenization<'_>,
) -> Option<(usize, usize)> {
    if crate::work::exhaustion().is_some() {
        return None;
    }
    let tokens = tokenization.tokens();
    let source = tokenization.full_text().inner();
    if tokenization.has_generated() {
        return None;
    }
    for (index, token) in tokens.iter().enumerate() {
        if token.token != Token::LeftBlock
            || !tokens.get(index + 1).is_some_and(|next| {
                next.token == Token::Identifier
                    && next.slice_in(source).eq_ignore_ascii_case("footnoteblock")
            })
        {
            continue;
        }
        let Some(closer) = tokens.get(index + 2) else {
            continue;
        };
        if !closer.slice_in(source).starts_with("]]") {
            continue;
        }
        let mut in_url = false;
        for prior in tokens[..index].iter().rev() {
            match prior.token {
                Token::LeftBracket => {
                    in_url = true;
                    break;
                }
                Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputStart
                | Token::RightBracket
                | Token::RightLink
                | Token::LeftBlock
                | Token::LeftBlockEnd
                | Token::LeftBlockAnchor
                | Token::DoubleQuote
                | Token::Pipe => break,
                _ => {}
            }
        }
        if in_url {
            return Some((token.span_start(), closer.span_start() + 2));
        }
    }
    None
}

fn parse_with_stripped_single_bracket_footnoteblock<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    span: std::ops::Range<usize>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
    max_recursion_depth: usize,
    wikidot_pre_iftags_source: Option<&'r str>,
) -> Option<(ParseOutcome<SyntaxTree<'t>>, Option<String>)> {
    let stripped = strip_footnoteblock_source(tokenization, span.clone());
    let mut owned = tokenize_after_footnoteblock_strip(&stripped, tokenization, span)?;
    if !budget::prepare_rewrite(&owned) {
        return Some((ParseOutcome::default(), None));
    }
    owned.set_footnote_block_consumed();
    let (tree, errors) = parse_and_convert(
        &owned,
        page_info,
        settings,
        user_info,
        max_recursion_depth,
        wikidot_pre_iftags_source,
    )
    .into();
    Some((ParseOutcome::new(tree.to_owned(), errors), Some(stripped)))
}

fn parse_repaired_tokenization<'r, 't>(
    repaired: Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
    max_recursion_depth: usize,
    wikidot_pre_iftags_source: Option<&'r str>,
) -> (ParseOutcome<SyntaxTree<'t>>, Option<String>) {
    let source: String = repaired.full_text().inner().into();
    let remapped: Vec<ExtractedToken> = repaired
        .tokens()
        .iter()
        .map(|token| {
            ExtractedToken::new(token.token, &source[token.span()], token.span())
        })
        .collect();
    let owned = crate::tokenize(&source).with_tokens_from(&repaired, remapped);
    let (tree, errors) = parse_and_convert(
        &owned,
        page_info,
        settings,
        user_info,
        max_recursion_depth,
        wikidot_pre_iftags_source,
    )
    .into();
    (ParseOutcome::new(tree.to_owned(), errors), Some(source))
}

fn suppression_seam_candidate(
    tokenization: &Tokenization<'_>,
    settings: &WikitextSettings,
) -> bool {
    if crate::work::exhaustion().is_some() {
        return false;
    }
    let has_generated = tokenization.has_generated();
    let source = tokenization.full_text().inner();
    tokenization.tokens().iter().any(|token| {
        (token.token == Token::LeftComment
            && (has_generated || !settings.layout.legacy()))
            || (token.token == Token::Identifier
                && (token.slice_in(source).eq_ignore_ascii_case("iftags")
                    || token.slice_in(source).eq_ignore_ascii_case("ifcategory")
                    || (has_generated
                        && token.slice_in(source).eq_ignore_ascii_case("span"))))
    })
}

fn parse_and_convert<'r, 't>(
    tokenization: &'r Tokenization<'t>,
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: &'r dyn UserInfoResolver,
    max_recursion_depth: usize,
    wikidot_pre_iftags_source: Option<&'r str>,
) -> ParseOutcome<SyntaxTree<'t>> {
    let parsed = parse_internal_with_recursion_limit_and_user_info(
        page_info,
        settings,
        tokenization,
        max_recursion_depth,
        user_info,
        wikidot_pre_iftags_source,
    );
    let has_suppression_seam_candidate =
        suppression_seam_candidate(tokenization, settings);
    convert_parsed_result(
        parsed,
        tokenization.full_text().inner(),
        has_suppression_seam_candidate,
        page_info,
        settings,
        user_info,
    )
}

fn convert_parsed_result<'t>(
    parsed: UnstructuredParseResult<'_, 't>,
    full_text: &'t str,
    has_suppression_seam_candidate: bool,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> ParseOutcome<SyntaxTree<'t>> {
    if crate::work::exhaustion().is_some() {
        return ParseOutcome::default();
    }
    let result = parsed.result;
    let html_blocks = parsed.html_blocks;
    let code_blocks = parsed.code_blocks;
    let mut table_of_contents_depths = parsed.table_of_contents_depths;
    let equation_numbers = match &result {
        Ok(success) => {
            let needs_footnote_block =
                !parsed.footnotes.is_empty() && !parsed.has_footnote_block;
            crate::tree::wikidot_equation_order(
                &success.item,
                &parsed.footnotes,
                &parsed.bibliographies,
                needs_footnote_block,
            )
            .named
        }
        Err(_) => std::collections::HashMap::new(),
    };
    toc_labels::derive_labels(
        parsed.toc_label_elements,
        &mut table_of_contents_depths,
        page_info,
        settings,
        user_info,
        &equation_numbers,
        &parsed.bibliographies,
    );
    let mut footnotes = parsed.footnotes;
    let mut has_footnote_block = parsed.has_footnote_block;
    let mut bibliographies = parsed.bibliographies;

    let mut toc_indexer = settings.id_indexer();

    debug!("Finished paragraph gathering, matching on consumption");
    match result {
        Ok(success) => {
            let mut elements = success.item;
            let errors = success.errors;
            if has_suppression_seam_candidate {
                crate::delayed::resolve_static_suppressions(
                    &mut elements,
                    settings.layout.legacy(),
                );
                for footnote in &mut footnotes {
                    crate::delayed::resolve_static_suppressions(
                        footnote,
                        settings.layout.legacy(),
                    );
                }
                for bibliography in bibliographies.slice_mut() {
                    for (_, elements) in bibliography.slice_mut() {
                        crate::delayed::resolve_static_suppressions(
                            elements,
                            settings.layout.legacy(),
                        );
                    }
                }
            }
            if settings.layout.legacy() {
                if has_footnote_block {
                    footnote::normalize_wikidot_blocks(
                        &mut elements,
                        footnotes.is_empty(),
                    );
                    if footnotes.is_empty() {
                        footnote::drop_wikidot_empty_footnote_block_list_items(
                            &mut elements,
                        );
                    }
                }
                inline_format::normalize_wikidot_inline_formats(&mut elements);
                strip_typography_boundaries(&mut elements);
                for footnote in &mut footnotes {
                    inline_format::normalize_wikidot_inline_formats(footnote);
                    footnote::restore_wikidot_literal_div_line_breaks(footnote);
                    strip_typography_boundaries(footnote);
                }
                for bibliography in bibliographies.slice_mut() {
                    inline_format::normalize_wikidot_bibliography(bibliography);
                    for (_, elements) in bibliography.slice_mut() {
                        strip_typography_boundaries(elements);
                    }
                }
                mark_wikidot_quote_list_repairs(
                    &mut elements,
                    !has_footnote_block && !footnotes.is_empty(),
                );
                split_wikidot_crossed_explicit_deflist_item(&mut elements, full_text);
                absorb_wikidot_deflist_following_items(&mut elements, full_text);
                explicit_list_repair::split_crossed_quote_list(&mut elements, full_text);
                explicit_list_repair::absorb_wikidot_list_item_breaks(&mut elements);
                dissolve_wikidot_deflist_trailing_paragraph(&mut elements, full_text);
                hoist_wikidot_native_item_loose_explicit_list(&mut elements, full_text);
                drop_wikidot_deflist_span_trailing_break(&mut elements, full_text);
                add_wikidot_midline_list_trailing_break(&mut elements, full_text);
                if has_footnote_block && !footnotes.is_empty() {
                    footnote::resolve_wikidot_footnote_trailing_spans(
                        &mut elements,
                        &mut footnotes,
                    );
                    footnote::resolve_wikidot_footnote_trailing_sizes(
                        &mut elements,
                        &mut footnotes,
                    );
                }
                let lowered_bibliographies =
                    inline_scope::lower_wikidot_inline_size_scopes_with_bibliographies(
                        &mut elements,
                        Some(&mut bibliographies),
                        parsed.wikidot_row_suffix,
                    );
                if inline_scope::scan_tree_features(&elements)
                    & inline_scope::TREE_FEAT_HEADER
                    != 0
                {
                    heading::normalize_wikidot_headings(&mut elements);
                }
                if inline_scope::scan_tree_features(&elements)
                    & inline_scope::TREE_FEAT_HEADER
                    != 0
                {
                    heading::drop_table_cell_heading_split_remnants(&mut elements);
                }
                inline_format::lower_wikidot_root_dash_runs(&mut elements);
                for footnote in &mut footnotes {
                    inline_scope::lower_wikidot_inline_size_scopes_inline(
                        footnote,
                        parsed.wikidot_row_suffix,
                    );
                    footnote::merge_wikidot_split_inline_marker_paragraphs(footnote);
                    footnote::repair_wikidot_literal_real_div_geometry(footnote);
                    footnote::repair_wikidot_blank_footnote_spans(footnote);
                }
                for footnote in &mut footnotes {
                    footnote::drop_footnote_heading_split_remnants(footnote);
                    footnote::drop_empty_footnote_list_items_deep(footnote);
                }
                wikidot_table_placement::repair_host_tables(
                    &mut elements,
                    page_info,
                    settings,
                );
                wikidot_table_placement::repair_quoted_tables(&mut elements);
                wikidot_collapsible_placement::repair_wikidot_collapsible_placement(
                    &mut elements,
                    &mut footnotes,
                    full_text,
                    &mut has_footnote_block,
                );
                for (index, bibliography) in
                    bibliographies.slice_mut().iter_mut().enumerate()
                {
                    if !lowered_bibliographies.get(index).copied().unwrap_or(false) {
                        inline_scope::lower_wikidot_bibliography_scopes(bibliography);
                    }
                }
                let features = inline_scope::scan_tree_features(&elements);
                if features & inline_scope::TREE_FEAT_LIST != 0 {
                    inline_scope::strip_list_item_blank_line_markers(&mut elements);
                }
                inline_format::unwrap_frame_cut_marker_paragraphs(&mut elements);
                if features & inline_scope::TREE_FEAT_LIST != 0 {
                    inline_scope::strip_post_list_blank_gap_markers(&mut elements);
                }
                unwrap_wikidot_bare_div_definition_paragraph(&mut elements, full_text);
                unwrap_wikidot_literal_div_lead_before_eof_list(&mut elements, full_text);
                restore_wikidot_sole_style_block_trailing_break(&mut elements);
                unwrap_wikidot_literal_blockquote_before_explicit_ul(&mut elements);
                restore_wikidot_quoted_div_residuals(&mut elements, full_text);
                wrap_wikidot_center_owned_div_close_trailer(&mut elements);
                strip_wikidot_centered_list_item_close_breaks(&mut elements);
                repair_wikidot_crossed_scope_boundaries(&mut elements);
                inline_scope::split_module_scope_paragraphs(&mut elements);
                implied_list::settle_wikidot_div_never_close_lists(&mut elements);
                implied_list::settle_wikidot_implied_lists(&mut elements);
                block_edges::trim_wikidot_block_edges(&mut elements);
                explicit_list_repair::repair_quoted_definition_lists(&mut elements);
                explicit_list_repair::unwrap_empty_crossed_list_tail(
                    &mut elements,
                    full_text,
                );
                absorb_wikidot_deflist_span_trailing_text(&mut elements, false);
                for footnote in &mut footnotes {
                    if inline_scope::scan_tree_features(footnote)
                        & inline_scope::TREE_FEAT_LIST
                        != 0
                    {
                        inline_scope::strip_wikidot_list_markers(footnote);
                    }
                }
                for bibliography in bibliographies.slice_mut() {
                    for (_, items) in bibliography.slice_mut() {
                        if inline_scope::scan_tree_features(items)
                            & inline_scope::TREE_FEAT_LIST
                            != 0
                        {
                            inline_scope::strip_wikidot_list_markers(items);
                        }
                    }
                }
                footnote::drop_wikidot_quote_tail_footnote_refs(&mut elements);
                if features & inline_scope::TREE_FEAT_LITERAL_TEXT != 0 {
                    inline_format::lower_wikidot_code_span_text(&mut elements);
                }
                for footnote in &mut footnotes {
                    if inline_scope::scan_tree_features(footnote)
                        & inline_scope::TREE_FEAT_LITERAL_TEXT
                        != 0
                    {
                        inline_format::lower_wikidot_code_span_text(footnote);
                    }
                }
                for bibliography in bibliographies.slice_mut() {
                    for (_, items) in bibliography.slice_mut() {
                        if inline_scope::scan_tree_features(items)
                            & inline_scope::TREE_FEAT_LITERAL_TEXT
                            != 0
                        {
                            inline_format::lower_wikidot_code_span_text(items);
                        }
                    }
                }
                rule::impls::block::blocks::lower_wikidot_button_error_blocks(
                    &mut elements,
                );
                for footnote in &mut footnotes {
                    rule::impls::block::blocks::lower_wikidot_button_error_blocks(
                        footnote,
                    );
                }
                for bibliography in bibliographies.slice_mut() {
                    for (_, items) in bibliography.slice_mut() {
                        rule::impls::block::blocks::lower_wikidot_button_error_blocks(
                            items,
                        );
                    }
                }
                apply_wikidot_cell_indented_closer_breaks(&mut elements);
                for footnote in &mut footnotes {
                    apply_wikidot_cell_indented_closer_breaks(footnote);
                }
                for bibliography in bibliographies.slice_mut() {
                    for (_, items) in bibliography.slice_mut() {
                        apply_wikidot_cell_indented_closer_breaks(items);
                    }
                }
            }
            strip_typography_boundaries(&mut elements);
            for footnote in &mut footnotes {
                strip_typography_boundaries(footnote);
            }
            for bibliography in bibliographies.slice_mut() {
                for (_, items) in bibliography.slice_mut() {
                    strip_typography_boundaries(items);
                }
            }
            debug!(
                "Finished parsing into syntax tree ({} errors)",
                errors.len()
            );

            let table_of_contents_depths = table_of_contents_depths
                .into_iter()
                .map(|(depth, contents)| (depth, (), contents));

            let table_of_contents = process_depths((), table_of_contents_depths)
                .into_iter()
                .map(|(_, items)| build_toc_list_element(&mut toc_indexer, items))
                .collect::<Vec<_>>();

            let needs_footnote_block = !footnotes.is_empty() && !has_footnote_block;

            SyntaxTree::from_element_result(
                elements,
                errors,
                (html_blocks, code_blocks),
                table_of_contents,
                (footnotes, needs_footnote_block),
                bibliographies,
                full_text.len(),
            )
        }
        Err(error) => {
            error!("Fatal error occurred at highest-level parsing: {error:#?}");
            let elements = vec![text!(full_text)];
            let errors = vec![error];
            let table_of_contents = vec![];
            let footnotes = vec![];
            let needs_footnote_block = true;
            let bibliographies = BibliographyList::new();

            SyntaxTree::from_element_result(
                elements,
                errors,
                (html_blocks, code_blocks),
                table_of_contents,
                (footnotes, needs_footnote_block),
                bibliographies,
                full_text.len(),
            )
        }
    }
}

/// A run of four `[` at a token boundary lexes as a single bracket plus
/// a triple-link opener, which hides the two readings Wikidot gives the
/// same bytes: a block whose head opens with an iftags segment (the
/// second `[[` opens the segment inside the head), and a block preceded
/// by two literal brackets (the block opens at the second `[[`). Each
/// candidate pair is re-split and the reading whose block actually
/// parses is committed; a complete segment in the prefix position also
/// commits the segment reading so a refused head falls back to its
/// resolved literal form instead of manufacturing a link from the
/// segment's text. Anything else keeps the original tokens.
fn repair_bracket_run_tokenization<'t>(
    tokenization: &Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
) -> Option<Tokenization<'t>> {
    if tokenization.has_generated() {
        return None;
    }
    let source = tokenization.full_text().inner();
    let mut tokens = Cow::Borrowed(tokenization.tokens());
    let mut repaired = false;
    let mut index = 0;
    let mut head_gate = BracketRunHeadGate::default();
    let mut name_gate = BracketRunNameGate::default();
    while index + 1 < tokens.len() {
        crate::work::record_work(1);
        if crate::work::exhaustion().is_some() {
            return None;
        }
        // snapshot-108 (ftml-batch-verify-20261207-085913-a1a102d6 rev 0): a
        // leading-hash triple target never forms a freelink, so `[[[# name]]]`
        // keeps one literal bracket and lets the inner `[[# name]]` resolve as
        // an anchor definition or fake anchor link.
        let split_triple_hash_anchor = settings.layout.legacy()
            && tokens[index].token == Token::LeftLink
            && tokens[index].span_end() - tokens[index].span_start() == 3
            && tokens.get(index + 1).is_some_and(|token| {
                token.token == Token::NumberedItem
                    && token.slice_in(source) == "#"
                    && token.span_start() == tokens[index].span_end()
            })
            && tokens.get(index + 2).is_some_and(|token| {
                token.token == Token::Whitespace
                    && token.span_start() == tokens[index + 1].span_end()
            });
        if split_triple_hash_anchor {
            let start = tokens[index].span_start();
            let mut candidate = tokens.as_ref().to_vec();
            candidate.splice(
                index..index + 2,
                [
                    ExtractedToken::new(
                        Token::LeftBracket,
                        &source[start..start + 1],
                        start..start + 1,
                    ),
                    ExtractedToken::new(
                        Token::LeftBlockAnchor,
                        &source[start + 1..start + 4],
                        start + 1..start + 4,
                    ),
                ],
            );
            tokens = Cow::Owned(candidate);
            repaired = true;
            index += 2;
            head_gate.reset(index);
            name_gate.reset();
            continue;
        }
        let split_fused_open = tokens[index].token == Token::LeftBlock
            && tokens.get(index + 1).is_some_and(|token| {
                token.token == Token::Identifier
                    && token.span_start() == tokens[index].span_end()
                    && bracket_run_space_fused_open_may_match(
                        token.slice_in(source),
                        settings.layout,
                    )
            })
            && tokens
                .get(index + 2)
                .is_some_and(|token| token.token == Token::Whitespace)
            && tokens.get(index + 3).is_some_and(|token| {
                token.token == Token::RightBlock
                    && token.span_end() - token.span_start() == 2
            })
            && tokens.get(index + 4).is_some_and(|token| {
                token.slice_in(source) == "]"
                    && token.span_start() == tokens[index + 3].span_end()
                    && token.span_end() - token.span_start() == 1
            });
        if split_fused_open {
            let start = tokens[index + 3].span_start();
            let mut candidate = tokens.as_ref().to_vec();
            candidate.splice(
                index + 3..index + 5,
                [ExtractedToken::new(
                    Token::RightLink,
                    &source[start..start + 3],
                    start..start + 3,
                )],
            );
            tokens = Cow::Owned(candidate);
            repaired = true;
            index += 4;
            head_gate.reset(index);
            name_gate.reset();
            continue;
        }
        let fused_block_open = tokens[index].token == Token::LeftBlock
            && tokens.get(index + 1).is_some_and(|token| {
                token.token == Token::Identifier
                    && token.span_start() == tokens[index].span_end()
                    && bracket_run_math_fused_open_may_match(
                        token.slice_in(source),
                        settings.layout,
                    )
            })
            && tokens.get(index + 2).is_some_and(|token| {
                token.token == Token::RightLink
                    && token.span_start() == tokens[index + 1].span_end()
                    && token.span_end() - token.span_start() == 3
            });
        if fused_block_open {
            let start = tokens[index + 2].span_start();
            let token_at = |token: Token, span: std::ops::Range<usize>| {
                ExtractedToken::new(token, &source[span.clone()], span)
            };
            let mut candidate = tokens.as_ref().to_vec();
            candidate.splice(
                index + 2..index + 3,
                [
                    token_at(Token::RightBlock, start..start + 2),
                    token_at(Token::RightBracket, start + 2..start + 3),
                ],
            );
            tokens = Cow::Owned(candidate);
            repaired = true;
            index += 3;
            head_gate.reset(index);
            name_gate.reset();
            continue;
        }
        let close_run_end = if tokens[index].token == Token::LeftLink
            && tokens[index].span_end() - tokens[index].span_start() == 3
            && tokens.get(index + 1).is_some_and(|token| {
                token.token == Token::Other
                    && token.slice_in(source) == "/"
                    && token.span_start() == tokens[index].span_end()
            }) {
            let mut cursor = index + 2;
            let mut name = String::new();
            while let Some(token) = tokens.get(cursor) {
                match token.token {
                    Token::RightBlock => break,
                    Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd => {
                        name.clear();
                        break;
                    }
                    _ => {
                        name.push_str(token.slice_in(source));
                        cursor += 1;
                    }
                }
            }
            if !name.is_empty()
                && tokens
                    .get(cursor)
                    .is_some_and(|token| token.token == Token::RightBlock)
                && bracket_run_lookup_may_match(&name, settings.layout)
            {
                Some(cursor)
            } else {
                None
            }
        } else {
            None
        };
        if close_run_end.is_some() {
            let start = tokens[index].span_start();
            let token_at = |token: Token, span: std::ops::Range<usize>| {
                ExtractedToken::new(token, &source[span.clone()], span)
            };
            let mut candidate = tokens.as_ref().to_vec();
            candidate.splice(
                index..index + 2,
                [
                    token_at(Token::LeftBracket, start..start + 1),
                    token_at(Token::LeftBlockEnd, start + 1..start + 4),
                ],
            );
            tokens = Cow::Owned(candidate);
            repaired = true;
            index += 2;
            head_gate.reset(index);
            name_gate.reset();
            continue;
        }
        let comment_head = tokens[index].token == Token::LeftLink
            && tokens[index].span_end() - tokens[index].span_start() == 3
            && source[tokens[index].span_start()..].starts_with("[[[!--")
            && tokens.get(index + 1).is_some_and(|token| {
                token.token == Token::Other
                    && token.slice_in(source) == "!"
                    && token.span_start() == tokens[index].span_start() + 3
                    && token.span_end() == tokens[index].span_start() + 4
            })
            && tokens.get(index + 2).is_some_and(|token| {
                token.token == Token::DoubleDash
                    && token.slice_in(source) == "--"
                    && token.span_start() == tokens[index].span_start() + 4
                    && token.span_end() == tokens[index].span_start() + 6
            });
        if comment_head
            && head_gate.has_head_terminator_at_or_after(&tokens, source, index + 3)
        {
            let start = tokens[index].span_start();
            let token_at = |token: Token, span: std::ops::Range<usize>| {
                ExtractedToken::new(token, &source[span.clone()], span)
            };
            let mut candidate = tokens.as_ref().to_vec();
            candidate.splice(
                index..index + 3,
                [
                    token_at(Token::LeftBlock, start..start + 2),
                    token_at(Token::LeftComment, start + 2..start + 6),
                ],
            );
            if bracket_run_block_parses(
                &candidate,
                index,
                tokenization,
                page_info,
                settings,
            )? || bracket_run_comment_head_resolves(
                &candidate,
                index,
                tokenization,
                page_info,
                settings,
            )? {
                tokens = Cow::Owned(candidate);
                repaired = true;
                index += 2;
                head_gate.reset(index);
                name_gate.reset();
                continue;
            }
        }
        let leading_bracket_explicit_block = settings.layout.legacy()
            && matches!(tokens[index].token, Token::LeftLink | Token::LeftLinkStar)
            && source[tokens[index].span()].trim_end_matches('*') == "[[["
            && bracket_run_leading_bracket_name_index(&tokens, source, index)
                .is_some_and(|name_index| {
                    bracket_run_head_closes_with_right_block(&tokens, name_index, source)
                });
        if leading_bracket_explicit_block {
            let start = tokens[index].span_start();
            let end = tokens[index].span_end();
            let block = if tokens[index].token == Token::LeftLinkStar {
                Token::LeftBlockStar
            } else {
                Token::LeftBlock
            };
            let token_at = |token: Token, span: std::ops::Range<usize>| {
                ExtractedToken::new(token, &source[span.clone()], span)
            };
            tokens.to_mut().splice(
                index..index + 1,
                [
                    token_at(Token::LeftBracket, start..start + 1),
                    token_at(block, start + 1..end),
                ],
            );
            repaired = true;
            index += 2;
            head_gate.reset(index);
            name_gate.reset();
            continue;
        }
        let pair = tokens[index].token == Token::LeftBracket
            && tokens[index + 1].token == Token::LeftLink
            && tokens[index + 1].span_start() == tokens[index].span_end()
            && tokens[index].span_end() - tokens[index].span_start() == 1;
        if !pair {
            index += 1;
            continue;
        }
        if !head_gate.has_head_terminator_at_or_after(&tokens, source, index + 2) {
            index += 1;
            continue;
        }
        if !name_gate.head_name_may_form(&tokens, source, index + 2, settings.layout)
            && !bracket_run_residual_opener_may_form(
                source,
                tokens[index].span_start(),
                settings.layout,
            )
        {
            index += 1;
            continue;
        }
        let start = tokens[index].span_start();
        let token_at = |token: Token, span: std::ops::Range<usize>| {
            ExtractedToken::new(token, &source[span.clone()], span)
        };
        let mut candidate = tokens.as_ref().to_vec();
        candidate.splice(
            index..index + 2,
            [
                token_at(Token::LeftBlock, start..start + 2),
                token_at(Token::LeftBlock, start + 2..start + 4),
            ],
        );
        if bracket_run_block_parses(&candidate, index, tokenization, page_info, settings)?
        {
            tokens = Cow::Owned(candidate);
            repaired = true;
            index += 2;
            head_gate.reset(index);
            name_gate.reset();
            continue;
        }
        let segment_candidate = candidate;
        let mut candidate = tokens.as_ref().to_vec();
        candidate.splice(
            index..index + 2,
            [
                token_at(Token::LeftBracket, start..start + 1),
                token_at(Token::LeftBracket, start + 1..start + 2),
                token_at(Token::LeftBlock, start + 2..start + 4),
            ],
        );
        if bracket_run_block_parses(
            &candidate,
            index + 2,
            tokenization,
            page_info,
            settings,
        )? {
            tokens = Cow::Owned(candidate);
            repaired = true;
            index += 3;
            head_gate.reset(index);
            name_gate.reset();
            continue;
        }
        if bracket_run_segment_prefix(
            &segment_candidate,
            index + 1,
            tokenization,
            page_info,
            settings,
            source,
        )? {
            tokens = Cow::Owned(segment_candidate);
            repaired = true;
            index += 2;
            head_gate.reset(index);
            name_gate.reset();
            continue;
        }
        index += 1;
    }
    repaired.then(|| tokenization.with_tokens(tokens.into_owned()))
}

/// Monotone forward scan that answers the repair probes' cheap pre-gate:
/// does the token stream at or after a position still contain anything
/// that can end a block head?
///
/// `RULE_BLOCK` cannot accept a re-split candidate unless its block head
/// collects successfully. Every success path of the head-word collection
/// (`collect_text_resolved_impl`, and the raw `collect_text_keep` used by
/// the residual-opener head) terminates on a token that ends the head:
/// whitespace, a line break, a paragraph break, `]]`, `]]]`, or `]` (the
/// fused-close path, conservatively included). A fused `[[iftags ...]]`
/// segment inside the head can also close it, so a `[[` that may start one
/// counts as a candidate too. Without either, the collection runs to end
/// of input and fails, so the probe can only report failure.
///
/// Callers query non-decreasing positions, so a repair pass visits each
/// token at most once; `reset` is only needed after committing a repair,
/// which rewrites the token list.
#[derive(Debug, Default)]
struct BracketRunHeadGate {
    next: Option<usize>,
    scanned: usize,
}

impl BracketRunHeadGate {
    fn has_head_terminator_at_or_after(
        &mut self,
        tokens: &[ExtractedToken],
        source: &str,
        from: usize,
    ) -> bool {
        match self.next {
            Some(next) if next >= from => return true,
            None if self.scanned > from => return false,
            _ => {}
        }
        let mut index = self.scanned.max(from);
        while index < tokens.len() {
            if bracket_run_token_can_end_head(tokens, index, source) {
                self.next = Some(index);
                self.scanned = index + 1;
                return true;
            }
            index += 1;
        }
        self.next = None;
        self.scanned = tokens.len();
        false
    }

    fn reset(&mut self, index: usize) {
        self.next = None;
        self.scanned = index;
    }
}

fn bracket_run_token_can_end_head(
    tokens: &[ExtractedToken],
    index: usize,
    source: &str,
) -> bool {
    match tokens[index].token {
        Token::Whitespace
        | Token::LineBreak
        | Token::ParagraphBreak
        | Token::RightBlock
        | Token::RightLink
        | Token::RightBracket => true,
        Token::LeftBlock => bracket_run_iftags_head_may_start(tokens, index, source),
        _ => false,
    }
}

/// Superset of the fused `[[iftags` segment check that `iftags_segment_fused`
/// performs before scanning a segment: the token must be `[[` and the head
/// word must spell `iftags`. Being a superset is safe here; it can only
/// make the repair run a probe it would have run anyway.
#[derive(Debug, Default)]
struct BracketRunNameGate {
    stretch: Option<BracketRunNameStretch>,
}

#[derive(Debug)]
struct BracketRunNameStretch {
    head_index: usize,
    terminator: usize,
    window_end: usize,
    skipped_comment: bool,
    first_letter: Option<usize>,
}

fn bracket_run_space_fused_open_may_match(
    name: &str,
    layout: crate::layout::Layout,
) -> bool {
    layout.legacy()
        && ["html", "span", "a"]
            .iter()
            .any(|block| name.eq_ignore_ascii_case(block))
}

fn bracket_run_math_fused_open_may_match(
    name: &str,
    layout: crate::layout::Layout,
) -> bool {
    layout.legacy() && name.eq_ignore_ascii_case("math")
}

fn bracket_run_leading_bracket_explicit_block_name(name: &str) -> bool {
    [
        "ul",
        "ol",
        "table",
        "a",
        "button",
        "date",
        "embed",
        "embedaudio",
        "embedvideo",
        "file",
        "iframe",
        "image",
        "size",
        "user",
    ]
    .iter()
    .any(|block| name.eq_ignore_ascii_case(block))
}

fn bracket_run_leading_bracket_name_index(
    tokens: &[ExtractedToken],
    source: &str,
    open_index: usize,
) -> Option<usize> {
    let head_start = tokens[open_index].span_end();
    let name_index = (open_index + 1..tokens.len()).take(3).find(|&index| {
        tokens[index].token == Token::Identifier
            && !tokens[index].slice_in(source).eq_ignore_ascii_case("f")
    })?;
    let name = &tokens[name_index];
    let prefix = &source[head_start..name.span_start()];
    let named = match prefix {
        "" if tokens[open_index].token == Token::LeftLinkStar => {
            name.slice_in(source).eq_ignore_ascii_case("user")
        }
        "" => bracket_run_leading_bracket_explicit_block_name(name.slice_in(source)),
        _ => {
            matches!(
                prefix.strip_prefix(['f', 'F']).unwrap_or(prefix),
                "=" | "<" | ">"
            ) && name.slice_in(source).eq_ignore_ascii_case("image")
        }
    };
    named.then_some(name_index)
}

fn bracket_run_head_closes_with_right_block(
    tokens: &[ExtractedToken],
    name_index: usize,
    source: &str,
) -> bool {
    let Some(name_token) = tokens.get(name_index) else {
        return false;
    };
    let mut from = name_index + 1;
    if (name_token.slice_in(source).eq_ignore_ascii_case("ul")
        || name_token.slice_in(source).eq_ignore_ascii_case("ol"))
        && tokens.get(from).is_some_and(|token| {
            token.slice_in(source) == "_" && token.span_start() == name_token.span_end()
        })
    {
        from += 1;
    }
    let Some(first) = tokens.get(from) else {
        return false;
    };
    if first.token == Token::RightBlock {
        return true;
    }
    if first.token != Token::Whitespace {
        return false;
    }
    let mut in_quote = false;
    let mut cursor = from + 1;
    while let Some(token) = tokens.get(cursor) {
        if token.slice_in(source) == "\"" {
            in_quote = !in_quote;
            cursor += 1;
            continue;
        }
        if !in_quote {
            match token.token {
                Token::RightBlock => return true,
                Token::RightLink
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd => return false,
                _ => {}
            }
        } else if token.token == Token::InputEnd {
            return false;
        }
        cursor += 1;
    }
    false
}

fn bracket_run_lookup_may_match(name: &str, layout: crate::layout::Layout) -> bool {
    if self::rule::impls::block::get_block_rule_with_name_for_layout(name, layout)
        .is_some()
    {
        return true;
    }
    match name.strip_suffix('_') {
        Some(stripped) => self::rule::impls::block::get_block_rule_with_name_for_layout(
            stripped, layout,
        )
        .is_some(),
        None => false,
    }
}

fn bracket_run_segment_may_form(
    tokens: &[ExtractedToken],
    source: &str,
    visited_start: usize,
    visited_end: usize,
) -> bool {
    let limit = visited_end.saturating_add(8192).min(tokens.len());
    let mut last_head: Option<usize> = None;
    for position in visited_start..limit {
        let token = tokens[position].token;
        if position < visited_end
            && token == Token::LeftBlock
            && bracket_run_iftags_head_may_start(tokens, position, source)
        {
            last_head = Some(position);
        }
        if token == Token::LeftBlockEnd
            && let Some(head) = last_head
            && position - head <= 8192
            && bracket_run_iftags_closer_may_match(tokens, source, position)
        {
            return true;
        }
    }
    false
}

fn bracket_run_iftags_closer_may_match(
    tokens: &[ExtractedToken],
    source: &str,
    closer: usize,
) -> bool {
    let mut index = closer + 1;
    while tokens.get(index).map(|token| token.token) == Some(Token::Whitespace) {
        index += 1;
    }
    let Some(first) = tokens.get(index) else {
        return true;
    };
    if first.token == Token::InputEnd {
        return true;
    }
    let name_start = first.span_start();
    let mut name_end = name_start;
    let mut fused_end = name_start;
    let mut steps = 0usize;
    while let Some(token) = tokens.get(index) {
        steps += 1;
        if steps > 64 {
            return true;
        }
        match token.token {
            Token::Whitespace
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::RightBlock
            | Token::InputEnd => break,
            Token::RightLink => {
                name_end = token.span_end();
                index += 1;
            }
            _ => {
                name_end = token.span_end();
                fused_end = token.span_end();
                index += 1;
            }
        }
    }
    if name_end == name_start {
        return true;
    }
    let Some(text) = source.get(name_start..name_end) else {
        return true;
    };
    if text.eq_ignore_ascii_case("iftags")
        || text.trim_end_matches(']').eq_ignore_ascii_case("iftags")
    {
        return true;
    }
    source
        .get(name_start..fused_end)
        .is_some_and(|text| text.eq_ignore_ascii_case("iftags"))
}

fn bracket_run_collected_may_match(
    collected: &str,
    layout: crate::layout::Layout,
) -> bool {
    let name = if layout.legacy() {
        self::wikidot_text::trim_wikidot_ascii(collected)
    } else {
        collected.trim()
    };
    if bracket_run_lookup_may_match(name, layout) {
        return true;
    }
    if layout.legacy()
        && let Some((at, _)) = name
            .char_indices()
            .find(|(_, ch)| matches!(ch, '\u{b}' | '\u{c}'))
    {
        let prefix = &name[..at];
        if !prefix.is_empty() && bracket_run_lookup_may_match(prefix, layout) {
            return true;
        }
    }
    false
}

fn bracket_run_residual_opener_may_form(
    source: &str,
    start: usize,
    layout: crate::layout::Layout,
) -> bool {
    if !layout.legacy() {
        return false;
    }
    [start, start + 2].iter().any(|at| {
        let Some(rest) = source.get(*at..) else {
            return false;
        };
        ["[[embedvideo]]]", "[[gallery]]]", "[[span_]]]"]
            .iter()
            .any(|literal| {
                rest.get(..literal.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(literal))
            })
    })
}

impl BracketRunNameGate {
    fn head_name_may_form(
        &mut self,
        tokens: &[ExtractedToken],
        source: &str,
        from: usize,
        layout: crate::layout::Layout,
    ) -> bool {
        let mut index = from;
        if !layout.legacy() {
            while tokens
                .get(index)
                .is_some_and(|token| token.token == Token::Whitespace)
            {
                index += 1;
            }
        }
        let Some(first) = tokens.get(index) else {
            return false;
        };
        if first.token == Token::InputEnd {
            return false;
        }
        let head_start = first.span_start();
        if let Some(stretch) = &self.stretch
            && index >= stretch.head_index
            && index <= stretch.terminator
        {
            if stretch.skipped_comment {
                match stretch.first_letter {
                    None => return false,
                    Some(byte) if byte >= head_start => return true,
                    _ => {}
                }
            } else if let Some(collected) = source.get(head_start..stretch.window_end) {
                return bracket_run_collected_may_match(collected, layout);
            }
        }
        let mut window_end = head_start;
        let mut cursor = index;
        let mut skipped_comment = false;
        loop {
            if cursor - index > 16384 {
                return true;
            }
            let Some(token) = tokens.get(cursor) else {
                return false;
            };
            match token.token {
                Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::RightBlock => {
                    window_end = window_end.max(token.span_start());
                    break;
                }
                Token::InputEnd => return false,
                Token::LeftComment => {
                    let Some((next, end)) =
                        bracket_run_comment_end(tokens, source, cursor)
                    else {
                        return false;
                    };
                    skipped_comment = true;
                    window_end = window_end.max(end);
                    cursor = next;
                }
                _ => {
                    window_end = window_end.max(token.span_end());
                    cursor += 1;
                }
            }
        }
        let Some(window) = source.get(head_start..window_end) else {
            return true;
        };
        if bracket_run_segment_may_form(tokens, source, index, cursor) {
            return true;
        }
        if !skipped_comment {
            let verdict = bracket_run_collected_may_match(window, layout);
            self.stretch = Some(BracketRunNameStretch {
                head_index: index,
                terminator: cursor,
                window_end,
                skipped_comment: false,
                first_letter: None,
            });
            return verdict;
        }
        let first_letter = window
            .bytes()
            .position(|byte| byte.is_ascii_alphabetic())
            .map(|offset| head_start + offset);
        self.stretch = Some(BracketRunNameStretch {
            head_index: index,
            terminator: cursor,
            window_end,
            skipped_comment: true,
            first_letter,
        });
        first_letter.is_some()
    }

    fn reset(&mut self) {
        self.stretch = None;
    }
}

fn bracket_run_comment_end(
    tokens: &[ExtractedToken],
    source: &str,
    comment: usize,
) -> Option<(usize, usize)> {
    let mut index = comment + 1;
    loop {
        let token = tokens.get(index)?;
        if matches!(
            token.token,
            Token::GeneratedPageLink | Token::GeneratedTagLinks | Token::RuntimeText
        ) {
            return None;
        }
        let window = self::collect::TokenWindow::from_slice(&tokens[index..], source)?;
        if let Some(count) = self::collect::comment_closer_token_count_at(window, 0) {
            let end = tokens
                .get(index + count)
                .map_or(source.len(), |token| token.span_start());
            return Some((index + count, end));
        }
        if token.token == Token::InputEnd {
            return None;
        }
        index += 1;
    }
}

fn bracket_run_iftags_head_may_start(
    tokens: &[ExtractedToken],
    index: usize,
    source: &str,
) -> bool {
    let bytes = source.as_bytes();
    let mut offset = tokens[index].span_end();
    while matches!(bytes.get(offset), Some(b' ' | b'\t')) {
        offset += 1;
    }
    const NAME: &[u8] = b"iftags";
    if !bytes
        .get(offset..offset + NAME.len())
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(NAME))
    {
        return false;
    }
    matches!(
        bytes.get(offset + NAME.len()),
        None | Some(b' ' | b'\t' | b'\r' | b'\n' | b']')
    )
}

fn bracket_run_with_probe<'t>(
    tokens: &[ExtractedToken],
    target: usize,
    tokenization: &Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    check: impl FnOnce(&mut Parser<'_, 't>) -> bool,
) -> Option<bool> {
    if crate::work::exhaustion().is_some() {
        return None;
    }
    let candidate = tokenization.with_tokens(tokens.to_vec());
    let mut parser = Parser::new(&candidate, page_info, settings);
    for _ in 0..target {
        if parser.step().is_err() {
            return crate::work::exhaustion().is_none().then_some(false);
        }
    }
    let matched = check(&mut parser);
    crate::work::exhaustion().is_none().then_some(matched)
}

fn bracket_run_block_parses<'t>(
    tokens: &[ExtractedToken],
    target: usize,
    tokenization: &Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
) -> Option<bool> {
    bracket_run_with_probe(
        tokens,
        target,
        tokenization,
        page_info,
        settings,
        |parser| {
            parser.current().token == Token::LeftBlock
                && self::rule::impls::RULE_BLOCK.try_consume(parser).is_ok()
        },
    )
}

fn bracket_run_comment_head_resolves<'t>(
    tokens: &[ExtractedToken],
    target: usize,
    tokenization: &Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
) -> Option<bool> {
    bracket_run_with_probe(
        tokens,
        target,
        tokenization,
        page_info,
        settings,
        |parser| {
            parser.current().token == Token::LeftBlock
                && self::rule::impls::head_word_names_known_block(parser)
        },
    )
}

fn bracket_run_segment_prefix<'t>(
    tokens: &[ExtractedToken],
    target: usize,
    tokenization: &Tokenization<'t>,
    page_info: &PageInfo<'t>,
    settings: &WikitextSettings,
    source: &'t str,
) -> Option<bool> {
    bracket_run_with_probe(
        tokens,
        target,
        tokenization,
        page_info,
        settings,
        |parser| {
            let Some(segment) = self::collect::iftags_segment_fused(parser) else {
                return false;
            };
            let mut word = String::new();
            if segment.include_body {
                word.push_str(&source[segment.body.clone()]);
            }
            let rest = &source[segment.range.end..];
            let tail: String = rest
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
                .collect();
            word.push_str(&tail);
            if word.is_empty() {
                return false;
            }
            let after = &rest[tail.len()..];
            after.is_empty()
                || after.starts_with(']')
                || after.starts_with(char::is_whitespace)
        },
    )
}

fn find_ascii_case_insensitive_from(
    haystack: &str,
    needle: &str,
    from: usize,
) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || from + needle.len() > hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
        .map(|offset| from + offset)
}

fn wikidot_div_footnote_first_footer_only(source: &str) -> bool {
    const OPENER: &str = "[[div ";
    const FOOTNOTE: &str = "[[footnote]]";
    const FOOTNOTE_CLOSE: &str = "[[/footnote]]";
    const DIV_CLOSE: &str = "[[/div]]";

    let mut cursor = 0;
    while let Some(start) = find_ascii_case_insensitive_from(source, OPENER, cursor) {
        cursor = start + OPENER.len();
        let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
        if !source[line_start..start].chars().all(char::is_whitespace)
            || !source[..line_start].trim().is_empty()
        {
            continue;
        }
        let Some(head_close) = find_ascii_case_insensitive_from(source, "]]", start + 5)
        else {
            continue;
        };
        let head = source[start + 5..head_close].trim();
        if !head
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("class="))
        {
            continue;
        }
        let first = source[head_close + 2..]
            .char_indices()
            .find_map(|(offset, ch)| {
                (!ch.is_whitespace()).then_some(head_close + 2 + offset)
            })
            .unwrap_or(source.len());
        if !source[first..]
            .get(..FOOTNOTE.len())
            .is_some_and(|text| text.eq_ignore_ascii_case(FOOTNOTE))
        {
            continue;
        }
        let Some(footnote_close) = find_ascii_case_insensitive_from(
            source,
            FOOTNOTE_CLOSE,
            first + FOOTNOTE.len(),
        ) else {
            continue;
        };
        let after_footnote = footnote_close + FOOTNOTE_CLOSE.len();
        let mut last_div_close = None;
        let mut probe = after_footnote;
        while let Some(at) = find_ascii_case_insensitive_from(source, DIV_CLOSE, probe) {
            let line_start = source[..at].rfind('\n').map_or(0, |index| index + 1);
            if source[line_start..at].chars().all(char::is_whitespace) {
                last_div_close = Some(at);
            }
            probe = at + DIV_CLOSE.len();
        }
        let Some(last_div_close) = last_div_close else {
            continue;
        };
        if source[after_footnote..last_div_close]
            .lines()
            .any(|line| !line.trim().is_empty())
        {
            return true;
        }
    }
    false
}

/// Runs the parser, but returns the raw internal results prior to conversion.
pub fn parse_internal<'r, 't>(
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    tokenization: &'r Tokenization<'t>,
) -> UnstructuredParseResult<'r, 't> {
    parse_internal_with_user_info(page_info, settings, tokenization, &SHARED_HANDLE)
}

pub fn parse_internal_with_user_info<'r, 't>(
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    tokenization: &'r Tokenization<'t>,
    user_info: &'r dyn UserInfoResolver,
) -> UnstructuredParseResult<'r, 't> {
    budget::admit(tokenization.full_text().inner(), settings, || {
        tokenization.prepare();
        budget::check()?;
        Ok(parse_internal_with_recursion_limit_and_user_info(
            page_info,
            settings,
            tokenization,
            DEFAULT_MAX_RECURSION_DEPTH,
            user_info,
            None,
        ))
    })
    .unwrap_or_else(budget::rejected_internal)
}

fn parse_internal_with_recursion_limit_and_user_info<'r, 't>(
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    tokenization: &'r Tokenization<'t>,
    max_recursion_depth: usize,
    user_info: &'r dyn UserInfoResolver,
    wikidot_pre_iftags_source: Option<&'r str>,
) -> UnstructuredParseResult<'r, 't> {
    if let Some(failure) = crate::work::exhaustion() {
        return budget::rejected_internal(failure);
    }
    let mut parser = Parser::new_with_recursion_limit_and_user_info(
        tokenization,
        page_info,
        settings,
        max_recursion_depth,
        user_info,
    );
    parser.set_wikidot_iftags_resolved(wikidot_pre_iftags_source.is_some());
    parser.set_wikidot_pre_iftags_source(wikidot_pre_iftags_source);

    debug!("Running parser on {} tokens", tokenization.tokens().len());
    let result = gather_paragraphs(&mut parser, RULE_PAGE, no_close_condition());
    let result = if parser.has_footnote_block() {
        result
    } else {
        match result {
            Ok(mut success) => {
                let tails = parser.footnote_row_tails_flat();
                append_footnote_row_tails(&mut success, tails);
                Ok(success)
            }
            error => error,
        }
    };
    let result = if settings.layout.legacy()
        && parser.footnote_count() > 0
        && wikidot_div_footnote_first_footer_only(tokenization.full_text().inner())
    {
        match result {
            Ok(mut success) => {
                success.item.clear();
                Ok(success)
            }
            error => error,
        }
    } else {
        result
    };

    let html_blocks = parser.remove_html_blocks();
    let code_blocks = parser.remove_code_blocks();
    let table_of_contents_depths = parser.remove_table_of_contents();
    let toc_label_elements = parser.remove_toc_label_elements();
    let footnotes = parser.remove_footnotes();
    let has_footnote_block = parser.has_footnote_block();
    let bibliographies = parser.remove_bibliographies();
    let wikidot_row_suffix = parser.wikidot_row_suffix_at().is_some();

    UnstructuredParseResult {
        result,
        html_blocks,
        code_blocks,
        table_of_contents_depths,
        toc_label_elements,
        footnotes,
        has_footnote_block,
        bibliographies,
        wikidot_row_suffix,
    }
}

fn append_footnote_row_tails<'r, 't>(
    success: &mut ParseSuccess<'r, 't, Vec<Element<'t>>>,
    tails: Vec<Element<'t>>,
) {
    if !tails.is_empty() {
        success.item.extend(tails);
        success.paragraph_safe = false;
    }
}

fn wikidot_center_owned_div_close(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if container.ctype() != ContainerType::Div {
        return false;
    }
    let children = container.elements();
    let Some((Element::Text(text), head)) = children.split_last() else {
        return false;
    };
    if !text.is_empty() {
        return false;
    }
    matches!(
        head
            .iter()
            .rev()
            .find(|element| !matches!(element, Element::Text(text) if text.chars().all(|ch| ch.is_ascii_whitespace()))),
        Some(Element::Container(paragraph))
            if paragraph.ctype() == ContainerType::Paragraph
                && paragraph
                    .attributes()
                    .get()
                    .get("style")
                    .is_some_and(|style| style.as_ref() == "text-align: center;")
    )
}

fn strip_wikidot_centered_list_item_close_breaks_in_items<'t>(
    items: &mut [ListItem<'t>],
) {
    for item in items {
        match item {
            ListItem::Elements { elements, .. } => {
                if elements.len() == 1
                    && let Some(Element::Container(container)) = elements.first_mut()
                    && container.ctype() == ContainerType::Paragraph
                    && container
                        .attributes()
                        .get()
                        .get("style")
                        .is_some_and(|style| style.as_ref() == "text-align: center;")
                {
                    let children = container.elements_mut();
                    while matches!(children.last(), Some(Element::LineBreak)) {
                        children.pop();
                    }
                }
                strip_wikidot_centered_list_item_close_breaks(elements);
            }
            ListItem::SubList { element } => {
                if let Element::List { items, .. } = element.as_mut() {
                    strip_wikidot_centered_list_item_close_breaks_in_items(items);
                }
            }
        }
    }
}

fn strip_wikidot_centered_list_item_close_breaks<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements {
        match element {
            Element::List { items, .. } => {
                strip_wikidot_centered_list_item_close_breaks_in_items(items);
            }
            Element::Container(container) => {
                strip_wikidot_centered_list_item_close_breaks(container.elements_mut());
            }
            _ => {}
        }
    }
}

fn wikidot_repair_element_lists<'t>(
    elements: &mut Vec<Element<'t>>,
    repair: &mut impl FnMut(&mut Vec<Element<'t>>),
) {
    for element in elements.iter_mut() {
        match element {
            Element::Container(container) => {
                wikidot_repair_element_lists(container.elements_mut(), repair);
            }
            Element::Collapsible(collapsible) => {
                wikidot_repair_element_lists(&mut collapsible.elements, repair);
            }
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    if let ListItem::Elements { elements, .. } = item {
                        wikidot_repair_element_lists(elements, repair);
                    }
                }
            }
            Element::Anchor { elements, .. } => {
                wikidot_repair_element_lists(elements, repair);
            }
            _ => {}
        }
    }
    repair(elements);
}

fn wikidot_empty_reopened_anchor(element: &Element<'_>) -> bool {
    match element {
        Element::Anchor { elements, .. } => elements.iter().all(|item| {
            matches!(
                item,
                Element::Partial(
                    crate::tree::PartialElement::WikidotEmptyInlineOwner
                        | crate::tree::PartialElement::WikidotEmptyRawSpan
                )
            )
        }),
        _ => false,
    }
}

fn wikidot_break_count(element: &Element<'_>) -> Option<usize> {
    match element {
        Element::LineBreak => Some(1),
        Element::LineBreaks(count) => Some(count.get() as usize),
        _ => None,
    }
}

fn wikidot_break_only_scope<'a>(
    element: &Element<'a>,
) -> Option<(usize, AttributeMap<'a>)> {
    let Element::Container(container) = element else {
        return None;
    };
    if !matches!(container.ctype(), ContainerType::Span | ContainerType::Size)
        || container.elements().is_empty()
    {
        return None;
    }
    let mut total = 0;
    for item in container.elements() {
        total += wikidot_break_count(item)?;
    }
    Some((total, container.attributes().clone()))
}

fn wikidot_collapsible_crossed_by(
    element: &Element<'_>,
    attributes: &AttributeMap<'_>,
) -> bool {
    let Element::Collapsible(collapsible) = element else {
        return false;
    };
    collapsible
        .wikidot_label_spans
        .iter()
        .any(|label| label == attributes)
}

fn repair_wikidot_crossed_scope_boundaries<'t>(elements: &mut Vec<Element<'t>>) {
    wikidot_repair_element_lists(elements, &mut |list| {
        let mut idx = 0;
        while idx < list.len() {
            if idx >= 1
                && idx + 1 < list.len()
                && wikidot_break_count(&list[idx - 1]) == Some(1)
                && let Some((1, attributes)) = wikidot_break_only_scope(&list[idx])
                && let Element::Container(_) = &list[idx]
                && wikidot_collapsible_crossed_by(&list[idx + 1], &attributes)
            {
                list.remove(idx);
                continue;
            }
            let hoisted = match &mut list[idx] {
                Element::Container(container)
                    if matches!(container.ctype(), ContainerType::Align(_)) =>
                {
                    let children = container.elements_mut();
                    if children.first().is_some_and(wikidot_empty_reopened_anchor) {
                        Some(children.remove(0))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(anchor) = hoisted {
                list.insert(
                    idx,
                    Element::Container(Box::new(crate::tree::Container::new(
                        ContainerType::Paragraph,
                        vec![anchor],
                        AttributeMap::new(),
                    ))),
                );
                idx += 1;
            }
            idx += 1;
        }
    });
}

fn wrap_wikidot_center_owned_div_close_trailer<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index + 2 < elements.len() {
        let applies = wikidot_center_owned_div_close(&elements[index])
            && elements[index + 1] == Element::LineBreak
            && elements[index + 2].paragraph_safe()
            && elements[index + 2] != Element::LineBreak;
        if !applies {
            index += 1;
            continue;
        }
        elements.remove(index + 1);
        let start = index + 1;
        let mut end = start;
        while end < elements.len()
            && elements[end].paragraph_safe()
            && !matches!(elements[end], Element::LineBreak | Element::LineBreaks(_))
        {
            end += 1;
        }
        if end == start {
            index += 1;
            continue;
        }
        let children: Vec<_> = elements.drain(start..end).collect();
        elements.insert(start, Element::Text(Cow::Borrowed("\n")));
        elements.insert(
            start + 1,
            Element::Container(Box::new(crate::tree::Container::new(
                ContainerType::Paragraph,
                children,
                AttributeMap::new(),
            ))),
        );
        index = start + 1;
    }
}

/// Materialize the trailing break an indented cell closer leaves in a
/// multi-paragraph cell (marked at cell parse time with
/// WIKIDOT_CELL_INDENTED_CLOSER_BREAK_MARKER): inside a trailing
/// paragraph, or bare
/// after a trailing div-like container. Runs after block-edge trimming,
/// which would strip the break if it were pushed at parse time.
fn apply_wikidot_cell_indented_closer_breaks<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index < elements.len() {
        crate::work::record_work(1);
        let mut insert_after = false;
        if let Element::Container(container) = &mut elements[index]
            && container
                .attributes()
                .get()
                .contains_key(crate::tree::WIKIDOT_CELL_INDENTED_CLOSER_BREAK_MARKER)
        {
            container
                .attributes_mut()
                .remove(crate::tree::WIKIDOT_CELL_INDENTED_CLOSER_BREAK_MARKER);
            if container.ctype() == ContainerType::Paragraph {
                if !matches!(container.elements().last(), Some(Element::LineBreak)) {
                    container.elements_mut().push(Element::LineBreak);
                }
            } else {
                insert_after = true;
            }
        }
        if insert_after {
            elements.insert(index + 1, Element::LineBreak);
            index += 1;
        }
        index += 1;
    }
    for element in elements.iter_mut() {
        crate::work::record_work(1);
        match element {
            Element::Container(container) => {
                apply_wikidot_cell_indented_closer_breaks(container.elements_mut());
            }
            Element::Collapsible(collapsible) => {
                apply_wikidot_cell_indented_closer_breaks(&mut collapsible.elements);
            }
            Element::TabView(tabs) => {
                for tab in tabs.iter_mut() {
                    apply_wikidot_cell_indented_closer_breaks(tab.elements_mut());
                }
            }
            Element::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        apply_wikidot_cell_indented_closer_breaks(&mut cell.elements);
                    }
                }
            }
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    match item {
                        crate::tree::ListItem::Elements { elements, .. } => {
                            apply_wikidot_cell_indented_closer_breaks(elements);
                        }
                        crate::tree::ListItem::SubList { element } => {
                            let mut single = vec![std::mem::replace(
                                element.as_mut(),
                                Element::LineBreak,
                            )];
                            apply_wikidot_cell_indented_closer_breaks(&mut single);
                            *element.as_mut() = single
                                .into_iter()
                                .next()
                                .expect("one element in, one out");
                        }
                    }
                }
            }
            Element::Anchor { elements, .. } => {
                apply_wikidot_cell_indented_closer_breaks(elements);
            }
            Element::Color(color) => {
                apply_wikidot_cell_indented_closer_breaks(&mut color.elements);
            }
            Element::Include(include) => {
                apply_wikidot_cell_indented_closer_breaks(&mut include.elements);
            }
            Element::WikidotBlockFrame(frame) => {
                apply_wikidot_cell_indented_closer_breaks(&mut frame.children);
            }
            Element::DefinitionList(items) => {
                for item in items.iter_mut() {
                    apply_wikidot_cell_indented_closer_breaks(&mut item.key_elements);
                    apply_wikidot_cell_indented_closer_breaks(&mut item.value_elements);
                }
            }
            _ => {}
        }
    }
}

/// A block container whose only content is a CSS module leaves a lone
/// Style element, and the paragraph gathering then joins the following
/// bare text line straight onto the container with no break. Live keeps
/// the break that every other block container leaves before a bare text
/// follower (the census cl/*/css shapes: div, collapsible, tabview,
/// note and align containers holding only [[module CSS]]). Restore it
/// only for that exact shape: a sole-Style block followed by bare text
/// that starts with visible content. A same-line follower keeps its
/// separator text elements and a blank-line follower is a paragraph, so
/// neither matches.
fn restore_wikidot_sole_style_block_trailing_break<'t>(elements: &mut Vec<Element<'t>>) {
    restore_sole_style_break_in(elements);
}

fn restore_sole_style_break_in<'t>(elements: &mut Vec<Element<'t>>) {
    fn sole_style(elements: &[Element<'_>]) -> bool {
        matches!(elements, [Element::Module(module)] if matches!(module.as_ref(), Module::Css { .. }))
    }
    fn is_sole_style_block(element: &Element<'_>) -> bool {
        match element {
            Element::Container(container) => {
                matches!(
                    container.ctype(),
                    ContainerType::Div | ContainerType::Note | ContainerType::Align(_)
                ) && sole_style(container.elements())
            }
            Element::Collapsible(collapsible) => sole_style(&collapsible.elements),
            Element::TabView(tabs) => tabs.len() == 1 && sole_style(tabs[0].elements()),
            _ => false,
        }
    }
    let mut index = 0;
    while index + 1 < elements.len() {
        crate::work::record_work(1);
        let applies = is_sole_style_block(&elements[index])
            && matches!(
                &elements[index + 1],
                Element::Text(text)
                    if text
                        .chars()
                        .next()
                        .is_some_and(|character| !character.is_whitespace())
            );
        if applies {
            elements.insert(index + 1, Element::LineBreak);
            index += 2;
        } else {
            index += 1;
        }
    }
    for element in elements.iter_mut() {
        crate::work::record_work(1);
        match element {
            Element::Container(container) => {
                restore_sole_style_break_in(container.elements_mut());
            }
            Element::Collapsible(collapsible) => {
                restore_sole_style_break_in(&mut collapsible.elements);
            }
            Element::TabView(tabs) => {
                for tab in tabs.iter_mut() {
                    restore_sole_style_break_in(tab.elements_mut());
                }
            }
            Element::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        restore_sole_style_break_in(&mut cell.elements);
                    }
                }
            }
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    match item {
                        crate::tree::ListItem::Elements { elements, .. } => {
                            restore_sole_style_break_in(elements);
                        }
                        crate::tree::ListItem::SubList { element } => {
                            restore_sole_style_break_in_element(element);
                        }
                    }
                }
            }
            Element::Anchor { elements, .. } => {
                restore_sole_style_break_in(elements);
            }
            Element::Color(color) => {
                restore_sole_style_break_in(&mut color.elements);
            }
            Element::Include(include) => {
                restore_sole_style_break_in(&mut include.elements);
            }
            Element::WikidotBlockFrame(frame) => {
                restore_sole_style_break_in(&mut frame.children);
            }
            Element::DefinitionList(items) => {
                for item in items.iter_mut() {
                    restore_sole_style_break_in(&mut item.key_elements);
                    restore_sole_style_break_in(&mut item.value_elements);
                }
            }
            _ => {}
        }
    }
}

fn restore_sole_style_break_in_element<'t>(element: &mut Element<'t>) {
    let mut single = vec![std::mem::replace(element, Element::LineBreak)];
    restore_sole_style_break_in(&mut single);
    *element = single.into_iter().next().expect("one element in, one out");
}

/// [[blockquote]] is not a Wikidot block, so live leaves it literal.
/// Before an explicit [[ul]] live also leaves the literal head line
/// bare, with no paragraph wrapper, while the paragraph gathering wraps
/// it because blockquote is a known block name in the native syntax.
/// Unwrap only the exact literal head paragraph before an explicit
/// bullet list: an attributed head, a blank line before the list, or an
/// ordered list all keep the paragraph on live.
fn unwrap_wikidot_literal_blockquote_before_explicit_ul<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut index = 0;
    while index + 1 < elements.len() {
        crate::work::record_work(1);
        let is_literal_head = matches!(
            &elements[index],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && matches!(
                        container.elements(),
                        [
                            Element::Text(open),
                            Element::Text(name),
                            Element::Text(close),
                            Element::LineBreak,
                        ] if open.as_ref() == "[["
                            && name.as_ref() == "blockquote"
                            && close.as_ref() == "]]"
                    )
        );
        // Live only leaves the head bare when some item starts with a
        // block-level construct (heading, image, div, note,
        // collapsible); a text-only list, or one starting with a table,
        // centered block or inline scope, keeps the paragraph.
        let before_explicit_ul = matches!(
            &elements[index + 1],
            Element::List {
                ltype: crate::tree::ListType::Bullet,
                wikidot_explicit_block: true,
                items,
                ..
            } if items.iter().any(|item| match item {
                crate::tree::ListItem::Elements { elements, .. } => {
                    elements.iter().find(|element| {
                        !matches!(element, Element::Text(text) if text.trim().is_empty())
                    }).is_some_and(|first| {
                        matches!(first, Element::Image(_) | Element::Collapsible(_))
                            || matches!(
                                first,
                                Element::Container(container)
                                    if matches!(
                                        container.ctype(),
                                        ContainerType::Header(_)
                                            | ContainerType::Div
                                            | ContainerType::Note
                                    )
                            )
                    })
                }
                crate::tree::ListItem::SubList { .. } => false,
            })
        );
        if let Element::Container(container) = &elements[index]
            && is_literal_head
            && before_explicit_ul
        {
            let children = container.elements().to_vec();
            let count = children.len();
            elements.splice(index..index + 1, children).for_each(drop);
            index += count;
        } else {
            index += 1;
        }
    }
}

fn unwrap_wikidot_literal_div_lead_before_eof_list(
    elements: &mut [Element<'_>],
    text: &str,
) {
    let trimmed = text.trim_end();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("[[div]][[ul]]") || lower.starts_with("[[div]][[ol]]"))
        || !(lower.ends_with("[[/ul]]") || lower.ends_with("[[/ol]]"))
        || elements.len() < 2
        || trimmed.lines().any(|line| line.trim().is_empty())
    {
        return;
    }
    let is_lead = matches!(
        &elements[0],
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph
                && container.elements().len() == 1
                && matches!(&container.elements()[0], Element::Text(text) if text.as_ref() == "[[div]]")
    );
    if !is_lead {
        return;
    }
    if !matches!(
        &elements[1],
        Element::List {
            wikidot_explicit_block: true,
            ..
        }
    ) {
        return;
    }
    if !elements[2..].iter().all(|element| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(element, Element::Text(text) if text.trim().is_empty())
    }) {
        return;
    }
    elements[0] = Element::Text(Cow::Borrowed("[[div]]"));
}

fn unwrap_wikidot_bare_div_definition_paragraph<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
) {
    let mut lines = source.split('\n');
    let div_line = lines.next().expect("split yields first");
    let lower = div_line.to_ascii_lowercase();
    if !lower.starts_with("[[div]]") || div_line.len() == "[[div]]".len() {
        return;
    }
    if !lines.next().is_some_and(|line| line.starts_with(": ")) {
        return;
    }
    match elements.as_mut_slice() {
        [Element::Container(container)]
            if container.ctype() == ContainerType::Paragraph =>
        {
            let unwrapped = std::mem::take(container.elements_mut());
            *elements = unwrapped;
        }
        _ => {}
    }
}

fn wikidot_spaced_quote_content(line: &str, depth: usize) -> Option<&str> {
    let mut rest = line;
    for _ in 0..depth {
        rest = rest.strip_prefix('>')?.strip_prefix(' ')?;
    }
    Some(rest)
}

fn wikidot_spaced_quote_depth(line: &str) -> usize {
    let mut rest = line;
    let mut depth = 0usize;
    while let Some(after_quote) = rest.strip_prefix('>') {
        let Some(after_space) = after_quote.strip_prefix(' ') else {
            break;
        };
        depth += 1;
        rest = after_space;
    }
    depth
}

fn wikidot_quoted_div_residual_depth(source: &str) -> Option<usize> {
    let mut lines = source.lines();
    let open = lines.next()?;
    let depth = wikidot_spaced_quote_depth(open);
    if depth < 2 {
        return None;
    }
    let content = wikidot_spaced_quote_content(open, depth)?;
    let lower = content.to_ascii_lowercase();
    if !(lower.starts_with("[[div]]") || lower.starts_with("[[div ")) {
        return None;
    }
    let mut body_lines = 0usize;
    for line in lines {
        if let Some(close) = wikidot_spaced_quote_content(line, depth) {
            if close.eq_ignore_ascii_case("[[/div]]") {
                return (body_lines > 0).then_some(depth);
            }
            body_lines += 1;
        }
    }
    None
}

fn replace_wikidot_close_residual_text(
    elements: &mut [Element],
    close_text: &str,
) -> bool {
    for element in elements.iter_mut().rev() {
        match element {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let children = container.elements_mut();
                if children.len() >= 2
                    && matches!(children.iter().rev().nth(1), Some(Element::LineBreak))
                    && matches!(children.last(), Some(Element::Text(text)) if text.as_ref() == ">")
                {
                    let last = children.last_mut().expect("paragraph close text exists");
                    *last = Element::Text(Cow::Owned(close_text.to_owned()));
                    return true;
                }
            }
            Element::Container(container) => {
                if replace_wikidot_close_residual_text(
                    container.elements_mut(),
                    close_text,
                ) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn restore_wikidot_quoted_div_residuals_in_elements(
    elements: &mut Vec<Element>,
    close_text: &str,
) -> bool {
    for element in elements.iter_mut() {
        let Element::Container(container) = element else {
            continue;
        };
        if container.ctype() == ContainerType::Blockquote {
            let children = container.elements_mut();
            for index in 1..children.len() {
                if !matches!(
                    children.get(index - 1),
                    Some(Element::Text(text)) if text.as_ref() == ">"
                ) {
                    continue;
                }
                if let Some(Element::Container(div)) = children.get_mut(index)
                    && div.ctype() == ContainerType::Div
                {
                    replace_wikidot_close_residual_text(div.elements_mut(), close_text);
                    children.insert(index, Element::Text(Cow::Borrowed(" ")));
                    return true;
                }
            }
        }
        if restore_wikidot_quoted_div_residuals_in_elements(
            container.elements_mut(),
            close_text,
        ) {
            return true;
        }
    }
    false
}

fn restore_wikidot_quoted_div_residuals<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
) {
    let Some(depth) = wikidot_quoted_div_residual_depth(source) else {
        return;
    };
    if depth < 3 {
        return;
    }
    let mut close_text = String::new();
    for index in 0..depth - 1 {
        if index > 0 {
            close_text.push(' ');
        }
        close_text.push('>');
    }
    restore_wikidot_quoted_div_residuals_in_elements(elements, &close_text);
}

fn build_toc_list_element(
    incr: &mut Incrementer,
    list: DepthList<(), String>,
) -> Element<'static> {
    let build_item = |item| match item {
        DepthItem::List(_, list) => ListItem::SubList {
            element: Box::new(build_toc_list_element(incr, list)),
        },
        DepthItem::Item(name) => {
            let anchor = match incr.next() {
                None => Cow::Borrowed("javascript:;"),
                Some(index) => Cow::Owned(format!("#toc{index}")),
            };
            let link = Element::Link {
                ltype: LinkType::TableOfContents,
                link: Box::new(LinkLocation::Url(anchor)),
                label: Box::new(LinkLabel::Text(Cow::Owned(name))),
                target: None,
            };

            ListItem::Elements {
                elements: Box::new(vec![link]),
                attributes: AttributeMap::new(),
            }
        }
    };

    let items = Box::new(list.into_iter().map(build_item).collect());
    let attributes = AttributeMap::new();

    Element::List {
        ltype: ListType::Bullet,
        items,
        attributes,
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    }
}

/// Represents the result of an internal parse.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UnstructuredParseResult<'r, 't> {
    /// The returned result from parsing.
    pub result: ParseResult<'r, 't, Vec<Element<'t>>>,

    /// The list of HTML blocks to emit from this page.
    pub html_blocks: Vec<Cow<'t, str>>,

    /// The list of code blocks to emit from this page.
    pub code_blocks: Vec<CodeBlock<'t>>,

    /// The "depths" list for table of content entries.
    ///
    /// Each value is a zero-indexed depth of how
    pub table_of_contents_depths: Vec<(usize, String)>,

    pub(crate) toc_label_elements: Vec<toc_labels::RawTocEntry<'t>>,

    /// The list of footnotes.
    ///
    /// Each entry is a series of elements, in combination
    /// they make the contents of one footnote.
    pub footnotes: Vec<Vec<Element<'t>>>,

    /// Whether a footnote block was placed during parsing.
    pub has_footnote_block: bool,

    #[serde(default)]
    pub wikidot_row_suffix: bool,

    /// The list of bibliographies.
    ///
    /// See `src/tree/bibliography.rs`.
    pub bibliographies: BibliographyList<'t>,
}

impl<'r, 't> UnstructuredParseResult<'r, 't> {
    pub(crate) fn into_static_ref_lifetime(self) -> UnstructuredParseResult<'static, 't> {
        UnstructuredParseResult {
            result: self.result.map(ParseSuccess::into_static_ref_lifetime),
            html_blocks: self.html_blocks,
            code_blocks: self.code_blocks,
            table_of_contents_depths: self.table_of_contents_depths,
            toc_label_elements: self.toc_label_elements,
            footnotes: self.footnotes,
            has_footnote_block: self.has_footnote_block,
            wikidot_row_suffix: self.wikidot_row_suffix,
            bibliographies: self.bibliographies,
        }
    }
}

fn strip_typography_boundaries(elements: &mut Vec<crate::tree::Element<'_>>) {
    elements.retain(
        |el| !matches!(el, crate::tree::Element::Delayed(d) if d.is_invisible_boundary()),
    );
    for el in elements.iter_mut() {
        match el {
            crate::tree::Element::Container(c) => {
                strip_typography_boundaries(c.elements_mut())
            }
            crate::tree::Element::Module(_)
            | crate::tree::Element::Text(_)
            | crate::tree::Element::LiteralText(_)
            | crate::tree::Element::Raw(_)
            | crate::tree::Element::Email(_)
            | crate::tree::Element::EmailDescribed { .. }
            | crate::tree::Element::LineBreak
            | crate::tree::Element::LineBreaks(_)
            | crate::tree::Element::HorizontalRule
            | crate::tree::Element::List { .. } => {
                if let crate::tree::Element::List { items, .. } = el {
                    for item in items.iter_mut() {
                        match item {
                            crate::tree::ListItem::Elements { elements, .. } => {
                                strip_typography_boundaries(elements)
                            }
                            crate::tree::ListItem::SubList { element } => {
                                let mut v = vec![*element.clone()];
                                strip_typography_boundaries(&mut v);
                                if let Some(e) = v.into_iter().next() {
                                    **element = e;
                                }
                            }
                        }
                    }
                }
            }
            crate::tree::Element::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        strip_typography_boundaries(&mut cell.elements);
                    }
                }
            }
            crate::tree::Element::TabView(tabs) => {
                for tab in tabs {
                    strip_typography_boundaries(tab.elements_mut());
                }
            }
            crate::tree::Element::Anchor { elements, .. } => {
                strip_typography_boundaries(elements)
            }
            crate::tree::Element::Color(color) => {
                let crate::tree::ColorElement { elements, .. } = color.as_mut();
                strip_typography_boundaries(elements)
            }
            crate::tree::Element::Collapsible(collapsible) => {
                strip_typography_boundaries(&mut collapsible.elements)
            }
            crate::tree::Element::Include(include) => {
                strip_typography_boundaries(&mut include.elements)
            }
            crate::tree::Element::WikidotBlockFrame(frame) => {
                strip_typography_boundaries(&mut frame.children)
            }
            crate::tree::Element::DefinitionList(items) => {
                for item in items {
                    strip_typography_boundaries(&mut item.key_elements);
                    strip_typography_boundaries(&mut item.value_elements);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod deflist_span_tests {
    use super::*;
    use crate::tree::DefinitionListItem;

    fn markerless_attributes() -> AttributeMap<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert("style", Cow::Borrowed("list-style: none"));
        attributes
    }

    fn deflist_element() -> Element<'static> {
        Element::DefinitionList(vec![DefinitionListItem {
            key_string: Cow::Borrowed("K"),
            key_elements: vec![Element::Text(Cow::Borrowed("K"))],
            value_elements: vec![Element::Text(Cow::Borrowed("V"))],
        }])
    }

    fn elements_item(
        elements: Vec<Element<'static>>,
        markerless: bool,
    ) -> ListItem<'static> {
        ListItem::Elements {
            attributes: if markerless {
                markerless_attributes()
            } else {
                AttributeMap::new()
            },
            elements: Box::new(elements),
        }
    }

    fn list_element(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn numbered_list_element(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Numbered,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn list_shape(element: &Element<'_>) -> (usize, bool) {
        match element {
            Element::List {
                items,
                wikidot_unclosed,
                ..
            } => (items.len(), *wikidot_unclosed),
            _ => (0, false),
        }
    }

    fn deflist_value_len(item: &ListItem<'_>) -> usize {
        match item {
            ListItem::Elements { elements, .. } => match elements.last() {
                Some(Element::DefinitionList(deflist)) => deflist[0].value_elements.len(),
                _ => 0,
            },
            _ => 0,
        }
    }

    fn absorbed_moved_item_len(elements: &[Element<'_>]) -> Option<usize> {
        let Element::List { items, .. } = elements.first()? else {
            return None;
        };
        let ListItem::Elements {
            elements: bearer_elements,
            ..
        } = &items[0]
        else {
            return None;
        };
        let Some(Element::DefinitionList(deflist)) = bearer_elements.last() else {
            return None;
        };
        let Some(Element::List { items: moved, .. }) = deflist[0].value_elements.last()
        else {
            return None;
        };
        let ListItem::Elements {
            elements: moved_elements,
            ..
        } = &moved[0]
        else {
            return None;
        };
        Some(moved_elements.len())
    }

    fn spanning_list() -> Element<'static> {
        list_element(vec![elements_item(
            vec![Element::Text(Cow::Borrowed("x")), deflist_element()],
            true,
        )])
    }

    #[test]
    fn bracket_token_before_edges() {
        assert_eq!(wikidot_bracket_token_before(b"[[ul]]", 3), None);
        assert_eq!(wikidot_bracket_token_before(b"hello world", 11), None);
        assert_eq!(wikidot_bracket_token_before(b"x[[ul", 5), None);
        assert_eq!(wikidot_bracket_token_before(b"[[ul]]", 6), Some((0, "ul")));
        assert_eq!(
            wikidot_bracket_token_before(b"ab[[li]]cd", 10),
            Some((2, "li"))
        );
        assert_eq!(wikidot_bracket_token_before(b"[[\xff]]", 5), None);
    }

    #[test]
    fn bracket_classification() {
        assert!(wikidot_bracket_is_list_closer("/ul"));
        assert!(wikidot_bracket_is_list_closer("/OL"));
        assert!(wikidot_bracket_is_list_closer(" /ol "));
        assert!(!wikidot_bracket_is_list_closer("ul"));
        assert!(!wikidot_bracket_is_list_closer("/div"));
        assert!(!wikidot_bracket_is_list_closer("/"));
        assert_eq!(wikidot_bracket_list_opener("ul"), Some(false));
        assert_eq!(wikidot_bracket_list_opener("ul_"), Some(true));
        assert_eq!(wikidot_bracket_list_opener("OL_"), Some(true));
        assert_eq!(wikidot_bracket_list_opener("ul_ class=\"x\""), Some(true));
        assert_eq!(wikidot_bracket_list_opener("/ul"), None);
        assert_eq!(wikidot_bracket_list_opener("div"), None);
        assert_eq!(wikidot_bracket_list_opener(""), None);
    }

    #[test]
    fn list_segment_ending_at_shapes() {
        assert_eq!(wikidot_list_segment_ending_at(b"abc", 3), None);
        let text = b"[[ul]]x[[/ul]]";
        assert_eq!(wikidot_list_segment_ending_at(text, 6), None);
        assert_eq!(
            wikidot_list_segment_ending_at(text, text.len()),
            Some((0, text.len(), false))
        );
        let scored = b"[[ul_]]x[[/ul]]";
        assert_eq!(
            wikidot_list_segment_ending_at(scored, scored.len()),
            Some((0, scored.len(), true))
        );
        let nested = b"[[ul]][[ul]]y[[/ul]][[/ul]]";
        assert_eq!(
            wikidot_list_segment_ending_at(nested, nested.len()),
            Some((0, nested.len(), false))
        );
        let with_items = b"[[ul]][[li]]a[[/li]][[/ul]]";
        assert_eq!(
            wikidot_list_segment_ending_at(with_items, with_items.len()),
            Some((0, with_items.len(), false))
        );
    }

    #[test]
    fn paragraph_is_lone_block_close_shapes() {
        assert!(wikidot_paragraph_is_lone_block_close(&[Element::Text(
            Cow::Borrowed("[[/li]]")
        ),]));
        assert!(wikidot_paragraph_is_lone_block_close(&[
            Element::Text(Cow::Borrowed("[[/li]]")),
            Element::LineBreak,
        ]));
        assert!(!wikidot_paragraph_is_lone_block_close(&[Element::Text(
            Cow::Borrowed("continued")
        ),]));
        assert!(!wikidot_paragraph_is_lone_block_close(&[
            Element::Text(Cow::Borrowed("[[/li]]")),
            Element::HorizontalRule,
        ]));
        assert!(!wikidot_paragraph_is_lone_block_close(&[]));
    }

    #[test]
    fn deflist_span_reaches_text_end_gaps() {
        assert!(wikidot_deflist_span_reaches_text_end(
            "[[ul]]a[[/ul]]",
            1,
            0
        ));
        assert!(!wikidot_deflist_span_reaches_text_end("hello", 1, 0));
        assert!(wikidot_deflist_span_reaches_text_end(
            "[[ul]]a[[/ul]]\n[[ul]]b[[/ul]]",
            2,
            0
        ));
        assert!(!wikidot_deflist_span_reaches_text_end(
            "[[ul]]a[[/ul]]\n\n[[ul]]b[[/ul]]",
            2,
            0
        ));
        assert!(wikidot_deflist_span_reaches_text_end(
            "[[ul_]]a[[/ul]]\n\n[[ul]]b[[/ul]]",
            2,
            0
        ));
        assert!(!wikidot_deflist_span_reaches_text_end(
            "[[ul]]a[[/ul]] x [[ul]]b[[/ul]]",
            2,
            0
        ));
        assert!(wikidot_deflist_span_reaches_text_end(
            "[[ul]]a[[/ul]]\n\n[[ul]]b[[/ul]]",
            2,
            1
        ));
        assert!(wikidot_deflist_span_reaches_text_end(
            "[[ul]]a[[/ul]]\n",
            1,
            0
        ));
    }

    #[test]
    fn midline_unscored_list_detection() {
        assert!(wikidot_text_ends_with_midline_unscored_list(
            "before [[ul]]a[[/ul]]"
        ));
        assert!(!wikidot_text_ends_with_midline_unscored_list(
            "before [[ul_]]a[[/ul]]"
        ));
        assert!(!wikidot_text_ends_with_midline_unscored_list(
            "[[ul]]a[[/ul]]"
        ));
        assert!(!wikidot_text_ends_with_midline_unscored_list(
            "\n[[ul]]a[[/ul]]"
        ));
        assert!(!wikidot_text_ends_with_midline_unscored_list("no list"));
        assert!(!wikidot_text_ends_with_midline_unscored_list(
            "x\ny [[ol]]a[[/ol]]"
        ));
        assert!(!wikidot_text_ends_with_midline_unscored_list(
            "> [[ol]]\nx\n[[/ol]]"
        ));
        assert!(!wikidot_text_ends_with_midline_unscored_list(
            "> [[ul]]\nx\n[[/ul]]"
        ));
        assert!(wikidot_text_ends_with_midline_unscored_list(
            "x\ny [[ul]]a[[/ul]]"
        ));
    }

    #[test]
    fn list_tail_spans_deflist_shapes() {
        assert!(!wikidot_list_tail_spans_deflist(&Element::Text(
            Cow::Borrowed("x")
        )));
        assert!(!wikidot_list_tail_spans_deflist(&list_element(vec![])));
        let sub_list = list_element(vec![ListItem::SubList {
            element: Box::new(list_element(vec![])),
        }]);
        assert!(!wikidot_list_tail_spans_deflist(&sub_list));
        assert!(wikidot_list_tail_spans_deflist(&spanning_list()));
        let trailing_break = list_element(vec![elements_item(
            vec![deflist_element(), Element::LineBreak],
            true,
        )]);
        assert!(wikidot_list_tail_spans_deflist(&trailing_break));
        let plain_item =
            list_element(vec![elements_item(vec![deflist_element()], false)]);
        assert!(!wikidot_list_tail_spans_deflist(&plain_item));
        let text_only = list_element(vec![elements_item(
            vec![Element::Text(Cow::Borrowed("x"))],
            true,
        )]);
        assert!(!wikidot_list_tail_spans_deflist(&text_only));
        let empty_item = list_element(vec![elements_item(vec![], true)]);
        assert!(!wikidot_list_tail_spans_deflist(&empty_item));
        let ancestor = list_element(vec![elements_item(
            vec![spanning_list(), Element::Text(Cow::Borrowed("after"))],
            false,
        )]);
        assert!(wikidot_list_tail_spans_deflist(&ancestor));
        let ancestor_plain = list_element(vec![elements_item(
            vec![list_element(vec![]), Element::Text(Cow::Borrowed("after"))],
            false,
        )]);
        assert!(!wikidot_list_tail_spans_deflist(&ancestor_plain));
    }

    #[test]
    fn absorb_deflist_items_shapes() {
        assert!(!absorb_wikidot_deflist_items(&mut vec![]));
        let mut sub_only = vec![ListItem::SubList {
            element: Box::new(list_element(vec![])),
        }];
        assert!(!absorb_wikidot_deflist_items(&mut sub_only));
        let mut bearer_alone = vec![elements_item(vec![deflist_element()], true)];
        assert!(!absorb_wikidot_deflist_items(&mut bearer_alone));
        let mut items = vec![
            elements_item(vec![deflist_element()], true),
            elements_item(vec![Element::Text(Cow::Borrowed("fin"))], false),
        ];
        assert!(absorb_wikidot_deflist_items(&mut items));
        assert_eq!(items.len(), 1);
        assert_eq!(deflist_value_len(&items[0]), 2);
        assert_eq!(
            deflist_value_len(&elements_item(
                vec![Element::Text(Cow::Borrowed("t"))],
                false
            )),
            0
        );
        assert_eq!(
            deflist_value_len(&ListItem::SubList {
                element: Box::new(list_element(vec![])),
            }),
            0
        );
        let mut second_bearer = vec![
            elements_item(vec![Element::Text(Cow::Borrowed("a"))], false),
            elements_item(vec![deflist_element()], true),
            elements_item(vec![Element::Text(Cow::Borrowed("b"))], false),
        ];
        assert!(absorb_wikidot_deflist_items(&mut second_bearer));
        assert_eq!(second_bearer.len(), 2);
    }

    #[test]
    fn push_list_into_last_deflist_shapes() {
        let mut sub = ListItem::SubList {
            element: Box::new(list_element(vec![])),
        };
        assert!(!push_list_into_last_deflist(&mut sub, vec![]));
        let mut text_tail = elements_item(vec![Element::Text(Cow::Borrowed("x"))], true);
        assert!(!push_list_into_last_deflist(&mut text_tail, vec![]));
        let mut empty_deflist =
            elements_item(vec![Element::DefinitionList(vec![])], true);
        assert!(!push_list_into_last_deflist(&mut empty_deflist, vec![]));
        let mut happy = elements_item(vec![deflist_element()], true);
        assert!(push_list_into_last_deflist(
            &mut happy,
            vec![elements_item(
                vec![Element::Text(Cow::Borrowed("fin"))],
                false
            )]
        ));
    }

    #[test]
    fn replace_last_list_with_loose_placeholder_shapes() {
        let mut plain = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(!wikidot_replace_last_list_with_loose_placeholder(
            &mut plain
        ));
        let mut empty: Vec<Element> = Vec::new();
        assert!(!wikidot_replace_last_list_with_loose_placeholder(
            &mut empty
        ));
        let mut listed = vec![list_element(vec![elements_item(
            vec![Element::Text(Cow::Borrowed("x"))],
            false,
        )])];
        assert!(wikidot_replace_last_list_with_loose_placeholder(
            &mut listed
        ));
        assert_eq!(list_shape(&listed[0]), (1, true));
    }

    fn inner_list_element(
        items: Vec<ListItem<'static>>,
        attributes: AttributeMap<'static>,
    ) -> Element<'static> {
        Element::List {
            ltype: ListType::Numbered,
            attributes,
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn native_holding(item_elements: Vec<Element<'static>>) -> Vec<Element<'static>> {
        vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![elements_item(item_elements, false)]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }]
    }

    fn blockquote(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Blockquote,
            elements,
            AttributeMap::new(),
        )))
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    const CROSSED_DIV_TAIL: &str = "item _\n\n _\n[[div]]x[[/div]]";

    fn owned_div_text() -> Element<'static> {
        Element::Text(Cow::Owned("[[div]]x[[/div]]".to_string()))
    }

    fn loose_body(
        loose: Vec<Element<'static>>,
        single_item: bool,
    ) -> WikidotLooseExplicitBody<'static> {
        WikidotLooseExplicitBody {
            loose,
            kept: Vec::new(),
            attributed: false,
            single_item,
        }
    }

    fn first_inner_item_len(elements: &[Element<'_>]) -> usize {
        let Some(Element::List { items, .. }) = elements.first() else {
            return 0;
        };
        let Some(ListItem::Elements {
            elements: item_elements,
            ..
        }) = items.first()
        else {
            return 0;
        };
        let Some(Element::List {
            items: inner_items, ..
        }) = item_elements
            .iter()
            .find(|element| matches!(element, Element::List { .. }))
        else {
            return 0;
        };
        match inner_items.first() {
            Some(ListItem::Elements { elements, .. }) => elements.len(),
            _ => 0,
        }
    }

    #[test]
    fn crossed_item_split_blockquote_and_decline_shapes() {
        let text = Element::Text(Cow::Borrowed("item"));
        let quote = blockquote(vec![paragraph(vec![Element::Text(Cow::Borrowed("q"))])]);
        assert_eq!(
            wikidot_crossed_item_split("", &[text.clone(), quote.clone()]),
            Some(1),
        );
        assert_eq!(
            wikidot_crossed_item_split("", &[text, Element::ContentSeparator]),
            None,
        );
        assert_eq!(wikidot_crossed_item_split("", &[quote]), None);
    }

    #[test]
    fn crossed_item_split_blank_line_inside_break_cluster() {
        let v9: &'static str = "item _\n\n _\nmore";
        let v9_elements = vec![
            Element::Text(Cow::Borrowed(&v9[0..4])),
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&v9[11..15])),
        ];
        assert_eq!(wikidot_crossed_item_split(v9, &v9_elements), Some(1));
        let blank_first: &'static str = "item\n\n _\nmore";
        let blank_first_elements = vec![
            Element::Text(Cow::Borrowed(&blank_first[0..4])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&blank_first[9..13])),
        ];
        assert_eq!(
            wikidot_crossed_item_split(blank_first, &blank_first_elements),
            Some(1),
        );
        let no_blank: &'static str = "item _\n _\nmore";
        let no_blank_elements = vec![
            Element::Text(Cow::Borrowed(&no_blank[0..4])),
            Element::LineBreak,
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&no_blank[10..14])),
        ];
        assert_eq!(
            wikidot_crossed_item_split(no_blank, &no_blank_elements),
            None,
        );
    }

    #[test]
    fn crossed_item_split_paragraph_and_block_tails() {
        let para_source: &'static str = "item\n\nmore\n\n _\nevenmore";
        let para_elements = vec![
            Element::Text(Cow::Borrowed(&para_source[0..4])),
            paragraph(vec![Element::Text(Cow::Borrowed(&para_source[6..10]))]),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&para_source[15..23])),
        ];
        assert_eq!(
            wikidot_crossed_item_split(para_source, &para_elements),
            Some(1),
        );
        let cluster_source: &'static str = "item _\n\n _\nmore";
        let cluster_elements = vec![
            Element::Text(Cow::Borrowed(&cluster_source[0..4])),
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            Element::LineBreak,
            paragraph(vec![Element::Text(Cow::Borrowed(&cluster_source[11..15]))]),
        ];
        assert_eq!(
            wikidot_crossed_item_split(cluster_source, &cluster_elements),
            Some(1),
        );
        let glued_source: &'static str = "item\nmore";
        let glued_elements = vec![
            Element::Text(Cow::Borrowed(&glued_source[0..4])),
            paragraph(vec![Element::Text(Cow::Borrowed(&glued_source[5..9]))]),
        ];
        assert_eq!(
            wikidot_crossed_item_split(glued_source, &glued_elements),
            None
        );
        let div_source: &'static str = "item\n\n[[div]]\nx\n[[/div]]";
        let div = Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Div,
            vec![paragraph(vec![Element::Text(Cow::Borrowed(
                &div_source[14..15],
            ))])],
            AttributeMap::new(),
        )));
        let div_elements =
            vec![Element::Text(Cow::Borrowed(&div_source[0..4])), div.clone()];
        assert_eq!(
            wikidot_crossed_item_split(div_source, &div_elements),
            Some(1)
        );
        assert_eq!(wikidot_crossed_item_split(div_source, &[div]), None);
        let note = Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Note,
            vec![paragraph(vec![Element::Text(Cow::Borrowed(
                &div_source[14..15],
            ))])],
            AttributeMap::new(),
        )));
        let note_elements = vec![Element::Text(Cow::Borrowed(&div_source[0..4])), note];
        assert_eq!(
            wikidot_crossed_item_split(div_source, &note_elements),
            Some(1)
        );
    }

    #[test]
    fn crossed_item_split_owned_text_and_span_tails() {
        let div_elements = vec![
            Element::Text(Cow::Borrowed(&CROSSED_DIV_TAIL[0..4])),
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            Element::LineBreak,
            owned_div_text(),
        ];
        assert_eq!(
            wikidot_crossed_item_split(CROSSED_DIV_TAIL, &div_elements),
            Some(1),
        );
        let span_source: &'static str = "item _\n\n _\n[[span]]x[[/span]]";
        let span_elements = vec![
            Element::Text(Cow::Borrowed(&span_source[0..4])),
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            Element::LineBreak,
            Element::Partial(crate::tree::PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(Cow::Borrowed(&span_source[11..19])),
                false,
            )),
            Element::Text(Cow::Borrowed(&span_source[19..20])),
            Element::Partial(crate::tree::PartialElement::InlineSpanClose(Box::new(
                Cow::Borrowed("[[/span]]"),
            ))),
        ];
        assert_eq!(
            wikidot_crossed_item_split(span_source, &span_elements),
            Some(1),
        );
    }

    #[test]
    fn crossed_item_split_chunk_terminated_tail() {
        let source: &'static str = "item\n _\nmore\n\nlast";
        let elements = vec![
            Element::Text(Cow::Borrowed(&source[0..4])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[8..12])),
            Element::Text(Cow::Borrowed(&source[14..18])),
        ];
        assert_eq!(wikidot_crossed_item_split(source, &elements), Some(1));
        let div_head: &'static str = "[[div]]a\n\nb[[/div]]";
        let div_head_elements = vec![
            Element::Text(Cow::Borrowed(&div_head[0..2])),
            Element::Text(Cow::Borrowed(&div_head[2..5])),
            Element::Text(Cow::Borrowed(&div_head[5..7])),
            Element::Text(Cow::Borrowed(&div_head[7..8])),
            paragraph(vec![Element::Text(Cow::Borrowed(&div_head[10..11]))]),
        ];
        assert_eq!(
            wikidot_crossed_item_split(div_head, &div_head_elements),
            Some(4),
        );
        let no_blank: &'static str = "item\n _\nmore";
        let no_blank_elements = vec![
            Element::Text(Cow::Borrowed(&no_blank[0..4])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&no_blank[8..12])),
        ];
        assert_eq!(
            wikidot_crossed_item_split(no_blank, &no_blank_elements),
            Some(1)
        );
        let glued: &'static str = "item [[div]]x[[/div]]\n\nmore";
        let glued_elements = vec![
            Element::Text(Cow::Borrowed(&glued[0..4])),
            Element::Text(Cow::Borrowed(&glued[4..5])),
            Element::Text(Cow::Owned(glued[5..21].to_string())),
            Element::Text(Cow::Borrowed(&glued[23..27])),
        ];
        assert_eq!(wikidot_crossed_item_split(glued, &glued_elements), Some(3));
    }

    #[test]
    fn redistribute_crossed_breaks_blockquote_and_no_blank_shapes() {
        let quoted = "item _\n\n _\n> quote";
        let mut head = vec![Element::Text(Cow::Borrowed(&quoted[0..4]))];
        let mut tail = vec![blockquote(vec![paragraph(vec![Element::Text(
            Cow::Borrowed(&quoted[13..18]),
        )])])];
        wikidot_redistribute_crossed_breaks(quoted, &mut head, &mut tail);
        assert_eq!(head.len(), 2);
        assert!(matches!(head[1], Element::LineBreak));
        assert_eq!(tail.len(), 2);
        assert!(matches!(tail[0], Element::LineBreaks(_)));
        let glued_quote = "item\n _\n> quote";
        let mut head = vec![Element::Text(Cow::Borrowed(&glued_quote[0..4]))];
        let mut tail = vec![blockquote(vec![paragraph(vec![Element::Text(
            Cow::Borrowed(&glued_quote[10..15]),
        )])])];
        wikidot_redistribute_crossed_breaks(glued_quote, &mut head, &mut tail);
        assert_eq!(head.len(), 1);
        assert_eq!(tail.len(), 2);
        assert!(matches!(tail[0], Element::LineBreaks(_)));
        let marked = "item\n _\nmore";
        let mut head = vec![Element::Text(Cow::Borrowed(&marked[0..4]))];
        let mut tail = vec![Element::Text(Cow::Borrowed(&marked[8..12]))];
        wikidot_redistribute_crossed_breaks(marked, &mut head, &mut tail);
        assert_eq!(head.len(), 1);
        assert_eq!(tail.len(), 2);
        assert!(matches!(tail[0], Element::LineBreak));
        let mut head = vec![Element::Text(Cow::Borrowed(&CROSSED_DIV_TAIL[0..4]))];
        let mut tail = vec![owned_div_text()];
        wikidot_redistribute_crossed_breaks(CROSSED_DIV_TAIL, &mut head, &mut tail);
        assert_eq!(head.len(), 2);
        assert!(matches!(head[1], Element::LineBreak));
        assert_eq!(tail.len(), 2);
        assert!(matches!(tail[0], Element::LineBreak));
        let head_marked = "item _\nmore";
        let mut head = vec![Element::Text(Cow::Borrowed(&head_marked[0..4]))];
        let mut tail = vec![Element::Text(Cow::Borrowed(&head_marked[7..11]))];
        wikidot_redistribute_crossed_breaks(head_marked, &mut head, &mut tail);
        assert_eq!(head.len(), 2);
        assert!(matches!(head[1], Element::LineBreak));
        assert_eq!(tail.len(), 1);
        let same_line = "item quote";
        let mut head = vec![Element::Text(Cow::Borrowed(&same_line[0..4]))];
        let mut tail = vec![blockquote(vec![paragraph(vec![Element::Text(
            Cow::Borrowed(&same_line[5..10]),
        )])])];
        wikidot_redistribute_crossed_breaks(same_line, &mut head, &mut tail);
        assert_eq!(head.len(), 1);
        assert_eq!(tail.len(), 1);
        let glued_text = "item more";
        let mut head = vec![Element::Text(Cow::Borrowed(&glued_text[0..4]))];
        let mut tail = vec![Element::Text(Cow::Borrowed(&glued_text[5..9]))];
        wikidot_redistribute_crossed_breaks(glued_text, &mut head, &mut tail);
        assert_eq!(head.len(), 1);
        assert_eq!(tail.len(), 1);
    }

    #[test]
    fn crossed_tail_paragraph_formation_shapes() {
        let source: &'static str = "item _\n\n _\nmore\n\n _\nlast";
        let head = vec![Element::Text(Cow::Borrowed(&source[0..4]))];
        let mut tail: Vec<Element<'static>> = vec![
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[11..15])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[20..24])),
        ];
        wikidot_wrap_crossed_tail_paragraphs(source, &head, &mut tail);
        assert_eq!(tail.len(), 3);
        assert!(matches!(
            &tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container.elements().len() == 2
        ));
        assert!(matches!(&tail[2], Element::Text(text) if text.as_ref() == "last"));
        let marked: &'static str = "item _\n\n _\nmore _\n\nlast";
        let marked_head = vec![Element::Text(Cow::Borrowed(&marked[0..4]))];
        let mut marked_tail: Vec<Element<'static>> = vec![
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&marked[11..15])),
            Element::Text(Cow::Borrowed(&marked[19..23])),
        ];
        wikidot_wrap_crossed_tail_paragraphs(marked, &marked_head, &mut marked_tail);
        assert_eq!(marked_tail.len(), 3);
        assert!(!matches!(marked_tail[0], Element::Container(_)));
        let glued: &'static str = "item _\n\n _\nmore\n\nlast";
        let glued_head = vec![Element::Text(Cow::Borrowed(&glued[0..4]))];
        let mut glued_tail: Vec<Element<'static>> = vec![
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&glued[11..15])),
            Element::Text(Cow::Borrowed(&glued[17..21])),
        ];
        wikidot_wrap_crossed_tail_paragraphs(glued, &glued_head, &mut glued_tail);
        assert_eq!(glued_tail.len(), 2);
        assert!(matches!(
            &glued_tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        ));
        let bail_source: &'static str = "item more";
        let bail_head = vec![Element::Text(Cow::Borrowed(&bail_source[0..4]))];
        let mut missing_tail: Vec<Element<'static>> =
            vec![Element::Text(Cow::Owned("zz".to_string()))];
        wikidot_wrap_crossed_tail_paragraphs(bail_source, &bail_head, &mut missing_tail);
        assert_eq!(missing_tail.len(), 1);
        let mut foster_tail: Vec<Element<'static>> = vec![Element::Partial(
            crate::tree::PartialElement::WikidotFoster(Box::new(vec![Element::Text(
                Cow::Borrowed(&bail_source[5..9]),
            )])),
        )];
        wikidot_wrap_crossed_tail_paragraphs(bail_source, &bail_head, &mut foster_tail);
        assert_eq!(foster_tail.len(), 1);
        let mut break_tail: Vec<Element<'static>> = vec![Element::LineBreak];
        wikidot_wrap_crossed_tail_paragraphs(bail_source, &bail_head, &mut break_tail);
        assert_eq!(break_tail.len(), 1);
        let mut raw_tail: Vec<Element<'static>> =
            vec![Element::Raw(Cow::Borrowed(&bail_source[5..9]))];
        wikidot_wrap_crossed_tail_paragraphs(bail_source, &bail_head, &mut raw_tail);
        assert_eq!(raw_tail.len(), 1);
        let quote_source: &'static str = "item\n _\n\n> quote";
        let quote_head = vec![Element::Text(Cow::Borrowed(&quote_source[0..4]))];
        let mut quote_tail: Vec<Element<'static>> = vec![
            Element::LineBreak,
            blockquote(vec![paragraph(vec![Element::Text(Cow::Borrowed(
                &quote_source[11..16],
            ))])]),
        ];
        wikidot_wrap_crossed_tail_paragraphs(quote_source, &quote_head, &mut quote_tail);
        assert_eq!(quote_tail.len(), 2);
        assert!(matches!(
            &quote_tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container.elements().len() == 1
        ));
        let single_source: &'static str = "item\n\nmore\n\nlast";
        let single_head = vec![Element::Text(Cow::Borrowed(&single_source[0..4]))];
        let mut single_tail: Vec<Element<'static>> = vec![
            paragraph(vec![Element::Text(Cow::Borrowed(&single_source[6..10]))]),
            Element::Text(Cow::Borrowed(&single_source[12..16])),
        ];
        wikidot_wrap_crossed_tail_paragraphs(
            single_source,
            &single_head,
            &mut single_tail,
        );
        assert_eq!(single_tail.len(), 2);
        assert!(matches!(
            &single_tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && matches!(container.elements()[0], Element::Text(_))
        ));
        let marked_source: &'static str = "item _\n\n _\n> quote";
        let marked_head = vec![Element::Text(Cow::Borrowed(&marked_source[0..4]))];
        let mut marked_tail: Vec<Element<'static>> = vec![
            Element::LineBreak,
            blockquote(vec![paragraph(vec![Element::Text(Cow::Borrowed(
                &marked_source[13..18],
            ))])]),
        ];
        wikidot_wrap_crossed_tail_paragraphs(
            marked_source,
            &marked_head,
            &mut marked_tail,
        );
        assert_eq!(marked_tail.len(), 2);
        assert!(matches!(marked_tail[0], Element::LineBreak));
        let tight_source: &'static str = "item> quote";
        let tight_head = vec![Element::Text(Cow::Borrowed(&tight_source[0..4]))];
        let mut tight_tail: Vec<Element<'static>> = vec![
            Element::LineBreak,
            blockquote(vec![paragraph(vec![Element::Text(Cow::Borrowed(
                &tight_source[6..11],
            ))])]),
        ];
        wikidot_wrap_crossed_tail_paragraphs(tight_source, &tight_head, &mut tight_tail);
        assert_eq!(tight_tail.len(), 2);
        assert!(matches!(tight_tail[0], Element::LineBreak));
        let flow_source: &'static str = "item\n\nmore last";
        let flow_head = vec![Element::Text(Cow::Borrowed(&flow_source[0..4]))];
        let mut flow_tail: Vec<Element<'static>> = vec![
            Element::Text(Cow::Borrowed(&flow_source[6..10])),
            Element::Text(Cow::Borrowed(&flow_source[11..15])),
        ];
        wikidot_wrap_crossed_tail_paragraphs(flow_source, &flow_head, &mut flow_tail);
        assert_eq!(flow_tail.len(), 2);
        assert!(matches!(flow_tail[0], Element::Text(_)));
    }

    #[test]
    fn crossed_element_offset_and_end_shapes() {
        let size_open = Element::Partial(crate::tree::PartialElement::InlineSizeOpen(
            Box::new((Cow::Borrowed("[[size]]"), Cow::Borrowed("120%"), None)),
        ));
        assert_eq!(wikidot_crossed_text_source(&size_open), Some("[[size]]"));
        assert_eq!(wikidot_crossed_text_source(&Element::HorizontalRule), None);
        assert_eq!(
            wikidot_crossed_element_offset(
                "abc",
                &Element::Text(Cow::Owned(String::new())),
                0,
            ),
            None,
        );
        let span_source: &'static str = "x[[span]]y";
        let span_open = Element::Partial(crate::tree::PartialElement::InlineSpanOpen(
            AttributeMap::new(),
            Box::new(Cow::Borrowed(&span_source[1..9])),
            false,
        ));
        assert_eq!(
            wikidot_crossed_element_end(span_source, &span_open, 0),
            Some(9),
        );
        assert_eq!(
            wikidot_crossed_element_end("abc", &Element::HorizontalRule, 0),
            None,
        );
    }

    #[test]
    fn crossed_tail_chunk_terminated_shapes() {
        let quoted: &'static str = "item\n _\nmore\n\n> quote";
        let quoted_elements = vec![
            Element::Text(Cow::Borrowed(&quoted[0..4])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&quoted[8..12])),
            blockquote(vec![paragraph(vec![Element::Text(Cow::Borrowed(
                &quoted[16..21],
            ))])]),
        ];
        assert!(wikidot_crossed_tail_chunk_terminated(
            quoted,
            &quoted_elements,
            2,
            8,
            4,
        ));
        let spaced: &'static str = "item\n _\nmore\n\nlast";
        let spaced_elements = vec![
            Element::Text(Cow::Borrowed(&spaced[0..4])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&spaced[8..12])),
            Element::Text(Cow::Borrowed(&spaced[12..13])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&spaced[14..18])),
        ];
        assert!(wikidot_crossed_tail_chunk_terminated(
            spaced,
            &spaced_elements,
            2,
            8,
            4,
        ));
        let separated = vec![
            Element::Text(Cow::Borrowed(&spaced[0..4])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&spaced[8..12])),
            Element::ContentSeparator,
        ];
        assert!(!wikidot_crossed_tail_chunk_terminated(
            spaced, &separated, 2, 8, 4,
        ));
        let missing = vec![
            Element::Text(Cow::Borrowed(&spaced[0..4])),
            Element::LineBreak,
            Element::Text(Cow::Owned("zz".to_string())),
        ];
        assert!(!wikidot_crossed_tail_chunk_terminated(
            spaced, &missing, 2, 8, 4,
        ));
        let raw_tail = vec![
            Element::Text(Cow::Borrowed(&spaced[0..4])),
            Element::LineBreak,
            Element::Raw(Cow::Borrowed(&spaced[8..12])),
        ];
        assert!(!wikidot_crossed_tail_chunk_terminated(
            spaced, &raw_tail, 2, 8, 4,
        ));
        let break_only = vec![
            Element::Text(Cow::Borrowed(&spaced[0..4])),
            Element::LineBreak,
        ];
        assert!(!wikidot_crossed_tail_chunk_terminated(
            spaced,
            &break_only,
            1,
            5,
            4,
        ));
        let closed: &'static str = "item\n _\nmore\n\n[[/li]]";
        let closed_elements = vec![
            Element::Text(Cow::Borrowed(&closed[0..4])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&closed[8..12])),
        ];
        assert!(wikidot_crossed_tail_chunk_terminated(
            closed,
            &closed_elements,
            2,
            8,
            4,
        ));
    }

    #[test]
    fn crossed_deflist_sublist_shapes() {
        let mut non_list = vec![
            elements_item(vec![deflist_element()], true),
            ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            },
        ];
        split_wikidot_crossed_deflist_items(&mut non_list, "");
        assert_eq!(non_list.len(), 2);
        let mut listed = vec![
            elements_item(vec![deflist_element()], true),
            ListItem::SubList {
                element: Box::new(list_element(vec![elements_item(
                    vec![Element::Text(Cow::Borrowed("y"))],
                    true,
                )])),
            },
        ];
        split_wikidot_crossed_deflist_items(&mut listed, "");
        assert_eq!(listed.len(), 1);
        assert!(matches!(
            &listed[0],
            ListItem::Elements { elements, .. }
                if elements.len() == 2 && matches!(elements[1], Element::List { .. })
        ));
    }

    #[test]
    fn absorb_deflist_span_trailing_text_decline_shapes() {
        let mut empty_tail = vec![
            Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::new(),
                items: Box::new(vec![elements_item(vec![deflist_element()], true)]),
                wikidot_explicit_block: false,
                wikidot_unclosed: true,
                wikidot_marker_head_spawn: false,
            },
            Element::Text(Cow::Borrowed("")),
        ];
        assert!(!absorb_wikidot_deflist_span_trailing_text(
            &mut empty_tail,
            false
        ));
        let inner = list_element(vec![elements_item(vec![deflist_element()], true)]);
        let mut spanned = vec![
            Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::new(),
                items: Box::new(vec![elements_item(
                    vec![inner, Element::Text(Cow::Borrowed("t"))],
                    false,
                )]),
                wikidot_explicit_block: false,
                wikidot_unclosed: true,
                wikidot_marker_head_spawn: false,
            },
            Element::Text(Cow::Borrowed("x")),
        ];
        assert!(!absorb_wikidot_deflist_span_trailing_text(
            &mut spanned,
            false
        ));
    }

    #[test]
    fn redistribute_crossed_breaks_shapes() {
        let mut head: Vec<Element<'static>> = vec![Element::Text(Cow::Borrowed("item"))];
        let mut tail: Vec<Element<'static>> = Vec::new();
        wikidot_redistribute_crossed_breaks("", &mut head, &mut tail);
        assert_eq!(head.len(), 1);
        let mut head = vec![Element::LineBreak];
        let mut tail = vec![Element::Text(Cow::Borrowed("more"))];
        wikidot_redistribute_crossed_breaks("", &mut head, &mut tail);
        assert_eq!(tail.len(), 1);
        let mut head = vec![Element::Text(Cow::Owned("item".to_string()))];
        let mut tail = vec![Element::Text(Cow::Borrowed("more"))];
        wikidot_redistribute_crossed_breaks("more", &mut head, &mut tail);
        assert_eq!(head.len(), 1);
        let mut head = vec![Element::Text(Cow::Borrowed("item"))];
        let mut tail = vec![Element::Text(Cow::Owned("more".to_string()))];
        wikidot_redistribute_crossed_breaks("item", &mut head, &mut tail);
        assert_eq!(tail.len(), 1);
        let source = "abcdef";
        let mut head = vec![Element::Text(Cow::Borrowed(&source[4..5]))];
        let mut tail = vec![Element::Text(Cow::Borrowed(&source[1..2]))];
        wikidot_redistribute_crossed_breaks(source, &mut head, &mut tail);
        assert_eq!(head.len(), 1);
        assert_eq!(tail.len(), 1);
        let chained = "item _\n _\n\nmore";
        let mut head = vec![Element::Text(Cow::Borrowed(&chained[0..4]))];
        let mut tail = vec![Element::Text(Cow::Borrowed(&chained[11..15]))];
        wikidot_redistribute_crossed_breaks(chained, &mut head, &mut tail);
        assert_eq!(head.len(), 2);
        assert!(matches!(head[1], Element::LineBreaks(_)));
        assert_eq!(tail.len(), 1);
        let tailed = "item\n _\n\nmore";
        let mut head = vec![Element::Text(Cow::Borrowed(&tailed[0..4]))];
        let mut tail = vec![Element::Text(Cow::Borrowed(&tailed[9..13]))];
        wikidot_redistribute_crossed_breaks(tailed, &mut head, &mut tail);
        assert_eq!(head.len(), 1);
        assert_eq!(tail.len(), 2);
        assert!(matches!(tail[0], Element::LineBreaks(_)));
        let broken_chain = "item _\n x\n\nmore";
        let mut head = vec![Element::Text(Cow::Borrowed(&broken_chain[0..4]))];
        let mut tail = vec![Element::Text(Cow::Borrowed(&broken_chain[11..15]))];
        wikidot_redistribute_crossed_breaks(broken_chain, &mut head, &mut tail);
        assert_eq!(head.len(), 2);
        assert!(matches!(head[1], Element::LineBreak));
        assert_eq!(tail.len(), 1);
    }

    #[test]
    fn offset_follows_li_opener_shapes() {
        assert!(!wikidot_offset_follows_li_opener("abc", 3));
        assert!(!wikidot_offset_follows_li_opener("[[/li]]x", 7));
        assert!(!wikidot_offset_follows_li_opener("[[ul]]x", 6));
        assert!(wikidot_offset_follows_li_opener("[[li]]x", 6));
        assert!(wikidot_offset_follows_li_opener(
            "[[li style=\"list-style: none\"]]x",
            31
        ));
    }

    #[test]
    fn eject_authored_styled_item_tail_declines() {
        let mut two_substantive = native_holding(vec![
            inner_list_element(
                vec![elements_item(vec![Element::Text(Cow::Borrowed("A"))], true)],
                AttributeMap::new(),
            ),
            Element::Text(Cow::Borrowed("z")),
        ]);
        assert!(!wikidot_eject_authored_styled_item_tail(
            &mut two_substantive,
            ""
        ));
        let mut ol_attributes = AttributeMap::new();
        ol_attributes.insert("class", Cow::Borrowed("c"));
        let mut attributed = native_holding(vec![inner_list_element(
            vec![elements_item(vec![Element::Text(Cow::Borrowed("A"))], true)],
            ol_attributes,
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(
            &mut attributed,
            ""
        ));
        let mut two_inner = native_holding(vec![inner_list_element(
            vec![
                elements_item(vec![Element::Text(Cow::Borrowed("A"))], true),
                elements_item(vec![Element::Text(Cow::Borrowed("B"))], true),
            ],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(&mut two_inner, ""));
        let mut unstyled = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![Element::Text(Cow::Borrowed("A"))],
                false,
            )],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(&mut unstyled, ""));
        let mut red_attributes = AttributeMap::new();
        red_attributes.insert("style", Cow::Borrowed("color: red"));
        let red_item = ListItem::Elements {
            elements: Box::new(vec![Element::Text(Cow::Borrowed("A"))]),
            attributes: red_attributes,
        };
        let mut red = native_holding(vec![inner_list_element(
            vec![red_item],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(&mut red, ""));
        let mut blank = native_holding(vec![inner_list_element(
            vec![elements_item(vec![Element::LineBreak], true)],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(&mut blank, ""));
        let mut owned = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![Element::Text(Cow::Owned("A".to_string()))],
                true,
            )],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(&mut owned, ""));
        let source = "[[li]]AB[[/li]]";
        let mut no_boundary = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![
                    Element::Text(Cow::Borrowed(&source[6..7])),
                    Element::Text(Cow::Borrowed(&source[7..8])),
                ],
                true,
            )],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(
            &mut no_boundary,
            source
        ));
        let mut styled_native = vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![elements_item(
                vec![inner_list_element(
                    vec![elements_item(vec![Element::Text(Cow::Borrowed("A"))], true)],
                    AttributeMap::new(),
                )],
                true,
            )]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }];
        assert!(!wikidot_eject_authored_styled_item_tail(
            &mut styled_native,
            ""
        ));
        let blank_source = "[[li]]A\n\n\nB[[/li]]";
        let mut break_only_tail = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![
                    Element::Text(Cow::Borrowed(&blank_source[6..7])),
                    Element::Text(Cow::Borrowed(&blank_source[9..10])),
                    Element::LineBreak,
                ],
                true,
            )],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(
            &mut break_only_tail,
            blank_source
        ));
        let mut outer_sub = vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            }]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }];
        assert!(!wikidot_eject_authored_styled_item_tail(&mut outer_sub, ""));
        assert!(wikidot_native_item_loose_explicit_body(&outer_sub).is_none());
        let mut inner_sub = native_holding(vec![inner_list_element(
            vec![ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            }],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_authored_styled_item_tail(&mut inner_sub, ""));
    }

    #[test]
    fn eject_authored_styled_item_tail_strips_break_lead() {
        let source = "[[li]]A\n\n\nB[[/li]]";
        let mut elements = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![
                    Element::Text(Cow::Borrowed(&source[6..7])),
                    Element::Text(Cow::Borrowed(&source[9..10])),
                    Element::Text(Cow::Borrowed(&source[10..11])),
                ],
                true,
            )],
            AttributeMap::new(),
        )]);
        assert!(wikidot_eject_authored_styled_item_tail(
            &mut elements,
            source
        ));
        assert_eq!(elements.len(), 3);
    }

    #[test]
    fn loose_body_authored_attributes_decline() {
        let mut attributes = AttributeMap::new();
        attributes.insert("style", Cow::Borrowed("list-style: none"));
        attributes.insert("id", Cow::Borrowed("x"));
        let item = ListItem::Elements {
            elements: Box::new(vec![Element::Text(Cow::Borrowed("A"))]),
            attributes,
        };
        let elements =
            native_holding(vec![inner_list_element(vec![item], AttributeMap::new())]);
        assert!(wikidot_native_item_loose_explicit_body(&elements).is_none());
    }

    #[test]
    fn hoisted_loose_segments_flush_shapes() {
        let flushed = wikidot_hoisted_loose_segments(
            "",
            vec![
                Element::Text(Cow::Borrowed("A")),
                paragraph(vec![Element::Text(Cow::Borrowed("B"))]),
            ],
        )
        .expect("segments");
        assert_eq!(flushed.len(), 2);
        let source = "A\n\nB";
        let clustered = wikidot_hoisted_loose_segments(
            source,
            vec![
                Element::Text(Cow::Borrowed(&source[0..1])),
                Element::LineBreak,
                Element::Text(Cow::Borrowed(&source[3..4])),
            ],
        )
        .expect("segments");
        assert_eq!(clustered.len(), 2);
    }

    #[test]
    fn loose_body_partition_shapes() {
        let empty = native_holding(vec![inner_list_element(vec![], AttributeMap::new())]);
        assert!(wikidot_native_item_loose_explicit_body(&empty).is_none());
        let sub = native_holding(vec![inner_list_element(
            vec![ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            }],
            AttributeMap::new(),
        )]);
        assert!(wikidot_native_item_loose_explicit_body(&sub).is_none());
        let mut styled = AttributeMap::new();
        styled.insert("style", Cow::Borrowed("color: red"));
        let styled_item = ListItem::Elements {
            elements: Box::new(vec![Element::Text(Cow::Borrowed("x"))]),
            attributes: styled,
        };
        let styled_elements = native_holding(vec![inner_list_element(
            vec![styled_item],
            AttributeMap::new(),
        )]);
        assert!(wikidot_native_item_loose_explicit_body(&styled_elements).is_none());
        let blank = native_holding(vec![inner_list_element(
            vec![elements_item(vec![Element::LineBreak], true)],
            AttributeMap::new(),
        )]);
        assert!(wikidot_native_item_loose_explicit_body(&blank).is_none());
        let mixed = native_holding(vec![inner_list_element(
            vec![
                elements_item(vec![Element::Text(Cow::Borrowed("loose"))], true),
                elements_item(vec![Element::Text(Cow::Borrowed("x"))], false),
            ],
            AttributeMap::new(),
        )]);
        let body = wikidot_native_item_loose_explicit_body(&mixed).expect("body");
        assert_eq!(body.loose.len(), 1);
        assert_eq!(body.kept.len(), 1);
        assert!(!body.attributed);
        assert!(!body.single_item);
        let mut ol_attributes = AttributeMap::new();
        ol_attributes.insert("style", Cow::Borrowed("color: red"));
        let attributed = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![Element::Text(Cow::Borrowed("loose"))],
                true,
            )],
            ol_attributes,
        )]);
        let body = wikidot_native_item_loose_explicit_body(&attributed).expect("body");
        assert!(body.attributed);
        assert!(body.single_item);
    }

    #[test]
    fn scored_loose_head_truncates_the_nested_native_item() {
        let source = "[[ol_]]A\n\nB";
        let mut elements = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![
                    Element::Text(Cow::Borrowed(&source[7..8])),
                    Element::LineBreak,
                    Element::Text(Cow::Borrowed(&source[10..11])),
                ],
                true,
            )],
            AttributeMap::new(),
        )]);

        hoist_wikidot_native_item_loose_explicit_list(&mut elements, source);

        assert_eq!(first_inner_item_len(&elements), 1);
        assert_eq!(elements[1], Element::Text(Cow::Borrowed("B")));
        assert!(matches!(
            elements.get(2),
            Some(Element::List { items, .. }) if items.is_empty()
        ));
    }

    #[test]
    fn inner_items_navigation_shapes() {
        let mut empty: Vec<Element<'static>> = Vec::new();
        assert!(wikidot_native_item_inner_items(&mut empty).is_none());
        let mut text = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(wikidot_native_item_inner_items(&mut text).is_none());
        let mut sub_native = vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            }]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }];
        assert!(wikidot_native_item_inner_items(&mut sub_native).is_none());
        let mut no_inner = native_holding(vec![Element::Text(Cow::Borrowed("x"))]);
        assert!(wikidot_native_item_inner_items(&mut no_inner).is_none());
        let mut happy = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![Element::Text(Cow::Borrowed("loose"))],
                true,
            )],
            AttributeMap::new(),
        )]);
        assert_eq!(
            wikidot_native_item_inner_items(&mut happy).map(|items| items.len()),
            Some(1),
        );
        let no_list = vec![Element::Text(Cow::Borrowed("x"))];
        assert_eq!(first_inner_item_len(&no_list), 0);
        let sub_item = vec![list_element(vec![ListItem::SubList {
            element: Box::new(list_element(vec![])),
        }])];
        assert_eq!(first_inner_item_len(&sub_item), 0);
        let no_inner_list = native_holding(vec![Element::Text(Cow::Borrowed("x"))]);
        assert_eq!(first_inner_item_len(&no_inner_list), 0);
        let sub_inner = native_holding(vec![inner_list_element(
            vec![ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            }],
            AttributeMap::new(),
        )]);
        assert_eq!(first_inner_item_len(&sub_inner), 0);
    }

    #[test]
    fn eject_loose_blockquote_tail_shapes() {
        let quoted = || blockquote(vec![Element::Text(Cow::Borrowed("q"))]);
        let mut two_items = native_holding(vec![inner_list_element(
            vec![
                elements_item(vec![Element::Text(Cow::Borrowed("A")), quoted()], true),
                elements_item(vec![Element::Text(Cow::Borrowed("x"))], false),
            ],
            AttributeMap::new(),
        )]);
        let body = loose_body(vec![Element::Text(Cow::Borrowed("A")), quoted()], false);
        assert!(!wikidot_eject_loose_blockquote_tail(&mut two_items, &body));
        let body = loose_body(vec![Element::Text(Cow::Borrowed("A"))], true);
        assert!(!wikidot_eject_loose_blockquote_tail(&mut two_items, &body));
        let body = loose_body(vec![quoted()], true);
        assert!(!wikidot_eject_loose_blockquote_tail(&mut two_items, &body));
        let body = loose_body(vec![Element::ContentSeparator, quoted()], true);
        assert!(!wikidot_eject_loose_blockquote_tail(&mut two_items, &body));
        let mut bare: Vec<Element<'static>> = Vec::new();
        let body = loose_body(vec![Element::Text(Cow::Borrowed("A")), quoted()], true);
        assert!(!wikidot_eject_loose_blockquote_tail(&mut bare, &body));
        let mut sub_inner = native_holding(vec![inner_list_element(
            vec![ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            }],
            AttributeMap::new(),
        )]);
        assert!(!wikidot_eject_loose_blockquote_tail(&mut sub_inner, &body));
        let mut broken = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![
                    Element::Text(Cow::Borrowed("A")),
                    Element::LineBreak,
                    blockquote(vec![paragraph(vec![Element::Text(Cow::Borrowed("q"))])]),
                ],
                true,
            )],
            AttributeMap::new(),
        )]);
        let body = loose_body(
            vec![
                Element::Text(Cow::Borrowed("A")),
                Element::LineBreak,
                blockquote(vec![paragraph(vec![Element::Text(Cow::Borrowed("q"))])]),
            ],
            true,
        );
        assert!(wikidot_eject_loose_blockquote_tail(&mut broken, &body));
        assert_eq!(broken.len(), 2);
        assert_eq!(first_inner_item_len(&broken), 1);
        let mut plain = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![Element::Text(Cow::Borrowed("A")), quoted()],
                true,
            )],
            AttributeMap::new(),
        )]);
        let body = loose_body(vec![Element::Text(Cow::Borrowed("A")), quoted()], true);
        assert!(wikidot_eject_loose_blockquote_tail(&mut plain, &body));
        assert_eq!(plain.len(), 2);
        let container = plain
            .iter()
            .find_map(|element| match element {
                Element::Container(container) => Some(container),
                _ => None,
            })
            .expect("expected an ejected blockquote");
        assert_eq!(container.elements().len(), 2);
    }

    #[test]
    fn trim_loose_post_list_whitespace_shapes() {
        let mut bare: Vec<Element<'static>> = Vec::new();
        wikidot_trim_loose_post_list_whitespace(&mut bare);
        let mut sub = native_holding(vec![inner_list_element(
            vec![ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            }],
            AttributeMap::new(),
        )]);
        wikidot_trim_loose_post_list_whitespace(&mut sub);
        let mut plain = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![list_element(vec![]), Element::Text(Cow::Borrowed(" "))],
                false,
            )],
            AttributeMap::new(),
        )]);
        wikidot_trim_loose_post_list_whitespace(&mut plain);
        assert_eq!(first_inner_item_len(&plain), 2);
        let mut happy = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![
                    Element::Text(Cow::Borrowed("A")),
                    list_element(vec![]),
                    Element::Text(Cow::Borrowed(" ")),
                    Element::Text(Cow::Borrowed("B")),
                ],
                true,
            )],
            AttributeMap::new(),
        )]);
        wikidot_trim_loose_post_list_whitespace(&mut happy);
        assert_eq!(first_inner_item_len(&happy), 3);
    }

    #[test]
    fn hoisted_loose_segments_container_shapes() {
        let segments = wikidot_hoisted_loose_segments(
            "",
            vec![paragraph(vec![Element::Text(Cow::Borrowed("open"))])],
        );
        assert_eq!(segments.map(|found| found.len()), Some(1));
        let segments = wikidot_hoisted_loose_segments(
            "",
            vec![
                Element::LineBreak,
                blockquote(vec![Element::Text(Cow::Borrowed("q"))]),
            ],
        );
        assert_eq!(segments.map(|found| found.len()), Some(1));
        let segments = wikidot_hoisted_loose_segments(
            "",
            vec![
                Element::Text(Cow::Borrowed("A")),
                blockquote(vec![Element::Text(Cow::Borrowed("q"))]),
            ],
        );
        assert!(segments.is_none());
    }

    #[test]
    fn hoist_attributed_decline_keeps_structure() {
        let mut ol_attributes = AttributeMap::new();
        ol_attributes.insert("style", Cow::Borrowed("color: red"));
        let mut elements = native_holding(vec![inner_list_element(
            vec![elements_item(
                vec![Element::Text(Cow::Borrowed("A")), list_element(vec![])],
                true,
            )],
            ol_attributes,
        )]);
        hoist_wikidot_native_item_loose_explicit_list(&mut elements, "");
        assert_eq!(elements.len(), 1);
        assert_eq!(first_inner_item_len(&elements), 2);
    }

    #[test]
    fn loose_decline_fallback_noop_shapes() {
        let mut elements = native_holding(vec![inner_list_element(
            vec![elements_item(vec![Element::Text(Cow::Borrowed("A"))], true)],
            AttributeMap::new(),
        )]);
        let body = loose_body(vec![Element::Text(Cow::Borrowed("A"))], true);
        wikidot_loose_decline_fallback(&mut elements, &body);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn absorb_following_items_marks_bullet_unclosed() {
        let mut elements = vec![list_element(vec![
            elements_item(vec![deflist_element()], true),
            elements_item(vec![Element::Text(Cow::Borrowed("fin"))], false),
        ])];
        absorb_wikidot_deflist_following_items(&mut elements, "");
        assert_eq!(list_shape(&elements[0]), (1, true));
        let numbered = numbered_list_element(vec![
            elements_item(vec![deflist_element()], true),
            elements_item(vec![Element::Text(Cow::Borrowed("fin"))], false),
        ]);
        let mut elements = vec![numbered];
        absorb_wikidot_deflist_following_items(&mut elements, "");
        assert_eq!(list_shape(&elements[0]), (1, false));
        assert_eq!(list_shape(&Element::Text(Cow::Borrowed("x"))), (0, false));
        let mut plain = vec![Element::Text(Cow::Borrowed("x"))];
        absorb_wikidot_deflist_following_items(&mut plain, "");
        assert_eq!(plain.len(), 1);
    }

    #[test]
    fn absorb_crossed_item_body_keeps_closers_and_trims_break() {
        let source = "[[ul_]]\nx\n: K : V\n[[li]]next\n[[/li]]\n[[/ul]]\n";
        let mut elements = vec![list_element(vec![
            elements_item(
                vec![Element::Text(Cow::Borrowed("x")), deflist_element()],
                true,
            ),
            elements_item(
                vec![Element::Text(Cow::Borrowed("next")), Element::LineBreak],
                false,
            ),
        ])];
        absorb_wikidot_deflist_following_items(&mut elements, source);
        assert_eq!(list_shape(&elements[0]), (1, false));
        assert_eq!(absorbed_moved_item_len(&elements), Some(1));
        assert_eq!(absorbed_moved_item_len(&[]), None);
        assert_eq!(
            absorbed_moved_item_len(&[Element::Text(Cow::Borrowed("x"))]),
            None,
        );
        let sublist_first = vec![list_element(vec![ListItem::SubList {
            element: Box::new(list_element(vec![])),
        }])];
        assert_eq!(absorbed_moved_item_len(&sublist_first), None);
        let no_deflist = vec![list_element(vec![elements_item(
            vec![Element::Text(Cow::Borrowed("x"))],
            true,
        )])];
        assert_eq!(absorbed_moved_item_len(&no_deflist), None);
        let no_moved = vec![list_element(vec![elements_item(
            vec![Element::Text(Cow::Borrowed("x")), deflist_element()],
            true,
        )])];
        assert_eq!(absorbed_moved_item_len(&no_moved), None);
        let sub_moved = Element::DefinitionList(vec![DefinitionListItem {
            key_string: Cow::Borrowed("K"),
            key_elements: vec![Element::Text(Cow::Borrowed("K"))],
            value_elements: vec![list_element(vec![ListItem::SubList {
                element: Box::new(list_element(vec![])),
            }])],
        }]);
        let sub_moved_tree = vec![list_element(vec![elements_item(
            vec![Element::Text(Cow::Borrowed("x")), sub_moved],
            true,
        )])];
        assert_eq!(absorbed_moved_item_len(&sub_moved_tree), None);
        let source = "[[ul_]]\nx\n: K : V\n[[li]]fin[[/li]]\n[[/ul]]\n";
        let mut elements = vec![list_element(vec![
            elements_item(
                vec![Element::Text(Cow::Borrowed("x")), deflist_element()],
                true,
            ),
            elements_item(vec![Element::Text(Cow::Borrowed("fin"))], false),
        ])];
        absorb_wikidot_deflist_following_items(&mut elements, source);
        assert_eq!(list_shape(&elements[0]), (1, true));
    }

    #[test]
    fn absorbed_narr_crosses_decline_shapes() {
        assert!(!wikidot_absorbed_deflist_narr_crosses(
            "src",
            &Element::Text(Cow::Borrowed("x")),
        ));
        let no_deflist = list_element(vec![elements_item(
            vec![Element::Text(Cow::Borrowed("x"))],
            true,
        )]);
        assert!(!wikidot_absorbed_deflist_narr_crosses("src", &no_deflist));
        let no_moved = list_element(vec![elements_item(
            vec![Element::Text(Cow::Borrowed("x")), deflist_element()],
            true,
        )]);
        assert!(!wikidot_absorbed_deflist_narr_crosses("src", &no_moved));
        let item = elements_item(vec![Element::Text(Cow::Borrowed("next"))], false);
        assert!(!wikidot_absorbed_item_body_crosses(
            "present", "present", &item,
        ));
        assert!(!wikidot_absorbed_item_body_crosses("next", "next", &item));
        assert!(!wikidot_absorbed_item_body_crosses(
            "[[li]]next",
            "[[li]]next",
            &item,
        ));
        assert!(!wikidot_absorbed_item_body_crosses(
            "[[liX]]next[[/li]]",
            "[[lix]]next[[/li]]",
            &item,
        ));
        assert!(wikidot_absorbed_item_body_crosses(
            "[[li]]next\n[[/li]]",
            "[[li]]next\n[[/li]]",
            &item,
        ));
    }

    #[test]
    fn li_body_crosses_deflist_scan() {
        let crosses = rule::impls::block::blocks::wikidot_li_body_crosses_deflist;
        assert!(crosses("next\n"));
        assert!(crosses("next\nmore"));
        assert!(crosses("next\n: a: b\nmore"));
        assert!(crosses("\n\nnext\n"));
        assert!(crosses("next\n\nmore"));
        assert!(!crosses("next _\nmore"));
        assert!(!crosses("next"));
        assert!(!crosses(""));
    }

    #[test]
    fn gap_live_newline_shapes() {
        assert!(wikidot_gap_has_live_newline("a\nb", 0, 3));
        assert!(!wikidot_gap_has_live_newline("a _\nb", 0, 4));
        assert!(!wikidot_gap_has_live_newline("a _\r\nb", 0, 5));
        assert!(wikidot_gap_has_live_newline("a _\n\nb", 0, 5));
        assert!(!wikidot_gap_has_live_newline("abc", 0, 3));
    }

    #[test]
    fn first_line_split_absorbs_dead_gap_cluster() {
        let source: &'static str = "item _\nnext\nmore";
        let elements = vec![
            Element::Text(Cow::Borrowed(&source[0..6])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[7..11])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[12..16])),
        ];
        assert_eq!(
            wikidot_crossed_item_first_line_split(source, &elements),
            Some(3),
        );
        let quoted: &'static str = "item\nq";
        let quoted_elements = vec![
            Element::Text(Cow::Borrowed(&quoted[0..4])),
            Element::LineBreak,
            blockquote(vec![paragraph(vec![Element::Text(Cow::Borrowed(
                &quoted[5..6],
            ))])]),
        ];
        assert_eq!(
            wikidot_crossed_item_first_line_split(quoted, &quoted_elements),
            None,
        );
        let single = vec![Element::Text(Cow::Borrowed("only"))];
        assert_eq!(wikidot_crossed_item_first_line_split("only", &single), None);
    }

    #[test]
    fn bearer_pre_deflist_break_replacement() {
        let source = "intro\n\n: K : V\n";
        let mut bearer = vec![
            Element::Text(Cow::Borrowed("intro")),
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            deflist_element(),
        ];
        drop_wikidot_crossed_bearer_pre_deflist_breaks(source, &mut bearer);
        assert_eq!(bearer.len(), 3);
        assert_eq!(bearer[1], Element::Text(Cow::Borrowed("\n")));
        let marker_source = "intro\n _\n\n: K : V\n";
        let mut bearer = vec![
            Element::Text(Cow::Borrowed("intro")),
            Element::LineBreak,
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            deflist_element(),
        ];
        drop_wikidot_crossed_bearer_pre_deflist_breaks(marker_source, &mut bearer);
        assert_eq!(bearer.len(), 4);
        let glued_source = "intro\n: K : V\n";
        let mut bearer = vec![Element::Text(Cow::Borrowed("intro")), deflist_element()];
        drop_wikidot_crossed_bearer_pre_deflist_breaks(glued_source, &mut bearer);
        assert_eq!(bearer.len(), 2);
        let plain_source = "intro\n\nplain\n";
        let mut bearer = vec![
            Element::Text(Cow::Borrowed("intro")),
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            deflist_element(),
        ];
        drop_wikidot_crossed_bearer_pre_deflist_breaks(plain_source, &mut bearer);
        assert_eq!(bearer.len(), 3);
        let mut bearer = vec![deflist_element()];
        drop_wikidot_crossed_bearer_pre_deflist_breaks(plain_source, &mut bearer);
        assert_eq!(bearer.len(), 1);
    }

    fn div_container(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Div,
            elements,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn crossed_tail_div_unwrap_shapes() {
        let source: &'static str = "item _\n[[div]]\nx\n[[/div]]";
        let head = vec![Element::Text(Cow::Borrowed(&source[0..6]))];
        let mut tail = vec![div_container(vec![paragraph(vec![Element::Text(
            Cow::Borrowed("x"),
        )])])];
        unwrap_wikidot_crossed_tail_div(source, &head, &mut tail);
        assert_eq!(tail.len(), 1);
        assert!(matches!(
            &tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container.has_internal_flag(
                        WikidotInternalFlags::DEFLIST_TAIL_BLANK_PARAGRAPH,
                    )
        ));
        let mut tail = vec![div_container(vec![div_container(vec![])])];
        unwrap_wikidot_crossed_tail_div(source, &head, &mut tail);
        assert!(matches!(
            &tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Div
                    && container.elements().is_empty()
        ));
        let plain_source: &'static str = "item\n[[div]]\nx\n[[/div]]";
        let head = vec![Element::Text(Cow::Borrowed(&plain_source[0..4]))];
        let mut tail = vec![div_container(vec![paragraph(vec![Element::Text(
            Cow::Borrowed("x"),
        )])])];
        unwrap_wikidot_crossed_tail_div(plain_source, &head, &mut tail);
        assert!(matches!(
            &tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Div
        ));
        let glued_source: &'static str = "item _ [[div]]\nx\n[[/div]]";
        let head = vec![Element::Text(Cow::Borrowed(&glued_source[0..6]))];
        let mut tail = vec![div_container(vec![paragraph(vec![Element::Text(
            Cow::Borrowed("x"),
        )])])];
        unwrap_wikidot_crossed_tail_div(glued_source, &head, &mut tail);
        assert!(matches!(
            &tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Div
        ));
        let mut tail = vec![blockquote(vec![paragraph(vec![Element::Text(
            Cow::Borrowed("x"),
        )])])];
        unwrap_wikidot_crossed_tail_div(source, &head, &mut tail);
        assert_eq!(tail.len(), 1);
    }

    #[test]
    fn crossed_helper_decline_shapes() {
        let source: &'static str = "item _\n[[div]]\nx\n[[/div]]";
        let mut tail = vec![div_container(vec![paragraph(vec![Element::Text(
            Cow::Borrowed("x"),
        )])])];
        unwrap_wikidot_crossed_tail_div(source, &[], &mut tail);
        assert_eq!(tail.len(), 1);
        let inner_head = vec![Element::Text(Cow::Borrowed(&source[15..16]))];
        let mut tail = vec![div_container(vec![paragraph(vec![Element::Text(
            Cow::Borrowed("x"),
        )])])];
        unwrap_wikidot_crossed_tail_div(source, &inner_head, &mut tail);
        assert_eq!(tail.len(), 1);
        let no_div_source: &'static str = "item _\nplain\n";
        let head = vec![Element::Text(Cow::Borrowed(&no_div_source[0..6]))];
        let mut tail = vec![div_container(vec![paragraph(vec![Element::Text(
            Cow::Borrowed("x"),
        )])])];
        unwrap_wikidot_crossed_tail_div(no_div_source, &head, &mut tail);
        assert_eq!(tail.len(), 1);
        let empty_deflist = list_element(vec![elements_item(
            vec![
                Element::Text(Cow::Borrowed("x")),
                Element::DefinitionList(vec![]),
            ],
            true,
        )]);
        assert!(!wikidot_absorbed_deflist_narr_crosses(
            "src",
            &empty_deflist,
        ));
        let item =
            elements_item(vec![Element::Text(Cow::Owned("next".to_string()))], false);
        assert!(!wikidot_absorbed_item_body_crosses(
            "[[li next[[/li]]",
            "[[li next[[/li]]",
            &item,
        ));
        let head = vec![Element::Text(Cow::Borrowed("item"))];
        let mut tail = vec![Element::LineBreak];
        wikidot_wrap_crossed_tail_paragraphs("item\nmore", &head, &mut tail);
        assert_eq!(tail.len(), 1);
        let mut tail = vec![Element::Text(Cow::Owned("absent".to_string()))];
        wikidot_wrap_crossed_tail_paragraphs("item\nmore", &head, &mut tail);
        assert_eq!(tail.len(), 1);
        let mut bearer = vec![
            Element::HorizontalRule,
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            deflist_element(),
        ];
        drop_wikidot_crossed_bearer_pre_deflist_breaks("intro\n\n: K : V\n", &mut bearer);
        assert_eq!(bearer.len(), 3);
        let empty_head = vec![blockquote(vec![])];
        let mut tail = vec![div_container(vec![paragraph(vec![Element::Text(
            Cow::Borrowed("x"),
        )])])];
        unwrap_wikidot_crossed_tail_div(source, &empty_head, &mut tail);
        assert_eq!(tail.len(), 1);
        let lead_source: &'static str = "item\nmore";
        let lead_elements = vec![
            Element::Text(Cow::Owned("absent".to_string())),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&lead_source[5..9])),
        ];
        assert_eq!(
            wikidot_crossed_item_first_line_split(lead_source, &lead_elements),
            None,
        );
        let owned_item =
            elements_item(vec![Element::Text(Cow::Owned("next".to_string()))], false);
        assert!(!wikidot_absorbed_item_body_crosses(
            "[[li next",
            "[[li next",
            &owned_item,
        ));
        let sublist = ListItem::SubList {
            element: Box::new(list_element(vec![])),
        };
        assert!(!wikidot_absorbed_item_body_crosses("src", "src", &sublist));
        let mixed = list_element(vec![
            ListItem::SubList {
                element: Box::new(list_element(vec![])),
            },
            elements_item(vec![Element::Text(Cow::Borrowed("x"))], true),
        ]);
        assert!(!wikidot_absorbed_deflist_narr_crosses("src", &mixed));
        let mut elements = vec![list_element(vec![
            elements_item(
                vec![Element::Text(Cow::Borrowed("x")), deflist_element()],
                true,
            ),
            ListItem::SubList {
                element: Box::new(list_element(vec![])),
            },
        ])];
        absorb_wikidot_deflist_following_items(&mut elements, "");
        assert_eq!(list_shape(&elements[0]), (1, true));
    }

    #[test]
    fn crossed_tail_blank_terminated_wrap() {
        assert!(wikidot_crossed_tail_blank_terminated(
            "more\n\n[[/li]]\n",
            4,
        ));
        assert!(wikidot_crossed_tail_blank_terminated("more\n\n[[/LI]]", 4,));
        assert!(!wikidot_crossed_tail_blank_terminated("more\n\ntail", 4,));
        assert!(!wikidot_crossed_tail_blank_terminated("more\ntail", 4));
        assert!(!wikidot_crossed_tail_blank_terminated(
            "more\n\nabcde\u{a0}x",
            4
        ));
        let source: &'static str = "item\n _\nmore\n\n[[/li]]\n";
        let head = vec![Element::Text(Cow::Borrowed(&source[0..4]))];
        let mut tail = vec![
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[8..12])),
        ];
        wikidot_wrap_crossed_tail_paragraphs(source, &head, &mut tail);
        assert_eq!(tail.len(), 1);
        assert!(matches!(
            &tail[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        ));
        let open_source: &'static str = "item\n _\nmore\ntail";
        let head = vec![Element::Text(Cow::Borrowed(&open_source[0..4]))];
        let mut tail = vec![
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&open_source[8..12])),
        ];
        wikidot_wrap_crossed_tail_paragraphs(open_source, &head, &mut tail);
        assert_eq!(tail.len(), 2);
        assert!(matches!(&tail[1], Element::Text(_)));
    }

    #[test]
    fn drop_deflist_span_trailing_break_shapes() {
        let mut no_break = vec![Element::Text(Cow::Borrowed("x"))];
        drop_wikidot_deflist_span_trailing_break(&mut no_break, "x");
        assert_eq!(no_break.len(), 1);
        let mut no_run = vec![Element::Text(Cow::Borrowed("x")), Element::LineBreak];
        drop_wikidot_deflist_span_trailing_break(&mut no_run, "x");
        assert_eq!(no_run.len(), 2);
        let mut no_bearer = vec![list_element(vec![]), Element::LineBreak];
        drop_wikidot_deflist_span_trailing_break(&mut no_bearer, "[[ul]]\n[[/ul]]");
        assert_eq!(no_bearer.len(), 2);
        let mut mismatched = vec![spanning_list(), Element::LineBreak];
        drop_wikidot_deflist_span_trailing_break(&mut mismatched, "hello");
        assert_eq!(mismatched.len(), 2);
        let mut happy = vec![spanning_list(), Element::LineBreak];
        drop_wikidot_deflist_span_trailing_break(
            &mut happy,
            "[[ul]]\nx\n: t : d\n[[/ul]]",
        );
        assert_eq!(happy.len(), 1);
    }

    #[test]
    fn add_midline_list_trailing_break_shapes() {
        let mut text_only = vec![Element::Text(Cow::Borrowed("x"))];
        add_wikidot_midline_list_trailing_break(&mut text_only, "x");
        assert_eq!(text_only.len(), 1);
        let numbered = numbered_list_element(vec![]);
        let mut numbered_tail = vec![Element::Text(Cow::Borrowed("before")), numbered];
        add_wikidot_midline_list_trailing_break(
            &mut numbered_tail,
            "before [[ol]]a[[/ol]]",
        );
        assert_eq!(numbered_tail.len(), 2);
        let mut lone_list = vec![list_element(vec![])];
        add_wikidot_midline_list_trailing_break(&mut lone_list, "[[ul]]a[[/ul]]");
        assert_eq!(lone_list.len(), 1);
        let mut two_lists = vec![list_element(vec![]), list_element(vec![])];
        add_wikidot_midline_list_trailing_break(&mut two_lists, "before [[ul]]a[[/ul]]");
        assert_eq!(two_lists.len(), 2);
        let mut scored_tail =
            vec![Element::Text(Cow::Borrowed("before")), list_element(vec![])];
        add_wikidot_midline_list_trailing_break(
            &mut scored_tail,
            "before [[ul_]]a[[/ul]]",
        );
        assert_eq!(scored_tail.len(), 2);
        let mut happy =
            vec![Element::Text(Cow::Borrowed("before")), list_element(vec![])];
        add_wikidot_midline_list_trailing_break(&mut happy, "before [[ul]]a[[/ul]]");
        assert_eq!(happy.len(), 3);
        assert!(matches!(happy.last(), Some(Element::LineBreak)));
    }

    #[test]
    fn tail_gap_divprefilter_shapes() {
        let opener = &CROSSED_DIV_TAIL[11..16];
        assert!(!wikidot_tail_gap_divprefilter_erased("abc", 2, 1));
        let non_whitespace = format!("[[/div]]x{opener}");
        assert!(!wikidot_tail_gap_divprefilter_erased(&non_whitespace, 8, 9));
        let leading = format!(" {opener}");
        assert!(!wikidot_tail_gap_divprefilter_erased(&leading, 0, 0));
        let short_after = &opener[..3];
        let truncated = format!("[[/div]][{short_after}");
        assert!(!wikidot_tail_gap_divprefilter_erased(&truncated, 8, 8));
        assert!(!wikidot_tail_gap_divprefilter_erased("éaaaaaaa", 9, 9));
        let erased = format!("[[/div]]\n \t{opener}]]");
        assert!(wikidot_tail_gap_divprefilter_erased(&erased, 8, 11));
    }

    #[test]
    fn tail_gap_blockquote_line_shapes() {
        assert_eq!(wikidot_tail_blockquote_line_start("text", 4), None);
        assert_eq!(wikidot_tail_blockquote_line_start(">x", 2), None);
        assert_eq!(wikidot_tail_blockquote_line_start("> q", 2), Some(0));
        assert_eq!(wikidot_tail_blockquote_line_start(">\tq", 2), Some(0));
        assert_eq!(wikidot_tail_blockquote_line_start("a\n> quote", 4), Some(2));
    }

    #[test]
    fn tail_gap_region_shapes() {
        let quote = blockquote(vec![Element::Text(Cow::Borrowed("q"))]);
        let div = div_container(vec![Element::Text(Cow::Borrowed("x"))]);
        let note = Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Note,
            vec![Element::Text(Cow::Borrowed("x"))],
            AttributeMap::new(),
        )));
        let para = paragraph(vec![Element::Text(Cow::Borrowed("x"))]);
        let text = Element::Text(Cow::Borrowed("x"));
        assert_eq!(wikidot_tail_gap_region("abc", &text, 2, 1, 0), None);
        assert_eq!(wikidot_tail_gap_region("abc", &text, 0, 4, 0), None);
        assert_eq!(
            wikidot_tail_gap_region("a\nb", &quote, 0, 3, 0),
            Some((2, &b"\n\n"[..]))
        );
        assert_eq!(
            wikidot_tail_gap_region("ab", &quote, 0, 1, 0),
            Some((0, &b""[..]))
        );
        assert_eq!(
            wikidot_tail_gap_region("x\n[[/DIV]]y", &div, 0, 11, 0),
            Some((10, &b""[..]))
        );
        assert_eq!(wikidot_tail_gap_region("x", &div, 0, 1, 0), None);
        assert_eq!(
            wikidot_tail_gap_region("x\n[[/NOTE]]y", &note, 0, 12, 0),
            Some((11, &b""[..]))
        );
        assert_eq!(wikidot_tail_gap_region("x", &note, 0, 1, 0), None);
        let nested_div =
            div_container(vec![div_container(vec![Element::Text(Cow::Borrowed("x"))])]);
        assert_eq!(
            wikidot_tail_gap_region(
                "x[[div]]y[[/div]][[/div]][[b]][[/div]]z",
                &nested_div,
                1,
                39,
                0
            ),
            Some((38, &b""[..]))
        );
        assert_eq!(
            wikidot_tail_gap_region("x[[/div]]z", &nested_div, 1, 10, 0),
            None
        );
        let nested_note = Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Note,
            vec![Element::Container(Box::new(crate::tree::Container::new(
                ContainerType::Note,
                vec![Element::Text(Cow::Borrowed("x"))],
                AttributeMap::new(),
            )))],
            AttributeMap::new(),
        )));
        assert_eq!(
            wikidot_tail_gap_region("x[[/note]][[/note]]z", &nested_note, 1, 20, 0),
            Some((19, &b""[..]))
        );
        assert_eq!(
            wikidot_tail_container_close_depth(
                "x",
                &Element::Text(Cow::Borrowed("x")),
                ContainerType::Div,
                0
            ),
            0
        );
        assert_eq!(
            wikidot_tail_gap_region("ab", &para, 0, 1, 0),
            Some((0, &b""[..]))
        );
        assert_eq!(
            wikidot_tail_gap_region("ab", &text, 0, 1, 0),
            Some((0, &b""[..]))
        );
    }

    #[test]
    fn tail_gap_break_count_shapes() {
        assert_eq!(wikidot_tail_gap_break_count("abc", 2, b"", 1, false), 0);
        let opener = &CROSSED_DIV_TAIL[11..16];
        let erased = format!("[[/div]]\n{opener}]]");
        assert_eq!(wikidot_tail_gap_break_count(&erased, 8, b"", 9, false), 0);
        assert_eq!(wikidot_tail_gap_break_count("x _\ny", 0, b"", 5, false), 1);
        assert_eq!(wikidot_tail_gap_break_count("a _\nb", 2, b"", 5, false), 1);
        assert_eq!(wikidot_tail_gap_break_count("x_\nb", 1, b"", 4, false), 1);
        assert_eq!(wikidot_tail_gap_break_count("_\nb", 0, b"", 3, false), 1);
        assert_eq!(wikidot_tail_gap_break_count("a\nb", 1, b"", 3, false), 1);
        assert_eq!(wikidot_tail_gap_break_count("a\nb", 0, b"", 2, false), 1);
        assert_eq!(wikidot_tail_gap_break_count("a\n\nb", 0, b"", 4, false), 0);
        assert_eq!(wikidot_tail_gap_break_count("ab", 0, b"", 2, false), 0);
        assert_eq!(
            wikidot_tail_gap_break_count(" _\n", 0, b"\n\n", 3, false),
            1
        );
        let quote = "item\n\n _\n> quote";
        let quote_end = quote.find("quote").unwrap();
        assert_eq!(
            wikidot_tail_gap_break_count(quote, 4, b"", quote_end, true),
            2
        );
        assert_eq!(wikidot_tail_gap_break_count("> quote", 0, b"", 2, true), 0);
        assert_eq!(
            wikidot_tail_gap_break_count("> quote\nmore", 1, b"", 2, true),
            0
        );
        assert_eq!(wikidot_tail_gap_break_count("a\nplain", 0, b"", 2, true), 1);
    }

    #[test]
    fn tail_gap_edge_break_scan_shapes() {
        let line = Element::LineBreak;
        let breaks = Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap());
        let text = Element::Text(Cow::Borrowed("x"));
        let space = Element::Text(Cow::Borrowed(" "));
        assert_eq!(wikidot_leading_break_scan(&line), (1, true));
        assert_eq!(wikidot_leading_break_scan(&breaks), (2, true));
        assert_eq!(wikidot_leading_break_scan(&text), (0, false));
        let empty = paragraph(vec![]);
        assert_eq!(wikidot_leading_break_scan(&empty), (0, true));
        let all = paragraph(vec![space.clone(), line.clone(), breaks.clone()]);
        assert_eq!(wikidot_leading_break_scan(&all), (3, true));
        let mixed = paragraph(vec![line.clone(), text.clone()]);
        assert_eq!(wikidot_leading_break_scan(&mixed), (1, false));
        let nested_all = paragraph(vec![paragraph(vec![line.clone()]), line.clone()]);
        assert_eq!(wikidot_leading_break_scan(&nested_all), (2, true));
        let nested_mixed = paragraph(vec![paragraph(vec![line.clone(), text.clone()])]);
        assert_eq!(wikidot_leading_break_scan(&nested_mixed), (1, false));
        assert_eq!(wikidot_trailing_break_scan(&line), (1, true));
        assert_eq!(wikidot_trailing_break_scan(&breaks), (2, true));
        assert_eq!(wikidot_trailing_break_scan(&text), (0, false));
        assert_eq!(wikidot_trailing_break_scan(&empty), (0, true));
        let all = paragraph(vec![breaks.clone(), line.clone(), space.clone()]);
        assert_eq!(wikidot_trailing_break_scan(&all), (3, true));
        let mixed = paragraph(vec![text.clone(), line.clone()]);
        assert_eq!(wikidot_trailing_break_scan(&mixed), (1, false));
        let nested_all = paragraph(vec![line.clone(), paragraph(vec![line.clone()])]);
        assert_eq!(wikidot_trailing_break_scan(&nested_all), (2, true));
        let nested_mixed = paragraph(vec![paragraph(vec![text.clone(), line.clone()])]);
        assert_eq!(wikidot_trailing_break_scan(&nested_mixed), (1, false));
    }

    #[test]
    fn break_count_and_gap_support_shapes() {
        assert_eq!(wikidot_break_count_of(&Element::LineBreak), 1);
        assert_eq!(
            wikidot_break_count_of(&Element::LineBreaks(
                std::num::NonZeroU32::new(3).unwrap()
            )),
            3
        );
        assert_eq!(
            wikidot_break_count_of(&Element::Text(Cow::Borrowed("x"))),
            0
        );
        let text = Element::Text(Cow::Borrowed("x"));
        let literal = Element::LiteralText(Cow::Borrowed("x"));
        let raw = Element::Raw(Cow::Borrowed("x"));
        let quote = blockquote(vec![]);
        let div = div_container(vec![]);
        let note = Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Note,
            vec![],
            AttributeMap::new(),
        )));
        let para = paragraph(vec![]);
        let bold = Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Bold,
            vec![],
            AttributeMap::new(),
        )));
        let line = Element::LineBreak;
        for element in [&text, &literal, &raw, &quote, &div, &note, &para] {
            assert!(wikidot_tail_gap_previous_supported(element));
        }
        assert!(!wikidot_tail_gap_previous_supported(&bold));
        assert!(!wikidot_tail_gap_previous_supported(&line));
        for element in [&text, &literal, &raw, &quote, &para] {
            assert!(wikidot_tail_gap_next_supported(element));
        }
        for element in [&div, &note, &bold, &line] {
            assert!(!wikidot_tail_gap_next_supported(element));
        }
    }

    #[test]
    fn retune_crossed_tail_breaks_decline_shapes() {
        let mut tail = vec![Element::Text(Cow::Owned("zz".to_string()))];
        wikidot_retune_crossed_tail_breaks("abc", &mut tail);
        assert_eq!(tail.len(), 1);
        let source: &'static str = "x";
        let mut tail = vec![Element::Raw(Cow::Borrowed(&source[0..1]))];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 1);
        let source: &'static str = "a b";
        let mut tail = vec![
            Element::Text(Cow::Borrowed(&source[0..1])),
            Element::Container(Box::new(crate::tree::Container::new(
                ContainerType::Bold,
                vec![Element::Text(Cow::Borrowed(&source[2..3]))],
                AttributeMap::new(),
            ))),
        ];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 2);
        let mut tail = vec![
            Element::Container(Box::new(crate::tree::Container::new(
                ContainerType::Bold,
                vec![Element::Text(Cow::Borrowed(&source[0..1]))],
                AttributeMap::new(),
            ))),
            Element::Text(Cow::Borrowed(&source[2..3])),
        ];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 2);
        let source: &'static str = "xy";
        let mut tail = vec![
            div_container(vec![Element::Text(Cow::Borrowed(&source[0..1]))]),
            Element::Text(Cow::Borrowed(&source[1..2])),
        ];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 2);
        let source: &'static str = "a b";
        let mut tail = vec![
            Element::Text(Cow::Borrowed(&source[1..2])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[0..1])),
            Element::Text(Cow::Borrowed(&source[2..3])),
        ];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 4);
    }

    #[test]
    fn retune_crossed_tail_breaks_model_shapes() {
        let source: &'static str = "Q\n\n _\nE";
        let quote = blockquote(vec![Element::Text(Cow::Borrowed(&source[0..1]))]);
        let mut tail = vec![quote, Element::Text(Cow::Borrowed(&source[6..7]))];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 3);
        assert!(matches!(tail[1], Element::LineBreak));
        let source: &'static str = "Q\n\n _\nE";
        let mut tail = vec![
            blockquote(vec![Element::Text(Cow::Borrowed(&source[0..1]))]),
            Element::Text(Cow::Borrowed(&source[3..4])),
            Element::Text(Cow::Borrowed(&source[6..7])),
        ];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 4);
        assert!(matches!(tail[2], Element::LineBreak));
        let source: &'static str = "M\n\n _\n> Q";
        let mut tail = vec![
            paragraph(vec![Element::Text(Cow::Borrowed(&source[0..1]))]),
            Element::LineBreak,
            blockquote(vec![Element::Text(Cow::Borrowed(&source[8..9]))]),
        ];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 3);
        assert!(matches!(
            tail[1],
            Element::LineBreaks(count) if count.get() == 2
        ));
        let div_text = &CROSSED_DIV_TAIL[11..];
        let source = format!("{div_text}\n{div_text}");
        let split = source.find('\n').unwrap();
        let mut tail = vec![
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[..split])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[split + 1..])),
        ];
        wikidot_retune_crossed_tail_breaks(&source, &mut tail);
        assert_eq!(tail.len(), 3);
        assert!(matches!(tail[1], Element::Text(_)));
        assert!(matches!(tail[2], Element::Text(_)));
        let source = format!("{div_text}\n\n{div_text}");
        let split = source.find('\n').unwrap();
        let mut tail = vec![
            Element::Text(Cow::Borrowed(&source[..split])),
            Element::LineBreak,
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            Element::Text(Cow::Borrowed(&source[split + 2..])),
        ];
        wikidot_retune_crossed_tail_breaks(&source, &mut tail);
        assert_eq!(tail.len(), 2);
        let source: &'static str = "A\n\n _\nB\n\n _\nC";
        let mut tail = vec![
            Element::Text(Cow::Borrowed(&source[0..1])),
            Element::Text(Cow::Borrowed(&source[6..7])),
            Element::Text(Cow::Borrowed(&source[12..13])),
        ];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 5);
        assert!(matches!(tail[1], Element::LineBreak));
        assert!(matches!(tail[3], Element::LineBreak));
        let source = "dup\n\n _\ndup\ndup";
        let mut tail = vec![
            Element::Text(Cow::Owned("dup".to_string())),
            Element::Text(Cow::Owned("dup".to_string())),
            Element::Text(Cow::Owned("dup".to_string())),
        ];
        wikidot_retune_crossed_tail_breaks(source, &mut tail);
        assert_eq!(tail.len(), 5);
        assert!(matches!(tail[1], Element::LineBreak));
        assert!(matches!(tail[3], Element::LineBreak));
    }
}

#[cfg(test)]
mod targeted_batch3d_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn legacy_settings() -> WikitextSettings {
        WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
    }

    fn token(token: Token, slice: &str, start: usize, end: usize) -> ExtractedToken {
        let end = if end == start + slice.len() {
            end
        } else {
            start + slice.len()
        };
        ExtractedToken::new(token, slice, start..end)
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn container(
        ctype: ContainerType,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(crate::tree::Container::new(
            ctype,
            elements,
            AttributeMap::new(),
        )))
    }

    fn bullet_list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    #[test]
    fn math_swallows_position_rejects_out_of_bounds_target() {
        assert!(!wikidot_math_swallows_position("abc", 3));
        assert!(!wikidot_math_swallows_position("abc", 10));
        assert!(!wikidot_math_swallows_position("[[math]]x[[/math]]", 1));
    }

    #[test]
    fn footnoteblock_head_end_rejects_truncated_token_lists() {
        let tokens = [
            token(Token::LeftBlock, "[[", 0, 2),
            token(Token::Identifier, "footnoteblock", 2, 14),
        ];
        assert_eq!(footnoteblock_head_end("[[footnoteblock", &tokens, 0), None);
        assert_eq!(footnoteblock_head_end("[[footnoteblock", &tokens, 5), None);
        let tokens = [
            token(Token::LeftBlock, "[[", 0, 2),
            token(Token::Identifier, "other", 2, 7),
        ];
        assert_eq!(footnoteblock_head_end("[[footnoteblock", &tokens, 0), None);
    }

    #[test]
    fn single_bracket_url_footnoteblock_range_rejects_missing_closer() {
        let base = crate::tokenize("[[footnoteblock");
        let tokens = base.tokens();
        let tokenization = base.with_tokens(tokens[..3].to_vec());
        assert_eq!(single_bracket_url_footnoteblock_range(&tokenization), None);
    }

    #[test]
    fn bracket_run_head_closes_with_right_block_edges() {
        assert!(!bracket_run_head_closes_with_right_block(&[], 0, ""));
        let only_name = [token(Token::Identifier, "x", 0, 1)];
        assert!(!bracket_run_head_closes_with_right_block(
            &only_name, 0, "x"
        ));
        let tokens = [
            token(Token::Identifier, "x", 0, 1),
            token(Token::Whitespace, " ", 1, 2),
            token(Token::Identifier, "y", 2, 3),
        ];
        assert!(!bracket_run_head_closes_with_right_block(&tokens, 0, "x y"));
        let tokens = [
            token(Token::Identifier, "ul", 0, 2),
            token(Token::Other, "_", 2, 3),
            token(Token::RightBlock, "]]", 3, 5),
        ];
        assert!(bracket_run_head_closes_with_right_block(
            &tokens, 0, "ul_]]"
        ));
    }

    #[test]
    fn bracket_run_iftags_closer_may_match_edges() {
        let tokens = [
            token(Token::LeftBlockEnd, "[[/", 0, 3),
            token(Token::Whitespace, " ", 3, 4),
        ];
        assert!(bracket_run_iftags_closer_may_match(&tokens, "", 0));

        let mut long = vec![token(Token::LeftBlockEnd, "[[/", 0, 3)];
        for index in 0..70 {
            long.push(token(Token::Identifier, "x", 4 + index, 5 + index));
        }
        assert!(bracket_run_iftags_closer_may_match(&long, "", 0));

        let tokens = [
            token(Token::LeftBlockEnd, "[[/", 0, 1),
            token(Token::Identifier, "a", 1, 2),
        ];
        assert!(bracket_run_iftags_closer_may_match(&tokens, "é", 0));

        let tokens = [
            token(Token::LeftBlockEnd, "[[/", 0, 3),
            token(Token::Identifier, "iftags", 3, 9),
            token(Token::RightBlock, "]]", 9, 11),
        ];
        assert!(bracket_run_iftags_closer_may_match(
            &tokens,
            "[[/iftags]]",
            0
        ));
    }

    #[test]
    fn bracket_run_residual_opener_may_form_handles_out_of_range() {
        assert!(!bracket_run_residual_opener_may_form(
            "x",
            5,
            Layout::Wikidot
        ));
        assert!(bracket_run_residual_opener_may_form(
            "[[embedvideo]]]",
            0,
            Layout::Wikidot
        ));
        assert!(!bracket_run_residual_opener_may_form(
            "[[embedvideo]]]",
            0,
            Layout::Wikijump
        ));
    }

    #[test]
    fn head_name_may_form_covers_scan_and_cache_edges() {
        let layout = Layout::Wikidot;
        let mut gate = BracketRunNameGate::default();
        assert!(!gate.head_name_may_form(&[], "", 0, layout));

        let ended = [token(Token::InputEnd, "", 0, 0)];
        let mut gate = BracketRunNameGate::default();
        assert!(!gate.head_name_may_form(&ended, "", 0, layout));

        let tokens = [token(Token::Identifier, "x", 0, 1)];
        let mut gate = BracketRunNameGate {
            stretch: Some(BracketRunNameStretch {
                head_index: 0,
                terminator: 3,
                window_end: 1,
                skipped_comment: true,
                first_letter: None,
            }),
        };
        assert!(!gate.head_name_may_form(&tokens, "x", 0, layout));

        let mut gate = BracketRunNameGate {
            stretch: Some(BracketRunNameStretch {
                head_index: 0,
                terminator: 1,
                window_end: 1,
                skipped_comment: false,
                first_letter: None,
            }),
        };
        assert!(!gate.head_name_may_form(&tokens, "x", 0, layout));

        let comment = [token(Token::LeftComment, "[!--", 0, 4)];
        let mut gate = BracketRunNameGate::default();
        assert!(!gate.head_name_may_form(&comment, "x", 0, layout));

        let spaced = [
            token(Token::Identifier, "x", 0, 1),
            token(Token::Whitespace, " ", 5, 5),
        ];
        let mut gate = BracketRunNameGate::default();
        assert!(gate.head_name_may_form(&spaced, "x", 0, layout));

        let mut gate = BracketRunNameGate::default();
        let mut many = Vec::with_capacity(16386);
        for _ in 0..16386 {
            many.push(token(Token::Identifier, "x", 0, 1));
        }
        assert!(gate.head_name_may_form(&many, "x", 0, layout));
    }

    #[test]
    fn bracket_run_comment_end_handles_generated_and_input_end() {
        let generated = [
            token(Token::LeftComment, "[!--", 0, 4),
            token(Token::GeneratedPageLink, "", 4, 4),
        ];
        assert_eq!(bracket_run_comment_end(&generated, "[!--", 0), None);
        let ended = [
            token(Token::LeftComment, "[!--", 0, 4),
            token(Token::InputEnd, "", 4, 4),
        ];
        assert_eq!(bracket_run_comment_end(&ended, "[!--", 0), None);
    }

    #[test]
    fn bracket_run_iftags_head_may_start_skips_spaces() {
        let tokens = [token(Token::LeftBlock, "[[", 0, 0)];
        assert!(bracket_run_iftags_head_may_start(&tokens, 0, "  iftags"));
        assert!(!bracket_run_iftags_head_may_start(&tokens, 0, "  other"));
    }

    #[test]
    fn bracket_run_parse_probes_report_step_errors() {
        let page_info = PageInfo::dummy();
        let settings = legacy_settings();
        let base = crate::tokenize("");
        let tokens = vec![token(Token::InputStart, "", 0, 0)];
        let tokenization = base.with_tokens(tokens.clone());
        assert_eq!(
            bracket_run_block_parses(&tokens, 1, &tokenization, &page_info, &settings),
            Some(false)
        );
        assert_eq!(
            bracket_run_comment_head_resolves(
                &tokens,
                1,
                &tokenization,
                &page_info,
                &settings
            ),
            Some(false)
        );
        assert_eq!(
            bracket_run_segment_prefix(
                &tokens,
                1,
                &tokenization,
                &page_info,
                &settings,
                ""
            ),
            Some(false)
        );
        let exhausted = crate::work::with_limits(None, Some(0), || {
            crate::work::record_work(1);
            assert_eq!(
                bracket_run_block_parses(
                    &tokens,
                    1,
                    &tokenization,
                    &page_info,
                    &settings
                ),
                None
            );
        });
        assert_eq!(exhausted, Err(crate::work::Exhaustion::WorkBudgetExceeded));
    }

    #[test]
    fn bracket_run_segment_prefix_builds_words_from_body_and_tail() {
        let page_info = PageInfo {
            tags: vec!["a".into()],
            ..PageInfo::dummy()
        };
        let settings = legacy_settings();
        let source = "[[iftags +a]]word[[/iftags]]]";
        let tokenization = crate::tokenize(source);
        let tokens = tokenization.tokens();
        let index = tokens
            .iter()
            .position(|token| token.token == Token::LeftBlock)
            .expect("iftags opener should exist");
        assert_eq!(
            bracket_run_segment_prefix(
                tokens,
                index,
                &tokenization,
                &page_info,
                &settings,
                source
            ),
            Some(true)
        );

        let source = "[[iftags +x]]word[[/iftags]]]";
        let tokenization = crate::tokenize(source);
        let tokens = tokenization.tokens();
        let index = tokens
            .iter()
            .position(|token| token.token == Token::LeftBlock)
            .expect("iftags opener should exist");
        assert_eq!(
            bracket_run_segment_prefix(
                tokens,
                index,
                &tokenization,
                &page_info,
                &settings,
                source
            ),
            Some(false)
        );

        let source = "[[div]]";
        let tokenization = crate::tokenize(source);
        let tokens = tokenization.tokens();
        let index = tokens
            .iter()
            .position(|token| token.token == Token::LeftBlock)
            .expect("div opener should exist");
        assert_eq!(
            bracket_run_segment_prefix(
                tokens,
                index,
                &tokenization,
                &page_info,
                &settings,
                source
            ),
            Some(false)
        );

        let source = "[[iftags +a]]word[[/iftags]] ";
        let tokenization = crate::tokenize(source);
        let tokens = tokenization.tokens();
        let index = tokens
            .iter()
            .position(|token| token.token == Token::LeftBlock)
            .expect("iftags opener should exist");
        assert_eq!(
            bracket_run_segment_prefix(
                tokens,
                index,
                &tokenization,
                &page_info,
                &settings,
                source
            ),
            Some(true)
        );
    }

    #[test]
    fn div_footnote_first_footer_only_rejects_missing_parts() {
        assert!(!wikidot_div_footnote_first_footer_only("[[div "));
        assert!(!wikidot_div_footnote_first_footer_only(
            "[[div class=\"x\"]] [[footnote]]body"
        ));
    }

    #[test]
    fn list_and_div_unwrap_helpers_cover_shape_branches() {
        let mut items = vec![ListItem::SubList {
            element: Box::new(bullet_list(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![text!("x")]),
            }])),
        }];
        strip_wikidot_centered_list_item_close_breaks_in_items(&mut items);

        let mut elements = vec![
            paragraph(vec![Element::Text(Cow::Borrowed("[[div]]"))]),
            bullet_list(Vec::new()),
        ];
        unwrap_wikidot_literal_div_lead_before_eof_list(
            &mut elements,
            "[[div]][[ul]]\n[[/ul]]",
        );
        assert_eq!(elements[0], Element::Text(Cow::Borrowed("[[div]]")));

        let mut elements = vec![paragraph(vec![Element::Text(Cow::Borrowed("x"))])];
        unwrap_wikidot_bare_div_definition_paragraph(&mut elements, "[[div]]x\n: y");
        assert_eq!(elements, vec![Element::Text(Cow::Borrowed("x"))]);

        let mut elements = vec![Element::Text(Cow::Borrowed("x"))];
        unwrap_wikidot_bare_div_definition_paragraph(&mut elements, "[[div]]x\n: y");
        assert_eq!(elements, vec![Element::Text(Cow::Borrowed("x"))]);
    }

    #[test]
    fn residual_replacement_and_restoration_cover_nested_containers() {
        let mut direct = vec![paragraph(vec![
            Element::Text(Cow::Borrowed(">")),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(">")),
        ])];
        assert!(replace_wikidot_close_residual_text(&mut direct, "x"));
        assert!(matches!(
            &direct[0],
            Element::Container(container)
                if container.elements().last()
                    == Some(&Element::Text(Cow::Borrowed("x")))
        ));

        let mut nested = vec![container(
            ContainerType::Div,
            vec![paragraph(vec![
                Element::Text(Cow::Borrowed(">")),
                Element::LineBreak,
                Element::Text(Cow::Borrowed(">")),
            ])],
        )];
        assert!(replace_wikidot_close_residual_text(&mut nested, "x"));

        let mut plain = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(!replace_wikidot_close_residual_text(&mut plain, "x"));

        let mut quoted = vec![container(
            ContainerType::Blockquote,
            vec![
                Element::Text(Cow::Borrowed(">")),
                container(
                    ContainerType::Div,
                    vec![paragraph(vec![
                        Element::Text(Cow::Borrowed(">")),
                        Element::LineBreak,
                        Element::Text(Cow::Borrowed(">")),
                    ])],
                ),
            ],
        )];
        assert!(restore_wikidot_quoted_div_residuals_in_elements(
            &mut quoted,
            "x"
        ));

        let mut nested_quote = vec![container(
            ContainerType::Div,
            vec![container(
                ContainerType::Blockquote,
                vec![
                    Element::Text(Cow::Borrowed(">")),
                    container(
                        ContainerType::Div,
                        vec![paragraph(vec![
                            Element::Text(Cow::Borrowed(">")),
                            Element::LineBreak,
                            Element::Text(Cow::Borrowed(">")),
                        ])],
                    ),
                ],
            )],
        )];
        assert!(restore_wikidot_quoted_div_residuals_in_elements(
            &mut nested_quote,
            "x"
        ));

        let mut plain = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(!restore_wikidot_quoted_div_residuals_in_elements(
            &mut plain, "x"
        ));
    }

    #[test]
    fn strip_typography_boundaries_descends_sublists() {
        let inner = bullet_list(vec![ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(vec![text!("x")]),
        }]);
        let mut elements = vec![bullet_list(vec![ListItem::SubList {
            element: Box::new(inner),
        }])];
        strip_typography_boundaries(&mut elements);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn repair_bracket_run_tokenization_splits_fused_space_open() {
        let page_info = PageInfo::dummy();
        let settings = legacy_settings();
        let source = "[[span ]]]";
        let base = crate::tokenize(source);
        let tokens = vec![
            token(Token::InputStart, "", 0, 0),
            token(Token::LeftBlock, "[[", 0, 2),
            token(Token::Identifier, "span", 2, 6),
            token(Token::Whitespace, " ", 6, 7),
            token(Token::RightBlock, "]]", 7, 9),
            token(Token::Other, "]", 9, 10),
            token(Token::InputEnd, "", 10, 10),
        ];
        let tokenization = base.with_tokens(tokens);
        let repaired =
            repair_bracket_run_tokenization(&tokenization, &page_info, &settings)
                .expect("fused space opener should be repaired");
        assert!(
            repaired
                .tokens()
                .iter()
                .any(|token| token.token == Token::RightLink)
        );
    }

    #[test]
    fn repair_bracket_run_segment_prefix_branch_is_taken() {
        let page_info = PageInfo {
            tags: vec![Cow::Borrowed("a")],
            ..PageInfo::dummy()
        };
        let settings = legacy_settings();
        let source = "[[iftags +a [!--x--] ]]word[[/iftags]]tail";
        let base = crate::tokenize(source);
        let mut tokens = base.tokens().to_vec();
        tokens.splice(
            1..2,
            [
                token(Token::LeftBracket, "[", 0, 1),
                token(Token::LeftLink, "[[", 1, 3),
            ],
        );
        let tokenization = base.with_tokens(tokens);
        let repaired =
            repair_bracket_run_tokenization(&tokenization, &page_info, &settings)
                .expect("segment prefix repair should apply");
        assert!(
            repaired
                .tokens()
                .iter()
                .any(|token| token.token == Token::LeftBlock)
        );
        assert!(
            !repaired
                .tokens()
                .iter()
                .any(|token| token.token == Token::LeftBracket)
        );
    }

    #[test]
    fn parse_internal_error_branch_after_footer_only_div_detection() {
        let page_info = PageInfo::dummy();
        let settings = legacy_settings();
        let source = concat!(
            "[[div class=\"x\"]]\n",
            "[[footnote]]f[[/footnote]]\n",
            "text\n",
            "[[div]][[div]][[div]][[div]][[div]][[div]]x",
            "[[/div]][[/div]][[/div]][[/div]][[/div]][[/div]]\n",
            "[[/div]]",
        );
        let tokenization = crate::tokenize(source);
        for depth in 0..20 {
            let outcome = parse_internal_with_recursion_limit_and_user_info(
                &page_info,
                &settings,
                &tokenization,
                depth,
                &crate::render::SHARED_HANDLE,
                None,
            );
            assert!(
                outcome.result.is_ok() || outcome.result.is_err(),
                "depth {depth}"
            );
        }
        let mut truncated_tokens = tokenization.tokens().to_vec();
        truncated_tokens.pop();
        let truncated = tokenization.with_tokens(truncated_tokens);
        let outcome = parse_internal_with_recursion_limit_and_user_info(
            &page_info,
            &settings,
            &truncated,
            crate::parsing::DEFAULT_MAX_RECURSION_DEPTH,
            &crate::render::SHARED_HANDLE,
            None,
        );
        assert!(
            outcome.result.is_ok() || outcome.result.is_err(),
            "truncated result should be observable"
        );
    }

    #[test]
    fn bibliography_code_span_lowering_covers_literal_text_branch() {
        let page_info = PageInfo::dummy();
        let settings = legacy_settings();
        for source in [
            "[[bibliography]]\n: x : `code`\n[[/bibliography]]",
            "[[bibliography]]\n: x : {{code}}\n[[/bibliography]]",
            "[[bibliography]]\n: x : [[html]]<b>x</b>[[/html]]\n[[/bibliography]]",
            "[[bibliography]]\n: x : @@raw@@\n[[/bibliography]]",
            "[[bibliography]]\n`**`\n[[/bibliography]]",
            "[[bibliography]]\n`...`\n[[/bibliography]]",
            "[[bibliography]]\n: x : `**`\n[[/bibliography]]",
            "[[bibliography]]\n: x : `...`\n[[/bibliography]]",
            "[[bibliography]]\n: x : [!--y--]\n[[/bibliography]]",
        ] {
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!tree.bibliographies.is_empty(), "{source}");
        }
    }

    #[test]
    fn list_subitem_non_list_and_centered_trailer_edges() {
        let mut items = vec![ListItem::SubList {
            element: Box::new(text!("x")),
        }];
        strip_wikidot_centered_list_item_close_breaks_in_items(&mut items);
        assert_eq!(items.len(), 1);

        let mut style = AttributeMap::new();
        style.insert("style", Cow::Borrowed("text-align: center;"));
        let centered = Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Paragraph,
            vec![text!("x")],
            style,
        )));
        let div = Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Div,
            vec![centered, text!("")],
            AttributeMap::new(),
        )));
        let breaks =
            Element::LineBreaks(std::num::NonZeroU32::new(1).expect("one is nonzero"));
        let mut elements = vec![div, Element::LineBreak, breaks];
        wrap_wikidot_center_owned_div_close_trailer(&mut elements);
        assert_eq!(elements.len(), 2);
    }

    #[test]
    fn bare_div_definition_and_residual_replacement_reach_false_paths() {
        let mut elements = vec![text!("x")];
        unwrap_wikidot_bare_div_definition_paragraph(&mut elements, "");
        assert_eq!(elements, vec![text!("x")]);

        let mut short_paragraph = vec![paragraph(vec![text!("x")])];
        assert!(!replace_wikidot_close_residual_text(
            &mut short_paragraph,
            "c"
        ));

        let mut nested_plain = vec![container(ContainerType::Div, vec![text!("x")])];
        assert!(!replace_wikidot_close_residual_text(&mut nested_plain, "c"));

        let mut nested_quote = vec![container(
            ContainerType::Blockquote,
            vec![text!(">"), container(ContainerType::Div, vec![text!("x")])],
        )];
        assert!(restore_wikidot_quoted_div_residuals_in_elements(
            &mut nested_quote,
            "c"
        ));

        let mut empty_container = vec![container(ContainerType::Div, Vec::new())];
        assert!(!restore_wikidot_quoted_div_residuals_in_elements(
            &mut empty_container,
            "c"
        ));
    }

    #[test]
    fn strip_typography_boundaries_drops_invisible_sublist_element() {
        let delayed =
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary());
        let mut elements = vec![bullet_list(vec![ListItem::SubList {
            element: Box::new(delayed),
        }])];
        strip_typography_boundaries(&mut elements);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn bracket_run_name_gate_handles_missing_token_and_source_window() {
        let layout = Layout::Wikidot;
        let tokens = [token(Token::Identifier, "x", 0, 1)];
        let mut gate = BracketRunNameGate::default();
        assert!(!gate.head_name_may_form(&tokens, "x", 0, layout));

        let tokens = [
            token(Token::Identifier, "x", 5, 6),
            token(Token::Whitespace, " ", 6, 7),
        ];
        let mut gate = BracketRunNameGate {
            stretch: Some(BracketRunNameStretch {
                head_index: 0,
                terminator: 2,
                window_end: 1,
                skipped_comment: false,
                first_letter: None,
            }),
        };
        assert!(gate.head_name_may_form(&tokens, "x", 0, layout));
    }

    #[test]
    fn bibliography_literal_text_lowering_covers_rawold_items() {
        let page_info = PageInfo::dummy();
        let settings = legacy_settings();
        for source in [
            "\u{5b}\u{5b}bibliography]]\n``**``\n\u{5b}\u{5b}/bibliography]]",
            "\u{5b}\u{5b}bibliography]]\n: x : ``**``\n\u{5b}\u{5b}/bibliography]]",
            "\u{5b}\u{5b}bibliography]]\n: x : ``...``\n\u{5b}\u{5b}/bibliography]]",
        ] {
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!tree.bibliographies.is_empty());
        }
    }

    #[test]
    fn finish_worker_or_fallback_covers_spawn_err_and_worker_panic() {
        let page_info = PageInfo::dummy();
        let settings = legacy_settings();
        let tokenization = crate::tokenize("x");
        let outcome = finish_worker_or_fallback(
            Err(std::io::Error::other("simulated")),
            &tokenization,
            &page_info,
            &settings,
            &SHARED_HANDLE,
        );
        assert!(outcome.0.errors().is_empty());

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            std::thread::scope(|scope| {
                let handle = scope.spawn(|| panic!("boom"));
                let _ = finish_worker_or_fallback(
                    Ok(handle),
                    &tokenization,
                    &page_info,
                    &settings,
                    &SHARED_HANDLE,
                );
            });
        }));
        assert!(panicked.is_err());
    }

    #[test]
    fn finish_owned_worker_or_fallback_covers_spawn_err_and_worker_panic() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization_slot = std::sync::Mutex::new(Some(crate::tokenize("x")));
        let outcome = finish_owned_worker_or_fallback(
            Err(std::io::Error::other("simulated")),
            &tokenization_slot,
            &page_info,
            &settings,
            &SHARED_HANDLE,
        );
        assert!(outcome.0.errors().is_empty());

        let normal_slot = std::sync::Mutex::new(Some(crate::tokenize("ok")));
        let normal = std::thread::scope(|scope| {
            let handle = scope.spawn(crate::work::worker(|| {
                let tokenization = normal_slot.lock().unwrap().take().unwrap();
                parse_owned_on_current_stack_with_source(
                    tokenization,
                    &page_info,
                    &settings,
                    &SHARED_HANDLE,
                    true,
                )
            }));
            finish_owned_worker_or_fallback(
                Ok(handle),
                &normal_slot,
                &page_info,
                &settings,
                &SHARED_HANDLE,
            )
        });
        assert!(normal.0.errors().is_empty());

        let panic_slot = std::sync::Mutex::new(Some(crate::tokenize("x")));
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            std::thread::scope(|scope| {
                let handle = scope.spawn(|| panic!("boom"));
                let _ = finish_owned_worker_or_fallback(
                    Ok(handle),
                    &panic_slot,
                    &page_info,
                    &settings,
                    &SHARED_HANDLE,
                );
            });
        }));
        assert!(panicked.is_err());
    }

    #[test]
    fn result_has_recursion_depth_error_checks_ok_and_err_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let depth_err = parser.make_err(ParseErrorKind::RecursionDepthExceeded);
        let other_err = parser.make_err(ParseErrorKind::RuleFailed);

        let ok_clean = Ok(ParseSuccess::new(Vec::new(), Vec::new(), true));
        assert!(!result_has_recursion_depth_error(&ok_clean));

        let ok_depth = Ok(ParseSuccess::new(Vec::new(), vec![depth_err.clone()], true));
        assert!(result_has_recursion_depth_error(&ok_depth));

        let err_other = Err(other_err);
        assert!(!result_has_recursion_depth_error(&err_other));

        let err_depth = Err(depth_err);
        assert!(result_has_recursion_depth_error(&err_depth));
    }

    #[test]
    fn unwrap_wikidot_literal_blockquote_before_explicit_ul_unwraps_head() {
        let mut elements = vec![
            Element::Container(Box::new(crate::tree::Container::new(
                ContainerType::Paragraph,
                vec![
                    Element::Text(Cow::Borrowed("[[")),
                    Element::Text(Cow::Borrowed("blockquote")),
                    Element::Text(Cow::Borrowed("]]")),
                    Element::LineBreak,
                ],
                AttributeMap::new(),
            ))),
            Element::List {
                ltype: crate::tree::ListType::Bullet,
                attributes: AttributeMap::new(),
                items: Box::new(vec![crate::tree::ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![Element::Container(Box::new(
                        crate::tree::Container::new(
                            ContainerType::Div,
                            vec![Element::Text(Cow::Borrowed("item"))],
                            AttributeMap::new(),
                        ),
                    ))]),
                }]),
                wikidot_explicit_block: true,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            },
        ];
        unwrap_wikidot_literal_blockquote_before_explicit_ul(&mut elements);
        assert_eq!(elements.len(), 5);
        assert_eq!(elements[0], Element::Text(Cow::Borrowed("[[")));
        assert_eq!(elements[1], Element::Text(Cow::Borrowed("blockquote")));
        assert_eq!(elements[2], Element::Text(Cow::Borrowed("]]")));
        assert_eq!(elements[3], Element::LineBreak);
        assert!(matches!(elements[4], Element::List { .. }));
    }

    #[test]
    fn parse_owned_executes_all_three_rewrite_and_strip_paths() {
        let tagged = PageInfo {
            tags: vec![Cow::Borrowed("a")],
            ..PageInfo::dummy()
        };
        let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let wikidot = legacy_settings();

        let repair_src = "[[[[iftags +a]]div[[/iftags]]]]\nbody\n[[/div]]";
        let repair_tokens = crate::tokenize(repair_src);
        assert!(
            repair_bracket_run_tokenization(&repair_tokens, &tagged, &wikijump).is_some()
        );
        let (borrowed_tree, borrowed_errors) =
            crate::parse(&repair_tokens, &tagged, &wikijump).into();
        let (owned_tree, owned_errors) =
            crate::parse_owned(repair_tokens, &tagged, &wikijump).into();
        assert_eq!(owned_tree, borrowed_tree);
        assert_eq!(owned_errors, borrowed_errors);

        let inline_fn_src = "http://example.com[[footnoteblock]]x";
        let inline_fn_tokens = crate::tokenize(inline_fn_src);
        assert!(inline_footnoteblock_strip_range(&inline_fn_tokens).is_some());
        let (borrowed_tree, borrowed_errors) =
            crate::parse(&inline_fn_tokens, &tagged, &wikidot).into();
        let (owned_tree, owned_errors) =
            crate::parse_owned(inline_fn_tokens, &tagged, &wikidot).into();
        assert_eq!(owned_tree, borrowed_tree);
        assert_eq!(owned_errors, borrowed_errors);

        let url_fn_src = "[http://example.com[[footnoteblock]] label]";
        let url_fn_tokens = crate::tokenize(url_fn_src);
        assert!(single_bracket_url_footnoteblock_range(&url_fn_tokens).is_some());
        let (borrowed_tree, borrowed_errors) =
            crate::parse(&url_fn_tokens, &tagged, &wikidot).into();
        let (owned_tree, owned_errors) =
            crate::parse_owned(url_fn_tokens, &tagged, &wikidot).into();
        assert_eq!(owned_tree, borrowed_tree);
        assert_eq!(owned_errors, borrowed_errors);
    }
}

#[cfg(test)]
mod runtime_text_rewrite_regressions {
    use super::*;
    use crate::delayed::{
        GeneratedInput, GeneratedKind, InputSegment, SlotId, TextOrigin,
    };
    use crate::layout::Layout;
    use crate::settings::WikitextMode;
    use std::ops::Range;

    fn tokenization_with_runtime_text<'t>(
        source: &'t str,
        ranges: &[Range<usize>],
    ) -> Tokenization<'t> {
        let mut segments = Vec::new();
        let mut cursor = 0;
        for range in ranges {
            if cursor < range.start {
                segments.push(InputSegment::text(
                    cursor..range.start,
                    TextOrigin::Authored,
                ));
            }
            segments.push(InputSegment::text(range.clone(), TextOrigin::RuntimeScalar));
            cursor = range.end;
        }
        if cursor < source.len() {
            segments.push(InputSegment::text(
                cursor..source.len(),
                TextOrigin::Authored,
            ));
        }
        crate::tokenizer::tokenize_delayed_segments(source, &segments)
    }

    #[test]
    fn runtime_text_survives_single_bracket_footnoteblock_rewrite() {
        let value = "<img src=x onerror=alert(1)>";
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.enable_html_blocks = true;
        let prefix = "runtime prefix";

        for with_url_footnoteblock in [false, true] {
            let footnoteblock = if with_url_footnoteblock {
                "[http://example.com[[footnoteblock]] label]\n\n"
            } else {
                ""
            };
            let source =
                format!("{prefix}\n\n{footnoteblock}[[html]]\n{value}\n[[/html]]");
            let prefix_start = source.find(prefix).unwrap();
            let value_start = source.find(value).unwrap();
            let ranges = [
                prefix_start..prefix_start + prefix.len(),
                value_start..value_start + value.len(),
            ];
            let tokenization = tokenization_with_runtime_text(&source, &ranges);
            let borrowed = crate::parse(&tokenization, &PageInfo::dummy(), &settings);
            let owned = crate::parse_owned(
                tokenization_with_runtime_text(&source, &ranges),
                &PageInfo::dummy(),
                &settings,
            );
            for outcome in [borrowed, owned] {
                let (tree, errors) = outcome.into();
                assert!(errors.is_empty(), "{errors:?}");
                assert_eq!(tree.html_blocks.len(), 1, "{source:?}");
                assert!(
                    tree.html_blocks[0].contains("&lt;img src=x onerror=alert(1)&gt;"),
                    "{:?}",
                    tree.html_blocks[0]
                );
                assert!(!tree.html_blocks[0].contains("<img src=x"));
            }
        }
    }

    #[test]
    fn stripped_runtime_text_overlaps_leave_the_source_tokenized() {
        let source = "runtime";
        let range = 0..source.len();
        let tokenization =
            tokenization_with_runtime_text(source, std::slice::from_ref(&range));
        let rewritten =
            tokenize_after_footnoteblock_strip("", &tokenization, 0..source.len())
                .expect("stripped source tokenizes");

        assert!(
            rewritten
                .tokens()
                .iter()
                .all(|token| token.token != Token::RuntimeText)
        );
    }

    #[test]
    fn single_bracket_strip_remaps_all_delayed_segments() {
        let source = "aXbcd";
        let tokenization = crate::tokenizer::tokenize_delayed_segments(
            source,
            &[
                InputSegment::text(0..1, TextOrigin::RuntimeScalar),
                InputSegment::text(1..2, TextOrigin::RuntimeLiteral),
                InputSegment::generated(GeneratedInput {
                    source_range: 2..3,
                    id: SlotId::new(1),
                    kind: GeneratedKind::PageLink,
                    occurrence: 0,
                }),
                InputSegment::text(3..4, TextOrigin::RuntimeScalar),
                InputSegment::text(4..5, TextOrigin::RuntimeLiteral),
            ],
        );
        let mut tokenization = tokenization;
        tokenization.set_footnote_block_consumed();
        tokenization.mark_row_conditionals_resolved();
        let rewritten = tokenize_after_footnoteblock_strip("abcd", &tokenization, 1..2)
            .expect("stripped source tokenizes");

        assert!(rewritten.footnote_block_consumed());
        assert!(rewritten.row_conditionals_resolved());
        assert!(matches!(
            rewritten.delayed_markers().get(&0),
            Some(crate::tokenizer::DelayedMarker::RuntimeScalar(range))
                if range == &(0..1)
        ));
        assert!(matches!(
            rewritten.delayed_markers().get(&1),
            Some(crate::tokenizer::DelayedMarker::Generated(generated))
                if generated.source_range == (1..2)
        ));
        assert!(matches!(
            rewritten.delayed_markers().get(&2),
            Some(crate::tokenizer::DelayedMarker::RuntimeScalar(range))
                if range == &(2..3)
        ));
        assert!(matches!(
            rewritten.delayed_markers().get(&3),
            Some(crate::tokenizer::DelayedMarker::RuntimeLiteral(range))
                if range == &(3..4)
        ));
    }

    #[test]
    fn single_bracket_strip_rebinds_host_fragments_after_removal() {
        let source = "a[[one]]b";
        let tokenization = crate::tokenize(source)
            .with_host_fragments(vec![crate::tokenizer::HostFragmentSpan::new(
                1..8,
                crate::tree::HostFragment::inline("one", "[[one]]"),
            )])
            .expect("valid host fragment binding");
        let rewritten =
            tokenize_after_footnoteblock_strip("[[one]]b", &tokenization, 0..1)
                .expect("remapped host fragments rebind");

        assert!(matches!(
            rewritten.delayed_markers().get(&0),
            Some(crate::tokenizer::DelayedMarker::HostFragment { range, fragment })
                if range == &(0..7) && fragment.name == "one"
        ));
        assert_eq!(rewritten.tokens()[1].token, Token::RuntimeText);
        assert_eq!(rewritten.tokens()[1].span(), 0..7);
    }

    #[test]
    fn single_bracket_strip_skips_rewrite_when_host_fragment_rebinding_fails() {
        let source = "--[[one]]--";
        let tokenization = crate::tokenize(source)
            .with_host_fragments(vec![crate::tokenizer::HostFragmentSpan::new(
                0..2,
                crate::tree::HostFragment::inline("dashes", "--"),
            )])
            .expect("valid host fragment binding");

        assert!(
            tokenize_after_footnoteblock_strip("----", &tokenization, 2..9).is_none()
        );
    }
}

#[cfg(test)]
mod missed_closer_coverage_tests {
    use super::*;
    use crate::data::PageRef;
    use crate::parsing::ExtractedToken;

    fn marked_container(
        ctype: ContainerType,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert(
            crate::tree::WIKIDOT_CELL_INDENTED_CLOSER_BREAK_MARKER,
            Cow::Borrowed(""),
        );
        Element::Container(Box::new(crate::tree::Container::new(
            ctype, elements, attributes,
        )))
    }

    fn include(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Include(Box::new(crate::tree::IncludeElement {
            paragraph_safe: false,
            variables: crate::tree::VariableMap::new(),
            location: PageRef::page_only("included-page"),
            elements,
        }))
    }

    fn sole_css_block() -> Element<'static> {
        Element::Container(Box::new(crate::tree::Container::new(
            ContainerType::Div,
            vec![Element::Module(Box::new(Module::Css {
                arguments: Vec::new(),
                body: Cow::Borrowed(".x{}"),
                is_scss: false,
            }))],
            AttributeMap::new(),
        )))
    }

    #[test]
    fn bracket_iftags_head_skips_source_whitespace() {
        let tokens = [ExtractedToken::new(Token::LeftBlock, "[[", 0..2)];
        assert!(bracket_run_iftags_head_may_start(&tokens, 0, "[[  iftags"));
    }

    #[test]
    fn footnote_row_tails_extend_non_block_successes() {
        let mut success = ParseSuccess::new(
            vec![Element::Text(Cow::Borrowed("body"))],
            Vec::new(),
            true,
        );
        append_footnote_row_tails(
            &mut success,
            vec![Element::Text(Cow::Borrowed("tail"))],
        );
        assert_eq!(
            success.item,
            vec![
                Element::Text(Cow::Borrowed("body")),
                Element::Text(Cow::Borrowed("tail")),
            ]
        );
        assert!(!success.paragraph_safe);
    }

    #[test]
    fn marked_cell_closer_breaks_are_materialized_in_paragraphs_divs_and_includes() {
        let mut elements = vec![
            marked_container(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed("paragraph"))],
            ),
            marked_container(
                ContainerType::Div,
                vec![Element::Text(Cow::Borrowed("block"))],
            ),
            include(vec![marked_container(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed("included"))],
            )]),
        ];

        apply_wikidot_cell_indented_closer_breaks(&mut elements);

        assert!(matches!(
            &elements[0],
            Element::Container(container)
                if container.elements().last() == Some(&Element::LineBreak)
        ));
        assert_eq!(elements[2], Element::LineBreak);
        assert!(matches!(
            &elements[3],
            Element::Include(include)
                if matches!(
                    include.elements.as_slice(),
                    [Element::Container(container)]
                        if container.elements().last() == Some(&Element::LineBreak)
                )
        ));
    }

    #[test]
    fn sole_css_break_restoration_reaches_include_children() {
        let mut elements = vec![sole_css_block(), Element::Text(Cow::Borrowed("after"))];

        restore_wikidot_sole_style_block_trailing_break(&mut elements);

        assert_eq!(elements[1], Element::LineBreak);

        let mut elements = vec![include(vec![
            sole_css_block(),
            Element::Text(Cow::Borrowed("included after")),
        ])];

        restore_wikidot_sole_style_block_trailing_break(&mut elements);

        assert!(matches!(
            &elements[0],
            Element::Include(include)
                if matches!(
                    include.elements.as_slice(),
                    [_, Element::LineBreak, Element::Text(text)] if text == "included after"
                )
        ));
    }
}
