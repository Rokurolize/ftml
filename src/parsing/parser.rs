/*
 * parsing/parser.rs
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

use super::RULE_PAGE;
use super::body_end::{BodyEndBoundary, BodyEndStopSignature};
use super::collect::{SegmentCtx, TokenWindow, split_delimiter_end};
use super::condition::ParseCondition;
use super::hidden_body::HiddenBodyBoundary;
use super::prelude::*;
use super::rule::Rule;
use super::rule::impls::block::blocks::{
    DivSpendsCloseTable, WikidotSizeOpenerScan, WikidotSizeScan,
};
use super::rule::impls::line_owner::{ListMarkerLine, list_marker_lines};
use crate::data::PageInfo;
use crate::delayed::{
    GeneratedInput, elements_contain_delayed, resolve_static_suppressions,
};
use crate::preproc::LiteralRegionIndex;
use crate::render::text::TextRender;
use crate::render::{SHARED_HANDLE, UserInfoResolver, UserInfoResolverRef};
use crate::tokenizer::{DelayedMarker, Tokenization};
use crate::tree::{
    AcceptsPartial, Bibliography, BibliographyList, CodeBlock, Elements, HeadingLevel,
};
use std::borrow::Cow;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::{mem, ptr};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum UnquotedListKind {
    Ul,
    Ol,
}

impl UnquotedListKind {
    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        if tag.eq_ignore_ascii_case("ul") {
            Some(Self::Ul)
        } else if tag.eq_ignore_ascii_case("ol") {
            Some(Self::Ol)
        } else {
            None
        }
    }

    pub(crate) fn matches_tag(self, tag: &str) -> bool {
        Self::from_tag(tag) == Some(self)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum UnquotedCloseAftermath {
    Closed {
        list: UnquotedListKind,
    },
    HeadlessHoisted {
        list: UnquotedListKind,
        close_span: usize,
    },
    HeadlessEmpty {
        list: UnquotedListKind,
        close_span: usize,
    },
}

impl UnquotedCloseAftermath {
    pub(crate) fn list(self) -> UnquotedListKind {
        match self {
            Self::Closed { list }
            | Self::HeadlessHoisted { list, .. }
            | Self::HeadlessEmpty { list, .. } => list,
        }
    }

    pub(crate) fn is_headless_hoisted(self) -> bool {
        matches!(self, Self::HeadlessHoisted { .. })
    }

    pub(crate) fn is_headless(self) -> bool {
        matches!(
            self,
            Self::HeadlessHoisted { .. } | Self::HeadlessEmpty { .. }
        )
    }

    pub(crate) fn close_span(self) -> Option<usize> {
        match self {
            Self::Closed { .. } => None,
            Self::HeadlessHoisted { close_span, .. }
            | Self::HeadlessEmpty { close_span, .. } => Some(close_span),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum CrossedFollowerBare {
    Plain,
    WithBr,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum PostListFollowerWrap {
    MarkerOnly,
    Stash,
}

pub(crate) mod block_pairs;
pub(crate) mod closer_scan;
mod footnote_spans;
pub(crate) mod inline_pairs;
mod wikidot_state;
use self::closer_scan::CloserScanCache;
pub(crate) use self::wikidot_state::RowSuffixCut;
use self::wikidot_state::{WikidotBoundaryState, WikidotState};

pub(crate) const DEFAULT_MAX_RECURSION_DEPTH: usize = 100;
pub(crate) const DEEP_MAX_RECURSION_DEPTH: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuoteBodyLineStatus {
    Inactive,
    Prepared,
    Boundary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum QuoteBodyLineState {
    NeedPrefix,
    PreparedContent {
        content_start: usize,
    },
    PreparedResidual {
        token_start: usize,
        stripped_depth: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct QuoteBodyCursor {
    required_depth: usize,
    line_state: QuoteBodyLineState,
    pub(crate) literal_residual_quotes: bool,
}

fn quoted_line_break_only(gap: &str) -> bool {
    let mut rows = gap.rsplit('\n');
    rows.next().is_some_and(|row| {
        row.starts_with('>') && row.trim_start_matches(['>', ' ']).is_empty()
    }) && rows.all(|row| !row.is_empty() && row.trim_start_matches('>').is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum QuoteScanOutcome {
    HasCandidateClose,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LostOwnerKind {
    Quote,
    BulletList,
    NumberedList,
    GenericList,
    DefinitionList,
}

type QuoteScanKey = (&'static str, usize, bool, usize);
type TripleRunCloseEvents = Rc<Vec<(usize, usize)>>;
type BlockEndScanKey = (&'static str, usize, bool);
type LostOwnerScanKey = (&'static str, LostOwnerKind, usize, usize, bool);

#[derive(Debug, Default, Clone)]
struct FastUsizeHasher(u64);

impl std::hash::Hasher for FastUsizeHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.0 = (value as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

#[derive(Debug, Default, Clone)]
pub(super) struct FastMemoHasher(u64);

impl FastMemoHasher {
    #[inline]
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl std::hash::Hasher for FastMemoHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            let (head, rest) = bytes.split_at(8);
            self.mix(u64::from_le_bytes(head.try_into().unwrap()));
            bytes = rest;
        }
        if bytes.len() >= 4 {
            let (head, rest) = bytes.split_at(4);
            self.mix(u64::from(u32::from_le_bytes(head.try_into().unwrap())));
            bytes = rest;
        }
        if bytes.len() >= 2 {
            let (head, rest) = bytes.split_at(2);
            self.mix(u64::from(u16::from_le_bytes(head.try_into().unwrap())));
            bytes = rest;
        }
        if let Some(&byte) = bytes.first() {
            self.mix(u64::from(byte));
        }
    }

    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.mix(u64::from(value));
    }

    #[inline]
    fn write_u16(&mut self, value: u16) {
        self.mix(u64::from(value));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.mix(u64::from(value));
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.mix(value);
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.mix(value as u64);
    }

    #[inline]
    fn write_i8(&mut self, value: i8) {
        self.mix(value as u64);
    }

    #[inline]
    fn write_i16(&mut self, value: i16) {
        self.mix(value as u64);
    }

    #[inline]
    fn write_i32(&mut self, value: i32) {
        self.mix(value as u64);
    }

    #[inline]
    fn write_i64(&mut self, value: i64) {
        self.mix(value as u64);
    }

    #[inline]
    fn write_isize(&mut self, value: isize) {
        self.mix(value as u64);
    }
}

pub(super) type FastMemoMap<K, V> =
    HashMap<K, V, std::hash::BuildHasherDefault<FastMemoHasher>>;
type FastUsizeMap<V> = HashMap<usize, V, std::hash::BuildHasherDefault<FastUsizeHasher>>;
type BlockEndOutcomeBuckets =
    Vec<((&'static str, BlockEndScanContext), FastUsizeMap<u8>)>;

fn rule_name_eq(a: &'static str, b: &'static str) -> bool {
    ptr::eq(a, b) || a == b
}

#[inline]
fn pack_bool_slot(current: u8, first: bool, outcome: bool) -> u8 {
    let shift = if first { 2 } else { 0 };
    let val = if outcome { 2 } else { 1 };
    (current & !(0b11 << shift)) | (val << shift)
}

#[inline]
fn unpack_bool_slot(packed: u8, first: bool) -> Option<bool> {
    let shift = if first { 2 } else { 0 };
    match (packed >> shift) & 0b11 {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

#[inline]
fn pack_two_end_slot(current: u8, first: bool, outcome: u8) -> u8 {
    let shift = if first { 4 } else { 0 };
    let val = (outcome.min(2)) + 1;
    (current & !(0x0f << shift)) | (val << shift)
}

#[inline]
fn unpack_two_end_slot(packed: u8, first: bool) -> Option<u8> {
    let shift = if first { 4 } else { 0 };
    match (packed >> shift) & 0x0f {
        1 => Some(0),
        2 => Some(1),
        3 => Some(2),
        _ => None,
    }
}
type PartialRejectionKey = (&'static str, &'static str, usize, u8);
pub(crate) type WikidotTableRegionScanKey = (usize, usize, bool, Option<usize>);
type WikidotCellRowScanKey = (usize, usize);
pub(crate) type WikidotAttributeTables = (
    Rc<Vec<crate::wikidot_raw_escape::NumberedEscape>>,
    Rc<Vec<Range<usize>>>,
);
pub(crate) type WikidotListAccounting = (Rc<Vec<usize>>, Rc<Vec<usize>>);

#[derive(Debug)]
pub(crate) struct WikidotTableScanIndex {
    pub(crate) cell_closers: Vec<(usize, usize)>,
    pub(crate) right_brackets: Vec<usize>,
    pub(crate) table_openers: Vec<usize>,
    pub(crate) table_closers: Vec<usize>,
    pub(crate) row_closers: Vec<usize>,
}

impl WikidotTableScanIndex {
    fn new(lowered: &str) -> Self {
        let mut cell_closers = Vec::new();
        for needle in ["[[/cell]]", "[[/hcell]]"] {
            cell_closers.extend(
                lowered
                    .match_indices(needle)
                    .map(|(position, _)| (position, needle.len())),
            );
        }
        cell_closers.sort_unstable();

        let table_openers = lowered
            .match_indices("[[table")
            .map(|(position, _)| position)
            .filter(|position| {
                let after = position + "[[table".len();
                lowered.as_bytes().get(after).is_none_or(|byte| {
                    !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                })
            })
            .collect();

        Self {
            cell_closers,
            right_brackets: lowered
                .match_indices("]]")
                .map(|(position, _)| position)
                .collect(),
            table_openers,
            table_closers: lowered
                .match_indices("[[/table]]")
                .map(|(position, _)| position)
                .collect(),
            row_closers: lowered
                .match_indices("[[/row]]")
                .map(|(position, _)| position)
                .collect(),
        }
    }

    pub(crate) fn first_at_or_after(
        positions: &[usize],
        position: usize,
    ) -> Option<usize> {
        positions
            .get(positions.partition_point(|candidate| *candidate < position))
            .copied()
    }

    pub(crate) fn first_cell_closer_at_or_after(
        &self,
        position: usize,
    ) -> Option<(usize, usize)> {
        self.cell_closers
            .get(
                self.cell_closers
                    .partition_point(|(candidate, _)| *candidate < position),
            )
            .copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WikidotHeadDeadKey {
    kind: crate::parsing::rule::impls::block::BlockKind,
    in_head: bool,
    boundary_depth: usize,
    context: BlockEndScanContext,
    accepts_partial: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct BlockEndScanContext {
    discarding_hidden_body: bool,
    in_wikidot_center_body: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RuleAttemptKey {
    rule: &'static str,
    remaining: usize,
    depth: Option<usize>,
    accepts_partial: AcceptsPartial,
    accepts_partial_offset: Option<isize>,
    boundary: WikidotBoundaryState,
    native_blockquote_depth: Option<usize>,
    quote_body: Option<QuoteBodyCursor>,
    inline_bodies: u64,
    wikidot: WikidotState,
}

pub(crate) const RULE_ATTEMPT_SUCCESS_TOKEN_BUDGET: usize = 4_000_000;

#[derive(Debug, Clone)]
pub(crate) struct RuleAttemptSuccess<'t> {
    item: Elements<'t>,
    errors: Vec<ParseError>,
    paragraph_safe: bool,
    paragraph_split: Option<Vec<super::result::ParagraphSplitEntry>>,
    split_close_leftover: Option<String>,
    consumed: usize,
    accepts_partial: AcceptsPartial,
    accepts_partial_offset: Option<isize>,
    boundary: WikidotBoundaryState,
    native_blockquote_depth: u32,
    quote_body_cursor: Option<QuoteBodyCursor>,
    wikidot: WikidotState,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RuleAttemptApplication {
    consumed: usize,
    accepts_partial: AcceptsPartial,
    accepts_partial_offset: Option<isize>,
    boundary: WikidotBoundaryState,
    native_blockquote_depth: u32,
    quote_body_cursor: Option<QuoteBodyCursor>,
    wikidot: WikidotState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct RecursionDepthFailureKey {
    rule: &'static str,
    opener_start: usize,
    depth: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BodyWalkKey {
    attempt: RuleAttemptKey,
    boundaries: u64,
}

#[cfg(test)]
thread_local! {
    static RULE_ATTEMPT_MEMO_DISABLED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct QuoteBoundaryBodyMode {
    pub(crate) shallower_li: bool,
    pub(crate) shallower_text: bool,
    pub(crate) blank_in_li_body: bool,
    pub(crate) blank_in_li_body_quoted_close: bool,
    pub(crate) evaporation: bool,
}

#[derive(Debug, Default)]
struct QuoteBoundaryListState {
    body_mode: Cell<QuoteBoundaryBodyMode>,
    list_close: Cell<bool>,
    li_auto_close: Cell<bool>,
    pending_paired_list_close: Cell<bool>,
    pending_paired_list_close_quoted_follower: Cell<bool>,
    unquoted_close_text: Cell<bool>,
    li_closed: Cell<bool>,
    quoted_li_close: Cell<bool>,
    li_close_remnant_quotes: Cell<u8>,
    merge_follow: Cell<bool>,
    pending_unquoted_evaporation_close: Cell<Option<UnquotedCloseAftermath>>,
    shallower_close_depth: Cell<Option<usize>>,
}

#[derive(Debug, Default)]
struct BlockBoundaryEjectionState<'t> {
    tab_quote_ejection: Cell<bool>,
    body_soft_ended: Cell<bool>,
    /// Set once a quoted tabview's tab body has soft-ended at an unquoted
    /// ejection: every later tab opener in that view lives in a later quote
    /// segment (Wikidot's cross-segment panel split).
    tabview_ejected: Cell<bool>,
    div_yielded_to_tab: Cell<bool>,
    borrowed_table_cell_closers: Cell<usize>,
    borrowed_table_row_closers: Cell<usize>,
    borrowed_row_closer_for_cell: Cell<bool>,
    list_cut_by_cell_end: Cell<bool>,
    li_tail_transfer: Option<Element<'t>>,
    explicit_list_yield_tail: Cell<bool>,
    cell_div_li_opener: Option<usize>,
    cell_list_count: Cell<usize>,
    div_list_ordinal: Option<usize>,
    cross_li_eject: Vec<Element<'t>>,
    cross_li_outer: Option<Element<'t>>,
    cross_li_fired: Cell<bool>,
    tabview_tab_ordinal: Cell<usize>,
    tabview_remote_ordinals: Vec<usize>,
}

#[derive(Debug, Default)]
struct GatherBoundarySignals {
    head_had_segment: Cell<bool>,
    colon_line_vanished: Cell<bool>,
    line_follows_block: Cell<bool>,
    math_closer_line_br_prefix: Cell<bool>,
    bare_div_literal: Cell<bool>,
    vanished_pair_line: Cell<bool>,
    comma_run_body: Cell<bool>,
    crossed_ol_anchor_bare: Cell<bool>,
    crossed_pair_tail_pending: Cell<bool>,
}

#[derive(Debug, Default)]
pub(crate) struct SharedParseStore<'t> {
    pub(super) memos: RefCell<ScanMemoCache<'t>>,
    pub(crate) cursor: RefCell<ParseCursorState<'t>>,
}

#[derive(Debug, Default)]
pub(crate) struct ParserShared<'t> {
    pub(crate) store: SharedParseStore<'t>,
    table_of_contents: RefCell<crate::parsing::toc_labels::TocRegistry<'t>>,
    html_blocks: RefCell<Vec<Cow<'t, str>>>,
    code_blocks: RefCell<Vec<CodeBlock<'t>>>,
    footnotes: RefCell<Vec<Vec<Element<'t>>>>,
    footnote_row_tails: RefCell<Vec<Vec<Element<'t>>>>,
    bibliographies: RefCell<BibliographyList<'t>>,
    quote_scan_cache: RefCell<BTreeMap<QuoteScanKey, QuoteScanOutcome>>,
    two_block_end_scan_cache: RefCell<BlockEndOutcomeBuckets>,
    single_link_label_owner_scan_cache: RefCell<BTreeMap<usize, bool>>,
    wikidot_code_candidate_cache: WikidotCodeCandidateCache,
    #[cfg(test)]
    quote_scan_token_visits: Cell<usize>,
    #[cfg(test)]
    underline_fast_path_visits: Cell<usize>,
    #[cfg(test)]
    block_end_scan_token_visits: Cell<usize>,
}

type WikidotAlignmentLineStates = Rc<Vec<(usize, [bool; 4])>>;

pub(crate) type AnchorShields = (
    crate::preproc::LiteralRegionIndex,
    Vec<std::ops::Range<usize>>,
);

pub(crate) fn apply_alignment_marker_effect_for_line(open: &mut [bool; 4], line: &str) {
    let trimmed = line.trim_start_matches([' ', '\t']).trim_end_matches('\r');
    if trimmed == "[[<]]" {
        open[0] = true;
    } else if trimmed == "[[/<]]" {
        open[0] = false;
    } else if trimmed == "[[>]]" {
        open[1] = true;
    } else if trimmed == "[[/>]]" {
        open[1] = false;
    } else if trimmed == "[[=]]" {
        open[2] = true;
    } else if trimmed == "[[/=]]" {
        open[2] = false;
    } else if trimmed == "[[==]]" {
        open[3] = true;
    } else if trimmed == "[[/==]]" {
        open[3] = false;
    }
}

#[derive(Debug, Default)]
pub(super) struct ScanMemoCache<'t> {
    peak_depth: Cell<usize>,
    rule_attempt_failures: FastMemoMap<RuleAttemptKey, (ParseError, usize)>,
    rule_attempt_failure_positions: Vec<bool>,
    rule_attempt_successes:
        FastMemoMap<(RuleAttemptKey, u64), (RuleAttemptSuccess<'t>, usize, u64)>,
    rule_attempt_success_positions: Vec<bool>,
    rule_attempt_success_tokens: usize,
    rule_attempt_success_clock: u64,
    body_walk_failures: FastMemoMap<BodyWalkKey, usize>,
    body_walk_failure_positions: Vec<bool>,
    body_end_outcomes: BlockEndOutcomeBuckets,
    wikidot_composite_span_close: Vec<(BlockEndScanContext, FastUsizeMap<bool>)>,
    #[cfg(test)]
    composite_span_close_scan_token_visits: Cell<usize>,
    underclosed_block_failures: BTreeMap<(&'static str, usize), ()>,
    /// Legacy-table head-backtracking outcomes by (opener start, table
    /// source end, in-head, attempt context): `None` is a proven failure,
    /// `Some(row_start)` is the successful candidate boundary, so a repeat
    /// attempt skips the candidates that already failed.
    table_head_backtracking:
        FastMemoMap<(usize, usize, bool, RuleAttemptKey), Option<usize>>,
    deterministic_block_failures: BTreeMap<(&'static str, usize), ParseError>,
    recursion_depth_failures: FastMemoMap<RecursionDepthFailureKey, ParseError>,
    partial_rejections: BTreeMap<PartialRejectionKey, ParseError>,
    wikidot_tabview_failures: BTreeMap<(usize, bool, bool), ParseError>,
    wikidot_collapsible_failures: BTreeMap<(usize, bool), ParseError>,
    literal_region_index: Option<crate::preproc::LiteralRegionIndex>,
    wikidot_anchor_literal_region_index: Option<crate::preproc::LiteralRegionIndex>,
    comment_literal_region_index: Option<crate::preproc::LiteralRegionIndex>,
    raw_escapes_cache: Option<Vec<crate::wikidot_raw_escape::RawEscape>>,
    raw_spans: Option<Vec<crate::wikidot_raw_escape::RawSpan>>,
    wikidot_item_crossing_bolds: Option<Vec<usize>>,
    wikidot_email_pair_token_totals: Option<(usize, usize)>,
    wikidot_collapsible_outer_div_memo: BTreeMap<(usize, usize), (bool, bool)>,
    wikidot_div_enclosure_checkpoints: BTreeMap<usize, (usize, (usize, usize))>,
    wikidot_attribute_tables: Option<WikidotAttributeTables>,
    wikidot_anchor_depth_table: Option<Rc<Vec<(usize, usize)>>>,
    wikidot_list_pairing_needed: Option<bool>,
    wikidot_anchor_closer_counts: RefCell<FastUsizeMap<usize>>,
    wikidot_list_accounting: Option<WikidotListAccounting>,
    wikidot_last_alignment_closers: Option<[Option<usize>; 4]>,
    wikidot_alignment_line_states: Option<WikidotAlignmentLineStates>,
    wikidot_last_footnote_open: Option<Option<usize>>,
    wikidot_list_marker_lines: Option<Rc<Vec<ListMarkerLine>>>,
    wikidot_anchor_shields: Option<Option<Rc<AnchorShields>>>,
    wikidot_div_bounded_span: BTreeMap<usize, bool>,
    wikidot_cell_closer_reaches_row: RefCell<FastUsizeMap<bool>>,
    wikidot_cell_row_scan: RefCell<FastMemoMap<WikidotCellRowScanKey, bool>>,
    wikidot_table_scan_index: Option<Rc<WikidotTableScanIndex>>,
    triple_run_closes:
        FastMemoMap<(std::mem::Discriminant<Token>, u8), TripleRunCloseEvents>,
    wikidot_table_region_end_memo: RefCell<FastMemoMap<WikidotTableRegionScanKey, usize>>,
    wikidot_div_stream_marks: BTreeMap<usize, wikidot_state::WikidotDivStreamMark>,
    wikidot_block_pairs: block_pairs::WikidotBlockPairs,
    wikidot_line_runs: block_pairs::WikidotLineRuns,
    full_text_lowered: Option<Rc<str>>,
    wikidot_footnote_span_plan: Option<Rc<footnote_spans::FootnoteSpanPlan>>,
    pub(super) wikidot_li_cross_scan: Option<block_pairs::WikidotLiCrossScan>,
    wikidot_inline_markers: inline_pairs::WikidotInlineMarkers,
    lost_owner_outcomes: BTreeMap<LostOwnerScanKey, bool>,
    span_alias_close_scores: BTreeMap<usize, bool>,
    literal_ranges: Option<Vec<Range<usize>>>,
    wikidot_module_hidden_ranges: Option<Rc<Vec<Range<usize>>>>,
    wikidot_module_empty_plan:
        Option<Rc<crate::parsing::rule::impls::block::blocks::WikidotModulePlan>>,
    pub(super) wikidot_source_end_heads: Vec<(usize, usize)>,
    pub(super) wikidot_end_head_scan: Option<(usize, Option<usize>)>,
    pub(super) block_close_named_scans: FastMemoMap<&'static str, (usize, Option<usize>)>,
    wikidot_list_closer_scans:
        BTreeMap<(usize, bool, bool, BlockEndScanContext, BodyEndStopSignature), usize>,
    wikidot_head_dead_tail: Vec<(WikidotHeadDeadKey, usize)>,
    wikidot_iftags_pairing_ends: FastMemoMap<usize, (Option<usize>, bool)>,
    wikidot_greedy_closer_positions: FastMemoMap<String, Rc<Vec<usize>>>,
    wikidot_list_closer_presence: Option<(bool, bool)>,
    wikidot_has_li_marker: Option<bool>,
    pub(super) wikidot_line_break_scan: Option<(usize, Option<usize>)>,
    pub(super) wikidot_lf_line_bounds: Option<(usize, usize)>,
    pub(super) unmatched_close_scan: super::unmatched_close_scan::UnmatchedCloseScanCache,
    anchor_label_stop: Option<(usize, Option<usize>)>,
    link_target_stop: [Option<(usize, Option<usize>)>; 2],
    raw_forbids_stop: Option<(usize, Option<usize>)>,
    close_target_whitespace_stop: Option<(usize, Option<usize>)>,
    double_close_bracket_stop: Option<(usize, Option<usize>)>,
    label_close_or_break_stop: Option<(usize, Option<usize>)>,
    extra_bracket_target_stop: [Option<(usize, Option<usize>)>; 2],
    bracket_run: Option<(usize, usize)>,
    wikidot_footnote_label_scan: Option<(usize, Option<usize>, usize)>,
    collect_resolved_input_end: Vec<(Vec<Token>, Vec<Token>, u64, usize)>,
    closer_scan: CloserScanCache,
    wikidot_size_scan: Option<WikidotSizeScan>,
    wikidot_div_spends_close_table: Option<DivSpendsCloseTable>,
    wikidot_own_line_li_close_table: Option<Vec<(usize, usize)>>,
    wikidot_deep_marker_line_table: Option<Vec<usize>>,
    wikidot_li_gate_body_ends: FastMemoMap<usize, Option<usize>>,
}

fn has_wikidot_list_head(bytes: &[u8]) -> bool {
    let mut cursor = 0;
    while cursor + 1 < bytes.len() {
        if bytes[cursor] != b'[' || bytes[cursor + 1] != b'[' {
            cursor += 1;
            continue;
        }
        let start = cursor;
        let mut name_start = start + 2;
        if bytes.get(name_start) == Some(&b'/') {
            name_start += 1;
        }
        while matches!(bytes.get(name_start), Some(b' ' | b'\t')) {
            name_start += 1;
        }
        for name in [b"ul".as_slice(), b"ol", b"li"] {
            let name_end = name_start + name.len();
            if !bytes
                .get(name_start..name_end)
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(name))
            {
                continue;
            }
            let mut suffix = name_end;
            if bytes.get(suffix) == Some(&b'_') {
                suffix += 1;
            }
            if bytes
                .get(suffix..)
                .is_some_and(|tail| tail.starts_with(b"]][!--ftml-residual-bracket--]]"))
            {
                continue;
            }
            match bytes.get(suffix) {
                Some(b']')
                    if bytes.get(suffix + 1) == Some(&b']')
                        && bytes.get(suffix + 2) != Some(&b']') =>
                {
                    return true;
                }
                Some(b' ' | b'\t' | b'\x0b' | b'\x0c') => return true,
                _ => {}
            }
        }
        cursor = start + 2;
    }
    false
}

fn standalone_malformed_list_head_end(bytes: &[u8], start: usize) -> Option<usize> {
    let name_start = start + 2;
    let name_end = bytes.get(name_start..).and_then(|tail| {
        tail.iter()
            .position(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b']' | b'_'))
            .map(|offset| name_start + offset)
    })?;
    let name = &bytes[name_start..name_end];
    if ![b"ul".as_slice(), b"ol", b"li"]
        .iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
    {
        return None;
    }
    let line_prefix_is_whitespace = bytes[..start]
        .iter()
        .rev()
        .take_while(|byte| !matches!(byte, b'\r' | b'\n'))
        .all(|byte| matches!(byte, b' ' | b'\t'));
    let line_end = bytes[start..]
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .map_or(bytes.len(), |offset| start + offset);
    let Some(relative_close) = bytes[name_end..line_end]
        .windows(2)
        .position(|pair| pair == b"]]")
    else {
        return line_prefix_is_whitespace.then_some(line_end);
    };
    let close = name_end + relative_close;
    let end = close.saturating_add(3);
    (bytes.get(close + 2) == Some(&b']')
        && end <= line_end
        && line_prefix_is_whitespace
        && bytes[end..line_end]
            .iter()
            .all(|byte| matches!(byte, b' ' | b'\t')))
    .then_some(end)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct WikidotMidListSwallow {
    pub(crate) source_len: usize,
    pub(crate) close_start: usize,
    pub(crate) close_end: usize,
    pub(crate) remaining_enclosing: usize,
    pub(crate) discard_page_tail: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ParseCursorState<'t> {
    wikidot_li_body_boundaries: Vec<usize>,
    wikidot_table_cut_boundary: Cell<bool>,
    quote_boundary_list: QuoteBoundaryListState,
    wikidot_heading_barrier: Option<usize>,
    wikidot_heading_reopen: Option<(usize, crate::tree::HeadingReopen<'t>)>,
    wikidot_heading_line_tail_depth: usize,
    wikidot_scored_join_heads: std::collections::BTreeSet<usize>,
    wikidot_break_join_heads: std::collections::BTreeSet<usize>,
    wikidot_iftags_body_end: Cell<Option<usize>>,
    pending_iftags_end_swallows: Vec<usize>,
    wikidot_discarded_row_closers: BTreeSet<usize>,
    pub(super) wikidot_yield_orphan_closes: BTreeSet<usize>,
    wikidot_cut_scope_closers: BTreeSet<usize>,
    wikidot_li_paired_heads: std::collections::BTreeSet<usize>,
    wikidot_li_pairing_depth: Cell<usize>,
    wikidot_li_heads: Vec<WikidotLiHead>,
    wikidot_li_closes: Vec<WikidotLiClose>,
    wikidot_li_collect_stack: Vec<Option<usize>>,
    wikidot_li_swallowed_block: Cell<Option<usize>>,
    wikidot_li_shadowed_div_region: Cell<Option<usize>>,
    wikidot_li_unowned_dissolve: Cell<Option<usize>>,
    wikidot_li_cross_list_close: Cell<bool>,
    consumed_li_close_at: Option<usize>,
    wikidot_explicit_list_ends: std::collections::BTreeSet<usize>,
    wikidot_preserve_empty_lists: Cell<bool>,
    wikidot_format_collection_body: Cell<bool>,
    gate_items_allowed: Cell<bool>,
    title_footnote_fused_end: Cell<bool>,
    degraded_title_records: Vec<usize>,
    wikidot_footnote_zone_until: Cell<Option<usize>>,
    fused_name_residual: Cell<Option<usize>>,
    boundary_ejection: BlockBoundaryEjectionState<'t>,
    wikidot_list_anchor_chromes: Vec<(usize, Element<'t>)>,
    wikidot_list_anchor_unstarred: Vec<(usize, bool)>,
    wikidot_anchor_capture: Option<super::paragraph::WikidotAnchorCapture<'t>>,
    wikidot_tail_mode_start: Option<usize>,
    wikidot_pending_tail_chromes: Vec<Element<'t>>,
    wikidot_enclosing_list_numbered: Vec<bool>,
    wikidot_run_formations: Vec<(usize, bool)>,
    wikidot_literal_list_close_bytes: BTreeSet<usize>,
    gather_signals: GatherBoundarySignals,
    inline_container_body_names: Vec<&'static str>,
    pub(super) body_end_boundaries: Vec<BodyEndBoundary>,
    pub(super) body_end_stop_signatures: Vec<BodyEndStopSignature>,
    advanced_cell_span_depths: Vec<u16>,
    advanced_cell_size_depths: Vec<u16>,
    cross_li_terminated_at: Option<usize>,
    quote_escaped_units: Vec<QuoteEscapedUnit<'t>>,
    last_virtual_gate_end: Cell<Option<usize>>,
    last_wikidot_module_end: Cell<Option<usize>>,
    wikidot_post_list_follower_wrap: Option<PostListFollowerWrap>,
    wikidot_a2_crossed_follower_bare: Cell<Option<CrossedFollowerBare>>,
    pub(crate) wikidot_pipe_swallowed_list_close: Cell<Option<(usize, usize, usize)>>,
    pub(crate) wikidot_explicit_list_upper_stack: Vec<bool>,
    pub(crate) wikidot_upper_last_absorbed_scored: Cell<bool>,
    pub(crate) wikidot_flattened_upper_meta: Cell<(bool, bool, bool)>,
    pub(crate) wikidot_borrowed_list_closers: Vec<(usize, bool)>,
    pub(crate) active_row_spans: Vec<Vec<(usize, usize)>>,
    pub(crate) active_cell_spans: Vec<Vec<(usize, usize)>>,
    pub(crate) wikidot_table_cell_depth: Cell<usize>,
    pub(crate) flat_table_suppress_range: Cell<Option<(usize, usize)>>,
    pub(crate) in_spaced_tail: Cell<bool>,
    pub(crate) tabview_yield_on_table_cell: Cell<bool>,
    pub(crate) tabview_yielded_on_table_cell: Cell<bool>,
    pub(crate) wikidot_mid_list_swallow: Cell<Option<WikidotMidListSwallow>>,
    pub(crate) wikidot_explicit_list_scored_stack: Vec<bool>,
    pub(crate) wikidot_scored_list_literal_pipe_byte: Cell<Option<(usize, usize)>>,
}

pub(crate) fn wikidot_first_block_close_after_from_heads(
    heads: &[(usize, usize)],
    slot: &mut Option<(usize, Option<usize>)>,
    start: usize,
) -> Option<usize> {
    if let Some((scanned_from, found)) = *slot
        && scanned_from <= start
        && found.is_none_or(|found| found >= start)
    {
        return found;
    }

    let index = heads.partition_point(|(close_start, _)| *close_start < start);
    let found = heads.get(index).map(|(close_start, _)| *close_start);
    *slot = Some((start, found));
    found
}

impl ScanMemoCache<'_> {
    pub(super) fn wikidot_first_block_close_after(
        &mut self,
        start: usize,
    ) -> Option<usize> {
        wikidot_first_block_close_after_from_heads(
            &self.wikidot_source_end_heads,
            &mut self.wikidot_end_head_scan,
            start,
        )
    }

    pub(super) fn first_block_close_named_after(
        &mut self,
        source: &str,
        name: &'static str,
        start: usize,
    ) -> Option<usize> {
        if let Some((scanned_from, found)) =
            self.block_close_named_scans.get(name).copied()
            && scanned_from <= start
            && found.is_none_or(|found| found >= start)
        {
            return found;
        }
        let heads = &self.wikidot_source_end_heads;
        let index = heads.partition_point(|(close_start, _)| *close_start < start);
        let mut found = None;
        for (close_start, name_end) in &heads[index..] {
            let head_name = &source[close_start + 3..*name_end];
            let bare = head_name.strip_suffix('_').unwrap_or(head_name);
            if bare.eq_ignore_ascii_case(name) {
                found = Some(*close_start);
                break;
            }
        }
        self.block_close_named_scans.insert(name, (start, found));
        found
    }
}

#[derive(Debug)]
pub(crate) enum QuoteEscapedUnit<'t> {
    Elements(Vec<Element<'t>>, bool),
    Row(usize, Vec<Element<'t>>, bool),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct WikidotLiHead {
    pub(crate) pos: usize,
    pub(crate) depth: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct WikidotLiClose {
    pub(crate) pos: usize,
    pub(crate) depth: usize,
    pub(crate) paired: Option<usize>,
    pub(crate) prev_paired: Option<usize>,
}

fn wikidot_line_is_list_item(rest: &str) -> bool {
    matches!(rest, "*" | "#")
        || rest.starts_with("* ")
        || rest.starts_with("*\t")
        || rest.starts_with("# ")
        || rest.starts_with("#\t")
}

fn token_starts_line(token: Token) -> bool {
    token == Token::InputStart
        || token == Token::LineBreak
        || token == Token::ParagraphBreak
}

fn is_optional_space_token(token: Token) -> bool {
    token == Token::Whitespace
        || token == Token::LineBreak
        || token == Token::ParagraphBreak
        || token == Token::Equals
}

const NATIVE_BLOCKQUOTE_DEPTH_NONE: u32 = u32::MAX;

type WikidotCodeCandidateCache =
    RefCell<Option<Rc<BTreeMap<usize, crate::wikidot_code::WikidotCodeCandidate>>>>;

#[derive(Debug, Clone)]
pub struct Parser<'r, 't> {
    page_info: &'r PageInfo<'t>,
    settings: &'r WikitextSettings,
    user_info: UserInfoResolverRef<'r>,

    current: &'r ExtractedToken,
    remaining: &'r [ExtractedToken],
    tokens: &'r [ExtractedToken],
    full_text: FullText<'t>,
    delayed_markers: &'r BTreeMap<usize, DelayedMarker>,

    rule: Rule,
    depth: usize,
    max_recursion_depth: usize,

    pub(super) discarding_hidden_body: bool,
    pub(super) module_line_start_closer: bool,
    wikidot_iftags_resolved: bool,
    wikidot_pre_iftags_source: Option<&'r str>,
    pub(super) hidden_body_boundaries: Vec<HiddenBodyBoundary>,

    pub(crate) shared: Rc<ParserShared<'t>>,

    accepts_partial: AcceptsPartial,
    accepts_partial_depth: u16,
    boundary: WikidotBoundaryState,
    native_blockquote_depth: u32,
    quote_body_cursor: Option<QuoteBodyCursor>,
    wikidot: WikidotState,
}

pub(crate) fn wikidot_own_line_prefix(source: &str, byte: usize) -> bool {
    let end = byte.min(source.len());
    let start = source[..end].rfind('\n').map_or(0, |offset| offset + 1);
    source[start..end].trim_matches([' ', '\t']).is_empty()
}

pub(crate) fn wikidot_quoted_own_line_prefix(source: &str, byte: usize) -> bool {
    let end = byte.min(source.len());
    let start = source[..end].rfind('\n').map_or(0, |offset| offset + 1);
    source[start..end]
        .chars()
        .all(|character| matches!(character, '>' | ' ' | '\t'))
}

pub(crate) fn closer_whitespace_is_quote_row_prefix(
    source: &str,
    whitespace_start: usize,
    whitespace_end: usize,
) -> bool {
    let start = whitespace_start.min(source.len());
    let end = whitespace_end.min(source.len());
    if source.get(start..end) != Some(" ") {
        return false;
    }
    let line_start = source[..start].rfind('\n').map_or(0, |offset| offset + 1);
    let prefix = &source[line_start..start];
    !prefix.is_empty() && prefix.bytes().all(|byte| byte == b'>')
}

fn wikidot_closer_ends_line(source: &str, byte: usize) -> bool {
    let start = byte.min(source.len());
    let end = source[start..]
        .find('\n')
        .map_or(source.len(), |offset| start + offset);
    source[start..end].trim_end().ends_with("]]")
}

fn wikidot_split_close_after_end_marker(rest: &str) -> bool {
    let Some(first) = rest.find(']') else {
        return false;
    };
    if rest.as_bytes().get(first + 1) == Some(&b']') {
        return false;
    }
    let after = &rest[first + 1..];
    let trimmed = after.trim_start_matches([' ', '\t']);
    trimmed.len() != after.len() && trimmed.starts_with(']') && !trimmed.starts_with("]]")
}

/// Count `[[/a]]` and `[[/anchor]]` closers from `from_byte` to EOF in source
/// text (best-effort; matches the common Wikidot closer shape).
fn wikidot_source_has_list_crossing_marker(lowered: &str) -> bool {
    let bytes = lowered.as_bytes();
    let mut index = 0usize;
    while index + 2 < bytes.len() {
        if bytes[index] == b'[' && bytes[index + 1] == b'[' {
            let mut cursor = index + 2 + usize::from(bytes[index + 2] == b'/');
            while matches!(bytes.get(cursor), Some(b' ' | b'\t')) {
                cursor += 1;
            }
            let rest = &bytes[cursor..];
            let named = ["li", "div", "note", "collapsible"].iter().any(|name| {
                rest.starts_with(name.as_bytes())
                    && matches!(
                        bytes.get(cursor + name.len()),
                        Some(b']' | b'_' | b' ' | b'\t' | b'\x0b' | b'\x0c')
                    )
            });
            let align = matches!(rest.first(), Some(b'=' | b'>' | b'<'))
                && matches!(
                    bytes.get(cursor + 1),
                    Some(b']' | b'_' | b'=' | b' ' | b'\t' | b'\x0b' | b'\x0c')
                );
            if named || align {
                return true;
            }
        }
        index += 1;
    }
    false
}

pub(crate) fn wikidot_remaining_anchor_closer_markers(
    parser: &Parser<'_, '_>,
    from_byte: usize,
    legacy: bool,
) -> usize {
    let source = parser.full_text().inner();
    let mut path: Vec<(usize, usize)> = Vec::new();
    let mut pos = from_byte.min(source.len());
    let close_open_finder = memchr::memmem::Finder::new(b"[[/");
    let close_end_finder = memchr::memmem::Finder::new(b"]]");
    let base = loop {
        if let Some(&cached) = parser
            .shared
            .store
            .memos
            .borrow()
            .wikidot_anchor_closer_counts
            .borrow()
            .get(&pos)
        {
            break cached;
        }
        let Some(rel) = close_open_finder.find(&source.as_bytes()[pos..]) else {
            parser
                .shared
                .store
                .memos
                .borrow()
                .wikidot_anchor_closer_counts
                .borrow_mut()
                .insert(pos, 0);
            break 0;
        };
        let marker_start = pos + rel;
        let start = marker_start + 3;
        let rest = &source[start..];
        if legacy && wikidot_split_close_after_end_marker(rest) {
            path.push((pos, 0));
            pos = start;
            continue;
        }
        let Some(close_rel) = close_end_finder.find(rest.as_bytes()) else {
            parser
                .shared
                .store
                .memos
                .borrow()
                .wikidot_anchor_closer_counts
                .borrow_mut()
                .insert(pos, 0);
            break 0;
        };
        let name = rest[..close_rel].trim();
        let delta = if (name.eq_ignore_ascii_case("a")
            || name.eq_ignore_ascii_case("anchor"))
            && !parser.wikidot_anchor_shielded_region_contains(marker_start)
        {
            1
        } else {
            0
        };
        path.push((pos, delta));
        pos = start + close_rel + 2;
    };
    let mut acc = base;
    for (step_pos, delta) in path.iter().rev() {
        acc += delta;
        parser
            .shared
            .store
            .memos
            .borrow()
            .wikidot_anchor_closer_counts
            .borrow_mut()
            .insert(*step_pos, acc);
    }
    acc
}

pub(crate) fn wikidot_anchor_block_open_depth_before(
    parser: &Parser<'_, '_>,
    from_byte: usize,
) -> usize {
    // Answered from the per-parse scan table: the prefix scan below is
    // a single deterministic walk, so the depth for any prefix end is
    // the depth recorded by the last step whose search position stayed
    // within the prefix (steps past it either fail their `]]` search
    // inside the prefix or never run; the steps it skips are exactly
    // the table entries past that point). This used to rescan the
    // whole prefix for every anchor opener.
    let table = parser.wikidot_anchor_depth_table();
    let end = from_byte.min(parser.full_text().inner().len());
    let cut = table.partition_point(|&(search_after, _)| search_after <= end);
    if cut == 0 { 0 } else { table[cut - 1].1 }
}

fn build_wikidot_anchor_depth_table(parser: &Parser<'_, '_>) -> Vec<(usize, usize)> {
    let source = parser.full_text().inner();
    let end = source.len();
    let prefix = source;
    let mut table = Vec::new();
    let mut depth = 0usize;
    let mut search = 0usize;
    while let Some(rel) = prefix[search..].find("[[") {
        let idx = search + rel;
        if idx + 2 >= end {
            break;
        }
        if prefix.as_bytes().get(idx + 2).copied() == Some(b'/') {
            let name_start = idx + 3;
            let tail = &prefix[name_start..];
            let Some(close_rel) = tail.find("]]") else {
                break;
            };
            let name = tail[..close_rel].trim();
            if (name.eq_ignore_ascii_case("a") || name.eq_ignore_ascii_case("anchor"))
                && !parser.wikidot_anchor_shielded_region_contains(idx)
            {
                depth = depth.saturating_sub(1);
            }
            search = name_start + close_rel + 2;
            table.push((search, depth));
            continue;
        }
        let after = &prefix[idx + 2..];
        let Some(head_rel) = after.find("]]") else {
            break;
        };
        let head = &after[..head_rel];
        let mut parts = head.split(|c: char| c.is_whitespace() || c == ']');
        let first = parts.next().expect("split yields first");
        if first.is_empty() {
            search = idx + 2;
            table.push((search, depth));
            continue;
        }
        let anchor_name = first.strip_suffix('_').unwrap_or(first);
        if (anchor_name.eq_ignore_ascii_case("a")
            || anchor_name.eq_ignore_ascii_case("anchor"))
            && !parser.wikidot_anchor_shielded_region_contains(idx)
        {
            depth += 1;
            search = idx + 2 + head_rel + 2;
            table.push((search, depth));
            continue;
        }
        search = idx + 2;
        table.push((search, depth));
    }
    table
}

fn triple_run_close_events(
    tokens: &[ExtractedToken],
    token: Token,
    delimiter: u8,
    bytes: &[u8],
) -> Vec<(usize, usize)> {
    let mut events = Vec::new();
    if token == Token::Subscript {
        for index in 0..bytes.len() {
            if bytes[index] != delimiter
                || index == 0
                || !matches!(bytes[index - 1], b' ' | b'\t')
            {
                continue;
            }
            let mut run_end = index;
            while bytes.get(run_end) == Some(&delimiter) {
                run_end += 1;
            }
            if run_end - index >= 3 {
                events.push((index, run_end));
            }
        }
        return events;
    }

    for (index, closer) in tokens.iter().enumerate() {
        if closer.token != token
            || closer.span_end() - closer.span_start() != 2
            || closer.span_start() == 0
            || !matches!(bytes[closer.span_start() - 1], b' ' | b'\t')
        {
            continue;
        }
        let run_start = closer.span_start();
        let mut run_end = run_start;
        for following in &tokens[index..] {
            if following.span_start() != run_end
                || following.is_empty()
                || !bytes[following.span()]
                    .iter()
                    .all(|&byte| byte == delimiter)
            {
                break;
            }
            run_end = following.span_end();
        }
        if run_end - run_start >= 3 {
            events.push((index, run_end));
        }
    }
    events
}

fn segment_has_tab_panel(elements: &[Element<'_>]) -> bool {
    let Some(Element::Container(container)) = elements.last() else {
        return false;
    };
    if container.ctype() != crate::tree::ContainerType::Blockquote {
        return false;
    }
    let nested = container.elements();
    if matches!(
        nested.last(),
        Some(Element::Container(inner))
            if inner.ctype() == crate::tree::ContainerType::Blockquote
    ) {
        return segment_has_tab_panel(nested);
    }
    nested.iter().any(|element| {
        matches!(
            element,
            Element::Container(panel)
                if panel
                    .attributes()
                    .get()
                    .contains_key(crate::tree::WIKIDOT_TAB_PANEL_MARKER)
        )
    })
}

fn tab_split_panel_children<'a, 't>(
    elements: &'a mut Vec<Element<'t>>,
) -> Option<&'a mut Vec<Element<'t>>> {
    let container = match elements.last_mut()? {
        Element::Container(container)
            if container.ctype() == crate::tree::ContainerType::Blockquote =>
        {
            container
        }
        _ => return None,
    };
    let nested = container.elements_mut();
    if matches!(
        nested.last(),
        Some(Element::Container(inner))
            if inner.ctype() == crate::tree::ContainerType::Blockquote
    ) {
        return tab_split_panel_children(nested);
    }
    let has_panel = nested.iter().any(|element| {
        matches!(
            element,
            Element::Container(panel)
                if panel
                    .attributes()
                    .get()
                    .contains_key(crate::tree::WIKIDOT_TAB_PANEL_MARKER)
        )
    });
    has_panel.then_some(nested)
}

impl<'r, 't> Parser<'r, 't> {
    pub(crate) fn new(
        tokenization: &'r Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Self {
        Self::new_with_user_info(tokenization, page_info, settings, &SHARED_HANDLE)
    }

    pub(crate) fn new_with_user_info(
        tokenization: &'r Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
        user_info: &'r dyn UserInfoResolver,
    ) -> Self {
        Self::new_with_recursion_limit_and_user_info(
            tokenization,
            page_info,
            settings,
            DEFAULT_MAX_RECURSION_DEPTH,
            user_info,
        )
    }

    pub(crate) fn new_with_recursion_limit_and_user_info(
        tokenization: &'r Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
        max_recursion_depth: usize,
        user_info: &'r dyn UserInfoResolver,
    ) -> Self {
        let full_text = tokenization.full_text();
        let (current, remaining) = tokenization
            .tokens()
            .split_first()
            .expect("Parsed tokens list was empty (expected at least one element)");

        let precomputed_code_candidates = if settings.layout.legacy() {
            Some(crate::wikidot_code::candidates(full_text.inner()))
        } else {
            None
        };
        Parser {
            page_info,
            settings,
            user_info: UserInfoResolverRef::new(user_info),
            current,
            remaining,
            tokens: tokenization.tokens(),
            full_text,
            delayed_markers: tokenization.delayed_markers(),
            rule: RULE_PAGE,
            depth: 0,
            max_recursion_depth,
            discarding_hidden_body: false,
            wikidot_iftags_resolved: false,
            wikidot_pre_iftags_source: None,
            hidden_body_boundaries: Vec::new(),
            shared: Rc::new({
                let source = tokenization.full_text().inner();
                let source_bytes = source.as_bytes();
                let mut wikidot_source_end_heads: Vec<(usize, usize)> = Vec::new();
                let mut search = 0usize;
                while search + 2 < source_bytes.len() {
                    if source_bytes[search] == b'['
                        && source_bytes[search + 1] == b'['
                        && source_bytes[search + 2] == b'/'
                    {
                        let close_start = search;
                        let name_start = close_start + 3;
                        let name_end = source
                            .get(name_start..)
                            .map(|after_slash| {
                                name_start
                                    + after_slash
                                        .find(|c: char| c.is_whitespace() || c == ']')
                                        .unwrap_or(after_slash.len())
                            })
                            .unwrap_or(name_start);
                        wikidot_source_end_heads.push((close_start, name_end));
                        search = close_start + 3;
                    } else {
                        search += 1;
                    }
                }
                let (
                    wikidot_block_pairs,
                    wikidot_div_stream_marks,
                    literal_region_index,
                    comment_literal_region_index,
                ) = if let Some(ref code_candidates) = precomputed_code_candidates {
                    let literal =
                        crate::preproc::LiteralRegionIndex::new_with_code_candidates(
                            source,
                            code_candidates,
                        );
                    let comment_literal =
                        crate::preproc::LiteralRegionIndex::for_comments_from_base(
                            source, &literal,
                        );
                    let div_marks =
                        wikidot_state::compute_wikidot_div_stream_marks_with_literal(
                            tokenization.tokens(),
                            source,
                            &literal,
                            &comment_literal,
                        );
                    let block_pairs =
                        block_pairs::compute_wikidot_block_pairs_with_precomputed(
                            tokenization.tokens(),
                            source,
                            page_info,
                            &literal,
                            &comment_literal,
                            code_candidates,
                            &div_marks,
                        );
                    (block_pairs, div_marks, Some(literal), Some(comment_literal))
                } else {
                    (
                        block_pairs::WikidotBlockPairs::default(),
                        BTreeMap::new(),
                        None,
                        None,
                    )
                };
                let wikidot_inline_markers = if settings.layout.legacy() {
                    inline_pairs::compute_wikidot_inline_markers(
                        tokenization.full_text().inner(),
                        tokenization.tokens(),
                        &wikidot_block_pairs,
                    )
                } else {
                    inline_pairs::WikidotInlineMarkers::default()
                };
                ParserShared {
                    store: SharedParseStore {
                        memos: RefCell::new(ScanMemoCache {
                            wikidot_div_stream_marks,
                            literal_region_index,
                            comment_literal_region_index,
                            wikidot_block_pairs,
                            wikidot_source_end_heads,
                            wikidot_inline_markers,
                            closer_scan: CloserScanCache::new(
                                tokenization.tokens().len(),
                            ),
                            wikidot_line_runs: if settings.layout.legacy() {
                                block_pairs::compute_wikidot_line_runs(
                                    tokenization.full_text().inner(),
                                )
                            } else {
                                block_pairs::WikidotLineRuns::default()
                            },
                            ..Default::default()
                        }),
                        cursor: RefCell::new(ParseCursorState::default()),
                    },
                    table_of_contents: RefCell::new(Default::default()),
                    html_blocks: RefCell::new(Vec::new()),
                    code_blocks: RefCell::new(Vec::new()),
                    footnotes: RefCell::new(Vec::new()),
                    footnote_row_tails: RefCell::new(Vec::new()),
                    bibliographies: RefCell::new(BibliographyList::new()),
                    quote_scan_cache: RefCell::new(BTreeMap::new()),
                    two_block_end_scan_cache: RefCell::new(Vec::new()),
                    single_link_label_owner_scan_cache: RefCell::new(BTreeMap::new()),
                    wikidot_code_candidate_cache: RefCell::new(
                        precomputed_code_candidates.map(Rc::new),
                    ),
                    #[cfg(test)]
                    quote_scan_token_visits: Cell::new(0),
                    #[cfg(test)]
                    underline_fast_path_visits: Cell::new(0),
                    #[cfg(test)]
                    block_end_scan_token_visits: Cell::new(0),
                }
            }),
            module_line_start_closer: false,
            accepts_partial: AcceptsPartial::None,
            accepts_partial_depth: 0,
            boundary: WikidotBoundaryState::new(tokenization.footnote_block_consumed()),
            native_blockquote_depth: NATIVE_BLOCKQUOTE_DEPTH_NONE,
            quote_body_cursor: None,
            wikidot: WikidotState::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn wikidot_block_pairs_for_test(&self) -> block_pairs::WikidotBlockPairs {
        self.shared.store.memos.borrow().wikidot_block_pairs.clone()
    }

    pub(crate) fn wikidot_inline_marker_role(
        &self,
    ) -> Option<inline_pairs::InlineMarkerRole> {
        let current = self.current();
        if !inline_pairs::is_marker(current.token) {
            return None;
        }
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_inline_markers
            .role_at_byte(current.span_start())
            .cloned()
    }

    pub(crate) fn wikidot_block_pair_at_head_byte(
        &self,
        head_byte: usize,
    ) -> Option<block_pairs::WikidotBlockPair> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .pair_at_head_byte(head_byte)
            .copied()
    }

    pub(crate) fn wikidot_ws_body_pair_covers(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .ws_body_pair_covers(self.full_text().inner(), byte)
    }

    pub(crate) fn wikidot_block_pair_at_closer_byte(
        &self,
        closer_byte: usize,
    ) -> Option<block_pairs::WikidotBlockPair> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .pair_at_closer_byte(closer_byte)
            .copied()
    }

    pub(crate) fn wikidot_iftags_resolved(&self) -> bool {
        self.wikidot_iftags_resolved
    }

    pub(crate) fn set_wikidot_iftags_resolved(&mut self, value: bool) {
        self.wikidot_iftags_resolved = value;
    }

    pub(crate) fn wikidot_pre_iftags_source(&self) -> Option<&'r str> {
        self.wikidot_pre_iftags_source
    }

    pub(crate) fn set_wikidot_pre_iftags_source(&mut self, value: Option<&'r str>) {
        self.wikidot_pre_iftags_source = value;
    }

    pub(crate) fn wikidot_iftags_elision_at(
        &self,
        byte: usize,
    ) -> Option<std::ops::Range<usize>> {
        if self.wikidot_iftags_resolved {
            return None;
        }
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .iftags_elisions()
            .iter()
            .find(|range| range.contains(&byte))
            .cloned()
    }

    pub(crate) fn wikidot_block_pairs_closed_between(
        &self,
        from_byte: usize,
        to_byte: usize,
    ) -> Vec<(usize, block_pairs::WikidotBlockPair)> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .closers_between(from_byte, to_byte)
            .map(|(byte, pair)| (byte, *pair))
            .collect()
    }

    pub(crate) fn wikidot_flat_pair_open_at(&self, byte: usize) -> bool {
        let cache = self.shared.store.memos.borrow();
        cache
            .wikidot_block_pairs
            .heads_between(0, byte)
            .any(|pair| pair.kind.emits_flat() && pair.closer_byte > byte)
    }

    pub(crate) fn wikidot_flat_ancestor_wraps_table(&self, byte: usize) -> bool {
        let cache = self.shared.store.memos.borrow();
        let pairs = &cache.wikidot_block_pairs;
        let Some(table_head) = pairs
            .heads_between(0, byte)
            .filter(|pair| {
                pair.kind == block_pairs::WikidotBlockKind::Table
                    && byte < pair.closer_byte
            })
            .map(|pair| pair.head_byte)
            .max()
        else {
            return false;
        };
        pairs
            .heads_between(0, table_head)
            .any(|pair| pair.kind.emits_flat() && pair.closer_byte > byte)
    }

    pub(crate) fn wikidot_iftags_elisions(&self) -> Vec<Range<usize>> {
        if self.wikidot_iftags_resolved {
            return Vec::new();
        }
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .iftags_elisions()
            .to_vec()
    }

    pub(crate) fn wikidot_greedy_tail_within(&self, from: usize, to: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .has_greedy_tail_within(from, to)
    }

    pub(crate) fn wikidot_greedy_tail_covers(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .greedy_range_covering(byte)
            .is_some()
    }

    /// Whether every legacy closer marker of one of the given names after the
    /// opener lies inside a greedy iframe URL tail, so no pair can survive.
    fn wikidot_greedy_closer_positions(&self, name: &str) -> Rc<Vec<usize>> {
        if let Some(positions) = self
            .shared
            .store
            .memos
            .borrow()
            .wikidot_greedy_closer_positions
            .get(name)
        {
            return Rc::clone(positions);
        }
        let source = self.full_text().inner();
        let lower = self.full_text_lowered();
        let needle = format!("[[/{}", name);
        let mut positions = Vec::new();
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(&needle) {
            let byte = search_from + rel;
            let after = source.get(byte + needle.len()..);
            let closes = after.is_some_and(|rest| {
                rest.starts_with("]]") || rest.starts_with(' ') || rest.starts_with('\t')
            });
            if closes {
                positions.push(byte);
            }
            search_from = byte + needle.len();
        }
        let positions = Rc::new(positions);
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_greedy_closer_positions
            .insert(name.to_owned(), Rc::clone(&positions));
        positions
    }

    pub(crate) fn wikidot_greedy_tail_eats_closers(
        &self,
        opener_start: usize,
        names: &[&str],
    ) -> bool {
        for name in names {
            let positions = self.wikidot_greedy_closer_positions(name);
            let first = positions.partition_point(|&byte| byte < opener_start);
            for &byte in &positions[first..] {
                if !self.wikidot_greedy_tail_covers(byte) {
                    return false;
                }
            }
        }
        true
    }

    pub(crate) fn set_wikidot_heading_reopen(
        &self,
        value: Option<(usize, crate::tree::HeadingReopen<'t>)>,
    ) {
        self.shared.store.cursor.borrow_mut().wikidot_heading_reopen = value;
    }

    /// Where the last `[[/<]]`, `[[/>]]`, `[[/=]]` and `[[/==]]` start.
    pub(crate) fn wikidot_last_alignment_closers(&self) -> [Option<usize>; 4] {
        *self
            .shared
            .store
            .memos
            .borrow_mut()
            .wikidot_last_alignment_closers
            .get_or_insert_with(|| {
                ["[[/<]]", "[[/>]]", "[[/=]]", "[[/==]]"]
                    .map(|closer| self.full_text().inner().rfind(closer))
            })
    }

    pub(crate) fn wikidot_alignment_line_states(&self) -> Rc<Vec<(usize, [bool; 4])>> {
        if let Some(states) = &self
            .shared
            .store
            .memos
            .borrow()
            .wikidot_alignment_line_states
        {
            return Rc::clone(states);
        }
        let mut open = [false; 4];
        let mut states = Vec::new();
        let text = self.full_text().inner();
        for piece in text.split_inclusive('\n') {
            let without_newline = piece.strip_suffix('\n').unwrap_or(piece);
            let line = without_newline
                .strip_suffix('\r')
                .unwrap_or(without_newline);
            apply_alignment_marker_effect_for_line(&mut open, line);
            states.push((piece.len() + states.last().map_or(0, |(end, _)| *end), open));
        }
        let states = Rc::new(states);
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_alignment_line_states = Some(Rc::clone(&states));
        states
    }

    pub(crate) fn wikidot_alignment_state_at(&self, before_cut: usize) -> [bool; 4] {
        if self.full_text().inner().get(..before_cut).is_none() {
            return [false; 4];
        }
        let states = self.wikidot_alignment_line_states();
        let complete = states.partition_point(|(end, _)| *end <= before_cut);
        let mut open = if complete == 0 {
            [false; 4]
        } else {
            states[complete - 1].1
        };
        let line_start = complete
            .checked_sub(1)
            .map_or(0, |previous| states[previous].0);
        let partial = self
            .full_text()
            .inner()
            .get(line_start..before_cut)
            .unwrap_or_default();
        apply_alignment_marker_effect_for_line(&mut open, partial);
        open
    }

    pub(crate) fn wikidot_anchor_shields(
        &self,
        build: impl FnOnce() -> Option<AnchorShields>,
    ) -> Option<Rc<AnchorShields>> {
        if let Some(shields) = &self.shared.store.memos.borrow().wikidot_anchor_shields {
            return shields.clone();
        }
        let shields = build().map(Rc::new);
        self.shared.store.memos.borrow_mut().wikidot_anchor_shields =
            Some(shields.clone());
        shields
    }

    pub(crate) fn wikidot_list_marker_lines(&self) -> Rc<Vec<ListMarkerLine>> {
        Rc::clone(
            self.shared
                .store
                .memos
                .borrow_mut()
                .wikidot_list_marker_lines
                .get_or_insert_with(|| {
                    Rc::new(list_marker_lines(self.full_text().inner()))
                }),
        )
    }

    pub(crate) fn wikidot_last_footnote_open(&self) -> Option<usize> {
        let lowered = self.full_text_lowered();
        *self
            .shared
            .store
            .memos
            .borrow_mut()
            .wikidot_last_footnote_open
            .get_or_insert_with(|| lowered.rfind("[[footnote"))
    }

    pub(crate) fn full_text_lowered(&self) -> std::rc::Rc<str> {
        let mut cache = self.shared.store.memos.borrow_mut();
        if let Some(lowered) = &cache.full_text_lowered {
            return std::rc::Rc::clone(lowered);
        }
        let lowered: std::rc::Rc<str> =
            self.full_text().inner().to_ascii_lowercase().into();
        cache.full_text_lowered = Some(std::rc::Rc::clone(&lowered));
        lowered
    }

    pub(crate) fn take_wikidot_heading_reopen(
        &self,
    ) -> Option<(usize, crate::tree::HeadingReopen<'t>)> {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_heading_reopen
            .take()
    }

    pub(crate) fn set_wikidot_heading_line_tail(&self, enter: bool) {
        let mut cursor = self.shared.store.cursor.borrow_mut();
        if enter {
            cursor.wikidot_heading_line_tail_depth += 1;
        } else {
            cursor.wikidot_heading_line_tail_depth =
                cursor.wikidot_heading_line_tail_depth.saturating_sub(1);
        }
    }

    pub(crate) fn in_wikidot_heading_line_tail(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_heading_line_tail_depth
            > 0
    }

    pub(crate) fn table_of_contents_len(&self) -> usize {
        self.shared.table_of_contents.borrow().entries.len()
    }

    /// While a Wikidot heading line is being split at a flat block closer,
    /// this holds the closer byte so nested collections stop there too.
    pub(crate) fn set_wikidot_heading_barrier(&self, value: Option<usize>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_heading_barrier = value;
    }

    pub(crate) fn wikidot_heading_barrier(&self) -> Option<usize> {
        self.shared.store.cursor.borrow().wikidot_heading_barrier
    }

    pub(crate) fn wikidot_heading_line_range(
        &self,
        byte: usize,
    ) -> Option<(usize, usize)> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .heading_line_range(byte)
    }

    pub(crate) fn wikidot_byte_on_heading_line(&self, byte: usize) -> bool {
        self.wikidot_heading_line_range(byte).is_some()
    }

    pub(crate) fn wikidot_byte_inside_list_item(&self, byte: usize) -> bool {
        if !self.settings().layout.legacy() {
            return false;
        }
        let cache = self.shared.store.cursor.borrow();
        let Some(head) = cache
            .wikidot_li_heads
            .iter()
            .rev()
            .find(|head| head.pos <= byte)
        else {
            return false;
        };
        cache
            .wikidot_li_closes
            .iter()
            .all(|close| !(head.pos < close.pos && close.pos < byte))
    }

    pub(crate) fn set_wikidot_consumed_li_close(&self, byte: usize) {
        self.shared.store.cursor.borrow_mut().consumed_li_close_at = Some(byte);
    }

    pub(crate) fn wikidot_consumed_li_close(&self) -> Option<usize> {
        self.shared.store.cursor.borrow().consumed_li_close_at
    }

    pub(crate) fn clear_wikidot_consumed_li_close(&self) {
        self.shared.store.cursor.borrow_mut().consumed_li_close_at = None;
    }

    /// `[[/li]]`/`[[/ul]]`/`[[/ol]]` closers on the same heading line, as
    /// (closer start, is_ul), in source order. Live stops an in-item
    /// heading at such a close and deletes it (h14/v1 probes); at top
    /// level it stays heading text.
    pub(crate) fn wikidot_heading_list_closers(
        &self,
        from_byte: usize,
    ) -> Vec<(usize, bool)> {
        if !self.settings().layout.legacy()
            || !self.wikidot_byte_inside_list_item(from_byte)
        {
            return Vec::new();
        }
        let source = self.full_text().inner();
        let (line_end, mut closers) = {
            let memos = self.shared.store.memos.borrow();
            let Some((_, line_end)) =
                memos.wikidot_block_pairs.heading_line_range(from_byte)
            else {
                return Vec::new();
            };
            let mut closers = Vec::new();
            for (close_start, name_end) in &memos.wikidot_source_end_heads {
                if *close_start < from_byte || *close_start >= line_end {
                    continue;
                }
                let Some(name) = source.get(*close_start + 3..*name_end) else {
                    continue;
                };
                if name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol") {
                    closers.push((*close_start, true));
                }
            }
            (line_end, closers)
        };
        let cursor = self.shared.store.cursor.borrow();
        closers.extend(
            cursor
                .wikidot_li_closes
                .iter()
                .filter(|close| from_byte <= close.pos && close.pos < line_end)
                .map(|close| (close.pos, false)),
        );
        closers.sort_by_key(|(byte, _)| *byte);
        closers
    }

    pub(crate) fn wikidot_heading_flat_closers(
        &self,
        from_byte: usize,
    ) -> Vec<(usize, usize, block_pairs::WikidotBlockKind)> {
        let candidates: Vec<(usize, usize, block_pairs::WikidotBlockPair)> = {
            let memos = self.shared.store.memos.borrow();
            let pairs = &memos.wikidot_block_pairs;
            let Some((line_start, line_end)) = pairs.heading_line_range(from_byte) else {
                return Vec::new();
            };
            pairs
                .closers_between(from_byte, line_end)
                .filter(|(_, pair)| pair.head_byte < line_start)
                .filter_map(|(closer_byte, pair)| {
                    pairs
                        .closer_end_byte(closer_byte)
                        .map(|end| (closer_byte, end, *pair))
                })
                .collect()
        };
        candidates
            .into_iter()
            .filter(|(_, _, pair)| self.wikidot_pair_goes_flat(pair))
            .map(|(closer_byte, end, pair)| (closer_byte, end, pair.kind))
            .collect()
    }

    pub(crate) fn wikidot_heading_pair_same_line_closer(
        &self,
        head_byte: usize,
    ) -> Option<usize> {
        let cache = self.shared.store.memos.borrow();
        let pairs = &cache.wikidot_block_pairs;
        let pair = pairs.pair_at_head_byte(head_byte)?;
        let (line_start, line_end) = pairs.heading_line_range(head_byte)?;
        (line_start <= pair.closer_byte && pair.closer_byte < line_end)
            .then_some(pair.closer_byte)
    }

    pub(crate) fn wikidot_heading_collapsible_head(
        &self,
        from_byte: usize,
    ) -> Option<usize> {
        let cache = self.shared.store.memos.borrow();
        let pairs = &cache.wikidot_block_pairs;
        let (_, line_end) = pairs.heading_line_range(from_byte)?;
        pairs
            .heads_between(from_byte, line_end)
            .find(|pair| pair.kind == block_pairs::WikidotBlockKind::Collapsible)
            .map(|pair| pair.head_byte)
    }

    pub(crate) fn wikidot_scan_shows_stolen_head(
        &self,
        kind: block_pairs::WikidotBlockKind,
        head_byte: usize,
    ) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .shows_stolen_head(kind, head_byte)
    }

    pub(crate) fn wikidot_close_is_foster(&self, head_byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .is_foster_head(head_byte)
    }

    #[inline]
    pub(crate) fn wikidot_iftags_body_end(&self) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_iftags_body_end
            .get()
    }

    #[inline]
    pub(crate) fn set_wikidot_iftags_body_end(&self, value: Option<usize>) {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_iftags_body_end
            .set(value);
    }

    pub(crate) fn push_pending_iftags_end_swallow(&self, position: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .pending_iftags_end_swallows
            .push(position);
    }

    pub(crate) fn has_pending_iftags_end_swallow(&self, position: usize) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .pending_iftags_end_swallows
            .contains(&position)
    }

    /// L85: whether a suspended iftags gate still has its designated end
    /// ahead of the current position (the post-list text belongs to its
    /// body even though the gate's boundary is not on the stack).
    pub(crate) fn has_pending_iftags_end_ahead(&self) -> bool {
        let here = self.current().span_start();
        self.shared
            .store
            .cursor
            .borrow()
            .pending_iftags_end_swallows
            .iter()
            .any(|pending| *pending > here)
    }

    pub(crate) fn push_wikidot_discarded_row_closer(&self, position: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_discarded_row_closers
            .insert(position);
    }

    pub(crate) fn wikidot_discarded_row_closer(&self, position: usize) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_discarded_row_closers
            .contains(&position)
    }

    pub(crate) fn push_wikidot_cut_scope_closer(&self, position: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_cut_scope_closers
            .insert(position);
    }

    pub(crate) fn wikidot_cut_scope_closer(&self, position: usize) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_cut_scope_closers
            .contains(&position)
    }

    pub(crate) fn take_pending_iftags_end_swallow(&self, position: usize) -> bool {
        let mut cache = self.shared.store.cursor.borrow_mut();
        match cache
            .pending_iftags_end_swallows
            .iter()
            .position(|pending| *pending == position)
        {
            Some(index) => {
                cache.pending_iftags_end_swallows.remove(index);
                true
            }
            None => false,
        }
    }

    pub(crate) fn set_wikidot_li_paired_heads(
        &self,
        heads: std::collections::BTreeSet<usize>,
    ) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_li_paired_heads = heads;
    }

    pub(crate) fn wikidot_li_head_paired(&self, position: usize) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_paired_heads
            .contains(&position)
    }

    pub(crate) fn record_wikidot_explicit_list_end(&self, position: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_explicit_list_ends
            .insert(position);
    }

    pub(crate) fn wikidot_line_follows_explicit_list(&self, position: usize) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let text = self.full_text().inner();
        cache
            .wikidot_explicit_list_ends
            .range(..position)
            .next_back()
            .is_some_and(|end| {
                let gap = &text[*end..position];
                let list_end = text[..*end].trim_end_matches('\n');
                let line_start = list_end.rfind('\n').map_or(0, |index| index + 1);
                !list_end.ends_with([' ', '\t'])
                    && (matches!(gap, "\n" | "\r\n")
                        || list_end[line_start..].starts_with('>')
                            && quoted_line_break_only(gap.trim_start_matches('\n')))
            })
    }

    pub(crate) fn wikidot_explicit_list_ends_between(
        &self,
        from_byte: usize,
        to_byte: usize,
    ) -> Vec<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_explicit_list_ends
            .range(from_byte..=to_byte)
            .copied()
            .collect()
    }

    pub(crate) fn wikidot_li_pairing_depth(&self) -> usize {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_pairing_depth
            .get()
    }

    pub(crate) fn set_wikidot_li_pairing_depth(&self, depth: usize) {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_pairing_depth
            .set(depth);
    }

    pub(crate) fn set_wikidot_li_stream(
        &self,
        heads: Vec<WikidotLiHead>,
        closes: Vec<WikidotLiClose>,
    ) {
        let mut cache = self.shared.store.cursor.borrow_mut();
        let mut boundaries: Vec<usize> =
            cache.wikidot_li_paired_heads.iter().copied().collect();
        for close in &closes {
            let Some(pair) = close.paired else {
                continue;
            };
            let pair_depth = heads
                .iter()
                .find(|head| head.pos == pair)
                .map(|head| head.depth);
            if pair_depth.is_some_and(|depth| depth >= close.depth) {
                boundaries.push(close.pos);
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        cache.wikidot_li_body_boundaries = boundaries;
        cache.wikidot_li_heads = heads;
        cache.wikidot_li_closes = closes;
    }

    pub(crate) fn wikidot_head_on_table_row_line(&self, head_byte: usize) -> bool {
        if !self.settings().layout.legacy() {
            return false;
        }
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_line_runs
            .on_table_row_line(head_byte)
    }

    pub(crate) fn wikidot_byte_on_list_item_line(&self, byte: usize) -> bool {
        if !self.settings().layout.legacy() {
            return false;
        }
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_line_runs
            .on_list_item_line(byte)
    }

    pub(crate) fn wikidot_cell_closer_reaches_row(&self, from: usize) -> Option<bool> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_cell_closer_reaches_row
            .borrow()
            .get(&from)
            .copied()
    }

    pub(crate) fn cache_wikidot_cell_closer_reaches_row(
        &self,
        from: usize,
        reaches: bool,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_cell_closer_reaches_row
            .borrow_mut()
            .insert(from, reaches);
    }

    pub(crate) fn wikidot_cell_row_scan(
        &self,
        key: WikidotCellRowScanKey,
    ) -> Option<bool> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_cell_row_scan
            .borrow()
            .get(&key)
            .copied()
    }

    pub(crate) fn cache_wikidot_cell_row_scan_states(
        &self,
        keys: &[WikidotCellRowScanKey],
        reaches: bool,
    ) {
        let cache = self.shared.store.memos.borrow_mut();
        let mut memo = cache.wikidot_cell_row_scan.borrow_mut();
        for key in keys {
            memo.insert(*key, reaches);
        }
    }

    pub(crate) fn wikidot_table_scan_index(&self) -> Rc<WikidotTableScanIndex> {
        {
            let cache = self.shared.store.memos.borrow();
            if let Some(index) = &cache.wikidot_table_scan_index {
                return Rc::clone(index);
            }
        }
        let lowered = self.full_text_lowered();
        let index = Rc::new(WikidotTableScanIndex::new(&lowered));
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_table_scan_index = Some(Rc::clone(&index));
        index
    }

    pub(crate) fn wikidot_table_region_end(
        &self,
        key: WikidotTableRegionScanKey,
    ) -> Option<usize> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_table_region_end_memo
            .borrow()
            .get(&key)
            .copied()
    }

    pub(crate) fn cache_wikidot_table_region_end_states(
        &self,
        keys: &[WikidotTableRegionScanKey],
        end: usize,
    ) {
        let cache = self.shared.store.memos.borrow_mut();
        let mut memo = cache.wikidot_table_region_end_memo.borrow_mut();
        for key in keys {
            memo.insert(*key, end);
        }
    }

    pub(crate) fn wikidot_list_line_table_closer_is_item_text(
        &self,
        byte: usize,
    ) -> bool {
        if !self.wikidot_byte_on_list_item_line(byte) {
            return false;
        }
        let source = self.full_text().inner();
        let line_start = source[..byte]
            .rfind(['\n', '\r'])
            .map(|index| index + 1)
            .unwrap_or(0);
        let line = &source[line_start..byte];
        if last_ignore_ascii_case(line, "[[table").is_some()
            && let Some(row_end) =
                last_ignore_ascii_case(line, "[[/row]]").map(|at| at + "[[/row]]".len())
            && line[row_end..].chars().all(char::is_whitespace)
        {
            return false;
        }
        let cell_end = ["[[/cell]]", "[[/hcell]]"]
            .into_iter()
            .filter_map(|needle| {
                last_ignore_ascii_case(line, needle).map(|at| at + needle.len())
            })
            .max();
        !matches!(cell_end, Some(after) if line[after..].chars().all(char::is_whitespace))
    }

    pub(crate) fn wikidot_byte_in_quote_run(&self, byte: usize) -> bool {
        if !self.settings().layout.legacy() {
            return false;
        }
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_line_runs
            .quote_run_id(byte)
            .is_some()
    }

    pub(crate) fn clear_wikidot_table_cut_boundary(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_table_cut_boundary
            .set(false);
    }

    pub(crate) fn set_wikidot_table_cut_boundary(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_table_cut_boundary
            .set(true);
    }

    pub(crate) fn take_wikidot_table_cut_boundary(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_table_cut_boundary
            .take()
    }

    pub(crate) fn replace_wikidot_quote_boundary_body_mode(
        &self,
        next: QuoteBoundaryBodyMode,
    ) -> QuoteBoundaryBodyMode {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .body_mode
            .replace(next)
    }

    pub(crate) fn restore_wikidot_quote_boundary_body_mode(
        &self,
        previous: QuoteBoundaryBodyMode,
    ) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .body_mode
            .set(previous);
    }

    pub(crate) fn clear_wikidot_quote_boundary_list_close(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .list_close
            .set(false);
    }

    pub(crate) fn set_wikidot_quote_boundary_list_close(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .list_close
            .set(true);
    }

    pub(crate) fn take_wikidot_quote_boundary_list_close(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .list_close
            .take()
    }

    pub(crate) fn clear_wikidot_quote_shallower_close_depth(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .shallower_close_depth
            .set(None);
    }

    pub(crate) fn set_wikidot_quote_shallower_close_depth(&self, depth: usize) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .shallower_close_depth
            .set(Some(depth));
    }

    pub(crate) fn take_wikidot_quote_shallower_close_depth(&self) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .shallower_close_depth
            .take()
    }

    pub(crate) fn wikidot_quote_boundary_shallower_li(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .body_mode
            .get()
            .shallower_li
    }

    pub(crate) fn set_wikidot_quote_boundary_li_auto_close(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .li_auto_close
            .set(true);
    }

    pub(crate) fn take_wikidot_quote_boundary_li_auto_close(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .li_auto_close
            .take()
    }

    pub(crate) fn set_wikidot_pending_paired_list_close(&self) {
        let cache = self.shared.store.cursor.borrow();
        cache
            .quote_boundary_list
            .pending_paired_list_close
            .set(true);
        cache
            .quote_boundary_list
            .pending_paired_list_close_quoted_follower
            .set(false);
    }

    pub(crate) fn set_wikidot_pending_paired_list_close_quoted_follower(&self) {
        let cache = self.shared.store.cursor.borrow();
        cache
            .quote_boundary_list
            .pending_paired_list_close
            .set(true);
        cache
            .quote_boundary_list
            .pending_paired_list_close_quoted_follower
            .set(true);
    }

    pub(crate) fn take_wikidot_pending_paired_list_close(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let _ = cache
            .quote_boundary_list
            .pending_paired_list_close_quoted_follower
            .take();
        cache.quote_boundary_list.pending_paired_list_close.take()
    }

    pub(crate) fn take_wikidot_pending_paired_list_close_quoted_follower(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .pending_paired_list_close_quoted_follower
            .take()
    }

    pub(crate) fn wikidot_pending_paired_list_close(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .pending_paired_list_close
            .get()
    }

    pub(crate) fn wikidot_quote_boundary_shallower_text(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .body_mode
            .get()
            .shallower_text
    }

    pub(crate) fn set_wikidot_quote_boundary_unquoted_close_text(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .unquoted_close_text
            .set(true);
    }

    pub(crate) fn take_wikidot_quote_boundary_unquoted_close_text(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .unquoted_close_text
            .take()
    }

    pub(crate) fn set_wikidot_quote_boundary_li_closed(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .li_closed
            .set(true);
    }

    pub(crate) fn take_wikidot_quote_boundary_li_closed(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .li_closed
            .take()
    }

    pub(crate) fn set_wikidot_quote_boundary_quoted_li_close(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .quoted_li_close
            .set(true);
    }

    pub(crate) fn take_wikidot_quote_boundary_quoted_li_close(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .quoted_li_close
            .take()
    }

    pub(crate) fn peek_wikidot_quote_boundary_quoted_li_close(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .quoted_li_close
            .get()
    }

    pub(crate) fn set_wikidot_quote_boundary_blank_in_li_body(&self, quoted_close: bool) {
        let cache = self.shared.store.cursor.borrow();
        let mut mode = cache.quote_boundary_list.body_mode.get();
        mode.blank_in_li_body = true;
        mode.blank_in_li_body_quoted_close = quoted_close;
        cache.quote_boundary_list.body_mode.set(mode);
    }

    pub(crate) fn wikidot_quote_boundary_blank_in_li_body(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .body_mode
            .get()
            .blank_in_li_body
    }

    pub(crate) fn wikidot_quote_boundary_blank_in_li_body_quoted_close(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .body_mode
            .get()
            .blank_in_li_body_quoted_close
    }

    pub(crate) fn set_wikidot_li_close_remnant_quotes(&self, quotes: u8) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .li_close_remnant_quotes
            .set(quotes);
    }

    pub(crate) fn take_wikidot_li_close_remnant_quotes(&self) -> u8 {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .li_close_remnant_quotes
            .take()
    }

    pub(crate) fn set_wikidot_merge_follow(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .merge_follow
            .set(true);
    }

    pub(crate) fn wikidot_merge_follow(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .merge_follow
            .get()
    }

    pub(crate) fn clear_wikidot_merge_follow(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .merge_follow
            .set(false);
    }

    pub(crate) fn wikidot_quote_boundary_evaporation(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .body_mode
            .get()
            .evaporation
    }

    /// Arm the depth-0 evaporation aftermath (`1` = UL break, `2` = OL
    /// shell). Set only at the evaporation soft-end when the paired
    /// close ahead is at depth 0.
    /// BRIEF-NI91 extends the encoding with headless values (`3` = UL
    /// with hoisted text, `4` = OL with hoisted text, `5` = UL empty,
    /// `6` = OL empty). The divert consumes the close silently whenever
    pub(crate) fn set_wikidot_pending_unquoted_evaporation_close(
        &self,
        aftermath: Option<UnquotedCloseAftermath>,
    ) {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .pending_unquoted_evaporation_close
            .set(aftermath);
    }

    pub(crate) fn wikidot_pending_unquoted_evaporation_close(
        &self,
    ) -> Option<UnquotedCloseAftermath> {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .pending_unquoted_evaporation_close
            .get()
    }

    pub(crate) fn take_wikidot_pending_unquoted_evaporation_close(
        &self,
    ) -> Option<UnquotedCloseAftermath> {
        self.shared
            .store
            .cursor
            .borrow()
            .quote_boundary_list
            .pending_unquoted_evaporation_close
            .take()
    }

    /// Whether a scanned note pair encloses `byte` (BRIEF-NN84): a bold
    /// pair that starts inside a note body, on either note parsing path
    /// (the `in_note` flag only covers the recursive path).
    pub(crate) fn wikidot_note_pair_encloses(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .heads_between(0, byte)
            .any(|pair| {
                pair.kind == block_pairs::WikidotBlockKind::Note
                    && pair.closer_byte > byte
            })
    }

    pub(crate) fn wikidot_container_pair_encloses(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_block_pairs
            .heads_between(0, byte)
            .any(|pair| {
                matches!(
                    pair.kind,
                    block_pairs::WikidotBlockKind::Div
                        | block_pairs::WikidotBlockKind::Note
                        | block_pairs::WikidotBlockKind::Collapsible
                ) && pair.closer_byte > byte
            })
    }

    pub(crate) fn wikidot_flat_close_splits_quote_run(&self, head_byte: usize) -> bool {
        if !self.settings().layout.legacy() {
            return false;
        }
        let cache = self.shared.store.memos.borrow();
        let runs = &cache.wikidot_line_runs;
        runs.quote_run_id(head_byte).is_none()
            && !runs.on_list_item_line(head_byte)
            && !runs.on_table_row_line(head_byte)
    }

    pub(crate) fn wikidot_li_items_at_depth(
        &self,
        depth: usize,
    ) -> (Vec<usize>, Vec<usize>) {
        let cache = self.shared.store.cursor.borrow();
        let heads: Vec<usize> = cache
            .wikidot_li_heads
            .iter()
            .filter(|head| {
                head.depth == depth && cache.wikidot_li_paired_heads.contains(&head.pos)
            })
            .map(|head| head.pos)
            .collect();
        let closes: Vec<usize> = cache
            .wikidot_li_closes
            .iter()
            .filter(|close| close.depth == depth && close.paired.is_some())
            .map(|close| close.pos)
            .collect();
        (heads, closes)
    }

    pub(crate) fn wikidot_li_cross_head_in_region(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| byte > scan.region_start && byte < scan.region_end)
    }

    fn wikidot_li_cross_scan_owns_heading_pair(
        &self,
        pair: &block_pairs::WikidotBlockPair,
    ) -> bool {
        let memos = self.shared.store.memos.borrow();
        memos
            .wikidot_block_pairs
            .is_flat_for_heading_body(pair.head_byte)
            && memos.wikidot_li_cross_scan.as_ref().is_some_and(|scan| {
                pair.head_byte > scan.region_start
                    && scan.divcoll_pairs.contains_key(&pair.closer_byte)
            })
    }

    pub(crate) fn wikidot_li_cross_pair_crossed(&self, closer_byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| {
                scan.divcoll_pairs
                    .get(&closer_byte)
                    .is_some_and(|(_, crossed)| *crossed)
            })
    }

    pub(crate) fn wikidot_pair_closer_on_heading_line(
        &self,
        pair: &block_pairs::WikidotBlockPair,
    ) -> bool {
        self.wikidot_byte_on_heading_line(pair.closer_byte)
    }

    pub(crate) fn wikidot_pair_goes_flat(
        &self,
        pair: &block_pairs::WikidotBlockPair,
    ) -> bool {
        if !pair.kind.emits_flat() || self.wikidot_li_cross_scan_owns_heading_pair(pair) {
            return false;
        }
        // L85: pairs crossed through explicit-list structure nest under the
        // cross scan; they are never flat (l-ul-li-*). d4-46 (b): note pairs
        // pair first-fit and the outer head may already be a flat shell, so a
        // crossed note close still emits after the item terminates at it.
        // d446-neighbors: a scan-flat div/collapsible head already emitted a
        // shell at head time (before the cross scan ran), so its crossed close
        // must still emit as a flat close instead of literalizing.
        if pair.kind != block_pairs::WikidotBlockKind::Note
            && !pair.flat
            && self.wikidot_li_cross_pair_crossed(pair.closer_byte)
        {
            return false;
        }
        // L85: a head inside the scanned list region whose closer falls past
        // the region end terminates at `[[/ul]]` instead (closeout).
        if self.wikidot_li_cross_head_in_region(pair.head_byte)
            && !self.wikidot_li_cross_head_in_region(pair.closer_byte)
            && pair.closer_byte > pair.head_byte
        {
            return false;
        }
        if pair.flat {
            return true;
        }
        if !self.settings().layout.legacy() {
            return false;
        }
        {
            let memos = self.shared.store.memos.borrow();
            let runs = &memos.wikidot_line_runs;
            if runs.on_list_item_line(pair.head_byte) {
                return true;
            }
            let head_run = runs.quote_run_id(pair.head_byte);
            let closer_run = runs.quote_run_id(pair.closer_byte);
            if head_run.is_some() && closer_run.is_none() {
                return true;
            }
            if head_run.is_none() && closer_run.is_some() {
                let source = self.full_text().inner();
                if wikidot_quoted_own_line_prefix(source, pair.closer_byte)
                    || !wikidot_closer_ends_line(source, pair.closer_byte)
                {
                    return true;
                }
            }
            if runs.on_table_row_line(pair.head_byte) {
                let line = runs.line_of(pair.head_byte);
                let line_start = runs.line_start(line);
                if !memos
                    .wikidot_block_pairs
                    .has_closer_byte_in_range(line_start, pair.head_byte)
                {
                    return true;
                }
            }
        }
        if pair.kind == block_pairs::WikidotBlockKind::Note
            && self
                .shared
                .store
                .memos
                .borrow()
                .wikidot_li_cross_scan
                .as_ref()
                .and_then(|scan| scan.divcoll_pairs.get(&pair.closer_byte))
                .is_some_and(|(_, crossed)| !crossed)
        {
            return false;
        }
        let cursor = self.shared.store.cursor.borrow();
        let boundaries = &cursor.wikidot_li_body_boundaries;
        let (lo, hi) = if pair.head_byte < pair.closer_byte {
            (pair.head_byte, pair.closer_byte)
        } else {
            (pair.closer_byte, pair.head_byte)
        };
        let index = boundaries.partition_point(|pos| *pos <= lo);
        boundaries.get(index).is_some_and(|pos| *pos < hi)
    }

    pub(crate) fn wikidot_li_paired_close_between(
        &self,
        lower: usize,
        upper: usize,
    ) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let start = cache
            .wikidot_li_closes
            .partition_point(|close| close.pos <= lower);
        cache.wikidot_li_closes[start..]
            .iter()
            .take_while(|close| close.pos < upper)
            .any(|close| close.paired.is_some())
    }

    pub(crate) fn wikidot_li_close_record(
        &self,
        position: usize,
    ) -> Option<WikidotLiClose> {
        let cache = self.shared.store.cursor.borrow();
        cache
            .wikidot_li_closes
            .binary_search_by_key(&position, |close| close.pos)
            .ok()
            .map(|index| cache.wikidot_li_closes[index])
    }

    /// The first own-line `[[/li]]` closer at or after `from_byte`,
    /// answered from a per-parse line table built on first use. List
    /// gates ask this once per list head inside an li body, always with
    /// the same enclosing li head, so the per-call line scan it replaces
    /// made li bodies with many list heads quadratic.
    pub(crate) fn wikidot_own_line_li_close_after(
        &self,
        from_byte: usize,
    ) -> Option<usize> {
        let mut memos = self.shared.store.memos.borrow_mut();
        if memos.wikidot_own_line_li_close_table.is_none() {
            memos.wikidot_own_line_li_close_table = Some(
                crate::parsing::rule::impls::line_owner::own_line_li_close_table(
                    self.full_text.inner(),
                ),
            );
        }
        let table = memos.wikidot_own_line_li_close_table.as_ref().unwrap();
        crate::parsing::rule::impls::line_owner::own_line_li_close_after_in_table(
            table,
            self.full_text.inner(),
            from_byte,
        )
    }

    /// The li body end the list gates use for the enclosing li head:
    /// its own-line closer when it has one, else the paired close from
    /// the li stream. Memoized per head; the value is fixed for the
    /// whole parse.
    pub(crate) fn wikidot_li_gate_body_end(&self, head: usize) -> Option<usize> {
        if let Some(result) = self
            .shared
            .store
            .memos
            .borrow()
            .wikidot_li_gate_body_ends
            .get(&head)
        {
            return *result;
        }
        let result = self
            .wikidot_own_line_li_close_after(head)
            .or_else(|| self.wikidot_li_body_end_by_head(head));
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_li_gate_body_ends
            .insert(head, result);
        result
    }

    /// Whether a deep marker line appears in
    /// `full_text()[from_byte..to_byte]`, answered from a per-parse
    /// deep-marker line table built on first use (plus a direct check
    /// of the segment `to_byte` cuts short). Same contract as
    /// `line_owner::body_has_deep_marker`.
    pub(crate) fn wikidot_body_has_deep_marker(
        &self,
        from_byte: usize,
        to_byte: usize,
    ) -> bool {
        let mut memos = self.shared.store.memos.borrow_mut();
        if memos.wikidot_deep_marker_line_table.is_none() {
            memos.wikidot_deep_marker_line_table = Some(
                crate::parsing::rule::impls::line_owner::deep_marker_line_table(
                    self.full_text.inner(),
                ),
            );
        }
        let table = memos.wikidot_deep_marker_line_table.as_ref().unwrap();
        crate::parsing::rule::impls::line_owner::body_has_deep_marker_in_table(
            table,
            self.full_text.inner(),
            from_byte,
            to_byte,
        )
    }

    pub(crate) fn wikidot_li_body_end_by_head(&self, li_head: usize) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_closes
            .iter()
            .find(|close| close.paired == Some(li_head))
            .map(|close| close.pos)
    }

    pub(crate) fn wikidot_li_head_depth(&self, position: usize) -> Option<usize> {
        let cache = self.shared.store.cursor.borrow();
        cache
            .wikidot_li_heads
            .binary_search_by_key(&position, |head| head.pos)
            .ok()
            .map(|index| cache.wikidot_li_heads[index].depth)
    }

    pub(crate) fn wikidot_li_last_paired_close(&self) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_closes
            .iter()
            .rev()
            .find_map(|close| close.paired.map(|_| close.pos))
    }

    pub(crate) fn wikidot_li_head_between(
        &self,
        lower: usize,
        upper: usize,
        depth: usize,
    ) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let start = cache
            .wikidot_li_heads
            .partition_point(|head| head.pos <= lower);
        cache.wikidot_li_heads[start..]
            .iter()
            .take_while(|head| head.pos < upper)
            .any(|head| head.depth == depth)
    }

    pub(crate) fn wikidot_li_paired_head_after(
        &self,
        position: usize,
        depth: usize,
    ) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let start = cache
            .wikidot_li_heads
            .partition_point(|head| head.pos <= position);
        cache.wikidot_li_heads[start..].iter().any(|head| {
            head.depth == depth && cache.wikidot_li_paired_heads.contains(&head.pos)
        })
    }

    pub(crate) fn push_wikidot_li_collect(&self, head: Option<usize>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_li_collect_stack
            .push(head);
    }

    pub(crate) fn pop_wikidot_li_collect(&self) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_li_collect_stack
            .pop();
    }

    pub(crate) fn wikidot_li_collect_inside_item(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_collect_stack
            .iter()
            .any(|head| head.is_some())
    }

    pub(crate) fn wikidot_li_collect_top(&self) -> Option<Option<usize>> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_collect_stack
            .last()
            .copied()
    }

    pub(crate) fn note_wikidot_li_swallowed_block(&self, head_byte: usize) {
        let cache = self.shared.store.cursor.borrow();
        if cache.wikidot_li_swallowed_block.get().is_none() {
            cache.wikidot_li_swallowed_block.set(Some(head_byte));
        }
    }

    pub(crate) fn take_wikidot_li_swallowed_block_at(
        &self,
        start: usize,
        end: usize,
    ) -> bool {
        let cache = self.shared.store.cursor.borrow();
        match cache.wikidot_li_swallowed_block.get() {
            Some(pos) if pos >= start && pos < end => {
                cache.wikidot_li_swallowed_block.set(None);
                true
            }
            _ => false,
        }
    }

    /// NL81 (E): record a shadowed bare div region in an li body.
    pub(crate) fn note_wikidot_li_shadowed_div_region(&self, head_byte: usize) {
        let cache = self.shared.store.cursor.borrow();
        if cache.wikidot_li_shadowed_div_region.get().is_none() {
            cache.wikidot_li_shadowed_div_region.set(Some(head_byte));
        }
    }

    /// NL81 (E): take a shadowed bare div region whose head falls in range.
    pub(crate) fn take_wikidot_li_shadowed_div_region_at(
        &self,
        start: usize,
        end: usize,
    ) -> bool {
        let cache = self.shared.store.cursor.borrow();
        match cache.wikidot_li_shadowed_div_region.get() {
            Some(pos) if pos >= start && pos < end => {
                cache.wikidot_li_shadowed_div_region.set(None);
                true
            }
            _ => false,
        }
    }

    /// Item 65(c): record an unowned lost-owner list formation that
    /// dissolved inside an explicit `[[li]]` body.
    pub(crate) fn note_wikidot_li_unowned_dissolve(&self, head_byte: usize) {
        let cache = self.shared.store.cursor.borrow();
        if cache.wikidot_li_unowned_dissolve.get().is_none() {
            cache.wikidot_li_unowned_dissolve.set(Some(head_byte));
        }
    }

    pub(crate) fn take_wikidot_li_unowned_dissolve_at(
        &self,
        start: usize,
        end: usize,
    ) -> bool {
        let cache = self.shared.store.cursor.borrow();
        match cache.wikidot_li_unowned_dissolve.get() {
            Some(pos) if pos >= start && pos < end => {
                cache.wikidot_li_unowned_dissolve.set(None);
                true
            }
            _ => false,
        }
    }

    /// Item 88: cross-type list close acceptance for an unowned-dissolve
    /// candidate probe (live any-list-close behavior).
    pub(crate) fn wikidot_li_cross_list_close(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_cross_list_close
            .get()
    }

    pub(crate) fn set_wikidot_li_cross_list_close(&self, value: bool) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let prev = cache.wikidot_li_cross_list_close.get();
        cache.wikidot_li_cross_list_close.set(value);
        prev
    }

    pub(crate) fn wikidot_li_collect_head(&self) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_li_collect_stack
            .iter()
            .rev()
            .find_map(|head| *head)
    }

    pub(crate) fn fused_name_residual(&self) -> Option<usize> {
        self.shared.store.cursor.borrow().fused_name_residual.get()
    }

    pub(crate) fn note_fused_name_residual(&self, position: usize) {
        self.shared
            .store
            .cursor
            .borrow()
            .fused_name_residual
            .set(Some(position));
    }

    pub(crate) fn clear_fused_name_residual(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .fused_name_residual
            .set(None);
    }

    pub(crate) fn head_had_segment(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .head_had_segment
            .get()
    }

    pub(crate) fn set_head_had_segment(&self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .head_had_segment
            .set(value);
    }

    #[inline]
    pub(crate) fn wikidot_preserve_empty_lists(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_preserve_empty_lists
            .get()
    }

    #[inline]
    pub(crate) fn set_wikidot_preserve_empty_lists(&self, value: bool) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_preserve_empty_lists
            .replace(value)
    }

    #[inline]
    pub(crate) fn wikidot_format_collection_body(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_format_collection_body
            .get()
    }

    #[inline]
    pub(crate) fn set_wikidot_format_collection_body(&self, value: bool) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_format_collection_body
            .replace(value)
    }

    #[inline]
    pub(crate) fn gate_items_allowed(&self) -> bool {
        self.shared.store.cursor.borrow().gate_items_allowed.get()
    }

    #[inline]
    pub(crate) fn set_gate_items_allowed(&self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .gate_items_allowed
            .set(value);
    }

    #[inline]
    pub(crate) fn title_footnote_fused_end(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .title_footnote_fused_end
            .get()
    }

    #[inline]
    pub(crate) fn set_title_footnote_fused_end(&self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .title_footnote_fused_end
            .set(value);
    }

    pub(crate) fn record_degraded_title(&self, position: usize) {
        let mut cache = self.shared.store.cursor.borrow_mut();
        if !cache.degraded_title_records.contains(&position) {
            cache.degraded_title_records.push(position);
        }
    }

    pub(crate) fn degraded_title_record_count(&self) -> usize {
        self.shared
            .store
            .cursor
            .borrow()
            .degraded_title_records
            .len()
    }

    pub(crate) fn truncate_degraded_title_records(&self, len: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .degraded_title_records
            .truncate(len);
    }

    #[inline]
    pub(crate) fn wikidot_footnote_zone_until(&self) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_footnote_zone_until
            .get()
    }

    #[inline]
    pub(crate) fn set_wikidot_footnote_zone_until(&self, value: Option<usize>) {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_footnote_zone_until
            .set(value);
    }

    pub(crate) fn wikidot_footnote_zone_blocks(&self, offset: usize) -> bool {
        self.settings().layout.legacy()
            && self.in_footnote()
            && matches!(
                self.wikidot_footnote_zone_until(),
                Some(until) if offset < until
            )
    }

    #[inline]
    pub(crate) fn push_inline_container_body(&self, name: &'static str) -> usize {
        let mut cache = self.shared.store.cursor.borrow_mut();
        let len = cache.inline_container_body_names.len();
        cache.inline_container_body_names.push(name);
        len
    }

    #[inline]
    pub(crate) fn restore_inline_container_body(&self, len: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .inline_container_body_names
            .truncate(len);
    }

    #[inline]
    pub(crate) fn inline_container_body_depth(&self, name: &'static str) -> usize {
        self.shared
            .store
            .cursor
            .borrow()
            .inline_container_body_names
            .iter()
            .filter(|&&recorded| recorded == name)
            .count()
    }

    pub(crate) fn block_head_name_here(&self) -> Option<String> {
        if self.current.token != Token::LeftBlock {
            return None;
        }
        let remaining = self.remaining();
        let mut scan = 0;
        if remaining
            .first()
            .is_some_and(|token| token.token == Token::Whitespace)
        {
            scan = 1;
        }
        let mut name = String::new();
        loop {
            let token = remaining.get(scan)?;
            match token.token {
                Token::Whitespace | Token::RightBlock => break,
                Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockEnd => return None,
                _ => name.push_str(self.token_slice(token)),
            }
            scan += 1;
        }
        if name.is_empty() {
            return None;
        }
        Some(name.strip_suffix('_').unwrap_or(&name).to_ascii_lowercase())
    }

    pub(crate) fn take_block_head_text(
        &mut self,
    ) -> Result<Option<Element<'t>>, ParseError> {
        if self.current.token != Token::LeftBlock {
            return Ok(None);
        }
        let remaining = self.remaining();
        let mut scan = 1;
        let head_end = loop {
            let Some(token) = remaining.get(scan - 1) else {
                return Ok(None);
            };
            match token.token {
                Token::RightBlock => break token.span_end(),
                Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockEnd => return Ok(None),
                _ => {}
            }
            scan += 1;
        };
        let text = &self.full_text().inner()[self.current.span_start()..head_end];
        for _ in 0..=scan {
            self.step()?;
        }
        Ok(Some(Element::Text(Cow::Borrowed(text))))
    }

    #[inline]
    pub(crate) fn in_quote_body(&self) -> bool {
        self.quote_body_cursor.is_some()
    }

    pub(crate) fn quote_body_owns_current_line(&self) -> bool {
        self.quote_body_cursor.is_some_and(|cursor| {
            let source = self.full_text.inner();
            let before = &source[..self.current().span_start().min(source.len())];
            let line = before.rsplit('\n').next().unwrap_or(before);
            line.bytes().take_while(|byte| *byte == b'>').count() == cursor.required_depth
        })
    }

    #[inline]
    pub fn page_info(&self) -> &PageInfo<'t> {
        self.page_info
    }

    #[inline]
    pub fn settings(&self) -> &WikitextSettings {
        self.settings
    }

    pub(crate) fn user_info(&self) -> &'r dyn UserInfoResolver {
        self.user_info.get()
    }

    #[inline]
    pub fn full_text(&self) -> FullText<'t> {
        self.full_text
    }

    pub(crate) fn runtime_text_ranges(&self, range: Range<usize>) -> Vec<Range<usize>> {
        let start = self
            .tokens
            .partition_point(|token| token.span_end() <= range.start);
        let mut ranges = Vec::new();
        for token in &self.tokens[start..] {
            if token.span_start() >= range.end {
                break;
            }
            crate::work::record_work(1);
            if token.token == Token::RuntimeText {
                ranges.push(
                    token.span_start().max(range.start)..token.span_end().min(range.end),
                );
            }
        }
        ranges
    }

    #[inline]
    pub(crate) fn token_slice(&self, token: &ExtractedToken) -> &'t str {
        token.slice_in(self.full_text.inner())
    }

    #[inline]
    pub(crate) fn current_slice(&self) -> &'t str {
        self.token_slice(self.current)
    }

    pub(crate) fn wikidot_size_opener_scan(
        &self,
        opener_start: usize,
    ) -> WikidotSizeOpenerScan {
        let mut cache = self.shared.store.memos.borrow_mut();
        cache
            .wikidot_size_scan
            .get_or_insert_with(|| WikidotSizeScan::compute(self.full_text.inner()))
            .opener(opener_start)
    }

    #[inline]
    pub(crate) fn current_generated(&self) -> Option<&GeneratedInput> {
        match self.current.token {
            Token::GeneratedPageLink | Token::GeneratedTagLinks => self
                .delayed_markers
                .get(&self.current.span_start())
                .and_then(DelayedMarker::generated),
            _ => None,
        }
    }

    pub(crate) fn current_host_fragment(
        &self,
    ) -> Option<crate::tree::HostFragment<'static>> {
        match self.current.token {
            Token::RuntimeText => self
                .delayed_markers
                .get(&self.current.span_start())
                .and_then(DelayedMarker::host_fragment)
                .cloned(),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn generated_for(
        &self,
        token: &ExtractedToken,
    ) -> Option<&GeneratedInput> {
        match token.token {
            Token::GeneratedPageLink | Token::GeneratedTagLinks => self
                .delayed_markers
                .get(&token.span_start())
                .and_then(DelayedMarker::generated),
            _ => None,
        }
    }

    pub(crate) fn generated_until_right_block(&self) -> Vec<GeneratedInput> {
        std::iter::once(self.current())
            .chain(self.remaining())
            .take_while(|token| {
                !matches!(
                    token.token,
                    Token::RightBlock
                        | Token::LineBreak
                        | Token::ParagraphBreak
                        | Token::InputEnd
                )
            })
            .filter_map(|token| self.generated_for(token).cloned())
            .collect()
    }

    pub(crate) fn has_generated_in_range(&self, range: Range<usize>) -> bool {
        self.delayed_markers
            .range(range)
            .any(|(_, marker)| marker.generated().is_some())
    }

    pub(crate) fn generated_overlaps(&self, range: Range<usize>) -> bool {
        self.delayed_markers
            .range(..range.end)
            .rev()
            .find_map(|(_, marker)| marker.generated())
            .is_some_and(|generated| generated.source_range.end > range.start)
    }

    pub(crate) fn generated_in_range(&self, range: Range<usize>) -> Vec<GeneratedInput> {
        self.delayed_markers
            .range(range)
            .filter_map(|(_, marker)| marker.generated().cloned())
            .collect()
    }

    pub(crate) fn has_runtime_literal_in_range(&self, range: Range<usize>) -> bool {
        self.delayed_markers
            .range(range.start..range.end)
            .any(|(_, marker)| marker.runtime_literal().is_some())
            || self
                .delayed_markers
                .range(..range.start)
                .next_back()
                .and_then(|(_, marker)| marker.runtime_literal())
                .is_some_and(|literal| literal.end > range.start)
    }

    pub(crate) fn has_runtime_scalar_in_range(&self, range: Range<usize>) -> bool {
        self.delayed_markers
            .range(range.start..range.end)
            .any(|(_, marker)| marker.runtime_scalar().is_some())
            || self
                .delayed_markers
                .range(..range.start)
                .next_back()
                .and_then(|(_, marker)| marker.runtime_scalar())
                .is_some_and(|scalar| scalar.end > range.start)
    }

    #[inline]
    pub fn rule(&self) -> Rule {
        self.rule
    }

    #[inline]
    pub fn accepts_partial(&self) -> AcceptsPartial {
        self.accepts_partial
    }

    #[inline]
    pub(crate) fn accepts_partial_here(&self, value: AcceptsPartial) -> bool {
        self.accepts_partial == value
            && self.accepts_partial_depth != 0
            && usize::from(self.accepts_partial_depth) == self.depth
    }

    /// Whether the current rule runs inside a block nested in the partial's
    /// body, rather than directly in that body.
    #[inline]
    pub(crate) fn in_block_within_partial(&self) -> bool {
        self.accepts_partial_depth != 0
            && self.depth > usize::from(self.accepts_partial_depth) + 1
    }

    #[inline]
    pub fn in_note(&self) -> bool {
        self.boundary.in_note
    }

    #[inline]
    pub fn set_note_flag(&mut self, value: bool) {
        self.boundary.in_note = value;
    }

    #[inline]
    pub fn in_color(&self) -> bool {
        self.boundary.in_color
    }

    #[inline]
    pub fn set_color_flag(&mut self, value: bool) {
        self.boundary.in_color = value;
    }

    #[inline]
    pub fn in_footnote(&self) -> bool {
        self.boundary.in_footnote
    }

    #[inline]
    pub fn has_footnote_block(&self) -> bool {
        self.boundary.has_footnote_block
    }

    #[inline]
    pub fn start_of_line(&self) -> bool {
        self.boundary.start_of_line
    }

    pub(crate) fn source_line_start_at(&self, byte: usize) -> usize {
        let source = self.full_text.inner();
        let byte = byte.min(source.len());
        source[..byte].rfind('\n').map_or(0, |index| index + 1)
    }

    /// Whether the current token is the first non-blank content on its
    /// physical source line.
    ///
    /// `start_of_line` tracks only break tokens in the parser's stream, so a
    /// consumed construct (an elided comment, a kept `[[iftags]]` body) can
    /// hide a physical line start that live Wikidot still honors. Rules that
    /// re-detect line-leading syntax from inside a collect use this instead.
    pub(crate) fn current_at_source_line_start(&self) -> bool {
        let source = self.full_text.inner();
        let bytes = source.as_bytes();
        let mut pos = self.current.span_start();
        loop {
            match pos.checked_sub(1).map(|index| bytes[index]) {
                None => return true,
                Some(b' ' | b'\t') => pos -= 1,
                Some(b'\r' | b'\n') => return true,
                Some(_) => return false,
            }
        }
    }

    #[inline]
    pub fn in_native_blockquote_line(&self) -> bool {
        self.native_blockquote_depth != NATIVE_BLOCKQUOTE_DEPTH_NONE
    }

    #[inline]
    pub fn native_blockquote_depth(&self) -> Option<usize> {
        match self.native_blockquote_depth {
            NATIVE_BLOCKQUOTE_DEPTH_NONE => None,
            depth => Some(depth as usize),
        }
    }

    pub(crate) fn quote_body_line_is_empty_spaced(&self) -> bool {
        self.quote_body_empty_line_spaces() == Some(1)
    }

    pub(crate) fn quote_body_empty_line_spaces(&self) -> Option<usize> {
        if self.current.token != Token::LineBreak {
            return None;
        }
        let QuoteBodyLineState::PreparedContent { content_start } =
            self.quote_body_cursor?.line_state
        else {
            return None;
        };
        if content_start != self.current.span_start() {
            return None;
        }

        let source = self.full_text.inner();
        let before = &source[..content_start];
        let line = before.rsplit('\n').next().unwrap_or(before);
        Some(line.len() - line.trim_end_matches([' ', '\t']).len())
    }

    /// Indent of a quoted list-item line: the whitespace run after the
    /// quote markers minus the one separator space. `None` when the line
    /// containing `byte` is not a quoted list-item line. The quote-body
    /// preparation consumes the whole whitespace run, so this source scan
    /// is the only place the authored indent survives.
    pub(crate) fn wikidot_quoted_list_line_indent(&self, byte: usize) -> Option<usize> {
        let source = self.full_text.inner();
        let line_start = source[..byte.min(source.len())]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |index| line_start + index);
        let line = &source[line_start..line_end];
        let after_markers = line.trim_start_matches('>');
        if after_markers.len() == line.len() {
            return None;
        }
        let rest = after_markers.trim_start_matches([' ', '\t']);
        let whitespace = after_markers.len() - rest.len();
        if !wikidot_line_is_list_item(rest) {
            return None;
        }
        Some(whitespace.saturating_sub(1))
    }

    /// Whether the previous content lines before the line containing
    /// `byte` form a real list run: consecutive list-item lines reaching
    /// back to an unindented item, skipping bare quote lines (which
    /// vanish in live Wikidot). A spaced empty quote line is content for
    /// this purpose: it breaks list adjacency. An indented marker line
    /// after prose is literal text, so a run of indented markers with no
    /// unindented item behind them is not a list.
    pub(crate) fn wikidot_previous_content_line_is_list(&self, byte: usize) -> bool {
        let source = self.full_text.inner();
        let line_start = source[..byte.min(source.len())]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        // Bounded: a run longer than this is treated as a list run
        // rather than rescanning it for every following line.
        for line in source[..line_start].lines().rev().take(128) {
            let line = line.trim_end_matches('\r');
            if !line.is_empty() && line.bytes().all(|byte| byte == b'>') {
                continue;
            }
            let after_markers = line.trim_start_matches('>');
            let quoted = after_markers.len() != line.len();
            let rest = after_markers.trim_start_matches([' ', '\t']);
            if !wikidot_line_is_list_item(rest) {
                return false;
            }
            let whitespace = after_markers.len() - rest.len();
            let indent = if quoted {
                whitespace.saturating_sub(1)
            } else {
                whitespace
            };
            if indent == 0 {
                return true;
            }
        }
        // Either no previous content line, or the bounded scan ran out
        // inside a long indented run; the latter is treated as a list.
        source[..line_start].lines().rev().take(129).count() > 128
    }

    pub(crate) fn prepare_quote_body_line(
        &mut self,
    ) -> Result<QuoteBodyLineStatus, ParseError> {
        loop {
            if let Some(status) = self.prepare_quote_body_line_step()? {
                return Ok(status);
            }
        }
    }

    fn prepare_quote_body_line_step(
        &mut self,
    ) -> Result<Option<QuoteBodyLineStatus>, ParseError> {
        let Some(cursor) = self.quote_body_cursor else {
            return Ok(Some(QuoteBodyLineStatus::Inactive));
        };

        if self.current().token == Token::ParagraphBreak {
            return Ok(Some(QuoteBodyLineStatus::Boundary));
        }

        if !matches!(cursor.line_state, QuoteBodyLineState::NeedPrefix) {
            return Ok(Some(QuoteBodyLineStatus::Prepared));
        }

        let mut prepared = self.clone();
        let mut remaining_depth = cursor.required_depth;

        loop {
            if prepared.current().token != Token::Quote {
                return Ok(Some(QuoteBodyLineStatus::Boundary));
            }

            let physical_depth = prepared.current_slice().len();
            if physical_depth < remaining_depth {
                remaining_depth -= physical_depth;
                prepared.step()?;
                prepared.get_optional_space()?;
                prepared.mark_virtual_start_of_line();
                if prepared.current().token == Token::LeftBlockEnd {
                    prepared.set_wikidot_quote_shallower_close_depth(
                        cursor.required_depth - remaining_depth,
                    );
                    prepared.quote_body_cursor = Some(QuoteBodyCursor {
                        required_depth: cursor.required_depth,
                        line_state: QuoteBodyLineState::PreparedContent {
                            content_start: prepared.current().span_start(),
                        },
                        literal_residual_quotes: cursor.literal_residual_quotes,
                    });
                    self.update(&prepared);
                    return Ok(Some(QuoteBodyLineStatus::Prepared));
                }
            } else {
                prepared.mark_virtual_start_of_line();
                if physical_depth == remaining_depth {
                    prepared.step()?;
                    let spaced_after_marker =
                        prepared.current().token == Token::Whitespace;
                    prepared.get_optional_space()?;
                    if !spaced_after_marker
                        && prepared.current().token == Token::LineBreak
                    {
                        // A bare quote line carries no content and no
                        // paragraph break in live Wikidot: it vanishes,
                        // exactly as an empty unspaced quote row does at
                        // the quote's top level. Only a spaced empty line
                        // (`> `) breaks the paragraph.
                        prepared.step()?;
                        prepared.quote_body_cursor = Some(QuoteBodyCursor {
                            required_depth: cursor.required_depth,
                            line_state: QuoteBodyLineState::NeedPrefix,
                            literal_residual_quotes: cursor.literal_residual_quotes,
                        });
                        self.update(&prepared);
                        return Ok(None);
                    }
                    if !cursor.literal_residual_quotes
                        || prepared.current().token != Token::Quote
                    {
                        prepared.mark_virtual_start_of_line();
                    }
                    prepared.quote_body_cursor = Some(QuoteBodyCursor {
                        required_depth: cursor.required_depth,
                        line_state: QuoteBodyLineState::PreparedContent {
                            content_start: prepared.current().span_start(),
                        },
                        literal_residual_quotes: cursor.literal_residual_quotes,
                    });
                } else {
                    prepared.quote_body_cursor = Some(QuoteBodyCursor {
                        required_depth: cursor.required_depth,
                        line_state: QuoteBodyLineState::PreparedResidual {
                            token_start: prepared.current().span_start(),
                            stripped_depth: remaining_depth,
                        },
                        literal_residual_quotes: cursor.literal_residual_quotes,
                    });
                }
                self.update(&prepared);
                return Ok(Some(QuoteBodyLineStatus::Prepared));
            }
        }
    }

    pub(crate) fn native_blockquote_depths(
        &self,
        physical_depth: usize,
    ) -> (usize, usize) {
        if let Some(cursor) = self.quote_body_cursor {
            if let QuoteBodyLineState::PreparedResidual {
                token_start,
                stripped_depth,
            } = cursor.line_state
                && token_start == self.current().span_start()
            {
                return (
                    physical_depth - stripped_depth,
                    cursor.required_depth + physical_depth - stripped_depth,
                );
            }
            if matches!(
                cursor.line_state,
                QuoteBodyLineState::PreparedContent { .. }
            ) {
                return (physical_depth, cursor.required_depth + physical_depth);
            }
        }
        (
            physical_depth,
            self.native_blockquote_depth().unwrap_or(0) + physical_depth,
        )
    }

    pub(crate) fn install_quote_body_cursor(&mut self, required_depth: usize) {
        self.quote_body_cursor = Some(QuoteBodyCursor {
            required_depth,
            line_state: QuoteBodyLineState::NeedPrefix,
            literal_residual_quotes: false,
        });
    }

    pub(crate) fn mark_quote_body_prepared_at_current_line(&mut self) {
        let content_start = self.current().span_start();
        if let Some(cursor) = self.quote_body_cursor.as_mut()
            && matches!(cursor.line_state, QuoteBodyLineState::NeedPrefix)
        {
            cursor.line_state = QuoteBodyLineState::PreparedContent { content_start };
        }
    }

    pub(crate) fn hold_quote_body_through_parent_break(&mut self) {
        if let Some(cursor) = self.quote_body_cursor.as_mut() {
            cursor.line_state = QuoteBodyLineState::PreparedContent {
                content_start: usize::MAX,
            };
        }
    }

    pub(crate) fn install_quote_body_cursor_with_literal_residuals(
        &mut self,
        required_depth: usize,
    ) {
        self.quote_body_cursor = Some(QuoteBodyCursor {
            required_depth,
            line_state: QuoteBodyLineState::NeedPrefix,
            literal_residual_quotes: true,
        });
    }

    pub(crate) fn install_quote_body_cursor_at_current_line(
        &mut self,
        required_depth: usize,
    ) {
        self.quote_body_cursor = Some(QuoteBodyCursor {
            required_depth,
            line_state: QuoteBodyLineState::PreparedContent {
                content_start: self.current().span_start(),
            },
            literal_residual_quotes: false,
        });
    }

    pub(crate) fn install_quote_body_cursor_at_current_line_with_literal_residuals(
        &mut self,
        required_depth: usize,
    ) {
        self.quote_body_cursor = Some(QuoteBodyCursor {
            required_depth,
            line_state: QuoteBodyLineState::PreparedContent {
                content_start: self.current().span_start(),
            },
            literal_residual_quotes: true,
        });
    }

    pub(crate) fn quote_body_current_is_literal_residual(&self) -> bool {
        matches!(
            self.quote_body_cursor,
            Some(QuoteBodyCursor {
                line_state: QuoteBodyLineState::PreparedContent { content_start },
                literal_residual_quotes: true,
                ..
            }) if content_start == self.current().span_start()
                && self.current().token == Token::Quote
        )
    }

    pub(crate) fn quote_body_close_allowed_here(&self) -> bool {
        matches!(self.quote_body_cursor, Some(QuoteBodyCursor { line_state: QuoteBodyLineState::PreparedContent { content_start }, .. }) if content_start == self.current().span_start())
    }

    pub(crate) fn quote_body_close_follows_only_literal_quotes(&self) -> bool {
        let Some(QuoteBodyCursor {
            line_state: QuoteBodyLineState::PreparedContent { content_start },
            literal_residual_quotes: true,
            ..
        }) = self.quote_body_cursor
        else {
            return false;
        };
        if content_start >= self.current().span_start() {
            return false;
        }
        let prefix =
            &self.full_text().inner()[content_start..self.current().span_start()];
        prefix.contains('>')
            && prefix
                .chars()
                .all(|character| character == '>' || character.is_ascii_whitespace())
    }

    /// Whether the `[[/tabview]]` closer at `close_start` attaches to the
    /// body's last `[[/tab]]` closer: only whitespace, discarded vertical
    /// controls, and quote-row prefixes may sit between the two. Live keeps a
    /// non-attached view closer literal and the view keeps scanning for a
    /// later attached one (recovery), so the body walk must not end there
    /// (`tabview/tab-stray-fails`).
    pub(crate) fn wikidot_tabview_close_follows_tab_close(
        &self,
        close_start: usize,
    ) -> bool {
        let source = self.full_text().inner();
        let memos = self.shared.store.memos.borrow();
        let elisions = memos.wikidot_block_pairs.iftags_elisions();
        let mut end = close_start;
        loop {
            let trimmed = source[..end].trim_end_matches(|c: char| {
                c.is_ascii_whitespace() || c == '>' || c == '\u{000B}'
            });
            end = trimmed.len();
            if let Some(range) = elisions
                .iter()
                .find(|range| range.start < end && end <= range.end)
            {
                end = range.start;
                continue;
            }
            if trimmed
                .get(trimmed.len().saturating_sub(11)..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case("[[/iftags]]"))
            {
                end -= 11;
                continue;
            }
            if let Some(before_close) = trimmed.strip_suffix("]]")
                && let Some(open) = before_close.rfind("[[")
                && !before_close[open + 2..].contains("]]")
            {
                let inner = before_close[open + 2..].trim_start_matches([' ', '\t']);
                if inner
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("iftags"))
                    && inner
                        .as_bytes()
                        .get(6)
                        .is_none_or(|b| b.is_ascii_whitespace())
                {
                    end = open;
                    continue;
                }
            }
            break;
        }
        source[..end]
            .get(end.saturating_sub(8)..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case("[[/tab]]"))
    }

    pub(crate) fn quote_body_close_follows_tab_close(&self) -> bool {
        let Some(QuoteBodyCursor {
            line_state: QuoteBodyLineState::PreparedContent { content_start },
            ..
        }) = self.quote_body_cursor
        else {
            return false;
        };
        let here = self.current().span_start();
        if content_start >= here {
            return false;
        }
        let prefix = &self.full_text().inner()[content_start..here];
        let trimmed = prefix.trim_end_matches(|c: char| c.is_ascii_whitespace());
        trimmed
            .get(trimmed.len().saturating_sub(8)..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case("[[/tab]]"))
    }

    pub(crate) fn quote_body_needs_prefix(&self) -> bool {
        matches!(
            self.quote_body_cursor,
            Some(QuoteBodyCursor {
                line_state: QuoteBodyLineState::NeedPrefix,
                ..
            })
        )
    }

    pub(crate) fn wikidot_tab_quote_ejection(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .tab_quote_ejection
            .get()
    }

    pub(crate) fn set_wikidot_tab_quote_ejection(&self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .tab_quote_ejection
            .set(value);
    }

    pub(crate) fn set_wikidot_body_soft_ended(&self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .body_soft_ended
            .set(value);
    }

    pub(crate) fn take_wikidot_body_soft_ended(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let value = cache.boundary_ejection.body_soft_ended.get();
        cache.boundary_ejection.body_soft_ended.set(false);
        value
    }

    pub(crate) fn wikidot_tabview_ejected(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .tabview_ejected
            .get()
    }

    pub(crate) fn set_wikidot_tabview_ejected(&self, value: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .tabview_ejected
            .set(value);
    }

    pub(crate) fn set_wikidot_div_yielded_to_tab(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .div_yielded_to_tab
            .set(true);
    }

    pub(crate) fn wikidot_div_yielded_to_tab(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .div_yielded_to_tab
            .get()
    }

    pub(crate) fn record_wikidot_borrowed_table_closers(
        &self,
        cells: usize,
        rows: usize,
    ) {
        let cache = self.shared.store.cursor.borrow();
        let state = &cache.boundary_ejection;
        state
            .borrowed_table_cell_closers
            .set(state.borrowed_table_cell_closers.get() + cells);
        state
            .borrowed_table_row_closers
            .set(state.borrowed_table_row_closers.get() + rows);
    }

    pub(crate) fn take_wikidot_borrowed_table_cell_closer(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let state = &cache.boundary_ejection;
        let count = state.borrowed_table_cell_closers.get();
        if count == 0 {
            return false;
        }
        state.borrowed_table_cell_closers.set(count - 1);
        true
    }

    pub(crate) fn wikidot_borrowed_table_cell_closers_remaining(&self) -> usize {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .borrowed_table_cell_closers
            .get()
    }

    pub(crate) fn take_wikidot_borrowed_table_row_closer(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let state = &cache.boundary_ejection;
        let count = state.borrowed_table_row_closers.get();
        if count == 0 {
            return false;
        }
        state.borrowed_table_row_closers.set(count - 1);
        true
    }

    pub(crate) fn clear_wikidot_borrowed_table_closers(&self) {
        let cache = self.shared.store.cursor.borrow();
        let state = &cache.boundary_ejection;
        state.borrowed_table_cell_closers.set(0);
        state.borrowed_table_row_closers.set(0);
        state.borrowed_row_closer_for_cell.set(false);
    }

    pub(crate) fn set_wikidot_borrowed_row_closer_for_cell(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .borrowed_row_closer_for_cell
            .set(true);
    }

    pub(crate) fn take_wikidot_borrowed_row_closer_for_cell(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let value = cache.boundary_ejection.borrowed_row_closer_for_cell.get();
        cache
            .boundary_ejection
            .borrowed_row_closer_for_cell
            .set(false);
        value
    }

    pub(crate) fn set_wikidot_list_cut_by_cell_end(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .list_cut_by_cell_end
            .set(true);
    }

    pub(crate) fn take_wikidot_list_cut_by_cell_end(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let value = cache.boundary_ejection.list_cut_by_cell_end.get();
        cache.boundary_ejection.list_cut_by_cell_end.set(false);
        value
    }

    pub(crate) fn clear_wikidot_list_cut_by_cell_end(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .list_cut_by_cell_end
            .set(false);
    }

    pub(crate) fn set_wikidot_li_tail_transfer(&self, element: Element<'t>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .li_tail_transfer = Some(element);
    }

    pub(crate) fn take_wikidot_li_tail_transfer(&self) -> Option<Element<'t>> {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .li_tail_transfer
            .take()
    }

    pub(crate) fn clear_wikidot_li_tail_transfer(&self) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .li_tail_transfer = None;
    }

    pub(crate) fn has_wikidot_li_tail_transfer(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .li_tail_transfer
            .is_some()
    }

    pub(crate) fn record_wikidot_cell_div_li_opener(&self, opener: usize) {
        let mut cache = self.shared.store.cursor.borrow_mut();
        if cache.boundary_ejection.cell_div_li_opener.is_none() {
            cache.boundary_ejection.cell_div_li_opener = Some(opener);
        }
    }

    pub(crate) fn wikidot_cell_div_li_opener(&self) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .cell_div_li_opener
    }

    pub(crate) fn clear_wikidot_cell_div_li_opener(&self) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .cell_div_li_opener = None;
    }

    pub(crate) fn wikidot_cell_list_ordinal(&self) -> usize {
        let cache = self.shared.store.cursor.borrow();
        let ordinal = cache.boundary_ejection.cell_list_count.get();
        cache.boundary_ejection.cell_list_count.set(ordinal + 1);
        ordinal
    }

    pub(crate) fn clear_wikidot_cell_list_count(&self) {
        {
            let cache = self.shared.store.cursor.borrow();
            cache.boundary_ejection.cell_list_count.set(0);
        }
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .div_list_ordinal = None;
    }

    pub(crate) fn wikidot_div_list_ordinal(&self) -> Option<usize> {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .div_list_ordinal
    }

    pub(crate) fn record_wikidot_div_list_ordinal(&self, ordinal: usize) {
        let mut cache = self.shared.store.cursor.borrow_mut();
        if cache.boundary_ejection.div_list_ordinal.is_none() {
            cache.boundary_ejection.div_list_ordinal = Some(ordinal);
        }
    }

    pub(crate) fn prepend_wikidot_cross_li_eject(&self, element: Element<'t>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .cross_li_eject
            .insert(0, element);
    }

    pub(crate) fn wikidot_cross_li_eject(&self) -> Vec<Element<'t>> {
        let mut cache = self.shared.store.cursor.borrow_mut();
        std::mem::take(&mut cache.boundary_ejection.cross_li_eject)
    }

    pub(crate) fn extend_wikidot_cross_li_eject(&self, elements: Vec<Element<'t>>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .cross_li_eject
            .extend(elements);
    }

    pub(crate) fn set_wikidot_cross_li_outer(&self, element: Element<'t>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .cross_li_outer = Some(element);
    }

    pub(crate) fn take_wikidot_cross_li_outer(&self) -> Option<Element<'t>> {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .cross_li_outer
            .take()
    }

    pub(crate) fn clear_wikidot_cross_li_eject(&self) {
        let mut cache = self.shared.store.cursor.borrow_mut();
        cache.boundary_ejection.cross_li_eject.clear();
        cache.boundary_ejection.cross_li_outer = None;
        cache.boundary_ejection.cross_li_fired.set(false);
    }

    pub(crate) fn stash_wikidot_list_anchor_chrome(
        &self,
        depth: usize,
        element: Element<'t>,
        unstarred: bool,
    ) {
        let mut cache = self.shared.store.cursor.borrow_mut();
        cache.wikidot_list_anchor_chromes.push((depth, element));
        cache.wikidot_list_anchor_unstarred.push((depth, unstarred));
    }

    pub(crate) fn take_wikidot_anchor_unstarred_at(&self, depth: usize) -> bool {
        let mut cache = self.shared.store.cursor.borrow_mut();
        let mut any = false;
        cache
            .wikidot_list_anchor_unstarred
            .retain(|(stamp, unstarred)| {
                if *stamp >= depth {
                    if *stamp == depth {
                        any |= *unstarred;
                    }
                    false
                } else {
                    true
                }
            });
        any
    }

    pub(crate) fn arm_wikidot_anchor_capture(
        &self,
        chrome: Option<Element<'t>>,
        blank: bool,
        equation: bool,
    ) {
        self.shared.store.cursor.borrow_mut().wikidot_anchor_capture = Some(
            super::paragraph::WikidotAnchorCapture::new(chrome, blank, equation),
        );
    }

    pub(crate) fn take_wikidot_anchor_capture(
        &self,
    ) -> Option<super::paragraph::WikidotAnchorCapture<'t>> {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_anchor_capture
            .take()
    }

    pub(crate) fn record_wikidot_post_list_follower_wrap(&self, stash: bool) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_post_list_follower_wrap = Some(if stash {
            PostListFollowerWrap::Stash
        } else {
            PostListFollowerWrap::MarkerOnly
        });
    }

    pub(crate) fn take_wikidot_post_list_follower_wrap(
        &self,
    ) -> Option<PostListFollowerWrap> {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_post_list_follower_wrap
            .take()
    }

    pub(crate) fn record_wikidot_a2_crossed_follower_bare(&self, with_br: bool) {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_a2_crossed_follower_bare
            .set(Some(if with_br {
                CrossedFollowerBare::WithBr
            } else {
                CrossedFollowerBare::Plain
            }));
    }

    pub(crate) fn take_wikidot_a2_crossed_follower_bare(
        &self,
    ) -> Option<CrossedFollowerBare> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_a2_crossed_follower_bare
            .take()
    }

    pub(crate) fn record_wikidot_crossed_ol_anchor_bare(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .crossed_ol_anchor_bare
            .set(true);
    }

    pub(crate) fn take_wikidot_crossed_ol_anchor_bare(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .crossed_ol_anchor_bare
            .replace(false)
    }

    pub(crate) fn record_wikidot_crossed_pair_tail_pending(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .crossed_pair_tail_pending
            .set(true);
    }

    pub(crate) fn take_wikidot_crossed_pair_tail_pending(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .crossed_pair_tail_pending
            .replace(false)
    }

    pub(crate) fn wikidot_crossed_pair_tail_pending_is_set(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .gather_signals
            .crossed_pair_tail_pending
            .get()
    }

    pub(crate) fn take_wikidot_list_anchor_chromes_at(
        &self,
        depth: usize,
    ) -> Vec<Element<'t>> {
        let mut cache = self.shared.store.cursor.borrow_mut();
        let mut taken = Vec::new();
        cache
            .wikidot_list_anchor_chromes
            .retain(|(stamp, element)| {
                if *stamp >= depth {
                    if *stamp == depth {
                        taken.push(element.clone());
                    }
                    false
                } else {
                    true
                }
            });
        taken
    }

    pub(crate) fn set_wikidot_tail_mode(&self, start: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_tail_mode_start = Some(start);
    }

    pub(crate) fn wikidot_tail_active(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_tail_mode_start
            .is_some()
    }

    pub(crate) fn wikidot_list_anchor_chromes_len_at(&self, depth: usize) -> usize {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_list_anchor_chromes
            .iter()
            .filter(|(d, _)| *d == depth)
            .count()
    }

    pub(crate) fn stash_pending_tail_chromes(&self, elements: Vec<Element<'t>>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_pending_tail_chromes
            .extend(elements);
    }

    pub(crate) fn take_pending_tail_chromes(&self) -> Vec<Element<'t>> {
        std::mem::take(
            &mut self
                .shared
                .store
                .cursor
                .borrow_mut()
                .wikidot_pending_tail_chromes,
        )
    }

    pub(crate) fn push_enclosing_list_numbered(&self, numbered: bool) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_enclosing_list_numbered
            .push(numbered);
    }

    pub(crate) fn pop_enclosing_list_numbered(&self) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_enclosing_list_numbered
            .pop();
    }

    pub(crate) fn wikidot_enclosing_list_numbered(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_enclosing_list_numbered
            .last()
            .copied()
            .unwrap_or(false)
    }

    pub(crate) fn note_wikidot_run_formation(&self, depth: usize, numbered_head: bool) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_run_formations
            .push((depth, numbered_head));
    }

    pub(crate) fn drop_wikidot_run_formations_at(&self, depth: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_run_formations
            .retain(|(entry_depth, _)| *entry_depth != depth);
    }

    pub(crate) fn wikidot_first_formation_numbered_at(
        &self,
        depth: usize,
    ) -> Option<bool> {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_run_formations
            .iter()
            .find(|(entry_depth, _)| *entry_depth == depth)
            .map(|(_, numbered)| *numbered)
    }

    pub(crate) fn drop_wikidot_list_anchor_chromes_at(&self, depth: usize) {
        let mut cache = self.shared.store.cursor.borrow_mut();
        cache
            .wikidot_list_anchor_chromes
            .retain(|(stamp, _)| *stamp < depth);
        cache
            .wikidot_list_anchor_unstarred
            .retain(|(stamp, _)| *stamp < depth);
    }

    pub(crate) fn set_wikidot_cross_li_fired(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .cross_li_fired
            .set(true);
    }

    pub(crate) fn wikidot_cross_li_fired(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .cross_li_fired
            .get()
    }

    pub(crate) fn wikidot_explicit_list_yield_tail_peek(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .explicit_list_yield_tail
            .get()
    }

    pub(crate) fn set_wikidot_explicit_list_yield_tail(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .explicit_list_yield_tail
            .set(true);
    }

    pub(crate) fn take_wikidot_explicit_list_yield_tail(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let value = cache.boundary_ejection.explicit_list_yield_tail.get();
        cache.boundary_ejection.explicit_list_yield_tail.set(false);
        value
    }

    pub(crate) fn clear_wikidot_explicit_list_yield_tail(&self) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .explicit_list_yield_tail
            .set(false);
    }

    pub(crate) fn take_wikidot_div_yielded_to_tab(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let value = cache.boundary_ejection.div_yielded_to_tab.get();
        cache.boundary_ejection.div_yielded_to_tab.set(false);
        value
    }

    pub(crate) fn wikidot_tabview_tab_ordinal(&self) -> usize {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .tabview_tab_ordinal
            .get()
    }

    pub(crate) fn set_wikidot_tabview_tab_ordinal(&self, value: usize) {
        self.shared
            .store
            .cursor
            .borrow()
            .boundary_ejection
            .tabview_tab_ordinal
            .set(value);
    }

    pub(crate) fn push_wikidot_tabview_remote_ordinal(&self, ordinal: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .tabview_remote_ordinals
            .push(ordinal);
    }

    pub(crate) fn take_wikidot_tabview_remote_ordinals(&self) -> Vec<usize> {
        mem::take(
            &mut self
                .shared
                .store
                .cursor
                .borrow_mut()
                .boundary_ejection
                .tabview_remote_ordinals,
        )
    }

    pub(crate) fn set_wikidot_tabview_remote_ordinals(&self, value: Vec<usize>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .boundary_ejection
            .tabview_remote_ordinals = value;
    }

    pub(crate) fn quote_escaped_units_len(&self) -> usize {
        self.shared.store.cursor.borrow().quote_escaped_units.len()
    }

    pub(crate) fn quote_split_segment_available(&self, anchor: usize) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let Some(index) = anchor.checked_sub(1) else {
            return false;
        };
        let Some(QuoteEscapedUnit::Elements(elements, _)) =
            cache.quote_escaped_units.get(index)
        else {
            return false;
        };
        let mut current: &[Element<'t>] = elements;
        let mut descended = false;
        loop {
            match current.last() {
                Some(Element::Container(container))
                    if container.ctype() == crate::tree::ContainerType::Blockquote =>
                {
                    current = container.elements();
                    descended = true;
                }
                _ => break,
            }
        }
        descended
    }

    /// Appends a block element to the quote segment opened just after the last
    /// escaped unit when a late tab's opener was parsed (`anchor` is the
    /// escaped-unit count captured at that opener). The segment is the trailing
    /// blockquote chain the ejection scan leaves in that unit.
    pub(crate) fn append_quote_split_segment_element(
        &self,
        anchor: usize,
        element: Element<'t>,
    ) -> bool {
        let mut cache = self.shared.store.cursor.borrow_mut();
        let Some(index) = anchor.checked_sub(1) else {
            return false;
        };
        let Some(QuoteEscapedUnit::Elements(elements, _)) =
            cache.quote_escaped_units.get_mut(index)
        else {
            return false;
        };
        fn descend<'a, 't>(
            elements: &'a mut Vec<Element<'t>>,
        ) -> Option<&'a mut Vec<Element<'t>>> {
            let container = match elements.last_mut()? {
                Element::Container(container)
                    if container.ctype() == crate::tree::ContainerType::Blockquote =>
                {
                    container
                }
                _ => return None,
            };
            let nested = container.elements_mut();
            if matches!(
                nested.last(),
                Some(Element::Container(inner))
                    if inner.ctype() == crate::tree::ContainerType::Blockquote
            ) {
                descend(nested)
            } else {
                Some(nested)
            }
        }
        let Some(current) = descend(elements) else {
            return false;
        };
        current.push(element);
        true
    }

    pub(crate) fn tab_split_has_panel(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        cache.quote_escaped_units.iter().any(|unit| {
            let QuoteEscapedUnit::Elements(elements, _) = unit else {
                return false;
            };
            segment_has_tab_panel(elements)
        })
    }

    pub(crate) fn insert_tab_split_segment_runs(
        &self,
        splices: Vec<(usize, Vec<Element<'t>>)>,
    ) {
        if splices.iter().all(|(_, extra)| extra.is_empty()) {
            return;
        }
        let mut cache = self.shared.store.cursor.borrow_mut();
        let units = &mut cache.quote_escaped_units;
        let Some(current) = units.iter_mut().rev().find_map(|unit| {
            let QuoteEscapedUnit::Elements(elements, _) = unit else {
                return None;
            };
            tab_split_panel_children(elements)
        }) else {
            return;
        };
        for (at, extra) in splices.into_iter().rev() {
            if extra.is_empty() {
                continue;
            }
            let at = at.min(current.len());
            for (offset, element) in extra.into_iter().enumerate() {
                current.insert(at + offset, element);
            }
        }
    }

    pub(crate) fn push_quote_escaped_unit(&self, unit: QuoteEscapedUnit<'t>) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .quote_escaped_units
            .push(unit);
    }

    pub(crate) fn take_quote_escaped_units(&self) -> Vec<QuoteEscapedUnit<'t>> {
        mem::take(&mut self.shared.store.cursor.borrow_mut().quote_escaped_units)
    }

    pub(crate) fn quote_escaped_units_pending(&self) -> bool {
        !self
            .shared
            .store
            .cursor
            .borrow()
            .quote_escaped_units
            .is_empty()
    }

    pub(crate) fn quote_body_cursor(&self) -> Option<QuoteBodyCursor> {
        self.quote_body_cursor
    }

    pub(crate) fn set_quote_body_cursor(&mut self, cursor: Option<QuoteBodyCursor>) {
        self.quote_body_cursor = cursor;
    }

    pub(crate) fn restore_quote_body_cursor_preserving_prepared_line(
        &mut self,
        previous_cursor: Option<QuoteBodyCursor>,
    ) {
        let active = self.quote_body_cursor;
        self.quote_body_cursor = match (previous_cursor, active) {
            (
                Some(mut prev),
                Some(QuoteBodyCursor {
                    required_depth,
                    line_state: line_state @ QuoteBodyLineState::PreparedContent { .. },
                    ..
                }),
            ) if prev.required_depth == required_depth => {
                prev.line_state = line_state;
                Some(prev)
            }
            _ => previous_cursor,
        };
    }

    pub(crate) fn quote_body_literal_residuals(&self) -> Option<bool> {
        self.quote_body_cursor
            .map(|cursor| cursor.literal_residual_quotes)
    }

    pub(crate) fn quote_body_required_depth(&self) -> Option<usize> {
        self.quote_body_cursor.map(|cursor| cursor.required_depth)
    }

    pub(crate) fn set_quote_body_literal_residuals(&mut self, literal: bool) {
        if let Some(cursor) = self.quote_body_cursor.as_mut() {
            cursor.literal_residual_quotes = literal;
        }
    }

    pub(crate) fn quote_scan_outcome(
        &self,
        key: QuoteScanKey,
    ) -> Option<QuoteScanOutcome> {
        self.shared.quote_scan_cache.borrow().get(&key).copied()
    }

    pub(crate) fn cache_quote_scan_outcomes(
        &self,
        rule: &'static str,
        required_depth: usize,
        allow_inline_close: bool,
        line_starts: &[usize],
        outcome: QuoteScanOutcome,
    ) {
        let mut cache = self.shared.quote_scan_cache.borrow_mut();
        for &line_start in line_starts {
            cache.insert(
                (rule, required_depth, allow_inline_close, line_start),
                outcome,
            );
        }
    }

    fn block_end_scan_context(&self) -> BlockEndScanContext {
        BlockEndScanContext {
            discarding_hidden_body: self.discarding_hidden_body(),
            in_wikidot_center_body: self.in_wikidot_center_body(),
        }
    }

    pub(crate) fn block_end_scan_outcome(&self, key: BlockEndScanKey) -> Option<bool> {
        let (rule, token_start, first) = key;
        let context = self.block_end_scan_context();
        let cache = self.shared.store.memos.borrow();
        let (_, map) = cache
            .body_end_outcomes
            .iter()
            .find(|((r, c), _)| *c == context && rule_name_eq(r, rule))?;
        let packed = *map.get(&token_start)?;
        unpack_bool_slot(packed, first)
    }

    pub(crate) fn wikidot_div_spends_close_outcome(&self, head_end: usize) -> bool {
        let mut memos = self.shared.store.memos.borrow_mut();
        if memos.wikidot_div_spends_close_table.is_none() {
            memos.wikidot_div_spends_close_table =
                Some(DivSpendsCloseTable::build(self.full_text.inner()));
        }
        memos
            .wikidot_div_spends_close_table
            .as_ref()
            .unwrap()
            .walk(self.full_text.inner(), head_end)
    }

    pub(crate) fn body_end_outcome_bucket_index(
        &self,
        rule: &'static str,
    ) -> Option<usize> {
        let context = self.block_end_scan_context();
        let cache = self.shared.store.memos.borrow();
        cache
            .body_end_outcomes
            .iter()
            .position(|((r, c), _)| *c == context && rule_name_eq(r, rule))
    }

    pub(crate) fn block_end_scan_outcome_in_bucket(
        &self,
        bucket: usize,
        token_start: usize,
        first: bool,
        allow_equivalent: bool,
    ) -> Option<bool> {
        let cache = self.shared.store.memos.borrow();
        let (_, map) = cache.body_end_outcomes.get(bucket)?;
        let packed = *map.get(&token_start)?;
        unpack_bool_slot(packed, first).or_else(|| {
            if allow_equivalent {
                unpack_bool_slot(packed, !first)
            } else {
                None
            }
        })
    }

    pub(crate) fn cache_block_end_scan_outcomes(
        &self,
        rule: &'static str,
        token_states: &[(usize, bool)],
        outcome: bool,
    ) {
        if token_states.is_empty() {
            return;
        }
        let mut cache = self.shared.store.memos.borrow_mut();
        let context = self.block_end_scan_context();
        let map = if let Some((_, map)) = cache
            .body_end_outcomes
            .iter_mut()
            .find(|((r, c), _)| *c == context && rule_name_eq(r, rule))
        {
            map
        } else {
            cache
                .body_end_outcomes
                .push(((rule, context), FastUsizeMap::default()));
            &mut cache.body_end_outcomes.last_mut().expect("just pushed").1
        };
        map.reserve(token_states.len());
        for &(token_start, first_iteration) in token_states {
            let entry = map.entry(token_start).or_insert(0);
            *entry = pack_bool_slot(*entry, first_iteration, outcome);
        }
    }

    pub(crate) fn wikidot_list_closer_scan_outcome(
        &self,
        same_kind: bool,
        ordered: bool,
    ) -> Option<usize> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_list_closer_scans
            .get(&(
                self.current().span_start(),
                same_kind,
                ordered,
                self.block_end_scan_context(),
                self.hard_body_end_stop_signature(),
            ))
            .copied()
    }

    pub(crate) fn wikidot_list_closer_present(&self, ordered: bool) -> bool {
        let mut memos = self.shared.store.memos.borrow_mut();
        let presence = memos.wikidot_list_closer_presence.get_or_insert_with(|| {
            let source = self.full_text().inner().as_bytes();
            (
                source_has_ascii_marker(source, b"[[/ul]]"),
                source_has_ascii_marker(source, b"[[/ol]]"),
            )
        });
        if ordered { presence.1 } else { presence.0 }
    }

    pub(crate) fn wikidot_head_dead_key(
        &self,
        kind: crate::parsing::rule::impls::block::BlockKind,
        in_head: bool,
    ) -> WikidotHeadDeadKey {
        WikidotHeadDeadKey {
            kind,
            in_head,
            boundary_depth: self.body_end_boundary_depth(),
            context: self.block_end_scan_context(),
            accepts_partial: self.accepts_partial as u8,
        }
    }

    pub(crate) fn wikidot_head_dead_tail(
        &self,
        key: WikidotHeadDeadKey,
    ) -> Option<usize> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_head_dead_tail
            .iter()
            .find(|(stored, _)| *stored == key)
            .map(|(_, position)| *position)
    }

    pub(crate) fn record_wikidot_head_dead_tail(
        &self,
        key: WikidotHeadDeadKey,
        position: usize,
    ) {
        let mut memos = self.shared.store.memos.borrow_mut();
        if let Some((_, stored)) = memos
            .wikidot_head_dead_tail
            .iter_mut()
            .find(|(stored, _)| *stored == key)
        {
            *stored = (*stored).min(position);
        } else {
            memos.wikidot_head_dead_tail.push((key, position));
        }
    }

    pub(crate) fn wikidot_iftags_pairing_end_memo(
        &self,
        start: usize,
    ) -> Option<(Option<usize>, bool)> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_iftags_pairing_ends
            .get(&start)
            .copied()
    }

    pub(crate) fn record_wikidot_iftags_pairing_ends(
        &self,
        entries: impl IntoIterator<Item = (usize, (Option<usize>, bool))>,
    ) {
        let mut memos = self.shared.store.memos.borrow_mut();
        for (start, outcome) in entries {
            memos.wikidot_iftags_pairing_ends.insert(start, outcome);
        }
    }

    pub(crate) fn cache_wikidot_list_closer_scan_at(
        &self,
        position: usize,
        same_kind: bool,
        ordered: bool,
        stop_signature: BodyEndStopSignature,
        count: usize,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_list_closer_scans
            .insert(
                (
                    position,
                    same_kind,
                    ordered,
                    self.block_end_scan_context(),
                    stop_signature,
                ),
                count,
            );
    }

    pub(crate) fn cache_wikidot_list_closer_scan(
        &self,
        same_kind: bool,
        ordered: bool,
        stop_signature: BodyEndStopSignature,
        count: usize,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_list_closer_scans
            .insert(
                (
                    self.current().span_start(),
                    same_kind,
                    ordered,
                    self.block_end_scan_context(),
                    stop_signature,
                ),
                count,
            );
    }

    pub(crate) fn wikidot_source_has_li_marker(&self) -> bool {
        let mut cache = self.shared.store.memos.borrow_mut();
        if let Some(has_li) = cache.wikidot_has_li_marker {
            return has_li;
        }
        let has_li = has_wikidot_list_head(self.full_text().inner().as_bytes());
        cache.wikidot_has_li_marker = Some(has_li);
        has_li
    }

    pub(crate) fn wikidot_isolated_malformed_list_head_end(
        &self,
        opener_start: usize,
    ) -> Option<usize> {
        if self.wikidot_source_has_li_marker() {
            return None;
        }
        standalone_malformed_list_head_end(
            self.full_text().inner().as_bytes(),
            opener_start,
        )
    }

    /// Start positions of every list opener and list closer in the
    /// lowered source, computed once per parse. The opener scan replays
    /// the greedy byte walk used by the closer-accounting gate (a match
    /// consumes four bytes and needs a delimiter byte after them), and
    /// the closer scan records both `[[/ul]]` and `[[/ol]]` occurrences;
    /// neither pattern can overlap itself, so prefix and suffix counts
    /// are exact subcounts of these tables.
    pub(crate) fn wikidot_list_accounting(&self) -> WikidotListAccounting {
        if let Some(tables) = &self.shared.store.memos.borrow().wikidot_list_accounting {
            return tables.clone();
        }
        let lowered = self.full_text_lowered();
        let mut closers: Vec<usize> = Vec::new();
        for pattern in ["[[/ul]]", "[[/ol]]"] {
            closers.extend(lowered.match_indices(pattern).map(|(index, _)| index));
        }
        closers.sort_unstable();
        let bytes = lowered.as_bytes();
        let mut openers: Vec<usize> = Vec::new();
        let mut index = 0usize;
        while index + 4 <= bytes.len() {
            if &bytes[index..index + 2] == b"[["
                && (&bytes[index + 2..index + 4] == b"ul"
                    || &bytes[index + 2..index + 4] == b"ol")
                && matches!(bytes.get(index + 4), Some(b']' | b'_' | b' ' | b'\t'))
            {
                openers.push(index);
                index += 4;
            } else {
                index += 1;
            }
        }
        let tables = (std::rc::Rc::new(openers), std::rc::Rc::new(closers));
        self.shared.store.memos.borrow_mut().wikidot_list_accounting =
            Some(tables.clone());
        tables
    }

    pub(crate) fn wikidot_composite_span_close_outcome(
        &self,
        token_start: usize,
    ) -> Option<bool> {
        let context = self.block_end_scan_context();
        let cache = self.shared.store.memos.borrow();
        let (_, map) = cache
            .wikidot_composite_span_close
            .iter()
            .find(|(c, _)| *c == context)?;
        map.get(&token_start).copied()
    }

    pub(crate) fn cache_wikidot_composite_span_close_outcomes(
        &self,
        token_starts: &[usize],
        outcome: bool,
    ) {
        if token_starts.is_empty() {
            return;
        }
        let mut cache = self.shared.store.memos.borrow_mut();
        let context = self.block_end_scan_context();
        let map = if let Some((_, map)) = cache
            .wikidot_composite_span_close
            .iter_mut()
            .find(|(c, _)| *c == context)
        {
            map
        } else {
            cache
                .wikidot_composite_span_close
                .push((context, FastUsizeMap::default()));
            &mut cache
                .wikidot_composite_span_close
                .last_mut()
                .expect("just pushed")
                .1
        };
        map.reserve(token_starts.len());
        for &token_start in token_starts {
            map.insert(token_start, outcome);
        }
    }

    #[cfg(test)]
    pub(crate) fn composite_span_close_scan_token_visits(&self) -> usize {
        self.shared
            .store
            .memos
            .borrow()
            .composite_span_close_scan_token_visits
            .get()
    }

    #[cfg(test)]
    pub(crate) fn increment_composite_span_close_scan_token_visits(&self) {
        let cache = self.shared.store.memos.borrow();
        cache
            .composite_span_close_scan_token_visits
            .set(cache.composite_span_close_scan_token_visits.get() + 1);
    }

    pub(crate) fn underclosed_block_failure_cached(
        &self,
        rule: &'static str,
        owner_start: usize,
    ) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .underclosed_block_failures
            .contains_key(&(rule, owner_start))
    }

    pub(crate) fn cache_underclosed_block_failure(
        &self,
        rule: &'static str,
        owner_start: usize,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .underclosed_block_failures
            .insert((rule, owner_start), ());
    }

    pub(crate) fn table_head_backtracking_outcome(
        &self,
        opener_start: usize,
        table_source_end: usize,
        in_head: bool,
    ) -> Option<Option<usize>> {
        let context = self.rule_attempt_context()?;
        self.shared
            .store
            .memos
            .borrow()
            .table_head_backtracking
            .get(&(opener_start, table_source_end, in_head, context))
            .copied()
    }

    pub(crate) fn cache_table_head_backtracking_outcome(
        &self,
        opener_start: usize,
        table_source_end: usize,
        in_head: bool,
        outcome: Option<usize>,
    ) {
        let Some(context) = self.rule_attempt_context() else {
            return;
        };
        self.shared
            .store
            .memos
            .borrow_mut()
            .table_head_backtracking
            .insert((opener_start, table_source_end, in_head, context), outcome);
    }

    pub(crate) fn partial_rejection(
        &self,
        attempted_rule: &'static str,
        parent_rule: &'static str,
        token_start: usize,
    ) -> Option<ParseError> {
        self.shared
            .store
            .memos
            .borrow()
            .partial_rejections
            .get(&(
                attempted_rule,
                parent_rule,
                token_start,
                self.accepts_partial as u8,
            ))
            .cloned()
    }

    pub(crate) fn cache_partial_rejection(
        &self,
        attempted_rule: &'static str,
        parent_rule: &'static str,
        token_start: usize,
        error: &ParseError,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .partial_rejections
            .insert(
                (
                    attempted_rule,
                    parent_rule,
                    token_start,
                    self.accepts_partial as u8,
                ),
                error.clone(),
            );
    }

    pub(crate) fn rule_attempt_context(&self) -> Option<RuleAttemptKey> {
        let mut key = self.rule_attempt_key("")?;
        key.remaining = 0;
        key.boundary = key.boundary.for_attempt_key();
        key.depth = Some(self.depth);
        Some(key)
    }

    fn rule_attempt_key(&self, rule: &'static str) -> Option<RuleAttemptKey> {
        #[cfg(test)]
        if RULE_ATTEMPT_MEMO_DISABLED.with(Cell::get) {
            return None;
        }
        if self.discarding_hidden_body || !self.hidden_body_boundaries.is_empty() {
            return None;
        }

        let accepts_partial_offset = (self.accepts_partial_depth != 0).then(|| {
            usize::from(self.accepts_partial_depth) as isize - self.depth as isize
        });
        Some(RuleAttemptKey {
            rule,
            remaining: self.remaining.len(),
            depth: None,
            accepts_partial: self.accepts_partial,
            accepts_partial_offset,
            boundary: self.boundary,
            native_blockquote_depth: self.native_blockquote_depth(),
            quote_body: self.quote_body_cursor,
            inline_bodies: self.inline_container_body_key(),
            wikidot: self.wikidot.attempt_key(),
        })
    }

    fn inline_container_body_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let cache = self.shared.store.cursor.borrow();
        if cache.inline_container_body_names.is_empty() {
            return 0;
        }
        let mut hasher = std::hash::DefaultHasher::new();
        cache.inline_container_body_names.hash(&mut hasher);
        hasher.finish()
    }

    pub(crate) fn start_rule_attempt(&self) -> usize {
        self.shared
            .store
            .memos
            .borrow()
            .peak_depth
            .replace(self.depth)
    }

    pub(crate) fn finish_rule_attempt(&self, enclosing_peak: usize) -> usize {
        let cache = self.shared.store.memos.borrow();
        let peak = cache.peak_depth.get();
        cache.peak_depth.set(peak.max(enclosing_peak));
        peak - self.depth
    }

    pub(crate) fn body_walk_key(&self, rule: &'static str) -> Option<BodyWalkKey> {
        Some(BodyWalkKey {
            attempt: self.rule_attempt_key(rule)?,
            boundaries: self.body_end_boundary_fingerprint(),
        })
    }

    pub(crate) fn body_walk_reaches_input_end(&self, key: BodyWalkKey) -> bool {
        let cache = self.shared.store.memos.borrow();
        if !cache
            .body_walk_failure_positions
            .get(self.remaining.len())
            .is_some_and(|&recorded| recorded)
        {
            return false;
        }
        let height = cache
            .body_walk_failures
            .get(&key)
            .filter(|height| self.depth + **height <= self.max_recursion_depth)
            .or_else(|| {
                let mut at_depth = key;
                at_depth.attempt.depth = Some(self.depth);
                cache.body_walk_failures.get(&at_depth)
            });
        let Some(height) = height else {
            return false;
        };
        cache
            .peak_depth
            .set(cache.peak_depth.get().max(self.depth + height));
        true
    }

    pub(crate) fn cache_body_walk_failure(&self, visited: &[(usize, BodyWalkKey)]) {
        let mut cache = self.shared.store.memos.borrow_mut();
        let height = cache.peak_depth.get().saturating_sub(self.depth);
        let exceeds_limit = self.depth + height > self.max_recursion_depth;
        for &(position, mut key) in visited {
            if exceeds_limit {
                key.attempt.depth = Some(self.depth);
            }
            let positions = &mut cache.body_walk_failure_positions;
            if positions.len() <= position {
                positions.resize(position + 1, false);
            }
            positions[position] = true;
            cache.body_walk_failures.insert(key, height);
        }
    }

    pub(crate) fn rule_attempt_failure(&self, rule: &'static str) -> Option<ParseError> {
        let recorded = self
            .shared
            .store
            .memos
            .borrow()
            .rule_attempt_failure_positions
            .get(self.remaining.len())
            .is_some_and(|&recorded| recorded);
        if !recorded {
            return None;
        }

        let key = self.rule_attempt_key(rule)?;
        let cache = self.shared.store.memos.borrow();
        let (error, height) = cache
            .rule_attempt_failures
            .get(&key)
            .filter(|(_, height)| self.depth + height <= self.max_recursion_depth)
            .or_else(|| {
                let at_depth = RuleAttemptKey {
                    depth: Some(self.depth),
                    ..key
                };
                cache.rule_attempt_failures.get(&at_depth)
            })?;
        cache
            .peak_depth
            .set(cache.peak_depth.get().max(self.depth + height));
        Some(error.clone())
    }

    pub(crate) fn cache_rule_attempt_failure(
        &self,
        rule: &'static str,
        error: &ParseError,
        height: usize,
    ) {
        let Some(mut key) = self.rule_attempt_key(rule) else {
            return;
        };
        if self.depth + height > self.max_recursion_depth {
            key.depth = Some(self.depth);
        }

        let mut cache = self.shared.store.memos.borrow_mut();
        let position = self.remaining.len();
        let positions = &mut cache.rule_attempt_failure_positions;
        if positions.len() <= position {
            positions.resize(position + 1, false);
        }
        positions[position] = true;
        cache
            .rule_attempt_failures
            .insert(key, (error.clone(), height));
    }

    fn success_boundary_key(&self, rule: &'static str) -> u64 {
        if rule == "list" {
            self.body_end_boundary_fingerprint()
        } else {
            0
        }
    }

    pub(crate) fn rule_attempt_success(
        &self,
        rule: &'static str,
    ) -> Option<(
        RuleAttemptApplication,
        super::result::ParseSuccess<'r, 't, Elements<'t>>,
    )> {
        let recorded = self
            .shared
            .store
            .memos
            .borrow()
            .rule_attempt_success_positions
            .get(self.remaining.len())
            .is_some_and(|&recorded| recorded);
        if !recorded {
            return None;
        }

        let key = (
            self.rule_attempt_key(rule)?,
            self.success_boundary_key(rule),
        );
        let mut cache = self.shared.store.memos.borrow_mut();
        let next_tick = cache.rule_attempt_success_clock + 1;
        let max_depth = self.max_recursion_depth;
        let depth = self.depth;
        let hit = if let Some(entry) = cache
            .rule_attempt_successes
            .get_mut(&key)
            .filter(|(_, height, _)| depth + *height <= max_depth)
        {
            entry.2 = next_tick;
            Some((&entry.0, entry.1))
        } else {
            let at_depth = (
                RuleAttemptKey {
                    depth: Some(depth),
                    ..key.0
                },
                key.1,
            );
            cache
                .rule_attempt_successes
                .get_mut(&at_depth)
                .map(|entry| {
                    entry.2 = next_tick;
                    (&entry.0, entry.1)
                })
        };
        let (success, height) = hit?;
        let output = super::result::ParseSuccess::from_parts(
            success.item.clone(),
            success.errors.clone(),
            success.paragraph_safe,
            success.paragraph_split.clone(),
            success.split_close_leftover.clone(),
        );
        let application = RuleAttemptApplication {
            consumed: success.consumed,
            accepts_partial: success.accepts_partial,
            accepts_partial_offset: success.accepts_partial_offset,
            boundary: success.boundary,
            native_blockquote_depth: success.native_blockquote_depth,
            quote_body_cursor: success.quote_body_cursor,
            wikidot: success.wikidot,
        };
        cache.rule_attempt_success_clock = next_tick;
        cache
            .peak_depth
            .set(cache.peak_depth.get().max(self.depth + height));
        Some((application, output))
    }

    pub(crate) fn cache_rule_attempt_success(
        &self,
        rule: &'static str,
        before: &ParserMutableState,
        sub_parser: &Parser<'r, 't>,
        output: &super::result::ParseSuccess<'r, 't, Elements<'t>>,
        height: usize,
    ) {
        if rule == "block" {
            return;
        }
        let after = sub_parser.get_mutable_state();
        if after.footnote_index != before.footnote_index
            || after.html_block_index != before.html_block_index
            || after.code_block_index != before.code_block_index
            || after.table_of_contents_index != before.table_of_contents_index
            || after.bibliography_index != before.bibliography_index
            || after.bibliography_split_tail_next != before.bibliography_split_tail_next
        {
            return;
        }

        let consumed = self.remaining.len() - sub_parser.remaining.len();

        let Some(mut attempt_key) = self.rule_attempt_key(rule) else {
            return;
        };
        if self.depth + height > self.max_recursion_depth {
            attempt_key.depth = Some(self.depth);
        }
        let key = (attempt_key, self.success_boundary_key(rule));

        let success = RuleAttemptSuccess {
            item: output.item.clone(),
            errors: output.errors.clone(),
            paragraph_safe: output.paragraph_safe,
            paragraph_split: output.paragraph_split.clone(),
            split_close_leftover: output.split_close_leftover.clone(),
            consumed,
            accepts_partial: sub_parser.accepts_partial,
            accepts_partial_offset: (sub_parser.accepts_partial_depth != 0)
                .then(|| sub_parser.accepts_partial_depth as isize - self.depth as isize),
            boundary: sub_parser.boundary,
            native_blockquote_depth: sub_parser.native_blockquote_depth,
            quote_body_cursor: sub_parser.quote_body_cursor,
            wikidot: sub_parser.wikidot,
        };
        let mut cache = self.shared.store.memos.borrow_mut();
        cache.rule_attempt_success_clock += 1;
        let tick = cache.rule_attempt_success_clock;
        if let Some(old) = cache
            .rule_attempt_successes
            .insert(key, (success, height, tick))
        {
            cache.rule_attempt_success_tokens -= old.0.consumed;
        }
        cache.rule_attempt_success_tokens += consumed;
        if cache.rule_attempt_success_tokens > RULE_ATTEMPT_SUCCESS_TOKEN_BUDGET {
            let target = RULE_ATTEMPT_SUCCESS_TOKEN_BUDGET * 3 / 4;
            let mut coldest: Vec<(u64, usize, (RuleAttemptKey, u64))> = cache
                .rule_attempt_successes
                .iter()
                .map(|(key, (success, _, tick))| (*tick, success.consumed, *key))
                .collect();
            coldest.sort_unstable_by_key(|(tick, _, _)| *tick);
            for (_, size, key) in coldest {
                if cache.rule_attempt_success_tokens <= target {
                    break;
                }
                cache.rule_attempt_successes.remove(&key);
                cache.rule_attempt_success_tokens -= size;
            }
        }
        let position = self.remaining.len();
        let positions = &mut cache.rule_attempt_success_positions;
        if positions.len() <= position {
            positions.resize(position + 1, false);
        }
        positions[position] = true;
    }

    pub(crate) fn apply_rule_attempt_success(
        &mut self,
        success: &RuleAttemptApplication,
    ) {
        if success.consumed > 0 {
            self.step_to_remaining(success.consumed - 1);
        }
        self.accepts_partial = success.accepts_partial;
        self.accepts_partial_depth = success.accepts_partial_offset.map_or(0, |offset| {
            u16::try_from((self.depth as isize + offset).max(0)).unwrap_or(u16::MAX)
        });
        self.boundary = success.boundary;
        self.native_blockquote_depth = success.native_blockquote_depth;
        self.quote_body_cursor = success.quote_body_cursor;
        self.wikidot.apply_cached_success(success.wikidot);
    }

    pub(crate) fn deterministic_block_failure(
        &self,
        rule: &'static str,
        owner_start: usize,
    ) -> Option<ParseError> {
        self.shared
            .store
            .memos
            .borrow()
            .deterministic_block_failures
            .get(&(rule, owner_start))
            .cloned()
    }

    pub(crate) fn cache_deterministic_block_failure(
        &self,
        rule: &'static str,
        owner_start: usize,
        error: &ParseError,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .deterministic_block_failures
            .insert((rule, owner_start), error.clone());
    }

    pub(crate) fn recursion_depth_block_failure(
        &self,
        rule: &'static str,
        opener_start: usize,
    ) -> Option<ParseError> {
        let cache = self.shared.store.memos.borrow();
        let error = cache
            .recursion_depth_failures
            .get(&RecursionDepthFailureKey {
                rule,
                opener_start,
                depth: self.depth,
            })
            .cloned()?;
        cache
            .peak_depth
            .set(cache.peak_depth.get().max(self.max_recursion_depth + 1));
        Some(error)
    }

    pub(crate) fn cache_recursion_depth_block_failure(
        &self,
        rule: &'static str,
        opener_start: usize,
        depth: usize,
        error: &ParseError,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .recursion_depth_failures
            .insert(
                RecursionDepthFailureKey {
                    rule,
                    opener_start,
                    depth,
                },
                error.clone(),
            );
    }

    pub(crate) fn wikidot_tabview_failure(
        &self,
        owner_start: usize,
    ) -> Option<ParseError> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_tabview_failures
            .get(&(
                owner_start,
                self.in_wikidot_collapsible(),
                self.in_wikidot_center_body(),
            ))
            .cloned()
    }

    pub(crate) fn cache_wikidot_tabview_failure(
        &self,
        owner_start: usize,
        error: &ParseError,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_tabview_failures
            .insert(
                (
                    owner_start,
                    self.in_wikidot_collapsible(),
                    self.in_wikidot_center_body(),
                ),
                error.clone(),
            );
    }

    pub(crate) fn wikidot_collapsible_failure(
        &self,
        owner_start: usize,
    ) -> Option<ParseError> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_collapsible_failures
            .get(&(owner_start, self.in_wikidot_center_body()))
            .cloned()
    }

    pub(crate) fn cache_wikidot_collapsible_failure(
        &self,
        owner_start: usize,
        error: &ParseError,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_collapsible_failures
            .insert((owner_start, self.in_wikidot_center_body()), error.clone());
    }

    pub(crate) fn wikidot_outer_div_still_open_at_collapsible_close(
        &self,
        collapsible_head_byte: usize,
        collapsible_close_byte: usize,
    ) -> (bool, bool) {
        if let Some(&cached) = self
            .shared
            .store
            .memos
            .borrow()
            .wikidot_collapsible_outer_div_memo
            .get(&(collapsible_head_byte, collapsible_close_byte))
        {
            return cached;
        }
        let source = self.full_text().inner();
        let head_line_start = source[..collapsible_head_byte.min(source.len())]
            .rfind('\n')
            .map_or(0, |i| i + 1);
        // The enclosure state at a head line start is a pure function of
        // the source prefix, so resume from the nearest checkpoint at or
        // before it instead of rescanning the whole prefix per collapsible.
        let (resume_from, resume_state) = self
            .shared
            .store
            .memos
            .borrow()
            .wikidot_div_enclosure_checkpoints
            .range(..=head_line_start)
            .next_back()
            .map(|(_, &(exit, state))| (exit, state))
            .unwrap_or((0, (0, 0)));
        let enclosing_div = if resume_from >= head_line_start {
            resume_state.0
        } else {
            let (exit, state) = {
                let mut cache = self.shared.store.memos.borrow_mut();
                let literal = cache.literal_region_index.get_or_insert_with(|| {
                    crate::preproc::LiteralRegionIndex::new(source)
                });
                crate::preproc::wikidot_enclosing_div_state_before(
                    source,
                    literal,
                    resume_from,
                    resume_state,
                    head_line_start,
                )
            };
            self.shared
                .store
                .memos
                .borrow_mut()
                .wikidot_div_enclosure_checkpoints
                .insert(head_line_start, (exit, state));
            state.0
        };
        let outcome = {
            let mut cache = self.shared.store.memos.borrow_mut();
            let literal = cache
                .literal_region_index
                .get_or_insert_with(|| crate::preproc::LiteralRegionIndex::new(source));
            crate::preproc::wikidot_outer_div_still_open_at_collapsible_close_with_enclosure(
                source,
                literal,
                collapsible_head_byte,
                collapsible_close_byte,
                enclosing_div,
            )
        };
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_collapsible_outer_div_memo
            .insert((collapsible_head_byte, collapsible_close_byte), outcome);
        outcome
    }

    pub(crate) fn triple_run_close_after(
        &self,
        token: Token,
        delimiter: u8,
    ) -> Option<(usize, usize)> {
        let scan_start = if token == Token::Subscript {
            self.current().span_end()
        } else {
            self.tokens.len() - self.remaining.len()
        };
        let key = (mem::discriminant(&token), delimiter);
        let events = {
            let mut memos = self.shared.store.memos.borrow_mut();
            if let Some(events) = memos.triple_run_closes.get(&key) {
                Rc::clone(events)
            } else {
                let events = Rc::new(triple_run_close_events(
                    self.tokens,
                    token,
                    delimiter,
                    self.full_text().inner().as_bytes(),
                ));
                memos.triple_run_closes.insert(key, Rc::clone(&events));
                events
            }
        };
        let event_index =
            events.partition_point(|(event_position, _)| *event_position < scan_start);
        let (event_position, run_end) = events.get(event_index).copied()?;
        let run_start = if token == Token::Subscript {
            event_position
        } else {
            self.tokens[event_position].span_start()
        };
        Some((run_start, run_end))
    }

    pub(crate) fn wikidot_anchor_shielded_region_contains(&self, offset: usize) -> bool {
        let source = self.full_text().inner();
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_anchor_literal_region_index
            .get_or_insert_with(|| {
                crate::preproc::LiteralRegionIndex::for_typography(source)
            })
            .contains(offset)
    }

    pub(crate) fn comment_literal_region_contains(&self, offset: usize) -> bool {
        if !self.settings().layout.legacy() {
            return false;
        }
        let source = self.full_text().inner();
        self.shared
            .store
            .memos
            .borrow_mut()
            .comment_literal_region_index
            .get_or_insert_with(|| {
                crate::preproc::LiteralRegionIndex::for_comments(source)
            })
            .contains(offset)
    }

    pub(crate) fn module_body_literal_region_contains(&self, offset: usize) -> bool {
        if !self.settings().layout.legacy() {
            return false;
        }
        let source = self.full_text().inner();
        self.shared
            .store
            .memos
            .borrow_mut()
            .comment_literal_region_index
            .get_or_insert_with(|| {
                crate::preproc::LiteralRegionIndex::for_comments(source)
            })
            .module_body_contains(offset)
    }

    pub(crate) fn wikidot_footnote_span_plan(
        &self,
    ) -> Rc<footnote_spans::FootnoteSpanPlan> {
        if let Some(plan) = &self.shared.store.memos.borrow().wikidot_footnote_span_plan {
            return Rc::clone(plan);
        }
        let lowered = self.full_text_lowered();
        let plan = Rc::new(footnote_spans::FootnoteSpanPlan::new(&lowered, |byte| {
            self.comment_literal_region_contains(byte)
        }));
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_footnote_span_plan = Some(Rc::clone(&plan));
        plan
    }

    /// The document's attribute-encoding tables (numbered raw escapes
    /// and active code ranges), computed once per parse. Attribute-value
    /// encoding used to rescan the whole source for these on every
    /// attribute, which is quadratic on pages with many
    /// attribute-bearing block heads.
    pub(crate) fn wikidot_attribute_tables(&self) -> WikidotAttributeTables {
        if let Some(tables) = self
            .shared
            .store
            .memos
            .borrow()
            .wikidot_attribute_tables
            .as_ref()
        {
            return (std::rc::Rc::clone(&tables.0), std::rc::Rc::clone(&tables.1));
        }
        let source = self.full_text().inner();
        let tables = (
            std::rc::Rc::new(crate::wikidot_raw_escape::numbered_escapes(source)),
            std::rc::Rc::new(crate::wikidot_code::active_ranges(source)),
        );
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_attribute_tables =
            Some((std::rc::Rc::clone(&tables.0), std::rc::Rc::clone(&tables.1)));
        tables
    }

    pub(crate) fn wikidot_anchor_depth_table(&self) -> Rc<Vec<(usize, usize)>> {
        if let Some(table) = &self.shared.store.memos.borrow().wikidot_anchor_depth_table
        {
            return Rc::clone(table);
        }
        let table = Rc::new(build_wikidot_anchor_depth_table(self));
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_anchor_depth_table = Some(Rc::clone(&table));
        table
    }

    /// Whether the source can feed the li pairing / cross scans at
    /// all: besides li heads and closes, the cross scan also tracks
    /// div, collapsible, note, and alignment frames crossing a list,
    /// so the scans can only be skipped when the source holds no
    /// marker of any of those kinds in any form the tokenizer can
    /// produce (optional spaces or tabs after `[[` / `[[/`, any case,
    /// scored `_` heads included).
    pub(crate) fn wikidot_list_pairing_needed(&self) -> bool {
        if let Some(needed) = self.shared.store.memos.borrow().wikidot_list_pairing_needed
        {
            return needed;
        }
        let needed =
            wikidot_source_has_list_crossing_marker(self.full_text_lowered().as_ref());
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_list_pairing_needed = Some(needed);
        needed
    }

    pub(crate) fn raw_escapes(&self) -> Vec<crate::wikidot_raw_escape::RawEscape> {
        if let Some(escapes) = self.shared.store.memos.borrow().raw_escapes_cache.as_ref()
        {
            return escapes.clone();
        }
        let source = self.full_text().inner();
        let escapes = crate::wikidot_raw_escape::raw_escapes(source);
        self.shared.store.memos.borrow_mut().raw_escapes_cache = Some(escapes.clone());
        escapes
    }

    pub(crate) fn wikidot_raw_span_from(
        &self,
        offset: usize,
    ) -> Option<crate::wikidot_raw_escape::RawSpan> {
        let source = self.full_text().inner();
        let mut memos = self.shared.store.memos.borrow_mut();
        let spans = memos.raw_spans.get_or_insert_with(|| {
            crate::wikidot_raw_escape::raw_spans(
                source,
                &crate::wikidot_code::active_ranges(source),
            )
        });
        let next = spans.partition_point(|span| span.start < offset);
        spans.get(next).copied()
    }

    pub(crate) fn wikidot_bold_closes_previous_item(&self, offset: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_item_crossing_bolds
            .get_or_insert_with(|| {
                crate::parsing::rule::impls::item_crossing_bolds(self.full_text().inner())
            })
            .binary_search(&offset)
            .is_ok()
    }

    pub(crate) fn wikidot_email_pair_token_totals(&self) -> Option<(usize, usize)> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_email_pair_token_totals
    }

    pub(crate) fn cache_wikidot_email_pair_token_totals(&self, totals: (usize, usize)) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_email_pair_token_totals = Some(totals);
    }

    pub(crate) fn wikidot_div_bounded_span_outcome(
        &self,
        owner_start: usize,
    ) -> Option<bool> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_div_bounded_span
            .get(&owner_start)
            .copied()
    }

    pub(crate) fn cache_wikidot_div_bounded_span(
        &self,
        owner_start: usize,
        outcome: bool,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_div_bounded_span
            .insert(owner_start, outcome);
    }

    pub(crate) fn two_block_end_scan_outcome_for_step(
        &self,
        rule: &'static str,
        token_start: usize,
        first: bool,
    ) -> Option<u8> {
        let context = self.block_end_scan_context();
        let cache = self.shared.two_block_end_scan_cache.borrow();
        let (_, map) = cache
            .iter()
            .find(|((r, c), _)| *c == context && rule_name_eq(r, rule))?;
        let packed = *map.get(&token_start)?;
        unpack_two_end_slot(packed, first).or_else(|| unpack_two_end_slot(packed, !first))
    }

    pub(crate) fn single_link_label_owner_scan_outcome(
        &self,
        token_start: usize,
    ) -> Option<bool> {
        self.shared
            .single_link_label_owner_scan_cache
            .borrow()
            .get(&token_start)
            .copied()
    }

    pub(crate) fn cache_single_link_label_owner_scan_outcomes(
        &self,
        token_starts: &[usize],
        outcome: bool,
    ) {
        let mut cache = self.shared.single_link_label_owner_scan_cache.borrow_mut();
        for &token_start in token_starts {
            cache.insert(token_start, outcome);
        }
    }

    pub(crate) fn wikidot_code_candidates(
        &self,
    ) -> Rc<BTreeMap<usize, crate::wikidot_code::WikidotCodeCandidate>> {
        let mut cache = self.shared.wikidot_code_candidate_cache.borrow_mut();
        let candidates = cache.get_or_insert_with(|| {
            Rc::new(crate::wikidot_code::candidates(self.full_text.inner()))
        });
        Rc::clone(candidates)
    }

    pub(crate) fn wikidot_code_candidate(
        &self,
        opener_start: usize,
    ) -> Option<crate::wikidot_code::WikidotCodeCandidate> {
        let source = self.full_text.inner();
        let line_start = source[..opener_start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_owned = source[line_start..opener_start]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t' | b'\0'));
        if !line_owned {
            return crate::wikidot_code::candidate_at_owned_opener(
                source,
                opener_start,
                self.settings().mode == crate::settings::WikitextMode::List,
            );
        }

        self.wikidot_code_candidates().get(&opener_start).cloned()
    }

    pub(crate) fn wikidot_module_hidden_ranges(&self) -> Option<Rc<Vec<Range<usize>>>> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_module_hidden_ranges
            .as_ref()
            .map(Rc::clone)
    }

    pub(crate) fn cache_wikidot_module_hidden_ranges(
        &self,
        ranges: Rc<Vec<Range<usize>>>,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_module_hidden_ranges = Some(ranges);
    }

    pub(crate) fn wikidot_module_empty_plan(
        &self,
    ) -> Option<Rc<crate::parsing::rule::impls::block::blocks::WikidotModulePlan>> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_module_empty_plan
            .as_ref()
            .map(Rc::clone)
    }

    pub(crate) fn cache_wikidot_module_empty_plan(
        &self,
        plan: Rc<crate::parsing::rule::impls::block::blocks::WikidotModulePlan>,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_module_empty_plan = Some(plan);
    }

    pub(crate) fn cache_two_block_end_scan_outcomes(
        &self,
        rule: &'static str,
        token_states: &[(usize, bool, u8)],
        total_matches: u8,
    ) {
        if token_states.is_empty() {
            return;
        }
        let mut cache = self.shared.two_block_end_scan_cache.borrow_mut();
        let context = self.block_end_scan_context();
        let map = if let Some((_, map)) = cache
            .iter_mut()
            .find(|((r, c), _)| *c == context && rule_name_eq(r, rule))
        {
            map
        } else {
            cache.push(((rule, context), FastUsizeMap::default()));
            &mut cache.last_mut().expect("just pushed").1
        };
        map.reserve(token_states.len());
        for &(token_start, first_iteration, preceding_matches) in token_states {
            if total_matches >= 2 && preceding_matches > 0 {
                continue;
            }
            let entry = map.entry(token_start).or_insert(0);
            *entry = pack_two_end_slot(
                *entry,
                first_iteration,
                total_matches.saturating_sub(preceding_matches).min(2),
            );
        }
    }

    pub(crate) fn lost_owner_scan_outcome(&self, key: LostOwnerScanKey) -> Option<bool> {
        self.shared
            .store
            .memos
            .borrow()
            .lost_owner_outcomes
            .get(&key)
            .copied()
    }

    pub(crate) fn cache_lost_owner_scan_outcomes(
        &self,
        close_name: &'static str,
        owner_kind: LostOwnerKind,
        owner_depth: usize,
        token_states: &[(usize, bool)],
        outcome: bool,
    ) {
        let mut cache = self.shared.store.memos.borrow_mut();
        for &(token_start, start_of_line) in token_states {
            cache.lost_owner_outcomes.insert(
                (
                    close_name,
                    owner_kind,
                    owner_depth,
                    token_start,
                    start_of_line,
                ),
                outcome,
            );
        }
    }

    pub(crate) fn lost_owner_literal_range_end(&self, offset: usize) -> Option<usize> {
        let mut cache = self.shared.store.memos.borrow_mut();
        let ranges = cache.literal_ranges.get_or_insert_with(|| {
            LiteralRegionIndex::new(self.full_text.inner())
                .ranges()
                .to_vec()
        });
        let insertion = ranges.partition_point(|range| range.start <= offset);
        if insertion == 0 || offset >= ranges[insertion - 1].end {
            None
        } else {
            Some(ranges[insertion - 1].end)
        }
    }

    pub(crate) fn cache_wikidot_span_alias_close_score(
        &self,
        close_start: usize,
        scored: bool,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .span_alias_close_scores
            .insert(close_start, scored);
    }

    /// Records that the line starting at `head` was joined onto a scored
    /// alias close (live's span rule ate the newline before it), so a
    /// line-anchored block opener there is literal.
    pub(crate) fn mark_wikidot_scored_join_head(&self, head: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_scored_join_heads
            .insert(head);
    }

    pub(crate) fn wikidot_scored_join_head(&self, head: usize) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_scored_join_heads
            .contains(&head)
    }

    pub(crate) fn mark_wikidot_break_join_head(&self, head: usize) {
        self.shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_break_join_heads
            .insert(head);
    }

    pub(crate) fn wikidot_break_join_head(&self, head: usize) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .wikidot_break_join_heads
            .contains(&head)
    }

    pub(crate) fn wikidot_span_alias_close_is_scored(&self, close_start: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .span_alias_close_scores
            .get(&close_start)
            .copied()
            .unwrap_or(false)
    }

    #[cfg(test)]
    pub(crate) fn lost_owner_scan_token_visits(&self) -> usize {
        self.block_end_scan_token_visits()
    }

    #[cfg(test)]
    pub(crate) fn increment_lost_owner_scan_token_visits(&self) {
        self.increment_block_end_scan_token_visits();
    }

    #[cfg(test)]
    pub(crate) fn block_end_scan_token_visits(&self) -> usize {
        self.shared.block_end_scan_token_visits.get()
    }

    #[cfg(test)]
    pub(crate) fn increment_block_end_scan_token_visits(&self) {
        self.shared
            .block_end_scan_token_visits
            .set(self.shared.block_end_scan_token_visits.get() + 1);
    }

    #[cfg(test)]
    pub(crate) fn quote_scan_token_visits(&self) -> usize {
        self.shared.quote_scan_token_visits.get()
    }

    #[cfg(test)]
    pub(crate) fn increment_quote_scan_token_visits(&self) {
        self.shared
            .quote_scan_token_visits
            .set(self.shared.quote_scan_token_visits.get() + 1);
    }

    #[cfg(test)]
    pub(crate) fn underline_fast_path_visits(&self) -> usize {
        self.shared.underline_fast_path_visits.get()
    }

    #[cfg(test)]
    pub(crate) fn increment_underline_fast_path_visits(&self) {
        self.shared
            .underline_fast_path_visits
            .set(self.shared.underline_fast_path_visits.get() + 1);
    }

    #[inline]
    pub(crate) fn mark_virtual_start_of_line(&mut self) {
        self.boundary.start_of_line = true;
    }

    /// Mark the current token as logically mid-line. Used where live Wikidot
    /// has consumed the preceding break as part of a scored inline block, so
    /// the line-leading rules must not fire on what follows.
    #[inline]
    pub(crate) fn clear_start_of_line(&mut self) {
        self.boundary.start_of_line = false;
    }

    #[inline]
    pub(crate) fn record_virtual_gate_end(&self, gate_end: usize) {
        self.shared
            .store
            .cursor
            .borrow()
            .last_virtual_gate_end
            .set(Some(gate_end));
    }

    #[inline]
    pub(crate) fn record_wikidot_module_end(&self, module_end: usize) {
        self.shared
            .store
            .cursor
            .borrow()
            .last_wikidot_module_end
            .set(Some(module_end));
    }

    #[inline]
    pub(crate) fn wikidot_module_end_matches(&self, opener_start: usize) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .last_wikidot_module_end
            .get()
            == Some(opener_start)
    }

    pub(crate) fn virtual_gate_chain_reaches(&self, gate_open: usize) -> bool {
        let Some(gate_end) = self
            .shared
            .store
            .cursor
            .borrow()
            .last_virtual_gate_end
            .get()
        else {
            return false;
        };
        if gate_end > gate_open {
            return false;
        }
        self.full_text().inner()[gate_end..gate_open]
            .bytes()
            .all(|byte| byte == b' ' || byte == b'\t')
    }

    #[inline]
    pub(crate) fn set_native_blockquote_depth(&mut self, value: Option<usize>) {
        self.native_blockquote_depth = match value {
            Some(depth) => {
                u32::try_from(depth).unwrap_or(NATIVE_BLOCKQUOTE_DEPTH_NONE - 1)
            }
            None => NATIVE_BLOCKQUOTE_DEPTH_NONE,
        };
    }

    #[inline]
    pub fn set_rule(&mut self, rule: Rule) {
        self.rule = rule;
    }

    pub fn clone_with_rule(&self, rule: Rule) -> Self {
        let mut clone = self.clone();
        clone.set_rule(rule);
        clone
    }

    #[inline]
    pub(crate) fn depth(&self) -> usize {
        self.depth
    }

    pub fn depth_increment(&mut self) -> Result<(), ParseError> {
        self.depth += 1;
        trace!("Incrementing recursion depth to {}", self.depth);
        let cache = self.shared.store.memos.borrow();
        if self.depth > cache.peak_depth.get() {
            cache.peak_depth.set(self.depth);
        }
        drop(cache);

        if self.depth > self.max_recursion_depth {
            return Err(self.make_err(ParseErrorKind::RecursionDepthExceeded));
        }

        Ok(())
    }

    #[inline]
    pub fn depth_decrement(&mut self) {
        self.depth -= 1;
        trace!("Decrementing recursion depth to {}", self.depth);
    }

    #[inline]
    pub fn set_accepts_partial(&mut self, value: AcceptsPartial) {
        self.accepts_partial = value;
    }

    #[inline]
    pub(crate) fn set_accepts_partial_child(&mut self, value: AcceptsPartial) {
        self.accepts_partial = value;
        self.accepts_partial_depth =
            u16::try_from(self.depth + 1).expect("parser depth limit fits in u16");
    }

    #[inline]
    pub(crate) fn accepts_partial_depth(&self) -> u16 {
        self.accepts_partial_depth
    }

    #[inline]
    pub(crate) fn set_accepts_partial_depth(&mut self, value: u16) {
        self.accepts_partial_depth = value;
    }

    #[inline]
    pub fn set_footnote_flag(&mut self, value: bool) {
        self.boundary.in_footnote = value;
    }

    #[inline]
    pub fn set_footnote_block(&mut self) {
        self.boundary.has_footnote_block = true;
    }

    pub fn get_mutable_state(&self) -> ParserMutableState {
        ParserMutableState {
            footnote_index: self.shared.footnotes.borrow().len(),
            html_block_index: self.shared.html_blocks.borrow().len(),
            code_block_index: self.shared.code_blocks.borrow().len(),
            table_of_contents_index: self.shared.table_of_contents.borrow().entries.len(),
            bibliography_index: self.shared.bibliographies.borrow().next_index(),
            bibliography_split_tail_next: self
                .shared
                .bibliographies
                .borrow()
                .last_split_tail_next(),
            has_footnote_block: self.boundary.has_footnote_block,
        }
    }

    pub fn reset_mutable_state(
        &mut self,
        ParserMutableState {
            footnote_index,
            html_block_index,
            code_block_index,
            table_of_contents_index,
            bibliography_index,
            bibliography_split_tail_next,
            has_footnote_block,
        }: ParserMutableState,
    ) {
        self.shared.footnotes.borrow_mut().truncate(footnote_index);
        self.shared
            .footnote_row_tails
            .borrow_mut()
            .truncate(footnote_index);
        self.shared
            .html_blocks
            .borrow_mut()
            .truncate(html_block_index);
        self.shared
            .code_blocks
            .borrow_mut()
            .truncate(code_block_index);
        let mut table_of_contents = self.shared.table_of_contents.borrow_mut();
        table_of_contents.entries.truncate(table_of_contents_index);
        table_of_contents.raw.truncate(table_of_contents_index);
        let mut bibliographies = self.shared.bibliographies.borrow_mut();
        bibliographies.truncate(bibliography_index);
        if let Some(split_tail_next) = bibliography_split_tail_next {
            bibliographies.set_last_split_tail_next(split_tail_next);
        }
        self.boundary.has_footnote_block = has_footnote_block;
    }

    pub(crate) fn snapshot_shared_registries(&self) -> SharedRegistries<'t> {
        SharedRegistries {
            footnotes: self.shared.footnotes.borrow().clone(),
            footnote_row_tails: self.shared.footnote_row_tails.borrow().clone(),
            html_blocks: self.shared.html_blocks.borrow().clone(),
            code_blocks: self.shared.code_blocks.borrow().clone(),
            table_of_contents: self.shared.table_of_contents.borrow().entries.clone(),
            toc_label_elements: self.shared.table_of_contents.borrow().raw.clone(),
            bibliographies: self.shared.bibliographies.borrow().clone(),
        }
    }

    pub(crate) fn restore_shared_registries(&self, snapshot: SharedRegistries<'t>) {
        *self.shared.footnotes.borrow_mut() = snapshot.footnotes;
        *self.shared.footnote_row_tails.borrow_mut() = snapshot.footnote_row_tails;
        *self.shared.html_blocks.borrow_mut() = snapshot.html_blocks;
        *self.shared.code_blocks.borrow_mut() = snapshot.code_blocks;
        let mut table_of_contents = self.shared.table_of_contents.borrow_mut();
        table_of_contents.entries = snapshot.table_of_contents;
        table_of_contents.raw = snapshot.toc_label_elements;
        *self.shared.bibliographies.borrow_mut() = snapshot.bibliographies;
    }

    pub fn check_page_syntax(&self) -> Result<(), ParseError> {
        if self.settings.enable_page_syntax {
            Ok(())
        } else {
            Err(self.make_err(ParseErrorKind::NotSupportedMode))
        }
    }

    pub fn push_table_of_contents_entry(
        &mut self,
        heading: HeadingLevel,
        name_elements: &[Element<'t>],
    ) {
        let level = usize::from(heading.value()) - 1;

        let mut resolved = name_elements.to_vec();
        resolve_static_suppressions(&mut resolved, self.settings.layout.legacy());
        let mut raw = Vec::new();
        if self.settings.layout.legacy() {
            raw = resolved.clone();
            crate::parsing::inline_format::normalize_wikidot_inline_formats(
                &mut resolved,
            );
        }
        let delayed = elements_contain_delayed(&resolved);
        let name = if delayed {
            String::new()
        } else {
            TextRender.render_partial_title_with_user_info(
                &resolved,
                self.page_info,
                self.settings,
                0,
                self.user_info(),
            )
        };

        let mut registry = self.shared.table_of_contents.borrow_mut();
        if self.settings.layout.legacy() {
            registry.raw.push(crate::parsing::toc_labels::RawTocEntry {
                elements: raw,
                delayed,
            });
        }
        registry.entries.push((level, name));
    }

    #[cold]
    pub fn remove_html_blocks(&mut self) -> Vec<Cow<'t, str>> {
        mem::take(&mut self.shared.html_blocks.borrow_mut())
    }

    #[cold]
    pub fn remove_code_blocks(&mut self) -> Vec<CodeBlock<'t>> {
        mem::take(&mut self.shared.code_blocks.borrow_mut())
    }

    #[cold]
    pub fn remove_table_of_contents(&mut self) -> Vec<(usize, String)> {
        mem::take(&mut self.shared.table_of_contents.borrow_mut().entries)
    }

    #[cold]
    pub(crate) fn remove_toc_label_elements(
        &mut self,
    ) -> Vec<crate::parsing::toc_labels::RawTocEntry<'t>> {
        mem::take(&mut self.shared.table_of_contents.borrow_mut().raw)
    }

    pub fn push_footnote(&mut self, contents: Vec<Element<'t>>) -> usize {
        let mut footnotes = self.shared.footnotes.borrow_mut();
        footnotes.push(contents);
        self.shared.footnote_row_tails.borrow_mut().push(Vec::new());
        footnotes.len()
    }

    pub fn set_footnote_row_tail(&mut self, index: usize, tail: Vec<Element<'t>>) {
        let slot = index.checked_sub(1).expect("footnote indexes are 1-based");
        self.shared.footnote_row_tails.borrow_mut()[slot] = tail;
    }

    pub fn footnote_row_tails_flat(&self) -> Vec<Element<'t>> {
        self.shared
            .footnote_row_tails
            .borrow()
            .iter()
            .flat_map(|tail| tail.iter().cloned())
            .collect()
    }

    pub fn footnote_count(&self) -> usize {
        self.shared.footnotes.borrow().len()
    }

    pub fn truncate_footnotes(&mut self, count: usize) {
        self.shared.footnotes.borrow_mut().truncate(count);
        self.shared.footnote_row_tails.borrow_mut().truncate(count);
    }

    #[cold]
    pub fn remove_footnotes(&mut self) -> Vec<Vec<Element<'t>>> {
        mem::take(&mut self.shared.footnotes.borrow_mut())
    }

    pub fn push_html_block(&mut self, new_block: Cow<'t, str>) -> std::num::NonZeroUsize {
        let mut html_blocks = self.shared.html_blocks.borrow_mut();
        html_blocks.push(new_block);
        std::num::NonZeroUsize::new(html_blocks.len()).expect("just pushed an HTML block")
    }

    pub fn push_code_block(&mut self, new_block: CodeBlock<'t>) {
        self.shared.code_blocks.borrow_mut().push(new_block);
    }

    pub(crate) fn code_block_count(&self) -> usize {
        self.shared.code_blocks.borrow().len()
    }

    pub fn push_code_block_element(&mut self, code_block: CodeBlock<'t>) -> Element<'t> {
        self.push_code_block(code_block.clone());
        Element::Code(Box::new(code_block))
    }

    pub fn has_bibliography(&self) -> bool {
        !self.shared.bibliographies.borrow().is_empty()
    }

    pub fn push_bibliography(&mut self, bibliography: Bibliography<'t>) -> usize {
        let mut guard = self.shared.bibliographies.borrow_mut();
        let index = guard.next_index();
        guard.push(bibliography);
        std::convert::identity(index)
    }

    pub(crate) fn allocate_bibliography_split_citation(&mut self) -> usize {
        self.shared
            .bibliographies
            .borrow_mut()
            .last_mut()
            .map(|bibliography| bibliography.allocate_split_tail_citation())
            .unwrap_or(1)
    }

    #[cold]
    pub fn remove_bibliographies(&mut self) -> BibliographyList<'t> {
        mem::take(&mut self.shared.bibliographies.borrow_mut())
    }

    pub fn append_shared_items(
        &mut self,
        html_blocks: &mut Vec<Cow<'t, str>>,
        code_blocks: &mut Vec<CodeBlock<'t>>,
        table_of_contents: &mut Vec<(usize, String)>,
        footnotes: &mut Vec<Vec<Element<'t>>>,
        bibliographies: &mut BibliographyList<'t>,
    ) {
        self.shared.html_blocks.borrow_mut().append(html_blocks);

        self.shared.code_blocks.borrow_mut().append(code_blocks);

        let mut registry = self.shared.table_of_contents.borrow_mut();
        let added_toc = table_of_contents.len();
        registry.entries.append(table_of_contents);
        registry.raw.extend(
            std::iter::repeat_with(|| crate::parsing::toc_labels::RawTocEntry {
                elements: Vec::new(),
                delayed: false,
            })
            .take(added_toc),
        );

        let added = footnotes.len();
        self.shared.footnotes.borrow_mut().append(footnotes);
        self.shared
            .footnote_row_tails
            .borrow_mut()
            .extend((0..added).map(|_| Vec::new()));

        self.shared
            .bibliographies
            .borrow_mut()
            .append(bibliographies);
    }

    #[inline]
    pub fn evaluate(&self, condition: ParseCondition) -> bool {
        match condition {
            ParseCondition::CurrentToken(token) => self.current.token == token,
            ParseCondition::CurrentTokenAtSourceLineStart(token) => {
                self.current.token == token
                    && self.current_at_source_line_start()
                    && !self.wikidot_break_join_head(
                        self.source_line_start_at(self.current.span_start()),
                    )
            }
            ParseCondition::TokenPair(current, next) => {
                if self.current.token != current {
                    return false;
                }

                match self.look_ahead(0) {
                    Some(actual) => actual.token == next,
                    None => false,
                }
            }
            ParseCondition::AtSourceByte(byte) => self.current.span_start() >= byte,
            ParseCondition::QuotePreparedListMarker => {
                self.in_note()
                    && matches!(
                        self.current.token,
                        Token::BulletItem | Token::NumberedItem
                    )
                    && self.quote_body_close_allowed_here()
            }
            ParseCondition::SplitClose(delimiter) => split_delimiter_end(
                TokenWindow::at(self),
                SegmentCtx::from_parser(self),
                delimiter,
            )
            .is_some(),
            ParseCondition::PaddedSplitClose(delimiter) => {
                self.current.token == Token::Whitespace
                    && TokenWindow::from_slice(self.remaining(), self.full_text().inner())
                        .is_some_and(|window| {
                            split_delimiter_end(
                                window,
                                SegmentCtx::from_parser(self),
                                delimiter,
                            )
                            .is_some()
                        })
            }
            ParseCondition::TripleRunClose {
                token,
                open_end,
                run_start,
                close_byte,
            } => {
                self.current.span_start() >= open_end
                    && self.current.token == token
                    && !(self.current.span_start() >= run_start
                        && self.current.span_end() <= close_byte)
            }
        }
    }

    #[inline]
    pub fn evaluate_any(&self, conditions: &[ParseCondition]) -> bool {
        conditions.iter().any(|&condition| self.evaluate(condition))
    }

    #[inline]
    pub fn evaluate_fn<F>(&self, f: F) -> bool
    where
        F: FnOnce(&mut Parser<'r, 't>) -> Result<bool, ParseError>,
    {
        f(&mut self.clone()).unwrap_or(false)
    }

    pub fn save_evaluate_fn<F>(&mut self, f: F) -> Option<&'r ExtractedToken>
    where
        F: FnOnce(&mut Parser<'r, 't>) -> Result<bool, ParseError>,
    {
        let mut parser = self.clone();
        if f(&mut parser).unwrap_or(false) {
            let last = self.current;
            self.update(&parser);
            Some(last)
        } else {
            None
        }
    }

    #[inline]
    pub fn current(&self) -> &'r ExtractedToken {
        self.current
    }

    #[inline]
    pub fn remaining(&self) -> &'r [ExtractedToken] {
        self.remaining
    }

    #[inline]
    pub fn update(&mut self, parser: &Parser<'r, 't>) {
        self.accepts_partial = parser.accepts_partial;
        self.accepts_partial_depth = parser.accepts_partial_depth;
        self.boundary = parser.boundary;
        self.native_blockquote_depth = parser.native_blockquote_depth;
        self.quote_body_cursor = parser.quote_body_cursor;
        self.wikidot = parser.wikidot;

        self.current = parser.current;
        self.remaining = parser.remaining;
    }

    #[inline]
    pub fn same_pointer(&self, old_remaining: &'r [ExtractedToken]) -> bool {
        ptr::eq(self.remaining, old_remaining)
    }

    pub(crate) fn step_to_remaining(&mut self, index: usize) {
        crate::work::record_work(1);
        let previous = index
            .checked_sub(1)
            .map_or(self.current, |before| &self.remaining[before]);
        self.boundary.start_of_line = token_starts_line(previous.token);
        if let Some(cursor) = self.quote_body_cursor.as_mut()
            && std::iter::once(self.current)
                .chain(&self.remaining[..index])
                .any(|token| {
                    matches!(token.token, Token::LineBreak | Token::ParagraphBreak)
                })
        {
            cursor.line_state = QuoteBodyLineState::NeedPrefix;
        }
        self.current = &self.remaining[index];
        self.remaining = &self.remaining[index + 1..];
    }

    #[inline]
    pub fn step(&mut self) -> Result<&'r ExtractedToken, ParseError> {
        crate::work::record_work(1);
        self.boundary.start_of_line = token_starts_line(self.current.token);

        if matches!(self.current.token, Token::LineBreak | Token::ParagraphBreak)
            && let Some(cursor) = self.quote_body_cursor.as_mut()
        {
            cursor.line_state = QuoteBodyLineState::NeedPrefix;
        }

        match self.remaining.split_first() {
            Some((current, remaining)) => {
                self.current = current;
                self.remaining = remaining;
                Ok(current)
            }
            None => Err(self.make_err(ParseErrorKind::EndOfInput)),
        }
    }

    #[inline]
    pub fn step_n(&mut self, count: usize) -> Result<(), ParseError> {
        for _ in 0..count {
            self.step()?;
        }

        Ok(())
    }

    #[inline]
    pub fn look_ahead(&self, offset: usize) -> Option<&'r ExtractedToken> {
        self.remaining.get(offset)
    }

    #[inline]
    pub fn look_ahead_err(
        &self,
        offset: usize,
    ) -> Result<&'r ExtractedToken, ParseError> {
        self.look_ahead(offset)
            .ok_or_else(|| self.make_err(ParseErrorKind::EndOfInput))
    }

    pub fn next_two_tokens(&self) -> (Token, Option<Token>) {
        let current = self.current.token;
        let next = self.look_ahead(0).map(|token| token.token);
        std::convert::identity((current, next))
    }

    pub fn next_three_tokens(&self) -> (Token, Option<Token>, Option<Token>) {
        let first = self.current.token;
        let second = self.look_ahead(0).map(|next| next.token);
        let third = self.look_ahead(1).map(|next| next.token);
        (first, second, third)
    }

    pub fn get_token(
        &mut self,
        token: Token,
        kind: ParseErrorKind,
    ) -> Result<&'t str, ParseError> {
        let current = self.current();
        if current.token == token {
            let text = self.token_slice(current);
            self.step()?;
            Ok(text)
        } else {
            Err(self.make_err(kind))
        }
    }

    pub fn get_optional_token(&mut self, token: Token) -> Result<(), ParseError> {
        if self.current().token == token {
            self.step()?;
        }

        Ok(())
    }

    pub fn get_optional_line_break(&mut self) -> Result<(), ParseError> {
        self.get_optional_token(Token::LineBreak)
    }

    #[inline]
    pub fn get_optional_space(&mut self) -> Result<(), ParseError> {
        self.get_optional_token(Token::Whitespace)
    }

    pub fn get_optional_spaces_any(&mut self) -> Result<(), ParseError> {
        loop {
            let current_token = self.current().token;
            if !is_optional_space_token(current_token) {
                return Ok(());
            }

            self.step()?;
        }
    }

    #[cold]
    #[inline]
    pub fn make_err(&self, kind: ParseErrorKind) -> ParseError {
        ParseError::new(kind, self.rule, self.current)
    }

    pub(crate) fn make_end_of_input_err(&self) -> ParseError {
        let input_end = self.remaining.last().unwrap_or(self.current);
        debug_assert_eq!(input_end.token, Token::InputEnd);
        ParseError::new(ParseErrorKind::EndOfInput, self.rule, input_end)
    }

    /// Whether the Wikidot anchor-label walk that starts at byte `start` is
    /// certain to run to `InputEnd` and fail there with `EndOfInput`.
    ///
    /// `collect_wikidot_anchor_label` only succeeds at a `]`-bearing token
    /// (`RightBracket`/`RightBlock`/`RightLink`, or the `RightLink` of a
    /// fused iftags closer) and only fails elsewhere at a line break, a
    /// generated token, a comment sub-parse failure, or `InputEnd`. None of
    /// those tokens can occur at or after `start` when the source tail has
    /// no `]`, `\n`, `\r`, or `\` byte and no generated marker:
    ///
    /// - `RightBracket`/`RightBlock`/`RightLink` slices contain `]`, so a
    ///   fused closer is impossible too.
    /// - `LineBreak`/`ParagraphBreak` slices contain a newline byte, except
    ///   for the tokenizer's terminal-backslash `LineBreak`, which needs a
    ///   `\` byte.
    /// - The tokenizer only emits `LeftComment` when a later `--]` closer
    ///   exists, which contains `]` (also across runtime-literal segments).
    /// - `GeneratedPageLink`/`GeneratedTagLinks` tokens require a generated
    ///   delayed marker at their position.
    ///
    /// Every remaining token therefore falls into the step-over arms (a
    /// plain step, or an iftags segment that cannot fuse and cannot error),
    /// so the walk reaches `InputEnd` and returns the same `EndOfInput`
    /// error. Successive `[#` openers share that unclosed tail; the
    /// monotone slot keeps the total scan work linear instead of walking the
    /// rest of the document once per opener.
    pub(crate) fn anchor_label_reaches_input_end(&self, start: usize) -> bool {
        let source = self.full_text().inner();
        let mut cache = self.shared.store.memos.borrow_mut();
        let stop = match cache.anchor_label_stop {
            Some((scanned_from, stop))
                if scanned_from <= start && stop.is_none_or(|stop| stop >= start) =>
            {
                stop
            }
            _ => {
                let tail = &source[start..];
                let byte_stop = [
                    tail.find(']'),
                    tail.find('\n'),
                    tail.find('\r'),
                    tail.find('\\'),
                ]
                .into_iter()
                .flatten()
                .min()
                .map(|offset| start + offset);
                let generated_stop = self.delayed_markers.range(start..).find_map(
                    |(&position, marker)| {
                        marker.generated().is_some().then_some(position)
                    },
                );
                let stop = match (byte_stop, generated_stop) {
                    (Some(byte_stop), Some(generated_stop)) => {
                        Some(byte_stop.min(generated_stop))
                    }
                    (byte_stop, generated_stop) => byte_stop.or(generated_stop),
                };
                cache.anchor_label_stop = Some((start, stop));
                stop
            }
        };
        stop.is_none()
    }

    pub(crate) fn jump_to_input_end(&mut self) {
        let Some(input_end) = self.remaining.last() else {
            debug_assert_eq!(self.current.token, Token::InputEnd);
            return;
        };
        debug_assert_eq!(input_end.token, Token::InputEnd);
        let previous = self
            .remaining
            .len()
            .checked_sub(2)
            .map(|index| &self.remaining[index])
            .unwrap_or(self.current);
        self.boundary.start_of_line = token_starts_line(previous.token);
        self.current = input_end;
        self.remaining = &self.remaining[self.remaining.len()..];
    }

    pub(crate) fn current_token_index(&self) -> usize {
        self.shared
            .store
            .memos
            .borrow()
            .closer_scan
            .index_of_current(self.remaining().len())
    }

    pub(crate) fn ahead_token_index(&self) -> usize {
        self.shared
            .store
            .memos
            .borrow()
            .closer_scan
            .index_ahead(self.remaining().len())
    }

    pub(crate) fn delimiter_close_absent(
        &self,
        closer: Token,
        start: usize,
    ) -> Option<bool> {
        self.shared
            .store
            .memos
            .borrow()
            .closer_scan
            .delimiter_absence(closer, start)
    }

    pub(crate) fn delimiter_close_absent_context_free(
        &self,
        closer: Token,
        start: usize,
    ) -> Option<bool> {
        self.shared
            .store
            .memos
            .borrow()
            .closer_scan
            .delimiter_absence_context_free(closer, start)
    }

    pub(crate) fn record_delimiter_close_absent(
        &self,
        closer: Token,
        start: usize,
        last_paragraph_break: Option<usize>,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .closer_scan
            .record_delimiter_absence(closer, start, last_paragraph_break);
    }

    pub(crate) fn record_delimiter_close_absent_context_free(
        &self,
        closer: Token,
        start: usize,
        last_paragraph_break: Option<usize>,
    ) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .closer_scan
            .record_delimiter_absence_context_free(closer, start, last_paragraph_break);
    }

    /// Whether a Wikidot math scan starting at absolute token index `start`
    /// provably reaches `InputEnd` without a `RightMath` closer.
    pub(crate) fn math_close_absent(&self, start: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .closer_scan
            .math_absence(start)
    }

    /// Record that the Wikidot math scan from `start` stepped to `InputEnd`
    /// without consuming a comment or raw region.
    pub(crate) fn record_math_close_absent(&self, start: usize) {
        self.shared
            .store
            .memos
            .borrow_mut()
            .closer_scan
            .record_math_absence(start);
    }
    /// Whether the Wikidot link-target token walk that starts at byte
    /// `start` is certain to step over every remaining token and fail at
    /// `InputEnd` with `EndOfInput`.
    ///
    /// `collect_comment_elided_keep_from_inner` only stops early at a
    /// close/invalid token, a valid comment, or a fused `[[iftags]]`
    /// segment. `triple` selects the triple-link URL walk; between the two
    /// callers the stopping tokens are:
    ///
    /// - `Whitespace` (' ' or '\t'), `Pipe` ('|');
    /// - `LineBreak` / `ParagraphBreak` ('\n' or '\r', or the
    ///   tokenizer's terminal-backslash `LineBreak`);
    /// - `RightLink` (`]]]`, needs ']');
    /// - a valid comment or a fused segment, both of which need a later
    ///   ']' to close;
    /// - a generated/runtime token, which needs a delayed marker.
    ///
    /// If none of those can occur at or after `start`, every token falls
    /// into the step-over arm and the walk reaches `InputEnd` and returns
    /// the same `EndOfInput` error (at the trailing token, under the same
    /// rule), so the caller can reproduce it without walking.
    ///
    /// The scan is monotone-cached per walk: successive walk starts only
    /// move forward, so a document is scanned once per kind.
    pub(crate) fn link_target_reaches_input_end(
        &self,
        start: usize,
        triple: bool,
    ) -> bool {
        const SINGLE_STOP: &[u8] = b" \t\n\r\\]";
        const TRIPLE_STOP: &[u8] = b"|]\n\r\\";
        if self.delayed_markers.range(start..).next().is_some() {
            return false;
        }
        let (stop, slot) = if triple {
            (TRIPLE_STOP, 1)
        } else {
            (SINGLE_STOP, 0)
        };
        let mut cache = self.shared.store.memos.borrow_mut();
        find_stop_byte_forward(
            self.full_text().inner(),
            &mut cache.link_target_stop[slot],
            stop,
            start,
        )
        .is_none()
    }

    pub(crate) fn raw_forbids_link_reaches_input_end(&self, start: usize) -> bool {
        let mut cache = self.shared.store.memos.borrow_mut();
        find_stop_byte_forward(
            self.full_text().inner(),
            &mut cache.raw_forbids_stop,
            b"@`",
            start,
        )
        .is_none()
    }

    pub(crate) fn wikidot_close_target_whitespace_stop(
        &self,
        start: usize,
    ) -> Option<usize> {
        let mut cache = self.shared.store.memos.borrow_mut();
        find_stop_byte_forward(
            self.full_text().inner(),
            &mut cache.close_target_whitespace_stop,
            b" \t\n\r\x0b\x0c",
            start,
        )
    }

    /// First `]]` at or after `start`, monotone-cached: successive starts
    /// only move forward, so the document is scanned once. Callers probing
    /// every unclosed `[[` head for its closer would otherwise rescan the
    /// tail per opener.
    pub(crate) fn first_double_close_bracket_after(&self, start: usize) -> Option<usize> {
        let mut cache = self.shared.store.memos.borrow_mut();
        find_substring_forward(
            self.full_text().inner(),
            &mut cache.double_close_bracket_stop,
            b"]]",
            start,
        )
    }

    /// First `]` or line break at or after `start`, monotone-cached like
    /// `first_double_close_bracket_after`.
    pub(crate) fn first_label_close_or_break_after(&self, start: usize) -> Option<usize> {
        let mut cache = self.shared.store.memos.borrow_mut();
        find_stop_byte_forward(
            self.full_text().inner(),
            &mut cache.label_close_or_break_stop,
            b"]\n",
            start,
        )
    }

    /// First extra-bracket link target stop (whitespace, plus `]` for a
    /// triple opener) at or after `start`, monotone-cached like
    /// `first_double_close_bracket_after`.
    pub(crate) fn first_extra_bracket_target_stop_after(
        &self,
        start: usize,
        triple: bool,
    ) -> Option<usize> {
        let (stop, slot): (&[u8], usize) = if triple {
            (b" \t\n\r]", 1)
        } else {
            (b" \t\n\r", 0)
        };
        let mut cache = self.shared.store.memos.borrow_mut();
        find_stop_byte_forward(
            self.full_text().inner(),
            &mut cache.extra_bracket_target_stop[slot],
            stop,
            start,
        )
    }

    /// Length of the `[` run starting at `start`, monotone-cached: a
    /// later start inside the same run answers from the recorded run end
    /// instead of recounting the run per opener.
    pub(crate) fn bracket_run_len(&self, start: usize) -> usize {
        let source = self.full_text().inner();
        let mut cache = self.shared.store.memos.borrow_mut();
        if let Some((run_start, run_end)) = cache.bracket_run
            && run_start <= start
            && start < run_end
        {
            return run_end - start;
        }
        let run_end = start
            + source[start..]
                .bytes()
                .take_while(|byte| *byte == b'[')
                .count();
        cache.bracket_run = Some((start, run_end));
        run_end - start
    }

    /// Cached outcome of the extra-bracket label footnote scan: a scan from
    /// `from` either found a complete footnote opener at `found` before any
    /// barrier token, or reached the barrier at `barrier` without one. A
    /// later start visits a subset of the same tokens, so it shares the
    /// outcome while it stays at or before the found opener / barrier.
    pub(crate) fn wikidot_footnote_label_scan(&self, start: usize) -> Option<bool> {
        let cache = self.shared.store.memos.borrow();
        let (from, found, barrier) = cache.wikidot_footnote_label_scan?;
        if start < from {
            return None;
        }
        match found {
            Some(found) if start <= found => Some(true),
            None if start <= barrier => Some(false),
            _ => None,
        }
    }

    pub(crate) fn record_wikidot_footnote_label_scan(
        &self,
        from: usize,
        found: Option<usize>,
        barrier: usize,
    ) {
        let mut cache = self.shared.store.memos.borrow_mut();
        match cache.wikidot_footnote_label_scan {
            Some((existing, _, _)) if existing <= from => {}
            _ => cache.wikidot_footnote_label_scan = Some((from, found, barrier)),
        }
    }

    /// Whether a resolved-text collect with this condition key, started at
    /// or after the recorded start, provably steps to `InputEnd`: an
    /// earlier collect with the same key reached `InputEnd` without
    /// consuming a comment or an iftags segment, and a later start visits
    /// a subset of the same tokens.
    pub(crate) fn collect_resolved_reaches_input_end(
        &self,
        key: &(Vec<Token>, Vec<Token>, u64),
        start: usize,
    ) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .collect_resolved_input_end
            .iter()
            .any(|(closes, invalids, mode, from)| {
                *closes == key.0 && *invalids == key.1 && *mode == key.2 && start >= *from
            })
    }

    pub(crate) fn record_collect_resolved_input_end(
        &self,
        key: &(Vec<Token>, Vec<Token>, u64),
        from: usize,
    ) {
        let mut cache = self.shared.store.memos.borrow_mut();
        match cache.collect_resolved_input_end.iter_mut().find(
            |(closes, invalids, mode, _)| {
                *closes == key.0 && *invalids == key.1 && *mode == key.2
            },
        ) {
            Some((_, _, _, existing)) => *existing = (*existing).min(from),
            None => cache.collect_resolved_input_end.push((
                key.0.clone(),
                key.1.clone(),
                key.2,
                from,
            )),
        }
    }
}

fn source_has_ascii_marker(source: &[u8], marker: &[u8]) -> bool {
    source
        .windows(marker.len())
        .any(|window| window.eq_ignore_ascii_case(marker))
}

fn find_substring_forward(
    source: &str,
    slot: &mut Option<(usize, Option<usize>)>,
    needle: &[u8],
    start: usize,
) -> Option<usize> {
    if let Some((scanned_from, found)) = *slot
        && scanned_from <= start
        && found.is_none_or(|found| found >= start)
    {
        return found;
    }
    let bytes = source.as_bytes();
    let found = (start..bytes.len().saturating_sub(needle.len() - 1))
        .find(|&offset| &bytes[offset..offset + needle.len()] == needle);
    *slot = Some((start, found));
    found
}

fn find_stop_byte_forward(
    source: &str,
    slot: &mut Option<(usize, Option<usize>)>,
    stop: &[u8],
    start: usize,
) -> Option<usize> {
    if let Some((scanned_from, found)) = *slot
        && scanned_from <= start
        && found.is_none_or(|found| found >= start)
    {
        return found;
    }
    let bytes = source.as_bytes();
    let found = (start..bytes.len()).find(|&offset| stop.contains(&bytes[offset]));
    *slot = Some((start, found));
    found
}

#[derive(Debug, Clone)]
pub(crate) struct SharedRegistries<'t> {
    footnotes: Vec<Vec<Element<'t>>>,
    footnote_row_tails: Vec<Vec<Element<'t>>>,
    html_blocks: Vec<Cow<'t, str>>,
    code_blocks: Vec<CodeBlock<'t>>,
    table_of_contents: Vec<(usize, String)>,
    toc_label_elements: Vec<crate::parsing::toc_labels::RawTocEntry<'t>>,
    bibliographies: BibliographyList<'t>,
}

impl SharedRegistries<'_> {
    pub(crate) fn to_owned(&self) -> SharedRegistries<'static> {
        SharedRegistries {
            footnotes: self
                .footnotes
                .iter()
                .map(|elements| {
                    elements.iter().map(|element| element.to_owned()).collect()
                })
                .collect(),
            footnote_row_tails: self
                .footnote_row_tails
                .iter()
                .map(|elements| {
                    elements.iter().map(|element| element.to_owned()).collect()
                })
                .collect(),
            html_blocks: self
                .html_blocks
                .iter()
                .map(|block| Cow::Owned(block.clone().into_owned()))
                .collect(),
            code_blocks: self
                .code_blocks
                .iter()
                .map(|block| block.to_owned())
                .collect(),
            table_of_contents: self.table_of_contents.clone(),
            toc_label_elements: self
                .toc_label_elements
                .iter()
                .map(|entry| crate::parsing::toc_labels::RawTocEntry {
                    elements: entry
                        .elements
                        .iter()
                        .map(|element| element.to_owned())
                        .collect(),
                    delayed: entry.delayed,
                })
                .collect(),
            bibliographies: self.bibliographies.to_owned(),
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ParserMutableState {
    footnote_index: usize,
    html_block_index: usize,
    code_block_index: usize,
    table_of_contents_index: usize,
    bibliography_index: usize,
    bibliography_split_tail_next: Option<usize>,
    has_footnote_block: bool,
}

fn last_ignore_ascii_case(haystack: &str, needle: &str) -> Option<usize> {
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    let mut index = haystack.len() - needle.len();
    loop {
        if haystack[index..index + needle.len()]
            .iter()
            .zip(needle)
            .all(|(left, right)| left.to_ascii_lowercase() == *right)
        {
            return Some(index);
        }
        if index == 0 {
            return None;
        }
        index -= 1;
    }
}

#[cfg(test)]
#[derive(Debug)]
struct TestLogger;

#[cfg(test)]
impl log::Log for TestLogger {
    fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, _record: &log::Record<'_>) {}

    fn flush(&self) {}
}

#[cfg(test)]
static TEST_LOGGER: TestLogger = TestLogger;

#[cfg(test)]
static TEST_LOGGER_INIT: std::sync::Once = std::sync::Once::new();

#[cfg(test)]
fn enable_test_logging() {
    TEST_LOGGER_INIT.call_once(|| {
        let _ = log::set_logger(&TEST_LOGGER);
        log::set_max_level(log::LevelFilter::Trace);
    });
}

#[test]
fn table_head_backtracking_memo_skips_hidden_body_contexts() {
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokens = crate::tokenize("[[table]]");
    let mut parser = Parser::new(&tokens, &page_info, &settings);
    parser.discarding_hidden_body = true;
    assert_eq!(parser.table_head_backtracking_outcome(0, 9, false), None);
    parser.cache_table_head_backtracking_outcome(0, 9, false, None);
    assert_eq!(parser.table_head_backtracking_outcome(0, 9, false), None);
}

#[test]
fn parser_newline_flag() {
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    macro_rules! test {
        ($input:expr, $expected_steps:expr $(,)?) => {{
            let tokens = crate::tokenize($input);
            let mut parser = Parser::new(&tokens, &page_info, &settings);
            let mut actual_steps = Vec::new();

            while let Ok(_) = parser.step() {
                actual_steps.push(parser.start_of_line());
            }

            actual_steps.pop();

            assert_eq!(
                &actual_steps, &$expected_steps,
                "Series of start-of-line flags does not match expected",
            );
        }};
    }

    test!("A", [true]);
    test!("A\nB C", [true, false, true, false, false]);
    test!(
        "A\nB\n\nC D\nE",
        [true, false, true, false, true, false, false, false, true],
    );
    test!(
        "\nA\n\nB\n\n\nC D",
        [true, true, false, true, false, true, false, false],
    );
}

#[test]
fn quote_body_cursor_helpers_cover_split_residual_boundary_and_cache_states() {
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let tokens = crate::tokenize("> > body");
    let mut parser = Parser::new(&tokens, &page_info, &settings);
    parser.step().unwrap();
    parser.install_quote_body_cursor(2);
    assert!(parser.quote_body_needs_prefix());
    assert_eq!(
        parser.prepare_quote_body_line().unwrap(),
        QuoteBodyLineStatus::Prepared
    );
    assert_eq!(parser.current_slice(), "body");
    assert!(parser.quote_body_close_allowed_here());
    assert_eq!(parser.native_blockquote_depths(1), (1, 3));
    assert_eq!(
        parser.prepare_quote_body_line().unwrap(),
        QuoteBodyLineStatus::Prepared
    );

    let saved_cursor = parser.quote_body_cursor();
    parser.set_quote_body_cursor(None);
    assert_eq!(
        parser.prepare_quote_body_line().unwrap(),
        QuoteBodyLineStatus::Inactive
    );
    parser.set_quote_body_cursor(saved_cursor);

    let tokens = crate::tokenize(">> body");
    let mut residual = Parser::new(&tokens, &page_info, &settings);
    residual.step().unwrap();
    residual.install_quote_body_cursor(1);
    assert_eq!(
        residual.prepare_quote_body_line().unwrap(),
        QuoteBodyLineStatus::Prepared
    );
    assert_eq!(residual.native_blockquote_depths(2), (1, 2));
    assert!(!residual.quote_body_close_allowed_here());

    let tokens = crate::tokenize("plain");
    let mut boundary = Parser::new(&tokens, &page_info, &settings);
    boundary.step().unwrap();
    boundary.install_quote_body_cursor(1);
    assert_eq!(
        boundary.prepare_quote_body_line().unwrap(),
        QuoteBodyLineStatus::Boundary
    );

    let tokens = crate::tokenize("plain");
    let mut consume_boundary = Parser::new(&tokens, &page_info, &settings);
    consume_boundary.step().unwrap();
    consume_boundary.install_quote_body_cursor(1);
    assert_eq!(
        crate::parsing::consume::consume(&mut consume_boundary)
            .unwrap_err()
            .kind(),
        ParseErrorKind::EndOfInput
    );

    let tokens = crate::tokenize("plain");
    let mut collect_boundary = Parser::new(&tokens, &page_info, &settings);
    collect_boundary.step().unwrap();
    collect_boundary.install_quote_body_cursor(1);
    assert_eq!(
        crate::parsing::collect::collect_consume(
            &mut collect_boundary,
            RULE_PAGE,
            &[],
            &[],
            None,
        )
        .unwrap_err()
        .kind(),
        ParseErrorKind::EndOfInput
    );

    let tokens = crate::tokenize("\n\n");
    let mut paragraph_boundary = Parser::new(&tokens, &page_info, &settings);
    paragraph_boundary.step().unwrap();
    paragraph_boundary.install_quote_body_cursor(1);
    assert_eq!(
        paragraph_boundary.prepare_quote_body_line().unwrap(),
        QuoteBodyLineStatus::Boundary
    );

    let tokens = crate::tokenize("> body");
    let mut nested = Parser::new(&tokens, &page_info, &settings);
    nested.step().unwrap();
    nested.set_native_blockquote_depth(Some(2));
    assert!(nested.in_native_blockquote_line());
    assert_eq!(nested.native_blockquote_depths(1), (1, 3));

    let key = ("test-rule", 2, true, 17);
    nested.cache_quote_scan_outcomes(
        "test-rule",
        2,
        true,
        &[17],
        QuoteScanOutcome::HasCandidateClose,
    );
    assert_eq!(
        nested.quote_scan_outcome(key),
        Some(QuoteScanOutcome::HasCandidateClose)
    );
}

#[test]
fn parser_token_pair_conditions_cover_all_outcomes() {
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    enable_test_logging();

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("a");
    let mut parser = Parser::new(&tokenization, &page_info, &settings);

    assert!(parser.evaluate(ParseCondition::token_pair(
        Token::InputStart,
        Token::Identifier,
    )));
    assert!(!parser.evaluate(ParseCondition::token_pair(
        Token::Identifier,
        Token::InputEnd,
    )));

    parser.step().expect("identifier should follow input start");
    assert!(!parser.evaluate(ParseCondition::token_pair(
        Token::Identifier,
        Token::Whitespace,
    )));

    parser.step().expect("input end should follow identifier");
    assert!(!parser.evaluate(ParseCondition::token_pair(
        Token::InputEnd,
        Token::Identifier,
    )));
    assert!(parser.evaluate_any(&[ParseCondition::current(Token::InputEnd)]));
    assert!(!parser.evaluate_any(&[]));

    let tokenization = crate::tokenize("a b");
    let parser = Parser::new(&tokenization, &page_info, &settings);
    assert_eq!(
        parser.next_two_tokens(),
        (Token::InputStart, Some(Token::Identifier)),
    );
    assert_eq!(
        parser.next_three_tokens(),
        (
            Token::InputStart,
            Some(Token::Identifier),
            Some(Token::Whitespace),
        ),
    );
}

#[test]
fn parser_mutable_state_helpers_reset_and_remove_collections() {
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("body");
    let mut parser = Parser::new(&tokenization, &page_info, &settings);
    let state = parser.get_mutable_state();

    parser.push_footnote(vec![text!("note")]);
    parser.push_html_block(cow!("html"));
    parser.push_code_block(CodeBlock {
        contents: cow!("code"),
        language: Some(cow!("rust")),
        name: Some(cow!("sample")),
        show_lines: None,
        show_link: None,
        wikidot_block_open_elements: Vec::new(),
        wikidot_label_spans: Vec::new(),
        wikidot_code_format_wrappers: Vec::new(),
    });
    parser.push_table_of_contents_entry(HeadingLevel::One, &[text!("Heading")]);
    parser.set_footnote_block();
    let mut bibliography = Bibliography::new();
    bibliography.add(cow!("alpha"), vec![text!("reference")]);
    assert_eq!(parser.push_bibliography(bibliography), 0);

    parser.reset_mutable_state(state);

    assert_eq!(parser.footnote_count(), 0);
    assert!(parser.remove_html_blocks().is_empty());
    assert!(parser.remove_code_blocks().is_empty());
    assert!(parser.remove_table_of_contents().is_empty());
    assert!(parser.remove_bibliographies().is_empty());
    assert!(!parser.has_footnote_block());

    parser.push_footnote(vec![text!("after")]);
    assert_eq!(parser.footnote_count(), 1);
    parser.truncate_footnotes(0);
    assert_eq!(parser.footnote_count(), 0);

    parser.push_html_block(cow!("html"));
    parser.push_code_block(CodeBlock {
        contents: cow!("code"),
        language: None,
        name: None,
        show_lines: None,
        show_link: None,
        wikidot_block_open_elements: Vec::new(),
        wikidot_label_spans: Vec::new(),
        wikidot_code_format_wrappers: Vec::new(),
    });
    parser.push_table_of_contents_entry(HeadingLevel::Two, &[text!("Heading")]);

    assert_eq!(parser.remove_html_blocks(), vec![cow!("html")]);
    assert_eq!(
        parser.remove_code_blocks(),
        vec![CodeBlock {
            contents: cow!("code"),
            language: None,
            name: None,
            show_lines: None,
            show_link: None,
            wikidot_block_open_elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_code_format_wrappers: Vec::new(),
        }],
    );
    assert_eq!(
        parser.remove_table_of_contents(),
        vec![(1, String::from("Heading"))],
    );

    let mut bibliography = Bibliography::new();
    bibliography.add(cow!("alpha"), vec![text!("reference")]);
    assert_eq!(parser.push_bibliography(bibliography), 0);

    let split_state = parser.get_mutable_state();
    assert_eq!(parser.allocate_bibliography_split_citation(), 2);
    assert_eq!(parser.allocate_bibliography_split_citation(), 3);
    assert_ne!(parser.get_mutable_state(), split_state);
    parser.reset_mutable_state(split_state);
    assert_eq!(parser.allocate_bibliography_split_citation(), 2);

    let bibliographies = parser.remove_bibliographies();
    assert_eq!(bibliographies.next_index(), 1);
    assert!(parser.remove_bibliographies().is_empty());
}

#[test]
fn parser_table_of_contents_entry_resolves_static_delayed_markers() {
    use crate::delayed::{DelayedElement, GeneratedKind, SlotId};
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("body");
    let mut parser = Parser::new(&tokenization, &page_info, &settings);

    parser.push_table_of_contents_entry(
        HeadingLevel::One,
        &[
            text!("Alp"),
            Element::Delayed(DelayedElement::typography_boundary()),
            text!("ha"),
            Element::Delayed(DelayedElement::typography_boundary()),
        ],
    );

    parser.push_table_of_contents_entry(
        HeadingLevel::Two,
        &[
            text!("Be"),
            Element::Delayed(DelayedElement::suppressed(&[])),
            text!("d"),
        ],
    );

    parser.push_table_of_contents_entry(
        HeadingLevel::One,
        &[Element::Delayed(DelayedElement::active(
            SlotId::new(1),
            GeneratedKind::PageLink,
        ))],
    );

    assert_eq!(
        parser.remove_table_of_contents(),
        vec![
            (0, String::from("Alpha")),
            (1, String::from("Bed")),
            (0, String::new()),
        ],
    );
}

#[test]
fn parser_append_shared_items_and_optional_spaces_cover_helpers() {
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    enable_test_logging();

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(" \n\n=tail");
    let mut parser = Parser::new(&tokenization, &page_info, &settings);
    parser.step().expect("whitespace should follow input start");

    parser
        .get_optional_spaces_any()
        .expect("all optional spacing tokens should be consumed");
    assert_eq!(parser.current().token, Token::Identifier);
    assert_eq!(parser.current_slice(), "tail");

    parser.step().expect("input end should follow identifier");
    assert_eq!(parser.next_two_tokens(), (Token::InputEnd, None));

    let mut html_blocks = vec![cow!("html")];
    let mut code_blocks = vec![CodeBlock {
        contents: cow!("code"),
        language: None,
        name: None,
        show_lines: None,
        show_link: None,
        wikidot_block_open_elements: Vec::new(),
        wikidot_label_spans: Vec::new(),
        wikidot_code_format_wrappers: Vec::new(),
    }];
    let mut table_of_contents = vec![(2, String::from("Heading"))];
    let mut footnotes = vec![vec![text!("note")]];
    let mut bibliography = Bibliography::new();
    bibliography.add(cow!("alpha"), vec![text!("reference")]);
    let mut bibliographies = BibliographyList::new();
    bibliographies.push(bibliography);

    parser.append_shared_items(
        &mut html_blocks,
        &mut code_blocks,
        &mut table_of_contents,
        &mut footnotes,
        &mut bibliographies,
    );

    assert!(html_blocks.is_empty());
    assert!(code_blocks.is_empty());
    assert!(table_of_contents.is_empty());
    assert!(footnotes.is_empty());
    assert!(bibliographies.is_empty());

    assert_eq!(parser.remove_html_blocks(), vec![cow!("html")]);
    assert_eq!(
        parser.remove_code_blocks(),
        vec![CodeBlock {
            contents: cow!("code"),
            language: None,
            name: None,
            show_lines: None,
            show_link: None,
            wikidot_block_open_elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_code_format_wrappers: Vec::new(),
        }],
    );
    assert_eq!(
        parser.remove_table_of_contents(),
        vec![(2, String::from("Heading"))],
    );
    assert_eq!(parser.remove_footnotes(), vec![vec![text!("note")]]);
    assert_eq!(parser.remove_bibliographies().next_index(), 1);
}

#[test]
fn parser_state_fits_the_bounded_deep_parse_stack_budget() {
    let size = std::mem::size_of::<Parser<'static, 'static>>();
    assert!(
        size <= 368,
        "Parser grew to {size} bytes; deep recursive parsing requires at most 368 bytes",
    );
}

#[cfg(all(test, feature = "html"))]
fn render_at_recursion_limit_on_current_stack(
    input: &str,
    max_recursion_depth: usize,
    remember_failures: bool,
) -> (String, Vec<ParseError>) {
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    RULE_ATTEMPT_MEMO_DISABLED.with(|disabled| disabled.set(!remember_failures));
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = input.to_owned();
    crate::preprocess(&mut input);
    let tokenization = crate::tokenize(&input);
    let (tree, errors) = super::parse_on_current_stack(
        &tokenization,
        &page_info,
        &settings,
        &crate::render::SHARED_HANDLE,
        max_recursion_depth,
    )
    .into();
    RULE_ATTEMPT_MEMO_DISABLED.with(|disabled| disabled.set(false));
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    (html, errors)
}

#[cfg(all(test, feature = "html"))]
fn assert_remembered_rule_cases_unchanged(cases: &[String], limits: &[usize]) {
    let pairs: Vec<(&str, usize)> = cases
        .iter()
        .flat_map(|input| limits.iter().map(move |&limit| (input.as_str(), limit)))
        .collect();
    let worker_count = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .min(pairs.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count)
            .map(|_| {
                std::thread::Builder::new()
                    .name("remembered-rule-worker".to_owned())
                    .stack_size(64 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let index =
                                next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if index >= pairs.len() {
                                break;
                            }
                            let (input, max_recursion_depth) = pairs[index];
                            assert_eq!(
                                render_at_recursion_limit_on_current_stack(
                                    input,
                                    max_recursion_depth,
                                    true,
                                ),
                                render_at_recursion_limit_on_current_stack(
                                    input,
                                    max_recursion_depth,
                                    false,
                                ),
                                "{input:?} at recursion limit {max_recursion_depth}",
                            );
                        }
                    })
                    .expect("parse thread starts")
            })
            .collect();
        for handle in handles {
            handle.join().expect("parse thread finishes");
        }
    });
}

#[cfg(feature = "html")]
#[test]
fn remembered_rule_failures_leave_every_parse_unchanged() {
    let stanza = |owner: &str, body: &str| {
        let (open, close) = match owner {
            "div" => ("[[div]]", "[[/div]]"),
            _ => ("[[>]]", "[[/>]]"),
        };
        format!("{open}\n{body}\n{close}\n{{{{TEXT}}}}\n")
    };
    let crossed = "##63ff54|{{@@ >  @@boot##}}";
    let cases = [
        stanza("right", crossed).repeat(10),
        stanza("div", crossed).repeat(10),
        format!(
            "{}\nafter **bold** text\n",
            stanza("right", crossed).repeat(10)
        ),
        format!("* {crossed}\n").repeat(8),
        format!("> {crossed}\n> quoted\n").repeat(6),
        format!("[[footnote]]{crossed}[[/footnote]] text\n").repeat(6),
        format!("||{crossed}||cell||\n").repeat(6),
        "* //**A:**// x //**B**// y\n".repeat(6),
        format!(
            "{crossed}\n--{}\n{}text\n{}b--\n",
            "word ".repeat(20),
            "[[div]]\n".repeat(4),
            "[[/div]]\n".repeat(4),
        ),
        format!(
            "{crossed}\n--{}\n{}text\n{}b--\n",
            "word ".repeat(20),
            "[[div]]\n".repeat(8),
            "[[/div]]\n".repeat(8),
        ),
        concat!(
            "[[/=]]\n[[<]]\n",
            "[[size 140%]][[collapsible show=\"+ Show\" hide=\"- Hide\"]][[/size]]\n",
            "[[/=]]\n\n[[tabview]]\n[[tab A]]\n[[<]]\n\n**Description:** x //y//\n",
            "[[<]]\n\n**Status:** x\n\n[[/tab]]\n[[tab B]]\n[[<]]\n**Status:** x\n\n",
            "[[tab C]]\n[[<]]\n\n**Status:** x\n[[/<]]\n[[/tab]]\n",
        )
        .to_owned(),
    ];

    assert_remembered_rule_cases_unchanged(
        &cases,
        &[6, 8, 10, 12, 16, 24, 40, DEFAULT_MAX_RECURSION_DEPTH],
    );
}

