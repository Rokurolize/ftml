use super::Parser;
use crate::parsing::condition::SplitDelimiter;
use crate::parsing::{ExtractedToken, Token};
use crate::preproc::LiteralRegionIndex;
use std::collections::BTreeMap;

const COLLAPSIBLE: u16 = 1 << 0;
const QUOTE_BOUNDARY_CLOSES_BODY: u16 = 1 << 1;
const PENDING_COLLAPSIBLE_CLOSER: u16 = 1 << 2;
const COLLAPSIBLE_CLOSED_AT_DEEPER_QUOTE: u16 = 1 << 3;
const SIMPLE_TABLE_CELL: u16 = 1 << 4;
const MIXED_PARAGRAPH_OWNERSHIP: u16 = 1 << 5;
const COLLAPSIBLE_CONTENT_CLOSED: u16 = 1 << 6;
const IFTAGS_LITERAL_SPAN: u16 = 1 << 7;
const DEFINITION_LIST_LINE: u16 = 1 << 8;
const SINGLE_LINE_CONTENT: u16 = 1 << 9;
const DIV_LITERAL_RECOVERED: u16 = 1 << 10;
const MODULE_EMPTY_BODY: u16 = 1 << 11;
const HEADING_LINE: u16 = 1 << 12;
/// Parsing the body of an advanced `[[cell]]` / `[[hcell]]` block (legacy `[[table]]` grid).
const ADVANCED_TABLE_CELL_BODY: u16 = 1 << 13;
const BIBLIOGRAPHY_SPLIT_TAIL: u16 = 1 << 14;
const MODULE_LINE_VANISHED: u16 = 1 << 15;

const SCORED_DIV_DIRECT_INACTIVE: u32 = u32::MAX;

const LIST_DEPTH_AT_FOOTNOTE_NONE: u32 = u32::MAX;

const FOOTNOTE_BODY_HEAD_NONE: u32 = u32::MAX;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct WikidotDivStreamMark {
    pub(super) balance_before: u32,
    pub(super) ends_after: u32,
    pub(super) own_line_closers: u32,
    pub(super) ends_after_document: u32,
    pub(super) line_initial_closers_after: u32,
}

const YIELDED_FOOTNOTE_CLOSER: u16 = 1 << 15;

const ROW_SUFFIX_INACTIVE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RowSuffixCut {
    None,
    Div,
    Collapsible,
    Note,
    Align,
}

const CROSSED_CLOSE_SLOTS: u16 = 0b1_1111;
const CROSSED_COLLAPSIBLE_TAIL: u16 = 1 << 5;
const PENDING_NOTE_LIST_CLOSER: u16 = 1 << 6;
const SUPPRESS_FOOTNOTE_LIST_BREAK: u16 = 1 << 7;
const ADVANCED_CELL_PARAGRAPH: u16 = 1 << 8;
const ROW_ABSORB_DIV_CLOSE: u16 = 1 << 9;
const PENDING_DIV_CLOSER: u16 = 1 << 10;
const ROW_ABSORB_DIV_CLOSE_SEEN: u16 = 1 << 11;
const QUOTE_BOUNDARY_BREAK_LEADS_PARAGRAPH: u16 = 1 << 12;
/// An explicit UL/OL soft-ended before any `[[li]]` head in its body
/// (BRIEF-UE57b): the list rule returns `Elements::None` so the head
/// line emits nothing at all (live's evaporation). Bit 13 belongs to
/// CROSS_LIST_TERMINATED_BODY (PR #1242).
const EVAPORATED_LIST: u16 = 1 << 14;

const SIMPLE_TABLE_CROSS_CLOSERS_MASK: u16 = (1 << 10) - 1;
const UNDERSCORE_BREAK_BEFORE_PRE_BREAK_LINE: u16 = 1 << 13;
const WIKIDOT_EMPTY_HEADING_BOUNDARY: u16 = 1 << 12;
const WIKIDOT_MATH_IMAGE_OCCUPIED: u16 = 1 << 14;
const WIKIDOT_EMPTY_LIST_MARKER_BOUNDARY: u16 = 1 << 15;

/// A note/div/collapsible body that was terminated by an item's own
/// `[[/li]]` close inside a list item: its body's final paragraph keeps
/// the trailing line break (u10; g1/g4/g5/g6). The closer byte itself is
/// recorded in the Rc'd `cross_li_terminated_at` cache slot.
/// A note/div/collapsible body that was terminated by any list close
/// (`[[/li]]`/`[[/ul]]`/`[[/ol]]`) inside a list item: the item and list
/// trailing-break pushes are suppressed (g8/s2/s3, and g1 with bit 12).
const CROSS_LIST_TERMINATED_BODY: u16 = 1 << 13;

fn crossed_close_slot(name: &str) -> Option<(u16, u16)> {
    let name = name.strip_prefix("block-").unwrap_or(name);
    if name.eq_ignore_ascii_case("div") {
        Some((0, 3))
    } else if name.eq_ignore_ascii_case("collapsible") {
        Some((2, 1))
    } else if name.eq_ignore_ascii_case("blockquote") {
        Some((3, 1))
    } else if name.eq_ignore_ascii_case("anchor") || name.eq_ignore_ascii_case("a") {
        Some((4, 1))
    } else {
        None
    }
}

/// Grouped Wikidot boundary and continuation flags carried on `Parser` and rule-attempt memo keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) struct WikidotBoundaryState {
    pub(super) in_footnote: bool,
    pub(super) in_note: bool,
    pub(super) in_color: bool,
    pub(super) has_footnote_block: bool,
    pub(super) start_of_line: bool,
}

impl WikidotBoundaryState {
    #[inline]
    pub(super) fn new(has_footnote_block: bool) -> Self {
        Self {
            in_footnote: false,
            in_note: false,
            in_color: false,
            has_footnote_block,
            start_of_line: true,
        }
    }

