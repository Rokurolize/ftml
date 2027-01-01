/*
 * includes/apply.rs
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

use super::{FetchedPage, IncludeArguments, IncludeScan, Includer, PageRef};
use ftml_core::settings::WikitextSettings;
use std::borrow::Cow;

/// Invalid source or fetch results for an include scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncludeApplyError {
    SourceMismatch,
    CountMismatch,
    Overlap,
    InvalidRange,
    PageMismatch,
    MissingContent,
}

/// Apply a complete batch in scan order without rescanning either source or replacements.
///
/// Resolve missing pages before calling this function. Use an empty string for an omitted page.
/// Repeated references to the same page are distinguished by position in the batch.
pub fn apply_includes(
    source: &str,
    scan: &IncludeScan<'_>,
    fetched: Vec<FetchedPage<'_>>,
) -> Result<(String, Vec<PageRef>), IncludeApplyError> {
    scan.validate(source, &fetched)?;
    substitute_replacements(source, scan, fetched, |_| {
        Err(IncludeApplyError::MissingContent)
    })
}

impl IncludeScan<'_> {
    fn validate(
        &self,
        source: &str,
        fetched: &[FetchedPage<'_>],
    ) -> Result<(), IncludeApplyError> {
        if source != self.source {
            return Err(IncludeApplyError::SourceMismatch);
        }
        if self.occurrences.len() != fetched.len() {
            return Err(IncludeApplyError::CountMismatch);
        }
        let mut end = 0;
        for (occurrence, page) in self.occurrences.iter().zip(fetched) {
            let range = &occurrence.range;
            if range.start < end {
                return Err(IncludeApplyError::Overlap);
            }
            if range.is_empty() || source.get(range.clone()) != Some(occurrence.raw) {
                return Err(IncludeApplyError::InvalidRange);
            }
            if occurrence.include.page_ref() != &page.page_ref {
                return Err(IncludeApplyError::PageMismatch);
            }
            end = range.end;
        }
        Ok(())
    }
}

/// Replaces the include blocks in a string with the content of the pages referenced by those
/// blocks.
#[track_caller]
pub fn include<'t, I, E, F>(
    input: &'t str,
    settings: &WikitextSettings,
    mut includer: I,
    invalid_return: F,
) -> Result<(String, Vec<PageRef>), E>
where
    I: Includer<'t, Error = E>,
    F: FnOnce() -> E,
{
    let scan = IncludeScan::new(input, settings);
    if !settings.enable_page_syntax {
        return Ok((input.to_owned(), Vec::new()));
    }
    let includes: Vec<_> = scan
        .occurrences
        .iter()
        .map(|item| item.include.clone())
        .collect();
    let fetched = includer.include_pages(&includes)?;
    scan.validate(input, &fetched)
        .map_err(|_| invalid_return())?;
    substitute_replacements(input, &scan, fetched, |page| includer.no_such_include(page))
}

fn substitute_replacements<'t, E>(
    input: &str,
    scan: &IncludeScan<'_>,
    fetched: Vec<FetchedPage<'t>>,
    mut missing: impl FnMut(&PageRef) -> Result<Cow<'t, str>, E>,
) -> Result<(String, Vec<PageRef>), E> {
    let mut output = String::from(input);
    let mut pages = Vec::with_capacity(fetched.len());
    for (occurrence, fetched) in scan.occurrences.iter().zip(fetched).rev() {
        ftml_core::work::record_work(1);
        let replace_with = match fetched.content {
            Some(mut content) => {
                replace_variables(content.to_mut(), occurrence.include.arguments());
                content
            }
            None => missing(&fetched.page_ref)?,
        };
        pages.push(fetched.page_ref);
        let range = occurrence.range.clone();
        if replace_with.is_empty() {
            output.replace_range(range, "");
        } else {
            let before = occurrence.line.before.unwrap_or_default();
            let after = occurrence.line.after.unwrap_or_default();
            output.replace_range(range, &format!("{before}{replace_with}{after}"));
        }
    }
    pages.reverse();
    Ok((output, pages))
}

fn replace_variables(content: &mut String, arguments: &IncludeArguments<'_>) {
    for (key, value) in arguments {
        ftml_core::work::record_work(1);
        let placeholder = format!("{{${key}}}");
        if content.contains(&placeholder) {
            *content = content.replace(&placeholder, value);
        }
    }
}