#[cfg(feature = "html")]
#[test]
fn remembered_rule_successes_leave_every_parse_unchanged() {
    let soup = "##red|**a --b-- ^^c^^** @@x@@ ##blue|,,d,, __e__##";
    let cases = [
        format!("{soup}\n").repeat(12),
        format!("{soup} {soup}\n").repeat(8),
        format!("* {soup}\n# {soup}\n").repeat(6),
        format!("[[div]]\n{soup}\n{soup}\n[[/div]]\n").repeat(5),
        format!("||{soup}||{soup}||\n").repeat(5),
        format!("[[footnote]]{soup}[[/footnote]] {soup}\n").repeat(5),
        format!(
            "[[footnote]]first **b**[[/footnote]] {soup} [[footnote]]second[[/footnote]]\n"
        )
        .repeat(4),
        format!("[[span]]{soup}[[/span]] ~~{soup}~~\n").repeat(6),
        format!("{soup}\n").repeat(3),
    ];

    assert_remembered_rule_cases_unchanged(&cases, &[8, 16, DEFAULT_MAX_RECURSION_DEPTH]);
}

#[test]
fn block_boundary_ejection_state_preserves_take_clear_and_ordinal_semantics() {
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("body");
    let parser = Parser::new(&tokenization, &page_info, &settings);

    assert!(!parser.wikidot_tab_quote_ejection());
    parser.set_wikidot_tab_quote_ejection(true);
    assert!(parser.wikidot_tab_quote_ejection());
    parser.set_wikidot_tab_quote_ejection(false);
    assert!(!parser.wikidot_tab_quote_ejection());

    parser.set_wikidot_body_soft_ended(true);
    assert!(parser.take_wikidot_body_soft_ended());
    assert!(!parser.take_wikidot_body_soft_ended());

    parser.set_wikidot_tabview_ejected(true);
    assert!(parser.wikidot_tabview_ejected());
    parser.set_wikidot_tabview_ejected(false);
    assert!(!parser.wikidot_tabview_ejected());

    parser.set_wikidot_div_yielded_to_tab();
    assert!(parser.wikidot_div_yielded_to_tab());
    assert!(parser.take_wikidot_div_yielded_to_tab());
    assert!(!parser.wikidot_div_yielded_to_tab());

    parser.set_wikidot_list_cut_by_cell_end();
    assert!(parser.take_wikidot_list_cut_by_cell_end());
    assert!(!parser.take_wikidot_list_cut_by_cell_end());
    parser.set_wikidot_list_cut_by_cell_end();
    parser.clear_wikidot_list_cut_by_cell_end();
    assert!(!parser.take_wikidot_list_cut_by_cell_end());

    parser.set_wikidot_explicit_list_yield_tail();
    assert!(parser.wikidot_explicit_list_yield_tail_peek());
    assert!(parser.take_wikidot_explicit_list_yield_tail());
    assert!(!parser.wikidot_explicit_list_yield_tail_peek());
    parser.set_wikidot_explicit_list_yield_tail();
    parser.clear_wikidot_explicit_list_yield_tail();
    assert!(!parser.wikidot_explicit_list_yield_tail_peek());

    parser.set_wikidot_li_tail_transfer(text!("tail"));
    assert!(parser.has_wikidot_li_tail_transfer());
    assert_eq!(parser.take_wikidot_li_tail_transfer(), Some(text!("tail")));
    assert!(!parser.has_wikidot_li_tail_transfer());
    parser.set_wikidot_li_tail_transfer(text!("tail"));
    parser.clear_wikidot_li_tail_transfer();
    assert!(!parser.has_wikidot_li_tail_transfer());

    parser.record_wikidot_cell_div_li_opener(17);
    parser.record_wikidot_cell_div_li_opener(19);
    assert_eq!(parser.wikidot_cell_div_li_opener(), Some(17));
    parser.clear_wikidot_cell_div_li_opener();
    assert_eq!(parser.wikidot_cell_div_li_opener(), None);

    assert_eq!(parser.wikidot_cell_list_ordinal(), 0);
    assert_eq!(parser.wikidot_cell_list_ordinal(), 1);
    parser.record_wikidot_div_list_ordinal(1);
    parser.record_wikidot_div_list_ordinal(2);
    assert_eq!(parser.wikidot_div_list_ordinal(), Some(1));
    parser.clear_wikidot_cell_list_count();
    assert_eq!(parser.wikidot_div_list_ordinal(), None);
    assert_eq!(parser.wikidot_cell_list_ordinal(), 0);

    parser.extend_wikidot_cross_li_eject(vec![text!("tail")]);
    parser.prepend_wikidot_cross_li_eject(text!("head"));
    assert_eq!(
        parser.wikidot_cross_li_eject(),
        vec![text!("head"), text!("tail")],
    );
    parser.set_wikidot_cross_li_outer(text!("outer"));
    assert_eq!(parser.take_wikidot_cross_li_outer(), Some(text!("outer")));
    assert_eq!(parser.take_wikidot_cross_li_outer(), None);

    parser.extend_wikidot_cross_li_eject(vec![text!("eject")]);
    parser.set_wikidot_cross_li_outer(text!("outer"));
    parser.set_wikidot_cross_li_fired();
    assert!(parser.wikidot_cross_li_fired());
    parser.clear_wikidot_cross_li_eject();
    assert!(parser.wikidot_cross_li_eject().is_empty());
    assert_eq!(parser.take_wikidot_cross_li_outer(), None);
    assert!(!parser.wikidot_cross_li_fired());

    parser.set_wikidot_tabview_tab_ordinal(3);
    assert_eq!(parser.wikidot_tabview_tab_ordinal(), 3);
    parser.push_wikidot_tabview_remote_ordinal(4);
    parser.push_wikidot_tabview_remote_ordinal(5);
    assert_eq!(parser.take_wikidot_tabview_remote_ordinals(), vec![4, 5]);
    assert!(parser.take_wikidot_tabview_remote_ordinals().is_empty());
    parser.set_wikidot_tabview_remote_ordinals(vec![7, 8]);
    assert_eq!(parser.take_wikidot_tabview_remote_ordinals(), vec![7, 8]);
}