    #[inline]
    pub(super) fn for_attempt_key(self) -> Self {
        Self {
            start_of_line: false,
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct WikidotState {
    div_body_depth: u16,
    exhibited_body_depth: u16,
    scored_div_body_depth: u16,
    scored_div_direct_start: u32,
    scored_div_direct_depth: u16,
    scored_span_body_depth: u16,
    span_body_depth: u16,
    size_body_depth: u16,
    anchor_body_depth: u16,
    bibliography_body_depth: u16,
    bibliography_parse_body_depth: u16,
    literal_triple_link_depth: u8,
    simple_table_crossed_closers: u16,
    center_body_depth: u16,
    center_line: bool,
    flags: u16,
    /// List-cross closers that ended an outer body early. A separate field
    /// because the high bits of `flags` are MODULE_EMPTY_BODY, HEADING_LINE,
    /// ADVANCED_TABLE_CELL_BODY, and BIBLIOGRAPHY_SPLIT_TAIL. Packing the
    /// collapsible count into bit 13 made every advanced-cell parse swallow
    /// `[[/collapsible]]`. Bits 5 and up hold the one-bit states (see the
    /// CROSSED_COLLAPSIBLE_TAIL and sibling constants); bit 13 is
    /// CROSS_LIST_TERMINATED_BODY (PR #1242); bit 14 is EVAPORATED_LIST
    /// (BRIEF-UE57b, cleared in the list rule of the same attempt).
    crossed_closes: u16,
    list_depth_at_footnote: u32,
    footnote_body_head_byte: u32,
    row_suffix_at: u32,
    row_suffix_cut: RowSuffixCut,
    render_interior_row_cut: RowSuffixCut,
}

impl Default for WikidotState {
    fn default() -> Self {
        Self {
            div_body_depth: 0,
            exhibited_body_depth: 0,
            scored_div_body_depth: 0,
            scored_div_direct_start: SCORED_DIV_DIRECT_INACTIVE,
            scored_div_direct_depth: 0,
            scored_span_body_depth: 0,
            span_body_depth: 0,
            size_body_depth: 0,
            anchor_body_depth: 0,
            bibliography_body_depth: 0,
            bibliography_parse_body_depth: 0,
            literal_triple_link_depth: 0,
            simple_table_crossed_closers: 0,
            center_body_depth: 0,
            center_line: false,
            flags: 0,
            crossed_closes: 0,
            list_depth_at_footnote: LIST_DEPTH_AT_FOOTNOTE_NONE,
            footnote_body_head_byte: FOOTNOTE_BODY_HEAD_NONE,
            row_suffix_at: ROW_SUFFIX_INACTIVE,
            row_suffix_cut: RowSuffixCut::None,
            render_interior_row_cut: RowSuffixCut::None,
        }
    }
}

impl WikidotState {
    pub(super) fn attempt_key(self) -> Self {
        Self {
            div_body_depth: self.div_body_depth.min(1),
            scored_div_body_depth: self.scored_div_body_depth.min(1),
            center_body_depth: self.center_body_depth.min(1),
            row_suffix_at: ROW_SUFFIX_INACTIVE,
            row_suffix_cut: RowSuffixCut::None,
            render_interior_row_cut: RowSuffixCut::None,
            ..self
        }
    }

    pub(super) fn apply_cached_success(&mut self, cached: Self) {
        *self = Self {
            div_body_depth: self.div_body_depth,
            scored_div_body_depth: self.scored_div_body_depth,
            center_body_depth: self.center_body_depth,
            ..cached
        };
    }
}

impl Parser<'_, '_> {
    pub(crate) fn mark_wikidot_math_image_occupied(&mut self) {
        self.wikidot.simple_table_crossed_closers |= WIKIDOT_MATH_IMAGE_OCCUPIED;
    }

    pub(crate) fn take_wikidot_math_image_occupied(&mut self) -> bool {
        let marked =
            self.wikidot.simple_table_crossed_closers & WIKIDOT_MATH_IMAGE_OCCUPIED != 0;
        self.wikidot.simple_table_crossed_closers &= !WIKIDOT_MATH_IMAGE_OCCUPIED;
        marked
    }

    pub(crate) fn mark_wikidot_empty_list_marker_boundary(&mut self) {
        self.wikidot.simple_table_crossed_closers |= WIKIDOT_EMPTY_LIST_MARKER_BOUNDARY;
    }

    pub(crate) fn take_wikidot_empty_list_marker_boundary(&mut self) -> bool {
        let marked = self.wikidot.simple_table_crossed_closers
            & WIKIDOT_EMPTY_LIST_MARKER_BOUNDARY
            != 0;
        self.wikidot.simple_table_crossed_closers &= !WIKIDOT_EMPTY_LIST_MARKER_BOUNDARY;
        marked
    }

    pub(crate) fn mark_wikidot_empty_heading_boundary(&mut self) {
        self.wikidot.simple_table_crossed_closers |= WIKIDOT_EMPTY_HEADING_BOUNDARY;
    }

    pub(crate) fn take_wikidot_empty_heading_boundary(&mut self) -> bool {
        let marked = self.wikidot.simple_table_crossed_closers
            & WIKIDOT_EMPTY_HEADING_BOUNDARY
            != 0;
        self.wikidot.simple_table_crossed_closers &= !WIKIDOT_EMPTY_HEADING_BOUNDARY;
        marked
    }

    pub(crate) fn set_wikidot_literal_list_close_at(&mut self, byte: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_literal_list_close_bytes
            .insert(byte);
    }

    pub(crate) fn clear_wikidot_literal_list_close_at(&mut self, byte: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_literal_list_close_bytes
            .remove(&byte);
    }

    pub(crate) fn is_wikidot_literal_list_close_at(&self, byte: usize) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_literal_list_close_bytes
            .contains(&byte)
    }
    #[inline]
    pub(crate) fn in_wikidot_bibliography_body(&self) -> bool {
        self.wikidot.bibliography_body_depth > 0
    }

    #[inline]
    pub(crate) fn enter_wikidot_bibliography_body(&mut self) {
        self.wikidot.bibliography_body_depth =
            self.wikidot.bibliography_body_depth.saturating_add(1);
    }

    #[inline]
    pub(crate) fn leave_wikidot_bibliography_body(&mut self) {
        self.wikidot.bibliography_body_depth =
            self.wikidot.bibliography_body_depth.saturating_sub(1);
    }

    #[inline]
    pub(crate) fn in_bibliography_parse_body(&self) -> bool {
        self.wikidot.bibliography_parse_body_depth > 0
    }

    #[inline]
    pub(crate) fn enter_bibliography_parse_body(&mut self) {
        self.wikidot.bibliography_parse_body_depth =
            self.wikidot.bibliography_parse_body_depth.saturating_add(1);
    }

    #[inline]
    pub(crate) fn leave_bibliography_parse_body(&mut self) {
        self.wikidot.bibliography_parse_body_depth =
            self.wikidot.bibliography_parse_body_depth.saturating_sub(1);
    }

    #[inline]
    pub(crate) fn in_wikidot_div_body(&self) -> bool {
        self.wikidot.div_body_depth > 0
    }

    #[inline]
    pub(crate) fn wikidot_div_opener_is_excess(&self, opener_start: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_div_stream_marks
            .get(&opener_start)
            .is_some_and(|mark| mark.ends_after <= mark.balance_before)
    }

    #[inline]
    pub(crate) fn wikidot_div_opener_is_excess_for_inline(
        &self,
        opener_start: usize,
    ) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_div_stream_marks
            .get(&opener_start)
            .is_some_and(|mark| {
                mark.ends_after_document
                    .saturating_sub(mark.own_line_closers)
                    <= mark.balance_before
            })
    }

    #[inline]
    pub(crate) fn wikidot_div_opener_has_inline_surplus(
        &self,
        opener_start: usize,
    ) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_div_stream_marks
            .get(&opener_start)
            .is_some_and(|mark| mark.line_initial_closers_after > mark.balance_before)
    }

    #[inline]
    pub(crate) fn enter_wikidot_div_body(&mut self) {
        self.wikidot.div_body_depth = self.wikidot.div_body_depth.saturating_add(1);
    }

    #[inline]
    pub(crate) fn leave_wikidot_div_body(&mut self) {
        self.wikidot.div_body_depth = self.wikidot.div_body_depth.saturating_sub(1);
    }

    #[inline]
    pub(crate) fn in_exhibited_body(&self) -> bool {
        self.wikidot.exhibited_body_depth > 0
    }

    #[inline]
    pub(crate) fn enter_exhibited_body(&mut self) {
        self.wikidot.exhibited_body_depth =
            self.wikidot.exhibited_body_depth.saturating_add(1);
    }

    #[inline]
    pub(crate) fn leave_exhibited_body(&mut self) {
        self.wikidot.exhibited_body_depth =
            self.wikidot.exhibited_body_depth.saturating_sub(1);
    }

    #[inline]
    pub(crate) fn wikidot_row_absorb_div_close(&self) -> bool {
        self.wikidot.crossed_closes & ROW_ABSORB_DIV_CLOSE != 0
    }

