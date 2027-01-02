/*
 * parsing/paragraph/stack/mod.rs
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

mod explicit_pre;
mod transitions;

use crate::parsing::prelude::*;
use crate::tree::{
    AttributeMap, ColorElement, Container, ContainerType, ListItem, ListType,
    PartialElement, TableType, WikidotBlockCloseKind, WikidotBlockShell,
};
use std::borrow::Cow;
use std::mem;
use std::num::NonZeroU32;

pub(crate) use self::explicit_pre::ExplicitPreState;
pub(crate) use self::transitions::{
    CurrentRunLifecycle, LiteralDivRunState, NextParagraphLeadingBr, StashBrState,
    SuppressionSeamState,
};

fn ends_with_div_closer(text: &str) -> bool {
    let text = text.trim_end_matches([' ', '\n']);
    text.len()
        .checked_sub("[[/div]]".len())
        .and_then(|start| text.get(start..))
        .is_some_and(|closer| closer.eq_ignore_ascii_case("[[/div]]"))
}

fn wikidot_literal_div_line_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("[[div") && lower.contains("[[/div]]")
}

fn wikidot_compat_html_placeholder(text: &str) -> bool {
    // Deepwell's preparation replaces runtime modules and html blocks with
    // a generated placeholder token: the literal prefix, 32 hex chars, then
    // I<index>X. Authored wikitext does not contain this shape.
    let Some(rest) = text.strip_prefix("WIKIJUMPWIKIDOTCOMPATHTML") else {
        return false;
    };
    let Some(hex) = rest.get(..32) else {
        return false;
    };
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    let Some(index) = rest
        .get(32..)
        .and_then(|tail| tail.strip_prefix('I'))
        .and_then(|tail| tail.strip_suffix('X'))
    else {
        return false;
    };
    !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
}

fn wikidot_lone_compat_placeholder_body(elements: &[Element<'_>]) -> bool {
    match elements {
        [Element::Text(text)] => wikidot_compat_html_placeholder(text),
        [Element::Container(paragraph)]
            if paragraph.ctype() == ContainerType::Paragraph =>
        {
            matches!(
                paragraph.elements(),
                [Element::Text(text)] if wikidot_compat_html_placeholder(text)
            )
        }
        _ => false,
    }
}

fn wikidot_bare_block_end_run(elements: &[Element<'_>]) -> bool {
    let mut joined = String::new();
    for element in elements {
        match element {
            Element::Text(text) => joined.push_str(text),
            Element::Delayed(delayed) if delayed.is_suppression_seam() => {}
            _ => return false,
        }
        if joined.len() > 40 {
            return false;
        }
    }
    let trimmed = joined.trim();
    let Some(inner) = trimmed
        .strip_prefix("[[/")
        .and_then(|rest| rest.strip_suffix("]]"))
    else {
        return false;
    };
    !inner.is_empty()
        && inner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

pub(crate) fn wikidot_run_is_lone_literal_div_close(run: &[Element<'_>]) -> bool {
    let mut end = run.len();
    while end > 0 {
        let element = &run[end - 1];
        if matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        {
            end -= 1;
        } else {
            break;
        }
    }
    let mut start = end;
    while start > 0 {
        if matches!(run[start - 1], Element::Text(_) | Element::Raw(_)) {
            start -= 1;
        } else {
            break;
        }
    }
    let mut joined = String::new();
    for element in &run[..end] {
        if let Element::Text(text) | Element::Raw(text) = element {
            joined.push_str(text);
        }
    }
    if start == end || !joined.trim().eq_ignore_ascii_case("[[/div]]") {
        return false;
    }
    for element in &run[..start] {
        let inert = matches!(element, Element::Text(text) | Element::Raw(text) if text.trim().is_empty())
            || matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam());
        if !inert {
            return false;
        }
    }
    true
}

fn wikidot_empty_raw_projection(elements: &[Element<'_>]) -> bool {
    let mut saw_owner = false;
    for element in elements {
        match element {
            Element::Partial(
                PartialElement::WikidotEmptyInlineOwner
                | PartialElement::WikidotEmptyRawSpan,
            ) => saw_owner = true,
            Element::LineBreak => {}
            Element::Delayed(delayed) if delayed.is_discarded_control_boundary() => {}
            _ => return false,
        }
    }
    saw_owner
}

fn wikidot_no_visible_content(elements: &[Element<'_>]) -> bool {
    elements.iter().all(|element| match element {
        Element::Partial(
            PartialElement::WikidotEmptyInlineOwner | PartialElement::WikidotEmptyRawSpan,
        ) => true,
        Element::Text(text) => text.trim().is_empty(),
        Element::LineBreak => true,
        Element::Delayed(delayed) => delayed.is_discarded_control_boundary(),
        _ => false,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EmptyInlineUnitKind {
    Span,
    Size,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScoredSpanBlockTail {
    FootnoteBlock,
    ContainerBlock,
}

fn wikidot_empty_inline_open(
    element: &Element<'_>,
) -> Option<(EmptyInlineUnitKind, bool)> {
    match element {
        // A span open tag absorbs one following space into its head text,
        // so a trailing space or tab there is the unit's internal space.
        Element::Partial(PartialElement::InlineSpanOpen(_, head, _)) => {
            Some((EmptyInlineUnitKind::Span, head.ends_with([' ', '\t'])))
        }
        Element::Partial(PartialElement::InlineSizeOpen(..)) => {
            Some((EmptyInlineUnitKind::Size, false))
        }
        _ => None,
    }
}

fn wikidot_empty_inline_close(element: &Element<'_>) -> Option<EmptyInlineUnitKind> {
    match element {
        Element::Partial(PartialElement::InlineSpanClose(..)) => {
            Some(EmptyInlineUnitKind::Span)
        }
        Element::Partial(PartialElement::InlineSizeClose(..)) => {
            Some(EmptyInlineUnitKind::Size)
        }
        _ => None,
    }
}

fn wikidot_is_space_text(element: &Element<'_>) -> bool {
    matches!(element, Element::Text(text) if text
        .bytes()
        .all(|b| matches!(b, b' ' | b'\t')))
}

fn wikidot_skip_discarded_delayed(elements: &[Element<'_>], next: &mut usize) {
    while *next < elements.len()
        && matches!(&elements[*next], Element::Delayed(delayed)
            if delayed.is_discarded_control_boundary())
    {
        *next += 1;
    }
}

/// Consumes one empty-inline unit starting at `idx`: an owner partial, an
/// empty raw, or a span/size scope whose body is itself only empty-inline
/// units and spaces. Nested pairs count as one unit (refcorr351 h07).
/// Returns the index just past the unit and whether a space sits inside it.
fn wikidot_empty_inline_unit(
    elements: &[Element<'_>],
    idx: usize,
) -> Option<(usize, bool)> {
    match &elements[idx] {
        Element::Partial(
            PartialElement::WikidotEmptyInlineOwner | PartialElement::WikidotEmptyRawSpan,
        ) => Some((idx + 1, false)),
        Element::Raw(text) | Element::AngleRaw(text) if text.trim().is_empty() => {
            Some((idx + 1, false))
        }
        element => {
            let (kind, mut internal_ws) = wikidot_empty_inline_open(element)?;
            let mut next = idx + 1;
            loop {
                wikidot_skip_discarded_delayed(elements, &mut next);
                let inner = elements.get(next)?;
                if wikidot_is_space_text(inner) {
                    internal_ws = true;
                    next += 1;
                    continue;
                }
                if wikidot_empty_inline_close(inner) == Some(kind) {
                    return Some((next + 1, internal_ws));
                }
                let (after, _) = wikidot_empty_inline_unit(elements, next)?;
                next = after;
            }
        }
    }
}

fn wikidot_spaced_empty_inline_paragraph(elements: &[Element<'_>]) -> bool {
    let mut units = 0usize;
    let mut saw_space_between = false;
    let mut last_unit_internal_ws = false;
    let mut pending_space = false;
    let mut idx = 0usize;
    while idx < elements.len() {
        let element = &elements[idx];
        match element {
            Element::Delayed(delayed) if delayed.is_discarded_control_boundary() => {
                idx += 1;
            }
            Element::Text(_) if wikidot_is_space_text(element) => {
                if units > 0 {
                    pending_space = true;
                }
                idx += 1;
            }
            _ => {
                let Some((next, internal_ws)) = wikidot_empty_inline_unit(elements, idx)
                else {
                    return false;
                };
                if pending_space {
                    saw_space_between = true;
                }
                pending_space = false;
                units += 1;
                last_unit_internal_ws = internal_ws;
                idx = next;
            }
        }
    }
    // REFCORR351: live allocates a paragraph for two or more empty inlines
    // when a space sits between them or inside the last one (c11, h01).
    units >= 2 && (saw_space_between || last_unit_internal_ws)
}

pub(crate) fn collapsible_has_direct_literal_nested_opener(
    element: &Element<'_>,
) -> bool {
    let Element::Collapsible(collapsible) = element else {
        return false;
    };
    collapsible.elements.iter().any(|element| {
        let Element::Container(container) = element else {
            return false;
        };
        if container.ctype() != ContainerType::Paragraph {
            return false;
        }
        let literal: String = container
            .elements()
            .iter()
            .filter_map(|element| match element {
                Element::Text(text) | Element::Raw(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        literal.contains("[[collapsible")
    })
}

#[derive(Debug, Default)]
pub(crate) struct WikidotAnchorCapture<'t> {
    chrome: Option<Element<'t>>,
    blank: bool,
    equation: bool,
}

impl<'t> WikidotAnchorCapture<'t> {
    pub(crate) fn new(chrome: Option<Element<'t>>, blank: bool, equation: bool) -> Self {
        Self {
            chrome,
            blank,
            equation,
        }
    }
}

#[derive(Debug, Default)]
pub struct ParagraphStack<'t> {
    wikidot: bool,

    current: Vec<Element<'t>>,

    wikidot_keep_chunk_trailing_space: bool,

    pub(super) current_run: CurrentRunLifecycle,

    wikidot_empty_raw_pair_paragraph: bool,

    wikidot_after_empty_raw_prefix: bool,

    paragraph_break_since_element: bool,
    quoted_explicit_list_gap: Option<usize>,
    quoted_explicit_list_breaks_end: Option<usize>,

    pending_aligned_image_separator: Option<usize>,
    suppression_seams: SuppressionSeamState<'t>,
    crossed_collapsible_tail: bool,
    literal_div_run: LiteralDivRunState,
    wikidot_post_list_follower_wrap_armed: bool,
    wikidot_empty_list_break: bool,
    next_element_started_line: bool,
    wikidot_simple_table_boundary: bool,
    wikidot_advanced_table_cell: bool,
    wikidot_reopen_for_footnote: bool,
    wikidot_bare_after_explicit_list: bool,
    wikidot_bare_after_scored_span_block: bool,
    wikidot_bare_after_scored_span_finished_len: usize,
    wikidot_after_empty_heading_finished_len: Option<usize>,
    wikidot_deflist_break_at: Option<usize>,
    wikidot_scored_post_list_break: bool,
    wikidot_scored_list_lead: (u32, u32),
    wikidot_stash_br: StashBrState,
    wikidot_anchor_capture: Option<WikidotAnchorCapture<'t>>,
    explicit_pre: ExplicitPreState,
    wikidot_run_started_at_line_start: bool,
    wikidot_post_empty_list_break: bool,
    wikidot_leading_empty_line_at: Option<usize>,
    /// fr73: a stamped crossed-pair tail is pending at the next explicit
    /// list: keep the lone gap break instead of the L85 pop. Set from the
    /// paragraph driver (which reads the parser signal); consumed by the
    /// next explicit-list push.
    keep_lone_break_before_list: bool,
    next_paragraph_leading_br: NextParagraphLeadingBr,
    wikidot_row_suffix_break: bool,
    wikidot_last_was_scored_div_native_list: bool,
    wikidot_scored_explicit_list_pending: bool,

    finished: Vec<Element<'t>>,

    errors: Vec<ParseError>,
}

impl<'t> ParagraphStack<'t> {
    #[inline]
    pub fn new() -> Self {
        ParagraphStack::default()
    }

    #[inline]
    pub fn new_wikidot() -> Self {
        ParagraphStack {
            wikidot: true,
            ..ParagraphStack::default()
        }
    }

    #[inline]
    pub fn current_empty(&self) -> bool {
        self.current.is_empty() && !self.current_run.has_discarded_control
    }

    #[inline]
    pub(crate) fn mark_wikidot_row_suffix_break(&mut self) {
        if self.wikidot {
            self.wikidot_row_suffix_break = true;
        }
    }

    #[inline]
    pub(crate) fn mark_wikidot_empty_heading_boundary(&mut self) {
        if self.wikidot {
            self.wikidot_after_empty_heading_finished_len = Some(self.finished.len());
        }
    }

    pub(crate) fn wikidot_row_suffix_break_pending(&self) -> bool {
        self.wikidot_row_suffix_break
    }

    /// fr73: arm keeping the lone gap break before the next explicit list
    /// (a stamped crossed-pair tail). Consumed by that list's push; any
    /// other push leaves it armed (only explicit-list batches arm it, and
    /// the next explicit list consumes it).
    pub(crate) fn mark_keep_lone_break_before_list(&mut self) {
        if self.wikidot {
            self.keep_lone_break_before_list = true;
        }
    }

    /// fr73: an explicit list arriving via the paragraph-safe bulk path
    /// (which appends without per-element pushes, so the L85 gate never
    /// sees it). Applies the blank-separated tail drop and consumes any
    /// pending keep: bulk appends never pop, so keeping is automatic.
    pub(crate) fn clear_wikidot_row_suffix_break(&mut self) {
        self.wikidot_row_suffix_break = false;
    }

    pub(crate) fn paragraph_break_separated(&self) -> bool {
        self.paragraph_break_since_element
    }

    fn wikidot_unmatched_flat_div_close(&self) -> bool {
        let last_block = self
            .finished
            .iter()
            .rfind(|element| !matches!(element, Element::Text(_)));
        if !matches!(
            last_block,
            Some(Element::Partial(PartialElement::WikidotBlockClose(
                WikidotBlockCloseKind::Div { scored: false, .. },
            )))
        ) {
            return false;
        }
        let mut balance: i32 = 0;
        let mut unmatched = false;
        for element in &self.finished {
            match element {
                Element::Partial(PartialElement::WikidotBlockOpen(
                    WikidotBlockShell::Div { .. },
                )) => {
                    balance += 1;
                }
                Element::Partial(PartialElement::WikidotBlockClose(
                    WikidotBlockCloseKind::Div { scored: false, .. },
                )) => {
                    balance -= 1;
                    unmatched |= balance < 0;
                }
                _ => {}
            }
        }
        unmatched
    }

    pub(crate) fn wikidot_line_break_follows_block(&self) -> bool {
        if self.wikidot_row_suffix_break
            && self.wikidot
            && self.current_empty()
            && matches!(self.finished.last(), Some(Element::Text(text)) if text.as_ref() == "||")
        {
            return true;
        }
        self.wikidot
            && self.current_empty()
            && (self.crossed_collapsible_tail
                || self
                    .finished
                    .last()
                    .is_some_and(Self::finished_tail_keeps_break))
    }

    fn finished_tail_keeps_break(element: &Element<'_>) -> bool {
        matches!(
            element,
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Div
                        | ContainerType::Note
                        | ContainerType::Blockquote
                        | ContainerType::Align(_)
                )
        ) || matches!(
            element,
            Element::Code(_) | Element::Collapsible { .. } | Element::TabView(_)
        ) || matches!(
            element,
            Element::Partial(
                PartialElement::WikidotBlockClose(
                    WikidotBlockCloseKind::Div {
                        joins_line_rule: false,
                        ..
                    } | WikidotBlockCloseKind::Collapsible { .. }
                        | WikidotBlockCloseKind::CollapsibleCrossedBottom { .. }
                        | WikidotBlockCloseKind::Note { .. }
                        | WikidotBlockCloseKind::Align { .. }
                ) | PartialElement::WikidotBlockOpen(WikidotBlockShell::Div {
                    scored: true,
                    ..
                })
            )
        )
    }

    /// Whether the finished side ends on a block that keeps its following
    /// break, so a lone leading break before a following explicit list is
    /// content (live probes o-top/o-cell-ol) rather than a para-start drop.
    fn finished_ends_with_break_kept_block(&self) -> bool {
        self.wikidot
            && self
                .finished
                .last()
                .is_some_and(Self::finished_tail_keeps_break)
    }

    /// Live's `Deflist` rule (position 46) matches `\n((: ).*\n)` and re-emits the
    /// leading newline before its tokens. When the previous element is a closed
    /// block whose closer leaves a single newline, that re-emitted newline becomes
    /// a `<br>` before the definition list. `Blockquote` is excluded: its closer
    /// emits `"\n\n"` instead, so live has no `<br>` there.
    #[inline]
    pub(crate) fn wikidot_definition_list_break_follows_block(&self) -> bool {
        self.wikidot
            && self.current_empty()
            && self.finished.last().is_some_and(|element| {
                matches!(
                    element,
                    Element::Container(container)
                        if matches!(
                            container.ctype(),
                            ContainerType::Div | ContainerType::Note | ContainerType::Align(_)
                        )
                ) || matches!(
                    element,
                    Element::Code(_) | Element::Collapsible { .. } | Element::TabView(_)
                ) || matches!(
                    element,
                    Element::Partial(PartialElement::WikidotBlockClose(
                        WikidotBlockCloseKind::Div { .. }
                            | WikidotBlockCloseKind::Collapsible { .. }
                            | WikidotBlockCloseKind::CollapsibleCrossedBottom { .. }
                            | WikidotBlockCloseKind::Note { .. }
                            | WikidotBlockCloseKind::Align { .. }
                    ))
                )
            })
    }

    /// Whether the current chunk starts with a line break immediately after a
    /// math block. Live's `Math` rule pads its token with blank lines, but the
    /// `Footnote` rule then deletes all whitespace before a reference, joining
    /// the reference to the math token's own chunk (C1: not wrapped).
    #[inline]
    pub(crate) fn wikidot_line_break_follows_math(&self) -> bool {
        self.wikidot
            && self.current_empty()
            && matches!(self.finished.last(), Some(Element::Math { .. }))
    }

    /// Live's `Math` rule pads its token with blank lines and the `Footnote`
    /// rule then deletes the whitespace before a reference, so the reference
    /// joins the math token's chunk instead of starting a wrapped paragraph.
    /// Its trailing blank line is part of the math chunk's join, so no
    /// paragraph-break separator follows it.
    #[inline]
    pub(crate) fn mark_wikidot_footnote_joined_math_break(&mut self) {
        if self.wikidot {
            self.current_run.unwrapped = true;
            self.current_run.unwrapped_after_block_line = true;
            self.current_run.footnote_joined_math_break = true;
        }
    }

    #[inline]
    pub(crate) fn wikidot_list_break_follows_list(&self) -> bool {
        self.wikidot
            && self.current_empty()
            && matches!(self.finished.last(), Some(Element::LineBreak))
            && self
                .finished
                .iter()
                .rev()
                .nth(1)
                .is_some_and(|element| matches!(element, Element::List { .. }))
    }

    #[inline]
    pub(crate) fn mark_wikidot_empty_list_break(&mut self) {
        if self.wikidot {
            self.wikidot_empty_list_break = true;
        }
    }

    pub(crate) fn mark_wikidot_bare_after_explicit_list(&mut self) {
        if self.wikidot {
            self.wikidot_bare_after_explicit_list = true;
        }
    }

    pub(crate) fn mark_wikidot_deflist_break(&mut self, at: usize) {
        self.wikidot_deflist_break_at = self.wikidot.then_some(at);
    }

    pub(crate) fn wikidot_deflist_break_at(&self) -> Option<usize> {
        self.wikidot_deflist_break_at
    }

    pub(crate) fn wikidot_break_post_list_run(&mut self) {
        self.wikidot_deflist_break_at = None;
        // The blank line the deflist landing manufactures can already sit
        // in `finished` as the list's post-list break element; live
        // consumes it as the run boundary, so it leaves no `<br />`.
        if self.finished.len() >= 2
            && matches!(
                self.finished.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
            && matches!(
                self.finished.get(self.finished.len() - 2),
                Some(Element::List {
                    wikidot_explicit_block: true,
                    ..
                })
            )
        {
            self.finished.pop();
        }
        if self.current.is_empty() {
            self.wikidot_bare_after_explicit_list = false;
            return;
        }
        if !self.wikidot_bare_after_explicit_list && !self.current_run.unwrapped {
            return;
        }
        match self.current.last_mut() {
            Some(Element::LineBreaks(count)) if count.get() > 1 => {
                *count = std::num::NonZero::new(count.get() - 1).unwrap_or(*count);
            }
            Some(Element::LineBreak | Element::LineBreaks(_)) => {
                self.current.pop();
            }
            _ => {}
        }
        self.end_paragraph();
    }

    pub(crate) fn mark_wikidot_scored_post_list_break(&mut self) {
        if self.wikidot {
            self.wikidot_scored_post_list_break = true;
        }
    }

    pub(crate) fn mark_wikidot_scored_explicit_list_pending(&mut self) {
        if self.wikidot {
            self.wikidot_scored_explicit_list_pending = true;
        }
    }

    fn wikidot_last_line_has_pipe(elements: &[Element<'_>]) -> bool {
        let mut slice = elements;
        if let Some((Element::LineBreak, prefix)) = slice.split_last() {
            slice = prefix;
        }
        for element in slice.iter().rev() {
            match element {
                Element::LineBreak | Element::LineBreaks(_) => break,
                Element::Text(text) if text.contains('|') => return true,
                _ => {}
            }
        }
        false
    }

    pub(crate) fn wikidot_current_run_is_plain_prose(&self) -> bool {
        !self.current.is_empty()
            && self.current.iter().any(|element| {
                matches!(element, Element::Text(text) if !text.trim().is_empty())
            })
            && self.current.iter().all(|element| match element {
                Element::Text(text) => {
                    !text.trim_start().starts_with('[')
                        && !text.contains("**")
                        && !text.contains("//")
                        && !text.contains("__")
                        && !text.contains("--")
                        && !text.contains("{{")
                        && !text.contains("^^")
                        && !text.contains(",,")
                        && !text.contains('|')
                }
                Element::LineBreak | Element::LineBreaks(_) => true,
                _ => false,
            })
    }

    /// A run holding only inline-scope opens (span/size/anchor) and
    /// breaks before a scored explicit list is consumed by the list:
    /// live allocates no paragraph for the empty scope lead
    /// (refcorr363 cz30), while the scope itself still applies inside
    /// the list items. Returns true when the run was consumed.
    pub(crate) fn drop_wikidot_scored_empty_scope_lead(&mut self) -> bool {
        if !self.wikidot || self.paragraph_break_since_element {
            return false;
        }
        let mut saw_open = false;
        for element in &self.current {
            match element {
                Element::Partial(
                    PartialElement::InlineSizeOpen(..)
                    | PartialElement::InlineSpanOpen(..)
                    | PartialElement::InlineAnchorOpen(..),
                ) => {
                    saw_open = true;
                }
                Element::Text(text)
                    if text.bytes().all(|b| {
                        matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
                    }) => {}
                Element::LineBreak | Element::LineBreaks(_) => {}
                _ => return false,
            }
        }
        if !saw_open {
            return false;
        }
        self.current.retain(|element| {
            matches!(
                element,
                Element::Partial(
                    PartialElement::InlineSizeOpen(..)
                        | PartialElement::InlineSpanOpen(..)
                        | PartialElement::InlineAnchorOpen(..),
                )
            )
        });
        true
    }

    pub(crate) fn mark_wikidot_scored_explicit_list_lead(&mut self) {
        if !self.wikidot {
            return;
        }
        if !self.paragraph_break_since_element && !self.current.is_empty() {
            if self.current.as_slice() == [Element::LineBreak]
                && matches!(
                    self.finished.last(),
                    Some(Element::Container(container))
                        if container.ctype() == ContainerType::Div
                )
            {
                self.current.pop();
                return;
            }
            if Self::wikidot_elements_are_only_anchor_open(&self.current, false) {
                return;
            }
            if self.current.iter().any(|element| {
                matches!(
                    element,
                    Element::Partial(
                        PartialElement::InlineSpanOpen(..)
                            | PartialElement::InlineSizeOpen(..)
                            | PartialElement::InlineAnchorOpen(..)
                    )
                )
            }) {
                return;
            }
            if !self.current_run.unwrapped {
                self.current_run.unwrapped = true;
                self.wikidot_scored_list_lead = (u32::MAX, 0);
            }
            return;
        }
        if self.paragraph_break_since_element
            && self.current.is_empty()
            && matches!(
                self.finished.last(),
                Some(Element::Container(container))
                    if container.ctype() == ContainerType::Paragraph
                        && !paragraph_is_only_quote_residue(container)
                        && !paragraph_is_only_inline_scope_open(container)
            )
            && let Some(Element::Container(container)) = self.finished.pop()
        {
            let paragraph_index = self.finished.len();
            self.shift_wikidot_div_literal_run_before(paragraph_index);
            let elements: Vec<Element<'t>> = (*container).into();
            self.finished.extend(elements);
        }
    }

    /// Whether the trailing break of the collected body is the break an
    /// all-empty explicit list dissolved to. Quote bodies must not pop
    /// that break away: the live dissolve keeps it as body content.
    #[inline]
    pub(crate) fn wikidot_trailing_empty_list_break(&self) -> bool {
        self.wikidot
            && self.wikidot_post_empty_list_break
            && matches!(self.finished.last(), Some(Element::LineBreak))
    }

    fn wikidot_post_explicit_list_break(&self) -> bool {
        if !self.wikidot || self.finished.len() < 2 {
            return false;
        }
        let len = self.finished.len();
        matches!(self.finished[len - 1], Element::LineBreak)
            && matches!(
                self.finished[len - 2],
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
    }

    fn wikidot_poppable_post_list_break(&self) -> bool {
        self.wikidot_post_explicit_list_break()
            && self.quoted_explicit_list_breaks_end != Some(self.finished.len())
            || (self.wikidot_post_empty_list_break
                && matches!(self.finished.last(), Some(Element::LineBreak)))
    }

    fn wikidot_pop_post_list_break(&mut self) {
        if self.wikidot_poppable_post_list_break() {
            let index = self.finished.len() - 1;
            self.finished.remove(index);
            self.shift_wikidot_div_literal_run_before(index);
        }
        self.wikidot_post_empty_list_break = false;
    }

    /// HMFOL: block followers whose rules report paragraph-safe content yet
    /// live keeps the attached post-list break before (heading, hr, quote;
    /// saved-page probes `muse-probe-hmfol-ul/ol-adj-h1/h2/h6/hr/quote`).
    /// The prose absorb must not pop the pending break for these; the break
    /// then travels the same pending path as the kept `[[`-led followers.
    fn wikidot_post_list_keep_block(element: &Element<'_>) -> bool {
        match element {
            Element::HorizontalRule => true,
            Element::Container(container) => matches!(
                container.ctype(),
                ContainerType::Header(_) | ContainerType::Blockquote
            ),
            _ => false,
        }
    }

    fn wikidot_has_unclosed_outer_div_frame(&self) -> bool {
        if !self.wikidot {
            return false;
        }
        let mut depth = 0usize;
        for element in &self.finished {
            match element {
                Element::Partial(PartialElement::WikidotBlockOpen(
                    WikidotBlockShell::Div {
                        outer_close_eof: false,
                        ..
                    },
                )) => depth += 1,
                Element::Partial(PartialElement::WikidotBlockClose(
                    WikidotBlockCloseKind::Div { .. },
                )) => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        depth > 0
    }

    fn wikidot_normalize_nested_anchor_heading_list(element: &mut Element<'t>) {
        let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        else {
            return;
        };
        for item in items.iter_mut() {
            let ListItem::Elements { elements, .. } = item else {
                continue;
            };
            let has_barrier_heading = elements.iter().any(|el| {
                matches!(
                    el,
                    Element::Container(container)
                        if matches!(container.ctype(), ContainerType::Header(_))
                            && container
                                .attributes()
                                .get()
                                .contains_key(crate::tree::WIKIDOT_HEADING_BARRIER_MARKER)
                )
            });
            if !has_barrier_heading {
                continue;
            }
            let mut i = 0;
            let mut stripped_anchor_breaks = false;
            while i + 3 < elements.len() {
                let matches_pattern = matches!(
                    &elements[i],
                    Element::Partial(PartialElement::InlineAnchorOpen(..))
                ) && elements[i + 1] == Element::LineBreak
                    && elements[i + 2] == Element::LineBreak
                    && matches!(
                        &elements[i + 3],
                        Element::Container(container)
                            if container.ctype() == ContainerType::Paragraph
                                && matches!(
                                    container.elements(),
                                    [Element::Partial(PartialElement::InlineAnchorOpen(..))]
                                )
                    );
                if matches_pattern {
                    elements.drain(i + 1..i + 3);
                    stripped_anchor_breaks = true;
                } else {
                    i += 1;
                }
            }
            if stripped_anchor_breaks
                && let Some(Element::Container(container)) = elements.last_mut()
                && container.ctype() == ContainerType::Paragraph
            {
                let close_count = container
                    .elements()
                    .iter()
                    .filter(|el| {
                        matches!(
                            el,
                            Element::Partial(PartialElement::InlineAnchorClose(_))
                        )
                    })
                    .count();
                let only_closes_and_breaks = container.elements().iter().all(|el| {
                    matches!(
                        el,
                        Element::Partial(PartialElement::InlineAnchorClose(_))
                            | Element::LineBreak
                    )
                });
                if close_count >= 2 && only_closes_and_breaks {
                    container
                        .elements_mut()
                        .retain(|el| !matches!(el, Element::LineBreak));
                }
            }
        }
    }

    fn take_wikidot_scored_div_marker(element: &mut Element<'_>) -> bool {
        match element {
            Element::Container(container) if container.ctype() == ContainerType::Div => {
                container
                    .attributes_mut()
                    .remove(crate::tree::WIKIDOT_SCORED_DIV_MARKER)
                    .is_some()
            }
            Element::Partial(PartialElement::WikidotBlockOpen(
                WikidotBlockShell::Div { scored: true, .. },
            )) => true,
            _ => false,
        }
    }

    fn wikidot_post_list_break_absorber(element: &Element<'_>) -> bool {
        match element {
            // HMFOL: live drops the attached post-list break before math and
            // align (saved-page probes `muse-probe-hmfol-ul/ol-adj-math` and
            // `-adj-align`); every other `[[`-block follower keeps it.
            Element::List { .. }
            | Element::Code(_)
            | Element::Math { .. }
            | Element::TableOfContents { .. } => true,
            Element::Image(image) if image.alignment.is_some() => true,
            Element::Table(table) => table.table_type != TableType::Simple,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Align(_)) =>
            {
                true
            }
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(_))
                    && matches!(
                        container.elements(),
                        [Element::Anchor { elements, .. }]
                            if matches!(
                                elements.as_slice(),
                                [Element::Container(inner)]
                                    if inner.ctype() == ContainerType::HeadingLabel
                            )
                    ) =>
            {
                true
            }
            _ => false,
        }
    }

    fn wikidot_post_list_blank_swallower(element: &Element<'_>) -> bool {
        match element {
            Element::List {
                wikidot_explicit_block: false,
                ..
            }
            | Element::List {
                wikidot_marker_head_spawn: true,
                ..
            }
            | Element::Code(_)
            | Element::Collapsible { .. }
            | Element::HorizontalRule
            | Element::BibliographyBlock { .. }
            | Element::Gallery(_)
            | Element::Math { .. }
            | Element::Embed(_)
            | Element::Iframe { .. }
            | Element::Html { .. }
            | Element::TableOfContents { .. }
            | Element::FootnoteBlock { .. }
            | Element::ClearFloat(_) => true,
            Element::Module(module) => !module.is_inline_host_fragment(),
            Element::Image(image) if image.alignment.is_some() => true,
            Element::Partial(PartialElement::WikidotBlockOpen(
                WikidotBlockShell::Div { .. },
            )) => true,
            Element::Container(container) => matches!(
                container.ctype(),
                ContainerType::Div
                    | ContainerType::Note
                    | ContainerType::Blockquote
                    | ContainerType::Header(_)
            ),
            _ => false,
        }
    }

    pub(crate) fn clear_wikidot_paired_close_break_marks(&mut self) {
        if self.wikidot {
            self.wikidot_bare_after_explicit_list = false;
            self.wikidot_scored_post_list_break = false;
            self.current_run.unwrapped = false;
            self.current_run.trim_unwrapped_trailing_line_break = false;
        }
    }

    pub(crate) fn arm_wikidot_stash_br(&mut self) {
        if self.wikidot {
            self.wikidot_stash_br = StashBrState::Armed;
        }
    }

    pub(crate) fn arm_wikidot_anchor_capture(
        &mut self,
        capture: WikidotAnchorCapture<'t>,
    ) {
        if !self.wikidot {
            return;
        }
        self.wikidot_stash_br = if capture.equation {
            StashBrState::Unarmed
        } else if capture.blank {
            StashBrState::AfterBlank
        } else {
            StashBrState::Armed
        };
        self.wikidot_anchor_capture = Some(capture);
    }

    pub(crate) fn wikidot_anchor_capture_armed(&self) -> bool {
        self.wikidot_anchor_capture.is_some()
    }

    pub(crate) fn wikidot_note_stash_br_blank(&mut self) {
        self.wikidot_stash_br.note_blank();
    }

    pub(crate) fn wikidot_element_contains_unaligned_image(
        element: &Element<'_>,
    ) -> bool {
        match element {
            Element::Image(image) if image.alignment.is_none() => true,
            Element::Delayed(delayed) => delayed.image_alignment() == Some(None),
            Element::Container(container) => container
                .elements()
                .iter()
                .any(Self::wikidot_element_contains_unaligned_image),
            Element::Anchor { elements, .. } => elements
                .iter()
                .any(Self::wikidot_element_contains_unaligned_image),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                elements
                    .iter()
                    .any(Self::wikidot_element_contains_unaligned_image)
            }
            _ => false,
        }
    }

    pub(crate) fn wikidot_current_ends_with_scored_alias(&self) -> bool {
        self.wikidot && Self::wikidot_run_ends_with_scored_alias(&self.current)
    }

    pub(crate) fn wikidot_run_ends_with_scored_alias(elements: &[Element<'_>]) -> bool {
        let mut rest = elements;
        while let Some((last, head)) = rest.split_last() {
            let skip = match last {
                Element::LineBreak | Element::LineBreaks(_) => true,
                Element::Delayed(delayed) => delayed.is_suppression_seam(),
                _ => false,
            };
            if !skip {
                break;
            }
            rest = head;
        }
        let (scored_kind, head) = match rest.split_last() {
            Some((Element::Partial(PartialElement::InlineSpanClose(_)), head)) => {
                (0, head)
            }
            Some((Element::Partial(PartialElement::InlineAnchorClose(_)), head)) => {
                (1, head)
            }
            _ => return false,
        };
        let mut depth = 1usize;
        for element in head.iter().rev() {
            match element {
                Element::Partial(PartialElement::InlineSpanClose(_))
                    if scored_kind == 0 =>
                {
                    depth += 1
                }
                Element::Partial(PartialElement::InlineAnchorClose(_))
                    if scored_kind == 1 =>
                {
                    depth += 1
                }
                Element::Partial(PartialElement::InlineSpanOpen(attributes, ..))
                    if scored_kind == 0 =>
                {
                    depth -= 1;
                    if depth == 0 {
                        return attributes.get().contains_key("data-ftml-score-span");
                    }
                }
                Element::Partial(PartialElement::InlineAnchorOpen(attributes, ..))
                    if scored_kind == 1 =>
                {
                    depth -= 1;
                    if depth == 0 {
                        return attributes.get().contains_key(
                            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                        );
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn wikidot_scored_span_block_tail(&self) -> Option<ScoredSpanBlockTail> {
        let (last, rest) = self.finished.split_last()?;
        let kind = match last {
            Element::FootnoteBlock { .. } => ScoredSpanBlockTail::FootnoteBlock,
            Element::Collapsible { .. } => ScoredSpanBlockTail::ContainerBlock,
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Note | ContainerType::Div
                ) =>
            {
                ScoredSpanBlockTail::ContainerBlock
            }
            _ => return None,
        };
        let (last, _) = rest.split_last()?;
        match last {
            Element::Partial(PartialElement::InlineSpanOpen(attributes, ..)) => {
                attributes
                    .get()
                    .contains_key("data-ftml-score-span")
                    .then_some(kind)
            }
            _ => None,
        }
    }

    fn wikidot_list_items_have_paragraph(items: &[ListItem<'_>]) -> bool {
        items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => elements.iter().any(|el| {
                matches!(
                    el,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                )
            }),
            ListItem::SubList { element, .. } => {
                Self::wikidot_explicit_list_has_paragraph(element)
            }
        })
    }

    fn wikidot_explicit_list_has_paragraph(element: &Element<'_>) -> bool {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                items,
                ..
            } if Self::wikidot_list_items_have_paragraph(items)
        )
    }

    fn wikidot_elements_are_only_anchor_open(
        elements: &[Element<'_>],
        scored: bool,
    ) -> bool {
        let mut saw_open = false;
        for element in elements {
            match element {
                Element::Partial(PartialElement::InlineAnchorOpen(attributes, ..)) => {
                    let is_scored = attributes.get().contains_key(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                    );
                    if is_scored != scored || saw_open {
                        return false;
                    }
                    saw_open = true;
                }
                Element::LineBreak | Element::LineBreaks(_) => {}
                Element::Delayed(delayed) if delayed.is_suppression_seam() => {}
                Element::Text(text) if text.trim().is_empty() => {}
                _ => return false,
            }
        }
        saw_open
    }

    fn wikidot_list_items_have_anchor(items: &[ListItem<'_>]) -> bool {
        items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => elements.iter().any(|el| {
                matches!(
                    el,
                    Element::Anchor { .. }
                        | Element::Partial(
                            PartialElement::InlineAnchorOpen(..)
                                | PartialElement::InlineAnchorClose(_)
                        )
                )
            }),
            ListItem::SubList { element, .. } => {
                Self::wikidot_explicit_list_has_anchor(element)
            }
        })
    }

    fn wikidot_explicit_list_has_anchor(element: &Element<'_>) -> bool {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                items,
                ..
            } if Self::wikidot_list_items_have_anchor(items)
        )
    }

    fn wikidot_slice_has_literal_table_opener(elements: &[Element<'_>]) -> bool {
        let mut text = String::new();
        for el in elements {
            match el {
                Element::Text(t) | Element::Raw(t) => text.push_str(t),
                Element::LineBreak | Element::LineBreaks(_) => text.push('\n'),
                _ => {}
            }
        }
        let lower = text.to_ascii_lowercase();
        if lower.contains("[[table")
            && (lower.contains("[[cell") || lower.contains("[[hcell"))
        {
            return true;
        }
        // REFCORR359: a lead whose first line is a literal table opener
        // is wrapped by live Wikidot's Paragraph rule ahead of a scored
        // list even when the lead holds no cell line (the table never
        // forms, e.g. it has no rows at all).
        lower
            .lines()
            .find(|line| !line.trim().is_empty())
            .is_some_and(|line| {
                let line = line.trim();
                line.starts_with("[[table") && line.ends_with("]]")
            })
    }

    fn wikidot_starts_with_literal_block_open(element: &Element<'_>) -> bool {
        matches!(
            element,
            Element::Text(text) | Element::Raw(text) if text.trim_start().starts_with("[[")
        )
    }

    fn wikidot_maybe_rewrap_scored_list_lead(
        &mut self,
        element: &Element<'_>,
        paragraph_break_separated: bool,
    ) {
        let (start, end) = self.wikidot_scored_list_lead;
        if end == 0 {
            return;
        }
        self.wikidot_scored_list_lead = (0, 0);
        let (start, end) = (start as usize, end as usize);
        // REFCORR359: a list whose items hold a definition list keeps
        // its lead dissolved on live Wikidot (the PHP Paragraph rule
        // never wraps a run holding a deflist), so the rewrap does not
        // apply when the list after the lead dissolves it.
        if !paragraph_break_separated
            && Self::wikidot_starts_with_literal_block_open(element)
            && start < end
            && end <= self.finished.len()
            && Self::wikidot_slice_has_literal_table_opener(&self.finished[start..end])
            && !self.finished.get(end).is_some_and(
                super::explicit_list::explicit_list_element_deflist_dissolves_lead,
            )
        {
            let elements: Vec<Element<'t>> = self.finished.drain(start..end).collect();
            self.finished.insert(
                start,
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    elements,
                    AttributeMap::new(),
                ))),
            );
        }
    }

    fn wikidot_run_is_single_scored_anchor(elements: &[Element<'_>]) -> bool {
        let is_ignorable = |element: &Element<'_>| match element {
            Element::LineBreak | Element::LineBreaks(_) => true,
            Element::Delayed(delayed) => delayed.is_suppression_seam(),
            _ => false,
        };
        let mut rest = elements;
        while let Some((first, tail)) = rest.split_first() {
            if is_ignorable(first) {
                rest = tail;
            } else {
                break;
            }
        }
        while let Some((last, head)) = rest.split_last() {
            if is_ignorable(last) {
                rest = head;
            } else {
                break;
            }
        }
        let (Some(first), Some(last)) = (rest.first(), rest.last()) else {
            return false;
        };
        if rest.len() < 2 {
            return false;
        }
        let Element::Partial(PartialElement::InlineAnchorOpen(attributes, ..)) = first
        else {
            return false;
        };
        if !attributes
            .get()
            .contains_key(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
            || !matches!(last, Element::Partial(PartialElement::InlineAnchorClose(_)))
        {
            return false;
        }
        !rest
            .get(1..rest.len().saturating_sub(1))
            .unwrap_or(&[])
            .iter()
            .any(|element| {
                matches!(
                    element,
                    Element::Anchor { .. }
                        | Element::Partial(
                            PartialElement::InlineAnchorOpen(..)
                                | PartialElement::InlineAnchorClose(_)
                        )
                )
            })
    }

    fn wikidot_element_is_scored_anchor_bare_following_block(
        element: &Element<'_>,
    ) -> bool {
        match element {
            Element::HorizontalRule
            | Element::ClearFloat(_)
            | Element::Code(_)
            | Element::Math { .. }
            | Element::TableOfContents { .. }
            | Element::Collapsible { .. } => true,
            Element::Container(container) => matches!(
                container.ctype(),
                ContainerType::Header(_)
                    | ContainerType::Note
                    | ContainerType::Div
                    | ContainerType::Blockquote
            ),
            _ => false,
        }
    }

    pub(crate) fn wikidot_element_is_scored_alias_open(element: &Element<'_>) -> bool {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(attributes, ..)) => {
                attributes.get().contains_key("data-ftml-score-span")
            }
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, ..)) => {
                attributes.get().contains_key(
                    crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                )
            }
            _ => false,
        }
    }

    fn wikidot_trailing_space_after_scored_alias(&self) -> bool {
        let mut index = self.current.len();
        let mut saw_space = false;
        while index > 0 {
            index -= 1;
            match &self.current[index] {
                Element::Text(text) if text == " " => saw_space = true,
                Element::Delayed(delayed) if delayed.is_suppression_seam() => {}
                _ => {
                    if !saw_space {
                        return false;
                    }
                    if Self::wikidot_run_ends_with_scored_alias(&self.current[..=index]) {
                        return true;
                    }
                    return Self::wikidot_unmatched_close_has_scored_open_in_finished(
                        &self.current[..=index],
                        &self.finished,
                    );
                }
            }
        }
        false
    }

    fn wikidot_unmatched_close_has_scored_open_in_finished(
        current: &[Element<'_>],
        finished: &[Element<'_>],
    ) -> bool {
        let mut rest = current;
        while let Some((last, head)) = rest.split_last() {
            let skip = match last {
                Element::LineBreak | Element::LineBreaks(_) => true,
                Element::Delayed(delayed) => delayed.is_suppression_seam(),
                _ => false,
            };
            if !skip {
                break;
            }
            rest = head;
        }
        let (scored_kind, head) = match rest.split_last() {
            Some((Element::Partial(PartialElement::InlineSpanClose(_)), head)) => {
                (0u8, head)
            }
            Some((Element::Partial(PartialElement::InlineAnchorClose(_)), head)) => {
                (1u8, head)
            }
            _ => return false,
        };
        let mut depth = 1usize;
        for element in head.iter().rev() {
            match element {
                Element::Partial(PartialElement::InlineSpanClose(_))
                    if scored_kind == 0 =>
                {
                    depth += 1;
                }
                Element::Partial(PartialElement::InlineAnchorClose(_))
                    if scored_kind == 1 =>
                {
                    depth += 1;
                }
                Element::Partial(PartialElement::InlineSpanOpen(..))
                    if scored_kind == 0 =>
                {
                    depth -= 1;
                    if depth == 0 {
                        return false;
                    }
                }
                Element::Partial(PartialElement::InlineAnchorOpen(..))
                    if scored_kind == 1 =>
                {
                    depth -= 1;
                    if depth == 0 {
                        return false;
                    }
                }
                _ => {}
            }
        }
        fn find_scored_open_in_elements(
            elements: &[Element<'_>],
            scored_kind: u8,
            depth: &mut usize,
        ) -> Option<bool> {
            for element in elements.iter().rev() {
                match element {
                    Element::Partial(PartialElement::InlineSpanClose(_))
                        if scored_kind == 0 =>
                    {
                        *depth += 1;
                    }
                    Element::Partial(PartialElement::InlineAnchorClose(_))
                        if scored_kind == 1 =>
                    {
                        *depth += 1;
                    }
                    Element::Partial(PartialElement::InlineSpanOpen(attributes, ..))
                        if scored_kind == 0 =>
                    {
                        debug_assert!(*depth > 0);
                        *depth -= 1;
                        if *depth == 0 {
                            return Some(
                                attributes.get().contains_key("data-ftml-score-span"),
                            );
                        }
                    }
                    Element::Partial(PartialElement::InlineAnchorOpen(
                        attributes,
                        ..,
                    )) if scored_kind == 1 => {
                        debug_assert!(*depth > 0);
                        *depth -= 1;
                        if *depth == 0 {
                            return Some(attributes.get().contains_key(
                                crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                            ));
                        }
                    }
                    Element::Container(container) => {
                        if let Some(found) = find_scored_open_in_elements(
                            container.elements(),
                            scored_kind,
                            depth,
                        ) {
                            return Some(found);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        find_scored_open_in_elements(finished, scored_kind, &mut depth).unwrap_or(false)
    }

    fn wikidot_element_is_content(element: &Element<'_>) -> bool {
        match element {
            Element::Delayed(_) => false,
            Element::LineBreak | Element::LineBreaks(_) => false,
            Element::Text(text) | Element::Raw(text) => {
                text.chars().any(|character| !character.is_whitespace())
            }
            _ => true,
        }
    }

    fn wikidot_element_has_run_content(element: &Element<'_>) -> bool {
        match element {
            Element::LineBreak | Element::LineBreaks(_) | Element::Delayed(_) => false,
            Element::Text(text) | Element::Raw(text) => {
                !text.chars().all(|character| character.is_whitespace())
            }
            _ => true,
        }
    }

    fn wikidot_current_has_run_content(&self) -> bool {
        self.current
            .iter()
            .any(Self::wikidot_element_has_run_content)
    }

    fn wikidot_container_ends_with_native_list(element: &Element<'_>) -> bool {
        let Element::Container(container) = element else {
            return false;
        };
        if container.ctype() != ContainerType::Div {
            return false;
        }
        matches!(
            container.elements().last(),
            Some(Element::List {
                wikidot_explicit_block: false,
                ..
            })
        )
    }

    fn wikidot_handle_post_list_block_follower(
        &mut self,
        element: &mut Element<'_>,
        attached: bool,
    ) {
        let is_scored_div = Self::take_wikidot_scored_div_marker(element);
        if self.wikidot {
            self.wikidot_last_was_scored_div_native_list =
                is_scored_div && Self::wikidot_container_ends_with_native_list(element);
        }
        if !self.wikidot
            || (!self.wikidot_bare_after_explicit_list
                && !self.explicit_pre.candidate
                && !self.wikidot_scored_post_list_break)
        {
            return;
        }
        if self.wikidot_poppable_post_list_break()
            && (attached
                && (self.wikidot_scored_post_list_break
                    || Self::wikidot_post_list_break_absorber(element))
                || !attached && Self::wikidot_post_list_blank_swallower(element))
        {
            self.wikidot_pop_post_list_break();
        }
        if self.explicit_pre.candidate
            && Self::wikidot_explicit_pre_dissolver(element, attached)
        {
            self.wikidot_dissolve_explicit_pre_candidate(true);
        }
        self.wikidot_clear_post_explicit_list_state();
    }

    #[inline]
    pub(crate) fn wikidot_inline_residual_follows_collapsible(&self) -> bool {
        self.wikidot
            && self.current_empty()
            && self.current_run.unwrapped_after_block_line
            && matches!(self.finished.last(), Some(Element::Collapsible { .. }))
    }

    #[inline]
    pub(crate) fn set_wikidot_toc_next_paragraph_leads_with_br(&mut self, value: bool) {
        self.next_paragraph_leading_br.toc = value;
    }

    #[inline]
    pub(crate) fn set_wikidot_quote_boundary_next_paragraph_leads_with_br(
        &mut self,
        value: bool,
    ) {
        self.next_paragraph_leading_br.quote_boundary = value;
    }

    #[inline]
    pub(crate) fn record_next_element_line_start(&mut self, start_of_line: bool) {
        self.next_element_started_line = start_of_line;
    }

    #[cfg(test)]
    pub fn current_capacity(&self) -> usize {
        self.current.capacity()
    }

    #[inline]
    pub fn mark_current_unwrapped(&mut self) {
        if !self.current.is_empty() {
            self.current_run.unwrapped = true;
        }
    }

    pub(crate) fn unwrap_after_scored_span_close(&mut self) -> bool {
        let closes_after_block = matches!(
            self.current.as_slice(),
            [Element::Partial(PartialElement::InlineSpanClose(_))]
        ) && self
            .finished
            .last()
            .is_some_and(Self::wikidot_element_is_scored_anchor_bare_following_block)
            && Self::wikidot_unmatched_close_has_scored_open_in_finished(
                &self.current,
                &self.finished,
            );
        if closes_after_block {
            self.mark_current_unwrapped();
        }
        closes_after_block
    }

    pub(crate) fn end_wikidot_colon_line_before_closer(&mut self) {
        let after_text = !self.current.is_empty();
        if after_text {
            self.pop_line_break();
        }
        if after_text
            || matches!(
                self.finished.last(),
                Some(Element::Container(container)) if container.ctype() == ContainerType::Div
            )
        {
            self.current
                .push(Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap()));
        }
        self.end_wikidot_colon_line_vanished();
    }

    pub(crate) fn end_wikidot_colon_line_vanished(&mut self) {
        self.literal_div_run.clear_line();
        self.mark_current_unwrapped();
        self.end_paragraph();
    }

    #[inline]
    pub fn mark_wikidot_terminal_backslash(&mut self) {
        if self.wikidot && !self.current.is_empty() && !self.current_run.unwrapped {
            let only_whitespace_and_break =
                self.current.iter().all(|element| match element {
                    Element::LineBreak => true,
                    Element::Text(text) => {
                        text.chars().all(|ch| ch.is_ascii_whitespace())
                    }
                    _ => false,
                });
            if only_whitespace_and_break {
                self.current
                    .retain(|element| *element == Element::LineBreak);
                self.current_run.unwrapped = true;
                return;
            }
            let separator = if self.finished.is_empty() {
                "\n\n"
            } else {
                "\n"
            };
            self.current.insert(0, text!(separator));
            self.current_run.unwrapped = true;
        }
    }

    #[inline]
    pub fn mark_wikidot_continued_block_boundary(&mut self) {
        if self.wikidot && !self.current.is_empty() {
            self.current.push(text!("\n"));
            self.current_run.unwrapped = true;
        }
    }

    #[inline]
    pub(crate) fn mark_wikidot_vanished_div_boundary(&mut self) {
        if self.wikidot && !self.current.is_empty() {
            self.current_run.unwrapped = true;
        }
    }

    /// Whether the current run's text contains a span opener (`{{`)
    /// that no span closer in the run has closed yet: a block element
    /// consumed at this point sits inside span source text, and live
    /// keeps such an element in the line's inline flow instead of
    /// giving it paragraph separators (probe
    /// muse-probe-exhibit-d2-t10-nested-real).
    pub(crate) fn wikidot_current_run_in_span_source(&self) -> bool {
        if !self.wikidot {
            return false;
        }
        let mut depth: i32 = 0;
        for element in &self.current {
            let Some(text) = (match element {
                Element::Text(text) | Element::Raw(text) => Some(text.as_ref()),
                _ => None,
            }) else {
                continue;
            };
            let bytes = text.as_bytes();
            let mut i = 0;
            while i + 1 < bytes.len() {
                if &bytes[i..i + 2] == b"{{" {
                    depth += 1;
                    i += 2;
                } else if &bytes[i..i + 2] == b"}}" {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        }
        depth > 0
    }

    #[inline]
    pub(crate) fn mark_wikidot_vanished_div_residual(&mut self) {
        if self.wikidot {
            self.current_run.unwrapped = true;
            self.current_run.unwrapped_after_block_line = true;
        }
    }

    #[inline]
    pub(crate) fn mark_next_unwrapped(&mut self) {
        self.current_run.unwrapped = true;
    }

    #[inline]
    pub(crate) fn mark_next_unwrapped_after_block(&mut self) {
        if self.wikidot
            && self.current.is_empty()
            && matches!(
                self.finished.last(),
                Some(Element::Partial(PartialElement::WikidotBlockClose(
                    WikidotBlockCloseKind::Align {
                        crossed_blockquote: true,
                        ..
                    }
                )))
            )
        {
            return;
        }
        self.current_run.unwrapped = true;
        self.current_run.unwrapped_after_block_line = true;
    }

    pub(crate) fn clear_wikidot_empty_line(&mut self) {
        self.wikidot_leading_empty_line_at = None;
    }

    pub(crate) fn begin_quoted_explicit_list_gap(&mut self) -> bool {
        let begins = self.wikidot
            && self.quoted_explicit_list_gap.is_none()
            && self.current.is_empty()
            && !self.paragraph_break_since_element
            && self.wikidot_finished_ends_with_explicit_list();
        if begins {
            self.quoted_explicit_list_gap = Some(0);
        }
        begins
    }

    pub(crate) fn extend_quoted_explicit_list_gap(&mut self, single_space: bool) -> bool {
        let Some(rows) = self.quoted_explicit_list_gap.as_mut() else {
            return false;
        };
        if single_space && *rows > 0 {
            let breaks = *rows - 1;
            self.quoted_explicit_list_gap = None;
            self.push_quoted_explicit_list_breaks(breaks);
            self.wikidot_clear_post_explicit_list_state();
            self.current_run.unwrapped = false;
            return false;
        }
        *rows += 1;
        true
    }

    fn end_quoted_explicit_list_gap(&mut self, follower: &Element<'_>) {
        let Some(rows) = self.quoted_explicit_list_gap.take() else {
            return;
        };
        let (keeps_attached_break, absorbs_break) = match follower {
            Element::Container(container) => match container.ctype() {
                ContainerType::Div => {
                    let scored = container
                        .attributes()
                        .get()
                        .contains_key(crate::tree::WIKIDOT_SCORED_DIV_MARKER);
                    (!scored, true)
                }
                ContainerType::Note | ContainerType::Header(_) => (true, true),
                _ => (false, false),
            },
            Element::Collapsible { .. } | Element::HorizontalRule => (true, true),
            Element::List {
                wikidot_explicit_block: false,
                ..
            }
            | Element::TableOfContents { .. }
            | Element::Partial(PartialElement::WikidotBlockClose(_)) => (false, true),
            Element::Table(table) => (false, table.table_type != TableType::Simple),
            Element::Image(image) => (false, image.alignment.is_some()),
            _ => (false, false),
        };
        let breaks = match rows {
            0 => usize::from(keeps_attached_break),
            _ => rows - usize::from(absorbs_break),
        };
        self.push_quoted_explicit_list_breaks(breaks);
    }

    fn push_quoted_explicit_list_breaks(&mut self, breaks: usize) {
        if breaks > 0 {
            self.finished
                .extend(std::iter::repeat_n(Element::LineBreak, breaks));
            self.quoted_explicit_list_breaks_end = Some(self.finished.len());
            self.current_run.unwrapped = true;
        }
    }

    pub(crate) fn push_wikidot_empty_line(&mut self) {
        let first_line = Some(self.finished.len());
        if self.current_run.unwrapped || self.wikidot_leading_empty_line_at == first_line
        {
            self.current.push(Element::LineBreak);
        } else {
            self.wikidot_leading_empty_line_at = first_line;
        }
    }

    #[inline]
    pub(crate) fn mark_paragraph_break_separated(&mut self) {
        self.paragraph_break_since_element = true;
    }

    pub(crate) fn mark_crossed_collapsible_tail(&mut self) {
        if self.wikidot {
            self.crossed_collapsible_tail = true;
        }
    }

    pub(crate) fn clear_crossed_collapsible_tail(&mut self) {
        self.crossed_collapsible_tail = false;
    }

    #[inline]
    pub(crate) fn mark_wikidot_same_line_div_residual(&mut self) {
        if self.wikidot {
            self.current.push(text!("\n"));
            self.current_run.unwrapped = true;
            self.current_run.unwrapped_after_block_line = true;
        }
    }

    /// Live Wikidot leaves text on the note closer's line as a bare
    /// continuation, exactly like a div closer's same-line residual.
    #[inline]
    pub(crate) fn mark_wikidot_same_line_note_residual(&mut self) {
        self.mark_wikidot_same_line_div_residual();
    }

    #[inline]
    pub(crate) fn mark_wikidot_same_line_code_residual(&mut self) {
        if self.wikidot {
            self.current.push(text!("\n"));
            self.current_run.unwrapped = true;
            self.current_run.unwrapped_after_block_line = true;
        }
    }

    pub(crate) fn mark_wikidot_same_line_embed_residual(&mut self) {
        if self.wikidot {
            self.current.push(text!("\n"));
            self.current_run.unwrapped = true;
            self.current_run.unwrapped_after_block_line = true;
            self.current_run.embed_error_residual = true;
        }
    }

    #[inline]
    pub(crate) fn mark_wikidot_literal_div_line(&mut self) {
        if self.wikidot && !self.current_run.literal_iftags_line {
            let continues_raw_text = matches!(
                self.finished.last(),
                Some(Element::Text(_) | Element::Raw(_))
            );
            if !continues_raw_text
                && !self.finished.is_empty()
                && !self.current.is_empty()
            {
                self.current.insert(0, text!("\n"));
            }
            self.current_run.unwrapped = true;
            self.literal_div_run.mark_line();
        }
    }

    #[inline]
    pub(crate) fn record_next_element_joined(&mut self, joined: bool) {
        self.literal_div_run.next_joined = joined;
    }

    #[inline]
    pub(crate) fn enable_wikidot_div_literal_run_wrap(&mut self) {
        self.literal_div_run.enable_wrap();
    }

    /// Body parsers own their own paragraph splitting: live keeps the
    /// paragraph around text that precedes an explicit list inside a block
    /// body (`<div><p>A<br></p><ul>`), so the top-level pre-list dissolve
    /// must not run there.
    #[inline]
    pub(crate) fn suppress_wikidot_explicit_pre_dissolve(&mut self) {
        self.explicit_pre.suppress();
    }

    #[inline]
    pub(crate) fn clear_wikidot_explicit_pre_suppression(&mut self) {
        self.explicit_pre.clear_suppression();
    }

    /// Marks this gather as the page-root gather: only there does live
    /// dissolve a plain prose lead before a plain explicit list at
    /// stream end (see `ExplicitPreState::page_root`).
    #[inline]
    pub(crate) fn mark_wikidot_page_root(&mut self) {
        self.explicit_pre.page_root = true;
    }

    #[inline]
    pub(crate) fn note_wikidot_div_literal_push(&mut self) {
        self.literal_div_run.note_pending();
    }

    #[inline]
    pub(crate) fn set_wikidot_post_list_follower_wrap_armed(&mut self, armed: bool) {
        if self.wikidot {
            self.wikidot_post_list_follower_wrap_armed = armed;
        }
    }

    fn register_wikidot_div_literal_range(&mut self, start: usize, end: usize) {
        if !self.literal_div_run.wrap_enabled || start >= end {
            return;
        }
        if let Some((_, run_end)) = &mut self.literal_div_run.range {
            let previous = *run_end - 1;
            *run_end = end;
            if let Some(Element::Text(text)) = self.finished.get_mut(previous)
                && text.ends_with('\n')
            {
                let kept = text.len() - 1;
                *text = Cow::Owned(text[..kept].to_owned());
            }
            if let Some(Element::Text(text)) = self.finished.get_mut(start)
                && text.starts_with('\n')
            {
                *text = Cow::Owned(text[1..].to_owned());
            }
        } else {
            let bare = start > 0
                && (matches!(
                    self.finished.get(start - 1),
                    Some(Element::Container(container))
                        if container.ctype() == ContainerType::Div
                ) || (self.wikidot_finished_before_is_explicit_list(start)
                    && !self.wikidot_post_list_follower_wrap_armed));
            self.literal_div_run.range = Some((start, end));
            self.literal_div_run.bare = bare;
        }
    }

    fn close_wikidot_div_literal_run(&mut self, followed_by_div: bool) {
        let closes_div = || {
            let mut tail: Vec<&str> = self
                .finished
                .iter()
                .rev()
                .map_while(|element| match element {
                    Element::Text(text) => Some(text.as_ref()),
                    _ => None,
                })
                .collect();
            tail.reverse();
            ends_with_div_closer(&tail.concat())
        };
        let joined_to_div =
            followed_by_div && (self.literal_div_run.next_joined || closes_div());
        let Some((start, end)) = self
            .literal_div_run
            .take_closable_range(joined_to_div, self.finished.len())
        else {
            return;
        };
        let mut elements: Vec<Element<'t>> = self.finished.drain(start..end).collect();
        elements.retain(
            |element| !matches!(element, Element::Text(text) if text.as_ref() == "\n"),
        );
        if let Some(Element::Text(text)) = elements.first_mut()
            && text.starts_with('\n')
        {
            *text = Cow::Owned(text[1..].to_owned());
        }
        if elements.is_empty() {
            return;
        }
        if self.wikidot
            && self.next_paragraph_leading_br.take_quote_boundary()
            && !matches!(elements.first(), Some(Element::LineBreak))
        {
            elements.insert(0, Element::LineBreak);
        }
        let paragraph = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )));
        self.finished.insert(start, paragraph);
    }

    fn wikidot_finished_before_is_explicit_list(&self, start: usize) -> bool {
        let mut index = start;
        while index > 0 {
            index -= 1;
            match &self.finished[index] {
                Element::LineBreak | Element::LineBreaks(_) => {}
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                } => return true,
                _ => return false,
            }
        }
        false
    }

    fn shift_wikidot_div_literal_run_before(&mut self, removed: usize) {
        self.literal_div_run.shift_before(removed);
    }

    #[inline]
    pub(crate) fn mark_wikidot_literal_iftags_line(&mut self) {
        if self.wikidot {
            self.current_run.literal_iftags_line = true;
        }
    }

    pub(crate) fn mark_wikidot_simple_table_boundary(&mut self) {
        if self.wikidot {
            self.wikidot_simple_table_boundary = true;
        }
    }

    pub(crate) fn mark_wikidot_advanced_table_cell(&mut self) {
        if self.wikidot {
            self.wikidot_advanced_table_cell = true;
        }
    }

    pub(crate) fn merge_wikidot_adjacent_simple_tables(&mut self) {
        if !self.wikidot || self.wikidot_simple_table_boundary {
            self.wikidot_simple_table_boundary = false;
            return;
        }

        let mut current = match self.finished.pop() {
            Some(Element::Table(table)) => table,
            Some(other) => {
                self.finished.push(other);
                return;
            }
            None => return,
        };

        if let Some(Element::Table(previous)) = self.finished.last_mut()
            && previous.table_type == TableType::Simple
            && current.table_type == TableType::Simple
        {
            previous.rows.append(&mut current.rows);
        } else {
            self.finished.push(Element::Table(current));
        }
    }

    #[inline]
    pub fn mark_wikidot_tabview_boundary(&mut self) {
        if !self.wikidot || self.current.is_empty() {
            return;
        }
        self.trim_trailing_ascii_space();
        if !matches!(self.current.last(), Some(Element::LineBreak)) {
            self.current.push(Element::LineBreak);
        }
        if !Self::wikidot_current_is_bibcite_only(&self.current) {
            self.current_run.unwrapped = true;
        }
    }

    fn wikidot_current_is_bibcite_only(elements: &[Element<'_>]) -> bool {
        let mut saw_bibcite = false;
        for element in elements {
            match element {
                Element::BibliographyCite { .. } => saw_bibcite = true,
                Element::LineBreak | Element::LineBreaks(_) => {}
                Element::Text(text) if text.trim().is_empty() => {}
                Element::Delayed(delayed) if delayed.is_suppression_seam() => {}
                _ => return false,
            }
        }
        saw_bibcite
    }

    #[inline]
    pub(crate) fn mark_wikidot_empty_raw_pair_paragraph(&mut self) {
        if self.wikidot {
            self.wikidot_empty_raw_pair_paragraph = true;
        }
    }

    pub(crate) fn note_wikidot_empty_raw_prefix_before_break(&mut self) {
        if self.wikidot && wikidot_empty_raw_projection(&self.current) {
            self.wikidot_after_empty_raw_prefix = true;
        }
    }

    #[inline]
    pub(crate) fn mark_wikidot_invisible_line_occupancy(&mut self) {
        if self.wikidot {
            self.current_run.has_discarded_control = true;
        }
    }

    #[inline]
    pub(crate) fn mark_wikidot_complete_raw_line_occupancy(&mut self) {
        self.mark_wikidot_invisible_line_occupancy();
        self.current_run.complete_raw_line_occupied = self.wikidot;
        if self.current_run.unwrapped && self.current_run.unwrapped_after_block_line {
            self.current_run.complete_raw_run_after_block = true;
        }
    }

    #[inline]
    pub(crate) fn wikidot_complete_raw_line_occupied(&self) -> bool {
        self.current_run.complete_raw_line_occupied
    }

    #[inline]
    pub(crate) fn clear_wikidot_complete_raw_line_occupancy(&mut self) {
        self.current_run.complete_raw_line_occupied = false;
    }

    #[inline]
    pub(crate) fn mark_wikidot_demoted_comment_break(&mut self) {
        self.current_run.demoted_comment_break = self.wikidot;
    }

    #[inline]
    pub(crate) fn take_wikidot_demoted_comment_break(&mut self) -> bool {
        mem::take(&mut self.current_run.demoted_comment_break)
    }

    pub(crate) fn mark_wikidot_underscore_break_before_pre_break_line(&mut self) {
        self.current_run.underscore_break_before_pre_break_line = true;
    }

    #[inline]
    pub fn push_element(&mut self, mut element: Element<'t>, paragraph_safe: bool) {
        self.end_quoted_explicit_list_gap(&element);
        let underscore_break_before_pre_break_line =
            mem::take(&mut self.current_run.underscore_break_before_pre_break_line);
        if paragraph_safe
            && matches!(&element, Element::Text(text) if text != " ")
            && !self.suppression_seams.keep_pending_unwrap
            && self.suppression_seams.pending.is_empty()
            && !self.suppression_seams.keep_post_list_break
            && self.wikidot_anchor_capture.is_none()
            && self.wikidot_stash_br == StashBrState::Unarmed
            && !self.wikidot_reopen_for_footnote
            && !self.current_run.suppress_next_line_break
            && !self.literal_div_run.pending
            && self.pending_aligned_image_separator.is_none()
            && self
                .current
                .last()
                .is_some_and(Self::wikidot_element_has_run_content)
        {
            self.paragraph_break_since_element = false;
            self.current.push(element);
            return;
        }
        if self.wikidot
            && self.current.is_empty()
            && matches!(
                element,
                Element::Partial(PartialElement::WikidotBlockClose(
                    WikidotBlockCloseKind::Div { scored: false, .. }
                ))
            )
            && self.wikidot_post_explicit_list_break()
        {
            self.finished.pop();
        }
        let keep_prose_absorb = self.wikidot
            && self.suppression_seams.keep_pending_unwrap
            && Self::wikidot_element_is_content(&element);
        if keep_prose_absorb {
            self.suppression_seams.keep_pending_unwrap = false;
            self.mark_next_unwrapped_after_block();
        }
        if self.wikidot_anchor_capture.is_some() {
            let inline_ready = self
                .wikidot_anchor_capture
                .as_ref()
                .is_some_and(|capture| !capture.equation)
                && matches!(
                    &element,
                    Element::Text(_) | Element::Raw(_) | Element::LineBreak
                );
            if inline_ready {
                if self.wikidot_stash_br.take_needs_leading_break()
                    && self.current.is_empty()
                {
                    self.current.push(Element::LineBreak);
                }
                self.literal_div_run.clear_pending();
                self.current.push(element);
                return;
            }
            let equation = self
                .wikidot_anchor_capture
                .as_ref()
                .is_some_and(|capture| capture.equation);
            let starts_block = if equation {
                !matches!(element, Element::Math { .. })
            } else {
                !paragraph_safe && self.current.is_empty()
            };
            if equation && let Element::Math(math) = &mut element {
                math.wikidot_capture_eq = true;
                self.wikidot_anchor_capture = None;
                self.wikidot_stash_br = StashBrState::Unarmed;
            } else if starts_block {
                let mut capture = self
                    .wikidot_anchor_capture
                    .take()
                    .expect("capture checked armed above");
                let mut item_attributes = AttributeMap::new();
                item_attributes.insert("style", Cow::Borrowed("list-style: none"));
                if let Some(mut chrome) = capture.chrome.take() {
                    if let Element::List {
                        items,
                        wikidot_unclosed,
                        ..
                    } = &mut chrome
                    {
                        items.clear();
                        items.push(ListItem::Elements {
                            elements: Box::new(vec![Element::LineBreak]),
                            attributes: item_attributes.clone(),
                        });
                        *wikidot_unclosed = false;
                    }
                    self.finished.push(chrome);
                } else {
                    self.finished.push(Element::List {
                        ltype: crate::tree::ListType::Bullet,
                        items: Box::new(vec![ListItem::Elements {
                            elements: Box::new(vec![Element::LineBreak]),
                            attributes: item_attributes,
                        }]),
                        attributes: AttributeMap::new(),
                        wikidot_explicit_block: true,
                        wikidot_marker_head_spawn: false,
                        wikidot_unclosed: false,
                    });
                }
                self.wikidot_stash_br = StashBrState::Unarmed;
            }
        }
        // A hidden iftags body is invisible content: live drops the attached
        // post-list break before it, even when the frame's shell path already
        // emitted [list, break] into the finished tail (BRIEF-RMRES fda12,
        // saved-page probes muse-probe-rmres-fda-f7 / fda-f10).
        // A module is the same kind of seam: the reference's module token
        // absorbs the newline in front of it, so the post-list break is
        // dropped before Module and Style (the [[module CSS]] product)
        // elements too (Deepwell E2E overhaul 2026-12-29: [[/ul]] followed
        // by [[module CSS]] rendered </ul><br><div> against the reference's
        // </ul><div>; FTML alone reproduces).
        // An align container whose whole body is one generated placeholder
        // (Deepwell's prepared form of [[module Rate]]) is the same seam
        // once removed: on the reference's own expansion of these pages a
        // hidden iftags documentation block sits between the list and the
        // align container and its suppression seam absorbs the break, while
        // Deepwell's preparation drops that block outright, leaving the
        // placeholder-bearing align container as the first follower. The
        // placeholder body is what identifies the prepared configuration;
        // an authored align container with real content keeps the break,
        // exactly as the reference renders it (Deepwell E2E-85 G2-B).
        let keep_post_list_break = self.suppression_seams.take_keep_post_list_break();
        if self.wikidot
            && (matches!(
                &element,
                Element::Delayed(delayed) if delayed.is_suppression_seam()
            ) || matches!(&element, Element::Style(_))
                || element.is_block_module()
                || matches!(
                    &element,
                    Element::Container(container)
                        if matches!(container.ctype(), ContainerType::Align(_))
                            && wikidot_lone_compat_placeholder_body(container.elements())
                ))
            && self.current.is_empty()
            && matches!(self.finished.last(), Some(Element::LineBreak))
            && matches!(
                self.finished.get(self.finished.len().saturating_sub(2)),
                Some(Element::List { .. })
            )
            && !keep_post_list_break
        {
            self.finished.pop();
        }
        // The separator end_paragraph_at_break_after appends for a bare
        // unwrapped run is the same seam in another form: the run the module
        // terminates (the kind left after a block container, with no <p>
        // wrapper) leaves a Text("\n") at the finished tail, and the
        // reference's module token absorbs that separator too (Deepwell
        // CSS-placeholder theme pages: [[/iftags]]</div> gained a newline
        // once the placeholder left a Style token after such a run). Drop
        // only the separator the pending flag marks as this run's own, so
        // separators before other blocks (a rule, an inner div) and between
        // two bare prose runs stay.
        if self.wikidot
            && (matches!(&element, Element::Style(_)) || element.is_block_module())
            && self.current.is_empty()
            && self.current_run.pending_unwrapped_separator
            && matches!(
                self.finished.last(),
                Some(Element::Text(text)) if text == " " || text == "\n"
            )
        {
            self.finished.pop();
            self.current_run.pending_unwrapped_separator = false;
        }
        // pw65a: the first content element after a stash-formed explicit
        // list (blank line seen) opens its paragraph with live's leading
        // `<br />`; a same-line follower (no blank) attaches bare. Any
        // intervening ParagraphBreak keeps the blank-armed state alive.
        if self.wikidot_stash_br != StashBrState::Unarmed {
            match element {
                Element::Text(_) | Element::Raw(_) => {
                    if self.wikidot_stash_br.take_needs_leading_break()
                        && self.current.is_empty()
                    {
                        self.current.push(Element::LineBreak);
                    }
                }
                Element::Partial(ref partial) => {
                    let blockish = matches!(
                        partial,
                        PartialElement::WikidotBlockOpen(..)
                            | PartialElement::WikidotBlockClose(..)
                            | PartialElement::WikidotFoster(..)
                            | PartialElement::WikidotCollapsibleTail(..)
                            | PartialElement::WikidotCollapsibleHeadingEnd
                            | PartialElement::ListItem(..)
                            | PartialElement::TableRow(..)
                            | PartialElement::TableCell(..)
                            | PartialElement::Tab(..)
                    );
                    if !blockish
                        && self.wikidot_stash_br.take_needs_leading_break()
                        && self.current.is_empty()
                    {
                        self.current.push(Element::LineBreak);
                    }
                    self.wikidot_stash_br = StashBrState::Unarmed;
                }
                Element::Delayed(_) => {}
                _ => {
                    self.wikidot_stash_br = StashBrState::Unarmed;
                }
            }
        }
        // L85: a lone leading break before an explicit list vanishes (live
        // keeps real breaks only with content: R1 keeps, para-start drops).
        // Except: a break after a break-kept block is content, not a para-start
        // (live o-top/o-cell-ol keep it), and stays bare like the cell rule.
        // Except: a stamped crossed-pair tail keeps the gap break (fr73: live
        // renders one bare break before a second list after a pair close).
        if self.wikidot
            && matches!(
                &element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
            && matches!(self.current.last(), Some(Element::LineBreak))
            && self.current.iter().rev().skip(1).all(|element| {
                matches!(
                    element,
                    Element::Delayed(delayed) if delayed.is_suppression_seam()
                )
            })
        {
            if self.keep_lone_break_before_list {
                self.keep_lone_break_before_list = false;
            } else if self.finished_ends_with_break_kept_block() {
                self.current_run.unwrapped = true;
            } else {
                self.current.pop();
            }
        }
        let paragraph_break_separated = self.paragraph_break_since_element;
        if element != Element::LineBreak {
            self.paragraph_break_since_element = false;
        }
        if self.wikidot && matches!(element, Element::Footnote(_))
            && let Some(index) = self.current.iter().rposition(|element| {
                !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
            }) && self.current[index] == Element::LineBreak
            {
                self.current.remove(index);
            }
        if self.wikidot_reopen_for_footnote && matches!(element, Element::Footnote(_)) {
            self.wikidot_reopen_for_footnote = false;
            if !self.current.is_empty() {
                self.suppression_seams.flush_into(&mut self.current);
                self.current.push(element);
                return;
            }
            let reopened = match self.finished.pop() {
                Some(Element::Container(paragraph))
                    if paragraph.ctype() == ContainerType::Paragraph =>
                {
                    self.current = (*paragraph).into();
                    true
                }
                Some(Element::Text(text)) if wikidot_literal_div_line_text(&text) => {
                    self.current_run.unwrapped = false;
                    self.current.push(Element::Text(
                        text.trim_start_matches('\n').to_owned().into(),
                    ));
                    true
                }
                Some(other) => {
                    self.finished.push(other);
                    false
                }
                None => false,
            };
            if reopened {
                self.suppression_seams.flush_into(&mut self.current);
                self.current.push(element);
                return;
            }
        }
        if self.wikidot_reopen_for_footnote
            && (!paragraph_break_separated
                || !matches!(&element, Element::Text(text) if wikidot_literal_div_line_text(text)))
        {
            self.wikidot_reopen_for_footnote = false;
        }

        if element != Element::LineBreak {
            if paragraph_safe || !self.current.is_empty() {
                self.suppression_seams.flush_into(&mut self.current);
            } else {
                self.suppression_seams.flush_into(&mut self.finished);
            }
        }
        if self.current_run.suppress_next_line_break {
            self.current_run.suppress_next_line_break = false;
            if element == Element::LineBreak {
                return;
            }
        }
        if self.literal_div_run.pending
            && !paragraph_break_separated
            && !self.current.is_empty()
            && matches!(element, Element::Text(_))
        {
            self.literal_div_run.clear_pending();
            let mut element = element;
            if let Element::Text(text) = &element
                && text.starts_with('\n')
            {
                if !matches!(self.current.last(), Some(Element::LineBreak)) {
                    self.current.push(Element::LineBreak);
                }
                element = Element::Text(Cow::Owned(text[1..].to_owned()));
            }
            self.current.push(element);
            return;
        }
        let aligned_image = matches!(
            &element,
            Element::Image(image) if image.alignment.is_some()
        ) || matches!(&element, Element::Delayed(delayed) if matches!(delayed.image_alignment(), Some(Some(_))));
        let unaligned_image = matches!(
            &element,
            Element::Image(image) if image.alignment.is_none()
        ) || matches!(&element, Element::Delayed(delayed) if delayed.image_alignment() == Some(None));
        let empty_first_image = matches!(
            &element,
            Element::Image(image)
                if matches!(
                    image.source,
                    crate::tree::ImageSource::FirstAttachment { .. }
                )
                    && image.alignment.is_none()
        );
        if self.pending_aligned_image_separator.is_some()
            && (aligned_image || !paragraph_safe)
        {
            self.remove_pending_aligned_image_separator();
        }
        let wikidot_html_block = self.wikidot && matches!(element, Element::Html { .. });
        let wikidot_section_marker =
            self.wikidot && matches!(&element, Element::ContentSeparator);
        let wikidot_simple_table = self.wikidot
            && matches!(
                &element,
                Element::Table(table) if table.table_type == TableType::Simple
            );
        let wikidot_alignment = self.wikidot
            && (matches!(
                &element,
                Element::Container(container)
                    if matches!(container.ctype(), ContainerType::Align(_))
            ) || matches!(
                &element,
                Element::Partial(PartialElement::WikidotBlockOpen(
                    WikidotBlockShell::Align { .. }
                ))
            ));

        let wikidot_collapsible =
            self.wikidot && matches!(element, Element::Collapsible { .. });

        if wikidot_collapsible
            && !self.current.is_empty()
            && !self.next_element_started_line
        {
            self.current_run.unwrapped = true;
        }
        if wikidot_collapsible
            && self.next_element_started_line
            && !paragraph_break_separated
            && self.current_run.unwrapped
            && matches!(
                self.current.last(),
                Some(Element::Partial(PartialElement::InlineSizeOpen(..)))
            )
        {
            self.current.push(Element::LineBreak);
        }

        if self.wikidot
            && !self.current.is_empty()
            && !self.next_element_started_line
            && matches!(
                element,
                Element::Partial(
                    PartialElement::WikidotBlockOpen(_)
                        | PartialElement::WikidotBlockClose(WikidotBlockCloseKind::Div {
                            scored: true,
                            ..
                        })
                )
            )
        {
            self.current_run.unwrapped = true;
        }

        if wikidot_simple_table
            && self.wikidot_leading_empty_line_at.take() == Some(self.finished.len())
        {
            self.current.insert(0, Element::LineBreak);
        }

        let current_has_visible_content = self.current.iter().any(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        });

        if self.wikidot && matches!(element, Element::DefinitionList(_)) {
            if current_has_visible_content {
                self.trim_trailing_ascii_space();
                self.current.push(Element::LineBreak);
                self.current_run.unwrapped = true;
            } else if !paragraph_break_separated
                && self.wikidot_definition_list_break_follows_block()
            {
                self.current.push(Element::LineBreak);
                self.current_run.unwrapped = true;
            }
        }

        if wikidot_simple_table {
            if current_has_visible_content {
                self.trim_trailing_ascii_space();
                if !matches!(
                    self.current.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    self.current.push(Element::LineBreak);
                }
                self.current_run.unwrapped = true;
            } else if !paragraph_break_separated
                && (matches!(
                    self.finished.last(),
                    Some(Element::Container(container))
                        if matches!(
                            container.ctype(),
                            ContainerType::Div | ContainerType::Note | ContainerType::Align(_)
                        )
                ) || matches!(
                    self.finished.last(),
                    Some(Element::Collapsible { .. } | Element::TabView(_))
                ))
            {
                self.current.push(Element::LineBreak);
                self.current_run.unwrapped = true;
            }
        }

        if wikidot_alignment
            && current_has_visible_content
            && !matches!(self.current.last(), Some(Element::LineBreak))
        {
            self.trim_trailing_ascii_space();
            self.current.push(Element::LineBreak);
        }

        if wikidot_alignment
            && self.current.is_empty()
            && !paragraph_break_separated
            && self.finished.last().is_some_and(|last| {
                matches!(
                    last,
                    Element::Container(container)
                        if matches!(
                            container.ctype(),
                            ContainerType::Div
                                | ContainerType::Align(_)
                                | ContainerType::Note
                        )
                ) || matches!(
                    last,
                    Element::Collapsible { .. } | Element::Code(_) | Element::TabView(_)
                ) || matches!(
                    last,
                    Element::Partial(PartialElement::WikidotBlockClose(
                        WikidotBlockCloseKind::Div { .. }
                            | WikidotBlockCloseKind::Align { .. }
                            | WikidotBlockCloseKind::Note { .. }
                            | WikidotBlockCloseKind::Collapsible { .. }
                            | WikidotBlockCloseKind::CollapsibleCrossedBottom { .. }
                    ))
                )
            })
        {
            self.finished.push(Element::LineBreak);
        }

        if matches!(element, Element::TabView(_)) {
            self.mark_wikidot_tabview_boundary();
        }

        if wikidot_html_block {
            if !(paragraph_safe
                && matches!(self.current.last(), Some(Element::Footnote(_))))
            {
                self.end_paragraph();
            }
            if !self.wikidot_current_has_run_content() {
                if paragraph_break_separated {
                    self.wikidot_handle_post_list_block_follower(&mut element, false);
                } else {
                    self.wikidot_absorb_post_list_break_for_prose(false);
                }
            }
            self.current.push(element);
        } else if aligned_image {
            if self.wikidot && !self.current.is_empty() {
                self.pop_line_break();
            }
            if paragraph_break_separated && self.current.is_empty() {
                self.end_unwrapped_separator_line();
            }
            self.end_paragraph();
            self.wikidot_handle_post_list_block_follower(
                &mut element,
                !paragraph_break_separated,
            );
            self.finished.push(element);
        } else if unaligned_image {
            if self.wikidot
                && !empty_first_image
                && self.finished.is_empty()
                && !self.current.is_empty()
                && !matches!(self.current.first(), Some(Element::Text(text)) if text.starts_with("\n\n"))
            {
                self.current.insert(0, text!("\n\n"));
            }
            if self.current_run.pending_unwrapped_separator
                && matches!(
                    self.finished.last(),
                    Some(Element::Text(text)) if text == " " || self.wikidot && text == "\n"
                )
            {
                self.finished.pop();
            }
            self.current_run.pending_unwrapped_separator = false;
            if !self.wikidot_current_has_run_content() {
                self.wikidot_absorb_post_list_break_for_prose(!paragraph_break_separated);
            }
            self.current.push(element);
            self.current_run.unwrapped = true;
        } else if paragraph_safe {
            if self.wikidot
                && self.wikidot_scored_list_lead.1 != 0
                && Self::wikidot_element_has_run_content(&element)
            {
                self.wikidot_maybe_rewrap_scored_list_lead(
                    &element,
                    paragraph_break_separated,
                );
            }
            if self.wikidot
                && self.current.is_empty()
                && self.next_element_started_line
                && !paragraph_break_separated
                && Self::wikidot_element_has_run_content(&element)
                && self.wikidot_unmatched_flat_div_close()
            {
                self.current.push(Element::LineBreak);
                self.current_run.unwrapped = true;
            }
            if self.wikidot
                && self.current.is_empty()
                && !self.next_element_started_line
                && !paragraph_break_separated
                && matches!(
                    self.finished.last(),
                    Some(Element::Partial(PartialElement::WikidotBlockClose(kind)))
                        if !matches!(kind, WikidotBlockCloseKind::BibliographyCrossed { .. })
                )
            {
                self.mark_next_unwrapped_after_block();
            }
            let mid_line_format_container = !self.next_element_started_line
                && self.wikidot_finished_ends_with_inline_container();
            let chunk_leading_line_start =
                self.current.is_empty() && self.next_element_started_line;
            if self.wikidot
                && matches!(element, Element::Text(ref text) if text == " ")
                && !mid_line_format_container
                && (chunk_leading_line_start
                    || self.current.iter().all(|element| {
                        matches!(
                            element,
                            Element::Delayed(delayed) if delayed.is_suppression_seam()
                        ) || matches!(
                                    element,
                                    Element::Image(image)
                                        if matches!(
                            image.source,
                            crate::tree::ImageSource::FirstAttachment { .. }
                        )
                                )
                    })
                    || self
                        .current
                        .iter()
                        .rev()
                        .find(|element| {
                            !matches!(
                                element,
                                Element::Delayed(delayed)
                                    if delayed.is_discarded_control_boundary()
                            ) && !matches!(
                                            element,
                                            Element::Image(image)
                                                if matches!(
                                image.source,
                                crate::tree::ImageSource::FirstAttachment { .. }
                            )
                                        )
                        })
                        .is_some_and(|element| {
                            matches!(element, Element::LineBreak)
                                || matches!(element, Element::Text(text) if text == " ")
                        })
                    || (self.current_run.embed_error_residual && self.current.len() == 1))
            {
                return;
            }
            if element == Element::LineBreak
                && !(self.wikidot && self.wikidot_trailing_space_after_scored_alias())
            {
                self.trim_trailing_ascii_space();
            }
            if Self::wikidot_element_has_run_content(&element)
                && !self.wikidot_current_has_run_content()
                && !Self::wikidot_post_list_keep_block(&element)
                && !keep_prose_absorb
                && !(self.wikidot_has_unclosed_outer_div_frame()
                    && matches!(&element, Element::Text(text) if text.starts_with("[[/")))
            {
                self.wikidot_run_started_at_line_start = self.next_element_started_line;
                self.wikidot_absorb_post_list_break_for_prose(!paragraph_break_separated);
            }
            if self.wikidot && Self::wikidot_element_contains_unaligned_image(&element) {
                self.current_run.unwrapped = true;
            }
            // A CSS module leaves only a style element. Live keeps a footnote
            // glued to that module bare, and wraps a following word.
            if self.wikidot
                && self.current.is_empty()
                && matches!(element, Element::Footnote(_))
                && self.finished.last().is_some_and(|last| {
                    matches!(last, Element::Style(_)) || last.is_block_module()
                })
            {
                self.mark_next_unwrapped_after_block();
            }
            // REFCORR322 (#940) + REFCORR321 (#938): a scored `[[a_]]` starting
            // a run after `----`, `~~~~`, a heading, or a blockquote stays bare
            // even inside scoped containers and table cells.
            let after_empty_heading = self.wikidot_after_empty_heading_finished_len
                == Some(self.finished.len());
            if self.wikidot
                && !self.current_run.unwrapped
                && !self.wikidot_current_has_run_content()
                && Self::wikidot_element_is_scored_alias_open(&element)
                && (after_empty_heading
                    || self.finished.last().is_some_and(|last| {
                        matches!(last, Element::HorizontalRule | Element::ClearFloat(_))
                            || matches!(
                                last,
                                Element::Container(container)
                                    if matches!(
                                        container.ctype(),
                                        ContainerType::Header(_)
                                            | ContainerType::Blockquote
                                    )
                            )
                    }))
            {
                self.current_run.unwrapped = true;
                self.current_run.complete_raw_run_after_block = true;
                if after_empty_heading
                    && let Element::Partial(
                        PartialElement::InlineSpanOpen(attributes, ..)
                        | PartialElement::InlineAnchorOpen(attributes, ..),
                    ) = &mut element
                {
                    attributes.insert(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_BARE_AFTER_BLOCK_ATTRIBUTE,
                        cow!(""),
                    );
                }
            }
            self.current.push(element);
        } else {
            // An inline format that literalises around the explicit list it
            // crossed renders as the literal marker bytes, not a block: live
            // keeps the runs around it in the same bare chunk (the
            // `[[hidden]]` head and tail render as bare text), so the
            // paragraph the prose started is neither closed before the
            // literal bytes nor reopened after them
            // (muse-probe-d832t-d832-full).
            if self.wikidot
                && crate::parsing::inline_scope::literalises_around_explicit_list(
                    &element,
                )
            {
                self.current.push(element);
                self.current_run.unwrapped = true;
                return;
            }
            if self.current.is_empty() {
                self.next_paragraph_leading_br.toc = false;
            }
            if self.wikidot {
                if matches!(
                    &element,
                    Element::Math(math) if math.wikidot_closer_line_br_prefix
                ) {
                    self.next_paragraph_leading_br.math = true;
                } else if !matches!(&element, Element::Math(_)) {
                    self.next_paragraph_leading_br.math = false;
                }
            }
            let invisible_block_line = self.wikidot && element == Element::LineBreak;
            let escaped_note_prefix = self.wikidot_note_follows_escaped_prefix(&element);
            let nested_literal_collapsible =
                self.wikidot && collapsible_has_direct_literal_nested_opener(&element);
            let literal_table_before_explicit_list =
                self.wikidot_literal_table_opener_before_synthetic_list(&element);
            let literal_table_block_boundary = self.current_run.unwrapped
                && self.wikidot_current_line_is_literal_advanced_table_opener();
            if wikidot_section_marker
                && self.current_run.unwrapped
                && !self.current.is_empty()
                && !matches!(self.current.last(), Some(Element::LineBreak))
            {
                self.current.push(text!("\n"));
            }
            if literal_table_block_boundary {
                self.current.push(text!("\n"));
            }
            if literal_table_before_explicit_list {
                if self.finished.is_empty()
                    && !matches!(
                        self.current.first(),
                        Some(Element::Text(text)) if text.starts_with("\n\n")
                    )
                {
                    self.current.insert(0, text!("\n\n"));
                }
                self.current.push(Element::LineBreak);
                self.current_run.unwrapped = true;
            }
            let empty_list_break = if invisible_block_line {
                if !self.wikidot_empty_list_break {
                    self.pop_line_break();
                }
                mem::take(&mut self.wikidot_empty_list_break)
            } else {
                false
            };
            if escaped_note_prefix {
                self.current_run.unwrapped = true;
            }
            if self.current_run.embed_error_residual && !self.current.is_empty() {
                self.trim_trailing_ascii_space();
                self.current.push(text!("\n"));
            }
            let is_explicit_list = matches!(
                &element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            );
            if is_explicit_list && self.wikidot {
                let len = self.current.len();
                if len >= 2
                    && self.current[len - 1] == Element::LineBreak
                    && self.current[len - 2] == Element::LineBreak
                {
                    self.current.pop();
                }
            }
            if !matches!(element, Element::LineBreak)
                && self.wikidot_scored_list_lead.1 != 0
            {
                self.wikidot_scored_list_lead = (0, 0);
            }
            let is_scored_explicit_list = if is_explicit_list {
                mem::take(&mut self.wikidot_scored_explicit_list_pending)
            } else {
                if !matches!(element, Element::LineBreak) {
                    self.wikidot_scored_explicit_list_pending = false;
                }
                false
            };
            if is_explicit_list
                && self.wikidot_advanced_table_cell
                && !paragraph_break_separated
                && !self.current.is_empty()
            {
                if Self::wikidot_explicit_list_has_paragraph(&element) {
                    self.pop_line_break();
                } else if is_scored_explicit_list
                    && !Self::wikidot_last_line_has_pipe(&self.current)
                {
                    // REFCORR256 #695: a scored explicit list after plain prose
                    // inside a `[[cell]]`/`[[hcell]]` consumes the separating
                    // newline (no `<br />`), while pipe-table lead lines keep it.
                    self.pop_line_break();
                    self.current_run.unwrapped = true;
                } else {
                    if self.next_element_started_line
                        && !matches!(self.current.last(), Some(Element::LineBreak))
                    {
                        self.current.push(Element::LineBreak);
                    }
                    self.current_run.unwrapped = true;
                }
            }
            if is_explicit_list
                && self.wikidot
                && !paragraph_break_separated
                && self.wikidot_last_was_scored_div_native_list
                && self.current.as_slice() == [Element::LineBreak]
            {
                self.current.pop();
            }
            if is_explicit_list
                && self.wikidot
                && !paragraph_break_separated
                && !self.current.is_empty()
                && Self::wikidot_elements_are_only_anchor_open(&self.current, true)
                && !Self::wikidot_explicit_list_has_anchor(&element)
            {
                self.pop_line_break();
                self.current_run.unwrapped = true;
            }
            // d446-neighbors: a div/blockquote in an item leaves the pre-list
            // line bare only when the item starts with it (inner-block pins);
            // a div/blockquote after item text keeps the line wrapped
            // (q9/p2/q4). Table/tabview dissolve in any item position
            // (p6/q2/q3).
            if self.wikidot
                && !self.current.is_empty()
                && ((!self.explicit_pre.suppress_dissolve
                    && Self::wikidot_explicit_list_holds_table_tabview(&element))
                    || (Self::wikidot_explicit_list_starts_with_block(&element)
                        && (Self::wikidot_explicit_list_holds_block(&element)
                            || (matches!(
                                self.current.last(),
                                Some(Element::LineBreak)
                            ) && Self::wikidot_explicit_list_holds_blockquote(
                                &element,
                            )))))
            {
                self.current_run.unwrapped = true;
            }
            // ES79 (e-sub-1): a recovered bare-div literal is
            // paragraph-unsafe, so it goes straight to `finished` while a
            // stash-armed `<br />` sitting alone in `current` would flush
            // as its own paragraph (live merges both into one
            // `<p><br>[[div]]d[[/div]]</p>`). Carry that lone armed break
            // past `end_paragraph` and the follower handling below (which
            // then see the same state as the matching inline-literal
            // followers) and prepend it to the literal run so the run
            // close wraps a single paragraph. Gated on no open run so an
            // in-progress literal run keeps today's behavior.
            let mut element = element;
            let mut carried_stash_break = None;
            if self.literal_div_run.pending
                && self.literal_div_run.range.is_none()
                && matches!(self.current.as_slice(), [Element::LineBreak])
                && matches!(element, Element::Text(_))
            {
                carried_stash_break = self.current.pop();
                if let Element::Text(text) = &mut element
                    && let Some(stripped) = text.strip_prefix('\n')
                {
                    *text = Cow::Owned(stripped.to_owned());
                }
            }
            if matches!(
                &element,
                Element::Container(container)
                    if matches!(
                        container.ctype(),
                        ContainerType::Bold
                            | ContainerType::Italics
                            | ContainerType::Underline
                            | ContainerType::Superscript
                            | ContainerType::Subscript
                            | ContainerType::Strikethrough
                            | ContainerType::Monospace
                    )
            ) {
                self.wikidot_keep_chunk_trailing_space = true;
            }
            if self.wikidot
                && underscore_break_before_pre_break_line
                && !paragraph_break_separated
                && !self.current.is_empty()
                && (matches!(
                    &element,
                    Element::Container(container)
                        if matches!(
                            container.ctype(),
                            ContainerType::Header(_) | ContainerType::Blockquote
                        )
                ) || matches!(
                    &element,
                    Element::HorizontalRule | Element::ContentSeparator
                ))
            {
                if matches!(self.current.last(), Some(Element::LineBreak)) {
                    self.current.push(Element::LineBreak);
                }
                self.current_run.unwrapped =
                    !matches!(&element, Element::ContentSeparator);
                self.current_run.trim_unwrapped_trailing_line_break = false;
            }
            if self.wikidot
                && Self::wikidot_element_is_scored_anchor_bare_following_block(&element)
            {
                if !paragraph_break_separated
                    && !self.current.is_empty()
                    && Self::wikidot_run_is_single_scored_anchor(&self.current)
                {
                    self.pop_line_break();
                    self.current_run.unwrapped = true;
                } else if paragraph_break_separated
                    && self.current.is_empty()
                    && matches!(
                        self.finished.last(),
                        Some(Element::Container(container))
                            if container.ctype() == ContainerType::Paragraph
                                && Self::wikidot_run_is_single_scored_anchor(
                                    container.elements(),
                                )
                    )
                    && let Some(Element::Container(container)) = self.finished.pop()
                {
                    let paragraph_index = self.finished.len();
                    self.shift_wikidot_div_literal_run_before(paragraph_index);
                    let elements: Vec<Element<'t>> = (*container).into();
                    self.finished.extend(elements);
                }
            }
            if !self.current_run.unwrapped
                && Self::trailing_break_collapses_before(&element)
            {
                self.collapse_trailing_line_breaks();
            }
            let scored_list_lead_marked = self.wikidot_scored_list_lead == (u32::MAX, 0);
            let scored_list_lead_start = if is_explicit_list && scored_list_lead_marked {
                Some(self.finished.len())
            } else {
                None
            };
            if matches!(element, Element::Math { .. }) {
                self.wikidot_drop_image_line_separator();
            }
            self.end_paragraph();
            if let Some(start) = scored_list_lead_start {
                let end = self.finished.len();
                self.wikidot_scored_list_lead = if end > start
                    && let (Ok(s), Ok(e)) = (u32::try_from(start), u32::try_from(end))
                {
                    (s, e)
                } else {
                    (0, 0)
                };
            } else if !is_explicit_list && scored_list_lead_marked {
                self.wikidot_scored_list_lead = (0, 0);
            }
            self.wikidot_keep_chunk_trailing_space = false;
            let keep_scored_post_list_break =
                self.wikidot_scored_post_list_break && element == Element::LineBreak;
            if !invisible_block_line {
                if element.paragraph_safe() {
                    self.wikidot_absorb_post_list_break_for_prose(
                        !paragraph_break_separated,
                    );
                } else {
                    self.wikidot_handle_post_list_block_follower(
                        &mut element,
                        !paragraph_break_separated,
                    );
                }
            }
            if keep_scored_post_list_break {
                self.wikidot_scored_post_list_break = true;
            }
            if self.literal_div_run.take_pending() {
                let run_start = self.finished.len();
                if let Some(armed) = carried_stash_break {
                    self.finished.push(armed);
                }
                self.finished.push(element);
                self.register_wikidot_div_literal_range(run_start, self.finished.len());
            } else {
                let followed_by_div = matches!(
                    &element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Div
                );
                self.close_wikidot_div_literal_run(followed_by_div);
                // Consecutive opens of the same all-empty explicit list
                // collapse to a single break on live: the break an earlier
                // dissolve left at the tail absorbs the next dissolve of
                // the same run. A paragraph break starts a new run.
                let duplicate_empty_list_break = invisible_block_line
                    && empty_list_break
                    && !self.explicit_pre.suppress_dissolve
                    && !paragraph_break_separated
                    && self.wikidot_post_empty_list_break;
                if !duplicate_empty_list_break {
                    self.finished.push(element);
                }
            }
            if invisible_block_line {
                if empty_list_break {
                    self.wikidot_post_empty_list_break = true;
                    self.wikidot_bare_after_explicit_list = true;
                    if !self.explicit_pre.suppress_dissolve {
                        let len = self.finished.len();
                        if len >= 2
                            && matches!(
                                self.finished.get(len - 2),
                                Some(Element::Container(container))
                                    if container.ctype() == ContainerType::Paragraph
                            )
                        {
                            self.explicit_pre.arm_dissolved();
                        }
                    }
                } else if self.wikidot_post_explicit_list_break() {
                    self.wikidot_bare_after_explicit_list = true;
                }
            } else if is_explicit_list {
                self.wikidot_note_explicit_pre_candidate(!paragraph_break_separated);
            }
            if is_explicit_list
                && self.wikidot
                && self.wikidot_has_unclosed_outer_div_frame()
                && let Some(list_elem) = self.finished.last_mut()
            {
                Self::wikidot_normalize_nested_anchor_heading_list(list_elem);
            }
            if wikidot_collapsible {
                self.current_run.unwrapped_after_block_line = true;
            }
            if invisible_block_line {
                self.current_run.unwrapped = true;
                self.current_run.trim_unwrapped_trailing_line_break = true;
            } else if nested_literal_collapsible {
                self.current_run.unwrapped = true;
            }
        }
    }

    fn wikidot_explicit_list_holds_block(element: &Element<'_>) -> bool {
        let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        else {
            return false;
        };
        items.iter().any(Self::wikidot_list_item_holds_block)
    }

    fn wikidot_list_holds_nondissolving_block(element: &Element<'_>) -> bool {
        let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        else {
            return false;
        };
        items
            .iter()
            .any(Self::wikidot_list_item_holds_nondissolving_block)
    }

    fn wikidot_list_item_holds_nondissolving_block(item: &ListItem<'_>) -> bool {
        match item {
            ListItem::Elements { elements, .. } => elements
                .iter()
                .any(Self::wikidot_element_holds_nondissolving_block),
            ListItem::SubList { element } => {
                Self::wikidot_element_holds_nondissolving_block(element)
            }
        }
    }

    fn wikidot_element_holds_nondissolving_block(element: &Element<'_>) -> bool {
        match element {
            Element::Container(container) => {
                matches!(
                    container.ctype(),
                    ContainerType::Div
                        | ContainerType::Note
                        | ContainerType::Blockquote
                        | ContainerType::Header(_)
                        | ContainerType::Align(_)
                ) || container
                    .elements()
                    .iter()
                    .any(Self::wikidot_element_holds_nondissolving_block)
            }
            Element::Collapsible { .. }
            | Element::Code { .. }
            | Element::HorizontalRule
            | Element::ContentSeparator => true,
            Element::List { items, .. } => items
                .iter()
                .any(Self::wikidot_list_item_holds_nondissolving_block),
            Element::Anchor { elements, .. } => elements
                .iter()
                .any(Self::wikidot_element_holds_nondissolving_block),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                elements
                    .iter()
                    .any(Self::wikidot_element_holds_nondissolving_block)
            }
            _ => false,
        }
    }

    fn wikidot_explicit_list_starts_with_block(element: &Element<'_>) -> bool {
        let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        else {
            return false;
        };
        items.iter().any(Self::wikidot_list_item_starts_with_block)
    }

    fn wikidot_list_item_starts_with_block(item: &ListItem<'_>) -> bool {
        match item {
            ListItem::Elements { elements, .. } => elements
                .first()
                .is_some_and(Self::wikidot_element_starts_with_block),
            ListItem::SubList { element } => {
                Self::wikidot_element_starts_with_block(element)
            }
        }
    }

    fn wikidot_element_starts_with_block(element: &Element<'_>) -> bool {
        match element {
            Element::Container(container) => {
                matches!(
                    container.ctype(),
                    ContainerType::Div | ContainerType::Note | ContainerType::Blockquote
                ) || container
                    .elements()
                    .first()
                    .is_some_and(Self::wikidot_element_starts_with_block)
            }
            Element::List { items, .. } => {
                items.iter().any(Self::wikidot_list_item_starts_with_block)
            }
            // A code block at item start owns the item's head line; live
            // dissolves the pre-list paragraph there. A collapsible at item
            // start does too (muse-probe-ad75-n7).
            Element::Code(_) | Element::Collapsible { .. } => true,
            Element::Anchor { elements, .. } => elements
                .first()
                .is_some_and(Self::wikidot_element_starts_with_block),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                elements
                    .first()
                    .is_some_and(Self::wikidot_element_starts_with_block)
            }
            _ => false,
        }
    }

    fn wikidot_explicit_list_holds_table_tabview(element: &Element<'_>) -> bool {
        let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        else {
            return false;
        };
        items
            .iter()
            .any(Self::wikidot_list_item_holds_table_tabview)
    }

    fn wikidot_list_item_holds_table_tabview(item: &ListItem<'_>) -> bool {
        match item {
            ListItem::Elements { elements, .. } => elements
                .iter()
                .any(Self::wikidot_element_holds_table_tabview),
            ListItem::SubList { element } => {
                Self::wikidot_element_holds_table_tabview(element)
            }
        }
    }

    fn wikidot_element_holds_table_tabview(element: &Element<'_>) -> bool {
        match element {
            Element::Table(_) | Element::TabView(_) => true,
            Element::Container(container) => container
                .elements()
                .iter()
                .any(Self::wikidot_element_holds_table_tabview),
            Element::List { items, .. } => items
                .iter()
                .any(Self::wikidot_list_item_holds_table_tabview),
            Element::Anchor { elements, .. } => elements
                .iter()
                .any(Self::wikidot_element_holds_table_tabview),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                elements
                    .iter()
                    .any(Self::wikidot_element_holds_table_tabview)
            }
            _ => false,
        }
    }

    fn wikidot_list_item_holds_block(item: &ListItem<'_>) -> bool {
        match item {
            ListItem::Elements { elements, .. } => {
                elements.iter().any(Self::wikidot_element_holds_item_block)
            }
            ListItem::SubList { element } => {
                Self::wikidot_element_holds_item_block(element)
            }
        }
    }

    fn wikidot_element_holds_item_block(element: &Element<'_>) -> bool {
        match element {
            Element::Table(_) | Element::TabView(_) => true,
            Element::Container(container) => {
                matches!(container.ctype(), ContainerType::Div | ContainerType::Note)
                    || container
                        .elements()
                        .iter()
                        .any(Self::wikidot_element_holds_item_block)
            }
            Element::List { items, .. } => {
                items.iter().any(Self::wikidot_list_item_holds_block)
            }
            // A code block held anywhere in an item counts (the pre-list
            // paragraph unwrap at the explicit-list arm in push_element).
            // A collapsible does too (muse-probe-ad75-n7: collapsible-first
            // keeps the head bare via its own presence, no div needed).
            Element::Code(_) | Element::Collapsible { .. } => true,
            Element::Anchor { elements, .. } => {
                elements.iter().any(Self::wikidot_element_holds_item_block)
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                elements.iter().any(Self::wikidot_element_holds_item_block)
            }
            _ => false,
        }
    }

    fn wikidot_explicit_list_holds_blockquote(element: &Element<'_>) -> bool {
        let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        else {
            return false;
        };
        items.iter().any(Self::wikidot_list_item_holds_blockquote)
    }

    fn wikidot_list_item_holds_blockquote(item: &ListItem<'_>) -> bool {
        match item {
            ListItem::Elements { elements, .. } => {
                elements.iter().any(Self::wikidot_element_holds_blockquote)
            }
            ListItem::SubList { element } => {
                Self::wikidot_element_holds_blockquote(element)
            }
        }
    }

    fn wikidot_element_holds_blockquote(element: &Element<'_>) -> bool {
        match element {
            Element::Container(container) => {
                container.ctype() == ContainerType::Blockquote
                    || container
                        .elements()
                        .iter()
                        .any(Self::wikidot_element_holds_blockquote)
            }
            Element::List { items, .. } => {
                items.iter().any(Self::wikidot_list_item_holds_blockquote)
            }
            Element::Anchor { elements, .. } => {
                elements.iter().any(Self::wikidot_element_holds_blockquote)
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                elements.iter().any(Self::wikidot_element_holds_blockquote)
            }
            _ => false,
        }
    }

    fn wikidot_note_follows_escaped_prefix(&self, element: &Element<'_>) -> bool {
        if !self.wikidot
            || !matches!(
                self.current.as_slice(),
                [Element::Text(prefix)] if prefix.as_ref() == "\\"
            )
        {
            return false;
        }

        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Div
                    && container
                        .attributes()
                        .get()
                        .get("class")
                        .is_some_and(|class| class.as_ref() == "wiki-note")
        )
    }

    fn wikidot_current_line_is_literal_advanced_table_opener(&self) -> bool {
        if !self.wikidot || self.current.is_empty() {
            return false;
        }

        let mut chunks = Vec::new();
        let mut byte_len = 0usize;
        for element in self.current.iter().rev() {
            match element {
                Element::Text(text) | Element::Raw(text) => {
                    byte_len = byte_len.saturating_add(text.len());
                    if byte_len > 4_096 {
                        return false;
                    }
                    chunks.push(text.as_ref());
                }
                Element::LineBreak => break,
                _ => return false,
            }
        }
        chunks.reverse();
        let line = chunks.concat();
        let line = line.trim();
        let lower = line.to_ascii_lowercase();
        let Some(suffix) = lower
            .strip_prefix("[[cell")
            .or_else(|| lower.strip_prefix("[[hcell"))
        else {
            return false;
        };
        suffix
            .chars()
            .next()
            .is_some_and(|character| character == ']' || character.is_whitespace())
            && line.ends_with("]]")
    }

    fn wikidot_literal_table_opener_before_synthetic_list(
        &self,
        element: &Element<'_>,
    ) -> bool {
        if !self.wikidot || self.current.is_empty() {
            return false;
        }
        let Element::List { items, .. } = element else {
            return false;
        };
        let synthetic_item = items.iter().any(|item| {
            let ListItem::Elements { attributes, .. } = item else {
                return false;
            };
            attributes
                .get()
                .get("style")
                .is_some_and(|value| value.as_ref() == "list-style: none")
        });
        if !synthetic_item {
            return false;
        }
        let line = self
            .current
            .iter()
            .filter_map(|element| match element {
                Element::Text(text) | Element::Raw(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect::<String>();
        line == "[[table]]"
    }

    pub fn push_paragraph_safe_elements(&mut self, mut elements: Vec<Element<'t>>) {
        let keep_prose_absorb = self.wikidot
            && self.suppression_seams.keep_pending_unwrap
            && elements.iter().any(Self::wikidot_element_is_content);
        if keep_prose_absorb {
            self.suppression_seams.keep_pending_unwrap = false;
            self.mark_next_unwrapped_after_block();
        }
        if self.wikidot
            && elements
                .iter()
                .any(Self::wikidot_element_contains_unaligned_image)
        {
            self.current_run.unwrapped = true;
        }
        if self.wikidot
            && !keep_prose_absorb
            && !self.wikidot_current_has_run_content()
            && elements.iter().any(Self::wikidot_element_has_run_content)
        {
            self.wikidot_absorb_post_list_break_for_prose(
                !self.paragraph_break_since_element,
            );
        }
        if let Some(index) = elements
            .iter()
            .position(|element| *element != Element::LineBreak)
        {
            self.suppression_seams.splice_at(&mut elements, index);
        }
        if self.current.is_empty() {
            if let Some(index) = elements
                .iter()
                .position(|element| *element != Element::LineBreak)
            {
                if index != 0 {
                    elements.drain(..index);
                }
                self.current = elements;
            }
        } else {
            self.current.append(&mut elements);
        }
    }

    #[inline]
    pub fn push_errors(&mut self, errors: &mut Vec<ParseError>) {
        self.errors.append(errors);
    }

    pub(crate) fn wikidot_finished_ends_with_explicit_list(&self) -> bool {
        matches!(
            self.finished.last(),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        )
    }

    #[inline]
    pub fn pop_line_break(&mut self) {
        if let Some(index) = self.current.iter().rposition(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        }) && self.current[index] == Element::LineBreak
        {
            self.current.remove(index);
        } else if self.wikidot
            && self.current.is_empty()
            && let Some(index) = self.finished.iter().rposition(|element| {
                !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
            })
            && self.finished[index] == Element::LineBreak
        {
            self.finished.remove(index);
            self.shift_wikidot_div_literal_run_before(index);
        }
    }

    fn trailing_break_collapses_before(element: &Element<'_>) -> bool {
        match element {
            Element::Container(container) => matches!(
                container.ctype(),
                ContainerType::Div
                    | ContainerType::Blockquote
                    | ContainerType::Note
                    | ContainerType::Align(_)
                    | ContainerType::Header(_)
            ),
            Element::List { .. }
            | Element::DefinitionList(_)
            | Element::Code { .. }
            | Element::Collapsible { .. }
            | Element::Math { .. }
            | Element::HorizontalRule
            | Element::ClearFloat(_)
            | Element::ContentSeparator => true,
            _ => false,
        }
    }

    fn collapse_trailing_line_breaks(&mut self) {
        if !self.wikidot {
            return;
        }
        let Some(index) = self.current.iter().rposition(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        }) else {
            return;
        };
        if let Element::LineBreaks(count) = &self.current[index] {
            let amount = count.get();
            if amount > 1 {
                self.current[index] = if amount == 2 {
                    Element::LineBreak
                } else {
                    Element::LineBreaks(NonZeroU32::new(amount - 1).unwrap())
                };
            }
        }
    }

    pub(crate) fn ensure_wikidot_trailing_line_break(&mut self) {
        if !self.wikidot {
            return;
        }
        if !self.current.is_empty() {
            if !matches!(self.current.last(), Some(Element::LineBreak)) {
                self.current.push(Element::LineBreak);
            }
            self.current_run.trim_unwrapped_trailing_line_break = false;
        } else if !self.paragraph_break_since_element
            && matches!(self.finished.last(), Some(Element::Text(_)))
        {
            self.finished.push(Element::LineBreak);
        }
    }

    pub fn build_paragraph(&mut self) -> Option<Element<'t>> {
        if !self.wikidot_keep_chunk_trailing_space {
            self.trim_trailing_ascii_space();
        }
        let has_visible_content = self.current.iter().any(|element| {
            !matches!(
                element,
                Element::Delayed(delayed) if delayed.is_discarded_control_boundary()
            )
        });
        let empty_raw_pair_paragraph =
            std::mem::take(&mut self.wikidot_empty_raw_pair_paragraph);
        let spaced_empty_inline_paragraph =
            self.wikidot && wikidot_spaced_empty_inline_paragraph(&self.current);
        let control_only_paragraph =
            self.wikidot && (empty_raw_pair_paragraph || spaced_empty_inline_paragraph);
        if !has_visible_content && !control_only_paragraph {
            return None;
        }

        if self.wikidot
            && self.next_paragraph_leading_br.take_any()
            && !matches!(self.current.first(), Some(Element::LineBreak))
        {
            self.current.insert(0, Element::LineBreak);
        }

        if self.wikidot_leading_empty_line_at.take() == Some(self.finished.len())
            && self
                .current
                .iter()
                .any(|element| *element != Element::LineBreak)
        {
            self.current.insert(0, Element::LineBreak);
        }

        let elements = mem::take(&mut self.current);
        let mut attributes = AttributeMap::new();
        if control_only_paragraph {
            attributes.insert(
                crate::tree::WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER,
                Cow::Borrowed(""),
            );
        }
        if self.wikidot_after_empty_raw_prefix && !wikidot_no_visible_content(&elements) {
            attributes.insert(
                crate::tree::WIKIDOT_AFTER_EMPTY_RAW_MARKER,
                Cow::Borrowed(""),
            );
            self.wikidot_after_empty_raw_prefix = false;
        }
        let container = Container::new(ContainerType::Paragraph, elements, attributes);
        let element = Element::Container(Box::new(container));
        Some(element)
    }

    fn wikidot_finished_ends_with_inline_container(&self) -> bool {
        let Some(Element::Container(container)) = self.finished.last() else {
            return false;
        };
        matches!(
            container.ctype(),
            ContainerType::Bold
                | ContainerType::Italics
                | ContainerType::Underline
                | ContainerType::Superscript
                | ContainerType::Subscript
                | ContainerType::Strikethrough
                | ContainerType::Monospace
        )
    }

    fn trim_trailing_ascii_space(&mut self) {
        // Live Wikidot trims the trailing space from the output but still lets
        // it count as content after a scored close: `[[span_]]x[[/span]] `
        // keeps its paragraph wrapper. Leave the space for the root lowering,
        // which decides the wrapper and then ejects it.
        if self.wikidot
            && !self.current_run.unwrapped
            && self.wikidot_trailing_space_after_scored_alias()
        {
            return;
        }
        while let Some(index) = self.current.iter().rposition(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        }) {
            if !matches!(&self.current[index], Element::Text(text) if text == " ") {
                break;
            }
            self.current.remove(index);
            if !self.wikidot {
                break;
            }
        }
    }

    fn end_unwrapped_separator_line(&mut self) {
        if self.wikidot
            && let Some(Element::Text(text)) = self.finished.last_mut()
            && text == " "
        {
            *text = cow!("\n");
        }
    }

    fn remove_pending_aligned_image_separator(&mut self) {
        if let Some(index) = self.pending_aligned_image_separator.take()
            && matches!(self.finished.get(index), Some(Element::Text(text)) if text == "\n")
        {
            self.finished.remove(index);
            self.shift_wikidot_div_literal_run_before(index);
        }
    }

    fn flush_anchor_capture(&mut self) {
        let Some(mut capture) = self.wikidot_anchor_capture.take() else {
            return;
        };
        let mut run = std::mem::take(&mut self.current);
        if !capture.blank {
            while matches!(run.first(), Some(Element::LineBreak)) {
                run.remove(0);
            }
            if let Some(Element::Text(first)) = run.first_mut()
                && first.starts_with('\n')
            {
                *first = Cow::Owned(first[1..].to_owned());
            }
        }
        self.suppression_seams
            .flush_before_trailing_breaks(&mut run, &mut self.finished);
        if let Some(mut chrome) = capture.chrome.take() {
            let mut item_attributes = AttributeMap::new();
            item_attributes.insert("style", Cow::Borrowed("list-style: none"));
            let item = ListItem::Elements {
                elements: Box::new(run),
                attributes: item_attributes,
            };
            if let Element::List {
                items,
                wikidot_unclosed,
                ..
            } = &mut chrome
            {
                items.clear();
                items.push(item);
                *wikidot_unclosed = false;
            }
            self.finished.push(chrome);
        }
        self.current_run.reset();
        self.wikidot_stash_br = StashBrState::Unarmed;
        self.literal_div_run.clear_line();
    }

    pub fn end_paragraph(&mut self) {
        if self.wikidot_anchor_capture.is_some() {
            if self.current.is_empty() {
                return;
            }
            self.flush_anchor_capture();
            return;
        }
        let wrap_paragraph = self.suppression_seams.take_wrap_paragraph();
        if self.wikidot_bare_after_explicit_list
            && !self.current.is_empty()
            && !wrap_paragraph
        {
            self.current_run.unwrapped = true;
            self.current_run.unwrapped_after_block_line = true;
            self.wikidot_bare_after_explicit_list = false;
            self.current_run.trim_unwrapped_trailing_line_break = false;
        }
        if self.wikidot_bare_after_scored_span_block
            && !self.current.is_empty()
            && !wrap_paragraph
            && self.finished.len() == self.wikidot_bare_after_scored_span_finished_len
        {
            self.current_run.unwrapped = true;
            self.current_run.unwrapped_after_block_line = true;
            self.wikidot_bare_after_scored_span_block = false;
            self.current_run.trim_unwrapped_trailing_line_break = false;
        }
        let finished_before = self.finished.len();
        if self.pending_aligned_image_separator.is_some() && !self.current.is_empty() {
            if self.current_run.unwrapped {
                self.pending_aligned_image_separator = None;
            } else {
                self.remove_pending_aligned_image_separator();
            }
        }
        self.suppression_seams
            .flush_before_trailing_breaks(&mut self.current, &mut self.finished);
        let div_literal_flush = self.literal_div_run.wrap_enabled
            && self.current_run.unwrapped
            && self.literal_div_run.line
            && !self.current.is_empty();
        if self.literal_div_run.wrap_enabled
            && !div_literal_flush
            && !self.current.is_empty()
        {
            self.close_wikidot_div_literal_run(false);
        }
        if self.wikidot
            && self.current_run.pending_unwrapped_separator
            && !self.current.is_empty()
            && Self::wikidot_run_ends_with_scored_alias(&self.current)
            && matches!(self.finished.last(), Some(Element::Text(text)) if text == "\n")
        {
            self.finished.pop();
        }
        let flush_start = self.finished.len();
        if self.current_run.unwrapped {
            self.wikidot_empty_raw_pair_paragraph = false;
            if self.current_run.embed_error_residual {
                self.trim_trailing_ascii_space();
            }
            if self.current_run.trim_unwrapped_trailing_line_break
                && matches!(self.current.last(), Some(Element::LineBreak))
            {
                self.current.pop();
            }
            self.finished.append(&mut self.current);
            if div_literal_flush {
                let flush_end = self.finished.len();
                self.register_wikidot_div_literal_range(flush_start, flush_end);
            }
        } else if let Some(paragraph) = self.build_paragraph() {
            self.finished.push(paragraph);
        }
        self.current_run.reset();
        self.literal_div_run.clear_line();
        if self.finished.len() != finished_before {
            self.wikidot_reopen_for_footnote = false;
            self.wikidot_after_empty_heading_finished_len = None;
        }
    }

    #[inline]
    pub(crate) fn defer_suppression_seam(&mut self, element: Element<'t>, keep: bool) {
        debug_assert!(
            matches!(&element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        );
        // A deferred suppression seam is invisible content: live drops the
        // attached post-list break before a hidden iftags body (BRIEF-RMRES
        // fda12, saved-page muse-probe-rmres-fda-f7). At page root the seam
        // is not poppable, so this is a nested-frame-only correction. A
        // shown body whose first content is prose or a list keeps the break
        // (saved-page muse-probe-fda89-*: r1, r7, r8, f4, f6, f7, f9).
        let popped = self.wikidot && !keep && self.wikidot_poppable_post_list_break();
        if popped {
            self.wikidot_pop_post_list_break();
            self.suppression_seams.dropped_post_list_break = true;
        }
        self.suppression_seams.push(element);
    }

    pub(crate) fn arm_wikidot_seam_keep_post_list_break(&mut self, keep: bool) {
        self.suppression_seams.keep_post_list_break = keep;
    }

    pub(crate) fn arm_wikidot_seam_keep_pending_unwrap(&mut self, keep: bool) {
        self.suppression_seams.keep_pending_unwrap = keep;
    }

    pub(crate) fn wikidot_shown_seam_keeps_post_list_break(
        &self,
        items: &[Element<'t>],
    ) -> bool {
        if !self.wikidot || self.paragraph_break_since_element {
            return false;
        }
        let Some(first) = items.first() else {
            return false;
        };
        if !matches!(first, Element::Delayed(delayed) if delayed.is_typography_boundary())
        {
            return false;
        }
        let Some(content) = items.iter().skip(1).find(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
                && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
        }) else {
            return false;
        };
        let keeps = matches!(
            content,
            Element::Text(_)
                | Element::Raw(_)
                | Element::LineBreak
                | Element::List { .. }
        );
        keeps && self.wikidot_poppable_post_list_break()
    }

    pub(crate) fn arm_wikidot_seam_wrap_paragraph(&mut self, items: &[Element<'t>]) {
        let wrap = self.wikidot
            && self.paragraph_break_since_element
            && items.first().is_some_and(|element| {
                matches!(
                    element,
                    Element::Delayed(delayed) if delayed.is_typography_boundary()
                )
            })
            && items.iter().skip(1).find(|element| {
                !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
                    && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            })
            .is_some_and(|element| matches!(element, Element::Text(_) | Element::Raw(_)));
        self.suppression_seams.wrap_paragraph = wrap;
    }

    pub(crate) fn take_wikidot_seam_dropped_post_list_break(&mut self) -> bool {
        self.suppression_seams.take_dropped_post_list_break()
    }

    pub fn end_paragraph_at_break(&mut self) {
        self.end_paragraph_at_break_after(false);
    }

    pub(crate) fn end_paragraph_at_break_after(&mut self, authored_space: bool) {
        let beside_image = self.wikidot
            && self.current_run.unwrapped
            && self
                .current
                .iter()
                .any(Self::wikidot_element_contains_unaligned_image);
        if !self.current.is_empty()
            && self.current_run.unwrapped
            && self.current.iter().all(|element| match element {
                Element::Delayed(delayed) => delayed.is_suppression_seam(),
                Element::Text(text) => text.trim().is_empty(),
                _ => false,
            })
        {
            self.suppression_seams.append_from(&mut self.current);
            return;
        }
        if self.current.is_empty() {
            self.next_paragraph_leading_br.toc = false;
        }
        let unwrapped = self.current_run.unwrapped && !self.current.is_empty();
        let literal_div_line = self.literal_div_run.line;
        let bare_block_end_run =
            self.wikidot && wikidot_bare_block_end_run(&self.current);
        let lone_literal_div_close =
            self.wikidot && wikidot_run_is_lone_literal_div_close(&self.current);
        let unwrapped_after_block_line = self.current_run.unwrapped_after_block_line;
        let newline_separator =
            literal_div_line || unwrapped_after_block_line || bare_block_end_run;
        let footnote_joined_math_break = self.current_run.footnote_joined_math_break;
        let complete_raw_run_after_block = self.current_run.complete_raw_run_after_block;
        let last_is_aligned_image = match self.finished.last() {
            Some(Element::Image(image)) if image.alignment.is_some() => true,
            Some(Element::Delayed(delayed)) => delayed
                .image_alignment()
                .is_some_and(|alignment| alignment.is_some()),
            _ => false,
        };
        let aligned_image_boundary = self.wikidot
            && self.current.is_empty()
            && self.pending_aligned_image_separator.is_none()
            && last_is_aligned_image;
        let scored_span_container_block = self.wikidot
            && self.current.iter().any(|element| {
                matches!(
                    element,
                    Element::Partial(PartialElement::InlineSpanClose(_))
                )
            })
            && matches!(
                self.wikidot_scored_span_block_tail(),
                Some(ScoredSpanBlockTail::ContainerBlock)
            );
        self.end_paragraph();
        if scored_span_container_block {
            self.wikidot_bare_after_scored_span_block = true;
        }
        self.wikidot_reopen_for_footnote = self.wikidot
            && matches!(
                self.finished.last(),
                Some(Element::Container(container))
                    if container.ctype() == ContainerType::Paragraph
            );
        if unwrapped && !complete_raw_run_after_block && !footnote_joined_math_break {
            let kept_space = beside_image && authored_space;
            let ends_line = newline_separator || lone_literal_div_close || beside_image;
            self.finished.push(if ends_line && !kept_space {
                text!("\n")
            } else {
                text!(" ")
            });
            self.current_run.pending_unwrapped_separator = !kept_space;
        } else if aligned_image_boundary {
            self.finished.push(text!("\n"));
            self.pending_aligned_image_separator = Some(self.finished.len() - 1);
        }
        if scored_span_container_block {
            self.wikidot_bare_after_scored_span_finished_len = self.finished.len();
        }
        self.paragraph_break_since_element = true;
    }

    pub(crate) fn mark_paragraph_break(&mut self) {
        self.wikidot_last_was_scored_div_native_list = false;
        self.paragraph_break_since_element = true;
    }

    fn wikidot_drop_image_line_separator(&mut self) {
        if !self.wikidot
            || !self.current.is_empty()
            || !self.current_run.pending_unwrapped_separator
        {
            return;
        }
        if let [.., image, Element::Text(separator)] = self.finished.as_slice()
            && separator == "\n"
            && Self::wikidot_element_contains_unaligned_image(image)
        {
            self.finished.pop();
        }
    }

    fn unwrap_bare_bold_before_explicit_list(&mut self) {
        if !self.wikidot {
            return;
        }
        let mut index = 0;
        while index + 1 < self.finished.len() {
            let unwrap = match (&self.finished[index], &self.finished[index + 1]) {
                (
                    Element::Container(paragraph),
                    Element::List {
                        wikidot_explicit_block: true,
                        items,
                        ..
                    },
                ) if paragraph.ctype() == ContainerType::Paragraph => {
                    (paragraph_is_only_marker(paragraph, "**")
                        && list_items_shield(items))
                        || paragraph_starts_with_glued_bold_block(paragraph)
                }
                _ => false,
            };
            if !unwrap {
                index += 1;
                continue;
            }
            let count = self.unwrap_paragraph_at(index);
            index += count.max(1);
        }
    }

    fn unwrap_paragraph_at(&mut self, index: usize) -> usize {
        let paragraph = self.finished.remove(index);
        let Element::Container(container) = paragraph else {
            return 0;
        };
        let elements: Vec<Element<'t>> = (*container).into();
        let count = elements.len();
        self.literal_div_run.adjust_after_unwrap(index, count);
        self.finished.splice(index..index, elements);
        count
    }

    pub fn into_result<'r>(mut self) -> ParseResult<'r, 't, Vec<Element<'t>>> {
        self.unwrap_bare_bold_before_explicit_list();
        if self.explicit_pre.candidate {
            self.wikidot_dissolve_explicit_pre_candidate(false);
        }
        self.wikidot_dissolve_explicit_pre_dissolving_pairs();
        if self.explicit_pre.dissolved_candidate {
            self.wikidot_dissolve_empty_list_pre_candidate();
        }
        self.end_paragraph();
        self.remove_pending_aligned_image_separator();
        self.close_wikidot_div_literal_run(false);

        let elements = self.finished;
        let errors = self.errors;

        let paragraph_safe = elements.iter().all(|element| element.paragraph_safe());

        ok!(paragraph_safe; elements, errors)
    }

    pub fn into_elements(mut self) -> Vec<Element<'t>> {
        self.unwrap_bare_bold_before_explicit_list();
        if self.explicit_pre.candidate {
            self.wikidot_dissolve_explicit_pre_candidate(false);
        }
        self.wikidot_dissolve_explicit_pre_dissolving_pairs();
        if self.explicit_pre.dissolved_candidate {
            self.wikidot_dissolve_empty_list_pre_candidate();
        }
        self.end_paragraph();
        if let Some(rows) = self.quoted_explicit_list_gap.take() {
            self.push_quoted_explicit_list_breaks(rows.saturating_sub(1));
        }
        self.remove_pending_aligned_image_separator();
        self.close_wikidot_div_literal_run(false);

        debug_assert!(self.errors.is_empty(), "ParagraphStack errors");

        self.finished
    }
}

fn paragraph_is_only_inline_scope_open(paragraph: &Container<'_>) -> bool {
    let mut saw_open = false;
    for element in paragraph.elements() {
        match element {
            Element::Partial(
                PartialElement::InlineSizeOpen(..)
                | PartialElement::InlineSpanOpen(..)
                | PartialElement::InlineAnchorOpen(..),
            ) => {
                saw_open = true;
            }
            Element::Text(text) if text.trim().is_empty() => {}
            Element::LineBreak | Element::LineBreaks(_) => {}
            _ => return false,
        }
    }
    saw_open
}

fn paragraph_is_only_quote_residue(paragraph: &Container<'_>) -> bool {
    let mut saw_quote = false;
    for element in paragraph.elements() {
        match element {
            Element::Text(text) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if !trimmed.bytes().all(|byte| byte == b'>') {
                    return false;
                }
                saw_quote = true;
            }
            Element::LineBreak => {}
            _ => return false,
        }
    }
    saw_quote
}

fn paragraph_is_only_marker(paragraph: &Container<'_>, marker: &str) -> bool {
    let mut saw_marker = false;
    for element in paragraph.elements() {
        match element {
            Element::Text(text) if text.as_ref() == marker && !saw_marker => {
                saw_marker = true;
            }
            Element::LineBreak => {}
            _ => return false,
        }
    }
    saw_marker
}

fn paragraph_starts_with_glued_bold_block(paragraph: &Container<'_>) -> bool {
    let mut glued = String::new();
    for element in paragraph.elements() {
        let Element::Text(text) = element else {
            break;
        };
        glued.push_str(text);
        if glued.starts_with("**[[") {
            return true;
        }
        if !"**[[".starts_with(glued.as_str()) {
            return false;
        }
    }
    false
}

fn list_items_shield(items: &[ListItem<'_>]) -> bool {
    items.iter().any(|item| match item {
        ListItem::SubList { element } => element_shields_leading_bold(element),
        ListItem::Elements { elements, .. } => {
            elements.iter().any(element_shields_leading_bold)
        }
    })
}

fn element_shields_leading_bold(element: &Element<'_>) -> bool {
    match element {
        Element::List { .. }
        | Element::Table(_)
        | Element::Collapsible { .. }
        | Element::TabView(_)
        | Element::Code(_)
        | Element::Math { .. }
        | Element::DefinitionList(_) => true,
        Element::Container(container) => {
            matches!(
                container.ctype(),
                ContainerType::Div
                    | ContainerType::Blockquote
                    | ContainerType::Note
                    | ContainerType::Align(_)
            ) || container
                .elements()
                .iter()
                .any(element_shields_leading_bold)
        }
        Element::Anchor { elements, .. } => {
            elements.iter().any(element_shields_leading_bold)
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().any(element_shields_leading_bold)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{HostFragment, Module};

    #[test]
    fn last_line_pipe_scan_ignores_terminal_linebreak() {
        assert!(ParagraphStack::wikidot_last_line_has_pipe(&[
            text!("a|b"),
            Element::LineBreak,
        ]));
    }

    #[test]
    fn compat_html_placeholder_accepts_only_the_generated_shape() {
        const PREFIX: &str = "WIKIJUMPWIKIDOTCOMPATHTML";
        const HEX: &str = "0123456789abcdef0123456789abcdef";

        // The generated shape: prefix, 32 hex chars, then I<index>X.
        assert!(wikidot_compat_html_placeholder(&format!(
            "{PREFIX}{HEX}I0X"
        )));
        assert!(wikidot_compat_html_placeholder(&format!(
            "{PREFIX}{HEX}I123X"
        )));

        // No prefix at all.
        assert!(!wikidot_compat_html_placeholder("plain authored text"));
        assert!(!wikidot_compat_html_placeholder(&format!("{HEX}I0X")));

        // Prefix with a tail shorter than the 32-char hex run.
        assert!(!wikidot_compat_html_placeholder(PREFIX));
        assert!(!wikidot_compat_html_placeholder(&format!("{PREFIX}abc123")));
        // A multibyte char straddling byte 32 of the tail fails the
        // bounded slice the same way.
        assert!(!wikidot_compat_html_placeholder(&format!(
            "{PREFIX}{}éI0X",
            "a".repeat(31)
        )));

        // Prefix plus a non-hex byte inside the 32-char run.
        assert!(!wikidot_compat_html_placeholder(&format!(
            "{PREFIX}g{}I0X",
            "a".repeat(31)
        )));
        assert!(!wikidot_compat_html_placeholder(&format!(
            "{PREFIX}{}zI0X",
            "a".repeat(31)
        )));

        // Prefix plus the hex run, but the tail lacks the I marker or the
        // X terminator.
        assert!(!wikidot_compat_html_placeholder(&format!("{PREFIX}{HEX}")));
        assert!(!wikidot_compat_html_placeholder(&format!(
            "{PREFIX}{HEX}0X"
        )));
        assert!(!wikidot_compat_html_placeholder(&format!(
            "{PREFIX}{HEX}I0"
        )));
        assert!(!wikidot_compat_html_placeholder(&format!("{PREFIX}{HEX}0")));

        // Prefix plus hex run plus both markers, but the index is empty
        // or contains a non-digit.
        assert!(!wikidot_compat_html_placeholder(&format!(
            "{PREFIX}{HEX}IX"
        )));
        assert!(!wikidot_compat_html_placeholder(&format!(
            "{PREFIX}{HEX}I1aX"
        )));
    }

    #[test]
    fn current_run_is_plain_prose_shapes() {
        let mut stack = ParagraphStack::new_wikidot();
        assert!(!stack.wikidot_current_run_is_plain_prose());
        stack.current = vec![text!("intro")];
        assert!(stack.wikidot_current_run_is_plain_prose());
        stack.current = vec![text!("line one"), Element::LineBreak, text!("line two")];
        assert!(stack.wikidot_current_run_is_plain_prose());
        stack.current = vec![text!("   ")];
        assert!(!stack.wikidot_current_run_is_plain_prose());
        stack.current = vec![text!("a **bold** lead")];
        assert!(!stack.wikidot_current_run_is_plain_prose());
        stack.current = vec![text!("[bracket lead")];
        assert!(!stack.wikidot_current_run_is_plain_prose());
        stack.current = vec![text!("intro"), Element::Raw(cow!("x"))];
        assert!(!stack.wikidot_current_run_is_plain_prose());
        stack.current = vec![Element::LineBreak];
        assert!(!stack.wikidot_current_run_is_plain_prose());
    }

    fn container(
        ctype: ContainerType,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ctype,
            elements,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn anchor_wrappers_are_seen_through_by_block_predicates() {
        fn anchor(elements: Vec<Element<'static>>) -> Element<'static> {
            Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(elements),
            }
        }

        let div = anchor(vec![container(ContainerType::Div, Vec::new())]);
        assert!(ParagraphStack::wikidot_element_holds_nondissolving_block(
            &div
        ));
        assert!(ParagraphStack::wikidot_element_starts_with_block(&div));
        assert!(element_shields_leading_bold(&div));

        let quote = anchor(vec![container(ContainerType::Blockquote, Vec::new())]);
        assert!(ParagraphStack::wikidot_element_holds_blockquote(&quote));

        let plain = anchor(vec![text!("x")]);
        assert!(!ParagraphStack::wikidot_element_holds_nondissolving_block(
            &plain
        ));
        assert!(!ParagraphStack::wikidot_element_starts_with_block(&plain));
        assert!(!ParagraphStack::wikidot_element_holds_blockquote(&plain));
        assert!(!element_shields_leading_bold(&plain));
    }

    fn explicit_list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    fn scored_anchor_open() -> Element<'static> {
        let mut attrs = AttributeMap::new();
        attrs.insert(
            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            cow!(""),
        );
        Element::Partial(PartialElement::InlineAnchorOpen(attrs, None))
    }

    fn anchor_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!("[[/a]]"))))
    }

    fn scored_span_open() -> Element<'static> {
        let mut attrs = AttributeMap::new();
        attrs.insert("data-ftml-score-span", cow!(""));
        Element::Partial(PartialElement::InlineSpanOpen(
            attrs,
            Box::new(cow!("[[span_]]")),
            false,
        ))
    }

    fn span_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!("[[/span]]"))))
    }

    #[test]
    fn wikidot_no_visible_content_accepts_breaks_and_discarded_controls() {
        assert!(wikidot_no_visible_content(&[
            Element::LineBreak,
            Element::Delayed(crate::delayed::DelayedElement::discarded_control_boundary()),
        ]));
        assert!(!wikidot_no_visible_content(&[Element::HorizontalRule]));
    }

    #[test]
    fn wikidot_mark_helpers_set_and_clear_their_flags() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.mark_wikidot_row_suffix_break();
        assert!(stack.wikidot_row_suffix_break_pending());
        stack.mark_keep_lone_break_before_list();
        assert!(stack.keep_lone_break_before_list);
        stack.mark_wikidot_footnote_joined_math_break();
        assert!(stack.current_run.footnote_joined_math_break);
        stack.mark_wikidot_empty_list_break();
        assert!(stack.wikidot_empty_list_break);
        stack.mark_wikidot_bare_after_explicit_list();
        assert!(stack.wikidot_bare_after_explicit_list);
        stack.mark_wikidot_scored_post_list_break();
        assert!(stack.wikidot_scored_post_list_break);
        stack.mark_wikidot_scored_explicit_list_pending();
        assert!(stack.wikidot_scored_explicit_list_pending);
        stack.clear_wikidot_paired_close_break_marks();
        assert!(!stack.wikidot_bare_after_explicit_list);
        stack.arm_wikidot_stash_br();
        assert_eq!(stack.wikidot_stash_br, StashBrState::Armed);
        stack.mark_wikidot_vanished_div_residual();
        assert!(stack.current_run.unwrapped_after_block_line);
        stack.mark_crossed_collapsible_tail();
        assert!(stack.crossed_collapsible_tail);
        stack.mark_wikidot_same_line_embed_residual();
        assert!(stack.current_run.embed_error_residual);
        stack.set_wikidot_post_list_follower_wrap_armed(true);
        assert!(stack.wikidot_post_list_follower_wrap_armed);
        stack.mark_wikidot_literal_iftags_line();
        assert!(stack.current_run.literal_iftags_line);
        stack.mark_wikidot_advanced_table_cell();
        assert!(stack.wikidot_advanced_table_cell);
        stack.mark_wikidot_empty_raw_pair_paragraph();
        assert!(stack.wikidot_empty_raw_pair_paragraph);
    }

    #[test]
    fn wikidot_mark_helpers_return_early_outside_wikidot_mode() {
        let mut stack = ParagraphStack::new();
        stack.mark_wikidot_scored_explicit_list_lead();
        assert_eq!(stack.wikidot_scored_list_lead, (0, 0));
        stack.arm_wikidot_anchor_capture(WikidotAnchorCapture::new(None, false, false));
        assert!(!stack.wikidot_anchor_capture_armed());
        stack.ensure_wikidot_trailing_line_break();
        assert!(stack.current.is_empty());
        stack.flush_anchor_capture();
        assert!(stack.current.is_empty());
    }

    #[test]
    fn scored_list_lead_mark_drops_break_before_div() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.current = vec![Element::LineBreak];
        stack.finished = vec![container(ContainerType::Div, Vec::new())];
        stack.mark_wikidot_scored_explicit_list_lead();
        assert!(stack.current.is_empty());
        assert_eq!(stack.wikidot_scored_list_lead, (0, 0));
    }

    #[test]
    fn post_list_keep_block_and_nested_anchor_normalization() {
        assert!(ParagraphStack::wikidot_post_list_keep_block(
            &Element::HorizontalRule
        ));
        let mut header_attrs = AttributeMap::new();
        header_attrs.insert(crate::tree::WIKIDOT_HEADING_BARRIER_MARKER, cow!(""));
        let header = Element::Container(Box::new(Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: crate::tree::HeadingLevel::One,
                has_toc: false,
            }),
            Vec::new(),
            header_attrs,
        )));
        let mut list = explicit_list(vec![item(vec![
            header,
            scored_anchor_open(),
            Element::LineBreak,
            Element::LineBreak,
            container(ContainerType::Paragraph, vec![scored_anchor_open()]),
            container(
                ContainerType::Paragraph,
                vec![
                    anchor_close(),
                    Element::LineBreak,
                    anchor_close(),
                    Element::LineBreak,
                ],
            ),
        ])]);
        ParagraphStack::wikidot_normalize_nested_anchor_heading_list(&mut list);
        assert!(matches!(
            &list,
            Element::List { items, .. }
                if matches!(
                    items.as_slice(),
                    [ListItem::Elements { elements, .. }]
                        if elements.len() == 4
                            && matches!(
                                elements.last(),
                                Some(Element::Container(last))
                                    if last.elements().len() == 2
                            )
                )
        ));
        let mut plain = Element::LineBreak;
        ParagraphStack::wikidot_normalize_nested_anchor_heading_list(&mut plain);
        assert_eq!(plain, Element::LineBreak);
    }

    #[test]
    fn post_list_blank_swallower_distinguishes_host_fragment_placement() {
        let block = Element::Module(Box::new(Module::host_fragment(
            HostFragment::block("figure", "[[figure]]"),
        )));
        let inline = Element::Module(Box::new(Module::host_fragment(
            HostFragment::inline("timer", "[[timer]]"),
        )));

        assert!(ParagraphStack::wikidot_post_list_blank_swallower(&block));
        assert!(!ParagraphStack::wikidot_post_list_blank_swallower(&inline));
    }

    #[test]
    fn scored_alias_matching_handles_nested_and_finished_scopes() {
        let current = vec![
            anchor_close(),
            Element::LineBreak,
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
        ];
        assert!(
            ParagraphStack::wikidot_unmatched_close_has_scored_open_in_finished(
                &current,
                &[scored_anchor_open()],
            )
        );

        let nested_span = vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("[[span_]]")),
                false,
            )),
            scored_span_open(),
            span_close(),
            span_close(),
        ];
        assert!(
            !ParagraphStack::wikidot_unmatched_close_has_scored_open_in_finished(
                &nested_span,
                &[],
            )
        );

        let nested_anchor = vec![
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            scored_anchor_open(),
            anchor_close(),
            anchor_close(),
        ];
        assert!(
            !ParagraphStack::wikidot_unmatched_close_has_scored_open_in_finished(
                &nested_anchor,
                &[],
            )
        );

        let finished = vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("[[span_]]")),
                false,
            )),
            span_close(),
        ];
        assert!(
            !ParagraphStack::wikidot_unmatched_close_has_scored_open_in_finished(
                &[span_close()],
                &finished,
            )
        );

        let finished_anchor = vec![
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            anchor_close(),
        ];
        assert!(
            !ParagraphStack::wikidot_unmatched_close_has_scored_open_in_finished(
                &[anchor_close()],
                &finished_anchor,
            )
        );
    }

    #[test]
    fn content_and_container_predicates_cover_break_and_div_shapes() {
        assert!(!ParagraphStack::wikidot_element_is_content(
            &Element::LineBreak
        ));
        assert!(ParagraphStack::wikidot_element_is_content(
            &Element::HorizontalRule
        ));
        assert!(!ParagraphStack::wikidot_container_ends_with_native_list(
            &container(ContainerType::Paragraph, Vec::new())
        ));
        assert!(!ParagraphStack::wikidot_explicit_list_holds_block(
            &Element::LineBreak
        ));
        assert!(!ParagraphStack::wikidot_list_holds_nondissolving_block(
            &Element::LineBreak
        ));
        assert!(!ParagraphStack::wikidot_explicit_list_holds_blockquote(
            &Element::LineBreak
        ));
    }

    #[test]
    fn blockquote_and_escaped_note_predicates() {
        let bq = container(ContainerType::Blockquote, Vec::new());
        let nested = container(ContainerType::Div, vec![bq.clone()]);
        assert!(ParagraphStack::wikidot_element_holds_blockquote(&nested));
        let colored = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![bq],
            attributes: AttributeMap::new(),
        }));
        assert!(ParagraphStack::wikidot_element_holds_blockquote(&colored));
        assert!(!ParagraphStack::wikidot_element_holds_blockquote(
            &Element::LineBreak
        ));

        let mut attrs = AttributeMap::new();
        attrs.insert("class", cow!("wiki-note"));
        let note = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            attrs,
        )));
        let mut stack = ParagraphStack::new_wikidot();
        stack.current = vec![text!("\\")];
        assert!(stack.wikidot_note_follows_escaped_prefix(&note));
    }

    #[test]
    fn literal_table_opener_and_oversized_line() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.current = vec![text!("[[table]]")];
        let mut attrs = AttributeMap::new();
        attrs.insert("style", cow!("list-style: none"));
        let synthetic = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("a")]),
                attributes: attrs,
            }]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        };
        stack.push_element(synthetic, false);
        assert_eq!(stack.finished.first(), Some(&text!("\n\n")));

        let mut stack = ParagraphStack::new_wikidot();
        stack.current = vec![Element::Text(Cow::Owned("a".repeat(4_097)))];
        assert!(!stack.wikidot_current_line_is_literal_advanced_table_opener());
    }

    #[test]
    fn push_element_anchor_capture_chrome_and_stash_breaks() {
        let mut stack = ParagraphStack::new_wikidot();
        let chrome = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![item(vec![text!("old")])]),
            wikidot_explicit_block: true,
            wikidot_unclosed: true,
            wikidot_marker_head_spawn: false,
        };
        stack.arm_wikidot_anchor_capture(WikidotAnchorCapture::new(
            Some(chrome),
            false,
            false,
        ));
        stack.push_element(Element::HorizontalRule, false);
        assert!(stack.finished.iter().any(|element| matches!(
            element,
            Element::List {
                items,
                wikidot_unclosed: false,
                ..
            } if items.len() == 1
        )));

        let mut stack = ParagraphStack::new_wikidot();
        stack.arm_wikidot_stash_br();
        stack.wikidot_note_stash_br_blank();
        stack.push_element(text!("x"), true);
        assert_eq!(stack.current[0], Element::LineBreak);

        let mut stack = ParagraphStack::new_wikidot();
        stack.arm_wikidot_stash_br();
        stack.push_element(
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
            false,
        );
        assert_eq!(stack.wikidot_stash_br, StashBrState::Armed);
    }

    #[test]
    fn push_element_post_list_and_reopen_branches() {
        let mut stack = ParagraphStack::new_wikidot();
        let list = explicit_list(vec![item(vec![text!("a")])]);
        stack.finished = vec![list, Element::LineBreak];
        stack.push_element(
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
            false,
        );
        assert!(!stack.finished.contains(&Element::LineBreak));
        assert!(matches!(stack.finished.first(), Some(Element::List { .. })));

        let mut stack = ParagraphStack::new_wikidot();
        stack.current = vec![
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
            Element::LineBreak,
        ];
        stack.keep_lone_break_before_list = true;
        stack.push_element(explicit_list(vec![item(vec![text!("a")])]), false);
        assert!(!stack.keep_lone_break_before_list);

        let mut stack = ParagraphStack::new_wikidot();
        stack.finished = vec![text!("plain")];
        stack.wikidot_reopen_for_footnote = true;
        stack.push_element(Element::Footnote(0.into()), true);
        assert_eq!(stack.finished, vec![text!("plain")]);

        let mut stack = ParagraphStack::new_wikidot();
        stack.wikidot_reopen_for_footnote = true;
        stack.push_element(Element::Footnote(0.into()), true);
        assert!(stack.finished.is_empty());

        let mut stack = ParagraphStack::new_wikidot();
        stack.finished = vec![container(ContainerType::Paragraph, vec![text!("reopen")])];
        stack.wikidot_reopen_for_footnote = true;
        stack.push_element(Element::Footnote(0.into()), true);
        assert!(stack.current.contains(&Element::Footnote(0.into())));
    }

    #[test]
    fn push_element_suppression_and_carried_break_paths() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.current_run.suppress_next_line_break = true;
        stack.push_element(Element::LineBreak, false);
        assert!(!stack.current_run.suppress_next_line_break);
        stack.current_run.suppress_next_line_break = true;
        stack.push_element(text!("x"), true);
        assert_eq!(stack.current, vec![text!("x")]);

        let mut stack = ParagraphStack::new_wikidot();
        stack.literal_div_run.enable_wrap();
        stack.literal_div_run.note_pending();
        stack.current = vec![Element::LineBreak];
        stack.paragraph_break_since_element = true;
        stack.push_element(text!("abc"), false);
        assert!(stack.finished.contains(&text!("abc")));

        let mut stack = ParagraphStack::new_wikidot();
        stack.current = vec![text!("\\")];
        let mut attrs = AttributeMap::new();
        attrs.insert("class", cow!("wiki-note"));
        let note = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            attrs,
        )));
        stack.push_element(note, false);
        assert!(matches!(
            stack.finished.first(),
            Some(Element::Text(t)) if t == "\\"
        ));
    }

    #[test]
    fn push_element_lead_capture_and_scored_list_lead_reset() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.wikidot_scored_list_lead = (u32::MAX, 0);
        stack.push_element(explicit_list(vec![item(vec![text!("a")])]), false);
        assert_eq!(stack.wikidot_scored_list_lead, (0, 0));

        let mut stack = ParagraphStack::new_wikidot();
        stack.suppression_seams.keep_pending_unwrap = true;
        stack.push_paragraph_safe_elements(vec![text!("x")]);
        assert!(!stack.suppression_seams.keep_pending_unwrap);
        assert!(stack.current_run.unwrapped);
    }

    #[test]
    fn literal_div_range_and_close_paths() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.register_wikidot_div_literal_range(0, 1);
        assert!(stack.literal_div_run.range.is_none());
        stack.enable_wikidot_div_literal_run_wrap();
        stack.register_wikidot_div_literal_range(2, 2);
        assert!(stack.literal_div_run.range.is_none());
        stack.finished = vec![text!("a"), text!("b"), text!("c\n")];
        stack.register_wikidot_div_literal_range(1, 3);
        stack.register_wikidot_div_literal_range(1, 4);
        assert_eq!(stack.finished[2], text!("c"));

        let mut stack = ParagraphStack::new_wikidot();
        stack.enable_wikidot_div_literal_run_wrap();
        stack.finished = vec![text!("\n")];
        stack.literal_div_run.range = Some((0, 1));
        stack.close_wikidot_div_literal_run(false);
        assert!(stack.finished.is_empty());
    }

    #[test]
    fn merge_tables_and_finished_list_scans() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.merge_wikidot_adjacent_simple_tables();
        assert!(stack.finished.is_empty());
        assert!(!stack.wikidot_finished_before_is_explicit_list(0));
        stack.finished = vec![text!("a")];
        assert!(!stack.wikidot_finished_before_is_explicit_list(1));
    }

    #[test]
    fn trailing_break_collapse_and_trailing_line_break_helpers() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.current = vec![Element::LineBreaks(NonZeroU32::new(2).unwrap())];
        stack.collapse_trailing_line_breaks();
        assert_eq!(stack.current, vec![Element::LineBreak]);
        stack.current = vec![Element::LineBreaks(NonZeroU32::new(3).unwrap())];
        stack.collapse_trailing_line_breaks();
        assert_eq!(
            stack.current,
            vec![Element::LineBreaks(NonZeroU32::new(2).unwrap())]
        );
        stack.current = vec![text!("a")];
        stack.ensure_wikidot_trailing_line_break();
        assert_eq!(stack.current.last(), Some(&Element::LineBreak));
        stack.current.clear();
        stack.finished = vec![text!("a")];
        stack.ensure_wikidot_trailing_line_break();
        assert_eq!(stack.finished.last(), Some(&Element::LineBreak));
        stack.finished = vec![text!("a")];
        stack.mark_paragraph_break();
        stack.ensure_wikidot_trailing_line_break();
        assert_eq!(stack.finished, vec![text!("a")]);
    }

    #[test]
    fn anchor_capture_flush_rewrites_chrome_and_run() {
        let mut stack = ParagraphStack::new_wikidot();
        let chrome = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![item(vec![text!("old")])]),
            wikidot_explicit_block: true,
            wikidot_unclosed: true,
            wikidot_marker_head_spawn: false,
        };
        stack.arm_wikidot_anchor_capture(WikidotAnchorCapture::new(
            Some(chrome),
            false,
            false,
        ));
        stack.current = vec![Element::LineBreak, Element::LineBreak, text!("\nbody")];
        stack.flush_anchor_capture();
        assert!(matches!(
            stack.finished.last(),
            Some(Element::List {
                items,
                wikidot_unclosed: false,
                ..
            }) if items.len() == 1
        ));
    }

    #[test]
    fn end_paragraph_at_break_sees_delayed_image_alignment() {
        let image =
            crate::delayed::DelayedElement::tag_image(crate::delayed::DelayedTagImage {
                source: crate::tree::ImageSource::FirstAttachment { size: None },
                link: None,
                target: None,
                alignment: crate::tree::FloatAlignment::parse("="),
                attributes: AttributeMap::new(),
                attribute: crate::delayed::GeneratedImageAttribute::Alt,
                suffix: cow!(""),
                id: crate::delayed::SlotId::new(1),
            });
        let mut stack = ParagraphStack::new_wikidot();
        stack.finished = vec![Element::Delayed(image)];
        stack.end_paragraph_at_break();
        assert_eq!(stack.finished.last(), Some(&text!("\n")));
    }

    #[test]
    fn unwrap_paragraph_at_returns_zero_for_non_container() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.finished = vec![Element::LineBreak];
        assert_eq!(stack.unwrap_paragraph_at(0), 0);
        assert!(stack.finished.is_empty());
    }

    #[test]
    fn wikidot_mark_helpers_noop_on_plain_stack() {
        let mut stack = ParagraphStack::new();
        stack.mark_wikidot_row_suffix_break();
        assert!(!stack.wikidot_row_suffix_break_pending());
        stack.mark_keep_lone_break_before_list();
        assert!(!stack.keep_lone_break_before_list);
        stack.mark_wikidot_footnote_joined_math_break();
        assert!(!stack.current_run.footnote_joined_math_break);
        stack.mark_wikidot_empty_list_break();
        assert!(!stack.wikidot_empty_list_break);
        stack.mark_wikidot_bare_after_explicit_list();
        assert!(!stack.wikidot_bare_after_explicit_list);
        stack.mark_wikidot_scored_post_list_break();
        assert!(!stack.wikidot_scored_post_list_break);
        stack.mark_wikidot_scored_explicit_list_pending();
        assert!(!stack.wikidot_scored_explicit_list_pending);
        stack.clear_wikidot_paired_close_break_marks();
        assert!(!stack.wikidot_bare_after_explicit_list);
        assert!(!stack.wikidot_scored_post_list_break);
        stack.arm_wikidot_stash_br();
        assert_eq!(stack.wikidot_stash_br, StashBrState::Unarmed);
        stack.mark_wikidot_vanished_div_residual();
        assert!(!stack.current_run.unwrapped_after_block_line);
        stack.mark_crossed_collapsible_tail();
        assert!(!stack.crossed_collapsible_tail);
        stack.mark_wikidot_same_line_embed_residual();
        assert!(!stack.current_run.embed_error_residual);
        stack.set_wikidot_post_list_follower_wrap_armed(true);
        assert!(!stack.wikidot_post_list_follower_wrap_armed);
        stack.mark_wikidot_literal_iftags_line();
        assert!(!stack.current_run.literal_iftags_line);
        stack.mark_wikidot_advanced_table_cell();
        assert!(!stack.wikidot_advanced_table_cell);
        stack.mark_wikidot_empty_raw_pair_paragraph();
        assert!(!stack.wikidot_empty_raw_pair_paragraph);
    }

    #[test]
    fn normalize_nested_anchor_heading_keeps_single_close_and_sublist_anchor() {
        let mut header_attrs = AttributeMap::new();
        header_attrs.insert(crate::tree::WIKIDOT_HEADING_BARRIER_MARKER, cow!(""));
        let header = Element::Container(Box::new(Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: crate::tree::HeadingLevel::One,
                has_toc: false,
            }),
            Vec::new(),
            header_attrs,
        )));
        let mut list = explicit_list(vec![item(vec![
            header,
            scored_anchor_open(),
            Element::LineBreak,
            Element::LineBreak,
            container(ContainerType::Paragraph, vec![scored_anchor_open()]),
            container(ContainerType::Paragraph, vec![anchor_close()]),
        ])]);
        ParagraphStack::wikidot_normalize_nested_anchor_heading_list(&mut list);
        assert!(matches!(
            &list,
            Element::List { items, .. }
                if matches!(
                    items.as_slice(),
                    [ListItem::Elements { elements, .. }]
                        if matches!(
                            elements.last(),
                            Some(Element::Container(last))
                                if last.elements() == [anchor_close()]
                        )
                )
        ));

        let nested_sub = ListItem::SubList {
            element: Box::new(explicit_list(vec![item(vec![scored_anchor_open()])])),
        };
        assert!(ParagraphStack::wikidot_list_items_have_anchor(&[
            nested_sub
        ]));
        let nested_plain = ListItem::SubList {
            element: Box::new(explicit_list(vec![item(vec![text!("plain")])])),
        };
        assert!(!ParagraphStack::wikidot_list_items_have_anchor(&[
            nested_plain
        ]));
    }

    #[test]
    fn rewrap_scored_list_lead_without_lead_returns_early() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.wikidot_maybe_rewrap_scored_list_lead(&text!("x"), false);
        assert_eq!(stack.wikidot_scored_list_lead, (0, 0));
    }

    #[test]
    fn stash_partial_after_blank_inserts_leading_break() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.arm_wikidot_stash_br();
        stack.wikidot_note_stash_br_blank();
        stack.push_element(
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("[[span]]")),
                false,
            )),
            false,
        );
        assert!(stack.finished.iter().any(|element| matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container.elements() == [Element::LineBreak]
        )));
        assert!(stack.finished.iter().any(|element| matches!(
            element,
            Element::Partial(PartialElement::InlineSpanOpen(..))
        )));
        assert_eq!(stack.wikidot_stash_br, StashBrState::Unarmed);
    }

    #[test]
    fn literal_table_opener_before_list_skips_prefix_when_finished_nonempty() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.current = vec![text!("[[table]]")];
        stack.finished = vec![text!("prior")];
        let mut item_attributes = AttributeMap::new();
        item_attributes.insert("style", cow!("list-style: none"));
        let synthetic = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("a")]),
                attributes: item_attributes,
            }]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        };
        stack.push_element(synthetic, false);
        assert_eq!(stack.finished.first(), Some(&text!("prior")));
        assert!(
            !stack
                .finished
                .iter()
                .chain(stack.current.iter())
                .any(|e| matches!(e, Element::Text(t) if t.starts_with("\n\n")))
        );
    }

    #[test]
    fn anchor_capture_non_list_chrome_and_empty_capture() {
        let mut stack = ParagraphStack::new_wikidot();
        let chrome = text!("chrome");
        stack.arm_wikidot_anchor_capture(WikidotAnchorCapture::new(
            Some(chrome.clone()),
            false,
            false,
        ));
        stack.push_element(Element::HorizontalRule, false);
        assert!(stack.finished.contains(&chrome));

        let mut stack = ParagraphStack::new_wikidot();
        stack.arm_wikidot_anchor_capture(WikidotAnchorCapture::new(None, false, false));
        stack.current = vec![text!("body")];
        stack.flush_anchor_capture();
        assert!(stack.finished.is_empty());

        let mut stack = ParagraphStack::new_wikidot();
        stack.arm_wikidot_anchor_capture(WikidotAnchorCapture::new(
            Some(text!("chrome")),
            false,
            false,
        ));
        stack.current = vec![text!("body")];
        stack.flush_anchor_capture();
        assert_eq!(stack.finished, vec![text!("chrome")]);
    }

    #[test]
    fn depth_drop_chain_and_nested_container_skip_paths() {
        let attrs = AttributeMap::new();
        let mut chain = vec![Element::LineBreak];
        super::super::lower_scored_depth_drop_chain(&mut chain, 1, &attrs, None);
        assert_eq!(chain.len(), 2);

        let mut nested = vec![container(
            ContainerType::Blockquote,
            vec![container(
                ContainerType::Blockquote,
                vec![scored_anchor_open(), text!("x")],
            )],
        )];
        super::super::lower_scored_depth_drop_chain(&mut nested, 2, &attrs, None);
        assert!(matches!(
            &nested[0],
            Element::Container(bq)
                if matches!(
                    bq.elements(),
                    [Element::Container(child), Element::Anchor { elements, .. }]
                        if elements.is_empty()
                )
        ));
        let mut shallow = vec![text!("x")];
        super::super::lower_scored_depth_drop_chain(&mut shallow, 2, &attrs, None);
        assert_eq!(shallow.len(), 1);
    }

    #[test]
    fn mark_wikidot_empty_heading_boundary_ignores_non_wikidot_stack() {
        let mut stack = ParagraphStack::new();
        stack.mark_wikidot_empty_heading_boundary();
        assert_eq!(stack.wikidot_after_empty_heading_finished_len, None);
    }

    #[test]
    fn stack_content_and_block_predicates_cover_delayed_and_separator() {
        assert!(!ParagraphStack::wikidot_element_is_content(
            &Element::Delayed(crate::delayed::DelayedElement::typography_boundary())
        ));
        assert!(ParagraphStack::wikidot_element_holds_nondissolving_block(
            &Element::ContentSeparator
        ));
    }

    #[test]
    fn stack_push_element_splits_pending_literal_div_newline() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.literal_div_run.enable_wrap();
        stack.literal_div_run.note_pending();
        stack.current = vec![text!("before")];
        stack.push_element(text!("\nafter"), false);
        assert_eq!(
            stack.current,
            vec![text!("before"), Element::LineBreak, text!("after")]
        );
    }

    #[test]
    fn stack_suppression_seam_arms_post_list_break_and_wrap() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.arm_wikidot_seam_keep_post_list_break(true);
        assert!(stack.suppression_seams.keep_post_list_break);

        stack.paragraph_break_since_element = true;
        let items = vec![
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
            Element::Delayed(crate::delayed::DelayedElement::suppressed(&[])),
            Element::LineBreak,
            text!("body"),
        ];
        stack.arm_wikidot_seam_wrap_paragraph(&items);
        assert!(stack.suppression_seams.wrap_paragraph);
    }
}