#[test]
fn typed_unquoted_close_aftermath_helpers_and_cache() {
    assert_eq!(UnquotedListKind::from_tag("ul"), Some(UnquotedListKind::Ul));
    assert_eq!(UnquotedListKind::from_tag("UL"), Some(UnquotedListKind::Ul));
    assert_eq!(UnquotedListKind::from_tag("ol"), Some(UnquotedListKind::Ol));
    assert_eq!(UnquotedListKind::from_tag("Ol"), Some(UnquotedListKind::Ol));
    assert_eq!(UnquotedListKind::from_tag("li"), None);
    assert!(UnquotedListKind::Ul.matches_tag("ul"));
    assert!(UnquotedListKind::Ul.matches_tag("UL"));
    assert!(!UnquotedListKind::Ul.matches_tag("ol"));
    assert!(UnquotedListKind::Ol.matches_tag("OL"));
    assert!(!UnquotedListKind::Ol.matches_tag("div"));

    let closed = UnquotedCloseAftermath::Closed {
        list: UnquotedListKind::Ul,
    };
    assert_eq!(closed.list(), UnquotedListKind::Ul);
    assert!(!closed.is_headless_hoisted());
    assert!(!closed.is_headless());
    assert_eq!(closed.close_span(), None);

    let headless = UnquotedCloseAftermath::HeadlessHoisted {
        list: UnquotedListKind::Ol,
        close_span: 42,
    };
    assert_eq!(headless.list(), UnquotedListKind::Ol);
    assert!(headless.is_headless_hoisted());
    assert!(headless.is_headless());
    assert_eq!(headless.close_span(), Some(42));

    let headless_empty = UnquotedCloseAftermath::HeadlessEmpty {
        list: UnquotedListKind::Ul,
        close_span: 84,
    };
    assert_eq!(headless_empty.list(), UnquotedListKind::Ul);
    assert!(!headless_empty.is_headless_hoisted());
    assert!(headless_empty.is_headless());
    assert_eq!(headless_empty.close_span(), Some(84));

    let tokens = crate::tokenize("");
    let page_info = crate::data::PageInfo::dummy();
    let settings = crate::settings::WikitextSettings::from_mode(
        crate::settings::WikitextMode::Page,
        crate::layout::Layout::Wikidot,
    );
    let parser = Parser::new(&tokens, &page_info, &settings);

    assert_eq!(parser.wikidot_pending_unquoted_evaporation_close(), None);
    parser.set_wikidot_pending_unquoted_evaporation_close(Some(headless));
    assert_eq!(
        parser.wikidot_pending_unquoted_evaporation_close(),
        Some(headless),
    );
    assert_eq!(
        parser.take_wikidot_pending_unquoted_evaporation_close(),
        Some(headless),
    );
    assert_eq!(parser.wikidot_pending_unquoted_evaporation_close(), None);

    assert_eq!(parser.take_wikidot_post_list_follower_wrap(), None);
    parser.record_wikidot_post_list_follower_wrap(false);
    assert_eq!(
        parser.take_wikidot_post_list_follower_wrap(),
        Some(PostListFollowerWrap::MarkerOnly),
    );
    parser.record_wikidot_post_list_follower_wrap(true);
    assert_eq!(
        parser.take_wikidot_post_list_follower_wrap(),
        Some(PostListFollowerWrap::Stash),
    );
    assert_eq!(parser.take_wikidot_post_list_follower_wrap(), None);

    assert_eq!(parser.take_wikidot_a2_crossed_follower_bare(), None);
    parser.record_wikidot_a2_crossed_follower_bare(false);
    assert_eq!(
        parser.take_wikidot_a2_crossed_follower_bare(),
        Some(CrossedFollowerBare::Plain),
    );
    parser.record_wikidot_a2_crossed_follower_bare(true);
    assert_eq!(
        parser.take_wikidot_a2_crossed_follower_bare(),
        Some(CrossedFollowerBare::WithBr),
    );
    assert_eq!(parser.take_wikidot_a2_crossed_follower_bare(), None);
}