    #[inline]
    pub(crate) fn set_wikidot_row_absorb_div_close(&mut self, value: bool) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            ROW_ABSORB_DIV_CLOSE,
            value,
        );
    }

    #[inline]
    pub(crate) fn take_wikidot_row_absorb_div_close(&mut self) -> bool {
        let value = self.wikidot.crossed_closes & ROW_ABSORB_DIV_CLOSE != 0;
        self.set_wikidot_row_absorb_div_close(false);
        value
    }

    #[inline]
    pub(crate) fn mark_wikidot_row_absorb_div_close_seen(&mut self) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            ROW_ABSORB_DIV_CLOSE_SEEN,
            true,
        );
    }

    #[inline]
    pub(crate) fn wikidot_row_absorb_div_close_seen(&self) -> bool {
        self.wikidot.crossed_closes & ROW_ABSORB_DIV_CLOSE_SEEN != 0
    }

    pub(crate) fn take_wikidot_row_absorb_div_close_seen(&mut self) -> bool {
        let value = self.wikidot_row_absorb_div_close_seen();
        set_flag(
            &mut self.wikidot.crossed_closes,
            ROW_ABSORB_DIV_CLOSE_SEEN,
            false,
        );
        value
    }

    #[inline]
    pub(crate) fn enter_wikidot_scored_div_body(&mut self) {
        self.wikidot.scored_div_body_depth =
            self.wikidot.scored_div_body_depth.saturating_add(1);
    }

    #[inline]
    pub(crate) fn leave_wikidot_scored_div_body(&mut self) {
        self.wikidot.scored_div_body_depth =
            self.wikidot.scored_div_body_depth.saturating_sub(1);
    }

    #[inline]
    pub(crate) fn enter_wikidot_scored_div_direct_body(
        &mut self,
        body_start: usize,
        boundary_depth: usize,
    ) -> (u32, u16) {
        let saved = (
            self.wikidot.scored_div_direct_start,
            self.wikidot.scored_div_direct_depth,
        );
        self.wikidot.scored_div_direct_start =
            u32::try_from(body_start).unwrap_or(SCORED_DIV_DIRECT_INACTIVE - 1);
        self.wikidot.scored_div_direct_depth =
            boundary_depth.min(u16::MAX as usize) as u16;
        saved
    }

    #[inline]
    pub(crate) fn leave_wikidot_scored_div_direct_body(&mut self, saved: (u32, u16)) {
        self.wikidot.scored_div_direct_start = saved.0;
        self.wikidot.scored_div_direct_depth = saved.1;
    }

    pub(crate) fn wikidot_scored_div_first_line_suppresses_at(&self, pos: usize) -> bool {
        if !self.settings().layout.legacy() || self.discarding_hidden_body() {
            return false;
        }
        let body_start = self.wikidot.scored_div_direct_start;
        if body_start == SCORED_DIV_DIRECT_INACTIVE {
            return false;
        }
        let body_start = body_start as usize;
        if pos < body_start {
            return false;
        }
        self.full_text()
            .inner()
            .get(body_start..pos)
            .is_some_and(|gap| {
                gap.bytes()
                    .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            })
    }

    pub(crate) fn wikidot_in_scored_div_direct_body(&self) -> bool {
        if !self.settings().layout.legacy() || self.discarding_hidden_body() {
            return false;
        }
        let body_start = self.wikidot.scored_div_direct_start;
        if body_start == SCORED_DIV_DIRECT_INACTIVE {
            return false;
        }
        self.body_end_boundary_depth()
            == self.wikidot.scored_div_direct_depth as usize + 1
    }

    pub(crate) fn wikidot_line_flat_closer_byte(&self, from: usize) -> Option<usize> {
        let source = self.full_text().inner();
        let line_end = source[from..]
            .find('\n')
            .map_or(source.len(), |offset| from + offset);
        let cache = self.shared.store.memos.borrow();
        cache
            .wikidot_block_pairs
            .closers_between(from, line_end)
            .find(|(_, pair)| {
                pair.flat
                    && pair.kind.emits_flat()
                    && !(pair.kind
                        == crate::parsing::parser::block_pairs::WikidotBlockKind::Div
                        && pair.scored)
            })
            .map(|(byte, _)| byte)
    }

    pub(crate) fn wikidot_line_flat_div_body_byte(&self, from: usize) -> Option<usize> {
        let source = self.full_text().inner();
        let line_end = from + source[from..].find('\n')?;
        let cache = self.shared.store.memos.borrow();
        cache
            .wikidot_block_pairs
            .heads_between(from, line_end)
            .any(|pair| pair.flat && pair.kind.emits_flat() && !pair.scored)
            .then_some(line_end + 1)
    }

    pub(crate) fn wikidot_scored_div_trailing_trims_marker_space(
        &self,
        after_marker: usize,
    ) -> bool {
        if !self.wikidot_in_scored_div_direct_body() {
            return false;
        }
        self.full_text()
            .inner()
            .get(after_marker..)
            .is_some_and(|rest| {
                let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n', '\x0b']);
                trimmed
                    .get(..8)
                    .is_some_and(|head| head.eq_ignore_ascii_case("[[/div]]"))
            })
    }

    pub(crate) fn wikidot_scored_div_suppresses_align_at(
        &self,
        opener_start: usize,
        close_name: &str,
    ) -> bool {
        if !self.wikidot_in_scored_div_direct_body() {
            return false;
        }
        if self.wikidot_scored_div_first_line_suppresses_at(opener_start) {
            return true;
        }
        let source = self.full_text().inner();
        let close_len = close_name.len() + 5;
        let closer_byte = if let Some(pair) =
            self.wikidot_block_pair_at_head_byte(opener_start)
            && matches!(
                pair.kind,
                crate::parsing::parser::block_pairs::WikidotBlockKind::AlignLeft
                    | crate::parsing::parser::block_pairs::WikidotBlockKind::AlignRight
                    | crate::parsing::parser::block_pairs::WikidotBlockKind::AlignCenter
                    | crate::parsing::parser::block_pairs::WikidotBlockKind::AlignJustify
            ) {
            Some(pair.closer_byte)
        } else {
            find_line_owned_align_close_byte(source, opener_start, close_name)
        };
        let Some(closer_byte) = closer_byte else {
            return false;
        };
        let Some(after_close) = source.get(closer_byte + close_len..) else {
            return false;
        };
        let rest = after_close.trim_start_matches([' ', '\t', '\r', '\n']);
        rest.get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/div]]"))
    }

    #[inline]
    pub(crate) fn enter_wikidot_span_body(&mut self, scored: bool) {
        if scored {
            self.wikidot.scored_span_body_depth =
                self.wikidot.scored_span_body_depth.saturating_add(1);
        } else {
            self.wikidot.span_body_depth = self.wikidot.span_body_depth.saturating_add(1);
        }
    }

    #[inline]
    pub(crate) fn leave_wikidot_span_body(&mut self, scored: bool) {
        if scored {
            self.wikidot.scored_span_body_depth =
                self.wikidot.scored_span_body_depth.saturating_sub(1);
        } else {
            self.wikidot.span_body_depth = self.wikidot.span_body_depth.saturating_sub(1);
        }
    }

    #[inline]
    pub(crate) fn in_wikidot_span_body(&self) -> bool {
        self.wikidot.span_body_depth > 0
    }

    #[inline]
    pub(crate) fn wikidot_span_body_depth(&self) -> u16 {
        self.wikidot.span_body_depth
    }

    #[inline]
    pub(crate) fn enter_wikidot_size_body(&mut self) {
        self.wikidot.size_body_depth = self.wikidot.size_body_depth.saturating_add(1);
    }

    #[inline]
    pub(crate) fn leave_wikidot_size_body(&mut self) {
        self.wikidot.size_body_depth = self.wikidot.size_body_depth.saturating_sub(1);
    }

    #[inline]
    pub(crate) fn in_wikidot_size_body(&self) -> bool {
        self.wikidot.size_body_depth > 0
    }

    #[inline]
    pub(crate) fn wikidot_size_body_depth(&self) -> u16 {
        self.wikidot.size_body_depth
    }

    #[inline]
    pub(crate) fn enter_wikidot_anchor_body(&mut self) {
        self.wikidot.anchor_body_depth = self.wikidot.anchor_body_depth.saturating_add(1);
    }

    #[inline]
    pub(crate) fn leave_wikidot_anchor_body(&mut self) {
        self.wikidot.anchor_body_depth = self.wikidot.anchor_body_depth.saturating_sub(1);
    }

    #[inline]
    pub(crate) fn in_wikidot_anchor_body(&self) -> bool {
        self.wikidot.anchor_body_depth > 0
    }

    #[inline]
    pub(crate) fn in_wikidot_literal_alias_body(&self) -> bool {
        self.wikidot.scored_div_body_depth > 0 || self.in_wikidot_scored_span_body()
    }

    #[inline]
    pub(crate) fn in_wikidot_scored_span_body(&self) -> bool {
        self.wikidot.scored_span_body_depth > 0
    }

    #[inline]
    pub(crate) fn wikidot_scored_span_body_depth(&self) -> u16 {
        self.wikidot.scored_span_body_depth
    }

    #[inline]
    pub(crate) fn in_wikidot_scored_div_body(&self) -> bool {
        self.wikidot.scored_div_body_depth > 0
    }

    pub(crate) fn wikidot_li_opener_shares_list_line(&self) -> bool {
        self.wikidot_li_collect_head().is_some_and(|li_start| {
            let text = self.full_text().inner();
            let line_start = text[..li_start].rfind('\n').map_or(0, |index| index + 1);
            let prefix = text[line_start..li_start].to_ascii_lowercase();
            prefix.contains("[[ol") || prefix.contains("[[ul")
        })
    }

    #[inline]
    pub(crate) fn in_wikidot_literal_triple_link(&self) -> bool {
        self.wikidot.literal_triple_link_depth > 0
    }

    #[inline]
    pub(crate) fn enter_wikidot_literal_triple_link(&mut self) {
        self.wikidot.literal_triple_link_depth =
            self.wikidot.literal_triple_link_depth.saturating_add(1);
    }

    #[inline]
    pub(crate) fn leave_wikidot_literal_triple_link(&mut self) {
        self.wikidot.literal_triple_link_depth =
            self.wikidot.literal_triple_link_depth.saturating_sub(1);
    }

    #[inline]
    pub(crate) fn clear_wikidot_literal_triple_links(&mut self) {
        self.wikidot.literal_triple_link_depth = 0;
    }

    pub(crate) fn in_wikidot_collapsible(&self) -> bool {
        self.wikidot.flags & COLLAPSIBLE != 0
    }

    pub(crate) fn quote_boundary_closes_body(&self) -> bool {
        self.wikidot.flags & QUOTE_BOUNDARY_CLOSES_BODY != 0
    }

    pub(crate) fn pending_wikidot_collapsible_closer(&self) -> bool {
        self.wikidot.flags & PENDING_COLLAPSIBLE_CLOSER != 0
    }

    pub(crate) fn wikidot_collapsible_closed_at_deeper_quote(&self) -> bool {
        self.wikidot.flags & COLLAPSIBLE_CLOSED_AT_DEEPER_QUOTE != 0
    }

    pub(crate) fn set_in_wikidot_collapsible(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, COLLAPSIBLE, value);
    }

    pub(crate) fn set_quote_boundary_closes_body(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, QUOTE_BOUNDARY_CLOSES_BODY, value);
    }

    pub(crate) fn set_pending_wikidot_collapsible_closer(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, PENDING_COLLAPSIBLE_CLOSER, value);
    }

    pub(crate) fn record_wikidot_crossed_close(&mut self, block_rule_name: &str) {
        let Some((shift, max)) = crossed_close_slot(block_rule_name) else {
            return;
        };
        if (self.wikidot.crossed_closes >> shift) & max < max {
            self.wikidot.crossed_closes += 1 << shift;
        }
    }

    pub(crate) fn has_wikidot_crossed_close(&self) -> bool {
        self.wikidot.crossed_closes & CROSSED_CLOSE_SLOTS != 0
    }

    pub(crate) fn take_wikidot_crossed_close(&mut self, end_name: &str) -> bool {
        let Some((shift, max)) = crossed_close_slot(end_name) else {
            return false;
        };
        if (self.wikidot.crossed_closes >> shift) & max == 0 {
            return false;
        }
        self.wikidot.crossed_closes -= 1 << shift;
        true
    }

    pub(crate) fn record_wikidot_cross_li_terminated_at(&mut self, closer_byte: usize) {
        self.shared.store.cursor.borrow_mut().cross_li_terminated_at = Some(closer_byte);
    }

    pub(crate) fn take_wikidot_cross_li_terminated_at(&mut self) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .cross_li_terminated_at
            .take()
    }

    pub(crate) fn record_wikidot_cross_list_terminated_body(&mut self) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            CROSS_LIST_TERMINATED_BODY,
            true,
        );
    }

    pub(crate) fn wikidot_cross_list_terminated_body(&self) -> bool {
        self.wikidot.crossed_closes & CROSS_LIST_TERMINATED_BODY != 0
    }

    pub(crate) fn take_wikidot_cross_list_terminated_body(&mut self) -> bool {
        if self.wikidot.crossed_closes & CROSS_LIST_TERMINATED_BODY == 0 {
            return false;
        }
        set_flag(
            &mut self.wikidot.crossed_closes,
            CROSS_LIST_TERMINATED_BODY,
            false,
        );
        true
    }

    pub(crate) fn in_wikidot_center_body(&self) -> bool {
        self.wikidot.center_body_depth > 0
    }

    pub(crate) fn enter_wikidot_center_body(&mut self) {
        self.wikidot.center_body_depth = self.wikidot.center_body_depth.saturating_add(1);
    }

    pub(crate) fn leave_wikidot_center_body(&mut self) {
        self.wikidot.center_body_depth = self.wikidot.center_body_depth.saturating_sub(1);
    }

    pub(crate) fn mark_wikidot_collapsible_content_closed(&mut self) {
        set_flag(&mut self.wikidot.flags, COLLAPSIBLE_CONTENT_CLOSED, true);
    }

    pub(crate) fn take_wikidot_collapsible_content_closed(&mut self) -> bool {
        let closed = self.wikidot.flags & COLLAPSIBLE_CONTENT_CLOSED != 0;
        set_flag(&mut self.wikidot.flags, COLLAPSIBLE_CONTENT_CLOSED, false);
        closed
    }

    pub(crate) fn set_wikidot_row_suffix_at(&mut self, byte: usize) {
        self.wikidot.row_suffix_at =
            u32::try_from(byte).unwrap_or(ROW_SUFFIX_INACTIVE - 1);
    }

    pub(crate) fn set_wikidot_row_suffix_cut(&mut self, cut: RowSuffixCut) {
        self.wikidot.row_suffix_cut = cut;
    }

    pub(crate) fn wikidot_row_suffix_cut(&self) -> RowSuffixCut {
        self.wikidot.row_suffix_cut
    }

    pub(crate) fn set_wikidot_render_interior_row_cut(&mut self, cut: RowSuffixCut) {
        self.wikidot.render_interior_row_cut = cut;
    }

    pub(crate) fn wikidot_render_interior_row_cut(&self) -> RowSuffixCut {
        self.wikidot.render_interior_row_cut
    }

    pub(crate) fn clear_wikidot_render_interior_row_cut(&mut self) {
        self.wikidot.render_interior_row_cut = RowSuffixCut::None;
    }

    pub(crate) fn wikidot_row_suffix_at(&self) -> Option<usize> {
        match self.wikidot.row_suffix_at {
            ROW_SUFFIX_INACTIVE => None,
            at => Some(at as usize),
        }
    }

    pub(crate) fn clear_wikidot_row_suffix_at(&mut self) {
        self.wikidot.row_suffix_at = ROW_SUFFIX_INACTIVE;
        self.wikidot.row_suffix_cut = RowSuffixCut::None;
    }

    pub(crate) fn set_wikidot_collapsible_closed_at_deeper_quote(&mut self, value: bool) {
        set_flag(
            &mut self.wikidot.flags,
            COLLAPSIBLE_CLOSED_AT_DEEPER_QUOTE,
            value,
        );
    }

    pub(crate) fn in_wikidot_iftags_span(&self) -> bool {
        self.in_wikidot_iftags_span_at(self.current().span_start())
    }

    pub(crate) fn in_wikidot_iftags_span_flag(&self) -> bool {
        self.wikidot.flags & IFTAGS_LITERAL_SPAN != 0
    }

    pub(crate) fn in_wikidot_iftags_span_at(&self, position: usize) -> bool {
        self.in_wikidot_iftags_span_flag()
            && self
                .wikidot_iftags_body_end()
                .is_none_or(|designated| position < designated)
    }

    pub(crate) fn set_in_wikidot_iftags_span(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, IFTAGS_LITERAL_SPAN, value);
    }

    pub(crate) fn in_wikidot_definition_list_line(&self) -> bool {
        self.wikidot.flags & DEFINITION_LIST_LINE != 0
    }

    pub(crate) fn set_in_wikidot_definition_list_line(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, DEFINITION_LIST_LINE, value);
    }

    pub(crate) fn in_wikidot_single_line_content(&self) -> bool {
        self.wikidot.flags & SINGLE_LINE_CONTENT != 0
    }

    pub(crate) fn set_in_wikidot_single_line_content(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, SINGLE_LINE_CONTENT, value);
    }

    pub(crate) fn in_wikidot_center_line(&self) -> bool {
        self.wikidot.center_line
    }

    pub(crate) fn set_in_wikidot_center_line(&mut self, value: bool) {
        self.wikidot.center_line = value;
    }

    pub(crate) fn in_wikidot_heading_line(&self) -> bool {
        self.wikidot.flags & HEADING_LINE != 0
    }

    pub(crate) fn set_in_wikidot_heading_line(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, HEADING_LINE, value);
    }

    pub(crate) fn in_wikidot_advanced_table_cell_body(&self) -> bool {
        self.wikidot.flags & ADVANCED_TABLE_CELL_BODY != 0
    }

    pub(crate) fn set_in_wikidot_advanced_table_cell_body(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, ADVANCED_TABLE_CELL_BODY, value);
        let mut cache = self.shared.store.cursor.borrow_mut();
        if value {
            cache
                .advanced_cell_span_depths
                .push(self.wikidot_span_body_depth());
            cache
                .advanced_cell_size_depths
                .push(self.wikidot_size_body_depth());
        } else {
            cache.advanced_cell_span_depths.pop();
            cache.advanced_cell_size_depths.pop();
        }
    }

    /// Whether the innermost open span body opened after the innermost
    /// advanced-table-cell body entry (i.e. the span is inside the cell,
    /// not enclosing it). Live: an align inside a cell keeps its span head
    /// breaks only in this case; a span enclosing the cell absorbs them.
    pub(crate) fn wikidot_span_opened_inside_cell(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        cache
            .advanced_cell_span_depths
            .last()
            .is_some_and(|depth| self.wikidot_span_body_depth() > *depth)
    }

    pub(crate) fn wikidot_size_opened_inside_cell(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        cache
            .advanced_cell_size_depths
            .last()
            .is_some_and(|depth| self.wikidot_size_body_depth() > *depth)
    }

    pub(crate) fn arm_wikidot_advanced_cell_paragraph(&mut self) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            ADVANCED_CELL_PARAGRAPH,
            true,
        );
    }

    pub(crate) fn take_wikidot_advanced_cell_paragraph(&mut self) -> bool {
        let armed = self.wikidot.crossed_closes & ADVANCED_CELL_PARAGRAPH != 0;
        set_flag(
            &mut self.wikidot.crossed_closes,
            ADVANCED_CELL_PARAGRAPH,
            false,
        );
        armed
    }

    pub(crate) fn clear_wikidot_advanced_cell_paragraph(&mut self) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            ADVANCED_CELL_PARAGRAPH,
            false,
        );
    }

    pub(crate) fn bibliography_split_tail(&self) -> bool {
        self.wikidot.flags & BIBLIOGRAPHY_SPLIT_TAIL != 0
    }

    pub(crate) fn set_bibliography_split_tail(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, BIBLIOGRAPHY_SPLIT_TAIL, value);
    }

    pub(crate) fn set_crossed_collapsible_tail(&mut self, value: bool) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            CROSSED_COLLAPSIBLE_TAIL,
            value,
        );
    }

    pub(crate) fn set_wikidot_evaporated_list(&mut self, value: bool) {
        set_flag(&mut self.wikidot.crossed_closes, EVAPORATED_LIST, value);
    }

    pub(crate) fn take_wikidot_evaporated_list(&mut self) -> bool {
        let marked = self.wikidot.crossed_closes & EVAPORATED_LIST != 0;
        set_flag(&mut self.wikidot.crossed_closes, EVAPORATED_LIST, false);
        marked
    }

    pub(crate) fn mark_wikidot_underscore_break_before_pre_break_line(&mut self) {
        self.wikidot.simple_table_crossed_closers |=
            UNDERSCORE_BREAK_BEFORE_PRE_BREAK_LINE;
    }

    pub(crate) fn take_wikidot_underscore_break_before_pre_break_line(&mut self) -> bool {
        let marked = self.wikidot.simple_table_crossed_closers
            & UNDERSCORE_BREAK_BEFORE_PRE_BREAK_LINE
            != 0;
        self.wikidot.simple_table_crossed_closers &=
            !UNDERSCORE_BREAK_BEFORE_PRE_BREAK_LINE;
        marked
    }

    pub(crate) fn pending_note_list_closer(&self) -> bool {
        self.wikidot.crossed_closes & PENDING_NOTE_LIST_CLOSER != 0
    }

    pub(crate) fn set_pending_note_list_closer(&mut self, value: bool) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            PENDING_NOTE_LIST_CLOSER,
            value,
        );
    }

    pub(crate) fn pending_wikidot_div_closer(&self) -> bool {
        self.wikidot.crossed_closes & PENDING_DIV_CLOSER != 0
    }

    pub(crate) fn set_pending_wikidot_div_closer(&mut self, value: bool) {
        set_flag(&mut self.wikidot.crossed_closes, PENDING_DIV_CLOSER, value);
    }

    pub(crate) fn set_suppress_footnote_list_break(&mut self, value: bool) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            SUPPRESS_FOOTNOTE_LIST_BREAK,
            value,
        );
    }

    pub(crate) fn take_suppress_footnote_list_break(&mut self) -> bool {
        let marked = self.wikidot.crossed_closes & SUPPRESS_FOOTNOTE_LIST_BREAK != 0;
        set_flag(
            &mut self.wikidot.crossed_closes,
            SUPPRESS_FOOTNOTE_LIST_BREAK,
            false,
        );
        marked
    }

    pub(crate) fn list_depth_at_footnote(&self) -> Option<usize> {
        match self.wikidot.list_depth_at_footnote {
            LIST_DEPTH_AT_FOOTNOTE_NONE => None,
            depth => Some(depth as usize),
        }
    }

    pub(crate) fn set_list_depth_at_footnote(&mut self, value: Option<usize>) {
        self.wikidot.list_depth_at_footnote = match value {
            None => LIST_DEPTH_AT_FOOTNOTE_NONE,
            Some(depth) => {
                u32::try_from(depth).unwrap_or(LIST_DEPTH_AT_FOOTNOTE_NONE - 1)
            }
        };
    }

    pub(crate) fn wikidot_footnote_body_head_byte(&self) -> Option<usize> {
        match self.wikidot.footnote_body_head_byte {
            FOOTNOTE_BODY_HEAD_NONE => None,
            byte => Some(byte as usize),
        }
    }

    pub(crate) fn set_wikidot_footnote_body_head_byte(&mut self, value: Option<usize>) {
        self.wikidot.footnote_body_head_byte = match value {
            None => FOOTNOTE_BODY_HEAD_NONE,
            Some(byte) => u32::try_from(byte).unwrap_or(FOOTNOTE_BODY_HEAD_NONE - 1),
        };
    }

    pub(crate) fn has_yielded_footnote_closer(&self) -> bool {
        self.wikidot.crossed_closes & YIELDED_FOOTNOTE_CLOSER != 0
    }

    pub(crate) fn set_yielded_footnote_closer(&mut self, value: bool) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            YIELDED_FOOTNOTE_CLOSER,
            value,
        );
    }

    pub(crate) fn take_crossed_collapsible_tail(&mut self) -> bool {
        let marked = self.wikidot.crossed_closes & CROSSED_COLLAPSIBLE_TAIL != 0;
        set_flag(
            &mut self.wikidot.crossed_closes,
            CROSSED_COLLAPSIBLE_TAIL,
            false,
        );
        marked
    }

    pub(crate) fn in_wikidot_simple_table_cell(&self) -> bool {
        self.wikidot.flags & SIMPLE_TABLE_CELL != 0
    }

    pub(crate) fn set_in_wikidot_simple_table_cell(&mut self, value: bool) {
        set_flag(&mut self.wikidot.flags, SIMPLE_TABLE_CELL, value);
    }

    pub(crate) fn mark_wikidot_mixed_paragraph_ownership(&mut self) {
        set_flag(&mut self.wikidot.flags, MIXED_PARAGRAPH_OWNERSHIP, true);
    }

    pub(crate) fn take_wikidot_mixed_paragraph_ownership(&mut self) -> bool {
        let marked = self.wikidot.flags & MIXED_PARAGRAPH_OWNERSHIP != 0;
        set_flag(&mut self.wikidot.flags, MIXED_PARAGRAPH_OWNERSHIP, false);
        marked
    }

    pub(crate) fn mark_wikidot_div_literal_recovered(&mut self) {
        set_flag(&mut self.wikidot.flags, DIV_LITERAL_RECOVERED, true);
    }

    pub(crate) fn take_wikidot_div_literal_recovered(&mut self) -> bool {
        let marked = self.wikidot.flags & DIV_LITERAL_RECOVERED != 0;
        set_flag(&mut self.wikidot.flags, DIV_LITERAL_RECOVERED, false);
        marked
    }

    pub(crate) fn mark_wikidot_quote_boundary_break_leads_paragraph(&mut self) {
        set_flag(
            &mut self.wikidot.crossed_closes,
            QUOTE_BOUNDARY_BREAK_LEADS_PARAGRAPH,
            true,
        );
    }

    pub(crate) fn take_wikidot_quote_boundary_break_leads_paragraph(&mut self) -> bool {
        let marked =
            self.wikidot.crossed_closes & QUOTE_BOUNDARY_BREAK_LEADS_PARAGRAPH != 0;
        set_flag(
            &mut self.wikidot.crossed_closes,
            QUOTE_BOUNDARY_BREAK_LEADS_PARAGRAPH,
            false,
        );
        marked
    }

    pub(crate) fn mark_wikidot_module_empty_body(&mut self) {
        set_flag(&mut self.wikidot.flags, MODULE_EMPTY_BODY, true);
    }

    pub(crate) fn take_wikidot_module_empty_body(&mut self) -> bool {
        let marked = self.wikidot.flags & MODULE_EMPTY_BODY != 0;
        set_flag(&mut self.wikidot.flags, MODULE_EMPTY_BODY, false);
        marked
    }

    pub(crate) fn mark_wikidot_module_line_vanished(&mut self) {
        set_flag(&mut self.wikidot.flags, MODULE_LINE_VANISHED, true);
    }

    pub(crate) fn take_wikidot_module_line_vanished(&mut self) -> bool {
        let marked = self.wikidot.flags & MODULE_LINE_VANISHED != 0;
        set_flag(&mut self.wikidot.flags, MODULE_LINE_VANISHED, false);
        marked
    }

    pub(crate) fn set_wikidot_line_follows_block(&mut self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .line_follows_block
            .set(value);
    }

    pub(crate) fn wikidot_line_follows_block(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .line_follows_block
            .get()
    }

    pub(crate) fn set_wikidot_math_closer_line_br_prefix(&mut self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .math_closer_line_br_prefix
            .set(value);
    }

    pub(crate) fn take_wikidot_math_closer_line_br_prefix(&mut self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .math_closer_line_br_prefix
            .replace(false)
    }

    pub(crate) fn mark_wikidot_bare_div_literal(&mut self) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .bare_div_literal
            .set(true);
    }

    pub(crate) fn take_wikidot_bare_div_literal(&mut self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .bare_div_literal
            .replace(false)
    }

    pub(crate) fn mark_wikidot_vanished_pair_line(&mut self) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .vanished_pair_line
            .set(true);
    }

    pub(crate) fn wikidot_in_comma_run_body(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .comma_run_body
            .get()
    }

    pub(crate) fn set_wikidot_comma_run_body(&mut self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .comma_run_body
            .set(value);
    }

    pub(crate) fn take_wikidot_vanished_pair_line(&mut self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .vanished_pair_line
            .replace(false)
    }

    pub(crate) fn mark_wikidot_colon_line_vanished(&mut self) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .colon_line_vanished
            .set(true);
    }

    pub(crate) fn take_wikidot_colon_line_vanished(&mut self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .colon_line_vanished
            .replace(false)
    }

    pub(crate) fn mark_wikidot_simple_table_crossed_closer(&mut self, token: Token) {
        self.wikidot.simple_table_crossed_closers |= simple_table_closer_bit(token);
    }

    pub(crate) fn mark_wikidot_simple_table_crossed_split_closer(
        &mut self,
        delimiter: SplitDelimiter,
    ) {
        self.wikidot.simple_table_crossed_closers |=
            simple_table_split_closer_bit(delimiter);
    }

    pub(crate) fn take_wikidot_simple_table_crossed_closers(&mut self) -> u16 {
        let closers =
            self.wikidot.simple_table_crossed_closers & SIMPLE_TABLE_CROSS_CLOSERS_MASK;
        self.wikidot.simple_table_crossed_closers &= !SIMPLE_TABLE_CROSS_CLOSERS_MASK;
        closers
    }

    pub(crate) fn wikidot_simple_table_closer_bit(token: Token) -> u16 {
        simple_table_closer_bit(token)
    }

    pub(crate) fn wikidot_simple_table_split_closer_bit(
        delimiter: SplitDelimiter,
    ) -> u16 {
        simple_table_split_closer_bit(delimiter)
    }
}

