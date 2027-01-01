/*
 * includes/mod.rs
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

#[cfg(test)]
#[macro_use]
extern crate maplit;

#[macro_use]
extern crate log;
#[macro_use]
extern crate pest_derive;
#[macro_use]
extern crate serde;
#[cfg(test)]
#[macro_use]
extern crate str_macro;

#[warn(missing_docs)]
#[cfg(test)]
mod test;

mod apply;
mod include_ref;
mod includer;
mod parse;

pub use self::apply::{IncludeApplyError, apply_includes, include};
pub use self::include_ref::{IncludeArguments, IncludeRef};
pub use self::includer::{DebugIncluder, FetchedPage, Includer, NullIncluder};

use self::parse::parse_include_block_with_settings;
use ftml_core::data::PageRef;
use ftml_core::layout::Layout;
use ftml_core::settings::WikitextSettings;
use ftml_core::wikidot_literal::{LiteralRegionKind, scan_literal_regions};
use regex::{Regex, RegexBuilder};
use std::ops::Range;
use std::sync::LazyLock;

static INCLUDE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"\[\[include\s")
        .case_insensitive(true)
        .build()
        .unwrap()
});

/// An include block found in source text, with the byte range it occupies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedInclude<'t> {
    pub range: Range<usize>,
    pub include: IncludeRef<'t>,
}

/// Physical line endings adjacent to a directive. Absent at the source boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncludeLine {
    pub before: Option<&'static str>,
    pub after: Option<&'static str>,
}

impl IncludeLine {
    fn at(source: &str, start: usize, end: usize) -> Self {
        let before = match &source[..start] {
            "" => None,
            prefix if prefix.ends_with("\r\n") => Some("\r\n"),
            _ => Some("\n"),
        };
        let after = match &source[end..] {
            "" => None,
            suffix if suffix.starts_with("\r\n") => Some("\r\n"),
            _ => Some("\n"),
        };
        Self { before, after }
    }
}

/// One executable directive, in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludeOccurrence<'src> {
    pub range: Range<usize>,
    pub raw: &'src str,
    /// Authored target before site normalization and selector extraction.
    pub raw_target: &'src str,
    pub include: IncludeRef<'src>,
    pub line: IncludeLine,
    pub owner: Option<LiteralRegionKind>,
}

/// Why a candidate opener was left in the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncludeExclusion {
    NotColumnZero,
    HiddenLiteral,
    Malformed,
}

/// A skipped opener, never part of the fetch list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExcludedInclude {
    pub offset: usize,
    pub owner: Option<LiteralRegionKind>,
    pub reason: IncludeExclusion,
}

/// Immutable fetch and substitution plan for one source and settings pair.
#[derive(Debug)]
pub struct IncludeScan<'src> {
    source: &'src str,
    occurrences: Vec<IncludeOccurrence<'src>>,
    excluded: Vec<ExcludedInclude>,
}

impl<'src> IncludeScan<'src> {
    /// Scan once before fetching. Only Wikijump hides non-comment literal regions.
    pub fn new(source: &'src str, settings: &WikitextSettings) -> Self {
        Self::new_with_syntax(source, source, settings, |_| true)
    }

    /// Discover executable directives against a byte-aligned syntax view of the original source.
    ///
    /// The caller's predicate must authorize the entire directive before it can appear in the fetch plan.
    /// Mismatched source and syntax lengths produce an empty plan.
    pub fn new_with_syntax(
        source: &'src str,
        syntax: &str,
        settings: &WikitextSettings,
        authorize: impl Fn(Range<usize>) -> bool,
    ) -> Self {
        ftml_core::work::observe_input(source.len());
        let mut scan = Self {
            source,
            occurrences: Vec::new(),
            excluded: Vec::new(),
        };
        if !settings.enable_page_syntax || source.len() != syntax.len() {
            return scan;
        }

        let mut regions = scan_literal_regions(syntax).into_iter().peekable();
        let mut cursor = 0;
        let mut terminator = 0;
        while let Some(marker) = INCLUDE_REGEX.find_at(syntax, cursor) {
            ftml_core::work::record_work(1);
            let start = marker.start();
            while regions
                .next_if(|region| region.range.end <= start)
                .is_some()
            {}
            let owner = regions
                .peek()
                .filter(|region| region.range.start <= start)
                .map(|region| region.kind);
            cursor = marker.end();
            let reason = if start != 0 && syntax.as_bytes()[start - 1] != b'\n' {
                IncludeExclusion::NotColumnZero
            } else if settings.layout == Layout::Wikijump
                && owner.is_some_and(|kind| kind != LiteralRegionKind::Comment)
            {
                IncludeExclusion::HiddenLiteral
            } else {
                if terminator <= cursor {
                    terminator = find_include_end(syntax, cursor).unwrap_or(0);
                }
                if terminator != 0
                    && authorize(start..terminator)
                    && let Some(prefix) = source.get(..terminator)
                    && prefix.is_char_boundary(start)
                    && let Ok((include, end, raw_target)) =
                        parse_include_block_with_settings(prefix, start, settings)
                    && end == terminator
                    && source[start..end] == syntax[start..end]
                {
                    scan.occurrences.push(IncludeOccurrence {
                        range: start..end,
                        raw: &source[start..end],
                        raw_target,
                        include,
                        line: IncludeLine::at(source, start, end),
                        owner,
                    });
                    cursor = end;
                    continue;
                }
                IncludeExclusion::Malformed
            };
            scan.excluded.push(ExcludedInclude {
                offset: start,
                owner,
                reason,
            });
            if reason == IncludeExclusion::Malformed && terminator == 0 {
                break;
            }
        }
        scan
    }

    /// Fetch exactly once per occurrence, including repeated page references.
    pub fn occurrences(&self) -> &[IncludeOccurrence<'src>] {
        &self.occurrences
    }

    /// Diagnostic openers encountered outside consumed directives.
    pub fn excluded(&self) -> &[ExcludedInclude] {
        &self.excluded
    }
}

/// Returns executable directives for callers that only need discovery.
pub fn scan_includes<'t>(
    input: &'t str,
    settings: &WikitextSettings,
) -> Vec<ScannedInclude<'t>> {
    IncludeScan::new(input, settings)
        .occurrences
        .into_iter()
        .map(|occurrence| ScannedInclude {
            range: occurrence.range,
            include: occurrence.include,
        })
        .collect()
}

/// Whether the bytes begin with an include closing delimiter at a line ending or EOF.
pub fn is_include_terminator(bytes: &[u8]) -> bool {
    bytes.strip_prefix(b"]]").is_some_and(|rest| {
        rest.is_empty() || rest.starts_with(b"\n") || rest.starts_with(b"\r\n")
    })
}

fn find_include_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut index = start;

    while index + 2 <= input.len() {
        ftml_core::work::record_work(1);
        if is_include_terminator(&bytes[index..]) {
            return Some(index + 2);
        }

        index += 1;
    }

    None
}