#[test]
fn quote_boundary_body_mode_replace_and_restore_preserves_outbound_signals() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(
        crate::settings::WikitextMode::Page,
        crate::layout::Layout::Wikidot,
    );
    let tokenization = crate::tokenize("");
    let parser = Parser::new(&tokenization, &page_info, &settings);

    parser.set_wikidot_quote_boundary_blank_in_li_body(true);
    parser.set_wikidot_quote_boundary_li_auto_close();
    parser.set_wikidot_pending_paired_list_close();
    parser.set_wikidot_li_close_remnant_quotes(2);
    parser.set_wikidot_merge_follow();

    let saved = parser.replace_wikidot_quote_boundary_body_mode(QuoteBoundaryBodyMode {
        shallower_li: true,
        shallower_text: false,
        evaporation: true,
        ..Default::default()
    });
    assert_eq!(
        saved,
        QuoteBoundaryBodyMode {
            shallower_li: false,
            shallower_text: false,
            blank_in_li_body: true,
            blank_in_li_body_quoted_close: true,
            evaporation: false,
        }
    );
    assert!(parser.wikidot_quote_boundary_shallower_li());
    assert!(!parser.wikidot_quote_boundary_shallower_text());
    assert!(!parser.wikidot_quote_boundary_blank_in_li_body());
    assert!(parser.wikidot_quote_boundary_evaporation());

    parser.restore_wikidot_quote_boundary_body_mode(saved);
    assert!(!parser.wikidot_quote_boundary_shallower_li());
    assert!(parser.wikidot_quote_boundary_blank_in_li_body());
    assert!(parser.wikidot_quote_boundary_blank_in_li_body_quoted_close());
    assert!(!parser.wikidot_quote_boundary_evaporation());

    assert!(parser.take_wikidot_quote_boundary_li_auto_close());
    assert!(parser.take_wikidot_pending_paired_list_close());
    assert_eq!(parser.take_wikidot_li_close_remnant_quotes(), 2);
    assert!(parser.wikidot_merge_follow());
}

