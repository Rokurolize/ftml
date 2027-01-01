/*
 * conditionals/mod.rs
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

//! Provenance-preserving composition and conditional resolution for Wikidot wikitext.

mod comments;
mod compose;
pub(crate) mod gates;
mod lowering;
mod source;

#[cfg(test)]
mod tests;

pub use self::compose::CompositionError;
pub use self::source::{
    ComposedSource, SourceIdentity, SourceOrigin, SourceOwner, SourceSpan,
};

use crate::preproc::WikidotParserFunctionOptions;
use std::borrow::Cow;

/// Facts from the render caller. An empty saved tag list remains a known context.
#[derive(Clone, Copy, Debug, Default)]
pub struct ConditionalPolicy<'a> {
    pub tags: &'a [Cow<'a, str>],
    pub category: Option<&'a str>,
    pub preview_omit_branches: bool,
    pub defer_unmatched_boundaries: bool,
    pub parser_functions: WikidotParserFunctionOptions,
}

/// Select Wikidot conditional branches and preserve the provenance of retained text.
///
/// Substitute caller-supplied row values as [ComposedSource::scalar] fragments
/// before evaluation. Use [ComposedSource::wikitext_for_parse] for the final parse.
pub fn resolve_wikidot_conditionals(
    composed: &ComposedSource,
    policy: ConditionalPolicy<'_>,
) -> ComposedSource {
    let source = comments::select_documentation(composed, policy);
    let source = gates::resolve(&source, policy);
    let source = policy.parser_functions.resolve_composed(&source);
    let mut source = comments::prune(&source, policy.defer_unmatched_boundaries);
    if !policy.defer_unmatched_boundaries {
        source.finish();
    }
    source
}
