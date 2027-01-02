/*
 * tokenizer.rs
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

use crate::delayed::{GeneratedInput, GeneratedKind, InputSegment, TextOrigin};
use crate::parsing::{ExtractedToken, Token, TokenWindow, comment_closer_token_count_at};
use crate::text::FullText;
use crate::tree::{Element, HostFragment};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::OnceLock;

const MAX_HOST_FRAGMENT_SPANS: usize = 512;

/// A host fragment authorized at one UTF-8 byte range in a tokenization's source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFragmentSpan<'t> {
    range: Range<usize>,
    fragment: HostFragment<'t>,
}

impl<'t> HostFragmentSpan<'t> {
    /// Associates `fragment` with the exact source range it replaces.
    pub fn new(range: Range<usize>, fragment: HostFragment<'t>) -> Self {
        Self { range, fragment }
    }

    /// Returns the UTF-8 byte range associated with this fragment.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// Returns the host fragment associated with this range.
    pub fn fragment(&self) -> &HostFragment<'t> {
        &self.fragment
    }
}

/// A source range could not be safely bound to a host fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostFragmentSpanError {
    TooManySpans,
    EmptyRange,
    RangeOutOfBounds,
    InvalidUtf8Boundary,
    SourceMismatch,
    OverlappingRanges,
    LiteralContext,
    QuoteContext,
    TokenBoundary,
    ExistingDelayedInput,
    UnboundDelayedChild,
}

impl std::fmt::Display for HostFragmentSpanError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::TooManySpans => "too many host fragment source spans",
            Self::EmptyRange => "host fragment source spans must be nonempty",
            Self::RangeOutOfBounds => "host fragment source span is out of bounds",
            Self::InvalidUtf8Boundary => {
                "host fragment source span is not on UTF-8 character boundaries"
            }
            Self::SourceMismatch => {
                "host fragment source does not match its tokenization range"
            }
            Self::OverlappingRanges => "host fragment source spans overlap",
            Self::LiteralContext => {
                "host fragment source span intersects a Wikidot literal or comment region"
            }
            Self::QuoteContext => {
                "host fragment source span crosses a Wikidot quote ownership boundary"
            }
            Self::TokenBoundary => {
                "host fragment source span splits or misses a tokenizer token"
            }
            Self::ExistingDelayedInput => {
                "host fragment source span overlaps existing delayed input"
            }
            Self::UnboundDelayedChild => {
                "host fragment children contain an unbound delayed element"
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for HostFragmentSpanError {}

/// Struct that represents both a list of tokens and the text the tokens were generated from.
#[derive(Debug, Clone)]
pub struct Tokenization<'t> {
    full_text: FullText<'t>,
    segments: Option<Box<[InputSegment]>>,
    lexed: OnceLock<Lexed>,
    footnote_block_consumed: bool,
    row_conditionals_resolved: bool,
}

#[derive(Debug, Clone)]
struct Lexed {
    tokens: Vec<ExtractedToken>,
    delayed_markers: BTreeMap<usize, DelayedMarker>,
    work: u64,
}

#[derive(Debug, Clone)]
pub(crate) enum DelayedMarker {
    Generated(GeneratedInput),
    RuntimeLiteral(Range<usize>),
    RuntimeScalar(Range<usize>),
    HostFragment {
        range: Range<usize>,
        fragment: HostFragment<'static>,
    },
}

impl DelayedMarker {
    pub(crate) fn generated(&self) -> Option<&GeneratedInput> {
        match self {
            Self::Generated(generated) => Some(generated),
            Self::RuntimeLiteral(_)
            | Self::RuntimeScalar(_)
            | Self::HostFragment { .. } => None,
        }
    }

    pub(crate) fn runtime_literal(&self) -> Option<&Range<usize>> {
        match self {
            Self::Generated(_) | Self::RuntimeScalar(_) | Self::HostFragment { .. } => {
                None
            }
            Self::RuntimeLiteral(range) => Some(range),
        }
    }

    pub(crate) fn runtime_scalar(&self) -> Option<&Range<usize>> {
        match self {
            Self::RuntimeScalar(range) => Some(range),
            Self::Generated(_) | Self::RuntimeLiteral(_) | Self::HostFragment { .. } => {
                None
            }
        }
    }

    pub(crate) fn host_fragment(&self) -> Option<&HostFragment<'static>> {
        match self {
            Self::HostFragment { fragment, .. } => Some(fragment),
            Self::Generated(_) | Self::RuntimeLiteral(_) | Self::RuntimeScalar(_) => None,
        }
    }
}

fn marker_range(marker: &DelayedMarker) -> Option<&Range<usize>> {
    match marker {
        DelayedMarker::Generated(generated) => Some(&generated.source_range),
        DelayedMarker::RuntimeLiteral(range)
        | DelayedMarker::RuntimeScalar(range)
        | DelayedMarker::HostFragment { range, .. } => Some(range),
    }
}

fn validate_host_fragment_span(
    source: &str,
    span: &HostFragmentSpan<'_>,
) -> Result<(), HostFragmentSpanError> {
    let range = &span.range;
    if range.start >= range.end {
        return Err(HostFragmentSpanError::EmptyRange);
    }
    if range.end > source.len() {
        return Err(HostFragmentSpanError::RangeOutOfBounds);
    }
    if !source.is_char_boundary(range.start) || !source.is_char_boundary(range.end) {
        return Err(HostFragmentSpanError::InvalidUtf8Boundary);
    }

    let actual = &source[range.clone()];
    let mut remaining = actual;
    for part in [
        Some(span.fragment.source.as_ref()),
        span.fragment.body.as_deref(),
        span.fragment.closing_source.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let Some(tail) = remaining.strip_prefix(part) else {
            return Err(HostFragmentSpanError::SourceMismatch);
        };
        remaining = tail;
    }
    if !remaining.is_empty() {
        return Err(HostFragmentSpanError::SourceMismatch);
    }

    Ok(())
}

fn validate_token_boundaries(
    tokens: &[ExtractedToken],
    range: Range<usize>,
) -> Result<(), HostFragmentSpanError> {
    let mut position = range.start;
    for token in tokens {
        let token_range = token.span();
        if token_range.end <= range.start || token_range.start >= range.end {
            continue;
        }
        if token_range.start != position || token_range.end > range.end {
            return Err(HostFragmentSpanError::TokenBoundary);
        }
        position = token_range.end;
    }
    if position != range.end {
        return Err(HostFragmentSpanError::TokenBoundary);
    }
    Ok(())
}

fn host_fragment_quote_markers(
    source: &str,
    tokens: &[ExtractedToken],
    literal_regions: &crate::preproc::LiteralRegionIndex,
    comment_ranges: &[Range<usize>],
) -> Vec<usize> {
    let bytes = source.as_bytes();
    tokens
        .iter()
        .filter(|token| {
            token.token == Token::Quote
                && (token.span_start() == 0
                    || matches!(bytes.get(token.span_start() - 1), Some(b'\n' | b'\r')))
                && !literal_regions.contains(token.span_start())
                && !comment_ranges.iter().any(|comment| {
                    comment.start <= token.span_start()
                        && token.span_start() < comment.end
                })
        })
        .map(|token| token.span_start())
        .collect()
}

fn validate_quote_context(
    source: &str,
    tokens: &[ExtractedToken],
    quote_markers: &[usize],
    range: Range<usize>,
) -> Result<(), HostFragmentSpanError> {
    for token in tokens {
        let token_range = token.span();
        if token_range.end <= range.start || token_range.start >= range.end {
            continue;
        }
        if token.token == Token::Quote
            && quote_markers.binary_search(&token_range.start).is_ok()
        {
            return Err(HostFragmentSpanError::QuoteContext);
        }
        if matches!(token.token, Token::LineBreak | Token::ParagraphBreak) {
            let line_before = source[..token_range.start]
                .rfind(['\n', '\r'])
                .map_or(0, |index| index + 1);
            let line_after = token_range.end;
            if quote_markers.binary_search(&line_before).is_ok()
                || quote_markers.binary_search(&line_after).is_ok()
            {
                return Err(HostFragmentSpanError::QuoteContext);
            }
        }
    }
    Ok(())
}

fn host_fragment_comment_ranges(
    tokens: &[ExtractedToken],
    source: &str,
    literal_regions: &crate::preproc::LiteralRegionIndex,
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let opener = &tokens[index];
        if opener.token != Token::LeftComment
            || literal_regions.contains(opener.span_start())
        {
            index += 1;
            continue;
        }
        let mut cursor = index + 1;
        let mut close_end = None;
        while let Some(token) = tokens.get(cursor) {
            if token.token == Token::InputEnd {
                break;
            }
            let window = TokenWindow::from_slice(&tokens[cursor..], source)
                .expect("comment cursor indexes a token");
            let Some(count) = comment_closer_token_count_at(window, 0) else {
                cursor += 1;
                continue;
            };
            let end = tokens[cursor + count - 1].span_end();
            if literal_regions.contains(end.saturating_sub("--]".len())) {
                cursor += count;
                continue;
            }
            close_end = Some(end);
            cursor += count;
            break;
        }
        ranges.push(match close_end {
            Some(end) => opener.span_start()..end,
            None => opener.span_start()..source.len(),
        });
        index = cursor;
    }
    ranges
}

fn validate_host_fragment_children(
    fragment: &HostFragment<'_>,
) -> Result<u64, HostFragmentSpanError> {
    let mut work = 0u64;
    let mut stack: Vec<&Element<'_>> = fragment.children.iter().collect();
    while let Some(element) = stack.pop() {
        work = work.saturating_add(1);
        if let Element::Delayed(delayed) = element
            && !delayed.is_invisible_boundary()
        {
            return Err(HostFragmentSpanError::UnboundDelayedChild);
        }
        element.visit_child_slices(|children| stack.extend(children.iter()));
    }
    Ok(work)
}

fn intersects_literal_or_comment(
    literal_regions: &crate::preproc::LiteralRegionIndex,
    comment_ranges: &[Range<usize>],
    range: &Range<usize>,
) -> bool {
    let starts_inside = literal_regions.contains(range.start)
        || comment_ranges
            .iter()
            .any(|comment| comment.start <= range.start && range.start < comment.end);
    let splits_end = literal_regions
        .ranges()
        .iter()
        .chain(comment_ranges.iter())
        .any(|region| {
            range.start < region.start
                && region.start < range.end
                && range.end < region.end
        });
    starts_inside || splits_end
}

static EMPTY_LEXED: Lexed = Lexed {
    tokens: Vec::new(),
    delayed_markers: BTreeMap::new(),
    work: 0,
};

impl<'t> Tokenization<'t> {
    fn lex(&self, cancellable: bool) -> Lexed {
        let text = self.full_text.inner();
        let ((tokens, delayed_markers), work) =
            crate::work::measure(|| match self.segments.as_deref() {
                Some(segments) => lex_segments(text, segments, cancellable),
                None => (
                    Token::extract_for_parse(text, false, cancellable),
                    BTreeMap::new(),
                ),
            });
        Lexed {
            tokens,
            delayed_markers,
            work,
        }
    }

    pub(crate) fn prepare(&self) {
        crate::work::observe_input(self.full_text.inner().len());
        if crate::work::exhaustion().is_some() {
            return;
        }
        if let Some(lexed) = self.lexed.get() {
            crate::work::charge(lexed.work);
        } else {
            let lexed = self.lex(true);
            if crate::work::exhaustion().is_none() {
                let _ = self.lexed.set(lexed);
            }
        }
    }

    fn data(&self) -> &Lexed {
        crate::work::observe_input(self.full_text.inner().len());
        if crate::work::exhaustion().is_some() {
            return &EMPTY_LEXED;
        }
        if let Some(lexed) = self.lexed.get() {
            return lexed;
        }
        let lexed = self.lex(true);
        if crate::work::exhaustion().is_some() {
            return &EMPTY_LEXED;
        }
        let _ = self.lexed.set(lexed);
        self.lexed.get().expect("lexed tokens initialized")
    }

    pub fn tokens(&self) -> &[ExtractedToken] {
        &self.data().tokens
    }

    /// Binds a bounded set of caller-authorized source spans to typed host fragments.
    ///
    /// Each span is measured in UTF-8 bytes relative to this tokenization's source.
    /// Its range must match the fragment's exact source, optional body, and optional
    /// closing source. Empty, stale, overlapping, literal, comment, or quote-ownership
    /// context, out-of-bounds, and token-splitting ranges are rejected, and fragment
    /// children must be ordinary parsed nodes without unbound delayed elements. The
    /// resulting fragments are parsed at their source positions by the ordinary
    /// `parse` API.
    pub fn with_host_fragments(
        mut self,
        input_spans: impl IntoIterator<Item = HostFragmentSpan<'t>>,
    ) -> Result<Self, HostFragmentSpanError> {
        let mut spans: Vec<HostFragmentSpan<'t>> = Vec::new();
        for span in input_spans {
            if spans.len() == MAX_HOST_FRAGMENT_SPANS {
                return Err(HostFragmentSpanError::TooManySpans);
            }
            spans.push(span);
        }
        if spans.is_empty() {
            return Ok(self);
        }

        let source = self.full_text.inner();
        spans.sort_by_key(|span| (span.range.start, span.range.end));
        for span in &spans {
            validate_host_fragment_span(source, span)?;
        }
        if spans
            .windows(2)
            .any(|pair| pair[0].range.end > pair[1].range.start)
        {
            return Err(HostFragmentSpanError::OverlappingRanges);
        }

        let base = self.data().clone();
        let (literal_regions, literal_work) = crate::work::measure(|| {
            crate::preproc::LiteralRegionIndex::for_comments(source)
        });
        let comment_ranges =
            host_fragment_comment_ranges(&base.tokens, source, &literal_regions);
        let quote_markers = host_fragment_quote_markers(
            source,
            &base.tokens,
            &literal_regions,
            &comment_ranges,
        );
        let mut child_work = 0u64;
        for span in &spans {
            if intersects_literal_or_comment(
                &literal_regions,
                &comment_ranges,
                &span.range,
            ) {
                return Err(HostFragmentSpanError::LiteralContext);
            }
            if base.delayed_markers.values().any(|marker| {
                marker_range(marker).is_some_and(|marker_range| {
                    if marker_range.is_empty() {
                        span.range.start <= marker_range.start
                            && marker_range.start < span.range.end
                    } else {
                        marker_range.start < span.range.end
                            && span.range.start < marker_range.end
                    }
                })
            }) {
                return Err(HostFragmentSpanError::ExistingDelayedInput);
            }
            validate_token_boundaries(&base.tokens, span.range.clone())?;
            validate_quote_context(
                source,
                &base.tokens,
                &quote_markers,
                span.range.clone(),
            )?;
            child_work = child_work
                .saturating_add(validate_host_fragment_children(&span.fragment)?);
        }

        let span_count = spans.len();
        let mut tokens = Vec::with_capacity(base.tokens.len() + span_count);
        let marker_count = u64::try_from(base.delayed_markers.len()).unwrap_or(u64::MAX);
        let mut delayed_markers = base.delayed_markers;
        let mut token_index = 0;
        for span in spans {
            while token_index < base.tokens.len()
                && base.tokens[token_index].span_end() <= span.range.start
            {
                tokens.push(base.tokens[token_index].clone());
                token_index += 1;
            }
            tokens.push(ExtractedToken::new(
                Token::RuntimeText,
                &source[span.range.clone()],
                span.range.clone(),
            ));
            while token_index < base.tokens.len()
                && base.tokens[token_index].span_start() < span.range.end
            {
                token_index += 1;
            }
            delayed_markers.insert(
                span.range.start,
                DelayedMarker::HostFragment {
                    range: span.range,
                    fragment: span.fragment.to_owned(),
                },
            );
        }
        tokens.extend(base.tokens[token_index..].iter().cloned());

        let token_count = u64::try_from(base.tokens.len()).unwrap_or(u64::MAX);
        let span_count = u64::try_from(span_count).unwrap_or(u64::MAX);
        let binding_work = literal_work
            .saturating_add(u64::try_from(source.len()).unwrap_or(u64::MAX))
            .saturating_add(token_count)
            .saturating_add(
                span_count.saturating_mul(token_count.saturating_add(marker_count)),
            )
            .saturating_add(child_work);
        let work = base.work.saturating_add(binding_work);
        self.segments = None;
        self.lexed = OnceLock::from(Lexed {
            tokens,
            delayed_markers,
            work,
        });
        Ok(self)
    }

    pub(crate) fn with_tokens(&self, tokens: Vec<ExtractedToken>) -> Self {
        Tokenization {
            full_text: self.full_text,
            segments: None,
            lexed: OnceLock::from(Lexed {
                tokens,
                delayed_markers: if self.segments.is_some() || self.lexed.get().is_some()
                {
                    self.delayed_markers().clone()
                } else {
                    BTreeMap::new()
                },
                work: 0,
            }),
            footnote_block_consumed: self.footnote_block_consumed,
            row_conditionals_resolved: self.row_conditionals_resolved,
        }
    }

    pub(crate) fn with_tokens_from(
        &self,
        source: &Tokenization<'_>,
        tokens: Vec<ExtractedToken>,
    ) -> Self {
        Tokenization {
            full_text: self.full_text,
            segments: None,
            lexed: OnceLock::from(Lexed {
                tokens,
                delayed_markers: source.delayed_markers().clone(),
                work: 0,
            }),
            footnote_block_consumed: source.footnote_block_consumed,
            row_conditionals_resolved: source.row_conditionals_resolved,
        }
    }

    pub(crate) fn with_state_from(mut self, source: &Tokenization<'_>) -> Self {
        self.footnote_block_consumed = source.footnote_block_consumed;
        self.row_conditionals_resolved = source.row_conditionals_resolved;
        self
    }

    pub(crate) fn with_tokens_remapped_after_removal(
        &self,
        source: &Tokenization<'_>,
        removed: Range<usize>,
        tokens: Vec<ExtractedToken>,
    ) -> Self {
        let removed_len = removed.end - removed.start;
        let remap_range = |range: &Range<usize>| {
            if range.end <= removed.start {
                Some(range.clone())
            } else if range.start >= removed.end {
                Some(range.start - removed_len..range.end - removed_len)
            } else {
                None
            }
        };
        let delayed_markers = source
            .delayed_markers()
            .values()
            .filter_map(|marker| {
                let marker = match marker {
                    DelayedMarker::Generated(generated) => {
                        let mut generated = generated.clone();
                        generated.source_range = remap_range(&generated.source_range)?;
                        DelayedMarker::Generated(generated)
                    }
                    DelayedMarker::RuntimeLiteral(range) => {
                        DelayedMarker::RuntimeLiteral(remap_range(range)?)
                    }
                    DelayedMarker::RuntimeScalar(range) => {
                        DelayedMarker::RuntimeScalar(remap_range(range)?)
                    }
                    DelayedMarker::HostFragment { range, fragment } => {
                        DelayedMarker::HostFragment {
                            range: remap_range(range)?,
                            fragment: fragment.clone(),
                        }
                    }
                };
                let position = match &marker {
                    DelayedMarker::Generated(generated) => generated.source_range.start,
                    DelayedMarker::RuntimeLiteral(range)
                    | DelayedMarker::RuntimeScalar(range)
                    | DelayedMarker::HostFragment { range, .. } => range.start,
                };
                Some((position, marker))
            })
            .collect();
        Tokenization {
            full_text: self.full_text,
            segments: None,
            lexed: OnceLock::from(Lexed {
                tokens,
                delayed_markers,
                work: 0,
            }),
            footnote_block_consumed: source.footnote_block_consumed,
            row_conditionals_resolved: source.row_conditionals_resolved,
        }
    }

    #[inline]
    pub(crate) fn footnote_block_consumed(&self) -> bool {
        self.footnote_block_consumed
    }

    #[inline]
    pub(crate) fn set_footnote_block_consumed(&mut self) {
        self.footnote_block_consumed = true;
    }

    #[inline]
    pub(crate) fn full_text(&self) -> FullText<'t> {
        self.full_text
    }

    #[inline]
    pub(crate) fn delayed_markers(&self) -> &BTreeMap<usize, DelayedMarker> {
        &self.data().delayed_markers
    }

    #[inline]
    pub(crate) fn row_conditionals_resolved(&self) -> bool {
        self.row_conditionals_resolved
    }

    pub(crate) fn mark_row_conditionals_resolved(&mut self) {
        self.row_conditionals_resolved = true;
    }

    pub(crate) fn has_generated(&self) -> bool {
        self.delayed_markers()
            .values()
            .any(|marker| marker.generated().is_some())
    }
}

impl<'t> From<Tokenization<'t>> for Vec<ExtractedToken> {
    fn from(mut tokenization: Tokenization<'t>) -> Self {
        crate::work::observe_input(tokenization.full_text.inner().len());
        if crate::work::exhaustion().is_some() {
            return Vec::new();
        }
        tokenization
            .lexed
            .take()
            .unwrap_or_else(|| tokenization.lex(true))
            .tokens
    }
}

/// Prepare a source for parsing. Lexing starts when tokens are requested or the
/// parser admits the source, whichever comes first.
pub fn tokenize(text: &str) -> Tokenization<'_> {
    crate::work::observe_input(text.len());
    Tokenization {
        full_text: FullText::new(text),
        segments: None,
        lexed: OnceLock::new(),
        footnote_block_consumed: false,
        row_conditionals_resolved: false,
    }
}

pub(crate) fn tokenize_delayed_segments<'t>(
    text: &'t str,
    segments: &[InputSegment],
) -> Tokenization<'t> {
    Tokenization {
        segments: Some(segments.into()),
        ..tokenize(text)
    }
}

fn lex_segments(
    text: &str,
    segments: &[InputSegment],
    cancellable: bool,
) -> (Vec<ExtractedToken>, BTreeMap<usize, DelayedMarker>) {
    crate::work::record_work(segments.len());
    if cancellable && crate::work::exhaustion().is_some() {
        return (Vec::new(), BTreeMap::new());
    }
    let mut tokens = vec![ExtractedToken::new(Token::InputStart, &text[..0], 0..0)];

    let mut delayed_markers = BTreeMap::new();
    let trailing_authored_comment_closers =
        trailing_authored_comment_closers(text, segments);
    let mut segment_index = 0;
    while let Some(segment) = segments.get(segment_index) {
        if cancellable && crate::work::exhaustion().is_some() {
            break;
        }
        match segment {
            InputSegment::Text {
                source_range,
                origin,
            } => {
                let start = source_range.start;
                let mut end = source_range.end;
                while let Some(InputSegment::Text {
                    source_range: next_range,
                    origin: next_origin,
                }) = segments.get(segment_index + 1)
                {
                    if next_origin != origin {
                        break;
                    }
                    debug_assert_eq!(end, next_range.start);
                    end = next_range.end;
                    segment_index += 1;
                }
                let segment_text = &text[start..end];
                match origin {
                    TextOrigin::Authored | TextOrigin::RuntimeLiteral => {
                        if *origin == TextOrigin::RuntimeLiteral {
                            delayed_markers
                                .insert(start, DelayedMarker::RuntimeLiteral(start..end));
                        }
                        let trailing_comment_closer =
                            trailing_authored_comment_closers[segment_index];
                        tokens.extend(
                            Token::extract_for_parse(
                                segment_text,
                                trailing_comment_closer,
                                cancellable,
                            )
                            .into_iter()
                            .filter(|token| {
                                !matches!(
                                    token.token,
                                    Token::InputStart | Token::InputEnd
                                )
                            })
                            .map(|mut token| {
                                token.shift_span(start);
                                token
                            }),
                        );
                    }
                    TextOrigin::RuntimeScalar if !segment_text.is_empty() => {
                        delayed_markers
                            .insert(start, DelayedMarker::RuntimeScalar(start..end));
                        tokens.push(ExtractedToken::new(
                            Token::RuntimeText,
                            segment_text,
                            start..end,
                        ));
                    }
                    TextOrigin::RuntimeScalar => {}
                }
            }
            InputSegment::Generated(generated) => {
                let start = generated.source_range.start;
                delayed_markers
                    .insert(start, DelayedMarker::Generated(generated.clone()));
                tokens.push(ExtractedToken::new(
                    match generated.kind {
                        GeneratedKind::PageLink => Token::GeneratedPageLink,
                        GeneratedKind::TagLinks => Token::GeneratedTagLinks,
                    },
                    &text[start..start],
                    start..start,
                ));
            }
        }
        segment_index += 1;
    }
    tokens.push(ExtractedToken::new(
        Token::InputEnd,
        &text[text.len()..],
        text.len()..text.len(),
    ));
    (tokens, delayed_markers)
}

fn trailing_authored_comment_closers(text: &str, segments: &[InputSegment]) -> Vec<bool> {
    let mut trailing = vec![false; segments.len()];
    let mut found = false;

    for (index, segment) in segments.iter().enumerate().rev() {
        trailing[index] = found;
        if let InputSegment::Text {
            source_range,
            origin,
        } = segment
            && matches!(origin, TextOrigin::Authored | TextOrigin::RuntimeLiteral)
        {
            found |= text[source_range.clone()]
                .as_bytes()
                .windows(3)
                .any(|window| window == b"--]");
        }
    }

    trailing
}

#[cfg(test)]
mod test {
    use super::*;
    use proptest::prelude::*;
    use std::sync::mpsc;
    use std::time::Duration;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]

        #[test]
        fn tokenizer_prop(s in ".*") {
            let _ = tokenize(&s).tokens();
        }
    }

    #[test]
    fn tokenizer_handles_long_punctuation_runs_without_email_scan_blowup() {
        let input = "%".repeat(16_384);
        let expected_tokens = input.len() + 2;
        let (sender, receiver) = mpsc::channel();

        std::thread::spawn(move || {
            let tokenization = tokenize(&input);
            let _ = sender.send(tokenization.tokens().len());
        });

        let token_count = receiver
            .recv_timeout(Duration::from_secs(120))
            .expect("tokenizer watchdog expired; treat as a hang or inconclusive result");

        assert_eq!(token_count, expected_tokens);
    }

    #[test]
    fn email_scan_does_not_swallow_a_wikidot_block_closer() {
        let input = "[[span]]name[[/span]]19@scip.net";
        let tokenization = tokenize(input);

        assert!(
            tokenization
                .tokens()
                .iter()
                .any(|token| token.token == Token::Email
                    && token.slice_in(input) == "19@scip.net"),
            "{:#?}",
            tokenization.tokens(),
        );
        assert!(
            tokenization
                .tokens()
                .iter()
                .all(|token| token.slice_in(input) != "span]]19@scip.net"),
            "{:#?}",
            tokenization.tokens(),
        );
    }

    #[test]
    fn discarded_control_is_an_invisible_email_barrier() {
        let input = "name@\u{0006}site.com";
        let tokenization = tokenize(input);

        assert!(
            tokenization
                .tokens()
                .iter()
                .any(|token| token.token == Token::DiscardedControl),
            "{:#?}",
            tokenization.tokens(),
        );
        assert!(
            tokenization
                .tokens()
                .iter()
                .all(|token| token.token != Token::Email),
            "{:#?}",
            tokenization.tokens(),
        );
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::delayed::{GeneratedInput, SlotId};

    #[test]
    fn delayed_marker_accessors_cover_other_variants() {
        let generated = DelayedMarker::Generated(GeneratedInput {
            source_range: 0..1,
            id: SlotId::new(1),
            kind: GeneratedKind::PageLink,
            occurrence: 0,
        });
        assert!(generated.runtime_literal().is_none());
        assert!(generated.runtime_scalar().is_none());
        assert_eq!(marker_range(&generated), Some(&(0..1)));
        let literal = DelayedMarker::RuntimeLiteral(0..1);
        assert_eq!(literal.runtime_literal(), Some(&(0..1)));
        assert!(literal.runtime_scalar().is_none());
        let scalar = DelayedMarker::RuntimeScalar(0..1);
        assert!(scalar.runtime_literal().is_none());
        assert_eq!(scalar.runtime_scalar(), Some(&(0..1)));
        let host_fragment = DelayedMarker::HostFragment {
            range: 0..1,
            fragment: HostFragment::inline("host", "x").to_owned(),
        };
        assert!(host_fragment.runtime_literal().is_none());
        assert!(host_fragment.runtime_scalar().is_none());
        assert_eq!(marker_range(&host_fragment), Some(&(0..1)));
        assert_eq!(
            host_fragment
                .host_fragment()
                .map(|fragment| fragment.name.as_ref()),
            Some("host"),
        );
    }

    #[test]
    fn delayed_segments_tokenize_empty_runtime_scalar_and_generated_kinds() {
        let scalar = tokenize_delayed_segments(
            "",
            &[InputSegment::text(0..0, TextOrigin::RuntimeScalar)],
        );
        assert!(
            scalar
                .tokens()
                .iter()
                .all(|token| token.token != Token::RuntimeText)
        );
        let text = "ab";
        let generated = tokenize_delayed_segments(
            text,
            &[
                InputSegment::generated(GeneratedInput {
                    source_range: 0..1,
                    id: SlotId::new(1),
                    kind: GeneratedKind::PageLink,
                    occurrence: 0,
                }),
                InputSegment::generated(GeneratedInput {
                    source_range: 1..2,
                    id: SlotId::new(2),
                    kind: GeneratedKind::TagLinks,
                    occurrence: 0,
                }),
            ],
        );
        assert!(generated.has_generated());
        assert!(
            generated
                .tokens()
                .iter()
                .any(|token| token.token == Token::GeneratedPageLink)
        );
        assert!(
            generated
                .tokens()
                .iter()
                .any(|token| token.token == Token::GeneratedTagLinks)
        );
    }

    #[test]
    fn rewritten_source_remaps_delayed_markers_across_removed_span() {
        let source = "aXbcd";
        let tokenization = tokenize_delayed_segments(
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
        let rewritten = tokenize("abcd").with_tokens_remapped_after_removal(
            &tokenization,
            1..2,
            Vec::new(),
        );

        assert_eq!(rewritten.delayed_markers().len(), 4);
        assert!(matches!(
            rewritten.delayed_markers().get(&0),
            Some(DelayedMarker::RuntimeScalar(range)) if range == &(0..1)
        ));
        assert!(matches!(
            rewritten.delayed_markers().get(&1),
            Some(DelayedMarker::Generated(generated))
                if generated.source_range == (1..2)
        ));
        assert!(matches!(
            rewritten.delayed_markers().get(&2),
            Some(DelayedMarker::RuntimeScalar(range)) if range == &(2..3)
        ));
        assert!(matches!(
            rewritten.delayed_markers().get(&3),
            Some(DelayedMarker::RuntimeLiteral(range)) if range == &(3..4)
        ));
    }
}

#[cfg(test)]
mod host_fragment_binding_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, Container, ContainerType, Element, HostFragment, Module,
    };

    fn span<'t>(
        source: &'t str,
        literal: &'t str,
        name: &'t str,
    ) -> HostFragmentSpan<'t> {
        let start = source.find(literal).expect("literal in source");
        HostFragmentSpan::new(
            start..start + literal.len(),
            HostFragment::inline(name, literal),
        )
    }

    fn host_paths(
        elements: &[Element<'_>],
        parents: &mut Vec<ContainerType>,
        paths: &mut Vec<(String, Vec<ContainerType>)>,
    ) {
        for element in elements {
            match element {
                Element::Container(container) => {
                    parents.push(container.ctype());
                    host_paths(container.elements(), parents, paths);
                    parents.pop();
                }
                Element::Module(module) => {
                    if let Module::HostFragment(fragment) = module.as_ref() {
                        paths.push((fragment.name.to_string(), parents.clone()));
                        host_paths(&fragment.children, parents, paths);
                    }
                }
                _ => {}
            }
        }
    }

    fn find_host_fragment<'a, 't>(
        elements: &'a [Element<'t>],
        name: &str,
    ) -> Option<&'a HostFragment<'t>> {
        for element in elements {
            match element {
                Element::Container(container) => {
                    if let Some(fragment) = find_host_fragment(container.elements(), name)
                    {
                        return Some(fragment);
                    }
                }
                Element::Module(module) => {
                    if let Module::HostFragment(fragment) = module.as_ref() {
                        if fragment.name == name {
                            return Some(fragment);
                        }
                        if let Some(nested) = find_host_fragment(&fragment.children, name)
                        {
                            return Some(nested);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    #[test]
    fn multiple_fragments_bind_inside_inline_format_and_quote_contexts() {
        let mut source = "**before [[one]] after**\n\n> quoted [[two]] text".to_owned();
        crate::preprocess(&mut source);
        let tokenization = tokenize(&source)
            .with_host_fragments(vec![
                span(&source, "[[one]]", "one"),
                span(&source, "[[two]]", "two"),
            ])
            .expect("valid source bindings");
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let (tree, errors) =
            crate::parse(&tokenization, &PageInfo::dummy(), &settings).into();
        assert!(errors.is_empty(), "{errors:?}");

        let mut paths = Vec::new();
        host_paths(&tree.elements, &mut Vec::new(), &mut paths);
        assert_eq!(paths.len(), 2, "{paths:?}");
        assert_eq!(paths[0].0, "one");
        assert!(paths[0].1.contains(&ContainerType::Bold), "{paths:?}");
        assert_eq!(paths[1].0, "two");
        assert!(paths[1].1.contains(&ContainerType::Blockquote), "{paths:?}");
    }

    #[test]
    fn wrapper_fragment_carries_nested_body_fragments_in_lexical_order() {
        let body = "漢字 before [[timer]] after";
        let body_tokenization = tokenize(body)
            .with_host_fragments(vec![span(body, "[[timer]]", "timer")])
            .expect("valid nested source binding");
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let (body_tree, body_errors) =
            crate::parse(&body_tokenization, &PageInfo::dummy(), &settings).into();
        assert!(body_errors.is_empty(), "{body_errors:?}");

        let source = "lead\n[[figure]]before [[timer]] after[[/figure]]\ntail";
        let opener = "[[figure]]";
        let closer = "[[/figure]]";
        let start = source.find(opener).expect("figure opener");
        let body_start = start + opener.len();
        let close_start = source.find(closer).expect("figure closer");
        let body_source = &source[body_start..close_start];
        let fragment = HostFragment::block("figure", opener)
            .with_body(body_source)
            .with_closing_source(closer)
            .with_children(body_tree.elements);
        let tokenization = tokenize(source)
            .with_host_fragments(vec![HostFragmentSpan::new(
                start..close_start + closer.len(),
                fragment,
            )])
            .expect("valid wrapper binding");
        let (tree, errors) =
            crate::parse(&tokenization, &PageInfo::dummy(), &settings).into();
        assert!(errors.is_empty(), "{errors:?}");

        let mut paths = Vec::new();
        host_paths(&tree.elements, &mut Vec::new(), &mut paths);
        assert_eq!(
            paths.iter().map(|path| path.0.as_str()).collect::<Vec<_>>(),
            ["figure", "timer"]
        );
        let figure = find_host_fragment(&tree.elements, "figure")
            .expect("figure host fragment in parsed tree");
        let timer = find_host_fragment(&tree.elements, "timer")
            .expect("nested timer host fragment in parsed tree");
        assert_eq!(timer.name, "timer");
        assert_eq!(figure.body.as_deref(), Some(body_source));
        assert_eq!(figure.closing_source.as_deref(), Some(closer));
        assert_eq!(figure.placement, crate::tree::HostFragmentPlacement::Block);
    }

    #[test]
    fn fragment_tree_walkers_visit_nested_host_fragments_through_containers() {
        let nested = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![Element::Module(Box::new(Module::host_fragment(
                HostFragment::inline("inner", "x"),
            )))],
            AttributeMap::new(),
        )));
        let elements = vec![
            Element::Module(Box::new(Module::host_fragment(
                HostFragment::block("outer", "[[outer]]").with_children(vec![nested]),
            ))),
            Element::Module(Box::new(Module::rate())),
        ];

        let mut paths = Vec::new();
        host_paths(&elements, &mut Vec::new(), &mut paths);
        assert_eq!(
            paths.iter().map(|path| path.0.as_str()).collect::<Vec<_>>(),
            ["outer", "inner"]
        );
        assert_eq!(
            find_host_fragment(&elements, "outer").map(|fragment| fragment.name.as_ref()),
            Some("outer"),
        );
        assert_eq!(
            find_host_fragment(&elements, "inner").map(|fragment| fragment.name.as_ref()),
            Some("inner"),
        );
        assert!(find_host_fragment(&elements, "missing").is_none());
    }

    #[test]
    fn binding_rejects_stale_overlapping_unaligned_and_literal_ranges() {
        let stale = "a[[one]]b";
        assert_eq!(
            tokenize(stale)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    1..8,
                    HostFragment::inline("one", "[[two]]"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::SourceMismatch,
        );

        let overlapping = "[[one]][[two]]";
        assert_eq!(
            tokenize(overlapping)
                .with_host_fragments(vec![
                    HostFragmentSpan::new(0..7, HostFragment::inline("one", "[[one]]")),
                    HostFragmentSpan::new(0..7, HostFragment::inline("one", "[[one]]")),
                ])
                .unwrap_err(),
            HostFragmentSpanError::OverlappingRanges,
        );

        let unicode = "😀[[one]]";
        assert_eq!(
            tokenize(unicode)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    1..5,
                    HostFragment::inline("one", "😀"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::InvalidUtf8Boundary,
        );

        let split_token = "prefix[[one]]";
        assert_eq!(
            tokenize(split_token)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    1..5,
                    HostFragment::inline("word", "refi"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::TokenBoundary,
        );

        let literal = "[[code]]\n[[one]]\n[[/code]]";
        let start = literal.find("[[one]]").expect("literal widget");
        assert_eq!(
            tokenize(literal)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    start..start + "[[one]]".len(),
                    HostFragment::inline("one", "[[one]]"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::LiteralContext,
        );

        let comment = "[!-- [[one]] --]";
        let start = comment.find("[[one]]").expect("commented widget");
        assert_eq!(
            tokenize(comment)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    start..start + "[[one]]".len(),
                    HostFragment::inline("one", "[[one]]"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::LiteralContext,
        );
    }

    #[test]
    fn binding_rejects_empty_out_of_bounds_existing_and_over_limit_ranges() {
        assert_eq!(
            tokenize("a")
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..0,
                    HostFragment::inline("empty", ""),
                )])
                .unwrap_err(),
            HostFragmentSpanError::EmptyRange,
        );
        assert_eq!(
            tokenize("a")
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..2,
                    HostFragment::inline("long", "a"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::RangeOutOfBounds,
        );

        let delayed = tokenize_delayed_segments(
            "ab",
            &[InputSegment::text(0..2, TextOrigin::RuntimeScalar)],
        );
        assert_eq!(
            delayed
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..2,
                    HostFragment::inline("occupied", "ab"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::ExistingDelayedInput,
        );

        let too_many = (0..=MAX_HOST_FRAGMENT_SPANS)
            .map(|_| HostFragmentSpan::new(0..1, HostFragment::inline("many", "a")))
            .collect::<Vec<_>>();
        assert_eq!(
            tokenize("a").with_host_fragments(too_many).unwrap_err(),
            HostFragmentSpanError::TooManySpans,
        );

        for error in [
            HostFragmentSpanError::TooManySpans,
            HostFragmentSpanError::EmptyRange,
            HostFragmentSpanError::RangeOutOfBounds,
            HostFragmentSpanError::InvalidUtf8Boundary,
            HostFragmentSpanError::SourceMismatch,
            HostFragmentSpanError::OverlappingRanges,
            HostFragmentSpanError::LiteralContext,
            HostFragmentSpanError::QuoteContext,
            HostFragmentSpanError::TokenBoundary,
            HostFragmentSpanError::ExistingDelayedInput,
            HostFragmentSpanError::UnboundDelayedChild,
        ] {
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn fragment_span_accessors_keep_the_exact_byte_range_and_payload() {
        let span =
            HostFragmentSpan::new(4..13, HostFragment::inline("timer", "[[timer]]"));
        assert_eq!(span.range(), 4..13);
        assert_eq!(span.fragment().name, "timer");
        assert_eq!(span.fragment().source, "[[timer]]");
    }

    #[test]
    fn empty_binding_preserves_the_existing_tokenization() {
        let tokenization = tokenize("plain text");
        let tokens = tokenization.tokens().to_vec();
        let rebound = tokenization
            .with_host_fragments(Vec::new())
            .expect("empty binding is valid");
        assert_eq!(rebound.tokens(), tokens);
    }

    #[test]
    fn empty_binding_matches_default_parse() {
        let source = "**bold** [[one]] [!-- hidden --]";
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let (plain, plain_errors) =
            crate::parse(&tokenize(source), &PageInfo::dummy(), &settings).into();
        let rebound_tokenization = tokenize(source)
            .with_host_fragments(Vec::new())
            .expect("empty binding is valid");
        let (rebound, rebound_errors) =
            crate::parse(&rebound_tokenization, &PageInfo::dummy(), &settings).into();
        assert_eq!(plain_errors, rebound_errors);
        assert_eq!(plain.elements, rebound.elements);
    }

    #[test]
    fn binding_rejects_partial_literal_and_comment_overlaps() {
        let literal = "x\n[[code]]\nbody\n[[/code]]";
        assert_eq!(
            tokenize(literal)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..4,
                    HostFragment::inline("split-literal", "x\n[["),
                )])
                .unwrap_err(),
            HostFragmentSpanError::LiteralContext,
        );

        let comment = "x[!-- [[one]] --]";
        assert_eq!(
            tokenize(comment)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..6,
                    HostFragment::inline("split-comment", "x[!-- "),
                )])
                .unwrap_err(),
            HostFragmentSpanError::LiteralContext,
        );
    }

    #[test]
    fn binding_rejects_comment_content_around_literal_closers() {
        let closed = "[!--\n[[code]]\n--]\n[[/code]]\n[[one]] --]";
        let start = closed.find("[[one]]").expect("commented widget");
        assert_eq!(
            tokenize(closed)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    start..start + "[[one]]".len(),
                    HostFragment::inline("one", "[[one]]"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::LiteralContext,
        );

        let unclosed = "[!--\n[[code]]\n--]\n[[/code]]\n[[one]]";
        let start = unclosed.find("[[one]]").expect("commented widget");
        assert_eq!(
            tokenize(unclosed)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    start..start + "[[one]]".len(),
                    HostFragment::inline("one", "[[one]]"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::LiteralContext,
        );

        let literal_opener = "[[code]]\n[!-- hidden --]\n[[/code]]\n[[one]]";
        let start = literal_opener
            .find("[[one]]")
            .expect("widget after literal");
        assert!(
            tokenize(literal_opener)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    start..start + "[[one]]".len(),
                    HostFragment::inline("one", "[[one]]"),
                )])
                .is_ok()
        );
    }

    #[test]
    fn binding_allows_spans_outside_or_enclosing_literal_and_comment_regions() {
        let after = "[[code]]\nbody\n[[/code]] [[one]]";
        let start = after.find("[[one]]").expect("widget after literal");
        assert!(
            tokenize(after)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    start..start + "[[one]]".len(),
                    HostFragment::inline("one", "[[one]]"),
                )])
                .is_ok()
        );

        let before = "[[one]]\n[[code]]\nbody\n[[/code]]";
        assert!(
            tokenize(before)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0.."[[one]]".len(),
                    HostFragment::inline("one", "[[one]]"),
                )])
                .is_ok()
        );

        let after_comment = "[!-- hidden --] [[one]]";
        let start = after_comment.find("[[one]]").expect("widget after comment");
        assert!(
            tokenize(after_comment)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    start..start + "[[one]]".len(),
                    HostFragment::inline("one", "[[one]]"),
                )])
                .is_ok()
        );

        let wrapper = "[[figure]]\n[[code]]\nbody\n[[/code]]\n[[/figure]]";
        let opener = "[[figure]]";
        let closer = "[[/figure]]";
        let body_start = opener.len();
        let close_start = wrapper.find(closer).expect("figure closer");
        let fragment = HostFragment::block("figure", opener)
            .with_body(&wrapper[body_start..close_start])
            .with_closing_source(closer);
        assert!(
            tokenize(wrapper)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..wrapper.len(),
                    fragment,
                )])
                .is_ok()
        );
    }

    #[test]
    fn binding_rejects_utf8_end_boundaries_and_source_component_mismatches() {
        assert_eq!(
            tokenize("😀")
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..1,
                    HostFragment::inline("emoji", "😀"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::InvalidUtf8Boundary,
        );

        let source = "[[figure]]body[[/figure]]";
        let opener = "[[figure]]";
        let closer = "[[/figure]]";
        let range = 0..source.len();
        assert_eq!(
            tokenize(source)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    range.clone(),
                    HostFragment::block("figure", opener)
                        .with_body("wrong")
                        .with_closing_source(closer),
                )])
                .unwrap_err(),
            HostFragmentSpanError::SourceMismatch,
        );
        assert_eq!(
            tokenize(source)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    range.clone(),
                    HostFragment::block("figure", opener)
                        .with_body("body")
                        .with_closing_source("[[/other]]"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::SourceMismatch,
        );
        assert_eq!(
            tokenize("[[one]]x")
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..8,
                    HostFragment::inline("one", "[[one]]"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::SourceMismatch,
        );
        assert!(
            tokenize(source)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    range,
                    HostFragment::block("figure", opener)
                        .with_body("body")
                        .with_closing_source(closer),
                )])
                .is_ok()
        );
    }

    #[test]
    fn adjacent_spans_bind_in_lexical_order() {
        let source = "[[one]][[two]]";
        let tokenization = tokenize(source)
            .with_host_fragments(vec![
                HostFragmentSpan::new(0..7, HostFragment::inline("one", "[[one]]")),
                HostFragmentSpan::new(7..14, HostFragment::inline("two", "[[two]]")),
            ])
            .expect("adjacent spans bind");
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let (tree, errors) =
            crate::parse(&tokenization, &PageInfo::dummy(), &settings).into();
        assert!(errors.is_empty(), "{errors:?}");

        let mut paths = Vec::new();
        host_paths(&tree.elements, &mut Vec::new(), &mut paths);
        assert_eq!(
            paths.iter().map(|path| path.0.as_str()).collect::<Vec<_>>(),
            ["one", "two"]
        );
        let runtime_spans = tokenization
            .tokens()
            .iter()
            .filter(|token| token.token == Token::RuntimeText)
            .map(|token| token.span())
            .collect::<Vec<_>>();
        assert_eq!(runtime_spans, [0..7, 7..14]);
    }

    #[test]
    fn binding_rejects_spans_crossing_quote_ownership_edges() {
        let quote_prefix = "> [[one]]";
        assert_eq!(
            tokenize(quote_prefix)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..quote_prefix.len(),
                    HostFragment::inline("one", quote_prefix),
                )])
                .unwrap_err(),
            HostFragmentSpanError::QuoteContext,
        );

        let quote_break = "> a [[one]]\nb";
        let start = quote_break.find("[[one]]").expect("quoted widget");
        assert_eq!(
            tokenize(quote_break)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    start..quote_break.len(),
                    HostFragment::inline("one", "[[one]]\nb"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::QuoteContext,
        );

        let into_quote = "x\ny\n> [[one]]";
        assert_eq!(
            tokenize(into_quote)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..4,
                    HostFragment::inline("lead", "x\ny\n"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::QuoteContext,
        );

        let paragraph_into_quote = "a\n\n> [[one]]";
        assert_eq!(
            tokenize(paragraph_into_quote)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..paragraph_into_quote.len(),
                    HostFragment::inline("para", paragraph_into_quote),
                )])
                .unwrap_err(),
            HostFragmentSpanError::QuoteContext,
        );

        let deeper_quote = "> a\n>> [[one]]";
        assert_eq!(
            tokenize(deeper_quote)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    1..deeper_quote.len(),
                    HostFragment::inline("deep", &deeper_quote[1..]),
                )])
                .unwrap_err(),
            HostFragmentSpanError::QuoteContext,
        );

        for supported in [
            "> quoted [[two]] text",
            "> first\n> [[two]]",
            ">> nested [[two]]",
        ] {
            let start = supported.find("[[two]]").expect("quoted widget");
            assert!(
                tokenize(supported)
                    .with_host_fragments(vec![HostFragmentSpan::new(
                        start..start + "[[two]]".len(),
                        HostFragment::inline("two", "[[two]]"),
                    )])
                    .is_ok()
            );
        }

        let midline = "x > y";
        assert!(
            tokenize(midline)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..midline.len(),
                    HostFragment::inline("mid", midline),
                )])
                .is_ok()
        );

        let literal = "[[figure]]\n[[code]]\n> literal\n[[/code]]\n[[/figure]]";
        let opener = "[[figure]]";
        let closer = "[[/figure]]";
        let body_start = opener.len();
        let close_start = literal.find(closer).expect("figure closer");
        let fragment = HostFragment::block("figure", opener)
            .with_body(&literal[body_start..close_start])
            .with_closing_source(closer);
        assert!(
            tokenize(literal)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..literal.len(),
                    fragment,
                )])
                .is_ok()
        );

        let commented = "[[figure]][!--\n> hidden\n--][[/figure]]";
        let opener = "[[figure]]";
        let closer = "[[/figure]]";
        let body_start = opener.len();
        let close_start = commented.find(closer).expect("figure closer");
        let fragment = HostFragment::block("figure", opener)
            .with_body(&commented[body_start..close_start])
            .with_closing_source(closer);
        assert!(
            tokenize(commented)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..commented.len(),
                    fragment,
                )])
                .is_ok()
        );

        let module = "[[module ListPages]]\n> quoted body\n[[/module]]";
        let opener = "[[module ListPages]]";
        let closer = "[[/module]]";
        let body_start = opener.len();
        let close_start = module.find(closer).expect("module closer");
        let fragment = HostFragment::block("module", opener)
            .with_body(&module[body_start..close_start])
            .with_closing_source(closer);
        assert!(
            tokenize(module)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..module.len(),
                    fragment,
                )])
                .is_ok()
        );
    }

    #[test]
    fn binding_rejects_unbound_delayed_children_and_allows_invisible_boundaries() {
        let source = "[[figure]]x[[/figure]]";
        let build = |children| {
            HostFragment::block("figure", "[[figure]]")
                .with_body("x")
                .with_closing_source("[[/figure]]")
                .with_children(children)
        };
        let nested = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![Element::Delayed(
                crate::delayed::DelayedElement::runtime_text("unbound"),
            )],
            AttributeMap::new(),
        )));
        assert_eq!(
            tokenize(source)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..source.len(),
                    build(vec![nested]),
                )])
                .unwrap_err(),
            HostFragmentSpanError::UnboundDelayedChild,
        );

        let nested_fragment = HostFragment::inline("inner", "x")
            .with_children(vec![Element::Delayed(
                crate::delayed::DelayedElement::runtime_text("unbound"),
            )])
            .into_element();
        assert_eq!(
            tokenize(source)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..source.len(),
                    build(vec![nested_fragment]),
                )])
                .unwrap_err(),
            HostFragmentSpanError::UnboundDelayedChild,
        );

        let boundaries = vec![
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
            Element::Delayed(crate::delayed::DelayedElement::discarded_control_boundary()),
            Element::Delayed(crate::delayed::DelayedElement::wikidot_line_leading_space()),
        ];
        assert!(
            tokenize(source)
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..source.len(),
                    build(boundaries),
                )])
                .is_ok()
        );
    }

    #[test]
    fn binding_rejects_span_covering_empty_delayed_marker() {
        let delayed = tokenize_delayed_segments(
            "ab",
            &[
                InputSegment::text(0..0, TextOrigin::RuntimeLiteral),
                InputSegment::text(0..2, TextOrigin::Authored),
            ],
        );
        assert_eq!(
            delayed
                .with_host_fragments(vec![HostFragmentSpan::new(
                    0..2,
                    HostFragment::inline("ab", "ab"),
                )])
                .unwrap_err(),
            HostFragmentSpanError::ExistingDelayedInput,
        );
    }

    #[test]
    fn binding_charges_work_and_respects_work_limits() {
        let body = "before [[timer]] after";
        let timer_start = body.find("[[timer]]").expect("timer in body");
        let body_tokenization = tokenize(body)
            .with_host_fragments(vec![HostFragmentSpan::new(
                timer_start..timer_start + "[[timer]]".len(),
                HostFragment::inline("timer", "[[timer]]"),
            )])
            .expect("body binding");
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let (body_tree, body_errors) =
            crate::parse(&body_tokenization, &PageInfo::dummy(), &settings).into();
        assert!(body_errors.is_empty(), "{body_errors:?}");

        let source = "[[figure]]before [[timer]] after[[/figure]]";
        let fragment = HostFragment::block("figure", "[[figure]]")
            .with_body(body)
            .with_closing_source("[[/figure]]")
            .with_children(body_tree.elements);
        let bound = tokenize(source)
            .with_host_fragments(vec![HostFragmentSpan::new(0..source.len(), fragment)])
            .expect("wrapper binding");
        let plain = tokenize(source);
        let (_, plain_cost) = crate::work::measure(|| plain.prepare());
        let (_, bound_cost) = crate::work::measure(|| bound.prepare());
        assert!(bound_cost > plain_cost, "{bound_cost} <= {plain_cost}");
        assert_eq!(
            crate::work::with_limits(None, Some(bound_cost - 1), || bound.prepare()),
            Err(crate::work::Exhaustion::WorkBudgetExceeded),
        );
        assert_eq!(
            crate::work::with_limits(None, Some(bound_cost), || bound.prepare()),
            Ok(()),
        );

        let exhausted = crate::work::with_limits(None, Some(0), || {
            tokenize("a").with_host_fragments(vec![HostFragmentSpan::new(
                0..1,
                HostFragment::inline("a", "a"),
            )])
        });
        assert!(matches!(
            exhausted,
            Err(crate::work::Exhaustion::WorkBudgetExceeded)
        ));
    }

    #[test]
    fn source_removal_remaps_host_fragment_association_with_its_token() {
        let source = "x[[one]]";
        let bound = tokenize(source)
            .with_host_fragments(vec![HostFragmentSpan::new(
                1..8,
                HostFragment::inline("one", "[[one]]"),
            )])
            .expect("valid source binding");
        let stripped = "[[one]]";
        let remapped = tokenize(stripped).with_tokens_remapped_after_removal(
            &bound,
            0..1,
            tokenize(stripped).tokens().to_vec(),
        );

        assert!(matches!(
            remapped.delayed_markers().get(&0),
            Some(DelayedMarker::HostFragment { range, fragment })
                if range == &(0..7) && fragment.name == "one"
        ));
    }
}

#[cfg(all(test, feature = "html"))]
mod host_fragment_layout_tests {
    use super::*;
    use crate::data::{PageInfo, UserInfo};
    use crate::layout::Layout;
    use crate::render::html::{HtmlOutput, HtmlRender};
    use crate::render::{
        HostFragmentOutcome, ModuleRenderContext, ModuleRenderer, PageExistenceResolver,
        Render, ResourcePolicyResolver, UserInfoResolver,
    };
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        ContainerType, Element, HostFragment, HostFragmentPlacement, Module, SyntaxTree,
    };
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    struct RuntimeHandle {
        seen: Mutex<Vec<(String, HostFragmentPlacement)>>,
    }

    impl PageExistenceResolver for RuntimeHandle {
        fn page_exists(&self, _site: &str, _page: &str) -> bool {
            false
        }
    }

    impl UserInfoResolver for RuntimeHandle {
        fn user_info(&self, _name: &str) -> Option<UserInfo<'static>> {
            None
        }
    }

    impl ModuleRenderer for RuntimeHandle {
        fn render_host_fragment(
            &self,
            fragment: &HostFragment<'_>,
            ctx: &mut ModuleRenderContext<'_>,
        ) -> HostFragmentOutcome {
            self.seen
                .lock()
                .unwrap()
                .push((fragment.name.to_string(), fragment.placement));
            ctx.push_style(format!(".host-{}", fragment.name));
            HostFragmentOutcome::Html(format!(
                "<span class=\"host-{}\">{}</span>",
                fragment.name, fragment.name
            ))
        }
    }

    impl ResourcePolicyResolver for RuntimeHandle {}

    fn host_paths(
        elements: &[Element<'_>],
        parents: &mut Vec<ContainerType>,
        paths: &mut Vec<(String, Vec<ContainerType>)>,
    ) {
        for element in elements {
            match element {
                Element::Container(container) => {
                    parents.push(container.ctype());
                    host_paths(container.elements(), parents, paths);
                    parents.pop();
                }
                Element::Module(module) => {
                    if let Module::HostFragment(fragment) = module.as_ref() {
                        paths.push((fragment.name.to_string(), parents.clone()));
                        host_paths(&fragment.children, parents, paths);
                    }
                }
                _ => {}
            }
        }
    }

    fn bound_layout(
        source: &str,
        literal: &str,
        layout: Layout,
    ) -> (
        SyntaxTree<'static>,
        Vec<(String, Vec<ContainerType>)>,
        RuntimeHandle,
        HtmlOutput,
    ) {
        let start = source.find(literal).expect("literal in source");
        let tokenization = tokenize(source)
            .with_host_fragments(vec![HostFragmentSpan::new(
                start..start + literal.len(),
                HostFragment::inline("timer", literal),
            )])
            .expect("valid host fragment binding");
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let page = PageInfo::dummy();
        let (tree, errors) = crate::parse(&tokenization, &page, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        let tree = tree.to_owned();
        let mut paths = Vec::new();
        host_paths(&tree.elements, &mut Vec::new(), &mut paths);
        let handle = RuntimeHandle::default();
        let output = HtmlRender.render_with_handle(&tree, &page, &settings, &handle);
        (tree, paths, handle, output)
    }

    #[test]
    fn inline_host_fragment_stays_inside_paragraph_within_span_and_size() {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            for (source, scope) in [
                ("before [[span]][[timer]][[/span]]", ContainerType::Span),
                ("[[size 1em]][[timer]][[/size]]", ContainerType::Size),
                (
                    "[[span]]before [[timer]] after[[/span]]",
                    ContainerType::Span,
                ),
                (
                    "[[size 1em]]before [[timer]] after[[/size]]",
                    ContainerType::Size,
                ),
            ] {
                let (_tree, paths, handle, output) =
                    bound_layout(source, "[[timer]]", layout);
                assert_eq!(
                    paths,
                    vec![("timer".to_owned(), vec![ContainerType::Paragraph, scope],)],
                    "{layout:?} {source:?}",
                );
                assert!(
                    output.body.starts_with("<p>")
                        && output.body.ends_with("</p>")
                        && output
                            .body
                            .contains("<span class=\"host-timer\">timer</span>"),
                    "{layout:?} {source:?}: {}",
                    output.body,
                );
                assert_eq!(output.styles, vec![".host-timer".to_owned()]);
                assert_eq!(
                    *handle.seen.lock().unwrap(),
                    vec![("timer".to_owned(), HostFragmentPlacement::Inline)],
                );
            }

            let (_tree, paths, handle, output) =
                bound_layout("before [[timer]] after", "[[timer]]", layout);
            assert_eq!(
                paths,
                vec![("timer".to_owned(), vec![ContainerType::Paragraph])],
                "{layout:?}",
            );
            assert!(
                output
                    .body
                    .contains("before <span class=\"host-timer\">timer</span> after"),
                "{layout:?}: {}",
                output.body,
            );
            assert_eq!(
                *handle.seen.lock().unwrap(),
                vec![("timer".to_owned(), HostFragmentPlacement::Inline)],
            );

            let references = "[[[missing]]] [[user missing]] [[timer]]";
            let (_tree, paths, handle, output) =
                bound_layout(references, "[[timer]]", layout);
            assert_eq!(
                paths,
                vec![("timer".to_owned(), vec![ContainerType::Paragraph])],
                "{layout:?}",
            );
            assert!(
                output.body.contains("missing")
                    && output
                        .body
                        .contains("<span class=\"host-timer\">timer</span>"),
                "{layout:?}: {}",
                output.body,
            );
            assert_eq!(
                *handle.seen.lock().unwrap(),
                vec![("timer".to_owned(), HostFragmentPlacement::Inline)],
            );
        }
    }

    #[test]
    fn quoted_inline_host_fragment_stays_inside_blockquote_for_supported_layouts() {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let source = "> quoted [[timer]] text";
            let (_tree, paths, handle, output) =
                bound_layout(source, "[[timer]]", layout);
            assert_eq!(
                paths,
                vec![(
                    "timer".to_owned(),
                    vec![ContainerType::Blockquote, ContainerType::Paragraph],
                )],
                "{layout:?}",
            );
            assert_eq!(
                output.body,
                "<blockquote><p>quoted <span class=\"host-timer\">timer</span> text</p></blockquote>",
                "{layout:?}",
            );
            assert_eq!(output.styles, vec![".host-timer".to_owned()]);
            assert_eq!(
                *handle.seen.lock().unwrap(),
                vec![("timer".to_owned(), HostFragmentPlacement::Inline)],
            );

            let follow = "> [[timer]]\nnext";
            let (_tree, paths, handle, output) =
                bound_layout(follow, "[[timer]]", layout);
            assert_eq!(
                paths,
                vec![(
                    "timer".to_owned(),
                    vec![ContainerType::Blockquote, ContainerType::Paragraph],
                )],
                "{layout:?}",
            );
            let host_at = output
                .body
                .find("<span class=\"host-timer\">timer</span>")
                .expect("host html rendered");
            let close_at = output.body.find("</blockquote>").expect("blockquote close");
            let next_at = output.body.find("next").expect("unquoted line");
            assert!(
                host_at < close_at && close_at < next_at,
                "{layout:?}: {}",
                output.body,
            );
            assert_eq!(
                *handle.seen.lock().unwrap(),
                vec![("timer".to_owned(), HostFragmentPlacement::Inline)],
            );
        }
    }

    #[test]
    fn crossing_quote_host_fragment_is_rejected_and_plain_quote_parse_is_unchanged() {
        let source = "> [[span]]x[[/span]]";
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            assert_eq!(
                tokenize(source)
                    .with_host_fragments(vec![HostFragmentSpan::new(
                        0..source.len(),
                        HostFragment::inline("timer", source),
                    )])
                    .unwrap_err(),
                HostFragmentSpanError::QuoteContext,
                "{layout:?}",
            );

            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            let page = PageInfo::dummy();
            let (tree, errors) = crate::parse(&tokenize(source), &page, &settings).into();
            assert!(errors.is_empty(), "{errors:?}");
            let output = HtmlRender.render(&tree, &page, &settings);
            assert!(
                output.body.starts_with("<blockquote><p>")
                    && output.body.contains("<span>x</span>")
                    && output.body.ends_with("</p></blockquote>"),
                "{layout:?}",
            );
        }
    }
}