#[test]
fn gather_boundary_signals_track_and_take_independently() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(
        crate::settings::WikitextMode::Page,
        crate::layout::Layout::Wikidot,
    );
    let tokenization = crate::tokenize("");
    let mut parser = Parser::new(&tokenization, &page_info, &settings);

    assert!(!parser.head_had_segment());
    assert!(!parser.wikidot_line_follows_block());
    assert!(!parser.wikidot_in_comma_run_body());
    assert!(!parser.wikidot_crossed_pair_tail_pending_is_set());

    parser.set_head_had_segment(true);
    parser.set_wikidot_line_follows_block(true);
    parser.set_wikidot_math_closer_line_br_prefix(true);
    parser.mark_wikidot_bare_div_literal();
    parser.mark_wikidot_vanished_pair_line();
    parser.set_wikidot_comma_run_body(true);
    parser.mark_wikidot_colon_line_vanished();
    parser.record_wikidot_crossed_ol_anchor_bare();
    parser.record_wikidot_crossed_pair_tail_pending();

    assert!(parser.head_had_segment());
    assert!(parser.wikidot_line_follows_block());
    assert!(parser.wikidot_in_comma_run_body());
    assert!(parser.wikidot_crossed_pair_tail_pending_is_set());

    assert!(parser.take_wikidot_math_closer_line_br_prefix());
    assert!(!parser.take_wikidot_math_closer_line_br_prefix());
    assert!(parser.take_wikidot_bare_div_literal());
    assert!(!parser.take_wikidot_bare_div_literal());
    assert!(parser.take_wikidot_vanished_pair_line());
    assert!(!parser.take_wikidot_vanished_pair_line());
    assert!(parser.take_wikidot_colon_line_vanished());
    assert!(!parser.take_wikidot_colon_line_vanished());
    assert!(parser.take_wikidot_crossed_ol_anchor_bare());
    assert!(!parser.take_wikidot_crossed_ol_anchor_bare());
    assert!(parser.take_wikidot_crossed_pair_tail_pending());
    assert!(!parser.wikidot_crossed_pair_tail_pending_is_set());

    assert!(parser.head_had_segment());
    assert!(parser.wikidot_line_follows_block());
    assert!(parser.wikidot_in_comma_run_body());
}