fn simple_table_split_closer_bit(delimiter: SplitDelimiter) -> u16 {
    match delimiter {
        SplitDelimiter::Bold => 1 << 8,
        SplitDelimiter::Italics => 1 << 9,
    }
}

fn set_flag(flags: &mut u16, flag: u16, value: bool) {
    if value {
        *flags |= flag;
    } else {
        *flags &= !flag;
    }
}

fn simple_table_closer_bit(token: Token) -> u16 {
    match token {
        Token::Bold => 1 << 0,
        Token::Italics => 1 << 1,
        Token::DoubleDash => 1 << 2,
        Token::Underline => 1 << 3,
        Token::Superscript => 1 << 4,
        Token::Subscript => 1 << 5,
        Token::RightMonospace => 1 << 6,
        Token::Color => 1 << 7,
        _ => 0,
    }
}

#[cfg(test)]
fn div_stream_skip_segment(tokens: &[ExtractedToken], index: usize) -> Option<usize> {
    let mut depth = 0_usize;
    let mut head_closed = false;
    let mut in_end_head = false;
    let mut index = index;
    while let Some(token) = tokens.get(index) {
        crate::work::record_work(1);
        match token.token {
            Token::LeftBlock => depth += 1,
            Token::LeftBlockEnd => {
                if head_closed && depth == 0 {
                    in_end_head = true;
                }
                depth += 1;
            }
            Token::RightBlock => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    if in_end_head {
                        return Some(index + 1);
                    }
                    head_closed = true;
                }
            }
            Token::InputEnd => return None,
            _ => {}
        }
        index += 1;
    }
    None
}

