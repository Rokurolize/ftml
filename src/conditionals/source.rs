/*
 * conditionals/source.rs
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

use std::borrow::Cow;
use std::fmt::Write;
use std::ops::Range;

/// The page or occurrence that owns a source fragment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceOwner {
    Root,
    Include(u64),
}

/// Caller-assigned source and occurrence identities. Forwarded arguments retain
/// the identity and owner of the text supplied by their original caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceIdentity {
    pub source: u64,
    pub occurrence: u64,
    pub owner: SourceOwner,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceOrigin {
    Authored(SourceIdentity),
    RuntimeScalar,
    Generated,
}

/// A nonempty, UTF-8-aligned range in the composed text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceSpan {
    pub range: Range<usize>,
    pub origin: SourceOrigin,
    pub source_start: Option<usize>,
    literal: bool,
    joins_previous: bool,
}

impl SourceSpan {
    /// True for text that must be treated as data, including preserved gate tokens.
    pub fn is_literal(&self) -> bool {
        self.literal
    }
}

/// Text with complete, ordered provenance. Generated padding has its own spans.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ComposedSource {
    text: String,
    origins: Vec<SourceSpan>,
    resolved: bool,
}

impl ComposedSource {
    /// Create an authored fragment starting at byte zero of a caller-owned source.
    pub fn authored(text: impl Into<String>, identity: SourceIdentity) -> Self {
        let text = text.into();
        let mut result = Self::default();
        result.push_span(
            &text,
            SourceOrigin::Authored(identity),
            Some(0),
            false,
            None,
        );
        result
    }

    /// Create a scalar value that can participate in evaluation but cannot supply syntax.
    pub fn scalar(text: &str) -> Self {
        let mut result = Self::default();
        result.push_span(text, SourceOrigin::RuntimeScalar, None, true, None);
        result
    }

    /// Create generated display text that cannot supply syntax.
    pub fn generated(text: &str) -> Self {
        let mut result = Self::default();
        result.push_span(text, SourceOrigin::Generated, None, true, None);
        result
    }

    /// Access the composed bytes. Use [Self::wikitext_for_parse] to preserve literal spans when parsing.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn origins(&self) -> &[SourceSpan] {
        &self.origins
    }

    /// Copy a UTF-8-aligned range while retaining its source offsets.
    pub fn slice(&self, range: Range<usize>) -> Option<Self> {
        self.text.get(range.clone())?;
        let mut output = Self::default();
        output.copy(self, range);
        Some(output)
    }

    /// Append another fragment while retaining its ownership and literal status.
    pub fn append(&mut self, fragment: &Self) {
        self.copy(fragment, 0..fragment.text.len());
        self.resolved = false;
    }

    /// Encode literal spans and discontinuous gate boundaries for the ordinary FTML tokenizer.
    ///
    /// Resolve the assembled composition with boundary deferral disabled before parsing.
    ///
    /// # Panics
    /// Panics if conditional resolution has not been run on this composition.
    pub fn wikitext_for_parse(&self) -> Cow<'_, str> {
        assert!(self.resolved, "resolve the composition before parsing");
        let mut syntax = self.syntax();
        if self.origins.iter().skip(1).any(|span| !span.joins_previous) {
            super::gates::mask_rejected_boundaries(self, &mut syntax);
        }
        if syntax == self.text && !self.origins.iter().any(SourceSpan::is_literal) {
            return Cow::Borrowed(&self.text);
        }
        let mut output = String::with_capacity(self.text.len());
        let mut literal = false;
        for span in &self.origins {
            for (offset, character) in self.text[span.range.clone()].char_indices() {
                let start = span.range.start + offset;
                let encode = span.literal
                    || syntax.as_bytes()[start] != self.text.as_bytes()[start];
                match (literal, encode) {
                    (false, true) => {
                        if output.ends_with('@') {
                            output.push('\0');
                        }
                        output.push_str("@<");
                    }
                    (true, false) => {
                        output.push_str(">@");
                        if character == '@' {
                            output.push('\0');
                        }
                    }
                    _ => {}
                }
                if encode {
                    write!(&mut output, "&#{};", u32::from(character))
                        .expect("write to String");
                } else {
                    output.push(character);
                }
                literal = encode;
            }
        }
        if literal {
            output.push_str(">@");
        }
        Cow::Owned(output)
    }

    pub(super) fn finish(&mut self) {
        self.resolved = true;
    }

    pub(crate) fn syntax(&self) -> String {
        let mut syntax = self.literal_syntax();
        self.mask_discontinuous_delimiters(&mut syntax);
        syntax
    }

    pub(super) fn literal_syntax(&self) -> String {
        let mut syntax = self.text.clone();
        for span in self.origins.iter().filter(|span| span.literal) {
            syntax.replace_range(span.range.clone(), &"\x01".repeat(span.range.len()));
        }
        syntax
    }

    fn mask_discontinuous_delimiters(&self, syntax: &mut String) {
        const MARKERS: &[&str] = &[
            "[[", "]]", "@@", "@<", ">@", "``", "[!--", "--]", "{$", "%%",
        ];
        for pair in self.origins.windows(2) {
            if pair[1].joins_previous {
                continue;
            }
            let seam = pair[0].range.end;
            for marker in MARKERS {
                for split in 1..marker.len() {
                    let Some(start) = seam.checked_sub(split) else {
                        continue;
                    };
                    let range = start..seam + marker.len() - split;
                    if syntax.get(range.clone()) == Some(*marker) {
                        syntax.replace_range(start..start + 1, "\x01");
                    }
                }
            }
            let left = &self.text[pair[0].range.clone()];
            let right = &self.text[pair[1].range.clone()];
            let word_start = left.trim_end_matches(is_head_byte).len();
            if right.starts_with(is_head_byte)
                && let Some(prefix) = left[..word_start].strip_suffix("[[")
            {
                let start = pair[0].range.start + prefix.len();
                syntax.replace_range(start..start + 1, "\x01");
            }
        }
    }

    pub(crate) fn authored_syntax(&self, range: Range<usize>) -> bool {
        let first = self.span_index_at(range.start);
        for (index, span) in self.origins[first..].iter().enumerate() {
            if span.literal
                || !matches!(span.origin, SourceOrigin::Authored(_))
                || (index > 0 && !span.joins_previous)
            {
                return false;
            }
            if span.range.end >= range.end {
                return true;
            }
        }
        false
    }

    pub(super) fn span_at(&self, offset: usize) -> Option<&SourceSpan> {
        self.origins.get(self.span_index_at(offset))
    }

    pub(super) fn joins_at(&self, offset: usize) -> bool {
        self.span_at(offset)
            .is_some_and(|span| span.range.start < offset || span.joins_previous)
    }

    fn span_index_at(&self, offset: usize) -> usize {
        self.origins
            .partition_point(|span| span.range.end <= offset)
    }

    pub(super) fn origin_at(&self, offset: usize) -> Option<SourceOrigin> {
        self.span_at(offset).map(|span| span.origin)
    }

    pub(crate) fn copy(&mut self, source: &Self, range: Range<usize>) {
        self.copy_range(source, range, false, None);
    }

    pub(super) fn copy_literal(&mut self, source: &Self, range: Range<usize>) {
        self.copy_range(source, range, true, None);
    }

    pub(super) fn copy_joined(&mut self, source: &Self, range: Range<usize>, join: bool) {
        self.copy_range(source, range, false, Some(join));
    }

    fn copy_range(
        &mut self,
        source: &Self,
        range: Range<usize>,
        literal: bool,
        join: Option<bool>,
    ) {
        if range.is_empty() {
            return;
        }
        let first = source
            .origins
            .partition_point(|span| span.range.end <= range.start);
        for (index, span) in source.origins[first..].iter().enumerate() {
            if span.range.start >= range.end {
                break;
            }
            let start = range.start.max(span.range.start);
            let end = range.end.min(span.range.end);
            let join = if index == 0 {
                join
            } else {
                Some(span.joins_previous)
            };
            self.push_span(
                &source.text[start..end],
                span.origin,
                span.source_start
                    .map(|offset| offset + (start - span.range.start)),
                literal || span.literal,
                join,
            );
        }
    }

    pub(super) fn pad(&mut self, padding: &str) {
        debug_assert!(
            padding
                .bytes()
                .all(|byte| byte.is_ascii_whitespace() || byte == 0)
        );
        self.push_span(padding, SourceOrigin::Generated, None, false, None);
    }

    fn push_span(
        &mut self,
        text: &str,
        origin: SourceOrigin,
        source_start: Option<usize>,
        literal: bool,
        join: Option<bool>,
    ) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        let end = self.text.len();
        if let Some(last) = self.origins.last_mut()
            && join != Some(false)
            && last.origin == origin
            && last.literal == literal
            && last.source_start.map(|offset| offset + last.range.len()) == source_start
        {
            last.range.end = end;
        } else {
            let joins_previous = join == Some(true)
                && !literal
                && matches!(origin, SourceOrigin::Authored(_))
                && self.origins.last().is_some_and(|previous| {
                    !previous.literal
                        && matches!(previous.origin, SourceOrigin::Authored(_))
                });
            self.origins.push(SourceSpan {
                range: start..end,
                origin,
                source_start,
                literal,
                joins_previous,
            });
        }
    }
}

fn is_head_byte(value: char) -> bool {
    value.is_ascii_alphanumeric() || matches!(value, '#' | '/' | '_' | '-')
}