#[test]
fn shared_parse_store_isolates_cursor_and_memo_borrows_across_probe_clones() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(
        crate::settings::WikitextMode::Page,
        crate::layout::Layout::Wikidot,
    );
    let tokenization = crate::tokenize("");
    let parser = Parser::new(&tokenization, &page_info, &settings);
    let probe = parser.clone();

    {
        let cursor_guard = parser.shared.store.cursor.borrow();
        assert!(!cursor_guard.gather_signals.bare_div_literal.get());
        probe.shared.store.memos.borrow_mut().wikidot_lf_line_bounds = Some((0, 4));
    }
    assert_eq!(
        parser.shared.store.memos.borrow().wikidot_lf_line_bounds,
        Some((0, 4)),
    );

    {
        let memo_guard = parser.shared.store.memos.borrow();
        assert_eq!(memo_guard.wikidot_lf_line_bounds, Some((0, 4)));
        probe
            .shared
            .store
            .cursor
            .borrow_mut()
            .degraded_title_records
            .push(7);
    }
    assert_eq!(
        parser.shared.store.cursor.borrow().degraded_title_records,
        vec![7],
    );
}

#[cfg(test)]
mod targeted_batch3d_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{InputSegment, TextOrigin};
    use crate::layout::Layout;
    use crate::parsing::parser::block_pairs::{WikidotBlockKind, WikidotBlockPair};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tokenizer::tokenize_delayed_segments;
    use log::Log;
    use std::hash::Hasher;

    fn settings_for(layout: Layout) -> WikitextSettings {
        WikitextSettings::from_mode(WikitextMode::Page, layout)
    }

    fn simple_parser<'r, 't>(
        tokenization: &'r Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Parser<'r, 't> {
        Parser::new(tokenization, page_info, settings)
    }

    fn tab_panel() -> Element<'static> {
        let mut attributes = crate::tree::AttributeMap::new();
        attributes.insert(crate::tree::WIKIDOT_TAB_PANEL_MARKER, Cow::Borrowed(""));
        Element::Container(Box::new(crate::tree::Container::new(
            crate::tree::ContainerType::Div,
            Vec::new(),
            attributes,
        )))
    }

    fn blockquote_container(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(crate::tree::Container::new(
            crate::tree::ContainerType::Blockquote,
            elements,
            crate::tree::AttributeMap::new(),
        )))
    }

    #[test]
    fn hasher_helpers_cover_byte_and_integer_writers() {
        let mut fast = FastUsizeHasher::default();
        fast.write(b"abc");
        assert_ne!(fast.finish(), 0);

        let mut memo = FastMemoHasher::default();
        memo.write(b"01234567abcdxy!");
        memo.write_u8(1);
        memo.write_u16(2);
        memo.write_u32(3);
        memo.write_u64(4);
        memo.write_usize(5);
        memo.write_i8(-6);
        memo.write_i16(-7);
        memo.write_i32(-8);
        memo.write_i64(-9);
        memo.write_isize(-10);
        assert_ne!(memo.finish(), 0);
    }

    #[test]
    fn two_end_slot_packing_round_trips_third_outcome() {
        let packed = pack_two_end_slot(0, false, 2);
        assert_eq!(unpack_two_end_slot(packed, false), Some(2));
        let packed_first = pack_two_end_slot(0, true, 1);
        assert_eq!(unpack_two_end_slot(packed_first, true), Some(1));
    }

    #[test]
    fn tab_split_panel_children_handles_plain_and_nested_quotes() {
        let mut plain = vec![Element::Text(Cow::Borrowed("x"))];
        assert!(super::tab_split_panel_children(&mut plain).is_none());

        let mut panel_block = vec![tab_panel()];
        assert!(super::tab_split_panel_children(&mut panel_block).is_none());

        let mut quoted = vec![blockquote_container(vec![tab_panel()])];
        assert!(super::tab_split_panel_children(&mut quoted).is_some());

        let mut nested = vec![blockquote_container(vec![blockquote_container(vec![
            tab_panel(),
        ])])];
        assert!(super::tab_split_panel_children(&mut nested).is_some());
    }

    #[test]
    fn non_legacy_guards_disable_wikidot_layout_queries() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikijump);
        let tokenization = crate::tokenize("[[div]]\nx\n[[/div]]");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        assert!(!parser.wikidot_byte_inside_list_item(0));
        assert!(!parser.wikidot_head_on_table_row_line(0));
        assert!(!parser.wikidot_byte_in_quote_run(0));
        assert!(!parser.wikidot_flat_close_splits_quote_run(0));
        assert!(!parser.comment_literal_region_contains(0));
        assert!(!parser.module_body_literal_region_contains(0));
    }

    #[test]
    fn pending_swallow_lookup_and_borrowed_closer_defaults() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        assert!(!parser.take_pending_iftags_end_swallow(3));
        assert!(!parser.take_wikidot_borrowed_table_row_closer());
    }

    #[test]
    fn pair_goes_flat_handles_non_legacy_and_reversed_byte_order() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikijump);
        let tokenization = crate::tokenize("abcdef");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        let pair = WikidotBlockPair {
            kind: WikidotBlockKind::Div,
            scored: false,
            head: 0,
            head_end: 0,
            head_byte: 1,
            closer: 0,
            closer_end: 0,
            closer_byte: 4,
            flat: false,
            exhibited: false,
            body_start_byte: 0,
        };
        assert!(!parser.wikidot_pair_goes_flat(&pair));

        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("abcdef");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_li_body_boundaries
            .push(2);
        let reversed = WikidotBlockPair {
            head_byte: 5,
            closer_byte: 1,
            ..pair
        };
        assert!(parser.wikidot_pair_goes_flat(&reversed));
    }

    #[test]
    fn li_swallow_and_dissolve_notes_keep_first_byte() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        parser.note_wikidot_li_swallowed_block(7);
        parser.note_wikidot_li_swallowed_block(9);
        assert!(parser.take_wikidot_li_swallowed_block_at(5, 8));
        assert!(!parser.take_wikidot_li_swallowed_block_at(0, 20));
        parser.note_wikidot_li_unowned_dissolve(11);
        parser.note_wikidot_li_unowned_dissolve(13);
        assert!(parser.take_wikidot_li_unowned_dissolve_at(10, 12));
        assert!(!parser.take_wikidot_li_unowned_dissolve_at(0, 20));
    }

    #[test]
    fn take_block_head_text_rejects_non_block_token() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("plain");
        let mut parser = simple_parser(&tokenization, &page_info, &settings);
        assert!(
            parser
                .take_block_head_text()
                .expect("non-block token should not fail")
                .is_none()
        );
    }

    #[test]
    fn runtime_range_checks_use_preceding_marker() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let literal = tokenize_delayed_segments(
            "abcdef",
            &[
                InputSegment::text(0..2, TextOrigin::Authored),
                InputSegment::text(2..5, TextOrigin::RuntimeLiteral),
                InputSegment::text(5..6, TextOrigin::Authored),
            ],
        );
        let parser = simple_parser(&literal, &page_info, &settings);
        assert!(parser.has_runtime_literal_in_range(4..6));
        assert!(!parser.has_runtime_literal_in_range(5..6));
        assert!(!parser.has_runtime_scalar_in_range(4..6));

        let scalar = tokenize_delayed_segments(
            "abcdef",
            &[
                InputSegment::text(0..2, TextOrigin::Authored),
                InputSegment::text(2..5, TextOrigin::RuntimeScalar),
                InputSegment::text(5..6, TextOrigin::Authored),
            ],
        );
        let parser = simple_parser(&scalar, &page_info, &settings);
        assert!(parser.has_runtime_scalar_in_range(4..6));
        assert!(!parser.has_runtime_literal_in_range(4..6));
    }

    #[test]
    fn quote_cursor_helpers_handle_same_position_and_tab_adjustments() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("> body");
        let mut parser = simple_parser(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("quote token should follow input start");
        parser.install_quote_body_cursor_at_current_line_with_literal_residuals(1);
        assert!(!parser.quote_body_close_follows_only_literal_quotes());
        assert!(!parser.quote_body_close_follows_tab_close());
        parser.set_quote_body_literal_residuals(false);
        assert_eq!(parser.quote_body_literal_residuals(), Some(false));
        parser.set_quote_body_literal_residuals(true);
        assert_eq!(parser.quote_body_literal_residuals(), Some(true));

        let tokenization = crate::tokenize("[[iftags -x]]body[[/iftags]]");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        let close_start = tokenization
            .full_text()
            .inner()
            .find("[[/iftags]]")
            .expect("iftags closer should exist")
            + "[[/iftags]]".len();
        assert!(!parser.wikidot_tabview_close_follows_tab_close(close_start));
    }

    #[test]
    fn borrowed_closer_anchor_chromes_and_quote_units_cover_shapes() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("blockquote");
        let parser = simple_parser(&tokenization, &page_info, &settings);

        assert!(!parser.take_wikidot_anchor_unstarred_at(2));
        parser.stash_wikidot_list_anchor_chrome(2, text!("a"), true);
        assert!(parser.take_wikidot_anchor_unstarred_at(2));
        parser.stash_wikidot_list_anchor_chrome(3, text!("b"), false);
        assert_eq!(
            parser.take_wikidot_list_anchor_chromes_at(3),
            vec![text!("b")]
        );
        assert!(parser.take_wikidot_list_anchor_chromes_at(3).is_empty());

        assert!(!parser.quote_split_segment_available(0));
        assert!(!parser.quote_split_segment_available(1));
        assert!(!parser.append_quote_split_segment_element(0, text!("x")));
        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .quote_escaped_units
            .push(QuoteEscapedUnit::Row(0, vec![text!("r")], false));
        assert!(!parser.append_quote_split_segment_element(1, text!("x")));

        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .quote_escaped_units
            .push(QuoteEscapedUnit::Elements(vec![text!("plain")], false));
        assert!(!parser.append_quote_split_segment_element(2, text!("x")));
        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .quote_escaped_units
            .push(QuoteEscapedUnit::Elements(
                vec![blockquote_container(Vec::new())],
                false,
            ));
        assert!(parser.append_quote_split_segment_element(3, text!("x")));
        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .quote_escaped_units
            .push(QuoteEscapedUnit::Elements(
                vec![blockquote_container(vec![blockquote_container(Vec::new())])],
                false,
            ));
        assert!(parser.append_quote_split_segment_element(4, text!("y")));
        assert!(!parser.quote_split_segment_available(1));
        assert!(!parser.tab_split_has_panel());
    }

    #[test]
    fn tab_split_units_insert_runs_and_report_panels() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        {
            let mut cursor = parser.shared.store.cursor.borrow_mut();
            cursor
                .quote_escaped_units
                .push(QuoteEscapedUnit::Row(0, Vec::new(), false));
            cursor
                .quote_escaped_units
                .push(QuoteEscapedUnit::Elements(vec![text!("plain")], false));
        }
        assert!(!parser.tab_split_has_panel());
        parser.insert_tab_split_segment_runs(Vec::new());
        parser.insert_tab_split_segment_runs(vec![(0, vec![text!("a")])]);
        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .quote_escaped_units
            .push(QuoteEscapedUnit::Elements(
                vec![blockquote_container(vec![tab_panel()])],
                false,
            ));
        assert!(parser.tab_split_has_panel());
        parser
            .insert_tab_split_segment_runs(vec![(0, vec![text!("a")]), (0, Vec::new())]);
    }

    #[test]
    fn body_walk_failure_records_depth_when_limit_exceeded() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("text");
        let mut parser = simple_parser(&tokenization, &page_info, &settings);
        let mut key = parser
            .body_walk_key("text")
            .expect("body walk key should exist");
        key.attempt.depth = None;
        parser.shared.store.memos.borrow().peak_depth.set(10);
        parser.max_recursion_depth = 5;
        parser.cache_body_walk_failure(&[(0, key)]);
        parser.max_recursion_depth = 100;
        assert!(
            parser
                .shared
                .store
                .memos
                .borrow()
                .body_walk_failures
                .keys()
                .any(|stored| stored.attempt.depth == Some(0))
        );
    }

    #[test]
    fn rule_attempt_success_cache_replaces_and_prunes_entries() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("alpha");
        let mut parser = simple_parser(&tokenization, &page_info, &settings);
        let before = parser.get_mutable_state();
        let sub_parser = parser.clone();

        let mut output =
            super::super::result::ParseSuccess::new(Elements::None, Vec::new(), true);
        output.item = Elements::Single(text!("alpha"));

        parser.cache_rule_attempt_success("text", &before, &sub_parser, &output, 0);
        parser.cache_rule_attempt_success("text", &before, &sub_parser, &output, 0);
        let (_, cached) = parser
            .rule_attempt_success("text")
            .expect("cached rule success should be found");
        assert_eq!(cached.item, Elements::Single(text!("alpha")));

        parser.max_recursion_depth = 0;
        parser.cache_rule_attempt_success("cold", &before, &sub_parser, &output, 1);
        parser.max_recursion_depth = 100;
        let (_, deep) = parser
            .rule_attempt_success("cold")
            .expect("deep cached success should be found");
        assert_eq!(deep.item, Elements::Single(text!("alpha")));

        let key = parser
            .rule_attempt_key("cold-a")
            .expect("rule key should exist");
        let success = RuleAttemptSuccess {
            item: output.item.clone(),
            errors: output.errors.clone(),
            paragraph_safe: output.paragraph_safe,
            paragraph_split: output.paragraph_split.clone(),
            split_close_leftover: output.split_close_leftover.clone(),
            consumed: 600_000,
            accepts_partial: sub_parser.accepts_partial,
            accepts_partial_offset: None,
            boundary: sub_parser.boundary,
            native_blockquote_depth: sub_parser.native_blockquote_depth,
            quote_body_cursor: sub_parser.quote_body_cursor,
            wikidot: sub_parser.wikidot,
        };
        let key_b = parser
            .rule_attempt_key("cold-b")
            .expect("second rule key should exist");
        {
            let mut cache = parser.shared.store.memos.borrow_mut();
            cache
                .rule_attempt_successes
                .insert((key, 0), (success.clone(), 0, 0));
            cache
                .rule_attempt_successes
                .insert((key_b, 0), (success, 0, 0));
            cache.rule_attempt_success_tokens = RULE_ATTEMPT_SUCCESS_TOKEN_BUDGET + 10;
        }
        parser.cache_rule_attempt_success("prune", &before, &sub_parser, &output, 0);
        let tokens_left = parser
            .shared
            .store
            .memos
            .borrow()
            .rule_attempt_success_tokens;
        assert!(tokens_left <= RULE_ATTEMPT_SUCCESS_TOKEN_BUDGET * 3 / 4);
    }

    #[test]
    fn recursion_depth_failure_cache_updates_peak_depth() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        let error = parser.make_err(ParseErrorKind::RecursionDepthExceeded);
        parser.cache_recursion_depth_block_failure("div", 4, 0, &error);
        let found = parser
            .recursion_depth_block_failure("div", 4)
            .expect("cached recursion failure should be returned");
        assert_eq!(found.kind(), ParseErrorKind::RecursionDepthExceeded);
        assert_eq!(
            parser.shared.store.memos.borrow().peak_depth.get(),
            parser.max_recursion_depth + 1
        );
    }

    #[test]
    fn lazy_region_and_code_caches_initialize_on_demand() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("[[div]][[collapsible]]x[[/collapsible]]");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        {
            let mut memos = parser.shared.store.memos.borrow_mut();
            memos.literal_region_index = None;
            memos.comment_literal_region_index = None;
        }
        parser
            .shared
            .wikidot_code_candidate_cache
            .borrow_mut()
            .take();
        let head = tokenization
            .full_text()
            .inner()
            .find("[[collapsible]]")
            .expect("collapsible head should exist");
        let close = tokenization
            .full_text()
            .inner()
            .find("[[/collapsible]]")
            .expect("collapsible closer should exist");
        let _ = parser.wikidot_outer_div_still_open_at_collapsible_close(head, close);
        assert!(!parser.comment_literal_region_contains(1));
        parser
            .shared
            .store
            .memos
            .borrow_mut()
            .comment_literal_region_index = None;
        assert!(!parser.module_body_literal_region_contains(1));
        let _ = parser.wikidot_code_candidates();
    }

    #[test]
    fn comment_literal_region_is_eagerly_initialized_for_code_comments() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("[[code]]\nA[!--x--]B");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        let memos = parser.shared.store.memos.borrow();
        let index = memos
            .comment_literal_region_index
            .as_ref()
            .expect("comment literal regions must be initialized eagerly");
        assert!(
            index
                .ranges()
                .iter()
                .any(|range| range.start <= 10 && 10 < range.end)
        );
    }

    #[test]
    fn two_end_scan_cache_skips_crowded_entries() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("alpha");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        parser.cache_two_block_end_scan_outcomes(
            "bold",
            &[(0, true, 1), (1, false, 0)],
            2,
        );
        let cache = parser.shared.two_block_end_scan_cache.borrow();
        assert_eq!(cache.len(), 1);
        assert_eq!(cache[0].1.len(), 1);
    }

    #[test]
    fn test_logger_trait_methods_are_callable() {
        let metadata = log::Metadata::builder().level(log::Level::Info).build();
        assert!(TestLogger.enabled(&metadata));
        let record = log::Record::builder().metadata(metadata).build();
        TestLogger.log(&record);
        TestLogger.flush();
    }

    #[test]
    fn truncated_tokenization_take_block_head_text_returns_none() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let base = crate::tokenize("[[");
        let tokens = vec![
            ExtractedToken::new(Token::InputStart, "", 0..0),
            ExtractedToken::new(Token::LeftBlock, "[[", 0..2),
        ];
        let tokenization = base.with_tokens(tokens);
        let mut parser = simple_parser(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("left block token should follow input start");
        assert!(
            parser
                .take_block_head_text()
                .expect("buffer end should not be an error")
                .is_none()
        );
    }

    #[test]
    fn malformed_source_head_entry_is_skipped_in_heading_closers() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("+ heading\n[[/div]]");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        {
            let mut cursor = parser.shared.store.cursor.borrow_mut();
            cursor
                .wikidot_li_heads
                .push(WikidotLiHead { pos: 0, depth: 1 });
        }
        parser
            .shared
            .store
            .memos
            .borrow_mut()
            .wikidot_source_end_heads
            .push((0, 10_000));
        assert!(parser.wikidot_heading_list_closers(0).is_empty());
    }

    #[test]
    fn anchor_and_chrome_stamps_above_depth_are_dropped() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("");
        let parser = simple_parser(&tokenization, &page_info, &settings);
        parser.stash_wikidot_list_anchor_chrome(5, text!("a"), true);
        assert!(!parser.take_wikidot_anchor_unstarred_at(3));
        parser.stash_wikidot_list_anchor_chrome(4, text!("b"), false);
        assert!(parser.take_wikidot_list_anchor_chromes_at(2).is_empty());
    }

    #[test]
    fn quote_literal_residuals_without_cursor_are_noop() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let tokenization = crate::tokenize("");
        let mut parser = simple_parser(&tokenization, &page_info, &settings);
        parser.set_quote_body_literal_residuals(true);
        assert_eq!(parser.quote_body_literal_residuals(), None);
    }

    #[test]
    fn alignment_marker_effect_covers_each_marker_and_trim() {
        let mut open = [false; 4];
        apply_alignment_marker_effect_for_line(&mut open, "[[<]]");
        assert_eq!(open, [true, false, false, false]);
        apply_alignment_marker_effect_for_line(&mut open, "  [[>]]\r");
        assert_eq!(open, [true, true, false, false]);
        apply_alignment_marker_effect_for_line(&mut open, "\t[[=]]");
        assert_eq!(open, [true, true, true, false]);
        apply_alignment_marker_effect_for_line(&mut open, "[[==]]");
        assert_eq!(open, [true, true, true, true]);
        apply_alignment_marker_effect_for_line(&mut open, "[[/<]]");
        assert_eq!(open, [false, true, true, true]);
        apply_alignment_marker_effect_for_line(&mut open, "[[/>]]");
        assert_eq!(open, [false, false, true, true]);
        apply_alignment_marker_effect_for_line(&mut open, "[[/=]]");
        assert_eq!(open, [false, false, false, true]);
        apply_alignment_marker_effect_for_line(&mut open, "[[/==]]");
        assert_eq!(open, [false, false, false, false]);
        apply_alignment_marker_effect_for_line(&mut open, "plain text");
        apply_alignment_marker_effect_for_line(&mut open, "x[[<]]");
        apply_alignment_marker_effect_for_line(&mut open, "[[<]] trailing");
        assert_eq!(open, [false, false, false, false]);
        open[0] = true;
        apply_alignment_marker_effect_for_line(&mut open, "");
        assert_eq!(open, [true, false, false, false]);
    }

    #[test]
    fn wikidot_alignment_state_at_matches_line_scan_semantics() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let input = "[[<]]\ntext one\n[[/<]]\ntext two\n[[>]]\nend";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);

        assert_eq!(parser.wikidot_alignment_state_at(0), [false; 4]);
        let after_first_line = "[[<]]\n".len();
        assert_eq!(
            parser.wikidot_alignment_state_at(after_first_line),
            [true, false, false, false]
        );
        let mid_second_line = after_first_line + 3;
        assert_eq!(
            parser.wikidot_alignment_state_at(mid_second_line),
            [true, false, false, false]
        );
        let after_closer_line = "[[<]]\ntext one\n[[/<]]\n".len();
        assert_eq!(
            parser.wikidot_alignment_state_at(after_closer_line),
            [false; 4]
        );
        assert_eq!(
            parser.wikidot_alignment_state_at(input.len()),
            [false, true, false, false]
        );
        assert_eq!(
            parser.wikidot_alignment_state_at(input.len() + 10),
            [false; 4]
        );
        let before_newline = "[[<]]".len();
        assert_eq!(
            parser.wikidot_alignment_state_at(before_newline),
            [true, false, false, false]
        );
    }

    #[test]
    fn wikidot_alignment_state_at_handles_non_boundary_cut() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let input = "あいう\n[[=]]\n";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        assert_eq!(parser.wikidot_alignment_state_at(1), [false; 4]);
        assert_eq!(
            parser.wikidot_alignment_state_at(input.len()),
            [false, false, true, false]
        );
    }

    #[test]
    fn wikidot_quoted_list_line_classification() {
        for rest in ["*", "#", "* item", "*\titem", "# item", "#\titem"] {
            assert!(wikidot_line_is_list_item(rest), "{rest:?}");
        }
        for rest in ["", "text", "*item", "- item"] {
            assert!(!wikidot_line_is_list_item(rest), "{rest:?}");
        }

        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let input = "> intro\n>  * nested\nplain\n> notlist\n";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        let nested_at = input.find("* nested").expect("nested marker");
        assert_eq!(parser.wikidot_quoted_list_line_indent(nested_at), Some(1));
        assert!(!parser.wikidot_previous_content_line_is_list(nested_at));
        let plain_at = input.find("plain").expect("plain line");
        assert_eq!(parser.wikidot_quoted_list_line_indent(plain_at), None);
        let notlist_at = input.find("notlist").expect("notlist line");
        assert_eq!(parser.wikidot_quoted_list_line_indent(notlist_at), None);

        for (input, expected) in [
            ("> * one\n>\n>  * nested\n", true),
            ("> * one\n> \n>  * nested\n", false),
        ] {
            let tokenization = crate::tokenize(input);
            let parser = simple_parser(&tokenization, &page_info, &settings);
            let nested_at = input.find("* nested").expect("nested marker");
            assert_eq!(
                parser.wikidot_previous_content_line_is_list(nested_at),
                expected,
                "{input:?}"
            );
        }

        let mut long_run = String::from("> intro\n");
        for _ in 0..130 {
            long_run.push_str(">  * item\n");
        }
        let tokenization = crate::tokenize(&long_run);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        assert!(parser.wikidot_previous_content_line_is_list(long_run.len() - 1));

        for (input, expected) in [("> * item", Some(0)), (">  * item", Some(1))] {
            let tokenization = crate::tokenize(input);
            let parser = simple_parser(&tokenization, &page_info, &settings);
            let marker_at = input.find('*').expect("marker");
            assert_eq!(
                parser.wikidot_quoted_list_line_indent(marker_at),
                expected,
                "{input:?}"
            );
        }
    }

    #[test]
    fn parser_alignment_state_applies_a_partial_line_marker() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let input = "intro\n  [[>]]";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        assert_eq!(
            parser.wikidot_alignment_state_at(input.len()),
            [false, true, false, false]
        );
    }

    #[test]
    fn parser_previous_list_scan_checks_unquoted_indentation() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let input = "  * nested\n* item\nnext";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        let next = input.find("next").expect("next line");
        assert!(parser.wikidot_previous_content_line_is_list(next));

        let input = "  * nested\nnext";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        let next = input.find("next").expect("next line");
        assert!(!parser.wikidot_previous_content_line_is_list(next));
    }

    #[test]
    fn parser_collapsible_scan_builds_literal_region_index() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let input = "[[div]]\n[[collapsible]]\nbody\n[[/collapsible]]\n[[/div]]";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        let head = input.find("[[collapsible]]").expect("collapsible head");
        let close = input.find("[[/collapsible]]").expect("collapsible close");
        parser.shared.store.memos.borrow_mut().literal_region_index = None;
        parser.wikidot_outer_div_still_open_at_collapsible_close(head, close);
        assert!(
            parser
                .shared
                .store
                .memos
                .borrow()
                .literal_region_index
                .is_some()
        );
    }

    #[test]
    fn parser_virtual_gate_chain_checks_delimiter_spacing() {
        let page_info = PageInfo::dummy();
        let settings = settings_for(Layout::Wikidot);
        let input = "gate \topen";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        assert!(!parser.virtual_gate_chain_reaches(5));

        parser.record_virtual_gate_end(4);
        assert!(parser.virtual_gate_chain_reaches(6));
        assert!(!parser.virtual_gate_chain_reaches(3));

        let input = "gate !open";
        let tokenization = crate::tokenize(input);
        let parser = simple_parser(&tokenization, &page_info, &settings);
        parser.record_virtual_gate_end(4);
        assert!(!parser.virtual_gate_chain_reaches(input.len()));
    }

    #[test]
    fn parser_shared_registries_own_borrowed_entries() {
        let code_block = crate::tree::CodeBlock {
            contents: Cow::Borrowed("code"),
            ..crate::tree::CodeBlock::default()
        };
        let registries = SharedRegistries {
            footnotes: Vec::new(),
            footnote_row_tails: Vec::new(),
            html_blocks: vec![Cow::Borrowed("html")],
            code_blocks: vec![code_block],
            table_of_contents: vec![(1, "label".to_owned())],
            toc_label_elements: vec![crate::parsing::toc_labels::RawTocEntry {
                elements: vec![text!("toc")],
                delayed: true,
            }],
            bibliographies: crate::tree::BibliographyList::new(),
        };

        let owned = registries.to_owned();
        assert!(matches!(&owned.html_blocks[0], Cow::Owned(_)));
        assert_eq!(owned.html_blocks[0].as_ref(), "html");
        assert!(matches!(&owned.code_blocks[0].contents, Cow::Owned(_)));
        assert_eq!(owned.code_blocks[0].contents, "code");
        assert_eq!(owned.toc_label_elements[0].elements, vec![text!("toc")]);
        assert!(owned.toc_label_elements[0].delayed);
    }
}