fn div_stream_skip_comment(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
) -> Option<usize> {
    let mut index = index + 1;
    let mut hyphens = 0_usize;
    while let Some(token) = tokens.get(index) {
        crate::work::record_work(1);
        if token.token == Token::InputEnd {
            return None;
        }
        let trailing_hyphens = token
            .slice_in(source)
            .bytes()
            .rev()
            .take_while(|byte| *byte == b'-')
            .count();
        if trailing_hyphens >= 2
            && trailing_hyphens < token.len()
            && tokens.get(index + 1).is_some_and(|next| {
                next.token == Token::RightBracket && next.slice_in(source) == "]"
            })
        {
            return Some(index + 2);
        }
        if !token.is_empty() && token.slice_in(source).bytes().all(|byte| byte == b'-') {
            hyphens += token.len();
            index += 1;
            continue;
        }
        if hyphens >= 2
            && token.token == Token::RightBracket
            && token.slice_in(source) == "]"
        {
            return Some(index + 1);
        }
        hyphens = 0;
        index += 1;
    }
    None
}

/// Bracket-match tables for `div_stream_resolved_name`, built once per
/// marks computation: the matching `]]` for each `[[`/`[[/` opener, and
/// the next bracket token at or after each index. Skipping a segment
/// inside a head name by depth-counting to the end of the document, once
/// per unclosed opener, is quadratic.
struct DivStreamTables {
    match_close: Vec<Option<usize>>,
    next_bracket: Vec<usize>,
    comment_no_close_from: std::cell::Cell<Option<usize>>,
}

