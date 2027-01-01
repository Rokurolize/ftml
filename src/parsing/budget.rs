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

fn fallback_code_blocks<'t>(source: &'t str) -> Vec<CodeBlock<'t>> {
    crate::code::scan_code_blocks(source)
        .unwrap_or_default()
        .into_iter()
        .map(|block| CodeBlock {
            contents: block.contents,
            language: block.language.map(Cow::Borrowed),
            name: block.name.map(Cow::Owned),
            ..CodeBlock::default()
        })
        .collect()
}

pub(super) fn rejected_outcome<'t>(
    source: &'t str,
    error: Exhaustion,
) -> ParseOutcome<SyntaxTree<'t>> {
    ParseOutcome::new(
        SyntaxTree {
            elements: vec![Element::LiteralText(Cow::Borrowed(source))],
            code_blocks: fallback_code_blocks(source),
            wikitext_len: source.len(),
            ..SyntaxTree::default()
        },
        [ParseError::budget(error)],
    )
}

#[cfg(any(test, target_arch = "wasm32"))]
fn rejected_owned_outcome(
    source: String,
    error: Exhaustion,
) -> ParseOutcome<SyntaxTree<'static>> {
    let code_blocks = fallback_code_blocks(&source)
        .into_iter()
        .map(|block| block.to_owned())
        .collect();
    let wikitext_len = source.len();
    ParseOutcome::new(
        SyntaxTree {
            elements: vec![Element::LiteralText(Cow::Owned(source))],
            code_blocks,
            wikitext_len,
            ..SyntaxTree::default()
        },
        [ParseError::budget(error)],
    )
}

pub(super) fn run<'t>(
    source: &'t str,
    settings: &WikitextSettings,
    f: impl FnOnce() -> Result<ParseOutcome<SyntaxTree<'t>>, Exhaustion>,
) -> ParseOutcome<SyntaxTree<'t>> {
    admit(source, settings, f).unwrap_or_else(|error| rejected_outcome(source, error))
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
    admit(source, settings, || {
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
        Ok(ParseOutcome::new(tree.to_owned(), errors))
    })
    .unwrap_or_else(|error| rejected_outcome(source, error))
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn preprocess_and_parse_with_diagnostic_source(
    source: String,
    page_info: &PageInfo<'_>,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) -> (ParseOutcome<SyntaxTree<'static>>, String) {
    let outcome = admit_units(source.len(), settings, || {
        let mut processed = source.clone();
        crate::preprocess_for_layout_with_html_blocks(
            &mut processed,
            settings.layout,
            settings.enable_html_blocks,
        );
        check()?;
        let tokens = crate::tokenize(&processed);
        prepare_rewrite(&tokens);
        check()?;
        let (outcome, rewritten) =
            parse_owned_admitted_with_source(tokens, page_info, settings, user_info);
        let (tree, errors) = outcome.into();
        check()?;
        Ok((
            ParseOutcome::new(tree.to_owned(), errors),
            rewritten.unwrap_or(processed),
        ))
    });
    match outcome {
        Ok(pair) => pair,
        Err(error) => (rejected_owned_outcome(source, error), String::new()),
    }
}

#[cfg(test)]
#[path = "budget/repair/tests.rs"]
mod repair_tests;
#[cfg(test)]
mod tests;
