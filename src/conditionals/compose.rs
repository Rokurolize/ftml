/*
 * conditionals/compose.rs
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

use super::{ComposedSource, SourceSpan};
use crate::includes::{IncludeOccurrence, IncludeScan};
use crate::settings::WikitextSettings;
use regex::Regex;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

static DEFAULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\$([A-Za-z0-9_-]+)(?:\||:-)([^}]*)\}").expect("include default")
});

/// Invalid or oversized composition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompositionError {
    InvalidInclude,
    OutputTooLarge,
}

impl ComposedSource {
    /// Discover authored include directives for fetching. Runtime data cannot supply any part of a directive.
    pub fn scan_includes(&self, settings: &WikitextSettings) -> IncludeScan<'_> {
        IncludeScan::new_with_syntax(self.text(), &self.syntax(), settings, |range| {
            self.authorizes_include(range)
        })
    }

    /// Splice fetched fragments at consecutive, disjoint occurrences from [Self::scan_includes].
    /// The caller supplies the source and occurrence identities of each fetched fragment.
    pub fn splice_includes(
        &self,
        includes: &[(&IncludeOccurrence<'_>, &Self)],
    ) -> Result<Self, CompositionError> {
        let mut output = Self::default();
        let mut cursor = 0;
        for &(occurrence, fragment) in includes {
            let range = &occurrence.range;
            if range.start < cursor
                || range.is_empty()
                || self.text().get(range.clone()) != Some(occurrence.raw)
                || !self.authorizes_include(range.clone())
            {
                return Err(CompositionError::InvalidInclude);
            }
            output.copy(self, cursor..range.start);
            if !fragment.text().is_empty() {
                output.pad(occurrence.line.before.unwrap_or_default());
                output.append(fragment);
                output.pad(occurrence.line.after.unwrap_or_default());
            }
            cursor = range.end;
        }
        output.copy(self, cursor..self.text().len());
        Ok(output)
    }

    fn authorizes_include(&self, range: Range<usize>) -> bool {
        self.authored_syntax(range.clone())
            && [range.start.checked_sub(1), Some(range.end)]
                .into_iter()
                .flatten()
                .all(|offset| !self.span_at(offset).is_some_and(SourceSpan::is_literal))
    }

    /// Apply defaults followed by the supplied ordered substitutions.
    ///
    /// Duplicate names use the last supplied value for defaults and the sequential
    /// order for ordinary placeholders. The caller supplies the expansion limit.
    pub fn substitute_include_variables(
        &self,
        arguments: &[(&str, &Self)],
        max_output_bytes: usize,
    ) -> Result<Self, CompositionError> {
        let provided: HashMap<_, _> = arguments.iter().copied().collect();
        let syntax = self.syntax();
        let defaults = DEFAULT.captures_iter(&syntax).filter_map(|capture| {
            let placeholder = capture.get_match().range();
            let name = capture.get(1).expect("default variable name").as_str();
            let default = capture.get(2).expect("default value").range();
            if !self.authored_syntax(placeholder.start..default.start)
                || !self.authored_syntax(default.end..placeholder.end)
            {
                return None;
            }
            Some(if let Some(value) = provided.get(name) {
                (placeholder, *value, 0..value.text().len())
            } else {
                (placeholder, self, default)
            })
        });
        let mut output = replace_variables(self, defaults, max_output_bytes)?;
        for &(name, value) in arguments {
            let placeholder = format!("{{${name}}}");
            let syntax = output.syntax();
            let mut ranges = syntax
                .match_indices(&placeholder)
                .filter(|(start, marker)| {
                    output.authored_syntax(*start..start + marker.len())
                })
                .peekable();
            if ranges.peek().is_none() {
                continue;
            }
            let replacements = ranges.map(|(start, marker)| {
                (start..start + marker.len(), value, 0..value.text().len())
            });
            output = replace_variables(&output, replacements, max_output_bytes)?;
        }
        Ok(output)
    }
}

fn replace_variables<'a>(
    source: &ComposedSource,
    replacements: impl Iterator<Item = (Range<usize>, &'a ComposedSource, Range<usize>)>,
    limit: usize,
) -> Result<ComposedSource, CompositionError> {
    let mut output = ComposedSource::default();
    let mut cursor = 0;
    let mut join = false;
    for (placeholder, value, value_range) in replacements {
        let gap = cursor..placeholder.start;
        let join_left = if gap.is_empty() {
            join
        } else {
            source.joins_at(placeholder.start)
        };
        copy_bounded(&mut output, source, gap, limit, join)?;
        cursor = placeholder.end;
        join = !value_range.is_empty() && source.joins_at(cursor);
        copy_bounded(&mut output, value, value_range, limit, join_left)?;
    }
    copy_bounded(
        &mut output,
        source,
        cursor..source.text().len(),
        limit,
        join,
    )?;
    Ok(output)
}

fn copy_bounded(
    output: &mut ComposedSource,
    source: &ComposedSource,
    range: Range<usize>,
    limit: usize,
    join: bool,
) -> Result<(), CompositionError> {
    if range.len() > limit - output.text().len() {
        return Err(CompositionError::OutputTooLarge);
    }
    output.copy_joined(source, range, join);
    Ok(())
}

static ROW_VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"%%([A-Za-z0-9_-]+)%%").expect("row variable"));

impl ComposedSource {
    /// Bind row variables such as `%%total%%` as scalar values in one pass.
    pub fn substitute_row_values(
        &self,
        values: &[(&str, &str)],
        max_output_bytes: usize,
    ) -> Result<Self, CompositionError> {
        let values: HashMap<_, _> = values.iter().copied().collect();
        let mut output = Self::default();
        let mut cursor = 0;
        for capture in ROW_VARIABLE.captures_iter(&self.syntax()) {
            let name = capture.get(1).expect("row variable name").as_str();
            let Some(value) = values.get(name) else {
                continue;
            };
            let range = capture.get_match().range();
            if !self.authored_syntax(range.clone()) {
                continue;
            }
            copy_bounded(
                &mut output,
                self,
                cursor..range.start,
                max_output_bytes,
                false,
            )?;
            copy_bounded(
                &mut output,
                &Self::scalar(value),
                0..value.len(),
                max_output_bytes,
                false,
            )?;
            cursor = range.end;
        }
        copy_bounded(
            &mut output,
            self,
            cursor..self.text().len(),
            max_output_bytes,
            false,
        )?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests;