impl DivStreamTables {
    fn build(tokens: &[ExtractedToken]) -> Self {
        crate::work::record_work(tokens.len());
        let mut match_close = vec![None; tokens.len()];
        let mut stack: Vec<usize> = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            match token.token {
                Token::LeftBlock | Token::LeftBlockEnd => stack.push(index),
                Token::RightBlock => {
                    if let Some(open) = stack.pop() {
                        match_close[open] = Some(index);
                    }
                }
                _ => {}
            }
        }
        let mut next_bracket = vec![tokens.len(); tokens.len() + 1];
        let mut next = tokens.len();
        for (index, token) in tokens.iter().enumerate().rev() {
            if matches!(
                token.token,
                Token::LeftBlock
                    | Token::LeftBlockEnd
                    | Token::RightBlock
                    | Token::InputEnd
            ) {
                next = index;
            }
            next_bracket[index] = next;
        }
        Self {
            match_close,
            next_bracket,
            comment_no_close_from: std::cell::Cell::new(None),
        }
    }

    /// Table form of `div_stream_skip_segment`: the segment's head close,
    /// then the first top-level end head after it and its close.
    fn skip_segment(&self, tokens: &[ExtractedToken], index: usize) -> Option<usize> {
        let head_close = self.match_close.get(index).copied().flatten()?;
        let mut cursor = head_close + 1;
        loop {
            cursor = *self.next_bracket.get(cursor)?;
            match tokens.get(cursor)?.token {
                Token::LeftBlockEnd => {
                    return self
                        .match_close
                        .get(cursor)
                        .copied()
                        .flatten()
                        .map(|close| close + 1);
                }
                Token::LeftBlock => {
                    cursor = self.match_close.get(cursor).copied().flatten()? + 1;
                }
                _ => return None,
            }
        }
    }

    fn skip_comment(
        &self,
        source: &str,
        tokens: &[ExtractedToken],
        index: usize,
    ) -> Option<usize> {
        // A comment scan that reaches InputEnd without a close proves
        // later comment starts also have no close.
        if self
            .comment_no_close_from
            .get()
            .is_some_and(|from| from <= index)
        {
            return None;
        }
        let result = div_stream_skip_comment(source, tokens, index);
        if result.is_none() {
            self.comment_no_close_from.set(Some(
                self.comment_no_close_from
                    .get()
                    .map_or(index, |from| from.min(index)),
            ));
        }
        result
    }
}

fn div_stream_resolved_name<'a>(
    source: &'a str,
    tokens: &[ExtractedToken],
    tables: &DivStreamTables,
    index: usize,
) -> Option<(std::borrow::Cow<'a, str>, usize)> {
    let mut name = std::borrow::Cow::Borrowed("");
    let mut index = index + 1;
    while let Some(token) = tokens.get(index) {
        crate::work::record_work(1);
        match token.token {
            Token::Identifier => {
                // Callers only compare the resolved name against "div", so
                // stop accumulating once it is longer than that: an
                // unclosed no-whitespace head would otherwise collect the
                // whole tail as its name, once per opener.
                for character in token.slice_in(source).chars() {
                    name.to_mut().push(character);
                    if name.len() > 3 {
                        return Some((name, index + 1));
                    }
                }
                index += 1;
            }
            Token::LeftComment => match tables.skip_comment(source, tokens, index) {
                Some(next) => index = next,
                None => break,
            },
            Token::LeftBlock => match tables.skip_segment(tokens, index) {
                Some(next) => index = next,
                None => break,
            },
            _ => break,
        }
    }
    (!name.is_empty()).then_some((name, index))
}

