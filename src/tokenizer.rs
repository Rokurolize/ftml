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
use crate::parsing::{ExtractedToken, Token};
use crate::text::FullText;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::OnceLock;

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
}

impl DelayedMarker {
    pub(crate) fn generated(&self) -> Option<&GeneratedInput> {
        match self {
            Self::Generated(generated) => Some(generated),
            Self::RuntimeLiteral(_) | Self::RuntimeScalar(_) => None,
        }
    }

    pub(crate) fn runtime_literal(&self) -> Option<&Range<usize>> {
        match self {
            Self::Generated(_) | Self::RuntimeScalar(_) => None,
            Self::RuntimeLiteral(range) => Some(range),
        }
    }

    pub(crate) fn runtime_scalar(&self) -> Option<&Range<usize>> {
        match self {
            Self::RuntimeScalar(range) => Some(range),
            Self::Generated(_) | Self::RuntimeLiteral(_) => None,
        }
    }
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
                };
                let position = match &marker {
                    DelayedMarker::Generated(generated) => generated.source_range.start,
                    DelayedMarker::RuntimeLiteral(range)
                    | DelayedMarker::RuntimeScalar(range) => range.start,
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
        let literal = DelayedMarker::RuntimeLiteral(0..1);
        assert_eq!(literal.runtime_literal(), Some(&(0..1)));
        assert!(literal.runtime_scalar().is_none());
        let scalar = DelayedMarker::RuntimeScalar(0..1);
        assert!(scalar.runtime_literal().is_none());
        assert_eq!(scalar.runtime_scalar(), Some(&(0..1)));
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