fn div_stream_user_eating_head_end(
    tokens: &[ExtractedToken],
    source: &str,
    index: usize,
) -> Option<usize> {
    let name_token = tokens.get(index + 1)?;
    if name_token.token != Token::Identifier {
        return None;
    }
    let name = name_token
        .slice_in(source)
        .strip_suffix('_')
        .unwrap_or(name_token.slice_in(source));
    if !name.eq_ignore_ascii_case("user") {
        return None;
    }
    let sep = tokens.get(index + 2)?;
    if sep.token != Token::Whitespace
        && !matches!(
            source.as_bytes().get(sep.span_start().saturating_sub(1)),
            Some(b' ' | b'\t')
        )
    {
        return None;
    }
    let mut j = index + 2;
    let head_close = loop {
        let token = tokens.get(j)?;
        match token.token {
            Token::RightBlock | Token::RightLink => break j,
            Token::LineBreak | Token::ParagraphBreak => {
                let mut k = j + 1;
                let closes_on_line = loop {
                    match tokens.get(k) {
                        None => break false,
                        Some(ahead) => match ahead.token {
                            Token::RightBlock | Token::RightLink => break true,
                            Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::InputEnd => break false,
                            _ => k += 1,
                        },
                    }
                };
                if !closes_on_line {
                    return None;
                }
                j += 1;
            }
            Token::InputEnd => return None,
            _ => j += 1,
        }
        crate::work::record_work(1);
        if j - index > 16384 {
            return None;
        }
    };
    let body = source.get(sep.span_start()..tokens[head_close].span_start())?;
    if !body.contains('\n') || body.contains(']') || !body.contains("[[/") {
        return None;
    }
    Some(head_close + 1)
}

pub(super) fn compute_wikidot_div_stream_marks_with_literal(
    tokens: &[ExtractedToken],
    source: &str,
    literal: &LiteralRegionIndex,
    comment_literal: &LiteralRegionIndex,
) -> BTreeMap<usize, WikidotDivStreamMark> {
    fn block_name<'a>(
        source: &'a str,
        tokens: &[ExtractedToken],
        index: usize,
    ) -> Option<&'a str> {
        tokens.get(index + 1).and_then(|token| {
            (token.token == Token::Identifier).then_some(token.slice_in(source))
        })
    }

    let tables = DivStreamTables::build(tokens);
    let is_div_name = |index: usize| {
        div_stream_resolved_name(source, tokens, &tables, index)
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case("div"))
    };

    let is_div_closer = |index: usize| {
        let Some((name, after_name)) =
            div_stream_resolved_name(source, tokens, &tables, index)
        else {
            return false;
        };
        if !name.eq_ignore_ascii_case("div") {
            return false;
        }
        matches!(
            tokens.get(after_name).map(|token| token.token),
            Some(
                Token::RightBlock
                    | Token::RightLink
                    | Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
            )
        )
    };

    let mut resolved: Vec<(usize, u32, u32)> = Vec::new();
    let mut counted_closers: Vec<usize> = Vec::new();
    let mut all_closers: Vec<usize> = Vec::new();
    let mut balance: u32 = 0;
    let mut region: Vec<(usize, u32, u32)> = Vec::new();
    let mut region_ends: u32 = 0;
    let mut in_color_body = false;
    let mut index = 0;
    while index < tokens.len() {
        crate::work::record_work(1);
        let token = &tokens[index];
        if literal.contains(token.span_start())
            || comment_literal.module_body_contains(token.span_start())
        {
            index += 1;
            continue;
        }
        if in_color_body {
            if token.token == Token::Color {
                in_color_body = false;
            }
            index += 1;
            continue;
        }
        if token.token == Token::Color {
            // A color span opens only when a pipe ends the color value on
            // the same line; its body runs to the next Color token (live
            // does not nest colors). A `##` without that shape is plain
            // text and changes nothing.
            let mut scan = index + 1;
            let mut opens = false;
            while scan < tokens.len() && scan <= index + 32 {
                crate::work::record_work(1);
                match tokens[scan].token {
                    Token::Pipe => {
                        opens = true;
                        break;
                    }
                    Token::Color
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd => break,
                    _ => scan += 1,
                }
            }
            if opens {
                in_color_body = true;
                index = scan;
                continue;
            }
            index += 1;
            continue;
        }
        if token.token == Token::LeftComment {
            index =
                div_stream_skip_comment(source, tokens, index).unwrap_or(tokens.len());
            continue;
        }
        if matches!(token.token, Token::LeftBlock | Token::LeftBlockStar)
            && let Some(next) = div_stream_user_eating_head_end(tokens, source, index)
        {
            index = next;
            continue;
        }
        if token.token == Token::LeftBlock {
            match block_name(source, tokens, index) {
                Some(name)
                    if name.eq_ignore_ascii_case("code")
                        || name.eq_ignore_ascii_case("html") =>
                {
                    let mut scan = index + 1;
                    while scan < tokens.len() {
                        crate::work::record_work(1);
                        if tokens[scan].token == Token::LeftBlockEnd
                            && block_name(source, tokens, scan)
                                .is_some_and(|end| end.eq_ignore_ascii_case(name))
                        {
                            break;
                        }
                        scan += 1;
                    }
                    index = scan;
                }
                _ if is_div_name(index) => {
                    region.push((token.span_start(), balance, region_ends));
                    balance += 1;
                }
                _ => {}
            }
        } else if token.token == Token::LeftBlockEnd && is_div_closer(index) {
            // Every real closer token is recorded for the document-wide
            // counts, including ones the balance walk cannot use (an
            // orphan past a balanced region still counts as surplus on
            // live). Only balance-moving closers feed the region marks.
            all_closers.push(token.span_start());
            if balance == 0 {
                index += 1;
                continue;
            }
            region_ends += 1;
            counted_closers.push(token.span_start());
            balance -= 1;
            if balance == 0 {
                for (span, balance_before, ends_before) in region.drain(..) {
                    crate::work::record_work(1);
                    resolved.push((span, balance_before, region_ends - ends_before));
                }
                region_ends = 0;
            }
        }
        index += 1;
    }
    for (span, balance_before, ends_before) in region {
        crate::work::record_work(1);
        resolved.push((span, balance_before, region_ends - ends_before));
    }
    // A head's own-line closers belong to its ancestors, not to the head
    // itself: live never lets a single-line div close itself. Record how
    // many closers share the head's physical line and follow it,
    // so callers can ask whether the head still closes once those are
    // given back to the ancestors.
    let mut line_starts: Vec<usize> = vec![0];
    for (offset, byte) in source.bytes().enumerate() {
        crate::work::record_work(1);
        if byte == b'\n' {
            line_starts.push(offset + 1);
        }
    }
    let line_start_of = |byte: usize| -> usize {
        match line_starts.binary_search(&byte) {
            Ok(index) => line_starts[index],
            Err(index) => line_starts[index - 1],
        }
    };
    let mut closers_by_line: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &closer in &all_closers {
        crate::work::record_work(1);
        closers_by_line
            .entry(line_start_of(closer))
            .or_default()
            .push(closer);
    }
    let line_initial_closers: Vec<usize> = all_closers
        .iter()
        .copied()
        .filter(|&closer| {
            let line_start = line_start_of(closer);
            source[line_start..closer]
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'>'))
        })
        .collect();
    let mut marks = BTreeMap::new();
    for (span, balance_before, ends_after) in resolved {
        crate::work::record_work(1);
        let own_line_closers = closers_by_line
            .get(&line_start_of(span))
            .map_or(0, |closers| {
                closers.iter().filter(|&&closer| closer > span).count() as u32
            });
        let line_initial_closers_after = (line_initial_closers.len()
            - line_initial_closers.partition_point(|&closer| closer <= span))
            as u32;
        let closers_after = all_closers.partition_point(|&closer| closer <= span);
        let ends_after_document = (all_closers.len() - closers_after) as u32;
        marks.insert(
            span,
            WikidotDivStreamMark {
                balance_before,
                ends_after,
                own_line_closers,
                ends_after_document,
                line_initial_closers_after,
            },
        );
    }
    marks
}

fn find_line_owned_align_close_byte(
    source: &str,
    opener_start: usize,
    close_name: &str,
) -> Option<usize> {
    let mut cursor = source
        .get(opener_start..)?
        .find('\n')
        .map(|offset| opener_start + offset + 1)?;
    let mut depth = 0usize;
    while let Some(tail) = source.get(cursor..) {
        if tail.is_empty() {
            break;
        }
        let line_end = tail
            .find('\n')
            .map_or(source.len(), |offset| cursor + offset);
        let line = source.get(cursor..line_end)?.trim_end_matches('\r');
        if let Some(inner) = line.strip_prefix("[[/").and_then(|s| s.strip_suffix("]]")) {
            if inner == close_name {
                if depth == 0 {
                    return Some(cursor);
                }
                depth -= 1;
            } else if inner.eq_ignore_ascii_case("div") && depth == 0 {
                return None;
            }
        } else if let Some(inner) =
            line.strip_prefix("[[").and_then(|s| s.strip_suffix("]]"))
            && inner == close_name
        {
            depth += 1;
        }
        cursor = if line_end < source.len() {
            line_end + 1
        } else {
            source.len()
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::parser::block_pairs::WikidotBlockKind;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tokenizer::Tokenization;

    fn legacy_parser<'r, 't>(
        tokenization: &'r Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Parser<'r, 't> {
        Parser::new(tokenization, page_info, settings)
    }

    fn settings() -> WikitextSettings {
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

    #[test]
    fn scored_div_direct_state_suppresses_edges() {
        let page_info = PageInfo::dummy();
        let settings = settings();
        let tokenization = crate::tokenize("[[=]]\nline\n[[/=]]");
        let mut parser = legacy_parser(&tokenization, &page_info, &settings);
        parser.push_body_end_boundary(&["div"], false);
        parser.enter_wikidot_scored_div_direct_body(2, 0);
        assert!(parser.wikidot_in_scored_div_direct_body());
        assert!(!parser.wikidot_scored_div_first_line_suppresses_at(1));
        assert!(!parser.wikidot_scored_div_first_line_suppresses_at(3));

        let pair = parser
            .wikidot_block_pairs_for_test()
            .pairs()
            .iter()
            .find(|pair| {
                matches!(
                    pair.kind,
                    WikidotBlockKind::AlignCenter
                        | WikidotBlockKind::AlignLeft
                        | WikidotBlockKind::AlignRight
                        | WikidotBlockKind::AlignJustify
                )
            })
            .copied()
            .expect("aligned block pair should exist");
        parser.enter_wikidot_scored_div_direct_body(pair.head_byte + 1, 0);
        assert!(
            !parser.wikidot_scored_div_suppresses_align_at(pair.head_byte, "center",)
        );
        assert!(!parser.wikidot_scored_div_suppresses_align_at(pair.head_byte, "==",));
    }

    #[test]
    fn crossed_close_slot_saturates_and_clears() {
        let page_info = PageInfo::dummy();
        let settings = settings();
        let tokenization = crate::tokenize("");
        let mut parser = legacy_parser(&tokenization, &page_info, &settings);
        for _ in 0..6 {
            parser.record_wikidot_crossed_close("block-div");
        }
        assert!(parser.has_wikidot_crossed_close());
        for _ in 0..3 {
            assert!(parser.take_wikidot_crossed_close("div"));
        }
        assert!(!parser.take_wikidot_crossed_close("div"));
        assert!(!parser.has_wikidot_crossed_close());
        assert!(!parser.take_wikidot_crossed_close("div"));
        parser.record_wikidot_crossed_close("block-collapsible");
        assert!(parser.take_wikidot_crossed_close("collapsible"));
        parser.record_wikidot_crossed_close("blockquote");
        assert!(parser.has_wikidot_crossed_close());
        parser.record_wikidot_crossed_close("anchor");
        parser.record_wikidot_crossed_close("unknown");
    }

    #[test]
    fn footnote_head_byte_defaults_to_none() {
        let page_info = PageInfo::dummy();
        let settings = settings();
        let tokenization = crate::tokenize("");
        let mut parser = legacy_parser(&tokenization, &page_info, &settings);
        assert_eq!(parser.wikidot_footnote_body_head_byte(), None);
        parser.set_wikidot_footnote_body_head_byte(Some(54));
        assert_eq!(parser.wikidot_footnote_body_head_byte(), Some(54));
        parser.set_wikidot_footnote_body_head_byte(None);
        assert_eq!(parser.wikidot_footnote_body_head_byte(), None);
    }

    #[test]
    fn simple_table_crossed_split_closer_bit_marks_state() {
        let page_info = PageInfo::dummy();
        let settings = settings();
        let tokenization = crate::tokenize("");
        let mut parser = legacy_parser(&tokenization, &page_info, &settings);
        parser.mark_wikidot_simple_table_crossed_split_closer(SplitDelimiter::Bold);
        parser.mark_wikidot_simple_table_crossed_split_closer(SplitDelimiter::Italics);
        let bits = parser.take_wikidot_simple_table_crossed_closers();
        assert_eq!(
            bits,
            Parser::wikidot_simple_table_split_closer_bit(SplitDelimiter::Bold)
                | Parser::wikidot_simple_table_split_closer_bit(SplitDelimiter::Italics)
        );
        assert_eq!(parser.take_wikidot_simple_table_crossed_closers(), 0);
    }

    #[test]
    fn div_stream_skips_absent_segments_and_comments() {
        assert_eq!(div_stream_skip_segment(&[], 0), None);
        assert_eq!(
            div_stream_skip_segment(&[token(Token::LeftBlock, "[[", 0, 2)], 0),
            None
        );
        let tokens = [token(Token::Identifier, "x", 0, 1)];
        assert_eq!(div_stream_skip_comment("x", &tokens, 0), None);
        let tokens = [
            token(Token::LeftComment, "[!--", 0, 4),
            token(Token::Identifier, "x", 4, 5),
        ];
        assert_eq!(div_stream_skip_comment("[!--x", &tokens, 0), None);
        let tokens = [
            token(Token::LeftComment, "[!--", 0, 4),
            token(Token::DoubleDash, "--", 4, 6),
            token(Token::RightBracket, "]", 6, 7),
        ];
        assert_eq!(div_stream_skip_comment("[-----]", &tokens, 0), Some(3));
    }

    #[test]
    fn div_stream_second_unclosed_comment_reuses_no_close_proof() {
        // Two div heads whose names run into unclosed comments: the first
        // name scan proves no comment close exists from its comment on,
        // so the second scan answers from that proof instead of walking
        // to end of input again.
        let tokens = [
            token(Token::LeftBlock, "[[", 0, 2),
            token(Token::Identifier, "div", 2, 5),
            token(Token::LeftComment, "[!--", 5, 9),
            token(Token::Identifier, "x", 9, 10),
            token(Token::LeftBlock, "[[", 10, 12),
            token(Token::Identifier, "div", 12, 15),
            token(Token::LeftComment, "[!--", 15, 19),
            token(Token::Identifier, "y", 19, 20),
            token(Token::InputEnd, "", 20, 20),
        ];
        let tables = DivStreamTables::build(&tokens);
        let (name, _) =
            div_stream_resolved_name("[[div[!--x[[div[!--y", &tokens, &tables, 0)
                .expect("first div head should resolve");
        assert_eq!(name, "div");
        let (name, _) =
            div_stream_resolved_name("[[div[!--x[[div[!--y", &tokens, &tables, 4)
                .expect("second div head should resolve");
        assert_eq!(name, "div");
    }

    #[test]
    fn div_stream_user_head_rejects_truncated_line_and_long_scans() {
        let tokens = [
            token(Token::LeftBlock, "[[", 0, 2),
            token(Token::Identifier, "user", 2, 6),
            token(Token::Whitespace, " ", 6, 7),
            token(Token::LineBreak, "\n", 7, 8),
            token(Token::Identifier, "x", 8, 9),
        ];
        assert_eq!(
            div_stream_user_eating_head_end(&tokens, "[[user \nx", 0),
            None
        );

        let mut long = Vec::with_capacity(16386);
        long.push(token(Token::LeftBlock, "[[", 0, 2));
        long.push(token(Token::Identifier, "user", 2, 6));
        long.push(token(Token::Whitespace, " ", 6, 7));
        for index in 0..16383 {
            long.push(token(Token::Identifier, "x", 7, 8 + index));
        }
        assert_eq!(div_stream_user_eating_head_end(&long, "[[user ", 0), None);
    }

    #[test]
    fn line_owned_align_close_handles_nesting_and_div_markers() {
        let nested = "[[=]]\n[[=]]\n[[/=]]\n[[/=]]\n";
        assert_eq!(find_line_owned_align_close_byte(nested, 0, "="), Some(19));
        let direct = "[[=]]\nx\n[[/=]]\n";
        assert_eq!(find_line_owned_align_close_byte(direct, 0, "="), Some(8));
        let blocked = "[[=]]\n[[/div]]\n[[/=]]\n";
        assert_eq!(find_line_owned_align_close_byte(blocked, 0, "="), None);
        assert_eq!(find_line_owned_align_close_byte("no newline", 0, "="), None);
    }
}
