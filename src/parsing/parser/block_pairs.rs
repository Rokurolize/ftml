use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use super::Parser;
use crate::data::PageInfo;
use crate::layout::Layout;
use crate::parsing::rule::impls::block::BlockKind;
use crate::parsing::rule::impls::block::blocks::iftags_conditions_match;
use crate::parsing::rule::impls::{
    get_block_rule_with_name_for_layout, head_seam_forms_block, head_word_never_resolves,
};
use crate::parsing::{ExtractedToken, Token, trim_wikidot_ascii};
use crate::preproc::LiteralRegionIndex;
use crate::wikidot_code::WikidotCodeCandidate;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum WikidotBlockKind {
    Div,
    Collapsible,
    Note,
    AlignCenter,
    AlignRight,
    AlignLeft,
    AlignJustify,
    TabView,
    Tab,
    Table,
    Row,
    Cell,
}

impl WikidotBlockKind {
    fn is_nesting(self) -> bool {
        matches!(
            self,
            WikidotBlockKind::Div
                | WikidotBlockKind::AlignCenter
                | WikidotBlockKind::AlignRight
                | WikidotBlockKind::AlignLeft
                | WikidotBlockKind::AlignJustify
        )
    }

    fn needs_own_line(self) -> bool {
        matches!(
            self,
            WikidotBlockKind::Div
                | WikidotBlockKind::Note
                | WikidotBlockKind::AlignCenter
                | WikidotBlockKind::AlignRight
                | WikidotBlockKind::AlignLeft
                | WikidotBlockKind::AlignJustify
        )
    }

    /// Blocks the parser refuses inside a footnote body's first content line
    /// (the legacy footnote zone), so the scan must not pair them either.
    fn footnote_zone_gated(self) -> bool {
        matches!(
            self,
            WikidotBlockKind::AlignCenter
                | WikidotBlockKind::AlignRight
                | WikidotBlockKind::AlignLeft
                | WikidotBlockKind::AlignJustify
                | WikidotBlockKind::TabView
                | WikidotBlockKind::Tab
                | WikidotBlockKind::Table
        )
    }

    pub(crate) fn emits_flat(self) -> bool {
        matches!(
            self,
            WikidotBlockKind::Div
                | WikidotBlockKind::Collapsible
                | WikidotBlockKind::Note
                | WikidotBlockKind::AlignCenter
                | WikidotBlockKind::AlignRight
                | WikidotBlockKind::AlignLeft
                | WikidotBlockKind::AlignJustify
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WikidotBlockPair {
    pub kind: WikidotBlockKind,
    pub scored: bool,
    pub head: usize,
    pub head_end: usize,
    pub head_byte: usize,
    pub closer: usize,
    pub closer_end: usize,
    pub closer_byte: usize,
    pub flat: bool,
    pub exhibited: bool,
    pub body_start_byte: usize,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct FootnoteBodySpan {
    body_start: usize,
    body_end: usize,
    after: usize,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct CloserTokenSpan {
    closer: usize,
    closer_end: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct WikidotBlockPairs {
    pairs: Vec<WikidotBlockPair>,
    by_head_byte: BTreeMap<usize, usize>,
    by_closer_byte: BTreeMap<usize, usize>,
    head_event_bytes: BTreeSet<usize>,
    closer_event_bytes: BTreeSet<(WikidotBlockKind, usize)>,
    foster_heads: BTreeSet<usize>,
    heading_flat_heads: BTreeSet<usize>,
    greedy_ranges: Vec<(usize, usize)>,
    iftags_elisions: Vec<Range<usize>>,
    heading_ranges: Vec<(usize, usize)>,
    closer_end_bytes: BTreeMap<usize, usize>,
    footnote_body_ranges: Vec<(usize, usize)>,
}

impl WikidotBlockPairs {
    pub(crate) fn in_footnote_body_range(&self, byte: usize) -> bool {
        let index = self
            .footnote_body_ranges
            .partition_point(|(start, _)| *start <= byte);
        index > 0 && byte < self.footnote_body_ranges[index - 1].1
    }

    pub(crate) fn is_flat_for_heading_body(&self, head_byte: usize) -> bool {
        self.heading_flat_heads.contains(&head_byte)
    }

    pub(crate) fn heading_line_range(&self, byte: usize) -> Option<(usize, usize)> {
        let index = self
            .heading_ranges
            .partition_point(|(start, _)| *start <= byte);
        if index == 0 {
            return None;
        }
        let (start, end) = self.heading_ranges[index - 1];
        (byte < end).then_some((start, end))
    }

    pub(crate) fn closer_end_byte(&self, closer_byte: usize) -> Option<usize> {
        self.closer_end_bytes.get(&closer_byte).copied()
    }

    pub(crate) fn heads_between(
        &self,
        from: usize,
        to: usize,
    ) -> impl Iterator<Item = &WikidotBlockPair> {
        self.by_head_byte
            .range(from..to)
            .map(|(_, index)| &self.pairs[*index])
    }
    #[cfg(test)]
    pub(crate) fn pairs(&self) -> &[WikidotBlockPair] {
        &self.pairs
    }

    pub(crate) fn ws_body_pair_covers(&self, source: &str, byte: usize) -> bool {
        self.pairs.iter().any(|pair| {
            pair.kind == WikidotBlockKind::Div
                && !pair.exhibited
                && pair.body_start_byte > 0
                && pair.body_start_byte <= byte
                && byte <= pair.closer_byte
                && source[pair.body_start_byte..pair.closer_byte]
                    .chars()
                    .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
        })
    }

    pub(crate) fn pair_at_head_byte(
        &self,
        head_byte: usize,
    ) -> Option<&WikidotBlockPair> {
        self.by_head_byte
            .get(&head_byte)
            .map(|index| &self.pairs[*index])
    }

    pub(crate) fn pair_at_closer_byte(
        &self,
        closer_byte: usize,
    ) -> Option<&WikidotBlockPair> {
        self.by_closer_byte
            .get(&closer_byte)
            .map(|index| &self.pairs[*index])
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    pub(crate) fn closers_between(
        &self,
        from_byte: usize,
        to_byte: usize,
    ) -> impl Iterator<Item = (usize, &WikidotBlockPair)> {
        self.by_closer_byte
            .range(from_byte..to_byte)
            .map(|(byte, index)| (*byte, &self.pairs[*index]))
    }

    pub(crate) fn is_foster_head(&self, head_byte: usize) -> bool {
        self.foster_heads.contains(&head_byte)
    }

    pub(crate) fn has_greedy_tail_within(&self, from: usize, to: usize) -> bool {
        self.greedy_ranges
            .iter()
            .any(|&(start, _)| from <= start && start < to)
    }

    pub(crate) fn greedy_range_covering(&self, byte: usize) -> Option<(usize, usize)> {
        let index = self
            .greedy_ranges
            .partition_point(|&(start, _)| start <= byte);
        if index == 0 {
            return None;
        }
        let range = self.greedy_ranges[index - 1];
        (byte < range.1).then_some(range)
    }

    pub(crate) fn iftags_elisions(&self) -> &[Range<usize>] {
        &self.iftags_elisions
    }

    pub(crate) fn shows_stolen_head(
        &self,
        kind: WikidotBlockKind,
        head_byte: usize,
    ) -> bool {
        if !self.head_event_bytes.contains(&head_byte) {
            return false;
        }
        self.closer_event_bytes
            .range((kind, head_byte.saturating_add(1))..)
            .next()
            .is_some_and(|(found, _)| *found == kind)
    }

    pub(crate) fn has_closer_byte_in_range(&self, start: usize, end: usize) -> bool {
        self.by_closer_byte.range(start..end).next().is_some()
    }
}

impl<'r, 't> Parser<'r, 't> {}

/// L85: outcome of the explicit-list cross scan (one outer `[[ul]]`/`[[ol]]`
/// region). Records div/collapsible closers paired through list structure,
/// redundant list closers live drops, and `[[li]]` openers needing an
/// implicit nested list. Empty (all collections vacant) for div-free regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WikidotLiCrossKind {
    Div,
    Collapsible,
    Note,
    Align,
}

impl WikidotLiCrossKind {
    pub(crate) fn boundary_name(self) -> &'static str {
        match self {
            WikidotLiCrossKind::Div => "div",
            WikidotLiCrossKind::Collapsible => "collapsible",
            WikidotLiCrossKind::Note => "note",
            WikidotLiCrossKind::Align => "=",
        }
    }

    pub(crate) fn is_note(self) -> bool {
        matches!(self, WikidotLiCrossKind::Note)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct WikidotLiCrossScan {
    pub(crate) divcoll_pairs: BTreeMap<usize, (WikidotLiCrossKind, bool)>,
    /// `li`/`ul`/`ol` closer bytes live drops as redundant.
    pub(crate) redundant: BTreeSet<usize>,
    pub(crate) implicit_li: BTreeSet<usize>,
    pub(crate) region_start: usize,
    pub(crate) region_end: usize,
    /// g10: the FIRST `[[/ul]]`/`[[/ol]]` of the same literal tail, the
    /// structural list closer live consumes (g10a/g10b/g10j, aa probe). Its
    /// closer byte is also in `redundant`.
    pub(crate) tail_list_close: Option<usize>,
    /// g10res: the nearest `[[/li]]` BEFORE `tail_list_close`, the one live
    /// consumes (ol-li-after probe: a later `[[/li]]` stays literal). Its
    /// closer byte is also in `redundant`.
    pub(crate) tail_li_close: Option<usize>,
    /// g10: byte at which the line following `tail_list_close` starts, when
    /// that closer's preceding line is literal text. The vanished closer then
    /// eats the break before it (g10b `z[[/div]]`, g10x1 `w[[/div]]`).
    pub(crate) tail_join_line: Option<usize>,
    /// g10res: the vanished `[[/ol]]` of the tail, when the list kind is
    /// ordered. Live wraps the whole remainder after it in a fresh degraded
    /// `<ul><li style="list-style: none">` (gtr3-ol family); a vanished
    /// `[[/ul]]` leaves the remainder bare. Subset of `tail_list_close`.
    pub(crate) tail_ol_close: Option<usize>,
    pub(crate) tail_li_pre_join: Option<usize>,
    /// g10res: `ParagraphBreak` positions stepped over in the literal tail
    /// AFTER `tail_list_close` was set (t-blank-in-tail probe). Live keeps
    /// the tail in one paragraph with the blank as its own `<br />`; blanks
    /// at or before the list close are swallowed by the closer eats (or
    /// split normally when before the li).
    pub(crate) tail_br_blanks: Vec<usize>,
    /// g10res: the first non-list closer ending the literal tail (u probe:
    /// the outer div's real closer). The div rule keeps its body's trailing
    /// break when this pairs with its own opener; the ol remainder loop
    /// leaves a paired closer unconsumed and consumes an orphan once.
    pub(crate) tail_terminator: Option<usize>,
    /// Whether any literal content (non-whitespace, non-closer token) appeared
    /// between the crossed breach closer and the swallowed tail list closer.
    pub(crate) tail_has_content: bool,
    /// g10res: a `ParagraphBreak` stepped over in the literal tail before
    /// the tail list closer was set, with no literal content before it
    /// (refcorr364-do21). Live disconnects such a tail from the breach: the
    /// tail closers still vanish, but the remainder after the list closer
    /// stays bare instead of shelling.
    pub(crate) tail_blank_before_list_close: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct WikidotLineRuns {
    line_starts: Vec<usize>,
    quote_run: Vec<Option<u32>>,
    list_run: Vec<Option<u32>>,
    table_row: Vec<bool>,
}

pub(crate) fn compute_wikidot_line_runs(source: &str) -> WikidotLineRuns {
    let mut line_starts = Vec::new();
    let mut quote_run = Vec::new();
    let mut list_run = Vec::new();
    let mut table_row = Vec::new();
    let mut quote_id = 0u32;
    let mut quote_open = false;
    let mut list_id = 0u32;
    let mut list_open = false;
    let mut offset = 0usize;
    for fragment in source.split('\n') {
        let line = fragment.strip_suffix('\r').unwrap_or(fragment);
        line_starts.push(offset);
        offset += fragment.len() + 1;
        if line.starts_with('>') {
            if !quote_open {
                quote_open = true;
            }
            quote_run.push(Some(quote_id));
        } else {
            if quote_open {
                quote_open = false;
                quote_id = quote_id.saturating_add(1);
            }
            quote_run.push(None);
        }
        if is_native_list_item_line(line) {
            if !list_open {
                list_open = true;
            }
            list_run.push(Some(list_id));
        } else {
            if list_open {
                list_open = false;
                list_id = list_id.saturating_add(1);
            }
            list_run.push(None);
        }
        table_row.push(is_simple_table_row_line(line));
    }
    WikidotLineRuns {
        line_starts,
        quote_run,
        list_run,
        table_row,
    }
}

fn is_native_list_item_line(line: &str) -> bool {
    let stripped = line.trim_start_matches([' ', '\t']);
    let Some(marker) = stripped.as_bytes().first() else {
        return false;
    };
    if *marker != b'*' && *marker != b'#' {
        return false;
    }
    stripped[1..].starts_with([' ', '\t'])
}

fn line_prefix(source: &str, byte: usize) -> &str {
    let start = source[..byte].rfind('\n').map_or(0, |newline| newline + 1);
    &source[start..byte]
}

/// The list or definition line a block head sits on. A line after ` _` is not
/// one: the forced break has already joined it to the line before.
fn line_owner_prefix(source: &str, head: usize) -> &str {
    let prefix = line_prefix(source, head);
    if source[..head - prefix.len()].ends_with(" _\n") {
        return "";
    }
    prefix
}

fn is_definition_value_prefix(prefix: &str) -> bool {
    prefix
        .strip_prefix(": ")
        .is_some_and(|definition| definition.contains(" : "))
}

fn is_simple_table_row_line(line: &str) -> bool {
    if line.starts_with("||") {
        return true;
    }
    let mut rest = line;
    let mut stripped_quote = false;
    while let Some(tail) = rest.strip_prefix('>') {
        rest = tail;
        stripped_quote = true;
    }
    if !stripped_quote {
        return false;
    }
    rest = rest.trim_start_matches([' ', '\t']);
    rest.starts_with("||")
}

impl WikidotLineRuns {
    pub(crate) fn line_of(&self, byte: usize) -> usize {
        self.line_starts
            .partition_point(|start| *start <= byte)
            .saturating_sub(1)
    }

    pub(crate) fn line_start(&self, line: usize) -> usize {
        self.line_starts.get(line).copied().unwrap_or(0)
    }

    pub(crate) fn on_list_item_line(&self, byte: usize) -> bool {
        let line = self.line_of(byte);
        self.list_run.get(line).copied().flatten().is_some()
    }

    pub(crate) fn quote_run_id(&self, byte: usize) -> Option<u32> {
        let line = self.line_of(byte);
        self.quote_run.get(line).copied().flatten()
    }

    pub(crate) fn on_table_row_line(&self, byte: usize) -> bool {
        let line = self.line_of(byte);
        self.table_row.get(line).copied().unwrap_or(false)
    }
}

#[cfg(test)]
thread_local! {
    static RECORDED_BLOCKS: std::cell::RefCell<Vec<(BlockKind, usize, usize)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static RECORDER_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn record_formed_block(kind: BlockKind, opener_start: usize, end: usize) {
    if RECORDER_ENABLED.with(|enabled| enabled.get()) {
        RECORDED_BLOCKS.with(|recorded| {
            recorded.borrow_mut().push((kind, opener_start, end));
        });
    }
}

#[cfg(test)]
pub(crate) fn recorder_enable() {
    RECORDED_BLOCKS.with(|recorded| recorded.borrow_mut().clear());
    RECORDER_ENABLED.with(|enabled| enabled.set(true));
}

#[cfg(test)]
pub(crate) fn recorder_take() -> Vec<(BlockKind, usize, usize)> {
    RECORDER_ENABLED.with(|enabled| enabled.set(false));
    RECORDED_BLOCKS.with(|recorded| std::mem::take(&mut *recorded.borrow_mut()))
}

#[cfg(test)]
pub(crate) fn compute_wikidot_block_pairs<'t>(
    tokens: &[ExtractedToken<'t>],
    source: &'t str,
    page_info: &PageInfo<'t>,
) -> WikidotBlockPairs {
    let code_candidates = crate::wikidot_code::candidates(source);
    let literal = LiteralRegionIndex::new_with_code_candidates(source, &code_candidates);
    let comment_literal_regions =
        LiteralRegionIndex::for_comments_from_base(source, &literal);
    let div_marks = super::wikidot_state::compute_wikidot_div_stream_marks_with_literal(
        tokens,
        source,
        &literal,
        &comment_literal_regions,
    );
    compute_wikidot_block_pairs_with_precomputed(
        tokens,
        source,
        page_info,
        &literal,
        &comment_literal_regions,
        &code_candidates,
        &div_marks,
    )
}

pub(super) fn compute_wikidot_block_pairs_with_precomputed<'t>(
    tokens: &[ExtractedToken<'t>],
    source: &'t str,
    page_info: &PageInfo<'t>,
    literal: &LiteralRegionIndex,
    comment_literal_regions: &LiteralRegionIndex,
    code_candidates: &BTreeMap<usize, WikidotCodeCandidate>,
    div_marks: &BTreeMap<usize, super::wikidot_state::WikidotDivStreamMark>,
) -> WikidotBlockPairs {
    let mut scanner = Scanner::new(
        tokens,
        source,
        page_info,
        literal,
        comment_literal_regions,
        code_candidates,
        div_marks,
    );
    scanner.index.bib_ranges = scanner.bibliography_ranges();
    scanner.scan_segment(0, tokens.len(), 0);
    scanner.finish()
}

#[derive(Clone)]
struct Event {
    kind: WikidotBlockKind,
    scored: bool,
    head: usize,
    head_end: usize,
    closer: usize,
    closer_end: usize,
    is_close: bool,
    exhibited: bool,
    body_start_byte: usize,
}

fn brace_span_covers(
    source: &str,
    line_start: usize,
    line_end: usize,
    start: usize,
    end: usize,
) -> bool {
    let line = &source[line_start..line_end];
    let bytes = line.as_bytes();
    let rel_start = start - line_start;
    let rel_end = end - line_start;
    let mut open: Option<usize> = None;
    let mut i = 0;
    while i + 1 < bytes.len() {
        if &bytes[i..i + 2] == b"{{" {
            if open.is_none() {
                open = Some(i);
            }
            i += 2;
        } else if &bytes[i..i + 2] == b"}}" {
            if let Some(opened) = open.take()
                && opened <= rel_start
                && rel_end <= i + 2
            {
                return true;
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    false
}

fn line_has_wikidot_quote_prefix(source: &str, byte: usize) -> bool {
    let prefix = line_prefix_before(source, byte);
    let Some(rest) = prefix.strip_suffix(' ') else {
        return false;
    };
    !rest.is_empty() && rest.bytes().all(|b| b == b'>')
}

fn line_prefix_before(source: &str, byte: usize) -> &str {
    let line_start = source[..byte.min(source.len())]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    &source[line_start..byte.min(source.len())]
}

fn pipe_rowstart_head_prefix(source: &str, head_byte: usize) -> bool {
    let prefix = line_prefix_before(source, head_byte);
    prefix
        .strip_prefix("||")
        .is_some_and(|rest| rest.trim_matches([' ', '\t']).is_empty())
}

fn own_line_marker_prefix(source: &str, marker_byte: usize) -> bool {
    line_prefix_before(source, marker_byte)
        .trim_matches([' ', '\t'])
        .is_empty()
}

fn non_opaque_literal_start(text: &str) -> bool {
    if text.starts_with('<') {
        return true;
    }
    let Some(rest) = text.strip_prefix("[[") else {
        return false;
    };
    let name_end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let name = &rest[..name_end];
    name.eq_ignore_ascii_case("raw")
}

fn merge_opaque_ranges(ranges: &mut Vec<(usize, usize)>) {
    ranges.sort_unstable();
    let mut write = 0usize;
    for read in 0..ranges.len() {
        if write > 0 && ranges[read].0 <= ranges[write - 1].1 {
            ranges[write - 1].1 = ranges[write - 1].1.max(ranges[read].1);
        } else {
            ranges[write] = ranges[read];
            write += 1;
        }
    }
    ranges.truncate(write);
}

fn contains_stray_row_opener(
    source: &str,
    range: Range<usize>,
    nested: &[crate::parsing::wikidot_scan::PairedTableMatch],
    opaque: &[(usize, usize)],
) -> bool {
    let bytes = source.as_bytes();
    let end = range.end;
    let mut pos = range.start;
    while pos < end {
        if let Some(skip_end) =
            crate::parsing::wikidot_scan::table_span_skip_end(nested, opaque, pos)
        {
            pos = skip_end.min(end);
            continue;
        }
        let Some(rel) = crate::parsing::wikidot_block_shapes::find_ascii_case_insensitive(
            &source[pos..end],
            "[[row",
        ) else {
            return false;
        };
        let candidate = pos + rel;
        if let Some(skip_end) =
            crate::parsing::wikidot_scan::table_span_skip_end(nested, opaque, candidate)
        {
            pos = skip_end.min(end);
            continue;
        }
        if !bytes
            .get(candidate + 5)
            .is_some_and(|byte| *byte == b']' || byte.is_ascii_whitespace())
        {
            pos = candidate + 5;
            continue;
        }
        let mut close_search = candidate + 5;
        let mut closed = false;
        while close_search < end {
            if let Some(skip_end) = crate::parsing::wikidot_scan::table_span_skip_end(
                nested,
                opaque,
                close_search,
            ) {
                close_search = skip_end.min(end);
                continue;
            }
            let Some(close_rel) =
                crate::parsing::wikidot_block_shapes::find_ascii_case_insensitive(
                    &source[close_search..end],
                    "[[/row]]",
                )
            else {
                break;
            };
            let close_start = close_search + close_rel;
            if let Some(skip_end) = crate::parsing::wikidot_scan::table_span_skip_end(
                nested,
                opaque,
                close_start,
            ) {
                close_search = skip_end.min(end);
                continue;
            }
            close_search = close_start + "[[/row]]".len();
            closed = true;
            break;
        }
        if !closed {
            return true;
        }
        pos = close_search;
    }
    false
}

fn table_gaps_have_stray_row_opener(
    source: &str,
    trimmed_start: usize,
    trimmed_end: usize,
    rows: &[crate::parsing::wikidot_scan::PairedRowMatch],
    nested: &[crate::parsing::wikidot_scan::PairedTableMatch],
    opaque: &[(usize, usize)],
) -> bool {
    let mut gap_start = trimmed_start;
    for row in rows {
        if gap_start < row.start
            && contains_stray_row_opener(source, gap_start..row.start, nested, opaque)
        {
            return true;
        }
        gap_start = row.close_end;
    }
    gap_start < trimmed_end
        && contains_stray_row_opener(source, gap_start..trimmed_end, nested, opaque)
}

/// First head-name terminator token at or after each index, for both
/// terminator sets `segment_head_name` uses. Probing every unclosed
/// no-whitespace head by scanning its name to the end of the document is
/// quadratic; the table answers each probe in O(1).
struct NameTerminators {
    plain: Vec<usize>,
    right_link: Vec<usize>,
}

impl NameTerminators {
    fn build(tokens: &[ExtractedToken<'_>]) -> Self {
        crate::work::record_work(tokens.len());
        let mut plain = vec![tokens.len(); tokens.len() + 1];
        let mut right_link = vec![tokens.len(); tokens.len() + 1];
        let mut next_plain = tokens.len();
        let mut next_right_link = tokens.len();
        for (index, token) in tokens.iter().enumerate().rev() {
            match token.token {
                Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::RightBlock
                | Token::InputEnd => {
                    next_plain = index;
                    next_right_link = index;
                }
                Token::RightLink => next_right_link = index,
                _ => {}
            }
            plain[index] = next_plain;
            right_link[index] = next_right_link;
        }
        Self { plain, right_link }
    }
}

fn segment_head_name(
    tokens: &[ExtractedToken<'_>],
    terminators: &NameTerminators,
    start: usize,
    break_at_right_link: bool,
) -> Option<(Range<usize>, usize)> {
    let mut index = start + 1;
    while tokens.get(index)?.token == Token::Whitespace {
        index += 1;
    }
    let name_start = tokens.get(index)?.span_start();
    let table = if break_at_right_link {
        &terminators.right_link
    } else {
        &terminators.plain
    };
    let terminator = table[index];
    if terminator >= tokens.len() || terminator == index {
        return None;
    }
    let name_end = tokens[terminator - 1].span_end();
    if name_end == name_start {
        return None;
    }
    Some((name_start..name_end, terminator))
}

#[derive(Clone)]
struct SegmentHit {
    include_body: bool,
    head_end: usize,
    end: usize,
    body: Range<usize>,
    range_end: usize,
}

#[derive(Clone)]
struct CachedTabViewMeasure {
    limit: usize,
    reach: usize,
    result: Option<Measure>,
}

/// Lazily built tables answering `head_extent` in O(1) for heads whose
/// argument scan contains no comment, quote, or iftags segment: the first
/// close token at or after each index, prefix counts of those special
/// tokens, and prefix counts of argument tokens. Probing every unclosed
/// `[[` head with the plain scan rescans the tail per opener.
struct HeadExtentIndex {
    next_close: Vec<usize>,
    special_prefix: Vec<u32>,
    arg_prefix: Vec<u32>,
}

impl HeadExtentIndex {
    fn build(tokens: &[ExtractedToken<'_>]) -> Self {
        crate::work::record_work(tokens.len());
        let mut next_close = vec![tokens.len(); tokens.len() + 1];
        let mut close = tokens.len();
        for (index, token) in tokens.iter().enumerate().rev() {
            if matches!(
                token.token,
                Token::RightBlock | Token::RightLink | Token::InputEnd
            ) {
                close = index;
            }
            next_close[index] = close;
        }
        let mut special_prefix = vec![0_u32; tokens.len() + 1];
        let mut arg_prefix = vec![0_u32; tokens.len() + 1];
        for (index, token) in tokens.iter().enumerate() {
            let special = matches!(token.token, Token::LeftComment | Token::DoubleQuote)
                || (token.token == Token::LeftBlock
                    && head_name_may_be_iftags(tokens, index));
            special_prefix[index + 1] = special_prefix[index] + u32::from(special);
            let arg = !matches!(
                token.token,
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
            );
            arg_prefix[index + 1] = arg_prefix[index] + u32::from(arg);
        }
        Self {
            next_close,
            special_prefix,
            arg_prefix,
        }
    }
}

/// Whether the head at `start` could read as `iftags` (so `segment_at`
/// might jump): the name tokens after optional whitespace, collected only
/// while they stay a prefix of `iftags`. Over-approximating is safe; it
/// only disables the `head_extent` fast path for that head.
fn head_name_may_be_iftags(tokens: &[ExtractedToken<'_>], start: usize) -> bool {
    let mut index = start + 1;
    while tokens
        .get(index)
        .is_some_and(|t| t.token == Token::Whitespace)
    {
        index += 1;
    }
    let mut name = String::new();
    while let Some(token) = tokens.get(index) {
        if matches!(
            token.token,
            Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::RightBlock
                | Token::InputEnd
        ) {
            break;
        }
        name.push_str(token.slice);
        if name.len() > "iftags".len() {
            return false;
        }
        index += 1;
    }
    !name.is_empty() && "iftags".starts_with(&name.to_ascii_lowercase())
}

#[derive(Default)]
struct ScanMemos {
    module_skip_memo: std::cell::RefCell<std::collections::HashMap<usize, Option<usize>>>,
    table_measure_memo:
        std::cell::RefCell<std::collections::HashMap<(usize, usize), Option<Measure>>>,
    tabview_measure_memo: std::cell::RefCell<
        std::collections::HashMap<(usize, bool, bool), CachedTabViewMeasure>,
    >,
    measure_guard: std::cell::Cell<usize>,
    measure_guard_trips: std::cell::Cell<usize>,
    tab_body_scan_depth: std::cell::Cell<u32>,
    scan_reach: std::cell::Cell<usize>,
    head_extent_index: std::cell::RefCell<Option<std::rc::Rc<HeadExtentIndex>>>,
    segment_memo:
        std::cell::RefCell<std::collections::HashMap<usize, Option<SegmentHit>>>,
    head_extent_no_close_from: std::cell::Cell<Option<usize>>,
}

struct ScanWalkState {
    tabview_banned_lines: Vec<bool>,
    footnote_body_depth: usize,
    rejected_div_heads: Vec<(usize, usize)>,
    forced_div_pairs: Vec<(usize, usize)>,
}

impl ScanWalkState {
    fn new(line_count: usize) -> Self {
        ScanWalkState {
            tabview_banned_lines: vec![false; line_count],
            footnote_body_depth: 0,
            rejected_div_heads: Vec::new(),
            forced_div_pairs: Vec::new(),
        }
    }
}

#[derive(Default)]
struct ScanOutput {
    pairs: Vec<WikidotBlockPair>,
    head_event_bytes: BTreeSet<usize>,
    closer_event_bytes: BTreeSet<(WikidotBlockKind, usize)>,
    greedy_ranges: Vec<(usize, usize)>,
    iftags_elisions: Vec<Range<usize>>,
    footnote_body_ranges: std::cell::RefCell<BTreeSet<(usize, usize)>>,
}

struct ScanIndex<'a, 't> {
    tags: Vec<Cow<'t, str>>,
    zones: Vec<(usize, usize)>,
    code_candidates: &'a BTreeMap<usize, WikidotCodeCandidate>,
    line_of: Vec<usize>,
    line_first: Vec<usize>,
    heading_line: Vec<bool>,
    heading_line_end_bytes: Vec<usize>,
    heading_ranges: Vec<(usize, usize)>,
    head_dropped: Vec<bool>,
    surplus_div_heads: BTreeSet<usize>,
    vanishing_div_closers: BTreeSet<usize>,
    module_closers: Vec<usize>,
    iftags_closers: Vec<usize>,
    tab_closers: Vec<usize>,
    footnote_zones: Vec<(usize, usize)>,
    bib_ranges: Vec<(usize, usize)>,
    name_terminators: NameTerminators,
    comment_literal_regions: &'a LiteralRegionIndex,
    head_terminator_after: Vec<bool>,
}

struct Scanner<'a, 't> {
    tokens: &'a [ExtractedToken<'t>],
    source: &'t str,
    index: ScanIndex<'a, 't>,
    memos: ScanMemos,
    walk: ScanWalkState,
    output: ScanOutput,
}

impl<'a, 't> Scanner<'a, 't> {
    fn new(
        tokens: &'a [ExtractedToken<'t>],
        source: &'t str,
        page_info: &PageInfo<'t>,
        literal: &LiteralRegionIndex,
        comment_literal_regions: &'a LiteralRegionIndex,
        code_candidates: &'a BTreeMap<usize, WikidotCodeCandidate>,
        div_marks: &BTreeMap<usize, super::wikidot_state::WikidotDivStreamMark>,
    ) -> Self {
        let mut zone_ranges: Vec<(usize, usize)> = literal
            .ranges()
            .iter()
            .filter(|range| !non_opaque_literal_start(&source[range.start..]))
            .map(|range| (range.start, range.end))
            .collect();
        if source.contains("``") {
            zone_ranges.extend(
                crate::wikidot_raw_escape::rawold_escapes(source)
                    .into_iter()
                    .map(|escape| (escape.start, escape.end)),
            );
            zone_ranges.sort_unstable_by_key(|&(start, _)| start);
        }
        let mut zones: Vec<(usize, usize)> = Vec::new();
        for (range_start, range_end) in zone_ranges {
            let start = tokens.partition_point(|token| token.span_end() <= range_start);
            let end = tokens.partition_point(|token| token.span_start() < range_end);
            if start < end {
                if let Some(last) = zones.last_mut()
                    && start <= last.1
                {
                    last.1 = last.1.max(end);
                    continue;
                }
                zones.push((start, end));
            }
        }

        let mut line_of = vec![0_usize; tokens.len()];
        let mut head_terminator_after = vec![false; tokens.len() + 1];
        for index in (0..tokens.len()).rev() {
            head_terminator_after[index] = head_terminator_after[index + 1]
                || matches!(tokens[index].token, Token::RightBlock | Token::RightLink);
        }
        let mut line_first: Vec<usize> = Vec::new();
        let mut heading_line: Vec<bool> = Vec::new();
        let mut heading_line_end_bytes: Vec<usize> = Vec::new();
        let mut heading_ranges: Vec<(usize, usize)> = Vec::new();
        let mut line = 0_usize;
        let mut index = 0_usize;
        while index < tokens.len() {
            line_first.push(index);
            let mut first_content = None;
            let mut end_byte = source.len();
            let mut cursor = index;
            loop {
                if cursor >= tokens.len() {
                    break;
                }
                let token = &tokens[cursor];
                line_of[cursor] = line;
                if first_content.is_none()
                    && !matches!(
                        token.token,
                        Token::Quote | Token::Whitespace | Token::InputStart
                    )
                {
                    first_content = Some(token.token);
                }
                if matches!(token.token, Token::LineBreak | Token::ParagraphBreak) {
                    end_byte = token.span_start();
                    cursor += 1;
                    break;
                }
                cursor += 1;
            }
            let is_heading = first_content == Some(Token::Heading);
            heading_line.push(is_heading);
            if is_heading {
                heading_line_end_bytes.push(end_byte);
                heading_ranges.push((tokens[index].span_start(), end_byte));
            }
            index = cursor;
            line += 1;
        }

        let name_terminators = NameTerminators::build(tokens);
        let mut head_dropped = vec![false; tokens.len()];
        for line_idx in 0..line_first.len() {
            let start = line_first[line_idx];
            let end = line_first
                .get(line_idx + 1)
                .copied()
                .unwrap_or(tokens.len());
            let is_column = |token: Token| {
                matches!(
                    token,
                    Token::TableColumn
                        | Token::TableColumnRight
                        | Token::TableColumnCenter
                        | Token::TableColumnTitle
                )
            };
            let mut first_content: Option<usize> = None;
            let mut last_content: Option<usize> = None;
            let mut last_column_end: Option<usize> = None;
            for (offset, token) in tokens[start..end].iter().enumerate() {
                let t = start + offset;
                if is_column(token.token) {
                    last_column_end = Some(token.span_end());
                }
                if !matches!(
                    token.token,
                    Token::Whitespace
                        | Token::LineBreak
                        | Token::ParagraphBreak
                        | Token::InputEnd
                ) {
                    last_content = Some(t);
                    if first_content.is_none()
                        && !matches!(token.token, Token::Quote | Token::InputStart)
                    {
                        first_content = Some(t);
                    }
                }
            }
            let (Some(fc), Some(lc), Some(frag_start)) =
                (first_content, last_content, last_column_end)
            else {
                continue;
            };
            if !is_column(tokens[fc].token) || is_column(tokens[lc].token) {
                continue;
            }
            for t in start..end {
                if tokens[t].span_start() >= frag_start {
                    // L8.5: fragment-row div/collapsible heads stay visible
                    // so the pairing matrix can bind them (render-interior
                    // flat); every other head on the fragment keeps the
                    // legacy drop. Downstream head_valid still enforces
                    // div-EOL-only.
                    let keep =
                        matches!(
                            tokens[t].token,
                            Token::LeftBlock | Token::LeftBlockStar
                        ) && segment_head_name(tokens, &name_terminators, t, false)
                            .is_some_and(|(name, _)| {
                                let name = &source[name];
                                let base = name.strip_suffix('_').unwrap_or(name);
                                base.eq_ignore_ascii_case("div")
                                    || base.eq_ignore_ascii_case("collapsible")
                            });
                    if !keep {
                        head_dropped[t] = true;
                    }
                }
            }
        }

        let line_count = heading_line.len();

        let mut module_closers = Vec::new();
        let mut iftags_closers = Vec::new();
        let mut tab_closers = Vec::new();
        for index in 0..tokens.len() {
            if tokens[index].token == Token::LeftBlockEnd
                && let Some((name, _)) =
                    segment_head_name(tokens, &name_terminators, index, true)
            {
                if source[name.clone()].eq_ignore_ascii_case("module") {
                    module_closers.push(index);
                } else if source[name.clone()].eq_ignore_ascii_case("iftags") {
                    iftags_closers.push(index);
                } else if source[name.clone()].eq_ignore_ascii_case("tab")
                    || source[name].contains("[!--")
                {
                    tab_closers.push(index);
                }
            }
        }

        let mut scanner = Scanner {
            tokens,
            source,
            index: ScanIndex {
                tags: page_info.tags.clone(),
                zones,
                code_candidates,
                line_of,
                line_first,
                heading_line,
                heading_line_end_bytes,
                heading_ranges,
                head_dropped,
                surplus_div_heads: BTreeSet::new(),
                vanishing_div_closers: BTreeSet::new(),
                module_closers,
                iftags_closers,
                tab_closers,
                footnote_zones: Vec::new(),
                bib_ranges: Vec::new(),
                name_terminators,
                comment_literal_regions,
                head_terminator_after,
            },
            memos: ScanMemos::default(),
            walk: ScanWalkState::new(line_count),
            output: ScanOutput::default(),
        };
        scanner.index.footnote_zones = scanner.compute_footnote_zones();
        scanner.output.iftags_elisions = scanner.compute_iftags_elisions();
        let mut math_zones = scanner.compute_math_zones();
        if !math_zones.is_empty() {
            let mut zones = std::mem::take(&mut scanner.index.zones);
            zones.append(&mut math_zones);
            zones.sort_unstable();
            let mut merged: Vec<(usize, usize)> = Vec::with_capacity(zones.len());
            for (start, end) in zones {
                if let Some(last) = merged.last_mut()
                    && start <= last.1
                {
                    last.1 = last.1.max(end);
                } else {
                    merged.push((start, end));
                }
            }
            scanner.index.zones = merged;
        }
        // Live forms a single-line div head inside an enclosing div when its
        // own-line closer is followed by two further closers separated only
        // by whitespace. The own-line closer is consumed with the head and
        // the head's body starts on the next physical line.
        if !div_marks.is_empty() {
            for (index, token) in tokens.iter().enumerate() {
                if !matches!(token.token, Token::LeftBlock | Token::LeftBlockStar) {
                    continue;
                }
                let Some(mark) = div_marks.get(&token.span_start()) else {
                    continue;
                };
                if mark.balance_before == 0
                    || mark.own_line_closers == 0
                    || !scanner.line_prefix_clean(index)
                {
                    continue;
                }
                let line_end = source[token.span_start()..]
                    .find('\n')
                    .map_or(source.len(), |offset| token.span_start() + offset);
                let mut own_line_closer = None;
                for (closer, closer_token) in tokens.iter().enumerate().skip(index + 1) {
                    if closer_token.span_start() >= line_end {
                        break;
                    }
                    if scanner
                        .read_kind_closer(closer, WikidotBlockKind::Div)
                        .is_some()
                    {
                        own_line_closer = Some(closer);
                        break;
                    }
                }
                let Some(first_closer) = own_line_closer else {
                    continue;
                };
                let mut cursor = scanner
                    .read_kind_closer(first_closer, WikidotBlockKind::Div)
                    .map_or(first_closer + 1, |head| head.head_end);
                let mut surplus = 0;
                while surplus < 2 && cursor < tokens.len() {
                    while cursor < tokens.len()
                        && matches!(
                            tokens[cursor].token,
                            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
                        )
                    {
                        cursor += 1;
                    }
                    if let Some(closer) =
                        scanner.read_kind_closer(cursor, WikidotBlockKind::Div)
                    {
                        surplus += 1;
                        cursor = closer.head_end;
                    } else {
                        break;
                    }
                }
                if surplus < 2 {
                    continue;
                }
                scanner.index.surplus_div_heads.insert(index);
                for (closer, closer_token) in tokens.iter().enumerate().skip(index + 1) {
                    if closer_token.span_start() >= line_end {
                        break;
                    }
                    if scanner
                        .read_kind_closer(closer, WikidotBlockKind::Div)
                        .is_some()
                    {
                        scanner.index.vanishing_div_closers.insert(closer);
                    }
                }
            }
            for (index, token) in tokens.iter().enumerate() {
                if !matches!(token.token, Token::LeftBlock | Token::LeftBlockStar) {
                    continue;
                }
                let Some(mark) = div_marks.get(&token.span_start()) else {
                    continue;
                };
                if mark.balance_before != 0
                    || mark.own_line_closers == 0
                    || mark.line_initial_closers_after <= mark.balance_before
                    || !scanner.line_prefix_clean(index)
                {
                    continue;
                }
                let Some(head) = scanner.read_kind_head(index, WikidotBlockKind::Div)
                else {
                    continue;
                };
                if !head.has_args {
                    continue;
                }
                let line_end = source[token.span_start()..]
                    .find('\n')
                    .map_or(source.len(), |offset| token.span_start() + offset);
                let mut activated = false;
                for (closer, closer_token) in tokens.iter().enumerate().skip(index + 1) {
                    if closer_token.span_start() >= line_end {
                        break;
                    }
                    if scanner
                        .read_kind_closer(closer, WikidotBlockKind::Div)
                        .is_some()
                    {
                        scanner.index.vanishing_div_closers.insert(closer);
                        activated = true;
                    }
                }
                if activated {
                    scanner.index.surplus_div_heads.insert(index);
                }
            }
        }
        scanner
    }

    /// Byte ranges of each footnote body's first content line, mirroring
    /// `wikidot_footnote_zone_end()`: line-start blocks cannot own a line
    /// there, matching live.
    fn compute_footnote_zones(&self) -> Vec<(usize, usize)> {
        let mut zones = Vec::new();
        let mut index = 0usize;
        while index < self.tokens.len() {
            if self.tokens[index].token == Token::LeftBlock
                && let Some((name, name_end)) = segment_head_name(
                    self.tokens,
                    &self.index.name_terminators,
                    index,
                    false,
                )
                && name.start == self.tokens[index].span_end()
                && &self.source[name] == "footnote"
                && self
                    .tokens
                    .get(name_end)
                    .is_some_and(|token| token.token == Token::RightBlock)
            {
                let zone_end = self.footnote_zone_end_from(name_end + 1);
                let closer_byte = self
                    .footnote_closer_byte(name_end + 1)
                    .unwrap_or(self.source.len());
                zones.push((self.tokens[index].span_start(), zone_end.min(closer_byte)));
                index = name_end + 1;
                continue;
            }
            index += 1;
        }
        zones.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(zones.len());
        for (start, end) in zones {
            if let Some(previous) = merged.last_mut()
                && start <= previous.1
            {
                previous.1 = previous.1.max(end);
                continue;
            }
            merged.push((start, end));
        }
        merged
    }

    fn footnote_closer_byte(&self, mut index: usize) -> Option<usize> {
        while let Some(token) = self.tokens.get(index) {
            match token.token {
                Token::InputEnd => return None,
                Token::LeftComment => {
                    index = self.skip_comment(index)?;
                    continue;
                }
                Token::LeftBlock => {
                    if let Some((name, name_end)) = segment_head_name(
                        self.tokens,
                        &self.index.name_terminators,
                        index,
                        false,
                    ) && name.start == token.span_end()
                        && &self.source[name] == "footnote"
                        && self
                            .tokens
                            .get(name_end)
                            .is_some_and(|end| end.token == Token::RightBlock)
                    {
                        index = name_end + 1;
                        continue;
                    }
                }
                Token::LeftBlockEnd => {
                    if let Some((name, name_end)) = segment_head_name(
                        self.tokens,
                        &self.index.name_terminators,
                        index,
                        true,
                    ) && name.start == token.span_end()
                        && &self.source[name] == "footnote"
                        && self.tokens.get(name_end).is_some_and(|end| {
                            matches!(end.token, Token::RightBlock | Token::RightLink)
                        })
                    {
                        return Some(token.span_start());
                    }
                }
                _ => {}
            }
            index += 1;
        }
        None
    }

    fn footnote_zone_end_from(&self, mut index: usize) -> usize {
        let mut line_has_content = false;
        while let Some(token) = self.tokens.get(index) {
            match token.token {
                Token::InputEnd => return usize::MAX,
                Token::LeftComment => match self.skip_comment(index) {
                    Some(next) => {
                        index = next;
                        continue;
                    }
                    None => unreachable!(),
                },
                Token::LineBreak | Token::ParagraphBreak => {
                    if line_has_content {
                        return token.span_end();
                    }
                }
                Token::Whitespace | Token::InputStart => {}
                Token::DiscardedControl => {
                    if token.slice == "\u{000c}" {
                        line_has_content = true;
                    }
                }
                Token::LeftBlockEnd => {
                    if let Some((name, name_end)) = segment_head_name(
                        self.tokens,
                        &self.index.name_terminators,
                        index,
                        true,
                    ) && name.start == token.span_end()
                        && &self.source[name] == "footnote"
                        && self.tokens.get(name_end).is_some_and(|end| {
                            matches!(end.token, Token::RightBlock | Token::RightLink)
                        })
                    {
                        return usize::MAX;
                    }
                    line_has_content = true;
                }
                _ => {
                    let slice = token.slice;
                    if slice.contains('\n') {
                        let mut offset = 0usize;
                        let mut segments = slice.split('\n').peekable();
                        while let Some(line) = segments.next() {
                            let line_content =
                                line.chars().any(|character| !character.is_whitespace());
                            if segments.peek().is_some() {
                                if line_has_content || line_content {
                                    return token.span_start() + offset + line.len() + 1;
                                }
                                offset += line.len() + 1;
                            } else if line_content {
                                line_has_content = true;
                            }
                        }
                    } else {
                        line_has_content = true;
                    }
                }
            }
            index += 1;
        }
        usize::MAX
    }

    fn in_footnote_first_line(&self, byte: usize) -> bool {
        let index = self
            .index
            .footnote_zones
            .partition_point(|(start, _)| *start < byte);
        index > 0 && byte < self.index.footnote_zones[index - 1].1
    }

    /// Whether the parser collects this line as single-line content (a native
    /// list item or heading line), where a legacy table head cannot form.
    fn on_single_line_content_line(&self, index: usize) -> bool {
        if self.on_heading_line(index) {
            return true;
        }
        let byte = self.tokens[index].span_start();
        let line_start = self.source[..byte]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let line = self.source[line_start..]
            .split('\n')
            .next()
            .unwrap_or_default();
        let (_, rest) = crate::preproc::quote_depth_and_body(line);
        let mut bytes = rest.bytes();
        matches!(bytes.next(), Some(b'*' | b'#'))
            && matches!(bytes.next(), Some(b' ' | b'\t'))
    }

    fn zone_end(&self, index: usize) -> Option<usize> {
        let zone = self.index.zones.partition_point(|zone| zone.0 <= index);
        if zone == 0 {
            return None;
        }
        let (_, end) = self.index.zones[zone - 1];
        (index < end).then_some(end)
    }

    fn token_at_or_after(&self, byte: usize) -> usize {
        self.tokens
            .partition_point(|token| token.span_start() < byte)
    }

    fn head_byte(&self, head: usize) -> usize {
        self.tokens[head].span_start()
    }

    fn on_heading_line(&self, index: usize) -> bool {
        self.index.heading_line[self.index.line_of[index]]
    }

    fn starts_line(&self, index: usize) -> bool {
        let first = self.index.line_first[self.index.line_of[index]];
        self.tokens[first..index].iter().all(|token| {
            matches!(
                token.token,
                Token::Quote | Token::Whitespace | Token::InputStart
            )
        })
    }

    fn followed_by_break(&self, mut index: usize) -> bool {
        while let Some(token) = self.tokens.get(index) {
            match token.token {
                Token::Whitespace
                    if token.slice.bytes().all(|b| matches!(b, b' ' | b'\t')) =>
                {
                    index += 1;
                }
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return true;
                }
                _ => return false,
            }
        }
        true
    }

    fn skip_comment(&self, index: usize) -> Option<usize> {
        let tokens = self.tokens;
        if self
            .index
            .comment_literal_regions
            .contains(tokens.get(index)?.span_start())
        {
            return Some(index + 1);
        }
        let literal_index = index + 1;
        let mut index = literal_index;
        let mut hyphens = 0_usize;
        while let Some(token) = tokens.get(index) {
            if token.token == Token::InputEnd {
                return Some(literal_index);
            }
            let trailing_hyphens = token
                .slice
                .bytes()
                .rev()
                .take_while(|byte| *byte == b'-')
                .count();
            if trailing_hyphens >= 2
                && trailing_hyphens < token.len()
                && tokens.get(index + 1).is_some_and(|next| {
                    next.token == Token::RightBracket && next.slice == "]"
                })
            {
                let close_end = tokens[index + 1].span_end();
                if close_end >= "--]".len()
                    && self
                        .index
                        .comment_literal_regions
                        .contains(close_end - "--]".len())
                {
                    hyphens = 0;
                    index += 2;
                    continue;
                }
                return Some(index + 2);
            }
            if !token.is_empty() && token.slice.bytes().all(|byte| byte == b'-') {
                hyphens += token.len();
                index += 1;
                continue;
            }
            if hyphens >= 2 && token.token == Token::RightBracket && token.slice == "]" {
                let close_end = token.span_end();
                if close_end >= "--]".len()
                    && self
                        .index
                        .comment_literal_regions
                        .contains(close_end - "--]".len())
                {
                    hyphens = 0;
                    index += 1;
                    continue;
                }
                return Some(index + 1);
            }
            hyphens = 0;
            index += 1;
        }
        Some(literal_index)
    }

    fn compute_iftags_elisions(&self) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        let mut index = 0usize;
        while index < self.tokens.len() {
            if let Some(zone_end) = self.zone_end(index) {
                index = zone_end;
                continue;
            }
            if self.tokens[index].token == Token::LeftBlock
                && let Some(segment) = self.segment_at(index)
            {
                let start = self.tokens[index].span_start();
                if segment.include_body {
                    ranges.push(start..segment.body.start);
                    ranges.push(segment.body.end..segment.range_end);
                } else {
                    ranges.push(start..segment.range_end);
                }
                index = segment.end.max(index + 1);
                continue;
            }
            index += 1;
        }
        ranges
    }

    fn segment_at(&self, start: usize) -> Option<SegmentHit> {
        if let Some(cached) = self.memos.segment_memo.borrow().get(&start) {
            return cached.clone();
        }
        let result = self.segment_at_uncached(start);
        self.memos
            .segment_memo
            .borrow_mut()
            .insert(start, result.clone());
        result
    }

    fn segment_at_uncached(&self, start: usize) -> Option<SegmentHit> {
        let tokens = self.tokens;
        if tokens[start].token != Token::LeftBlock {
            return None;
        }
        let (name, after_name) =
            segment_head_name(tokens, &self.index.name_terminators, start, false)?;
        if !self.source[name].eq_ignore_ascii_case("iftags") {
            return None;
        }
        let spec_start = tokens.get(after_name)?.span_start();
        let mut index = after_name;
        let (spec_end, head_end_byte) = loop {
            let token = tokens.get(index)?;
            match token.token {
                Token::RightBlock => {
                    break (token.span_start(), token.span_end());
                }
                Token::InputEnd => return None,
                _ => index += 1,
            }
        };
        let spec = self.source[spec_start..spec_end].trim();
        let conditions = if spec.is_empty() {
            Vec::new()
        } else {
            crate::parsing::ElementCondition::parse_with_commas(spec)
        };
        let include_body = iftags_conditions_match(&conditions, &self.index.tags);
        let head_end_index = index + 1;
        let next_closer = self
            .index
            .iftags_closers
            .partition_point(|closer| *closer < head_end_index);
        self.index.iftags_closers.get(next_closer)?;
        let body_start = tokens
            .get(head_end_index)
            .map_or(head_end_byte, |token| token.span_start());
        let mut depth = 1usize;
        index = head_end_index;
        let (body_end, closer_end) = loop {
            let token = tokens.get(index)?;
            match token.token {
                Token::InputEnd => return None,
                Token::LeftBlock => {
                    if let Some((inner, _)) = segment_head_name(
                        tokens,
                        &self.index.name_terminators,
                        index,
                        true,
                    ) && self.source[inner].eq_ignore_ascii_case("iftags")
                    {
                        depth += 1;
                    }
                }
                Token::LeftBlockEnd => {
                    if let Some((inner, _)) = segment_head_name(
                        tokens,
                        &self.index.name_terminators,
                        index,
                        true,
                    ) && self.source[inner].eq_ignore_ascii_case("iftags")
                    {
                        depth -= 1;
                        if depth == 0 {
                            let closer_start = token.span_start();
                            let mut end_index = index;
                            let closer_end = loop {
                                let end_token = tokens.get(end_index)?;
                                match end_token.token {
                                    Token::RightBlock => {
                                        break end_token.span_end();
                                    }
                                    Token::RightLink => {
                                        break end_token.span_start() + 2;
                                    }
                                    Token::LineBreak
                                    | Token::ParagraphBreak
                                    | Token::InputEnd => {
                                        return None;
                                    }
                                    _ => end_index += 1,
                                }
                            };
                            break (closer_start, closer_end);
                        }
                    }
                }
                _ => {}
            }
            index += 1;
        };
        Some(SegmentHit {
            include_body,
            head_end: head_end_index,
            end: self.token_at_or_after(closer_end),
            body: body_start..body_end,
            range_end: closer_end,
        })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct HeadSegment {
    body_start: usize,
    body_end: usize,
    include_body: bool,
}

struct HeadRead {
    name: String,
    flag_star: bool,
    flag_score: bool,
    borrowed: bool,
    segment: bool,
    head_end: usize,
    name_end: usize,
    head_segments: Vec<HeadSegment>,
    name_fused: bool,
    has_args: bool,
}

enum ScoredAliasSwallow {
    Accepted(usize),
    Pass2Absorbed {
        close_tail: usize,
        swallowed_close: usize,
        swallowed_close_end: usize,
    },
}

impl<'a, 't> Scanner<'a, 't> {
    fn read_head(&self, start: usize, end: bool) -> Option<HeadRead> {
        let first = self.tokens.get(start)?;
        let flag_star = match (end, first.token) {
            (false, Token::LeftBlock) => false,
            (false, Token::LeftBlockStar) => true,
            (true, Token::LeftBlockEnd) => false,
            _ => return None,
        };
        let mut j = start + 1;
        let mut text = String::new();
        let mut edited = false;
        let mut segment_consumed = false;
        let mut head_segments = Vec::new();
        let mut name_fused = false;
        let mut fused_completion = None;
        let (name_end, terminator) = loop {
            let token = self.tokens.get(j)?;
            match token.token {
                Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::RightBlock => break (j, token.token),
                Token::DiscardedControl
                    if matches!(token.slice, "\u{000b}" | "\u{000c}") =>
                {
                    break (j, token.token);
                }
                Token::InputEnd => return None,
                Token::LeftComment => {
                    j = self.skip_comment(j)?;
                    edited = true;
                }
                Token::LeftBlock => {
                    if let Some(segment) = self.segment_at(j) {
                        segment_consumed = true;
                        edited = true;
                        if segment.include_body {
                            text.push_str(&self.source[segment.body.clone()]);
                        }
                        head_segments.push(HeadSegment {
                            body_start: self.token_at_or_after(segment.body.start),
                            body_end: self.token_at_or_after(segment.body.end),
                            include_body: segment.include_body,
                        });
                        let straddle = self.tokens.get(segment.end.wrapping_sub(1));
                        let completes =
                            straddle.is_some_and(|token| {
                                token.token == Token::RightLink
                                    && token.span_start() < segment.range_end
                                    && segment.range_end < token.span_end()
                            }) && self.tokens.get(segment.end).is_some_and(|token| {
                                token.token == Token::RightBracket
                                    && token.span_start() == segment.range_end + 1
                            });
                        if completes {
                            fused_completion = Some(segment.end + 1);
                            break (segment.end - 1, Token::RightBlock);
                        }
                        j = segment.end;
                    } else {
                        text.push_str(token.slice);
                        j += 1;
                    }
                }
                Token::RightLink => {
                    if end || segment_consumed || edited {
                        name_fused = true;
                        break (j, token.token);
                    }
                    text.push_str(token.slice);
                    j += 1;
                }
                _ => {
                    text.push_str(token.slice);
                    j += 1;
                }
            }
            if j - start > 8192 {
                return None;
            }
            // No block name is anywhere near this long, and a name that
            // already spans another opener can never classify; stop
            // instead of collecting an unclosed no-whitespace tail as a
            // name once per opener. A long single-head name (a URL in
            // [[https://... label]]) must still read as a head so the
            // scan skips it whole.
            if text.len() > 64 && text.contains("[[") {
                return None;
            }
        };
        let trimmed = trim_wikidot_ascii(&text);
        if trimmed.is_empty() {
            return None;
        }
        if edited && (trimmed.contains(char::is_whitespace) || trimmed.contains("]]")) {
            return None;
        }
        let flag_score = !end && trimmed.ends_with('_');
        let name = if flag_score {
            let stripped = trimmed.strip_suffix('_').unwrap_or(trimmed);
            if stripped.ends_with('_') {
                return None;
            }
            stripped
        } else {
            trimmed
        };
        let (head_end, has_args) = match fused_completion {
            Some(head_end) => (head_end, false),
            None if end => (self.closer_extent(name_end, terminator)?, false),
            None => self.head_extent(name_end, terminator)?,
        };
        Some(HeadRead {
            name: name.to_string(),
            flag_star,
            flag_score,
            borrowed: !edited,
            segment: segment_consumed,
            head_end,
            name_end,
            head_segments,
            name_fused,
            has_args,
        })
    }

    fn head_extent(&self, name_end: usize, terminator: Token) -> Option<(usize, bool)> {
        match terminator {
            Token::RightBlock | Token::RightLink => return Some((name_end + 1, false)),
            Token::InputEnd => return None,
            _ => {}
        }
        // A plain step-over scan that reached InputEnd without a close
        // proves every later head extent also has no close: probing each
        // unclosed comment/quote/iftags-bearing head would otherwise
        // rescan the tail per opener.
        if self
            .memos
            .head_extent_no_close_from
            .get()
            .is_some_and(|from| from <= name_end)
            || !self
                .index
                .head_terminator_after
                .get(name_end + 1)
                .copied()
                .unwrap_or(false)
        {
            return None;
        }
        // Fast path for long argument scans with no comment, quote, or
        // iftags segment before the first close token: the plain scan
        // below would step over every token to that close (or to the
        // 16384-token cap / InputEnd) for each unclosed head.
        if self.tokens.len() - (name_end + 1) > 512 {
            let index = {
                let mut slot = self.memos.head_extent_index.borrow_mut();
                std::rc::Rc::clone(slot.get_or_insert_with(|| {
                    std::rc::Rc::new(HeadExtentIndex::build(self.tokens))
                }))
            };
            let start = name_end + 1;
            let close = index.next_close[start];
            if index.special_prefix[close] == index.special_prefix[start] {
                if close >= self.tokens.len()
                    || self.tokens[close].token == Token::InputEnd
                {
                    self.memos.head_extent_no_close_from.set(Some(
                        self.memos
                            .head_extent_no_close_from
                            .get()
                            .map_or(name_end, |from| from.min(name_end)),
                    ));
                    return None;
                }
                if close - name_end > 16384 {
                    return None;
                }
                let has_args = index.arg_prefix[close + 1] > index.arg_prefix[start];
                return Some((close + 1, has_args));
            }
        }
        let mut has_args = false;
        let mut in_double = false;
        let mut previous = Token::Whitespace;
        let mut plain_walk = true;
        let mut j = name_end + 1;
        loop {
            let token = self.tokens.get(j)?;
            if !matches!(
                token.token,
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
            ) {
                has_args = true;
            }
            match token.token {
                Token::InputEnd => {
                    if plain_walk {
                        self.memos.head_extent_no_close_from.set(Some(
                            self.memos
                                .head_extent_no_close_from
                                .get()
                                .map_or(name_end, |from| from.min(name_end)),
                        ));
                    }
                    return None;
                }
                Token::RightBlock | Token::RightLink if !in_double => {
                    return Some((j + 1, has_args));
                }
                Token::RightBlock | Token::RightLink => {
                    plain_walk = false;
                    let mut k = j + 1;
                    let closes_on_line = loop {
                        match self.tokens.get(k) {
                            None => break false,
                            Some(ahead) => match ahead.token {
                                Token::DoubleQuote => break true,
                                Token::LineBreak
                                | Token::ParagraphBreak
                                | Token::InputEnd => break false,
                                _ => k += 1,
                            },
                        }
                    };
                    if !closes_on_line
                        || crate::parsing::wikidot_block_shapes::wikidot_row_head_follows(
                            self.source,
                            token.span_end(),
                        )
                    {
                        return Some((j + 1, has_args));
                    }
                    previous = token.token;
                    j += 1;
                }
                Token::DoubleQuote if in_double => {
                    in_double = false;
                    previous = token.token;
                    j += 1;
                }
                Token::DoubleQuote
                    if matches!(
                        previous,
                        Token::Whitespace
                            | Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::Equals
                            | Token::Pipe
                    ) =>
                {
                    in_double = true;
                    previous = token.token;
                    j += 1;
                }
                Token::LeftComment if !in_double => {
                    plain_walk = false;
                    previous = Token::LeftComment;
                    j = self.skip_comment(j)?;
                }
                Token::LeftBlock if !in_double => {
                    previous = Token::LeftBlock;
                    if let Some(segment) = self.segment_at(j) {
                        plain_walk = false;
                        let straddle = self.tokens.get(segment.end.wrapping_sub(1));
                        let completes =
                            straddle.is_some_and(|token| {
                                token.token == Token::RightLink
                                    && token.span_start() < segment.range_end
                                    && segment.range_end < token.span_end()
                            }) && self.tokens.get(segment.end).is_some_and(|token| {
                                token.token == Token::RightBracket
                                    && token.span_start() == segment.range_end + 1
                            });
                        if completes {
                            return Some((segment.end + 1, has_args));
                        }
                        j = segment.end;
                    } else {
                        j += 1;
                    }
                }
                _ => {
                    // A close token passed inside quotes could close a
                    // later head whose scan starts outside the quote, so
                    // it breaks the absence proof.
                    if in_double
                        && matches!(token.token, Token::RightBlock | Token::RightLink)
                    {
                        plain_walk = false;
                    }
                    previous = token.token;
                    j += 1;
                }
            }
            if j - name_end > 16384 {
                return None;
            }
        }
    }

    fn closer_extent(&self, name_end: usize, terminator: Token) -> Option<usize> {
        match terminator {
            Token::RightBlock | Token::RightLink => Some(name_end + 1),
            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => {
                let mut j = name_end + 1;
                let mut saw_break = terminator != Token::Whitespace;
                loop {
                    let token = self.tokens.get(j)?;
                    match token.token {
                        Token::Whitespace => j += 1,
                        Token::LineBreak if !saw_break => {
                            saw_break = true;
                            j += 1;
                        }
                        Token::RightBlock | Token::RightLink => return Some(j + 1),
                        _ => return None,
                    }
                }
            }
            _ => None,
        }
    }

    fn classify(&self, head: &HeadRead) -> Option<BlockKind> {
        let block = get_block_rule_with_name_for_layout(&head.name, Layout::Wikidot)?;
        let actionable = if head.borrowed {
            true
        } else if head.segment {
            head_seam_forms_block(block, Layout::Wikidot)
        } else {
            !head_word_never_resolves(block, Layout::Wikidot)
        };
        if !actionable {
            return None;
        }
        if head.flag_star && !block.accepts_star() {
            return None;
        }
        if head.flag_score && !block.accepts_score() {
            return None;
        }
        Some(block.kind())
    }

    fn kind_of(kind: BlockKind) -> Option<WikidotBlockKind> {
        Some(match kind {
            BlockKind::Div => WikidotBlockKind::Div,
            BlockKind::Collapsible => WikidotBlockKind::Collapsible,
            BlockKind::Note => WikidotBlockKind::Note,
            BlockKind::AlignCenter => WikidotBlockKind::AlignCenter,
            BlockKind::AlignRight => WikidotBlockKind::AlignRight,
            BlockKind::AlignLeft => WikidotBlockKind::AlignLeft,
            BlockKind::AlignJustify => WikidotBlockKind::AlignJustify,
            BlockKind::TabView => WikidotBlockKind::TabView,
            BlockKind::Tab => WikidotBlockKind::Tab,
            BlockKind::Table => WikidotBlockKind::Table,
            BlockKind::TableRow => WikidotBlockKind::Row,
            BlockKind::TableCellRegular | BlockKind::TableCellHeader => {
                WikidotBlockKind::Cell
            }
            _ => return None,
        })
    }

    fn bare_head(&self, head: &HeadRead) -> bool {
        head.head_end == head.name_end + 1
            && matches!(
                self.tokens[head.name_end].token,
                Token::RightBlock | Token::RightLink
            )
    }

    fn user_closer_eating_range(
        &self,
        index: usize,
        head: &HeadRead,
    ) -> Option<(usize, usize)> {
        let sep = self.tokens.get(head.name_end)?;
        if sep.token != Token::Whitespace
            && !matches!(
                self.source
                    .as_bytes()
                    .get(sep.span_start().saturating_sub(1)),
                Some(b' ' | b'\t')
            )
        {
            return None;
        }
        let head_start = self.tokens[index].span_start();
        let head_close_token = self.tokens.get(head.head_end.checked_sub(1)?)?;
        if !matches!(head_close_token.token, Token::RightBlock | Token::RightLink) {
            return None;
        }
        let body = self
            .source
            .get(sep.span_start()..head_close_token.span_start())?;
        if !body.contains('\n') || body.contains(']') || !body.contains("[[/") {
            return None;
        }
        Some((head_start, head_close_token.span_end()))
    }

    fn iframe_greedy_tail_range(
        &self,
        index: usize,
        head: &HeadRead,
    ) -> Option<(usize, usize)> {
        let head_end_token = self.tokens.get(head.head_end.checked_sub(1)?)?;
        if !matches!(head_end_token.token, Token::RightBlock | Token::RightLink) {
            return None;
        }
        let close_start = head_end_token.span_start();
        let head_start = self.tokens[index].span_start();
        let head_text = self.source.get(head_start..close_start)?;
        let inner = head_text.strip_prefix("[[")?;
        let (name, rest) = inner.split_once([' ', '\t'])?;
        if !name.eq_ignore_ascii_case("iframe") {
            return None;
        }
        let url = rest.trim_start_matches([' ', '\t']);
        if url.is_empty() || url.contains([' ', '\t', '[', ']', '\n', '\r']) {
            return None;
        }
        let (_, tail_end) = crate::parsing::rule::impls::wikidot_greedy_tail(
            self.source,
            url,
            close_start,
            &self.output.iftags_elisions,
        )?;
        Some((close_start, tail_end))
    }

    fn line_quote_depth(&self, index: usize) -> usize {
        let line = self.index.line_of[index];
        let first = self.index.line_first[line];
        let mut depth = 0_usize;
        let mut t = first;
        while t < self.tokens.len() {
            match self.tokens[t].token {
                Token::Quote => depth += self.tokens[t].len(),
                Token::Whitespace | Token::InputStart => {}
                _ => break,
            }
            t += 1;
        }
        depth
    }

    fn quote_depth_outside(&self, index: usize, head_depth: usize) -> bool {
        let depth = self.line_quote_depth(index);
        depth > head_depth || (head_depth > 0 && depth == 0)
    }

    fn skip_tabview_iftags(&self, mut pos: usize, limit: usize) -> usize {
        if pos >= limit {
            return pos;
        }
        let byte = self.tokens[pos].span_start();
        if let Some(range) = self
            .output
            .iftags_elisions
            .iter()
            .find(|range| range.contains(&byte))
        {
            while pos < limit && self.tokens[pos].span_start() < range.end {
                pos += 1;
            }
            return pos;
        }
        if self.tokens[pos].token == Token::LeftBlock {
            let mut probe = pos + 1;
            while probe < limit && self.tokens[probe].token == Token::Whitespace {
                probe += 1;
            }
            if probe < limit
                && self.tokens[probe].slice.eq_ignore_ascii_case("iftags")
                && probe + 1 < limit
                && matches!(
                    self.tokens[probe + 1].token,
                    Token::Whitespace | Token::RightBlock | Token::LineBreak
                )
            {
                probe += 1;
                while probe < limit && self.tokens[probe].token != Token::RightBlock {
                    probe += 1;
                }
                if probe < limit && self.tokens[probe].token == Token::RightBlock {
                    return probe + 1;
                }
            }
        }
        if self.tokens[pos].token == Token::LeftBlockEnd {
            let mut probe = pos + 1;
            while probe < limit && self.tokens[probe].token == Token::Whitespace {
                probe += 1;
            }
            if probe < limit
                && self.tokens[probe].slice.eq_ignore_ascii_case("iftags")
                && probe + 1 < limit
                && self.tokens[probe + 1].token == Token::RightBlock
            {
                return probe + 2;
            }
        }
        pos
    }

    fn skip_tabview_close_space(&self, mut pos: usize, limit: usize) -> Option<usize> {
        loop {
            pos = self.skip_structure_space(pos, limit)?;
            if pos >= limit || self.tokens[pos].token != Token::DiscardedControl {
                return Some(pos);
            }
            pos += 1;
        }
    }

    fn skip_tabview_structure_space(&self, pos: usize, limit: usize) -> Option<usize> {
        let next = self.skip_tabview_close_space(pos, limit)?;
        if (pos..next).any(|t| self.tokens[t].token == Token::ParagraphBreak) {
            None
        } else {
            Some(next)
        }
    }

    fn bare_tabview_closer(&self, close: &HeadRead) -> bool {
        (close.name_end..close.head_end.saturating_sub(1)).all(|token| {
            matches!(
                self.tokens[token].token,
                Token::DiscardedControl
                    if matches!(self.tokens[token].slice, "\u{000b}" | "\u{000c}")
            )
        })
    }

    fn bare_note_head_trailing_break(&self, head_index: usize) -> bool {
        let start = self.tokens[head_index].span_start();
        let Some(rest) = self.source.get(start..) else {
            return false;
        };
        let Some(head) = rest.get(.."[[note]]".len()) else {
            return false;
        };
        if !head.eq_ignore_ascii_case("[[note]]") {
            return false;
        }
        let after_head = &rest["[[note]]".len()..];
        let trailing = after_head
            .bytes()
            .take_while(|byte| {
                byte.is_ascii_whitespace() && !matches!(byte, b'\n' | b'\r')
            })
            .count();
        trailing > 0 && matches!(after_head.as_bytes().get(trailing), Some(b'\n' | b'\r'))
    }

    fn footnote_literal_div_head(&self, head: &HeadRead) -> bool {
        if self.walk.footnote_body_depth == 0 || head.flag_score {
            return false;
        }
        let Some(end_token) = head
            .head_end
            .checked_sub(1)
            .and_then(|index| self.tokens.get(index))
        else {
            return false;
        };
        crate::parsing::wikidot_block_shapes::wikidot_footnote_div_body_literalizes(
            self.source,
            end_token.span_end(),
        )
    }

    fn scored_alias_literal_div_head(&self, head: &HeadRead) -> bool {
        let mut idx = head.head_end;
        let mut saw_break = false;
        let mut skipped_comment = false;
        while let Some(token) = self.tokens.get(idx) {
            match token.token {
                Token::Whitespace => idx += 1,
                Token::LineBreak | Token::ParagraphBreak => {
                    saw_break = true;
                    idx += 1;
                }
                Token::LeftComment if saw_break => {
                    let Some(after_comment) = self.skip_comment(idx) else {
                        unreachable!()
                    };
                    let mut probe = after_comment;
                    while matches!(
                        self.tokens.get(probe).map(|t| t.token),
                        Some(Token::Whitespace)
                    ) {
                        probe += 1;
                    }
                    if matches!(
                        self.tokens.get(probe).map(|t| t.token),
                        Some(Token::LineBreak | Token::ParagraphBreak)
                    ) {
                        skipped_comment = true;
                        idx = probe + 1;
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        if !saw_break {
            return false;
        }
        let Some(alias_head) = self.read_head(idx, false) else {
            return false;
        };
        if !alias_head.flag_score {
            return false;
        }
        if skipped_comment && !alias_head.name.eq_ignore_ascii_case("a") {
            return false;
        }
        let close_names: &[&str] = if alias_head.name.eq_ignore_ascii_case("span") {
            &["span"]
        } else if alias_head.name.eq_ignore_ascii_case("a") {
            &["a", "anchor"]
        } else {
            return false;
        };
        let Some(alias_end_byte) = alias_head
            .head_end
            .checked_sub(1)
            .and_then(|end| self.tokens.get(end))
            .map(|token| token.span_end())
        else {
            unreachable!()
        };
        let rest = &self.source[alias_end_byte..];
        let mut pos = 0;
        while let Some(rel) = rest[pos..].find("[[/") {
            let start = pos + rel + 3;
            let Some(close_rel) = rest[start..].find("]]") else {
                break;
            };
            let closer = rest[start..start + close_rel].trim();
            if close_names
                .iter()
                .any(|expected| closer.eq_ignore_ascii_case(expected))
            {
                return true;
            }
            pos = start + close_rel + 2;
        }
        false
    }

    /// When an attributed `[[div ...]]` / `[[div_ ...]]` opener is followed by
    /// a paired scored `[[span_]]` or `[[a_]]` and an early `[[/div]]` (or
    /// same-line `[[/div]][[/div]]`) ending in ` *\n`, check whether enough
    /// downstream `[[/div]]` closers remain (`>= open_depth + 1`) to close both
    /// any enclosing open divs and this opener. Returns the token index right
    /// after the swallowed closer line's break when accepted.
    fn scored_alias_swallowed_close_end(
        &self,
        head: &HeadRead,
        end: usize,
        events: &[Event],
    ) -> Option<ScoredAliasSwallow> {
        if self.bare_head(head) {
            return None;
        }
        let mut idx = head.head_end;
        let mut saw_break = false;
        let mut skipped_comment = false;
        while idx < end {
            match self.tokens[idx].token {
                Token::Whitespace => idx += 1,
                Token::LineBreak | Token::ParagraphBreak => {
                    saw_break = true;
                    idx += 1;
                }
                Token::LeftComment if saw_break => {
                    let Some(after_comment) = self.skip_comment(idx) else {
                        unreachable!()
                    };
                    let mut probe = after_comment;
                    while probe < end && self.tokens[probe].token == Token::Whitespace {
                        probe += 1;
                    }
                    if probe < end
                        && matches!(
                            self.tokens[probe].token,
                            Token::LineBreak | Token::ParagraphBreak
                        )
                    {
                        skipped_comment = true;
                        idx = probe + 1;
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        if !saw_break {
            return None;
        }
        let alias_head = self.read_head(idx, false)?;
        if !alias_head.flag_score {
            return None;
        }
        if skipped_comment && !alias_head.name.eq_ignore_ascii_case("a") {
            return None;
        }
        let close_names: &[&str] = if alias_head.name.eq_ignore_ascii_case("span") {
            &["span"]
        } else if alias_head.name.eq_ignore_ascii_case("a") {
            &["a", "anchor"]
        } else {
            return None;
        };
        let mut pos = alias_head.head_end;
        let mut closed_alias = false;
        let mut alias_depth = 1usize;
        let mut deferred_anchor = false;
        let mut swallowed_div_in_alias: Option<(usize, usize)> = None;
        let mut in_alias_tag_tail: Option<usize> = None;
        while pos < end {
            match self.tokens[pos].token {
                Token::LeftBlockEnd => {
                    if let Some(end_head) = self.read_head(pos, true) {
                        if close_names
                            .iter()
                            .any(|expected| end_head.name.eq_ignore_ascii_case(expected))
                        {
                            pos = end_head.head_end;
                            alias_depth -= 1;
                            if alias_depth == 0 {
                                closed_alias = true;
                                break;
                            }
                            continue;
                        }
                        if end_head.name.eq_ignore_ascii_case("div")
                            && swallowed_div_in_alias.is_none()
                        {
                            swallowed_div_in_alias = Some((pos, end_head.head_end));
                            pos = end_head.head_end;
                            continue;
                        }
                        if in_alias_tag_tail.is_none()
                            && !end_head.name.eq_ignore_ascii_case("a")
                            && !end_head.name.eq_ignore_ascii_case("anchor")
                            && !end_head.name.eq_ignore_ascii_case("span")
                        {
                            let mut after_rb = end_head.head_end;
                            while after_rb < end
                                && self.tokens[after_rb].token == Token::Whitespace
                            {
                                after_rb += 1;
                            }
                            if after_rb < end
                                && matches!(
                                    self.tokens[after_rb].token,
                                    Token::LineBreak | Token::ParagraphBreak
                                )
                            {
                                in_alias_tag_tail = Some(after_rb + 1);
                            }
                        }
                        pos = end_head.head_end;
                        continue;
                    }
                    pos += 1;
                }
                Token::LeftBlock => {
                    if let Some(nested) = self.read_head(pos, false) {
                        if nested.name.eq_ignore_ascii_case("div") {
                            return None;
                        }
                        if close_names
                            .iter()
                            .any(|expected| nested.name.eq_ignore_ascii_case(expected))
                        {
                            alias_depth += 1;
                            deferred_anchor |= alias_head.name.eq_ignore_ascii_case("a")
                                && !nested.flag_score;
                        }
                        if in_alias_tag_tail.is_none()
                            && !nested.name.eq_ignore_ascii_case("a")
                            && !nested.name.eq_ignore_ascii_case("anchor")
                            && !nested.name.eq_ignore_ascii_case("span")
                        {
                            let mut after_rb = nested.head_end;
                            while after_rb < end
                                && self.tokens[after_rb].token == Token::Whitespace
                            {
                                after_rb += 1;
                            }
                            if after_rb < end
                                && matches!(
                                    self.tokens[after_rb].token,
                                    Token::LineBreak | Token::ParagraphBreak
                                )
                            {
                                in_alias_tag_tail = Some(after_rb + 1);
                            }
                        }
                        pos = nested.head_end;
                        continue;
                    }
                    pos += 1;
                }
                _ => pos += 1,
            }
        }
        if !closed_alias {
            return None;
        }
        // REFCORR219 (#534): when a `]] *\n`-terminated tag (such as `[[note]]\n`)
        // sits inside the scored alias body, `Div`'s DOTALL opener swallows the
        // scored alias start token and everything through that tag's newline,
        // leaving the alias closer orphaned inside the div body.
        if swallowed_div_in_alias.is_none()
            && let Some(close_tail) = in_alias_tag_tail
            && close_tail < end
        {
            let open_depth = events
                .iter()
                .filter(|ev| ev.kind == WikidotBlockKind::Div)
                .fold(0usize, |depth, ev| {
                    if ev.is_close {
                        depth.saturating_sub(1)
                    } else {
                        depth + 1
                    }
                });
            let needed_closers = open_depth + 1;
            let mut found_closers = 0usize;
            let mut scan = close_tail;
            while scan < end && found_closers < needed_closers {
                if self.tokens[scan].token == Token::LeftBlockEnd
                    && let Some(close_head) =
                        self.read_kind_closer(scan, WikidotBlockKind::Div)
                {
                    found_closers += 1;
                    scan = close_head.head_end;
                    continue;
                }
                scan += 1;
            }
            if found_closers >= needed_closers {
                return Some(ScoredAliasSwallow::Accepted(close_tail));
            }
        }
        // REFCORR213 (#507): when `[[/div]]` was collapsed inside the scored
        // alias body and a `]] *\n`-terminated tag (e.g. `[[/tab]]\n`) follows
        // the alias closer, `Div`'s DOTALL opener swallows `[[/div]]` mid-tail.
        if let Some((swallowed_close, swallowed_close_end)) = swallowed_div_in_alias {
            let mut tail = pos;
            while tail < end && self.tokens[tail].token == Token::Whitespace {
                tail += 1;
            }
            if tail < end && self.tokens[tail].token == Token::LineBreak {
                tail += 1;
            }
            let mut close_tail = None;
            let mut scan_tail = tail;
            while scan_tail < end {
                match self.tokens[scan_tail].token {
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => break,
                    Token::LeftBlock => {
                        if let Some(nested) = self.read_head(scan_tail, false)
                            && nested.name.eq_ignore_ascii_case("div")
                        {
                            return None;
                        }
                        scan_tail += 1;
                    }
                    Token::LeftBlockEnd => {
                        if self
                            .read_kind_closer(scan_tail, WikidotBlockKind::Div)
                            .is_some()
                        {
                            return None;
                        }
                        scan_tail += 1;
                    }
                    Token::RightBlock => {
                        let mut after_rb = scan_tail + 1;
                        while after_rb < end
                            && self.tokens[after_rb].token == Token::Whitespace
                        {
                            after_rb += 1;
                        }
                        if after_rb < end
                            && matches!(
                                self.tokens[after_rb].token,
                                Token::LineBreak | Token::ParagraphBreak
                            )
                        {
                            close_tail = Some(after_rb + 1);
                            break;
                        }
                        scan_tail += 1;
                    }
                    _ => scan_tail += 1,
                }
            }
            let close_tail = close_tail?;
            if close_tail >= end {
                return None;
            }
            let open_depth = events
                .iter()
                .filter(|ev| ev.kind == WikidotBlockKind::Div)
                .fold(0usize, |depth, ev| {
                    if ev.is_close {
                        depth.saturating_sub(1)
                    } else {
                        depth + 1
                    }
                });
            let needed_closers = open_depth + 1;
            let mut found_closers = 0usize;
            let mut scan = close_tail;
            while scan < end && found_closers < needed_closers {
                if self.tokens[scan].token == Token::LeftBlockEnd
                    && let Some(close_head) =
                        self.read_kind_closer(scan, WikidotBlockKind::Div)
                {
                    found_closers += 1;
                    scan = close_head.head_end;
                    continue;
                }
                scan += 1;
            }
            if found_closers >= needed_closers {
                return Some(ScoredAliasSwallow::Accepted(close_tail));
            }
            if open_depth > 0 && found_closers >= 1 {
                return Some(ScoredAliasSwallow::Pass2Absorbed {
                    close_tail,
                    swallowed_close,
                    swallowed_close_end,
                });
            }
            return None;
        }
        // REFCORR222 (#555): when a `]] *\n`-terminated non-div block tag (such
        // as `[[note]]\n`) follows the scored alias closer before any `[[div` or
        // `[[/div]]`, `Div`'s DOTALL opener swallows the alias and through that
        // tag's newline when enough downstream `[[/div]]` closers remain.
        let mut post_alias_tag_tail = None;
        let mut scan_post = pos;
        while scan_post < end {
            match self.tokens[scan_post].token {
                Token::LeftBlock => {
                    if let Some(tag) = self.read_head(scan_post, false) {
                        if !deferred_anchor && tag.name.eq_ignore_ascii_case("div") {
                            break;
                        }
                        if deferred_anchor
                            && ["span", "code", "math"]
                                .iter()
                                .any(|name| tag.name.eq_ignore_ascii_case(name))
                        {
                            break;
                        }
                        let mut after_rb = tag.head_end;
                        while after_rb < end
                            && self.tokens[after_rb].token == Token::Whitespace
                        {
                            after_rb += 1;
                        }
                        if after_rb < end
                            && matches!(
                                self.tokens[after_rb].token,
                                Token::LineBreak | Token::ParagraphBreak
                            )
                        {
                            post_alias_tag_tail = Some(after_rb + 1);
                            break;
                        }
                        scan_post = tag.head_end;
                        continue;
                    }
                    scan_post += 1;
                }
                Token::LeftBlockEnd => {
                    if deferred_anchor
                        && let Some(tag) = self.read_head(scan_post, true)
                        && !tag.name.eq_ignore_ascii_case("div")
                        && self
                            .tokens
                            .get(tag.head_end)
                            .is_some_and(|t| t.token == Token::LineBreak)
                    {
                        post_alias_tag_tail = Some(tag.head_end + 1);
                        break;
                    }
                    if self
                        .read_kind_closer(scan_post, WikidotBlockKind::Div)
                        .is_some()
                    {
                        break;
                    }
                    scan_post += 1;
                }
                _ => scan_post += 1,
            }
        }
        if let Some(close_tail) = post_alias_tag_tail
            && close_tail < end
        {
            let open_depth = events
                .iter()
                .filter(|ev| ev.kind == WikidotBlockKind::Div)
                .fold(0usize, |depth, ev| {
                    if ev.is_close {
                        depth.saturating_sub(1)
                    } else {
                        depth + 1
                    }
                });
            let needed_closers = open_depth + 1;
            let mut found_closers = 0usize;
            let mut scan = close_tail;
            while scan < end && found_closers < needed_closers {
                if self.tokens[scan].token == Token::LeftBlockEnd
                    && let Some(close_head) =
                        self.read_kind_closer(scan, WikidotBlockKind::Div)
                {
                    found_closers += 1;
                    scan = close_head.head_end;
                    continue;
                }
                scan += 1;
            }
            if found_closers >= needed_closers {
                return Some(ScoredAliasSwallow::Accepted(close_tail));
            }
        }
        let mut after_first_close = None;
        while pos < end {
            match self.tokens[pos].token {
                Token::LeftBlockEnd => {
                    if let Some(close_head) =
                        self.read_kind_closer(pos, WikidotBlockKind::Div)
                    {
                        after_first_close = Some(close_head.head_end);
                        break;
                    }
                    pos += 1;
                }
                Token::LeftBlock => {
                    if let Some(nested) = self.read_head(pos, false)
                        && nested.name.eq_ignore_ascii_case("div")
                    {
                        return None;
                    }
                    pos += 1;
                }
                _ => pos += 1,
            }
        }
        let after_first_close = after_first_close?;
        let mut sibling_probe = after_first_close;
        while sibling_probe < end
            && matches!(
                self.tokens[sibling_probe].token,
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
            )
        {
            sibling_probe += 1;
        }
        if sibling_probe < end
            && self.tokens[sibling_probe].token == Token::LeftBlock
            && let Some(sibling) = self.read_head(sibling_probe, false)
            && sibling.name.eq_ignore_ascii_case("div")
        {
            return None;
        }
        let mut close_tail = after_first_close;
        let mut ended_at_newline = false;
        while close_tail < end {
            match self.tokens[close_tail].token {
                Token::Whitespace => close_tail += 1,
                Token::LineBreak | Token::ParagraphBreak => {
                    close_tail += 1;
                    ended_at_newline = true;
                    break;
                }
                Token::LeftBlockEnd => {
                    if let Some(extra_close) =
                        self.read_kind_closer(close_tail, WikidotBlockKind::Div)
                    {
                        close_tail = extra_close.head_end;
                        continue;
                    }
                    break;
                }
                _ => break,
            }
        }
        if !ended_at_newline || close_tail >= end {
            return None;
        }
        let open_depth = events
            .iter()
            .filter(|ev| ev.kind == WikidotBlockKind::Div)
            .fold(0usize, |depth, ev| {
                if ev.is_close {
                    depth.saturating_sub(1)
                } else {
                    depth + 1
                }
            });
        let needed_closers = open_depth + 1;
        let mut found_closers = 0usize;
        let mut scan = close_tail;
        while scan < end && found_closers < needed_closers {
            if self.tokens[scan].token == Token::LeftBlockEnd
                && let Some(close_head) =
                    self.read_kind_closer(scan, WikidotBlockKind::Div)
            {
                found_closers += 1;
                scan = close_head.head_end;
                continue;
            }
            scan += 1;
        }
        (found_closers >= needed_closers)
            .then_some(ScoredAliasSwallow::Accepted(close_tail))
    }

    /// REFCORR222 (#551): at top level (`open_depth == 0`), an attributed
    /// single-line `[[div ...]]...[[/div]]` / `[[div_ ...]]...[[/div]]` opener
    /// whose own-line `[[/div]]` terminates the DOTALL opener head activates
    /// when at least one downstream `[[/div]]` closer remains.
    fn attributed_inline_surplus_div_body_start(
        &self,
        head: &HeadRead,
        head_index: usize,
        end: usize,
        events: &[Event],
    ) -> Option<usize> {
        if !head.has_args || !self.line_prefix_clean(head_index) {
            return None;
        }
        let open_depth = events
            .iter()
            .filter(|ev| ev.kind == WikidotBlockKind::Div)
            .fold(0usize, |depth, ev| {
                if ev.is_close {
                    depth.saturating_sub(1)
                } else {
                    depth + 1
                }
            });
        if open_depth != 0 {
            return None;
        }
        let mut pos = head.head_end;
        let mut saw_own_line_closer = false;
        while pos < end {
            match self.tokens[pos].token {
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => break,
                Token::LeftBlockEnd => {
                    if let Some(close_head) =
                        self.read_kind_closer(pos, WikidotBlockKind::Div)
                    {
                        saw_own_line_closer = true;
                        pos = close_head.head_end;
                        continue;
                    }
                    pos += 1;
                }
                _ => pos += 1,
            }
        }
        if !saw_own_line_closer {
            return None;
        }
        let body_start_idx = if pos < end
            && matches!(
                self.tokens[pos].token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
            pos + 1
        } else {
            return None;
        };
        if body_start_idx >= end {
            return None;
        }
        let mut scan = body_start_idx;
        while scan < end {
            if self.tokens[scan].token == Token::LeftBlockEnd
                && self.line_prefix_clean(scan)
                && self.read_kind_closer(scan, WikidotBlockKind::Div).is_some()
            {
                return Some(body_start_idx);
            }
            scan += 1;
        }
        None
    }

    fn head_valid(
        &self,
        kind: WikidotBlockKind,
        head: &HeadRead,
        head_index: usize,
    ) -> bool {
        if kind.needs_own_line() && self.in_bibliography_body(head_index) {
            return false;
        }
        match kind {
            WikidotBlockKind::Div | WikidotBlockKind::Note => {
                !self.on_heading_line(head_index)
                    && !(kind == WikidotBlockKind::Div
                        && (self.footnote_literal_div_head(head)
                            || self.scored_alias_literal_div_head(head)))
                    && !(kind == WikidotBlockKind::Note
                        && self.bare_note_head_trailing_break(head_index))
                    && (self.followed_by_break(head.head_end)
                        || (kind == WikidotBlockKind::Note
                            && self
                                .read_kind_closer(head.head_end, WikidotBlockKind::Tab)
                                .is_some())
                        || (kind == WikidotBlockKind::Div
                            && self.index.surplus_div_heads.contains(&head_index)))
            }
            WikidotBlockKind::Collapsible => true,
            WikidotBlockKind::AlignCenter
            | WikidotBlockKind::AlignRight
            | WikidotBlockKind::AlignLeft
            | WikidotBlockKind::AlignJustify => {
                self.starts_line(head_index)
                    && self.followed_by_break(head.head_end)
                    && self.bare_head(head)
                    && !self.align_head_blocked_by_scored_inline(head_index)
            }
            _ => true,
        }
    }

    fn align_head_blocked_by_scored_inline(&self, head_index: usize) -> bool {
        let opener_start = self.tokens[head_index].span_start();
        let before =
            self.source[..opener_start].trim_end_matches([' ', '\t', '\r', '\n']);
        let Some(tag_body) = before.strip_suffix("]]") else {
            return false;
        };
        let Some(open) = tag_body.rfind("[[") else {
            return false;
        };
        if tag_body[open + 2..].contains(']') {
            return false;
        }
        let head = &tag_body[open + 2..];
        head.len() >= 2
            && head.as_bytes()[..2].eq_ignore_ascii_case(b"a_")
            && head
                .as_bytes()
                .get(2)
                .is_none_or(|byte| byte.is_ascii_whitespace())
            && self.source[before.len()..opener_start]
                .bytes()
                .filter(|&b| b == b'\n')
                .count()
                <= 1
            && self.source[opener_start..]
                .to_ascii_lowercase()
                .contains("[[/a]]")
    }

    fn align_closer_blocked_by_scored_inline(
        &self,
        closer_index: usize,
        closer_end: usize,
    ) -> bool {
        let closer_byte = self.tokens[closer_index].span_start();
        let close_end_byte = self
            .tokens
            .get(closer_end)
            .map_or(self.source.len(), |tok| tok.span_start());
        let after_raw = &self.source[close_end_byte..];
        let after_one_nl = after_raw
            .strip_prefix("\r\n")
            .or_else(|| after_raw.strip_prefix('\n'))
            .or_else(|| after_raw.strip_prefix('\r'))
            .unwrap_or(after_raw);
        after_one_nl.len() >= 6
            && after_one_nl.as_bytes()[..6].eq_ignore_ascii_case(b"[[/a]]")
            && align_pos_inside_scored_anchor(self.source, closer_byte)
    }

    fn line_prefix_clean(&self, index: usize) -> bool {
        let line = self.index.line_of[index];
        let first = self.index.line_first[line];
        let mut previous_quote = false;
        for token in &self.tokens[first..index] {
            match token.token {
                Token::Quote => previous_quote = true,
                Token::InputStart => {}
                Token::Whitespace if previous_quote && token.slice == " " => {
                    previous_quote = false
                }
                _ => return false,
            }
        }
        true
    }

    fn tabview_line_prefix_clean(&self, index: usize) -> bool {
        if self.line_prefix_clean(index) {
            return true;
        }
        let line = self.index.line_of[index];
        let mut pos = self.index.line_first[line];
        let mut previous_quote = false;
        while pos < index {
            match self.tokens[pos].token {
                Token::Quote => {
                    previous_quote = true;
                    pos += 1;
                }
                Token::InputStart => pos += 1,
                Token::Whitespace if previous_quote && self.tokens[pos].slice == " " => {
                    previous_quote = false;
                    pos += 1;
                }
                Token::LeftBlock => {
                    let Some(head) = self.read_head(pos, false) else {
                        return false;
                    };
                    if !matches!(
                        self.classify(&head),
                        Some(BlockKind::Collapsible | BlockKind::Tab)
                    ) || head.head_end > index
                    {
                        return false;
                    }
                    previous_quote = false;
                    pos = head.head_end;
                }
                _ => return false,
            }
        }
        pos == index
    }

    fn line_head_indented(&self, index: usize) -> bool {
        let line = self.index.line_of[index];
        let first = self.index.line_first[line];
        let mut previous_quote = false;
        for token in &self.tokens[first..index] {
            match token.token {
                Token::Quote => previous_quote = true,
                Token::InputStart => {}
                Token::Whitespace if previous_quote && token.slice == " " => {
                    previous_quote = false
                }
                Token::Whitespace => return true,
                _ => return false,
            }
        }
        false
    }

    fn line_head_space_indented(&self, index: usize) -> bool {
        let start = self.tokens[index].span_start();
        let line_start = self.source[..start]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let prefix = &self.source[line_start..start];
        !prefix.is_empty() && prefix.bytes().all(|byte| byte == b' ')
    }

    fn followed_immediately_by_break(&self, index: usize) -> bool {
        match self.tokens.get(index) {
            None => true,
            Some(token) => matches!(
                token.token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ),
        }
    }

    fn is_defeating_attributed_div_line(lower_line: &str) -> bool {
        let line = lower_line.trim_start_matches([' ', '\t']);
        let Some(rest) = line.strip_prefix("[[div") else {
            return false;
        };
        if !rest.starts_with([' ', '\t', ']']) {
            return false;
        }
        let Some(close) = rest.find("]]") else {
            return false;
        };
        let bare = close == 0;
        let tail = &rest[close + 2..];
        !bare && !tail.trim().is_empty() && !tail.contains("[[/div]]")
    }

    fn defeating_attributed_div_opener_in_body(
        &self,
        pair: &WikidotBlockPair,
        lower_source: &str,
        defeating_line_starts: &[usize],
        close_positions: &[usize],
    ) -> bool {
        if pair.kind != WikidotBlockKind::Div {
            return false;
        }
        let Some(head_end_token) = pair
            .head_end
            .checked_sub(1)
            .and_then(|index| self.tokens.get(index))
        else {
            return false;
        };
        let closer_byte = self.tokens[pair.closer].span_start();
        let body_start = head_end_token.span_end();
        let Some(body) = lower_source.get(body_start..closer_byte) else {
            return false;
        };
        let mut openers = 0usize;
        match body.find('\n') {
            None => {
                let line = body.strip_suffix('\r').unwrap_or(body);
                if Self::is_defeating_attributed_div_line(line) {
                    openers += 1;
                }
            }
            Some(first_nl_rel) => {
                let first_line = body[..first_nl_rel]
                    .strip_suffix('\r')
                    .unwrap_or(&body[..first_nl_rel]);
                if Self::is_defeating_attributed_div_line(first_line) {
                    openers += 1;
                }
                let last_nl_rel = body.rfind('\n').unwrap_or(first_nl_rel);
                if last_nl_rel > first_nl_rel {
                    let mid_start = body_start + first_nl_rel + 1;
                    let mid_end = body_start + last_nl_rel + 1;
                    let lo =
                        defeating_line_starts.partition_point(|&pos| pos < mid_start);
                    let hi = defeating_line_starts.partition_point(|&pos| pos < mid_end);
                    openers += hi - lo;
                }
                if last_nl_rel + 1 < body.len() {
                    let last_line = body[last_nl_rel + 1..]
                        .strip_suffix('\r')
                        .unwrap_or(&body[last_nl_rel + 1..]);
                    if Self::is_defeating_attributed_div_line(last_line) {
                        openers += 1;
                    }
                }
            }
        }
        let close_start =
            close_positions.partition_point(|position| *position < body_start);
        let closes = close_positions.len() - close_start;
        openers > 0 && closes <= openers
    }

    fn spaced_close_head(&self, closer_index: usize) -> bool {
        let start = self.tokens[closer_index].span_start();
        let Some(rest) = self.source.get(start..) else {
            return false;
        };
        let Some(rest) = rest.strip_prefix("[[/") else {
            return false;
        };
        let name_len = rest
            .bytes()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'=')
            })
            .count();
        rest.as_bytes()
            .get(name_len)
            .is_some_and(|byte| matches!(*byte, b' ' | b'\t'))
    }

    fn closer_valid(
        &self,
        kind: WikidotBlockKind,
        closer_index: usize,
        closer_end: usize,
    ) -> bool {
        match kind {
            WikidotBlockKind::AlignCenter
            | WikidotBlockKind::AlignRight
            | WikidotBlockKind::AlignLeft
            | WikidotBlockKind::AlignJustify => {
                !self.in_bibliography_body(closer_index)
                    && !self.on_heading_line(closer_index)
                    && self.followed_immediately_by_break(closer_end)
                    && !self
                        .align_closer_blocked_by_scored_inline(closer_index, closer_end)
            }
            WikidotBlockKind::Collapsible => {
                const CLOSER: &str = "[[/collapsible]]";
                let start = self.tokens[closer_index].span_start();
                self.source
                    .get(start..start + CLOSER.len())
                    .is_some_and(|closer| closer.eq_ignore_ascii_case(CLOSER))
            }
            _ => true,
        }
    }
}

#[derive(Clone)]
struct Measure {
    end: usize,
    pairs: Vec<WikidotBlockPair>,
    children: Vec<(usize, usize)>,
    inter_tab_spans: Vec<(usize, usize)>,
    degraded: bool,
}

const MAX_SCAN_DEPTH: usize = 256;

impl<'a, 't> Scanner<'a, 't> {
    fn crossed_empty_note_pairs(&self) -> Vec<WikidotBlockPair> {
        let mut pairs = Vec::new();
        for head in 0..self.tokens.len() {
            if self.tokens[head].token != Token::LeftBlock {
                continue;
            }
            let head_byte = self.tokens[head].span_start();
            if !self.source[head_byte..]
                .get(.."[[note]]".len())
                .is_some_and(|text| text.eq_ignore_ascii_case("[[note]]"))
            {
                continue;
            }
            let prefix = &self.source[..head_byte];
            let Some(collapsible_end) = prefix.rfind("]]").map(|index| index + 2) else {
                continue;
            };
            if collapsible_end != head_byte {
                continue;
            }
            let Some(collapsible_start) = prefix[..collapsible_end - 2].rfind("[[")
            else {
                continue;
            };
            let collapsible =
                prefix[collapsible_start..collapsible_end].to_ascii_lowercase();
            if !collapsible.starts_with("[[collapsible")
                || !matches!(
                    collapsible.as_bytes().get("[[collapsible".len()),
                    Some(b']' | b' ' | b'\t' | b'\r' | b'\n')
                )
            {
                continue;
            }
            let Some(head_read) = self.read_head(head, false) else {
                continue;
            };
            let body_byte = self.tokens[head_read.head_end - 1].span_end();
            if !self.source[body_byte..]
                .get(.."[[/collapsible]]".len())
                .is_some_and(|text| text.eq_ignore_ascii_case("[[/collapsible]]"))
            {
                continue;
            }
            let closer_byte = body_byte + "[[/collapsible]]".len();
            if !self.source[closer_byte..]
                .get(.."[[/note]]".len())
                .is_some_and(|text| text.eq_ignore_ascii_case("[[/note]]"))
            {
                continue;
            }
            let Some(closer) = (head..self.tokens.len())
                .find(|&index| self.tokens[index].span_start() == closer_byte)
            else {
                continue;
            };
            let Some(close_read) = self.read_head(closer, true) else {
                continue;
            };
            pairs.push(WikidotBlockPair {
                kind: WikidotBlockKind::Note,
                scored: false,
                head,
                head_end: head_read.head_end,
                head_byte,
                closer,
                closer_end: close_read.head_end,
                flat: false,
                exhibited: false,
                closer_byte: 0,
                body_start_byte: 0,
            });
        }
        pairs
    }

    /// The item ends at the head's line, so the block's closer ends whichever
    /// block is open around the list instead, up to the enclosing table cell.
    fn flatten_pairs_around_line_owned_divs(&mut self) {
        let mut heads: Vec<usize> = Vec::new();
        let one_line_scored: BTreeMap<usize, usize> = self
            .output
            .pairs
            .iter()
            .filter(|pair| pair.kind == WikidotBlockKind::Div && pair.scored)
            .filter(|pair| {
                let head_end = self.tokens[pair.head_end - 1].span_end();
                !self.source[head_end..pair.closer_byte]
                    .trim()
                    .contains('\n')
            })
            .map(|pair| (pair.closer_byte, pair.head_byte))
            .collect();
        let owner_line = |head: usize| {
            let mut at = head;
            loop {
                let prefix = line_prefix(self.source, at);
                match one_line_scored.get(&(at - prefix.len())) {
                    Some(&scored_head) if !prefix.is_empty() => at = scored_head,
                    _ => return at,
                }
            }
        };
        for pair in &mut self.output.pairs {
            let is_div = pair.kind == WikidotBlockKind::Div && !pair.scored;
            if !(is_div
                || matches!(
                    pair.kind,
                    WikidotBlockKind::Note | WikidotBlockKind::Collapsible
                ))
                || !self.source[pair.head_byte..pair.closer_byte].contains('\n')
            {
                continue;
            }
            let owner = line_owner_prefix(self.source, owner_line(pair.head_byte));
            if is_definition_value_prefix(owner)
                || (is_div && is_native_list_item_line(owner))
            {
                pair.flat = true;
                heads.push(pair.head_byte);
            }
        }
        if heads.is_empty() {
            return;
        }
        heads.sort_unstable();
        let mut cells: Vec<(usize, usize)> = self
            .output
            .pairs
            .iter()
            .filter(|pair| pair.kind == WikidotBlockKind::Cell)
            .map(|pair| (pair.head_byte, pair.closer_byte))
            .collect();
        cells.sort_unstable();
        let mut enclosing: Vec<usize> = (0..self.output.pairs.len())
            .filter(|&index| self.output.pairs[index].kind.emits_flat())
            .collect();
        enclosing.sort_unstable_by_key(|&index| self.output.pairs[index].head_byte);

        let mut cells = cells.into_iter().peekable();
        let mut open_cells: Vec<(usize, usize)> = Vec::new();
        let mut reach: Vec<(usize, usize)> = Vec::with_capacity(heads.len());
        for head in heads {
            while let Some(cell) = cells.next_if(|&(start, _)| start < head) {
                open_cells.push(cell);
            }
            while open_cells.last().is_some_and(|&(_, end)| end < head) {
                open_cells.pop();
            }
            reach.push((open_cells.last().map_or(0, |&(start, _)| start), head));
        }
        reach.sort_unstable();
        let mut reach = reach.into_iter().peekable();
        let mut pending: BTreeSet<usize> = BTreeSet::new();
        for index in enclosing {
            let pair = &mut self.output.pairs[index];
            while let Some((_, head)) = reach.next_if(|&(from, _)| from <= pair.head_byte)
            {
                pending.insert(head);
            }
            while pending.first().is_some_and(|&head| head <= pair.head_byte) {
                pending.pop_first();
            }
            if pending.first().is_some_and(|&head| head < pair.closer_byte) {
                pair.flat = true;
            }
        }
    }

    fn finish(mut self) -> WikidotBlockPairs {
        let synthetic_notes = self.crossed_empty_note_pairs();
        self.output.pairs.extend(synthetic_notes);
        self.output
            .pairs
            .sort_by_key(|pair| (pair.head, pair.kind, pair.closer));
        self.output.pairs.dedup_by(|a, b| {
            a.kind == b.kind && a.head == b.head && a.closer == b.closer
        });
        // L8.5: live drops the interior only for collapsible rowstart-head
        // x own-line-close pairs (st-open shape). Keep those pairs out of
        // the scan so the legacy descend-and-clear path owns them bit for
        // bit; every other pipe-head pair renders its interior.
        let mut dropped_heads = Vec::new();
        self.output.pairs.retain(|pair| {
            let closer_byte = self.tokens[pair.closer].span_start();
            let head_end_byte = self.tokens[pair.head_end - 1].span_end();
            let head_line_end = self.source[head_end_byte..]
                .find('\n')
                .map_or(self.source.len(), |offset| head_end_byte + offset);
            let head_suffix_blank = self.source[head_end_byte..head_line_end]
                .trim_matches([' ', '\t'])
                .is_empty();
            let drop = pair.kind == WikidotBlockKind::Collapsible
                && pipe_rowstart_head_prefix(self.source, pair.head_byte)
                && head_suffix_blank
                && own_line_marker_prefix(self.source, closer_byte);
            if drop {
                dropped_heads.push(pair.head_byte);
            }
            !drop
        });
        for head in dropped_heads {
            self.output.head_event_bytes.remove(&head);
        }
        let lower_source = self.source.to_ascii_lowercase();
        let close_positions = lower_source
            .match_indices("[[/div]]")
            .map(|(position, _)| position)
            .collect::<Vec<_>>();
        let mut defeating_line_starts = Vec::new();
        let mut line_start = 0usize;
        for raw_line in lower_source.split('\n') {
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if Self::is_defeating_attributed_div_line(line) {
                defeating_line_starts.push(line_start);
            }
            line_start += raw_line.len() + 1;
        }
        let defeating_attributed_div_heads = self
            .output
            .pairs
            .iter()
            .filter(|pair| {
                self.defeating_attributed_div_opener_in_body(
                    pair,
                    &lower_source,
                    &defeating_line_starts,
                    &close_positions,
                )
            })
            .map(|pair| pair.head)
            .collect::<BTreeSet<_>>();
        self.output
            .pairs
            .retain(|pair| !defeating_attributed_div_heads.contains(&pair.head));
        let spaced_closers = self
            .output
            .pairs
            .iter()
            .filter(|pair| {
                self.spaced_close_head(pair.closer)
                    && (self.on_heading_line(pair.closer)
                        || (pair.kind == WikidotBlockKind::Div
                            && self.line_quote_depth(pair.closer) > 0))
            })
            .map(|pair| pair.closer)
            .collect::<BTreeSet<_>>();
        self.output
            .pairs
            .retain(|pair| !spaced_closers.contains(&pair.closer));
        for pair in &mut self.output.pairs {
            pair.closer_byte = self.tokens[pair.closer].span_start();
        }
        let ranges: Vec<(usize, usize)> = self
            .output
            .pairs
            .iter()
            .map(|pair| {
                (
                    self.tokens[pair.head].span_start(),
                    self.tokens[pair.closer_end - 1].span_end(),
                )
            })
            .collect();
        let mut flat_flags = vec![false; self.output.pairs.len()];
        {
            let mut order: Vec<usize> = (0..self.output.pairs.len()).collect();
            order.sort_by_key(|&i| (ranges[i].0, std::cmp::Reverse(ranges[i].1)));
            let n = order.len();
            let mut size = 1_usize;
            while size < n {
                size *= 2;
            }
            let mut seg = vec![0_usize; 2 * size];
            for (pos, &i) in order.iter().enumerate() {
                seg[size + pos] = ranges[i].1;
            }
            for k in (1..size).rev() {
                seg[k] = seg[2 * k].max(seg[2 * k + 1]);
            }
            let range_max = |from: usize, to: usize| -> usize {
                let mut best = 0_usize;
                let mut l = size + from;
                let mut r = size + to;
                while l < r {
                    if l % 2 == 1 {
                        best = best.max(seg[l]);
                        l += 1;
                    }
                    if r % 2 == 1 {
                        r -= 1;
                        best = best.max(seg[r]);
                    }
                    l /= 2;
                    r /= 2;
                }
                best
            };
            let mut open: std::collections::BTreeMap<usize, usize> =
                std::collections::BTreeMap::new();
            let mut group_start = 0_usize;
            while group_start < n {
                let start_byte = ranges[order[group_start]].0;
                while let Some((&end, _)) = open.iter().next() {
                    if end <= start_byte {
                        open.remove(&end);
                    } else {
                        break;
                    }
                }
                let mut group_end = group_start;
                while group_end < n && ranges[order[group_end]].0 == start_byte {
                    group_end += 1;
                }
                for &i in &order[group_start..group_end] {
                    let (a_start, a_end) = ranges[i];
                    if let Some((&min_end, _)) = open.iter().next()
                        && min_end < a_end
                    {
                        flat_flags[i] = true;
                        continue;
                    }
                    let lo = order.partition_point(|&j| ranges[j].0 <= a_start);
                    let hi = order.partition_point(|&j| ranges[j].0 < a_end);
                    if lo < hi && range_max(lo, hi) > a_end {
                        flat_flags[i] = true;
                    }
                }
                for &i in &order[group_start..group_end] {
                    *open.entry(ranges[i].1).or_default() += 1;
                }
                group_start = group_end;
            }
        }
        // A block that opens inside a single `[[cell]]` and closes in the
        // trailing inter-cell / post-cell gap of the same row (without crossing
        // any other block or entering a later cell) is closed at `[[/cell]]`
        // during cell parsing rather than rendered as a flat-crossed shell.
        for (i, pair) in self.output.pairs.iter().enumerate() {
            if !flat_flags[i] || !pair.kind.emits_flat() {
                continue;
            }
            let (a_start, a_end) = ranges[i];
            let mut crossed_cell_head_only = false;
            let mut crossed_other = false;
            for (j, other) in self.output.pairs.iter().enumerate() {
                let (b_start, b_end) = ranges[j];
                let crosses = (b_start < a_start && a_start < b_end && b_end < a_end)
                    || (a_start < b_start && b_start < a_end && a_end < b_end);
                if !crosses {
                    continue;
                }
                if other.kind == WikidotBlockKind::Cell
                    && b_start < a_start
                    && a_start < b_end
                    && b_end < a_end
                {
                    crossed_cell_head_only = true;
                } else {
                    crossed_other = true;
                    break;
                }
            }
            if crossed_cell_head_only && !crossed_other {
                flat_flags[i] = false;
            }
        }
        let line_runs = self
            .output
            .pairs
            .iter()
            .any(|pair| {
                matches!(
                    pair.kind,
                    WikidotBlockKind::AlignCenter
                        | WikidotBlockKind::AlignRight
                        | WikidotBlockKind::AlignLeft
                        | WikidotBlockKind::AlignJustify
                )
            })
            .then(|| compute_wikidot_line_runs(self.source));
        let mut heading_flat_heads = BTreeSet::new();
        for a in 0..self.output.pairs.len() {
            let (a_start, a_end) = ranges[a];
            let mut flat = flat_flags[a];
            if !flat && self.on_heading_line(self.output.pairs[a].closer) {
                flat = true;
            }
            if !flat {
                let body_after_heading_line = self.output.pairs[a].kind
                    == WikidotBlockKind::Collapsible
                    && self.on_heading_line(self.output.pairs[a].head)
                    && !self.on_heading_line(self.output.pairs[a].closer);
                if !body_after_heading_line {
                    let pos = self
                        .index
                        .heading_line_end_bytes
                        .partition_point(|end| *end <= a_start);
                    flat = self
                        .index
                        .heading_line_end_bytes
                        .get(pos)
                        .is_some_and(|end| *end < a_end);
                    if flat {
                        heading_flat_heads.insert(self.output.pairs[a].head_byte);
                    }
                }
            }
            if !flat {
                flat = self.index.bib_ranges.first().is_some_and(|(start, end)| {
                    let pair = &self.output.pairs[a];
                    pair.head < *start && *start < pair.closer && pair.closer < *end
                });
            }
            if !flat && let Some(runs) = line_runs.as_ref() {
                let pair = &self.output.pairs[a];
                if matches!(
                    pair.kind,
                    WikidotBlockKind::AlignCenter
                        | WikidotBlockKind::AlignRight
                        | WikidotBlockKind::AlignLeft
                        | WikidotBlockKind::AlignJustify
                ) && line_has_wikidot_quote_prefix(self.source, pair.head_byte)
                    && let (Some(head_run), Some(closer_run)) = (
                        runs.quote_run_id(pair.head_byte),
                        runs.quote_run_id(pair.closer_byte),
                    )
                    && head_run != closer_run
                {
                    flat = true;
                }
            }
            self.output.pairs[a].flat = flat;
        }
        let tables: Vec<(usize, usize)> = self
            .output
            .pairs
            .iter()
            .enumerate()
            .filter(|(_, pair)| pair.kind == WikidotBlockKind::Table)
            .map(|(index, _)| ranges[index])
            .collect();
        let mut sources: Vec<(usize, usize)> = Vec::new();
        let mut foster_heads = BTreeSet::new();
        for (index, pair) in self.output.pairs.iter().enumerate() {
            if !pair.flat || !pair.kind.emits_flat() {
                continue;
            }
            let closer_byte = self.tokens[pair.closer].span_start();
            let innermost = tables
                .iter()
                .filter(|(start, end)| *start <= closer_byte && closer_byte < *end)
                .max_by_key(|(start, _)| *start);
            if innermost.is_some_and(|(start, _)| pair.head_byte < *start) {
                sources.push(ranges[index]);
                foster_heads.insert(pair.head_byte);
            }
        }
        let mut by_size: Vec<usize> = (0..self.output.pairs.len()).collect();
        by_size.sort_by_key(|&index| ranges[index].1 - ranges[index].0);
        for index in by_size {
            if self.output.pairs[index].flat
                || !self.output.pairs[index].kind.emits_flat()
            {
                continue;
            }
            let (start, end) = ranges[index];
            let contains_source = sources.iter().any(|(inner_start, inner_end)| {
                start <= *inner_start
                    && *inner_end <= end
                    && (start, end) != (*inner_start, *inner_end)
            });
            if contains_source {
                self.output.pairs[index].flat = true;
                sources.push((start, end));
            }
        }
        self.flatten_pairs_around_line_owned_divs();
        for index in 0..self.output.pairs.len() {
            let pair = &self.output.pairs[index];
            if pair.kind != WikidotBlockKind::Collapsible || pair.flat {
                continue;
            }
            let Some(body_start) = self.tokens.get(pair.head_end) else {
                unreachable!()
            };
            if !crate::parsing::wikidot_block_shapes::wikidot_crossed_inline_bare_div_close_in_body(
                self.source,
                body_start.span_start(),
                pair.closer_byte,
            ) {
                continue;
            }
            let mut end = pair.closer_end;
            let Some(first) = self.tokens.get(end) else {
                continue;
            };
            if matches!(
                first.token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                continue;
            }
            while end < self.tokens.len()
                && !matches!(
                    self.tokens[end].token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            {
                end += 1;
            }
            self.output.pairs[index].closer_end = end;
        }
        let mut closer_end_bytes: BTreeMap<usize, usize> = BTreeMap::new();
        for pair in &self.output.pairs {
            let end = self.tokens[pair.closer_end - 1].span_end();
            closer_end_bytes.insert(pair.closer_byte, end);
        }

        let by_head_byte = self
            .output
            .pairs
            .iter()
            .enumerate()
            .map(|(index, pair)| (pair.head_byte, index))
            .collect();
        let by_closer_byte = self
            .output
            .pairs
            .iter()
            .enumerate()
            .map(|(index, pair)| (self.tokens[pair.closer].span_start(), index))
            .collect();
        let mut greedy_ranges = self.output.greedy_ranges;
        greedy_ranges.sort_unstable();
        greedy_ranges.dedup();
        let footnote_body_ranges =
            std::mem::take(&mut *self.output.footnote_body_ranges.borrow_mut())
                .into_iter()
                .collect();
        WikidotBlockPairs {
            pairs: self.output.pairs,
            by_head_byte,
            by_closer_byte,
            head_event_bytes: self.output.head_event_bytes,
            closer_event_bytes: self.output.closer_event_bytes,
            foster_heads,
            heading_flat_heads,
            greedy_ranges,
            iftags_elisions: self.output.iftags_elisions,
            heading_ranges: self.index.heading_ranges,
            closer_end_bytes,
            footnote_body_ranges,
        }
    }

    fn scan_segment(&mut self, start: usize, end: usize, depth: usize) {
        crate::work::record_work(1);
        if depth > MAX_SCAN_DEPTH {
            return;
        }
        let mut events = Vec::new();
        self.walk_range(start, end, depth, &mut events);
        self.midline_pair_surgery(&mut events, start, end);
        self.exhibit_surgery(&mut events, start, end);
        self.pair_events(events);
    }

    /// Exhibited-opener surgery (live probes muse-probe-exhibit-closer-*,
    /// sandbox-for-codex, 2026-11-17).
    ///
    /// A div opener exhibited inside a `{{...}}` monospace span on a line
    /// that also exhibits a `[[/div]]` is normally inert on live: the
    /// exhibited closer closes the enclosing div and the next closer leaks
    /// as text. But when the plain parse (exhibited opener excluded) leaves
    /// an orphan div closer that is at least the second block closer after
    /// the exhibited one, live instead promotes the exhibited opener to a
    /// real opener: the exhibited closer is demoted into its body, the
    /// nested content is flattened into it, and the enclosing div closes
    /// at the last closer. This rewrites the segment's div events to that
    /// pairing, but only when the re-pairing actually binds the exhibited
    /// opener; otherwise the plain events stand.
    ///
    /// The promoted pairing follows the promoted-body rule measured on
    /// live (probes muse-probe-exhibit-res-*): the promoted head consumes
    /// everything up to the first block head or div closer after it,
    /// whichever comes first, and that terminator is consumed with the
    /// head. The promoted div then closes at the first div closer after
    /// the terminator, so a closer that terminates the head is spent and
    /// div heads inside the promoted range are flattened rather than
    /// paired. The byte where the promoted body starts is recorded on
    /// the pair so the div rule can step the head consumption exactly.
    /// Mid-line pair surgery (live probes muse-probe-exhibit-d2-*,
    /// sandbox-for-codex, 2026-11-17).
    ///
    /// Inside a div body, live does not shield div tokens behind a
    /// `{{...}}` span (or anything else): a mid-line div head whose
    /// next div closer is whitespace-adjacent (only whitespace between
    /// the head's end and the closer's start) forms a real pair with
    /// that closer, and the enclosing div closes at the following
    /// closer. The pair then renders by the usual rules (an
    /// attributeless empty div vanishes; an attributed one stays). A
    /// head with any non-whitespace content before that closer is
    /// inert literal text instead and the closer closes the enclosing
    /// div, which is what the plain events already produce, so only
    /// the whitespace-adjacent shape is rewritten here.
    ///
    /// The head must sit inside a div pair of this segment and not
    /// inside a nested non-div pair (a pair inside a note or
    /// collapsible body stays literal). The rewrite is kept only when
    /// stack pairing then binds the head to that closer and no closer
    /// paired before loses its pairing.
    fn midline_pair_surgery(
        &mut self,
        events: &mut Vec<Event>,
        seg_start: usize,
        seg_end: usize,
    ) {
        let candidates: Vec<(usize, usize)> = self
            .walk
            .rejected_div_heads
            .iter()
            .copied()
            .filter(|(head, _)| *head >= seg_start && *head < seg_end)
            .collect();
        if candidates.is_empty() {
            return;
        }
        for (head_token, head_end) in candidates {
            if events
                .iter()
                .any(|event| !event.is_close && event.head == head_token)
            {
                continue;
            }
            let Some(head) = self.read_kind_head(head_token, WikidotBlockKind::Div)
            else {
                continue;
            };
            let head_end_byte = self.tokens[head_end - 1].span_end();
            let Some(close_pos) = events.iter().position(|event| {
                event.is_close
                    && event.kind == WikidotBlockKind::Div
                    && event.closer > head_token
            }) else {
                continue;
            };
            let closer_token = events[close_pos].closer;
            let closer_byte = self.tokens[closer_token].span_start();
            if head_end_byte > closer_byte
                || !self.source[head_end_byte..closer_byte]
                    .chars()
                    .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
            {
                continue;
            }
            let div_pairs = segment_kind_pairs(events, WikidotBlockKind::Div);
            let Some(&(outer_head, _)) = div_pairs
                .iter()
                .filter(|(h, c)| *h < head_token && head_token < *c)
                .max_by_key(|(h, _)| *h)
            else {
                continue;
            };
            let covered_by_inner_block = [
                WikidotBlockKind::Collapsible,
                WikidotBlockKind::Note,
                WikidotBlockKind::AlignCenter,
                WikidotBlockKind::AlignRight,
                WikidotBlockKind::AlignLeft,
                WikidotBlockKind::AlignJustify,
            ]
            .iter()
            .any(|kind| {
                segment_kind_pairs(events, *kind)
                    .iter()
                    .any(|(h, c)| outer_head < *h && *h < head_token && head_token < *c)
            });
            if covered_by_inner_block {
                continue;
            }
            let new_event = Event {
                kind: WikidotBlockKind::Div,
                scored: head.flag_score,
                head: head_token,
                head_end,
                closer: 0,
                closer_end: 0,
                is_close: false,
                exhibited: false,
                body_start_byte: head_end_byte,
            };
            let mut trial: Vec<Event> = events.clone();
            insert_event_in_token_order(&mut trial, new_event.clone());
            let trial_pairs = segment_kind_pairs(&trial, WikidotBlockKind::Div);
            let binds = trial_pairs
                .iter()
                .any(|(h, c)| *h == head_token && *c == closer_token);
            let no_closer_lost = div_pairs
                .iter()
                .all(|(_, c)| trial_pairs.iter().any(|(_, tc)| tc == c));
            if binds && no_closer_lost {
                insert_event_in_token_order(events, new_event);
            }
        }
    }

    fn exhibit_surgery(
        &mut self,
        events: &mut Vec<Event>,
        seg_start: usize,
        seg_end: usize,
    ) {
        let candidates: Vec<(usize, usize)> = self
            .walk
            .rejected_div_heads
            .iter()
            .copied()
            .filter(|(token, _)| *token >= seg_start && *token < seg_end)
            .collect();
        if candidates.is_empty() {
            return;
        }
        let div_positions: Vec<usize> = events
            .iter()
            .enumerate()
            .filter(|(_, event)| event.kind == WikidotBlockKind::Div)
            .map(|(index, _)| index)
            .collect();
        if div_positions.is_empty() {
            return;
        }
        let div_events: Vec<&Event> =
            div_positions.iter().map(|&index| &events[index]).collect();
        let simple_pairs = pair_nest(&div_events);
        let simple_pair_tokens: Vec<(usize, usize)> = simple_pairs
            .iter()
            .map(|&(h, c)| (div_events[h].head, div_events[c].closer))
            .collect();
        let mut closer_paired = vec![false; div_events.len()];
        for (_, closer) in &simple_pairs {
            closer_paired[*closer] = true;
        }
        let orphan_div_closers: Vec<usize> = div_positions
            .iter()
            .enumerate()
            .filter(|(div_index, _)| {
                div_events[*div_index].is_close && !closer_paired[*div_index]
            })
            .map(|(_, &event_index)| event_index)
            .collect();
        if orphan_div_closers.is_empty() {
            return;
        }
        let event_token = |event: &Event| {
            if event.is_close {
                event.closer
            } else {
                event.head
            }
        };
        for (ox_token, ox_end_token) in candidates {
            if events
                .iter()
                .any(|event| !event.is_close && event.head == ox_token)
            {
                continue;
            }
            let head_byte = self.tokens[ox_token].span_start();
            let line_start = self.source[..head_byte]
                .rfind('\n')
                .map_or(0, |offset| offset + 1);
            let line_end = self.source[head_byte..]
                .find('\n')
                .map_or(self.source.len(), |offset| head_byte + offset);
            let head_end_byte = self.tokens[ox_end_token - 1].span_end();
            if !brace_span_covers(
                self.source,
                line_start,
                line_end,
                head_byte,
                head_end_byte,
            ) {
                continue;
            }
            let line = self.index.line_of[ox_token];
            // An exhibited closer on the same line is the classic shape,
            // but live also promotes an exhibited opener when no closer
            // shares its line and a later orphan closer exists (the
            // DUP-COLL family: `{{[[div]]}}` alone above a div closer,
            // with a collapsible between them). Model Q's promoted-body
            // rule applies identically; a later orphan closer is enough.
            let cx_token = events
                .iter()
                .enumerate()
                .find(|(_, event)| {
                    event.kind == WikidotBlockKind::Div
                        && event.is_close
                        && self.index.line_of[event.closer] == line
                        && brace_span_covers(
                            self.source,
                            line_start,
                            line_end,
                            self.tokens[event.closer].span_start(),
                            self.tokens[event.closer_end - 1].span_end(),
                        )
                })
                .map(|(_, event)| event.closer);
            let ref_token = cx_token.unwrap_or(ox_token);
            // A complete div pair lying strictly between the exhibited
            // head and an exhibited closer is real structure, not
            // flattenable interior: live forms that pair and the
            // exhibited head stays inert (probe
            // muse-probe-exhibit-d2-t10-nested-real). With no same-line
            // closer there is no bounded interior to protect here.
            let has_inner_pair = cx_token.is_some_and(|cx| {
                segment_kind_pairs(events, WikidotBlockKind::Div)
                    .iter()
                    .any(|(h, c)| ox_token < *h && *c <= cx)
            });
            if has_inner_pair {
                continue;
            }
            // The orphan set is recomputed per candidate: a promotion
            // rewrites the segment's events, so indices captured before
            // the loop would go stale (and out of bounds).
            let div_positions_now: Vec<usize> = events
                .iter()
                .enumerate()
                .filter(|(_, event)| event.kind == WikidotBlockKind::Div)
                .map(|(index, _)| index)
                .collect();
            let div_events_now: Vec<&Event> = div_positions_now
                .iter()
                .map(|&index| &events[index])
                .collect();
            let simple_pairs_now = pair_nest(&div_events_now);
            let mut closer_paired_now = vec![false; div_events_now.len()];
            for (_, closer) in &simple_pairs_now {
                closer_paired_now[*closer] = true;
            }
            let orphan_div_closers: Vec<usize> = div_positions_now
                .iter()
                .enumerate()
                .filter(|(div_index, _)| {
                    div_events_now[*div_index].is_close && !closer_paired_now[*div_index]
                })
                .map(|(_, &event_index)| event_index)
                .collect();
            let activated = orphan_div_closers.iter().any(|&orphan_index| {
                let orphan_token = events[orphan_index].closer;
                orphan_token > ref_token
                    && events
                        .iter()
                        .filter(|event| {
                            event.is_close
                                && event_token(event) > ref_token
                                && event_token(event) <= orphan_token
                        })
                        .count()
                        >= 2
            });
            if !activated {
                continue;
            }
            let mut modified = events.clone();
            if cx_token.is_some_and(|cx| cx > ox_token) {
                modified.retain(|event| {
                    !(event.kind == WikidotBlockKind::Div
                        && event.is_close
                        && cx_token.is_some_and(|cx| event.closer == cx))
                });
            }
            let exhibited_event = Event {
                kind: WikidotBlockKind::Div,
                scored: false,
                head: ox_token,
                head_end: ox_end_token,
                closer: 0,
                closer_end: 0,
                is_close: false,
                exhibited: true,
                body_start_byte: 0,
            };
            let insert_at = modified
                .iter()
                .position(|event| event_token(event) > ox_token)
                .unwrap_or(modified.len());
            modified.insert(insert_at, exhibited_event);
            // Div closers already paired with a head BEFORE the promoted
            // opener belong to an enclosing div (the plain parse pairs
            // them); they are not the promoted head's terminator. This
            // matters when the exhibited opener has no same-line closer:
            // the next closer is typically the enclosing div's own, and
            // live consumes the following block (e.g. a collapsible) as
            // the promoted head's junk instead.
            let mut outer_closers: std::collections::HashSet<usize> =
                std::collections::HashSet::new();
            for &(head_token, closer_token) in &simple_pair_tokens {
                if head_token < ox_token {
                    outer_closers.insert(closer_token);
                }
            }
            // Live (muse-probe-dupcollm2-base): a complete inner div pair in
            // the no-closer promoted head is consumed with the head and the
            // pair binds the later orphan closer. The same-line-closer path
            // keeps its q1 sibling behaviour. A bare head stays literal on
            // live (muse-probe-dupcollm2-bare), so it keeps the old path.
            let head_has_args = self
                .read_kind_head(ox_token, WikidotBlockKind::Div)
                .is_some_and(|head| head.has_args);
            let m2_path = cx_token.is_none() && head_has_args;
            let mut inner_div_heads: std::collections::HashSet<usize> =
                std::collections::HashSet::new();
            let mut inner_div_closers: std::collections::HashSet<usize> =
                std::collections::HashSet::new();
            if m2_path {
                let positions: Vec<usize> = modified
                    .iter()
                    .enumerate()
                    .filter(|(_, event)| event.kind == WikidotBlockKind::Div)
                    .map(|(index, _)| index)
                    .collect();
                let divs: Vec<&Event> =
                    positions.iter().map(|&index| &modified[index]).collect();
                for &(head_index, closer_index) in &pair_nest(&divs) {
                    let head_token = divs[head_index].head;
                    if head_token > ox_token {
                        inner_div_heads.insert(head_token);
                        inner_div_closers.insert(divs[closer_index].closer);
                    }
                }
            }
            let Some((spent_closer, terminator_index, body_start_byte)) =
                find_exhibited_div_terminator(
                    self.tokens,
                    &modified,
                    insert_at,
                    cx_token,
                    m2_path,
                    &outer_closers,
                    &inner_div_heads,
                    &inner_div_closers,
                )
            else {
                unreachable!("activated exhibited div has a following div closer");
            };
            let search_from = spent_closer.map_or(insert_at + 1, |index| index + 1);
            let Some(promoted_closer) = (search_from..modified.len()).find(|&index| {
                modified[index].kind == WikidotBlockKind::Div
                    && modified[index].is_close
                    && !(cx_token.is_none()
                        && (outer_closers.contains(&modified[index].closer)
                            || (m2_path
                                && inner_div_closers.contains(&modified[index].closer))))
            }) else {
                continue;
            };
            let promoted_closer_token = modified[promoted_closer].closer;
            modified[insert_at].body_start_byte = body_start_byte;
            let mut flattened_tokens: std::collections::HashSet<usize> =
                std::collections::HashSet::new();
            if m2_path {
                for event in modified.iter().take(terminator_index).skip(insert_at + 1) {
                    let token = if event.is_close {
                        event.closer
                    } else {
                        event.head
                    };
                    if (event.is_close && inner_div_closers.contains(&token))
                        || (!event.is_close && inner_div_heads.contains(&token))
                    {
                        flattened_tokens.insert(token);
                    }
                }
            }
            let consumed_block = {
                let event = &modified[terminator_index];
                (!event.is_close && event.kind != WikidotBlockKind::Div)
                    .then_some((event.kind, event.head))
            };
            let consumed_block_closer = consumed_block.and_then(|(kind, head_token)| {
                (terminator_index + 1..promoted_closer).find_map(|index| {
                    let event = &modified[index];
                    (event.kind == kind && event.is_close && event.closer > head_token)
                        .then_some(event.closer)
                })
            });
            let mut rewritten: Vec<Event> = Vec::with_capacity(modified.len());
            for (index, event) in modified.into_iter().enumerate() {
                if Some(index) == spent_closer {
                    continue;
                }
                if index == terminator_index && consumed_block.is_some() {
                    continue;
                }
                let token = if event.is_close {
                    event.closer
                } else {
                    event.head
                };
                if flattened_tokens.contains(&token) {
                    continue;
                }
                if consumed_block_closer
                    .is_some_and(|closer| event.is_close && event.closer == closer)
                {
                    continue;
                }
                if index > insert_at
                    && index < promoted_closer
                    && !event.is_close
                    && event.kind == WikidotBlockKind::Div
                {
                    continue;
                }
                rewritten.push(event);
            }
            self.walk
                .forced_div_pairs
                .push((ox_token, promoted_closer_token));
            *events = rewritten;
        }
    }

    fn walk_range(
        &mut self,
        start: usize,
        end: usize,
        depth: usize,
        events: &mut Vec<Event>,
    ) {
        let mut i = start;
        while i < end {
            crate::work::record_work(1);
            if self.index.head_dropped[i]
                && matches!(
                    self.tokens[i].token,
                    Token::LeftBlock | Token::LeftBlockStar
                )
            {
                i += 1;
                continue;
            }
            if let Some(zone_end) = self.zone_end(i) {
                i = zone_end.min(end);
                continue;
            }
            if matches!(
                self.tokens[i].token,
                Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd
            ) && self
                .index
                .comment_literal_regions
                .module_body_contains(self.tokens[i].span_start())
            {
                i += 1;
                continue;
            }
            match self.tokens[i].token {
                Token::LeftComment => match self.skip_comment(i) {
                    Some(next) => i = next,
                    None => unreachable!(),
                },
                Token::LeftBlock | Token::LeftBlockStar => {
                    i = self.scan_head(i, end, depth, events);
                }
                Token::LeftBlockEnd => {
                    i = self.scan_closer(i, events);
                }
                _ => i += 1,
            }
        }
    }

    fn reprocess_head_segments(
        &mut self,
        head: &HeadRead,
        end: usize,
        depth: usize,
        events: &mut Vec<Event>,
    ) {
        for segment in &head.head_segments {
            if segment.include_body {
                self.walk_range(
                    segment.body_start,
                    segment.body_end.min(end),
                    depth,
                    events,
                );
            }
        }
    }

    fn compute_math_zones(&self) -> Vec<(usize, usize)> {
        let mut zones = Vec::new();
        let mut index = 0;
        while index < self.tokens.len() {
            if let Some(zone_end) = self.zone_end(index) {
                index = zone_end;
                continue;
            }
            if matches!(
                self.tokens[index].token,
                Token::LeftBlock | Token::LeftBlockStar
            ) && let Some(end_byte) = self.skip_line_start_math(index)
            {
                let end = self.token_at_or_after(end_byte);
                zones.push((index, end));
                index = end;
                continue;
            }
            index += 1;
        }
        zones
    }

    fn skip_line_start_math(&self, i: usize) -> Option<usize> {
        let start = self.tokens[i].span_start();
        if start > 0 && self.source.as_bytes().get(start - 1) != Some(&b'\n') {
            return None;
        }
        if !self.raw_name_is(i, "math") {
            return None;
        }
        let head = self.read_head(i, false)?;
        let body_start = self.tokens.get(head.head_end)?.span_start();
        if !self.source[body_start..].contains("[[/math]]") {
            return None;
        }
        let close_start = crate::parsing::parser::Parser::wikidot_math_designated_end(
            self.source,
            body_start,
        )?;
        let close_end = self.source[close_start..]
            .find("]]")
            .map(|offset| close_start + offset + 2)?;
        Some(close_end)
    }

    fn scan_head(
        &mut self,
        i: usize,
        end: usize,
        depth: usize,
        events: &mut Vec<Event>,
    ) -> usize {
        crate::work::record_work(1);
        let first = &self.tokens[i];
        if first.token == Token::LeftBlock {
            if let Some(candidate) = self.index.code_candidates.get(&first.span_start())
                && self.raw_name_is(i, "code")
            {
                return self.token_at_or_after(candidate.owner_end);
            }
            if let Some(end_byte) = self.skip_line_start_math(i) {
                return self.token_at_or_after(end_byte);
            }
            if let Some(segment) = self.segment_at(i) {
                if segment.include_body {
                    return segment.head_end;
                }
                return segment.end;
            }
        }
        let Some(head) = self.read_head(i, false) else {
            return i + 1;
        };
        let Some(rule_kind) = self.classify(&head) else {
            return i + 1;
        };
        if head.name_fused
            && matches!(
                rule_kind,
                BlockKind::Div
                    | BlockKind::Table
                    | BlockKind::TabView
                    | BlockKind::Note
                    | BlockKind::AlignLeft
                    | BlockKind::AlignRight
                    | BlockKind::AlignCenter
                    | BlockKind::AlignJustify
            )
        {
            return i + 1;
        }
        if rule_kind == BlockKind::Note && head.has_args {
            self.reprocess_head_segments(&head, end, depth, events);
            return head.head_end;
        }
        if rule_kind == BlockKind::Iframe
            && let Some(range) = self.iframe_greedy_tail_range(i, &head)
        {
            self.output.greedy_ranges.push(range);
            return self.token_at_or_after(range.1);
        }
        if rule_kind == BlockKind::User
            && let Some(range) = self.user_closer_eating_range(i, &head)
        {
            self.output.greedy_ranges.push(range);
            return head.head_end;
        }
        if let Some(kind) = Self::kind_of(rule_kind)
            && kind.footnote_zone_gated()
            && self.in_footnote_first_line(self.tokens[i].span_start())
        {
            return head.head_end;
        }
        match Self::kind_of(rule_kind) {
            Some(WikidotBlockKind::Table) => {
                if self.on_single_line_content_line(i) {
                    return head.head_end;
                }
                if let Some(measure) = self.measure_table(i, &head, end, depth) {
                    let next = measure.end;
                    self.apply_measure(measure, depth, events, true);
                    next
                } else {
                    head.head_end
                }
            }
            Some(WikidotBlockKind::TabView) => {
                if self.tabview_banned(i) || !self.tabview_line_prefix_clean(i) {
                    return head.head_end;
                }
                if let Some(measure) = self.measure_tabview(i, &head, end, depth)
                    && !self.tabview_measure_swallows_tab_close(&measure, end, events)
                {
                    let next = measure.end;
                    self.apply_tabview_measure(measure, depth, events);
                    next
                } else {
                    head.head_end
                }
            }
            Some(
                kind @ (WikidotBlockKind::Div
                | WikidotBlockKind::AlignCenter
                | WikidotBlockKind::AlignRight
                | WikidotBlockKind::AlignLeft
                | WikidotBlockKind::AlignJustify
                | WikidotBlockKind::Collapsible
                | WikidotBlockKind::Note),
            ) => {
                if self.head_valid(kind, &head, i) {
                    events.push(Event {
                        kind,
                        scored: head.flag_score,
                        head: i,
                        head_end: head.head_end,
                        closer: 0,
                        closer_end: 0,
                        is_close: false,
                        exhibited: false,
                        body_start_byte: 0,
                    });
                } else if kind == WikidotBlockKind::Div
                    && !self.on_heading_line(i)
                    && !self.in_bibliography_body(i)
                    && !self.footnote_literal_div_head(&head)
                    && let Some(swallow) =
                        self.scored_alias_swallowed_close_end(&head, end, events)
                {
                    let body_start_idx = match swallow {
                        ScoredAliasSwallow::Accepted(idx) => idx,
                        ScoredAliasSwallow::Pass2Absorbed {
                            close_tail,
                            swallowed_close,
                            swallowed_close_end,
                        } => {
                            events.push(Event {
                                kind,
                                scored: false,
                                head: 0,
                                head_end: 0,
                                closer: swallowed_close,
                                closer_end: swallowed_close_end,
                                is_close: true,
                                exhibited: false,
                                body_start_byte: 0,
                            });
                            close_tail
                        }
                    };
                    events.push(Event {
                        kind,
                        scored: head.flag_score,
                        head: i,
                        head_end: body_start_idx,
                        closer: 0,
                        closer_end: 0,
                        is_close: false,
                        exhibited: false,
                        body_start_byte: self.tokens[body_start_idx].span_start(),
                    });
                    return body_start_idx;
                } else if kind == WikidotBlockKind::Div
                    && !self.on_heading_line(i)
                    && !self.in_bibliography_body(i)
                    && !self.footnote_literal_div_head(&head)
                    && let Some(body_start_idx) = self
                        .attributed_inline_surplus_div_body_start(&head, i, end, events)
                {
                    events.push(Event {
                        kind,
                        scored: head.flag_score,
                        head: i,
                        head_end: body_start_idx,
                        closer: 0,
                        closer_end: 0,
                        is_close: false,
                        exhibited: false,
                        body_start_byte: self.tokens[body_start_idx].span_start(),
                    });
                    return body_start_idx;
                } else {
                    self.output
                        .head_event_bytes
                        .insert(self.tokens[i].span_start());
                    if kind == WikidotBlockKind::Div {
                        self.walk.rejected_div_heads.push((i, head.head_end));
                    }
                    self.reprocess_head_segments(&head, end, depth, events);
                }
                head.head_end
            }
            _ => {
                if rule_kind == BlockKind::Module
                    && self.line_prefix_clean(i)
                    && let Some(next) = self.module_skip(i, &head, end)
                {
                    return next;
                }
                if self.is_exact_footnote_head(&head)
                    && self.walk.footnote_body_depth == 0
                    && let Some(FootnoteBodySpan {
                        body_start,
                        body_end,
                        after,
                    }) = self.measure_footnote(&head, end, depth)
                {
                    let mut first = body_start;
                    while first < body_end
                        && matches!(
                            self.tokens[first].token,
                            Token::LineBreak | Token::ParagraphBreak
                        )
                    {
                        first += 1;
                    }
                    let line = self.index.line_of[first];
                    let previous = self.walk.tabview_banned_lines[line];
                    self.walk.tabview_banned_lines[line] = true;
                    self.walk.footnote_body_depth += 1;
                    self.scan_segment(body_start, body_end, depth + 1);
                    self.walk.footnote_body_depth -= 1;
                    self.walk.tabview_banned_lines[line] = previous;
                    return after;
                }
                if rule_kind == BlockKind::Image
                    && self.tokens[i + 1..head.head_end].iter().any(|token| {
                        matches!(token.token, Token::LeftBlock | Token::LeftBlockEnd)
                    })
                {
                    return i + 1;
                }
                head.head_end
            }
        }
    }

    fn scan_closer(&mut self, i: usize, events: &mut Vec<Event>) -> usize {
        crate::work::record_work(1);
        let Some(head) = self.read_head(i, true) else {
            return i + 1;
        };
        if self.index.vanishing_div_closers.contains(&i) {
            return head.head_end;
        }
        let Some(rule_kind) = self.classify(&head) else {
            return i + 1;
        };
        if let Some(
            kind @ (WikidotBlockKind::Div
            | WikidotBlockKind::AlignCenter
            | WikidotBlockKind::AlignRight
            | WikidotBlockKind::AlignLeft
            | WikidotBlockKind::AlignJustify
            | WikidotBlockKind::Collapsible
            | WikidotBlockKind::Note),
        ) = Self::kind_of(rule_kind)
            && self.closer_valid(kind, i, head.head_end)
            && (!matches!(
                kind,
                WikidotBlockKind::AlignCenter
                    | WikidotBlockKind::AlignRight
                    | WikidotBlockKind::AlignLeft
                    | WikidotBlockKind::AlignJustify
            ) || self.bare_head(&head))
        {
            events.push(Event {
                kind,
                scored: false,
                head: 0,
                head_end: 0,
                closer: i,
                closer_end: head.head_end,
                is_close: true,
                exhibited: false,
                body_start_byte: 0,
            });
        }
        head.head_end
    }

    fn bibliography_ranges(&self) -> Vec<(usize, usize)> {
        let mut ranges = Vec::new();
        let mut i = 0_usize;
        while i < self.tokens.len() {
            if let Some(next) = self.skip_bibliography_opaque(i) {
                i = next;
                continue;
            }
            if self.tokens[i].token == Token::LeftBlock
                && self.starts_line(i)
                && self.raw_name_is(i, "bibliography")
                && let Some(head) = self.read_head(i, false)
            {
                match self.bibliography_close_after(head.head_end) {
                    Some(end) => {
                        ranges.push((i, end));
                        i = end;
                        continue;
                    }
                    None => break,
                }
            }
            i += 1;
        }
        ranges
    }

    fn bibliography_close_after(&self, mut j: usize) -> Option<usize> {
        while j < self.tokens.len() {
            if let Some(next) = self.skip_bibliography_opaque(j) {
                j = next;
                continue;
            }
            match self.tokens[j].token {
                Token::LeftBlockEnd => {
                    if self.source[self.tokens[j].span_start()..]
                        .starts_with("[[/bibliography]]")
                        && let Some(close) = self.read_head(j, true)
                        && self.followed_by_break(close.head_end)
                    {
                        return Some(close.head_end);
                    }
                    j += 1;
                }
                Token::InputEnd => return None,
                _ => j += 1,
            }
        }
        None
    }

    fn skip_bibliography_opaque(&self, i: usize) -> Option<usize> {
        let token = &self.tokens[i];
        match token.token {
            Token::LeftComment => self.skip_comment(i),
            Token::LeftBlock => {
                if let Some(candidate) =
                    self.index.code_candidates.get(&token.span_start())
                    && self.raw_name_is(i, "code")
                {
                    return Some(self.token_at_or_after(candidate.owner_end));
                }
                if let Some(segment) = self.segment_at(i) {
                    return (!segment.include_body).then_some(segment.end);
                }
                if !self.raw_name_is(i, "math") {
                    return None;
                }
                let head = self.read_head(i, false)?;
                (head.head_end..self.tokens.len()).find_map(|j| {
                    (self.tokens[j].token == Token::LeftBlockEnd)
                        .then(|| self.read_head(j, true))
                        .flatten()
                        .filter(|close| close.name.eq_ignore_ascii_case("math"))
                        .map(|close| close.head_end)
                })
            }
            _ => None,
        }
    }

    fn in_bibliography_body(&self, index: usize) -> bool {
        self.index
            .bib_ranges
            .first()
            .is_some_and(|(start, end)| *start < index && index < *end)
    }

    fn tabview_banned(&self, head_index: usize) -> bool {
        self.walk.tabview_banned_lines[self.index.line_of[head_index]]
            || self
                .index
                .bib_ranges
                .iter()
                .any(|(start, end)| *start < head_index && head_index < *end)
    }

    /// REFCORR213 (#507): `Div` runs before `TabView` in live Wikidot, so if a
    /// `[[div ...]]` inside a tab body swallows the tab's `[[/tab]]\n` via a
    /// scored-alias mid-tail swallow, the tab closer is destroyed before
    /// `TabView` runs and the `[[tabview]]` cannot form.
    fn tabview_measure_swallows_tab_close(
        &self,
        measure: &Measure,
        end: usize,
        events: &[Event],
    ) -> bool {
        for &(child_start, child_end) in &measure.children {
            let mut pos = child_start;
            while pos < child_end {
                if self.tokens[pos].token == Token::LeftBlock
                    && let Some(div_head) = self.read_head(pos, false)
                    && self.classify(&div_head) == Some(BlockKind::Div)
                    && !self.head_valid(WikidotBlockKind::Div, &div_head, pos)
                    && !self.on_heading_line(pos)
                    && !self.in_bibliography_body(pos)
                    && !self.footnote_literal_div_head(&div_head)
                    && let Some(swallow) =
                        self.scored_alias_swallowed_close_end(&div_head, end, events)
                {
                    let close_tail = match swallow {
                        ScoredAliasSwallow::Accepted(idx)
                        | ScoredAliasSwallow::Pass2Absorbed {
                            close_tail: idx, ..
                        } => idx,
                    };
                    if close_tail > child_end {
                        return true;
                    }
                }
                pos += 1;
            }
        }
        false
    }

    fn raw_name_is(&self, start: usize, expected: &str) -> bool {
        let mut j = start + 1;
        if self
            .tokens
            .get(j)
            .is_some_and(|token| token.token == Token::Whitespace)
        {
            j += 1;
        }
        let name_start = j;
        while let Some(token) = self.tokens.get(j) {
            match token.token {
                Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::RightBlock
                | Token::InputEnd => break,
                _ => j += 1,
            }
        }
        let text: String = self.tokens[name_start..j]
            .iter()
            .map(|token| token.slice)
            .collect();
        text.eq_ignore_ascii_case(expected)
    }

    fn apply_measure(
        &mut self,
        measure: Measure,
        depth: usize,
        events: &mut Vec<Event>,
        transparent: bool,
    ) {
        if !measure.degraded {
            self.output.pairs.extend(measure.pairs);
        }
        for (child_start, child_end) in measure.children {
            if transparent {
                self.walk_range(child_start, child_end, depth + 1, events);
            } else {
                self.scan_segment(child_start, child_end, depth + 1);
            }
        }
    }

    fn apply_tabview_measure(
        &mut self,
        measure: Measure,
        depth: usize,
        events: &mut Vec<Event>,
    ) {
        if !measure.degraded {
            self.output.pairs.extend(measure.pairs);
        }
        let mut spans: Vec<(usize, usize)> =
            Vec::with_capacity(measure.inter_tab_spans.len() + measure.children.len());
        spans.extend(measure.inter_tab_spans);
        spans.extend(measure.children);
        spans.sort_unstable_by_key(|(start, _)| *start);

        let mut tabview_events = Vec::new();
        for (start, end) in spans {
            self.walk_range(start, end, depth + 1, &mut tabview_events);
        }
        let kept = Self::forward_unmatched_block_events(tabview_events, events);
        self.pair_events(kept);
    }

    fn forward_unmatched_block_events(
        child_events: Vec<Event>,
        outer_events: &mut Vec<Event>,
    ) -> Vec<Event> {
        let mut open_stacks: [Vec<usize>; 7] = Default::default();
        let mut forward = vec![false; child_events.len()];
        for (idx, event) in child_events.iter().enumerate() {
            let kind_idx = match event.kind {
                WikidotBlockKind::Div => Some(0),
                WikidotBlockKind::Collapsible => Some(1),
                WikidotBlockKind::Note => Some(2),
                WikidotBlockKind::AlignCenter => Some(3),
                WikidotBlockKind::AlignRight => Some(4),
                WikidotBlockKind::AlignLeft => Some(5),
                WikidotBlockKind::AlignJustify => Some(6),
                _ => None,
            };
            if let Some(kind_slot) = kind_idx {
                if !event.is_close {
                    open_stacks[kind_slot].push(idx);
                } else if open_stacks[kind_slot].pop().is_none() {
                    forward[idx] = true;
                }
            }
        }
        for stack in open_stacks.into_iter().skip(1) {
            for idx in stack {
                forward[idx] = true;
            }
        }
        let mut kept = Vec::with_capacity(child_events.len());
        for (idx, event) in child_events.into_iter().enumerate() {
            if forward[idx] {
                outer_events.push(event);
            } else {
                kept.push(event);
            }
        }
        kept
    }

    fn pair_events(&mut self, events: Vec<Event>) {
        for event in &events {
            if event.is_close {
                let byte = self.tokens[event.closer].span_start();
                self.output.closer_event_bytes.insert((event.kind, byte));
            } else {
                let byte = self.tokens[event.head].span_start();
                self.output.head_event_bytes.insert(byte);
            }
        }
        const NON_ALIGN_KINDS: [WikidotBlockKind; 3] = [
            WikidotBlockKind::Div,
            WikidotBlockKind::Collapsible,
            WikidotBlockKind::Note,
        ];
        for kind in NON_ALIGN_KINDS {
            let evs: Vec<&Event> =
                events.iter().filter(|event| event.kind == kind).collect();
            if evs.is_empty() {
                continue;
            }
            let found = if kind.is_nesting() {
                if kind == WikidotBlockKind::Div && !self.walk.forced_div_pairs.is_empty()
                {
                    pair_div_with_forced(&evs, &mut self.walk.forced_div_pairs)
                } else {
                    pair_nest(&evs)
                }
            } else {
                pair_first(&evs)
            };
            for (h, c) in found {
                let head_byte = self.head_byte(evs[h].head);
                self.output.pairs.push(WikidotBlockPair {
                    kind,
                    scored: evs[h].scored,
                    head: evs[h].head,
                    head_end: evs[h].head_end,
                    head_byte,
                    closer: evs[c].closer,
                    closer_end: evs[c].closer_end,
                    flat: false,
                    exhibited: evs[h].exhibited,
                    closer_byte: 0,
                    body_start_byte: evs[h].body_start_byte,
                });
            }
        }
        let align_evs: Vec<&Event> = events
            .iter()
            .filter(|event| {
                matches!(
                    event.kind,
                    WikidotBlockKind::AlignCenter
                        | WikidotBlockKind::AlignRight
                        | WikidotBlockKind::AlignLeft
                        | WikidotBlockKind::AlignJustify
                )
            })
            .collect();
        for (h, c) in pair_align_events(&align_evs) {
            let head_byte = self.head_byte(align_evs[h].head);
            self.output.pairs.push(WikidotBlockPair {
                kind: align_evs[h].kind,
                scored: align_evs[h].scored,
                head: align_evs[h].head,
                head_end: align_evs[h].head_end,
                head_byte,
                closer: align_evs[c].closer,
                closer_end: align_evs[c].closer_end,
                flat: false,
                exhibited: align_evs[h].exhibited,
                closer_byte: 0,
                body_start_byte: align_evs[h].body_start_byte,
            });
        }
    }
}

fn align_pos_inside_scored_anchor(source: &str, pos: usize) -> bool {
    let lower = source[..pos].to_ascii_lowercase();
    let search_from = lower.rfind("[[/a]]").map_or(0, |idx| idx + 6);
    let tail = &lower[search_from..];
    let mut offset = 0;
    while let Some(rel) = tail[offset..].find("[[a") {
        let idx = offset + rel;
        let rest = &tail[idx + 3..];
        if rest.starts_with('_')
            && rest
                .as_bytes()
                .get(1)
                .is_none_or(|b| b.is_ascii_whitespace() || *b == b']')
            && rest.contains("]]")
        {
            return true;
        }
        if rest
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b']')
            && rest.contains("]]")
        {
            return false;
        }
        offset = idx + 3;
    }
    false
}

fn pair_align_events(evs: &[&Event]) -> Vec<(usize, usize)> {
    if evs.is_empty() {
        return Vec::new();
    }
    let first_kind = evs[0].kind;
    if evs.iter().all(|event| event.kind == first_kind) {
        return pair_nest(evs);
    }
    fn align_slot(kind: WikidotBlockKind) -> usize {
        match kind {
            WikidotBlockKind::AlignCenter => 0,
            WikidotBlockKind::AlignRight => 1,
            WikidotBlockKind::AlignLeft => 2,
            WikidotBlockKind::AlignJustify => 3,
            _ => unreachable!(),
        }
    }
    type AlignMemoEntry = Option<Option<(usize, Vec<(usize, usize)>)>>;
    fn match_block(
        pos: usize,
        active: &[usize],
        evs: &[&Event],
        block_memo: &mut [AlignMemoEntry],
        body_memo: &mut [[AlignMemoEntry; 4]],
    ) -> Option<(usize, Vec<(usize, usize)>)> {
        if let Some(cached) = &block_memo[pos] {
            return cached.clone();
        }
        let event = evs[active[pos]];
        if event.is_close {
            block_memo[pos] = Some(None);
            return None;
        }
        let res = match_body(pos + 1, event.kind, active, evs, block_memo, body_memo)
            .map(|(close_pos, mut inner)| {
                inner.push((active[pos], active[close_pos]));
                (close_pos + 1, inner)
            });
        block_memo[pos] = Some(res.clone());
        res
    }
    fn match_body(
        pos: usize,
        kind: WikidotBlockKind,
        active: &[usize],
        evs: &[&Event],
        block_memo: &mut [AlignMemoEntry],
        body_memo: &mut [[AlignMemoEntry; 4]],
    ) -> Option<(usize, Vec<(usize, usize)>)> {
        if pos >= active.len() {
            return None;
        }
        let slot = align_slot(kind);
        if let Some(cached) = &body_memo[pos][slot] {
            return cached.clone();
        }
        crate::work::record_work(1);
        let event = evs[active[pos]];
        if event.is_close && event.kind == kind {
            let res = Some((pos, Vec::new()));
            body_memo[pos][slot] = Some(res.clone());
            return res;
        }
        if !event.is_close
            && let Some((after_sub, sub_pairs)) =
                match_block(pos, active, evs, block_memo, body_memo)
            && let Some((close_pos, mut rest_pairs)) =
                match_body(after_sub, kind, active, evs, block_memo, body_memo)
        {
            rest_pairs.extend(sub_pairs);
            let res = Some((close_pos, rest_pairs));
            body_memo[pos][slot] = Some(res.clone());
            return res;
        }
        let res = match_body(pos + 1, kind, active, evs, block_memo, body_memo);
        body_memo[pos][slot] = Some(res.clone());
        res
    }
    let mut consumed = vec![false; evs.len()];
    let mut out = Vec::new();
    loop {
        let active: Vec<usize> = (0..evs.len()).filter(|&i| !consumed[i]).collect();
        if active.is_empty() {
            break;
        }
        let mut block_memo: Vec<AlignMemoEntry> = vec![None; active.len()];
        let mut body_memo: Vec<[AlignMemoEntry; 4]> =
            vec![[None, None, None, None]; active.len() + 1];
        let mut changed = false;
        let mut pos = 0;
        while pos < active.len() {
            if let Some((next_pos, pairs)) =
                match_block(pos, &active, evs, &mut block_memo, &mut body_memo)
            {
                for (h, c) in pairs {
                    consumed[h] = true;
                    consumed[c] = true;
                    out.push((h, c));
                }
                changed = true;
                pos = next_pos;
            } else {
                pos += 1;
            }
        }
        if !changed {
            break;
        }
    }
    out
}

fn pair_div_with_forced(
    evs: &[&Event],
    forced: &mut Vec<(usize, usize)>,
) -> Vec<(usize, usize)> {
    let forced = std::mem::take(forced);
    let mut used = vec![false; evs.len()];
    let mut out = Vec::new();
    for (head_token, closer_token) in forced {
        let head = evs
            .iter()
            .position(|event| !event.is_close && event.head == head_token);
        let closer = evs
            .iter()
            .position(|event| event.is_close && event.closer == closer_token);
        if let (Some(h), Some(c)) = (head, closer) {
            used[h] = true;
            used[c] = true;
            out.push((h, c));
        }
    }
    let rest_indices: Vec<usize> = (0..evs.len()).filter(|index| !used[*index]).collect();
    let rest: Vec<&Event> = rest_indices.iter().map(|&index| evs[index]).collect();
    for (h, c) in pair_nest(&rest) {
        out.push((rest_indices[h], rest_indices[c]));
    }
    out
}

fn segment_kind_pairs(events: &[Event], kind: WikidotBlockKind) -> Vec<(usize, usize)> {
    let evs: Vec<&Event> = events.iter().filter(|event| event.kind == kind).collect();
    if evs.is_empty() {
        return Vec::new();
    }
    let found = if kind.is_nesting() {
        pair_nest(&evs)
    } else {
        pair_first(&evs)
    };
    found
        .into_iter()
        .map(|(h, c)| (evs[h].head, evs[c].closer))
        .collect()
}

fn insert_event_in_token_order(events: &mut Vec<Event>, new_event: Event) {
    let key = |event: &Event| {
        if event.is_close {
            event.closer
        } else {
            event.head
        }
    };
    let pos = events
        .iter()
        .position(|event| key(event) > key(&new_event))
        .unwrap_or(events.len());
    events.insert(pos, new_event);
}

fn pair_first(evs: &[&Event]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < evs.len() {
        if evs[i].is_close {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let partner = loop {
            if j >= evs.len() {
                break None;
            }
            if evs[j].is_close {
                break Some(j);
            }
            j += 1;
        };
        match partner {
            Some(p) => {
                out.push((i, p));
                i = p + 1;
            }
            None => break,
        }
    }
    out
}

struct NestTree {
    size: usize,
    sum: Vec<i64>,
    min_prefix: Vec<i64>,
    heads: Vec<usize>,
    closers: Vec<usize>,
}

impl NestTree {
    fn new(evs: &[&Event]) -> Self {
        let mut size = 1_usize;
        while size < evs.len() {
            size *= 2;
        }
        let mut tree = NestTree {
            size,
            sum: vec![0; 2 * size],
            min_prefix: vec![0; 2 * size],
            heads: vec![0; 2 * size],
            closers: vec![0; 2 * size],
        };
        for (i, ev) in evs.iter().enumerate() {
            let value = if ev.is_close { -1 } else { 1 };
            tree.sum[size + i] = value;
            tree.min_prefix[size + i] = value;
            tree.heads[size + i] = usize::from(!ev.is_close);
            tree.closers[size + i] = usize::from(ev.is_close);
        }
        for k in (1..size).rev() {
            tree.pull(k);
        }
        tree
    }

    fn pull(&mut self, k: usize) {
        self.sum[k] = self.sum[2 * k] + self.sum[2 * k + 1];
        self.min_prefix[k] =
            self.min_prefix[2 * k].min(self.sum[2 * k] + self.min_prefix[2 * k + 1]);
        self.heads[k] = self.heads[2 * k] + self.heads[2 * k + 1];
        self.closers[k] = self.closers[2 * k] + self.closers[2 * k + 1];
    }

    fn kill(&mut self, index: usize) {
        let mut k = self.size + index;
        self.sum[k] = 0;
        self.min_prefix[k] = 0;
        self.heads[k] = 0;
        self.closers[k] = 0;
        k /= 2;
        while k >= 1 {
            self.pull(k);
            if k == 1 {
                break;
            }
            k /= 2;
        }
    }

    fn is_alive_head(&self, index: usize) -> bool {
        self.heads[self.size + index] == 1
    }

    fn range_count(&self, values: &[usize], mut l: usize, mut r: usize) -> usize {
        let mut total = 0_usize;
        l += self.size;
        r += self.size;
        while l < r {
            if l % 2 == 1 {
                total += values[l];
                l += 1;
            }
            if r % 2 == 1 {
                r -= 1;
                total += values[r];
            }
            l /= 2;
            r /= 2;
        }
        total
    }

    fn range_heads(&self, l: usize, r: usize) -> usize {
        self.range_count(&self.heads, l, r)
    }

    fn range_closers(&self, l: usize, r: usize) -> usize {
        self.range_count(&self.closers, l, r)
    }

    fn first_head(&self, lo: usize, hi: usize) -> Option<usize> {
        self.find_first(1, 0, self.size, lo, hi)
    }

    fn find_first(
        &self,
        node: usize,
        l: usize,
        r: usize,
        lo: usize,
        hi: usize,
    ) -> Option<usize> {
        if r <= lo || l >= hi || self.heads[node] == 0 {
            return None;
        }
        if r - l == 1 {
            return Some(l);
        }
        let mid = (l + r) / 2;
        self.find_first(2 * node, l, mid, lo, hi)
            .or_else(|| self.find_first(2 * node + 1, mid, r, lo, hi))
    }

    fn balance(&self, lo: usize, hi: usize) -> Option<usize> {
        self.find_balance(1, 0, self.size, lo, hi, 0)
    }

    fn find_balance(
        &self,
        node: usize,
        l: usize,
        r: usize,
        lo: usize,
        hi: usize,
        acc: i64,
    ) -> Option<usize> {
        if r <= lo || l >= hi {
            return None;
        }
        if lo <= l && r <= hi && acc + self.min_prefix[node] > 0 {
            return None;
        }
        if r - l == 1 {
            return (acc + self.sum[node] == 0).then_some(l);
        }
        let mid = (l + r) / 2;
        if let Some(found) = self.find_balance(2 * node, l, mid, lo, hi, acc) {
            return Some(found);
        }
        let left_from = l.max(lo);
        let left_to = mid.min(hi);
        let left_sum = if left_from < left_to {
            self.range_sum(left_from, left_to)
        } else {
            0
        };
        self.find_balance(2 * node + 1, mid, r, lo, hi, acc + left_sum)
    }

    fn range_sum(&self, mut l: usize, mut r: usize) -> i64 {
        let mut total = 0_i64;
        l += self.size;
        r += self.size;
        while l < r {
            if l % 2 == 1 {
                total += self.sum[l];
                l += 1;
            }
            if r % 2 == 1 {
                r -= 1;
                total += self.sum[r];
            }
            l /= 2;
            r /= 2;
        }
        total
    }
}

fn pair_nest(evs: &[&Event]) -> Vec<(usize, usize)> {
    crate::work::record_work(evs.len());
    let mut tree = NestTree::new(evs);
    let mut out = Vec::new();
    let mut stack: Vec<(usize, usize)> = vec![(0, evs.len())];
    while let Some((mut lo, mut hi)) = stack.pop() {
        crate::work::record_work(1);
        while let Some(h) = tree.first_head(lo, hi) {
            crate::work::record_work(1);
            let heads = tree.range_heads(h, hi);
            let closers = tree.range_closers(h, hi);
            if heads > closers {
                let mut to_kill = heads - closers;
                for k in (h..hi).rev() {
                    crate::work::record_work(1);
                    if to_kill == 0 {
                        break;
                    }
                    if tree.is_alive_head(k) {
                        tree.kill(k);
                        to_kill -= 1;
                    }
                }
                if !tree.is_alive_head(h) {
                    continue;
                }
            }
            let p = tree
                .balance(h, hi)
                .expect("live head with heads <= closers always balances");
            out.push((h, p));
            if p + 1 < hi {
                stack.push((p + 1, hi));
            }
            lo = h + 1;
            hi = p;
        }
    }
    out
}

impl<'a, 't> Scanner<'a, 't> {
    fn read_kind_head(&self, pos: usize, kind: WikidotBlockKind) -> Option<HeadRead> {
        let head = self.read_head(pos, false)?;
        let rule_kind = self.classify(&head)?;
        (Self::kind_of(rule_kind) == Some(kind)).then_some(head)
    }

    fn read_kind_closer(&self, pos: usize, kind: WikidotBlockKind) -> Option<HeadRead> {
        let head = self.read_head(pos, true)?;
        let rule_kind = self.classify(&head)?;
        (Self::kind_of(rule_kind) == Some(kind)).then_some(head)
    }

    fn skip_structure_space(&self, pos: usize, limit: usize) -> Option<usize> {
        self.skip_structure_space_depth(pos, limit, 0)
    }

    fn skip_structure_space_depth(
        &self,
        mut pos: usize,
        limit: usize,
        depth: usize,
    ) -> Option<usize> {
        loop {
            if pos >= limit || self.zone_end(pos).is_some() {
                return None;
            }
            match self.tokens[pos].token {
                Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::Quote => pos += 1,
                Token::LeftComment => pos = self.skip_comment(pos)?,
                Token::LeftBlock if depth < 32 => {
                    if let Some(segment) = self.segment_at(pos) {
                        if segment.include_body {
                            let body_first = self.token_at_or_after(segment.body.start);
                            let body_last = self.token_at_or_after(segment.body.end);
                            if let Some(inner) = self.skip_structure_space_depth(
                                body_first,
                                body_last.min(limit),
                                depth + 1,
                            ) {
                                return Some(inner);
                            }
                        }
                        pos = segment.end;
                    } else {
                        return Some(pos);
                    }
                }
                _ => return Some(pos),
            }
        }
    }

    fn module_skip(
        &self,
        head_index: usize,
        head: &HeadRead,
        limit: usize,
    ) -> Option<usize> {
        if limit != self.tokens.len() {
            return self.module_skip_search(head_index, head, limit);
        }
        if let Some(cached) = self.memos.module_skip_memo.borrow().get(&head_index) {
            return *cached;
        }
        let result = self.module_skip_search(head_index, head, limit);
        self.memos
            .module_skip_memo
            .borrow_mut()
            .insert(head_index, result);
        result
    }

    fn module_skip_search(
        &self,
        head_index: usize,
        head: &HeadRead,
        limit: usize,
    ) -> Option<usize> {
        let mut k = head_index + 1;
        while k < head.head_end
            && !matches!(
                self.tokens[k].token,
                Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::RightBlock
                    | Token::RightLink
            )
        {
            k += 1;
        }
        while k < head.head_end && self.tokens[k].token == Token::Whitespace {
            k += 1;
        }
        let mut subname = String::new();
        while k < head.head_end
            && !matches!(
                self.tokens[k].token,
                Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::RightBlock
                    | Token::RightLink
            )
        {
            subname.push_str(self.tokens[k].slice);
            k += 1;
        }
        if matches!(
            subname.to_ascii_lowercase().as_str(),
            "backlinks"
                | "categories"
                | "join"
                | "pagetree"
                | "rate"
                | "tagcloud"
                | "redirect"
        ) {
            return Some(head.head_end);
        }
        let next_closer = self
            .index
            .module_closers
            .partition_point(|closer| *closer < head.head_end);
        if self
            .index
            .module_closers
            .get(next_closer)
            .is_none_or(|closer| *closer >= limit)
        {
            return Some(head.head_end);
        }
        let mut j = head.head_end;
        while j < limit {
            if let Some(zone_end) = self.zone_end(j) {
                j = zone_end.min(limit);
                continue;
            }
            match self.tokens[j].token {
                Token::LeftComment => {
                    j = self.skip_comment(j)?;
                }
                Token::LeftBlockEnd => {
                    if let Some(close) = self.read_head(j, true) {
                        if close.name.eq_ignore_ascii_case("module") {
                            return Some(close.head_end);
                        }
                        j = close.head_end;
                    } else {
                        j += 1;
                    }
                }
                Token::LeftBlock | Token::LeftBlockStar => {
                    j = self.skip_construct_in_body(j, limit, 0)?;
                }
                _ => j += 1,
            }
        }
        Some(head.head_end)
    }

    fn skip_construct_in_body(
        &self,
        j: usize,
        limit: usize,
        depth: usize,
    ) -> Option<usize> {
        self.skip_construct_in_body_flagged(j, limit, depth, true)
    }

    fn skip_construct_in_body_flagged(
        &self,
        j: usize,
        limit: usize,
        depth: usize,
        skip_module_bodies: bool,
    ) -> Option<usize> {
        let first = &self.tokens[j];
        if first.token == Token::LeftBlock {
            if let Some(candidate) = self.index.code_candidates.get(&first.span_start())
                && self.raw_name_is(j, "code")
            {
                return Some(self.token_at_or_after(candidate.owner_end));
            }
            if let Some(segment) = self.segment_at(j) {
                return Some(if segment.include_body {
                    segment.head_end
                } else {
                    segment.end
                });
            }
        }
        let head = self.read_head(j, false)?;
        let Some(rule_kind) = self.classify(&head) else {
            return Some(j + 1);
        };
        match Self::kind_of(rule_kind) {
            Some(WikidotBlockKind::Table) => {
                match self.measure_table(j, &head, limit, depth + 1) {
                    Some(measure) => {
                        self.record_reach(measure.end);
                        Some(measure.end)
                    }
                    None => {
                        self.record_reach(limit + 1);
                        Some(head.head_end)
                    }
                }
            }
            Some(WikidotBlockKind::TabView) => {
                // Mirror the top-level scan's dispatch inside bodies too: a
                // tabview head that does not start its line (modulo quote
                // markers) is body text to the descent, not a formed view, so
                // only its head is skipped. An unformed inner view's first
                // tab closer then ends the enclosing tab, as live does
                // (muse-probe-tvp-o5; BRIEF-TVP (16)).
                if self.tabview_banned(j) || !self.tabview_line_prefix_clean(j) {
                    return Some(head.head_end);
                }
                match self.measure_tabview(j, &head, limit, depth + 1) {
                    Some(measure) => Some(measure.end),
                    None => Some(head.head_end),
                }
            }
            _ => {
                if self.is_exact_footnote_head(&head) {
                    match self.measure_footnote(&head, limit, depth) {
                        Some(span) => {
                            self.record_reach(span.after);
                            Some(span.after)
                        }
                        None => {
                            self.record_reach(limit + 1);
                            Some(head.head_end)
                        }
                    }
                } else if rule_kind == BlockKind::Module
                    && skip_module_bodies
                    && self.line_prefix_clean(j)
                {
                    let skipped = self.module_skip(j, &head, limit);
                    match skipped {
                        Some(end) => self.record_reach(end),
                        None => self.record_reach(limit + 1),
                    }
                    skipped
                } else if rule_kind == BlockKind::Image
                    && self.tokens[j + 1..head.head_end].iter().any(|token| {
                        matches!(token.token, Token::LeftBlock | Token::LeftBlockEnd)
                    })
                {
                    Some(j + 1)
                } else {
                    Some(head.head_end)
                }
            }
        }
    }

    fn is_exact_footnote_head(&self, head: &HeadRead) -> bool {
        self.classify(head) == Some(BlockKind::Footnote)
            && head.name == "footnote"
            && !head.flag_star
            && !head.flag_score
            && !head.has_args
            && head.head_end == head.name_end + 1
    }

    fn is_exact_footnote_closer(&self, head: &HeadRead) -> bool {
        self.classify(head) == Some(BlockKind::Footnote)
            && head.name == "footnote"
            && !head.flag_star
            && !head.flag_score
            && head.head_end == head.name_end + 1
    }

    fn measure_footnote(
        &self,
        head: &HeadRead,
        limit: usize,
        depth: usize,
    ) -> Option<FootnoteBodySpan> {
        let mut j = head.head_end;
        while j < limit {
            if let Some(zone_end) = self.zone_end(j) {
                j = zone_end.min(limit);
                continue;
            }
            match self.tokens[j].token {
                Token::LeftComment => {
                    j = self.skip_comment(j)?;
                }
                Token::LeftBlock | Token::LeftBlockStar => {
                    let inner = self.read_head(j, false);
                    if inner
                        .as_ref()
                        .is_some_and(|inner| self.is_exact_footnote_head(inner))
                    {
                        j = inner?.head_end;
                    } else {
                        j = self.skip_construct_in_body(j, limit, depth)?;
                    }
                }
                Token::LeftBlockEnd => {
                    if let Some(close) = self.read_head(j, true) {
                        if self.is_exact_footnote_closer(&close) {
                            if head.head_end < j {
                                self.output.footnote_body_ranges.borrow_mut().insert((
                                    self.tokens[head.head_end].span_start(),
                                    self.tokens[j - 1].span_end(),
                                ));
                            }
                            return Some(FootnoteBodySpan {
                                body_start: head.head_end,
                                body_end: j,
                                after: close.head_end,
                            });
                        }
                        j = close.head_end;
                    } else {
                        j += 1;
                    }
                }
                _ => j += 1,
            }
        }
        None
    }

    fn find_tab_end(
        &self,
        start: usize,
        limit: usize,
        depth: usize,
    ) -> Option<CloserTokenSpan> {
        self.memos
            .tab_body_scan_depth
            .set(self.memos.tab_body_scan_depth.get() + 1);
        let result = self.find_tab_end_inner(start, limit, depth);
        self.memos
            .tab_body_scan_depth
            .set(self.memos.tab_body_scan_depth.get() - 1);
        result
    }

    fn crossed_view_closer_recovers(&self, from: usize, limit: usize) -> bool {
        let mut saw_tab_close = false;
        for token in from..limit.min(self.tokens.len()) {
            if self.tokens[token].token != Token::LeftBlockEnd {
                continue;
            }
            let Some(close) = self.read_head(token, true) else {
                continue;
            };
            match self.classify(&close).and_then(Self::kind_of) {
                Some(WikidotBlockKind::Tab) => saw_tab_close = true,
                Some(WikidotBlockKind::TabView) if saw_tab_close => {
                    self.record_reach(close.head_end);
                    return true;
                }
                _ => {}
            }
        }
        self.record_reach(limit + 1);
        false
    }

    fn find_tab_end_inner(
        &self,
        start: usize,
        limit: usize,
        depth: usize,
    ) -> Option<CloserTokenSpan> {
        if !self.has_tab_closer_in(start, limit) {
            self.record_reach(limit + 1);
            return None;
        }
        let mut j = start;
        while j < limit {
            if let Some(zone_end) = self.zone_end(j) {
                j = zone_end.min(limit);
                continue;
            }
            match self.tokens[j].token {
                Token::LeftComment => {
                    j = self.skip_comment(j)?;
                }
                Token::LeftBlock | Token::LeftBlockStar => {
                    j = self.skip_construct_in_body(j, limit, depth)?;
                }
                Token::LeftBlockEnd => {
                    if let Some(close) = self.read_head(j, true) {
                        match self.classify(&close).and_then(Self::kind_of) {
                            Some(WikidotBlockKind::Tab) => {
                                self.record_reach(close.head_end);
                                return Some(CloserTokenSpan {
                                    closer: j,
                                    closer_end: close.head_end,
                                });
                            }
                            Some(WikidotBlockKind::TabView) => {
                                let nested_view = (start..j).any(|token| {
                                    self.read_kind_head(token, WikidotBlockKind::TabView)
                                        .is_some()
                                });
                                if !nested_view
                                    && self.crossed_view_closer_recovers(
                                        close.head_end,
                                        limit,
                                    )
                                {
                                    j = close.head_end;
                                    continue;
                                }
                                self.record_reach(close.head_end);
                                return None;
                            }
                            _ => j = close.head_end,
                        }
                    } else {
                        j += 1;
                    }
                }
                _ => j += 1,
            }
        }
        self.record_reach(limit + 1);
        None
    }

    fn collect_table_opaque_ranges(
        &self,
        trimmed_start: usize,
        trimmed_end: usize,
    ) -> Vec<(usize, usize)> {
        let mut ranges = Vec::new();
        for range in self.index.comment_literal_regions.ranges() {
            if range.end <= trimmed_start {
                continue;
            }
            if range.start >= trimmed_end {
                break;
            }
            ranges.push((range.start.max(trimmed_start), range.end.min(trimmed_end)));
        }
        {
            let footnote_ranges = self.output.footnote_body_ranges.borrow();
            for &(start, end) in &*footnote_ranges {
                if start >= trimmed_start && end <= trimmed_end {
                    ranges.push((start, end));
                }
            }
        }
        let start_token = self.token_at_or_after(trimmed_start);
        let end_token = self.token_at_or_after(trimmed_end);
        let mut index = start_token;
        while index < end_token {
            match self.tokens[index].token {
                Token::LeftComment => {
                    let next =
                        self.skip_comment(index).unwrap_or(index + 1).min(end_token);
                    let start_byte = self.tokens[index].span_start().max(trimmed_start);
                    let end_byte = self.tokens[next - 1].span_end().min(trimmed_end);
                    ranges.push((start_byte, end_byte));
                    index = next.max(index + 1);
                }
                Token::LeftBlock | Token::LeftBlockStar => {
                    let head = self.read_head(index, false);
                    if let Some(head) = head
                        && self.is_exact_footnote_head(&head)
                        && let Some(span) = self.measure_footnote(&head, end_token, 0)
                    {
                        let next = span.after.min(end_token).max(index + 1);
                        let start_byte =
                            self.tokens[index].span_start().max(trimmed_start);
                        let end_byte = self.tokens[next - 1].span_end().min(trimmed_end);
                        ranges.push((start_byte, end_byte));
                        index = next;
                        continue;
                    }
                    index += 1;
                }
                _ => index += 1,
            }
        }
        merge_opaque_ranges(&mut ranges);
        ranges
    }

    fn measure_table(
        &self,
        head_index: usize,
        head: &HeadRead,
        limit: usize,
        depth: usize,
    ) -> Option<Measure> {
        if depth > MAX_SCAN_DEPTH {
            return None;
        }
        if let Some(cached) = self
            .memos
            .table_measure_memo
            .borrow()
            .get(&(head_index, limit))
        {
            return cached.clone();
        }
        if self.memos.measure_guard.get() >= MAX_SCAN_DEPTH {
            self.memos
                .measure_guard_trips
                .set(self.memos.measure_guard_trips.get() + 1);
            return None;
        }
        self.memos
            .measure_guard
            .set(self.memos.measure_guard.get() + 1);
        let result = self.measure_table_inner(head_index, head, limit, 0);
        self.memos
            .measure_guard
            .set(self.memos.measure_guard.get() - 1);
        self.memos
            .table_measure_memo
            .borrow_mut()
            .insert((head_index, limit), result.clone());
        result
    }

    fn measure_table_inner(
        &self,
        head_index: usize,
        _head: &HeadRead,
        limit: usize,
        depth: usize,
    ) -> Option<Measure> {
        if depth > MAX_SCAN_DEPTH {
            return None;
        }
        let table_start_byte = self.tokens.get(head_index)?.span_start();
        let limit_byte = self
            .tokens
            .get(limit)
            .map_or(self.source.len(), |token| token.span_start());
        if table_start_byte >= limit_byte {
            return None;
        }
        let mut memo = crate::parsing::wikidot_scan::TableScanMemo::default();
        let matched = crate::parsing::wikidot_scan::scan_table_block(
            &self.source[..limit_byte],
            table_start_byte,
            &mut memo,
        )?;
        let body_open_end_byte = matched.head_close + 2;
        let close_table_byte = matched.end.checked_sub("[[/table]]".len())?;
        if body_open_end_byte > close_table_byte {
            unreachable!(
                "scan_table_block ensures body_open_end_byte <= close_table_byte"
            );
        }
        let table_head_end_tok = self.token_at_or_after(body_open_end_byte);
        let table_closer_tok = self.token_at_or_after(close_table_byte);
        let table_closer_end_tok = self.token_at_or_after(matched.end);
        if table_closer_tok >= limit || self.zone_end(table_closer_tok).is_some() {
            return None;
        }

        let raw_body = &self.source[body_open_end_byte..close_table_byte];
        let trimmed_lead = raw_body.len() - raw_body.trim_start().len();
        let trimmed_start = body_open_end_byte + trimmed_lead;
        let trimmed_end = trimmed_start + raw_body.trim().len();

        let nested = crate::parsing::wikidot_scan::scan_paired_tables(
            self.source,
            trimmed_start..trimmed_end,
        );
        let opaque = self.collect_table_opaque_ranges(trimmed_start, trimmed_end);
        let rows = crate::parsing::wikidot_scan::scan_table_rows(
            self.source,
            trimmed_start..trimmed_end,
            &nested,
            &opaque,
        );
        if rows.is_empty() {
            return None;
        }

        let mut measure = Measure {
            end: table_closer_end_tok,
            pairs: Vec::new(),
            children: Vec::new(),
            inter_tab_spans: Vec::new(),
            degraded: false,
        };
        if table_gaps_have_stray_row_opener(
            self.source,
            trimmed_start,
            trimmed_end,
            &rows,
            &nested,
            &opaque,
        ) {
            measure.degraded = true;
        }

        for row in &rows {
            let row_head_tok = self.token_at_or_after(row.start);
            let row_head_end_tok = self.token_at_or_after(row.head_end);
            let row_closer_tok = self.token_at_or_after(row.close_start);
            let row_closer_end_tok = self.token_at_or_after(row.close_end);
            let cells = crate::parsing::wikidot_scan::scan_table_cells(
                self.source,
                row.inner_start..row.inner_end,
                &nested,
                &opaque,
            );
            if cells.is_empty() {
                continue;
            }
            for cell in &cells {
                let cell_head_tok = self.token_at_or_after(cell.start);
                let cell_head_end_tok = self.token_at_or_after(cell.head_end);
                let cell_closer_tok = self.token_at_or_after(cell.close_start);
                let cell_closer_end_tok = self.token_at_or_after(cell.close_end);
                measure.pairs.push(WikidotBlockPair {
                    kind: WikidotBlockKind::Cell,
                    scored: false,
                    head: cell_head_tok,
                    head_end: cell_head_end_tok,
                    head_byte: cell.start,
                    closer: cell_closer_tok,
                    closer_end: cell_closer_end_tok,
                    flat: false,
                    exhibited: false,
                    closer_byte: cell.close_start,
                    body_start_byte: cell.head_end,
                });
            }
            measure.pairs.push(WikidotBlockPair {
                kind: WikidotBlockKind::Row,
                scored: false,
                head: row_head_tok,
                head_end: row_head_end_tok,
                head_byte: row.start,
                closer: row_closer_tok,
                closer_end: row_closer_end_tok,
                flat: false,
                exhibited: false,
                closer_byte: row.close_start,
                body_start_byte: row.head_end,
            });
        }
        if table_head_end_tok < table_closer_tok {
            measure
                .children
                .push((table_head_end_tok, table_closer_tok));
        }
        measure.pairs.push(WikidotBlockPair {
            kind: WikidotBlockKind::Table,
            scored: false,
            head: head_index,
            head_end: table_head_end_tok,
            head_byte: table_start_byte,
            closer: table_closer_tok,
            closer_end: table_closer_end_tok,
            flat: false,
            exhibited: false,
            closer_byte: close_table_byte,
            body_start_byte: body_open_end_byte,
        });
        Some(measure)
    }

    /// After a nested view's accepted closer: whether the enclosing view
    /// still has a closer of its own after this closer, i.e. this span left
    /// an outer section for the enclosing view (or its remaining outer
    /// tabs) to close with. Leftmost Text_Wiki matching only releases the
    /// closer to the nested view when a later outer section exists
    /// (saved-page probes muse-probe-tvp-o3-c / h / q / s and
    /// muse-probe-tfp-w1..w14: no outer section at the closer means the
    /// enclosing view keeps it and the nested view stays literal, even when
    /// the nested view itself is clean). A detached view closer in this
    /// window is not an outer section, and a next view opener ends the
    /// window with no section.
    fn tabview_outer_section_follows(
        &self,
        from: usize,
        limit: usize,
        depth: usize,
    ) -> bool {
        if depth > MAX_SCAN_DEPTH {
            return false;
        }
        let mut j = from;
        while j < limit {
            if let Some(zone_end) = self.zone_end(j) {
                j = zone_end.min(limit);
                continue;
            }
            match self.tokens[j].token {
                Token::LeftBlock | Token::LeftBlockStar => {
                    let Some(thead) = self.read_head(j, false) else {
                        j += 1;
                        continue;
                    };
                    let Some(rule_kind) = self.classify(&thead) else {
                        j += 1;
                        continue;
                    };
                    match Self::kind_of(rule_kind) {
                        Some(WikidotBlockKind::TabView) => {
                            if self.tabview_banned(j) || !self.line_prefix_clean(j) {
                                j = thead.head_end;
                                continue;
                            }
                            // The next view is a sibling: the outer
                            // continuation a nested view still needs can
                            // live past it (z-two-sibling-inners). Skip a
                            // whole sibling view when it pairs; otherwise
                            // step past its head only.
                            match self.measure_tabview(j, &thead, limit, depth + 1) {
                                Some(measure) => {
                                    j = measure.end;
                                }
                                None => {
                                    j = thead.head_end;
                                }
                            }
                        }
                        Some(WikidotBlockKind::Tab) => {
                            let Some(tab_span) =
                                self.find_tab_end(thead.head_end, limit, depth + 1)
                            else {
                                j = thead.head_end;
                                continue;
                            };
                            let Some(after) =
                                self.skip_structure_space(tab_span.closer_end, limit)
                            else {
                                self.record_reach(limit + 1);
                                return false;
                            };
                            if let Some(close) =
                                self.read_kind_closer(after, WikidotBlockKind::TabView)
                            {
                                self.record_reach(close.head_end);
                                return true;
                            }
                            j = thead.head_end;
                        }
                        _ => {
                            j = thead.head_end;
                        }
                    }
                }
                Token::LeftBlockEnd => {
                    let Some(close) = self.read_head(j, true) else {
                        j += 1;
                        continue;
                    };
                    match self.classify(&close).and_then(Self::kind_of) {
                        Some(WikidotBlockKind::TabView) => {
                            self.record_reach(close.head_end);
                            return false;
                        }
                        Some(WikidotBlockKind::Tab) => {
                            let Some(after) =
                                self.skip_structure_space(close.head_end, limit)
                            else {
                                self.record_reach(limit + 1);
                                return false;
                            };
                            if let Some(view_close) =
                                self.read_kind_closer(after, WikidotBlockKind::TabView)
                            {
                                self.record_reach(view_close.head_end);
                                return true;
                            }
                            j = close.head_end;
                        }
                        _ => {
                            j = close.head_end;
                        }
                    }
                }
                _ => j += 1,
            }
        }
        self.record_reach(limit + 1);
        false
    }

    fn record_reach(&self, reach: usize) {
        let current = self.memos.scan_reach.get();
        if reach > current {
            self.memos.scan_reach.set(reach);
        }
    }

    fn has_tab_closer_in(&self, start: usize, limit: usize) -> bool {
        let idx = self
            .index
            .tab_closers
            .partition_point(|&token| token < start);
        self.index
            .tab_closers
            .get(idx)
            .is_some_and(|&token| token < limit)
    }

    fn measure_tabview(
        &self,
        head_index: usize,
        head: &HeadRead,
        limit: usize,
        depth: usize,
    ) -> Option<Measure> {
        if depth > MAX_SCAN_DEPTH {
            self.record_reach(head.head_end);
            return None;
        }
        let nested_in_tab = self.memos.tab_body_scan_depth.get() > 0;
        let in_footnote = self.walk.footnote_body_depth > 0;
        let key = (head_index, nested_in_tab, in_footnote);
        if let Some(cached) = self.memos.tabview_measure_memo.borrow().get(&key) {
            let valid = if cached.reach <= cached.limit {
                limit >= cached.reach
            } else {
                limit == cached.limit
            };
            if valid {
                self.record_reach(cached.reach);
                return cached.result.clone();
            }
        }
        if self.memos.measure_guard.get() >= MAX_SCAN_DEPTH {
            self.memos
                .measure_guard_trips
                .set(self.memos.measure_guard_trips.get() + 1);
            self.record_reach(head.head_end);
            return None;
        }
        self.memos
            .measure_guard
            .set(self.memos.measure_guard.get() + 1);
        let prev_reach = self.memos.scan_reach.replace(head.head_end);
        let result = self.measure_tabview_inner(head_index, head, limit, 0);
        match &result {
            Some(measure) => self.record_reach(measure.end),
            None => self.record_reach(limit + 1),
        }
        let my_reach = self.memos.scan_reach.get();
        self.memos.scan_reach.set(prev_reach.max(my_reach));
        self.memos
            .measure_guard
            .set(self.memos.measure_guard.get() - 1);
        self.memos.tabview_measure_memo.borrow_mut().insert(
            key,
            CachedTabViewMeasure {
                limit,
                reach: my_reach,
                result: result.clone(),
            },
        );
        result
    }

    fn tab_head_failed_title(&self, head: &HeadRead) -> bool {
        let Some(name_token) = self.tokens.get(head.name_end) else {
            return false;
        };
        let Some(close_token) = self.tokens.get(head.head_end.wrapping_sub(1)) else {
            return false;
        };
        if !matches!(close_token.token, Token::RightBlock | Token::RightLink) {
            return false;
        }
        let (start, end) = (name_token.span_start(), close_token.span_start());
        let region = if start <= end {
            self.source.get(start..end).unwrap_or("")
        } else {
            return false;
        };
        let mut stripped = String::new();
        let mut rest = region;
        loop {
            match rest.find("[!--") {
                None => {
                    stripped.push_str(rest);
                    break;
                }
                Some(open) => {
                    stripped.push_str(&rest[..open]);
                    match rest[open + 4..].find("--]") {
                        Some(close) => {
                            rest = &rest[open + 4 + close + 3..];
                        }
                        None => return false,
                    }
                }
            }
        }
        stripped == " " || stripped == "\n"
    }

    /// T1: leading-space tab heads (`[[ tab]]`, T4) fail on live. The tree
    /// keeps them as failed content; the scan skips the head and its body
    /// without a pair. Unlike single-separator failures they do not count
    /// toward view formation (a view of only leading-space heads fails).
    fn tab_leading_space_head(&self, pos: usize) -> bool {
        if !matches!(
            self.tokens.get(pos).map(|token| token.token),
            Some(Token::LeftBlock)
        ) {
            return false;
        }
        let mut j = pos + 1;
        if !matches!(
            self.tokens.get(j).map(|token| token.token),
            Some(Token::Whitespace)
        ) {
            return false;
        }
        while matches!(
            self.tokens.get(j).map(|token| token.token),
            Some(Token::Whitespace)
        ) {
            j += 1;
        }
        let mut end = j;
        while let Some(token) = self.tokens.get(end) {
            match token.token {
                Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::RightBlock
                | Token::InputEnd => break,
                _ => end += 1,
            }
        }
        let text: String = self.tokens[j..end]
            .iter()
            .map(|token| token.slice)
            .collect();
        text.eq_ignore_ascii_case("tab")
    }

    fn tab_head_first_inner_block(&self, pos: usize, head: &HeadRead) -> Option<String> {
        let mut name_end = pos + 1;
        while name_end < head.head_end
            && !matches!(
                self.tokens[name_end].token,
                Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::RightBlock
                    | Token::RightLink
            )
        {
            name_end += 1;
        }
        let first_content = (name_end..head.head_end)
            .find(|&t| self.tokens[t].token != Token::Whitespace);
        let t = first_content?;
        if !matches!(
            self.tokens[t].token,
            Token::LeftBlock | Token::LeftBlockStar
        ) {
            return None;
        }
        Some(
            (t + 1..head.head_end)
                .take_while(|&k| {
                    !matches!(
                        self.tokens[k].token,
                        Token::Whitespace
                            | Token::RightBlock
                            | Token::RightLink
                            | Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::InputEnd
                    )
                })
                .map(|k| self.tokens[k].slice)
                .collect(),
        )
    }

    fn tab_head_footnote_first(&self, pos: usize, head: &HeadRead) -> bool {
        self.tab_head_first_inner_block(pos, head)
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("footnote")
                    || name.eq_ignore_ascii_case("footnoteblock")
            })
    }

    /// A tab head whose title starts with a footnoteblock block fails, but
    /// live keeps it as literal content of the enclosing view; the scanner
    /// mirrors that by skipping the head and accepting content lines after it.
    fn tab_head_footnoteblock_first(&self, pos: usize, head: &HeadRead) -> bool {
        self.tab_head_first_inner_block(pos, head)
            .is_some_and(|name| name.eq_ignore_ascii_case("footnoteblock"))
    }

    fn scan_failed_tab_body(
        &self,
        start: usize,
        limit: usize,
        depth: usize,
        measure: &mut Measure,
    ) -> Option<CloserTokenSpan> {
        if depth > MAX_SCAN_DEPTH {
            return None;
        }
        if !self.has_tab_closer_in(start, limit) {
            self.record_reach(limit + 1);
            return None;
        }
        let mut j = start;
        loop {
            if j >= limit {
                return None;
            }
            if let Some(zone_end) = self.zone_end(j) {
                j = zone_end.min(limit);
                continue;
            }
            match self.tokens[j].token {
                Token::LeftComment => {
                    j = self.skip_comment(j)?;
                }
                Token::LeftBlock | Token::LeftBlockStar => {
                    if let Some(inner) = self.read_kind_head(j, WikidotBlockKind::Tab) {
                        if self.tab_head_failed_title(&inner)
                            || self.tab_head_footnote_first(j, &inner)
                        {
                            let inner_span = self.scan_failed_tab_body(
                                inner.head_end,
                                limit,
                                depth + 1,
                                measure,
                            )?;
                            j = inner_span.closer_end;
                        } else {
                            let inner_span =
                                self.find_tab_end(inner.head_end, limit, depth + 1)?;
                            measure.children.push((inner.head_end, inner_span.closer));
                            let head_byte = self.head_byte(j);
                            measure.pairs.push(WikidotBlockPair {
                                kind: WikidotBlockKind::Tab,
                                scored: false,
                                head: j,
                                head_end: inner.head_end,
                                head_byte,
                                closer: inner_span.closer,
                                closer_end: inner_span.closer_end,
                                closer_byte: 0,
                                body_start_byte: 0,
                                flat: false,
                                exhibited: false,
                            });
                            j = inner_span.closer_end;
                        }
                    } else if self.tab_leading_space_head(j) {
                        let inner_span =
                            self.scan_failed_tab_body(j + 1, limit, depth + 1, measure)?;
                        j = inner_span.closer_end;
                    } else {
                        j = self.skip_construct_in_body(j, limit, depth)?;
                    }
                }
                Token::LeftBlockEnd => {
                    if let Some(close) = self.read_head(j, true) {
                        match self.classify(&close).and_then(Self::kind_of) {
                            Some(WikidotBlockKind::Tab) => {
                                return Some(CloserTokenSpan {
                                    closer: j,
                                    closer_end: close.head_end,
                                });
                            }
                            Some(WikidotBlockKind::TabView) => return None,
                            _ => j = close.head_end,
                        }
                    } else {
                        j += 1;
                    }
                }
                _ => j += 1,
            }
        }
    }

    fn measure_tabview_inner(
        &self,
        head_index: usize,
        head: &HeadRead,
        limit: usize,
        depth: usize,
    ) -> Option<Measure> {
        if depth > MAX_SCAN_DEPTH {
            return None;
        }
        // Measured inside a tab body: leftmost-opener precedence applies.
        // Live pairs a nested view's attached closer only when a further
        // outer tab section follows it before the next view opener; when
        // the closer ends the page's outer section (or is the enclosing
        // view's own closer), the enclosing view keeps it and the nested
        // view stays literal (saved-page probes muse-probe-tvp-o3-c/h/q and
        // muse-probe-tfp-w1..w14).
        let nested_in_tab = self.memos.tab_body_scan_depth.get() > 0;

        let mut measure = Measure {
            end: 0,
            pairs: Vec::new(),
            children: Vec::new(),
            inter_tab_spans: Vec::new(),
            degraded: false,
        };
        let head_depth = self.line_quote_depth(head_index);
        let mut tabs = 0_usize;
        let mut degraded_content = false;
        // Live starts a tabview body with a tab head: a body whose first
        // significant construct is prose or a stray closer fails the view even
        // when a later attached closer would pair. Probe-frozen in
        // co-parse/work/b19-predictions2.json (q2/q6).
        let mut first_construct = false;
        // Live pairs a view closer only when only structure space separates it
        // from the body's last tab closer; a closer after prose stays literal
        // and the view keeps scanning for a later attached closer
        // (tabview/tab-stray-fails).
        let mut last_tab_close = false;
        let mut pos = head.head_end;
        loop {
            loop {
                pos = if head_depth > 0 {
                    self.skip_tabview_structure_space(pos, limit)?
                } else {
                    self.skip_tabview_close_space(pos, limit)?
                };
                let after_iftags = self.skip_tabview_iftags(pos, limit);
                if after_iftags == pos {
                    break;
                }
                pos = after_iftags;
            }
            if let Some(close) = self.read_kind_closer(pos, WikidotBlockKind::TabView) {
                if self.quote_depth_outside(pos, head_depth) {
                    return None;
                }
                if !self.bare_tabview_closer(&close) {
                    pos = close.head_end;
                    continue;
                }
                if !last_tab_close {
                    pos = close.head_end;
                    continue;
                }
                if nested_in_tab
                    && !self.tabview_outer_section_follows(close.head_end, limit, depth)
                {
                    return None;
                }
                if !first_construct || (tabs == 0 && !degraded_content) {
                    return None;
                }
                let head_byte = self.head_byte(head_index);
                measure.pairs.push(WikidotBlockPair {
                    kind: WikidotBlockKind::TabView,
                    scored: false,
                    head: head_index,
                    head_end: head.head_end,
                    head_byte,
                    closer: pos,
                    closer_end: close.head_end,
                    flat: false,
                    exhibited: false,
                    closer_byte: 0,
                    body_start_byte: 0,
                });
                measure.end = close.head_end;
                return Some(measure);
            }
            let tab_head = self.read_kind_head(pos, WikidotBlockKind::Tab);
            let indented_plain_tab = self.line_head_space_indented(pos)
                && tab_head.as_ref().is_some_and(|head| {
                    !self.tab_head_failed_title(head)
                        && !self.tab_head_footnote_first(pos, head)
                        && !self.tab_head_footnoteblock_first(pos, head)
                });
            if (self.line_head_indented(pos) && !indented_plain_tab)
                || self.quote_depth_outside(pos, head_depth)
            {
                return None;
            }
            let tab_head = match tab_head {
                Some(tab_head) => tab_head,
                None => {
                    if self.tab_leading_space_head(pos) {
                        let tab_span = self.scan_failed_tab_body(
                            pos + 1,
                            limit,
                            depth,
                            &mut measure,
                        )?;
                        if self.quote_depth_outside(tab_span.closer, head_depth) {
                            return None;
                        }
                        measure.children.push((pos + 1, tab_span.closer));
                        first_construct = true;
                        pos = tab_span.closer_end;
                        last_tab_close = true;
                        continue;
                    }
                    if let Some(stray) = self.read_kind_closer(pos, WikidotBlockKind::Tab)
                    {
                        if !first_construct {
                            return None;
                        }
                        pos = stray.head_end;
                        last_tab_close = true;
                        continue;
                    }
                    if !first_construct {
                        return None;
                    }
                    let next = self.skip_tabview_content(pos, limit)?;
                    measure.inter_tab_spans.push((pos, next));
                    pos = next;
                    last_tab_close = false;
                    continue;
                }
            };
            first_construct = true;
            if self.tab_head_footnoteblock_first(pos, &tab_head) {
                degraded_content = true;
                pos = tab_head.head_end;
                last_tab_close = false;
                continue;
            }
            tabs += 1;
            let failed = self.tab_head_failed_title(&tab_head);
            if self.tab_head_footnote_first(pos, &tab_head) {
                return None;
            }
            let tab_span = if failed {
                self.scan_failed_tab_body(tab_head.head_end, limit, depth, &mut measure)?
            } else {
                self.find_tab_end(tab_head.head_end, limit, depth)?
            };
            if self.quote_depth_outside(tab_span.closer, head_depth) {
                return None;
            }
            measure.children.push((tab_head.head_end, tab_span.closer));
            if !failed {
                let head_byte = self.head_byte(pos);
                measure.pairs.push(WikidotBlockPair {
                    kind: WikidotBlockKind::Tab,
                    scored: false,
                    head: pos,
                    head_end: tab_head.head_end,
                    head_byte,
                    closer: tab_span.closer,
                    closer_end: tab_span.closer_end,
                    closer_byte: 0,
                    body_start_byte: 0,
                    flat: false,
                    exhibited: false,
                });
            }
            pos = tab_span.closer_end;
            last_tab_close = true;
        }
    }

    fn skip_tabview_content(&self, pos: usize, limit: usize) -> Option<usize> {
        if let Some(zone_end) = self.zone_end(pos) {
            return Some(zone_end.min(limit));
        }
        match self.tokens[pos].token {
            Token::LeftComment => self.skip_comment(pos),
            Token::LeftBlock | Token::LeftBlockStar => {
                if let Some(candidate) = self
                    .index
                    .code_candidates
                    .get(&self.tokens[pos].span_start())
                    && self.raw_name_is(pos, "code")
                {
                    return Some(self.token_at_or_after(candidate.owner_end));
                }
                if let Some(segment) = self.segment_at(pos) {
                    return Some(segment.end);
                }
                let Some(head) = self.read_head(pos, false) else {
                    return Some(pos + 1);
                };
                Some(head.head_end)
            }
            _ => Some(pos + 1),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn find_exhibited_div_terminator<'t>(
    tokens: &[ExtractedToken<'t>],
    modified: &[Event],
    insert_at: usize,
    cx_token: Option<usize>,
    m2_path: bool,
    outer_closers: &std::collections::HashSet<usize>,
    inner_div_heads: &std::collections::HashSet<usize>,
    inner_div_closers: &std::collections::HashSet<usize>,
) -> Option<(Option<usize>, usize, usize)> {
    for (index, event) in modified.iter().enumerate().skip(insert_at + 1) {
        if !event.is_close {
            if m2_path
                && event.kind == WikidotBlockKind::Div
                && inner_div_heads.contains(&event.head)
            {
                continue;
            }
            return Some((None, index, tokens[event.head_end - 1].span_end()));
        }
        if event.kind == WikidotBlockKind::Div {
            if cx_token.is_none()
                && (outer_closers.contains(&event.closer)
                    || (m2_path && inner_div_closers.contains(&event.closer)))
            {
                continue;
            }
            return Some((Some(index), index, tokens[event.closer_end - 1].span_end()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::SyntaxTree;
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    const FINDINGS_TEXT: &str = include_str!("block_pairs_findings.txt");

    fn wikidot_settings() -> WikitextSettings {
        WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
    }

    #[test]
    fn block_pairs_wired_into_parser() {
        let settings = wikidot_settings();
        let info = PageInfo::dummy();
        for source in [
            "[[div]]\nA\n[[/div]]",
            "[[collapsible]]\nA\n[[/div]]\nB\n[[/collapsible]]",
            "[[div]]\nA\n[[collapsible]]\nB\n[[/div]]\nC\n[[/collapsible]]\nD",
        ] {
            let tokenization = crate::tokenize(source);
            let parser = Parser::new(&tokenization, &info, &settings);
            let via_cache = parser.wikidot_block_pairs_for_test();
            let direct =
                compute_wikidot_block_pairs(tokenization.tokens(), source, &info);
            assert_eq!(format!("{via_cache:?}"), format!("{direct:?}"), "{source}");
        }
        let native = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[div]]\nA\n[[/div]]");
        let parser = Parser::new(&tokenization, &info, &native);
        assert!(parser.wikidot_block_pairs_for_test().is_empty());
    }

    #[test]
    fn iftags_pairing_elisions_follow_tag_conditions() {
        let info = PageInfo {
            tags: vec![Cow::Borrowed("fruit")],
            ..PageInfo::dummy()
        };

        for (source, body_elided) in [
            (
                "[[iframe http://example.com/[[iftags]]hidden[[/iftags]]path]]",
                true,
            ),
            (
                "[[iframe http://example.com/[[iftags +FRUIT]]hidden[[/iftags]]path]]",
                false,
            ),
            (
                "[[iframe http://example.com/[[iftags +missing]]hidden[[/iftags]]path]]",
                true,
            ),
            (
                "[[iframe http://example.com/[[iftags\n]]hidden[[/iftags]]path]]",
                true,
            ),
        ] {
            let hidden = source.find("hidden").expect("hidden sentinel");
            let tokenization = crate::tokenize(source);
            let pairs = compute_wikidot_block_pairs(tokenization.tokens(), source, &info);
            assert_eq!(
                pairs
                    .iftags_elisions()
                    .iter()
                    .any(|range| range.contains(&hidden)),
                body_elided,
                "{source}",
            );
        }
    }

    fn gen_ends(events: &[bool], start: usize) -> Vec<usize> {
        fn body(events: &[bool], mut p: usize, out: &mut Vec<usize>) {
            loop {
                if p >= events.len() {
                    return;
                }
                if !events[p] {
                    out.push(p);
                }
                if events[p] {
                    for end in gen_ends(events, p + 1) {
                        body(events, end + 1, out);
                        if out.len() > 4096 {
                            return;
                        }
                    }
                }
                p += 1;
            }
        }
        let mut out = Vec::new();
        body(events, start, &mut out);
        out
    }

    fn naive_pair_nest(events: &[bool]) -> BTreeSet<(usize, usize)> {
        let mut state = vec![0_u8; events.len()];
        let mut pairs = BTreeSet::new();
        while let Some(head) = (0..events.len()).find(|&k| state[k] == 0 && events[k]) {
            let available: Vec<usize> =
                (0..events.len()).filter(|&k| state[k] == 0).collect();
            let position = available.iter().position(|&k| k == head).unwrap();
            let sub: Vec<bool> = available.iter().map(|&k| events[k]).collect();
            let ends = gen_ends(&sub, position + 1);
            match ends.first() {
                Some(&first) => {
                    let closer = available[first];
                    pairs.insert((head, closer));
                    state[head] = 2;
                    state[closer] = 2;
                }
                None => state[head] = 1,
            }
        }
        pairs
    }

    fn production_pair_nest(events: &[bool]) -> BTreeSet<(usize, usize)> {
        let evs: Vec<Event> = events
            .iter()
            .enumerate()
            .map(|(index, is_head)| Event {
                kind: WikidotBlockKind::Div,
                scored: false,
                head: index,
                head_end: index,
                closer: index,
                closer_end: index,
                is_close: !is_head,
                exhibited: false,
                body_start_byte: 0,
            })
            .collect();
        let refs: Vec<&Event> = evs.iter().collect();
        pair_nest(&refs)
            .into_iter()
            .map(|(h, c)| (evs[h].head, evs[c].closer))
            .collect()
    }

    #[test]
    fn pair_nest_matches_recursive_lazy_matcher() {
        for len in 0..=11_usize {
            for bits in 0..(1_u32 << len) {
                let events: Vec<bool> = (0..len).map(|k| bits & (1 << k) != 0).collect();
                assert_eq!(
                    production_pair_nest(&events),
                    naive_pair_nest(&events),
                    "{events:?}"
                );
            }
        }
        let mut seed = 0x2545_u64;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u32
        };
        for _ in 0..3000 {
            let len = (next() % 15) as usize;
            let events: Vec<bool> = (0..len).map(|_| next() % 2 == 0).collect();
            assert_eq!(
                production_pair_nest(&events),
                naive_pair_nest(&events),
                "{events:?}"
            );
        }
    }

    #[test]
    fn block_pairs_hostile_scanning_stays_bounded() {
        let info = PageInfo::dummy();
        let cases: Vec<(String, String)> = vec![
            ("unclosed-div-20000".into(), "[[div]]\n".repeat(20000)),
            (
                "alternating-div-10000".into(),
                "[[div]]\n[[/div]]\n".repeat(10000),
            ),
            (
                "nested-div-2000".into(),
                "[[div]]\n".repeat(2000) + &"[[/div]]\n".repeat(2000),
            ),
            (
                "unclosed-collapsible-20000".into(),
                "[[collapsible]]\n".repeat(20000),
            ),
            (
                "crossed-div-collapsible-5000".into(),
                "[[div]]\n[[collapsible]]\n[[/div]]\n[[/collapsible]]\n".repeat(5000),
            ),
        ];
        for (name, source) in &cases {
            crate::reset_work();
            crate::work::observe_input(source.len());
            let tokenization = crate::tokenize(source);
            let pairs = compute_wikidot_block_pairs(tokenization.tokens(), source, &info);
            assert!(
                crate::work::work_within_linear_bound(256, 4096),
                "hostile {name}: work {} exceeded linear bound for {} input bytes",
                crate::work::work_units(),
                crate::work::input_bytes(),
            );
            assert!(pairs.pairs().len() <= source.len());
        }
    }

    struct Case {
        id: String,
        source: String,
    }

    fn collect_corpus_cases(
        root: &std::path::Path,
        manifest: &std::path::Path,
        cases: &mut Vec<Case>,
    ) {
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.file_name().is_some_and(|name| name == "input.ftml")
                    && let Ok(source) = std::fs::read_to_string(&path)
                {
                    let relative = path.strip_prefix(manifest).unwrap_or(&path).display();
                    cases.push(Case {
                        id: format!("corpus-{relative}"),
                        source,
                    });
                }
            }
        }
    }

    fn load_battery_cases(text: &str, label: &str, cases: &mut Vec<Case>) {
        for line in text.lines() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if value["layout"]
                .as_str()
                .is_some_and(|layout| layout != "wikidot")
            {
                continue;
            }
            if let (Some(id), Some(source)) =
                (value["case_id"].as_str(), value["source"].as_str())
            {
                cases.push(Case {
                    id: format!("{label}-{id}"),
                    source: source.to_string(),
                });
            }
        }
    }

    fn load_cases() -> Vec<Case> {
        let mut cases = Vec::new();
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.join("test");
        collect_corpus_cases(&root, &manifest, &mut cases);
        for line in include_str!("block_pairs_cases.jsonl").lines() {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            cases.push(Case {
                id: value["case_id"].as_str().unwrap().to_string(),
                source: value["source"].as_str().unwrap().to_string(),
            });
        }
        let battery_files: &[(&str, &str)] = &[
            ("disc3-crossed/cases.jsonl", "crossed"),
            ("disc3-crossed/cases2.jsonl", "crossed2"),
            ("disc3-crossed/controls.jsonl", "crossed-controls"),
            ("disc3-whitespace/all-cases.jsonl", "whitespace"),
            ("disc3-corpus-replay/cases-input.jsonl", "replay"),
        ];
        for (file, label) in battery_files {
            let path = format!("/home/roku/.local/state/wikijump/muse-bhl/{file}");
            let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
                eprintln!("battery set {path} absent, skipped");
                String::new()
            });
            load_battery_cases(&text, label, &mut cases);
        }
        cases
    }

    fn bump_tree_counts(
        counts: &mut BTreeMap<WikidotBlockKind, usize>,
        kind: WikidotBlockKind,
        by: usize,
    ) {
        *counts.entry(kind).or_insert(0) += by;
    }

    fn walk_tree_counts(
        value: &serde_json::Value,
        counts: &mut BTreeMap<WikidotBlockKind, usize>,
    ) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(element) = map.get("element").and_then(|e| e.as_str()) {
                    match element {
                        "container" => {
                            if let Some(kind) =
                                map.get("data").and_then(|d| d.get("type"))
                            {
                                if let Some(name) = kind.as_str() {
                                    match name {
                                        "div" => bump_tree_counts(
                                            counts,
                                            WikidotBlockKind::Div,
                                            1,
                                        ),
                                        "note" => bump_tree_counts(
                                            counts,
                                            WikidotBlockKind::Note,
                                            1,
                                        ),
                                        _ => {}
                                    }
                                } else if let Some(align) =
                                    kind.get("align").and_then(|a| a.as_str())
                                {
                                    match align {
                                        "center" => bump_tree_counts(
                                            counts,
                                            WikidotBlockKind::AlignCenter,
                                            1,
                                        ),
                                        "right" => bump_tree_counts(
                                            counts,
                                            WikidotBlockKind::AlignRight,
                                            1,
                                        ),
                                        "left" => bump_tree_counts(
                                            counts,
                                            WikidotBlockKind::AlignLeft,
                                            1,
                                        ),
                                        "justify" => bump_tree_counts(
                                            counts,
                                            WikidotBlockKind::AlignJustify,
                                            1,
                                        ),
                                        _ => {}
                                    }
                                }
                            }
                        }
                        "collapsible" => {
                            bump_tree_counts(counts, WikidotBlockKind::Collapsible, 1)
                        }
                        "tab-view" => {
                            bump_tree_counts(counts, WikidotBlockKind::TabView, 1);
                            if let Some(items) =
                                map.get("data").and_then(|d| d.as_array())
                            {
                                let tabs = items
                                    .iter()
                                    .filter(|item| item.get("label").is_some())
                                    .count();
                                bump_tree_counts(counts, WikidotBlockKind::Tab, tabs);
                            }
                        }
                        "table"
                            if map
                                .get("data")
                                .and_then(|d| d.get("type"))
                                .and_then(|t| t.as_str())
                                == Some("advanced") =>
                        {
                            bump_tree_counts(counts, WikidotBlockKind::Table, 1);
                            if let Some(rows) = map
                                .get("data")
                                .and_then(|d| d.get("rows"))
                                .and_then(|r| r.as_array())
                            {
                                bump_tree_counts(
                                    counts,
                                    WikidotBlockKind::Row,
                                    rows.len(),
                                );
                                for row in rows {
                                    if let Some(cells) =
                                        row.get("cells").and_then(|c| c.as_array())
                                    {
                                        bump_tree_counts(
                                            counts,
                                            WikidotBlockKind::Cell,
                                            cells.len(),
                                        );
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                for value in map.values() {
                    walk_tree_counts(value, counts);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    walk_tree_counts(item, counts);
                }
            }
            _ => {}
        }
    }

    fn tree_counts(tree: &SyntaxTree<'_>) -> BTreeMap<WikidotBlockKind, usize> {
        let value = serde_json::to_value(tree).unwrap();
        let mut counts = BTreeMap::new();
        walk_tree_counts(&value, &mut counts);
        counts
    }

    #[test]
    fn block_pairs_differential() {
        std::thread::Builder::new()
            .name("block-pairs-differential".to_owned())
            .stack_size(crate::parsing::DEEP_PARSE_STACK_BYTES)
            .spawn(block_pairs_differential_body)
            .expect("unable to start differential worker")
            .join()
            .expect("differential worker panicked");
    }

    #[test]
    fn block_pairs_single_line_surplus_and_promoted_junk() {
        let info = PageInfo::dummy();
        let pair_bytes = |source: &str, kind: WikidotBlockKind| {
            let tokenization = crate::tokenize(source);
            let tokens = tokenization.tokens();
            let pairs = compute_wikidot_block_pairs(
                tokens,
                tokenization.full_text().inner(),
                &info,
            );
            pairs
                .pairs()
                .iter()
                .filter(|pair| pair.kind == kind)
                .map(|pair| {
                    (
                        tokens[pair.head].span_start(),
                        tokens[pair.closer_end - 1].span_end(),
                    )
                })
                .collect::<BTreeSet<_>>()
        };

        let surplus = include_str!(
            "../../../test/div/single-line-div-surplus-forms-empty/input.ftml"
        );
        assert_eq!(
            pair_bytes(surplus, WikidotBlockKind::Div),
            BTreeSet::from([(0, 62), (18, 53)])
        );

        for source in [
            include_str!(
                "../../../test/div/exhibited-opener-promotion-no-closer/input.ftml"
            ),
            include_str!(
                "../../../test/div/exhibited-opener-promotion-mid-pair/input.ftml"
            ),
        ] {
            assert!(
                pair_bytes(source, WikidotBlockKind::Collapsible).is_empty(),
                "a promoted div head consumes its collapsible terminator as junk"
            );
        }
    }

    struct DifferentialOutput {
        violations: Vec<String>,
        findings: Vec<String>,
        inexact: Vec<String>,
        total_pairs: usize,
    }

    fn push_differential_detail(
        findings_set: &std::collections::HashSet<(String, String)>,
        case_id: &str,
        detail: &str,
        findings: &mut Vec<String>,
        violations: &mut Vec<String>,
    ) {
        if findings_set.contains(&(case_id.to_string(), detail.to_string())) {
            findings.push(format!("{case_id}: {detail}"));
        } else {
            violations.push(format!("{case_id}: {detail}"));
        }
    }

    fn print_differential_entries(
        inexact: &[String],
        findings: &[String],
        violations: &[String],
    ) {
        for entry in inexact {
            println!("inexact: {entry}");
        }
        for entry in findings {
            println!("finding: {entry}");
        }
        for entry in violations {
            println!("violation: {entry}");
        }
    }

    fn run_differential_chunk(
        cases: &[Case],
        findings_set: &std::collections::HashSet<(String, String)>,
        settings: &WikitextSettings,
        info: &PageInfo,
    ) -> DifferentialOutput {
        let mut violations: Vec<String> = Vec::new();
        let mut findings: Vec<String> = Vec::new();
        let mut inexact: Vec<String> = Vec::new();
        let mut total_pairs = 0_usize;
        for case in cases {
            let resolved_source =
                match crate::parsing::wikidot_iftags::resolve_wikidot_iftags(
                    &case.source,
                    info,
                    settings.enable_html_blocks,
                ) {
                    crate::parsing::wikidot_iftags::WikidotIftagsResolution::Rewritten(
                        rewritten,
                    ) => Some(rewritten),
                    _ => None,
                };
            let active_source = resolved_source.as_deref().unwrap_or(&case.source);
            let tokenization = crate::tokenize(active_source);
            let repaired = crate::parsing::repaired_tokenization_for_test(
                &tokenization,
                info,
                settings,
            );
            let effective = repaired.as_ref().unwrap_or(&tokenization);
            let tokens = effective.tokens();
            let scan =
                compute_wikidot_block_pairs(tokens, effective.full_text().inner(), info);
            recorder_enable();
            let outcome = crate::parsing::parse_for_test(effective, info, settings);
            let recorded = recorder_take();
            let (tree, _errors) = outcome.into();
            let counts = tree_counts(&tree);

            let mut descent: BTreeMap<WikidotBlockKind, BTreeSet<(usize, usize)>> =
                BTreeMap::new();
            let mut seen: std::collections::HashSet<(BlockKind, usize, usize)> =
                std::collections::HashSet::new();
            for (block_kind, start, end) in recorded {
                if !seen.insert((block_kind, start, end)) {
                    continue;
                }
                if let Some(kind) = Scanner::kind_of(block_kind) {
                    descent.entry(kind).or_default().insert((start, end));
                }
            }
            let scan_bytes: Vec<(WikidotBlockKind, usize, usize, bool)> = scan
                .pairs()
                .iter()
                .map(|pair| {
                    (
                        pair.kind,
                        tokens[pair.head].span_start(),
                        tokens[pair.closer_end - 1].span_end(),
                        pair.flat,
                    )
                })
                .collect();
            total_pairs += scan_bytes.len();

            const KINDS: [WikidotBlockKind; 12] = [
                WikidotBlockKind::Div,
                WikidotBlockKind::Collapsible,
                WikidotBlockKind::Note,
                WikidotBlockKind::AlignCenter,
                WikidotBlockKind::AlignRight,
                WikidotBlockKind::AlignLeft,
                WikidotBlockKind::AlignJustify,
                WikidotBlockKind::TabView,
                WikidotBlockKind::Tab,
                WikidotBlockKind::Table,
                WikidotBlockKind::Row,
                WikidotBlockKind::Cell,
            ];
            for kind in KINDS {
                let rec = descent.get(&kind).cloned().unwrap_or_default();
                let tree_count = counts.get(&kind).copied().unwrap_or(0);
                let scan_of_kind: Vec<(usize, usize, bool)> = scan_bytes
                    .iter()
                    .filter(|(k, _, _, _)| *k == kind)
                    .map(|(_, s, e, f)| (*s, *e, *f))
                    .collect();
                if matches!(
                    kind,
                    WikidotBlockKind::Row
                        | WikidotBlockKind::Cell
                        | WikidotBlockKind::Tab
                ) && rec.len() != tree_count
                {
                    let parent = match kind {
                        WikidotBlockKind::Tab => WikidotBlockKind::TabView,
                        _ => WikidotBlockKind::Table,
                    };
                    let parents: Vec<(usize, usize)> = scan_bytes
                        .iter()
                        .filter(|(k, _, _, _)| *k == parent)
                        .map(|(_, s, e, _)| (*s, *e))
                        .collect();
                    let contained = scan_of_kind.iter().all(|(s, e, _)| {
                        parents.iter().any(|(ps, pe)| ps <= s && e <= pe)
                    });
                    if scan_of_kind.len() != tree_count || !contained {
                        let detail = format!(
                            "structural {:?} scan={} tree={} contained={}",
                            kind,
                            scan_of_kind.len(),
                            tree_count,
                            contained
                        );
                        push_differential_detail(
                            findings_set,
                            &case.id,
                            &detail,
                            &mut findings,
                            &mut violations,
                        );
                    }
                    continue;
                }
                if rec.len() != tree_count {
                    inexact.push(format!(
                        "{}: {:?} recorder={} tree={}",
                        case.id,
                        kind,
                        rec.len(),
                        tree_count
                    ));
                    continue;
                }
                let ends_match = |a: usize, b: usize| -> bool {
                    if a == b {
                        return true;
                    }
                    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                    if hi - lo > 2 || lo >= case.source.len().min(hi) {
                        return false;
                    }
                    let between = &case.source[lo..hi];
                    between.contains('\n')
                        && between
                            .bytes()
                            .all(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
                };
                let scan_set: BTreeSet<(usize, usize)> =
                    scan_of_kind.iter().map(|(s, e, _)| (*s, *e)).collect();
                for (s, e, flat) in &scan_of_kind {
                    if !flat
                        && !rec.iter().any(|&(rs, re)| rs == *s && ends_match(*e, re))
                    {
                        let detail = format!("{kind:?}@{s}..{e} scan-only");
                        push_differential_detail(
                            findings_set,
                            &case.id,
                            &detail,
                            &mut findings,
                            &mut violations,
                        );
                    }
                }
                for (s, e) in &rec {
                    if scan_set
                        .iter()
                        .any(|&(ss, se)| ss == *s && ends_match(se, *e))
                    {
                        continue;
                    }
                    let covered = scan_bytes
                        .iter()
                        .any(|(_, fs, fe, flat)| *flat && fs < s && e <= fe);
                    if !covered {
                        let detail = format!("{kind:?}@{s}..{e} descent-only");
                        push_differential_detail(
                            findings_set,
                            &case.id,
                            &detail,
                            &mut findings,
                            &mut violations,
                        );
                    }
                }
            }
        }
        DifferentialOutput {
            violations,
            findings,
            inexact,
            total_pairs,
        }
    }

    fn block_pairs_differential_body() {
        let findings_set: std::collections::HashSet<(String, String)> = FINDINGS_TEXT
            .lines()
            .filter(|line| !line.is_empty())
            .filter_map(|line| line.split_once('\t'))
            .map(|(case, detail)| (case.to_string(), detail.to_string()))
            .collect();
        let settings = wikidot_settings();
        let info = PageInfo::dummy();
        let cases = load_cases();

        let worker_count = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .min(cases.len());
        const GRAB_SIZE: usize = 16;
        let chunk_count = cases.len().div_ceil(GRAB_SIZE);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let parts: Vec<DifferentialOutput> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..worker_count)
                .map(|_| {
                    std::thread::Builder::new()
                        .name("block-pairs-differential-worker".to_owned())
                        .stack_size(crate::parsing::DEEP_PARSE_STACK_BYTES)
                        .spawn_scoped(scope, || {
                            let mut local = DifferentialOutput {
                                violations: Vec::new(),
                                findings: Vec::new(),
                                inexact: Vec::new(),
                                total_pairs: 0,
                            };
                            loop {
                                let index = next
                                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if index >= chunk_count {
                                    break;
                                }
                                let start = index * GRAB_SIZE;
                                let end = (start + GRAB_SIZE).min(cases.len());
                                let chunk = &cases[start..end];
                                let output = run_differential_chunk(
                                    chunk,
                                    &findings_set,
                                    &settings,
                                    &info,
                                );
                                local.violations.extend(output.violations);
                                local.findings.extend(output.findings);
                                local.inexact.extend(output.inexact);
                                local.total_pairs += output.total_pairs;
                            }
                            local
                        })
                        .expect("unable to start differential worker")
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("differential worker panicked"))
                .collect()
        });

        let mut violations: Vec<String> = Vec::new();
        let mut findings: Vec<String> = Vec::new();
        let mut inexact: Vec<String> = Vec::new();
        let mut total_pairs = 0_usize;
        for part in parts {
            violations.extend(part.violations);
            findings.extend(part.findings);
            inexact.extend(part.inexact);
            total_pairs += part.total_pairs;
        }
        println!(
            "differential: {} cases, {} scan pairs, {} inexact entries, {} findings",
            cases.len(),
            total_pairs,
            inexact.len(),
            findings.len()
        );
        print_differential_entries(&inexact, &findings, &violations);
        assert!(
            violations.is_empty(),
            "{} differential violations (see output above)",
            violations.len()
        );
    }

    #[test]
    fn table_opener_run_stops_at_non_plain_inner_opener() {
        let info = PageInfo::dummy();
        let table_pairs = |source: &str| {
            let tokenization = crate::tokenize(source);
            let tokens = tokenization.tokens();
            let pairs = compute_wikidot_block_pairs(
                tokens,
                tokenization.full_text().inner(),
                &info,
            );
            pairs
                .pairs()
                .iter()
                .filter(|pair| pair.kind == WikidotBlockKind::Table)
                .map(|pair| {
                    (
                        tokens[pair.head].span_start(),
                        tokens[pair.closer_end - 1].span_end(),
                    )
                })
                .collect::<Vec<_>>()
        };

        // REFCORR358 (cc05): bare `[[table]]` stays literal and allows the inner
        // attributed or whitespace-headed table to pair.
        let attributed = "[[table]] [[table class=\"i\"]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]";
        assert_eq!(
            table_pairs(attributed),
            vec![("[[table]] ".len(), attributed.len() - "[[/table]]".len())]
        );
        let spaced =
            "[[table]][[table ]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]";
        assert_eq!(
            table_pairs(spaced),
            vec![("[[table]]".len(), spaced.len() - "[[/table]]".len())]
        );

        let plain =
            "[[table]] [[table]][[row]][[cell]]A[[/cell]][[/row]][[/table]][[/table]]";
        assert_eq!(
            table_pairs(plain),
            vec![("[[table]] ".len(), plain.len() - "[[/table]]".len(),)]
        );
    }

    #[test]
    fn align_pair_across_quote_runs_marks_flat_for_tight_quote_prefix() {
        let info = PageInfo::dummy();
        let align_flat = |source: &str| {
            let tokenization = crate::tokenize(source);
            let pairs = compute_wikidot_block_pairs(
                tokenization.tokens(),
                tokenization.full_text().inner(),
                &info,
            );
            pairs
                .pairs()
                .iter()
                .filter(|pair| {
                    matches!(
                        pair.kind,
                        WikidotBlockKind::AlignCenter
                            | WikidotBlockKind::AlignRight
                            | WikidotBlockKind::AlignLeft
                            | WikidotBlockKind::AlignJustify
                    )
                })
                .map(|pair| (pair.kind, pair.flat))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            align_flat("> [[=]]\n> first\n\n> [[/=]]\nafter"),
            vec![(WikidotBlockKind::AlignCenter, true)],
        );
        assert_eq!(
            align_flat("> [[<]]\n> first\n\n> [[/<]]\nafter"),
            vec![(WikidotBlockKind::AlignLeft, true)],
        );
        assert_eq!(
            align_flat(">> [[=]]\n>> first\n\n>> [[/=]]\nafter"),
            vec![(WikidotBlockKind::AlignCenter, true)],
        );
        assert_eq!(
            align_flat("> [[=]]\n> first\n> [[/=]]\nafter"),
            vec![(WikidotBlockKind::AlignCenter, false)],
        );
        assert_eq!(
            align_flat("> > [[=]]\n> > first\n\n> > [[/=]]\nafter"),
            vec![(WikidotBlockKind::AlignCenter, false)],
        );
        assert_eq!(
            align_flat(">  [[=]]\n> first\n\n>  [[/=]]\nafter"),
            vec![(WikidotBlockKind::AlignCenter, false)],
        );
    }

    fn structural_block_pairs(pairs: &WikidotBlockPairs) -> Vec<&WikidotBlockPair> {
        pairs
            .pairs()
            .iter()
            .filter(|pair| {
                matches!(
                    pair.kind,
                    WikidotBlockKind::Table
                        | WikidotBlockKind::Row
                        | WikidotBlockKind::Cell
                )
            })
            .collect()
    }

    #[test]
    fn block_pairs_stray_row_opener_gap_emits_no_structural_pairs() {
        let info = PageInfo::dummy();
        let source =
            include_str!("../../../test/table/doubled-row-opener-middle/input.ftml");
        let tokenization = crate::tokenize(source);
        let pairs = compute_wikidot_block_pairs(tokenization.tokens(), source, &info);
        let structural = structural_block_pairs(&pairs);
        assert!(structural.is_empty(), "{structural:?}");

        let table_source = "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]";
        let tokenization = crate::tokenize(table_source);
        let table_pairs =
            compute_wikidot_block_pairs(tokenization.tokens(), table_source, &info);
        assert!(!structural_block_pairs(&table_pairs).is_empty());
    }

    #[test]
    fn block_pairs_footnote_opaque_closer_skips_to_outer_cell() {
        let info = PageInfo::dummy();
        let source = include_str!(
            "../../../test/footnote/cell-span-bullets-and-closing-star/input.ftml"
        );
        let tokenization = crate::tokenize(source);
        let tokens = tokenization.tokens();
        let pairs = compute_wikidot_block_pairs(tokens, source, &info);
        let cells: Vec<(usize, usize)> = pairs
            .pairs()
            .iter()
            .filter(|pair| pair.kind == WikidotBlockKind::Cell)
            .map(|pair| {
                (
                    tokens[pair.head].span_start(),
                    tokens[pair.closer_end - 1].span_end(),
                )
            })
            .collect();
        assert!(cells.contains(&(32, 180)), "{cells:?}");
        assert!(!cells.contains(&(32, 118)), "{cells:?}");
    }

    #[test]
    fn block_pairs_table_opaque_ranges_skip_literal_and_comment_closers() {
        let info = PageInfo::dummy();
        for source in [
            "[[code]]x[[/code]]\n[[table]][[row]][[cell]][[code]][[/cell]][[/code]][[/cell]][[/row]][[/table]]\n[[code]]y[[/code]]",
            "[[table]][[row]][[cell]][!-- [[/cell]] --][[/cell]][[/row]][[/table]]",
            "[[footnote]]f[[/footnote]]\n[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]",
            "[[footnote]]\nx\n[[table]][[row]][[cell]]y[[/cell]][[/row]][[/table]]\n[[/footnote]]",
            "[[table]][[row]][[cell]][[footnote]]x[[/cell]][[/row]][[/table]]",
        ] {
            let tokenization = crate::tokenize(source);
            let pairs = compute_wikidot_block_pairs(tokenization.tokens(), source, &info);
            assert!(!pairs.pairs().is_empty(), "{source}");
        }
    }

    #[test]
    fn block_pairs_table_gap_helpers_cover_empty_and_stray_gaps() {
        let mut ranges = Vec::new();
        merge_opaque_ranges(&mut ranges);
        assert!(ranges.is_empty());
        let mut ranges = vec![(10, 20), (0, 5), (4, 12), (30, 40)];
        merge_opaque_ranges(&mut ranges);
        assert_eq!(ranges, vec![(0, 20), (30, 40)]);

        for (source, opaque, expected) in [
            ("[[row]]", vec![], true),
            ("[[row ]]", vec![], true),
            ("[[rowx", vec![], false),
            ("[[row", vec![], false),
            ("[[row]]", vec![(0, 7)], false),
            ("x[[row]]", vec![(1, 8)], false),
            ("[[row]][[/row]]", vec![], false),
            ("[[row]][[/row]]", vec![(0, 7)], false),
            ("[[row]][[/row]]", vec![(7, 15)], true),
            ("[[row]][[/row]]", vec![(5, 15)], true),
            ("[[row]][[/row]]x[[row]]", vec![], true),
        ] {
            assert_eq!(
                contains_stray_row_opener(source, 0..source.len(), &[], &opaque),
                expected,
                "{source:?}"
            );
        }
        let table_source = "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]";
        let nested = crate::parsing::wikidot_scan::scan_paired_tables(
            table_source,
            0..table_source.len(),
        );
        assert!(!contains_stray_row_opener(
            table_source,
            0..table_source.len(),
            &nested,
            &[],
        ));

        let leading = "[[row]]\n[[row]][[cell]]x[[/cell]][[/row]]";
        let rows = crate::parsing::wikidot_scan::scan_table_rows(
            leading,
            0..leading.len(),
            &[],
            &[],
        );
        assert!(table_gaps_have_stray_row_opener(
            leading,
            0,
            leading.len(),
            &rows,
            &[],
            &[],
        ));

        let trailing = "[[row]][[cell]]x[[/cell]][[/row]]\n[[row]]";
        let rows = crate::parsing::wikidot_scan::scan_table_rows(
            trailing,
            0..trailing.len(),
            &[],
            &[],
        );
        assert!(table_gaps_have_stray_row_opener(
            trailing,
            0,
            trailing.len(),
            &rows,
            &[],
            &[],
        ));

        let middle = "[[row]][[cell]]x[[/cell]][[/row]]\n[[row]]\n[[row]][[cell]]y[[/cell]][[/row]]";
        let rows = crate::parsing::wikidot_scan::scan_table_rows(
            middle,
            0..middle.len(),
            &[],
            &[],
        );
        assert!(table_gaps_have_stray_row_opener(
            middle,
            0,
            middle.len(),
            &rows,
            &[],
            &[],
        ));

        for source in [
            "[[row]][[cell]]x[[/cell]][[/row]]",
            "[[row]][[cell]]x[[/cell]][[/row]]\n",
        ] {
            let rows = crate::parsing::wikidot_scan::scan_table_rows(
                source,
                0..source.len(),
                &[],
                &[],
            );
            assert!(!table_gaps_have_stray_row_opener(
                source,
                0,
                source.len(),
                &rows,
                &[],
                &[],
            ));
        }
    }

    #[test]
    fn block_pairs_table_opaque_ranges_include_existing_footnote_ranges() {
        let source = "[[table]]\n[[row]]\n[[cell]]\nf[[/cell]]\n[[/row]]\n[[/table]]";
        let info = PageInfo::dummy();
        let tokenization = crate::tokenize(source);
        let tokens = tokenization.tokens();
        let code_candidates = crate::wikidot_code::candidates(source);
        let literal = crate::preproc::LiteralRegionIndex::new_with_code_candidates(
            source,
            &code_candidates,
        );
        let comment_literal_regions =
            crate::preproc::LiteralRegionIndex::for_comments_from_base(source, &literal);
        let div_marks =
            crate::parsing::parser::wikidot_state::compute_wikidot_div_stream_marks_with_literal(
                tokens,
                source,
                &literal,
                &comment_literal_regions,
            );
        let scanner = Scanner::new(
            tokens,
            source,
            &info,
            &literal,
            &comment_literal_regions,
            &code_candidates,
            &div_marks,
        );
        let trimmed_start = source.find("[[row]]").unwrap();
        let trimmed_end = source.find("[[/table]]").unwrap();
        let body_range = (trimmed_start + 2, trimmed_end - 2);
        scanner
            .output
            .footnote_body_ranges
            .borrow_mut()
            .insert(body_range);
        let opaque = scanner.collect_table_opaque_ranges(trimmed_start, trimmed_end);
        assert!(opaque.contains(&body_range), "{opaque:?}");
    }

    #[test]
    fn tab_head_with_tab_prefix_is_not_space_indented() {
        let page_info = PageInfo::dummy();
        with_scanner("\t[[tab One]]", &page_info, |scanner| {
            let tab = scanner
                .tokens
                .iter()
                .position(|token| token.token == Token::LeftBlock)
                .expect("tab head token");
            assert!(!scanner.line_head_space_indented(tab));
        });
    }

    fn with_scanner<'t, R, F>(source: &'t str, page_info: &PageInfo<'t>, f: F) -> R
    where
        F: for<'a> FnOnce(&mut Scanner<'a, 't>) -> R,
    {
        let tokenization = crate::tokenize(source);
        let tokens = tokenization.tokens();
        let code_candidates = crate::wikidot_code::candidates(source);
        let literal = crate::preproc::LiteralRegionIndex::new_with_code_candidates(
            source,
            &code_candidates,
        );
        let comment_literal_regions =
            crate::preproc::LiteralRegionIndex::for_comments_from_base(source, &literal);
        let div_marks =
            crate::parsing::parser::wikidot_state::compute_wikidot_div_stream_marks_with_literal(
                tokens,
                source,
                &literal,
                &comment_literal_regions,
            );
        let mut scanner = Scanner::new(
            tokens,
            source,
            page_info,
            &literal,
            &comment_literal_regions,
            &code_candidates,
            &div_marks,
        );
        scanner.index.bib_ranges = scanner.bibliography_ranges();
        f(&mut scanner)
    }

    fn simple_event(
        kind: WikidotBlockKind,
        is_close: bool,
        head: usize,
        closer: usize,
    ) -> Event {
        Event {
            kind,
            scored: false,
            head,
            head_end: 1,
            closer,
            closer_end: 1,
            is_close,
            exhibited: false,
            body_start_byte: 0,
        }
    }

    fn empty_measure() -> Measure {
        Measure {
            end: 0,
            pairs: Vec::new(),
            children: Vec::new(),
            inter_tab_spans: Vec::new(),
            degraded: false,
        }
    }

    fn synthetic_head(name_end: usize, head_end: usize) -> HeadRead {
        HeadRead {
            name: String::new(),
            flag_star: false,
            flag_score: false,
            borrowed: true,
            segment: false,
            head_end,
            name_end,
            head_segments: Vec::new(),
            name_fused: false,
            has_args: false,
        }
    }

    #[test]
    fn pure_block_pair_helpers_cover_small_branch_edges() {
        assert_eq!(WikidotLiCrossKind::Align.boundary_name(), "=");
        assert!(brace_span_covers("{{{{x}}}}", 0, 9, 0, 1));
        assert!(non_opaque_literal_start("<x"));
        assert!(!non_opaque_literal_start("plain"));
        assert!(pair_div_with_forced(&[], &mut vec![(0, 1)]).is_empty());
        assert!(align_pos_inside_scored_anchor("[[a|[[a_]]", 10));

        let info = PageInfo::dummy();
        with_scanner("x", &info, |_scanner| {
            let mut outer = Vec::new();
            let kept = Scanner::<'static, 'static>::forward_unmatched_block_events(
                vec![simple_event(WikidotBlockKind::Row, false, 0, 0)],
                &mut outer,
            );
            assert_eq!(kept.len(), 1);
            assert!(outer.is_empty());
        });

        let alternating: Vec<bool> = (0..18).map(|index| index % 2 == 0).collect();
        assert!(gen_ends(&alternating, 0).len() > 4096);
    }

    #[test]
    fn tab_failed_title_and_measure_guards_cover_direct_branches() {
        let info = PageInfo::dummy();
        with_scanner("]]x", &info, |scanner| {
            assert!(!scanner.tab_head_failed_title(&synthetic_head(10, 10)));
            assert!(!scanner.tab_head_failed_title(&synthetic_head(0, 0)));
            assert!(!scanner.tab_head_failed_title(&synthetic_head(0, 1)));
            assert!(!scanner.tab_head_failed_title(&synthetic_head(2, 2)));
        });

        let table_source = "[[table]][[row]][[cell]]x[[/cell]][[/row]][[/table]]";
        with_scanner(table_source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("table head should read");
            assert!(
                scanner
                    .measure_table(1, &head, scanner.tokens.len(), MAX_SCAN_DEPTH + 1)
                    .is_none()
            );
            assert!(
                scanner
                    .measure_table_inner(
                        1,
                        &head,
                        scanner.tokens.len(),
                        MAX_SCAN_DEPTH + 1
                    )
                    .is_none()
            );
            assert!(scanner.measure_table_inner(1, &head, 0, 0).is_none());
            scanner.memos.measure_guard.set(MAX_SCAN_DEPTH);
            assert!(
                scanner
                    .measure_table(1, &head, scanner.tokens.len(), 0)
                    .is_none()
            );
            assert_eq!(scanner.memos.measure_guard_trips.get(), 1);
        });

        let code_source = "[[code]]\nx\n[[/code]]";
        with_scanner(code_source, &info, |scanner| {
            scanner.index.zones.clear();
            let pos = scanner
                .tokens
                .iter()
                .position(|token| token.token == Token::LeftBlock)
                .expect("code opener token");
            assert_eq!(
                scanner.skip_tabview_content(pos, scanner.tokens.len()),
                Some(scanner.token_at_or_after(code_source.len()))
            );
        });

        let nl_source = "\nx";
        let nl_tokens = vec![
            ExtractedToken {
                token: Token::Other,
                slice: nl_source,
                span: 0..2,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 2..2,
            },
        ];
        with_scanner_tokens(nl_source, nl_tokens, &info, |scanner| {
            assert_eq!(scanner.footnote_zone_end_from(0), usize::MAX);
        });

        let empty_cell_source = "[[table]][[row]][[/row]][[/table]]";
        with_scanner(empty_cell_source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("table head should read");
            let _ = scanner.measure_table_inner(1, &head, scanner.tokens.len(), 0);
        });

        let tab_source = "[[tabview]][[tab]]x[[/tab]][[/tabview]]";
        with_scanner(tab_source, &info, |scanner| {
            let head = scanner
                .read_head(1, false)
                .expect("tabview head should read");
            assert!(
                scanner
                    .measure_tabview(1, &head, scanner.tokens.len(), MAX_SCAN_DEPTH + 1)
                    .is_none()
            );
            assert!(!scanner.tabview_outer_section_follows(
                0,
                scanner.tokens.len(),
                MAX_SCAN_DEPTH + 1
            ));
            assert!(
                scanner
                    .measure_tabview_inner(
                        1,
                        &head,
                        scanner.tokens.len(),
                        MAX_SCAN_DEPTH + 1
                    )
                    .is_none()
            );
            scanner.memos.measure_guard.set(MAX_SCAN_DEPTH);
            assert!(
                scanner
                    .measure_tabview(1, &head, scanner.tokens.len(), 0)
                    .is_none()
            );
            assert_eq!(scanner.memos.measure_guard_trips.get(), 1);
            assert!(
                scanner
                    .scan_failed_tab_body(
                        0,
                        scanner.tokens.len(),
                        MAX_SCAN_DEPTH + 1,
                        &mut empty_measure()
                    )
                    .is_none()
            );
            let closer = scanner
                .tokens
                .iter()
                .position(|token| token.token == Token::LeftBlockEnd);
            let mut measure = empty_measure();
            scanner.memos.measure_guard.set(0);
            assert!(
                scanner
                    .scan_failed_tab_body(
                        closer.expect("tab closer should exist"),
                        scanner.tokens.len(),
                        0,
                        &mut measure,
                    )
                    .is_some()
            );
        });

        with_scanner("x [[tabview]]", &info, |scanner| {
            assert!(!scanner.tabview_outer_section_follows(0, scanner.tokens.len(), 0));
        });

        with_scanner("[[/tab]]", &info, |scanner| {
            let mut measure = empty_measure();
            assert!(
                scanner
                    .scan_failed_tab_body(0, scanner.tokens.len(), 0, &mut measure)
                    .is_some()
            );
            scanner.index.zones.push((0, 1));
            scanner.index.zones.sort_unstable();
            let mut measure = empty_measure();
            let _ =
                scanner.scan_failed_tab_body(0, scanner.tokens.len(), 0, &mut measure);
        });
    }

    #[test]
    fn skip_construct_and_tabview_content_cover_special_shapes() {
        let info = PageInfo::dummy();
        let code_source = "[[code]]x[[/code]]";
        with_scanner(code_source, &info, |scanner| {
            assert!(
                scanner
                    .skip_construct_in_body_flagged(1, scanner.tokens.len(), 0, true)
                    .is_some()
            );
            assert!(
                scanner
                    .skip_tabview_content(1, scanner.tokens.len())
                    .is_some()
            );
        });

        let iftags_source = "[[iftags +x]]body[[/iftags]]";
        with_scanner(iftags_source, &info, |scanner| {
            assert!(
                scanner
                    .skip_construct_in_body_flagged(1, scanner.tokens.len(), 0, true)
                    .is_some()
            );
            assert!(
                scanner
                    .skip_tabview_content(1, scanner.tokens.len())
                    .is_some()
            );
        });

        let footnote_source = "[[footnote]]body";
        with_scanner(footnote_source, &info, |scanner| {
            assert!(
                scanner
                    .skip_construct_in_body_flagged(1, scanner.tokens.len(), 0, true)
                    .is_some()
            );
        });

        let comment_source = "[!--x--]";
        with_scanner(comment_source, &info, |scanner| {
            assert!(
                scanner
                    .skip_tabview_content(1, scanner.tokens.len())
                    .is_some()
            );
        });

        with_scanner("x", &info, |scanner| {
            scanner.index.zones.push((1, 2));
            assert_eq!(
                scanner.skip_tabview_content(1, scanner.tokens.len()),
                Some(2)
            );
        });

        let tags_info = PageInfo {
            tags: vec![Cow::Borrowed("x")],
            ..PageInfo::dummy()
        };
        let nested_iftags = "[[iftags +x]]   [[/iftags]]";
        with_scanner(nested_iftags, &tags_info, |scanner| {
            assert!(
                scanner
                    .skip_structure_space(1, scanner.tokens.len())
                    .is_some()
            );
        });
        with_scanner(nested_iftags, &tags_info, |scanner| {
            assert!(
                scanner
                    .skip_construct_in_body_flagged(1, scanner.tokens.len(), 0, true)
                    .is_some()
            );
        });
        let plain_iftags = "[[iftags +x]]body[[/iftags]]";
        with_scanner(plain_iftags, &info, |scanner| {
            assert!(
                scanner
                    .skip_structure_space(1, scanner.tokens.len())
                    .is_some()
            );
            assert!(
                scanner
                    .skip_construct_in_body_flagged(1, scanner.tokens.len(), 0, true)
                    .is_some()
            );
        });
        with_scanner("[[code]]\nx\n[[/code]]", &info, |scanner| {
            assert!(
                scanner
                    .skip_tabview_content(1, scanner.tokens.len())
                    .is_some()
            );
        });
    }

    #[test]
    fn head_extent_fast_path_without_close_returns_none() {
        let info = PageInfo::dummy();
        // More than 512 tokens after the head name and no close token at
        // all: the fast path answers None from its next-close index, and
        // the absence proof answers later heads the same way.
        let source = "[[math ".repeat(300);
        with_scanner(&source, &info, |scanner| {
            assert_eq!(scanner.head_extent(2, Token::Whitespace), None);
            assert_eq!(scanner.head_extent(6, Token::Whitespace), None);
        });
    }

    #[test]
    fn scanner_miscellaneous_guards_cover_direct_paths() {
        let info = PageInfo::dummy();
        with_scanner("x", &info, |scanner| {
            assert!(scanner.followed_by_break(scanner.tokens.len()));
            assert_eq!(scanner.head_extent(0, Token::InputEnd), None);
            assert_eq!(scanner.skip_tabview_iftags(0, 0), 0);
            assert!(scanner.followed_immediately_by_break(scanner.tokens.len()));
            assert!(scanner.head_valid(
                WikidotBlockKind::Table,
                &synthetic_head(0, 0),
                0
            ));
            assert!(!scanner.bare_note_head_trailing_break(1));
            scanner.walk.footnote_body_depth = 1;
            let mut head = synthetic_head(0, 0);
            head.head_end = 0;
            assert!(!scanner.footnote_literal_div_head(&head));
            assert_eq!(
                scanner.iframe_greedy_tail_range(0, &synthetic_head(0, 1)),
                None
            );
            scanner.scan_segment(0, scanner.tokens.len(), MAX_SCAN_DEPTH + 1);
        });

        with_scanner(" x", &info, |scanner| {
            assert_eq!(
                scanner.user_closer_eating_range(0, &synthetic_head(1, 1)),
                None
            );
        });

        with_scanner("[[notex]]", &info, |scanner| {
            assert!(!scanner.bare_note_head_trailing_break(1));
        });

        with_scanner("[[div x]]", &info, |scanner| {
            let head = scanner.read_head(1, false).expect("div head");
            assert_eq!(scanner.iframe_greedy_tail_range(1, &head), None);
        });

        with_scanner("[[div x]][[/div]]\n", &info, |scanner| {
            let head = scanner.read_head(1, false).expect("surplus div head");
            let end = scanner.tokens.len().saturating_sub(1);
            assert_eq!(
                scanner.attributed_inline_surplus_div_body_start(&head, 1, end, &[]),
                None
            );
        });

        with_scanner("[[div x]] tail", &info, |scanner| {
            let lower = scanner.source.to_ascii_lowercase();
            let mut pair = WikidotBlockPair {
                kind: WikidotBlockKind::Div,
                scored: false,
                head: 1,
                head_end: 0,
                head_byte: 0,
                closer: 0,
                closer_end: 0,
                closer_byte: 0,
                flat: false,
                exhibited: false,
                body_start_byte: 0,
            };
            assert!(!scanner.defeating_attributed_div_opener_in_body(
                &pair,
                &lower,
                &[],
                &[]
            ));
            pair.head_end = 2;
            assert!(!scanner.defeating_attributed_div_opener_in_body(
                &pair,
                &lower,
                &[],
                &[]
            ));
            pair.head_end = 1;
            pair.closer = scanner.tokens.len() - 1;
            assert!(scanner.defeating_attributed_div_opener_in_body(
                &pair,
                &lower,
                &[],
                &[]
            ));
        });

        with_scanner("[[div]]\nx\n[[/div]]", &info, |scanner| {
            let head_segment = HeadSegment {
                body_start: 1,
                body_end: 2,
                include_body: true,
            };
            let skipped_segment = HeadSegment {
                body_start: 1,
                body_end: 2,
                include_body: false,
            };
            let mut head = synthetic_head(0, 0);
            head.head_segments.push(head_segment);
            head.head_segments.push(skipped_segment);
            let mut events = Vec::new();
            scanner.reprocess_head_segments(&head, 2, 0, &mut events);
            assert!(events.len() <= scanner.tokens.len());
        });

        with_scanner("[[math]]\nx\n[[/math]]", &info, |scanner| {
            let mut events = Vec::new();
            let next = scanner.scan_head(1, scanner.tokens.len(), 0, &mut events);
            assert!(next > 1);
        });
    }

    #[test]
    fn surgery_and_measure_application_cover_missing_branches() {
        let info = PageInfo::dummy();
        with_scanner("[[div]]\nx\n[[/div]]", &info, |scanner| {
            let head_token = scanner
                .tokens
                .iter()
                .position(|token| token.token == Token::LeftBlock)
                .expect("div head token");
            scanner.walk.rejected_div_heads.push((0, 1));
            let mut events = Vec::new();
            scanner.midline_pair_surgery(&mut events, 0, scanner.tokens.len());
            assert!(events.is_empty());

            scanner.walk.rejected_div_heads.clear();
            scanner
                .walk
                .rejected_div_heads
                .push((head_token, head_token + 1));
            let mut events =
                vec![simple_event(WikidotBlockKind::Div, false, head_token, 0)];
            scanner.midline_pair_surgery(&mut events, 0, scanner.tokens.len());
            assert_eq!(events.len(), 1);
        });

        with_scanner("x", &info, |scanner| {
            let mut measure = empty_measure();
            measure.children.push((1, 2));
            let mut events = Vec::new();
            scanner.apply_measure(measure, 0, &mut events, false);
            let mut tab_measure = empty_measure();
            tab_measure.children.push((1, 2));
            let mut events = Vec::new();
            scanner.apply_tabview_measure(tab_measure, 0, &mut events);
            assert!(events.is_empty());
            let mut degraded = empty_measure();
            degraded.degraded = true;
            let mut events = Vec::new();
            scanner.apply_tabview_measure(degraded, 0, &mut events);
            assert!(events.is_empty());
        });
    }

    fn with_scanner_tokens<'t, R>(
        source: &'t str,
        tokens: Vec<ExtractedToken<'t>>,
        page_info: &PageInfo<'t>,
        f: impl for<'a> FnOnce(&mut Scanner<'a, 't>) -> R,
    ) -> R {
        let base = crate::tokenize(source);
        let tokenization = base.with_tokens(tokens);
        let tokens = tokenization.tokens();
        let code_candidates = crate::wikidot_code::candidates(source);
        let literal = crate::preproc::LiteralRegionIndex::new_with_code_candidates(
            source,
            &code_candidates,
        );
        let comment_literal_regions =
            crate::preproc::LiteralRegionIndex::for_comments_from_base(source, &literal);
        let div_marks =
            crate::parsing::parser::wikidot_state::compute_wikidot_div_stream_marks_with_literal(
                tokens,
                source,
                &literal,
                &comment_literal_regions,
            );
        let mut scanner = Scanner::new(
            tokens,
            source,
            page_info,
            &literal,
            &comment_literal_regions,
            &code_candidates,
            &div_marks,
        );
        scanner.index.bib_ranges = scanner.bibliography_ranges();
        f(&mut scanner)
    }

    #[test]
    fn block_pairs_surplus_footnote_and_long_head_edges() {
        let info = PageInfo::dummy();
        let source =
            "\u{5b}\u{5b}div class=\"x\"]] \u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]";
        with_scanner(source, &info, |scanner| {
            let head = scanner
                .tokens
                .iter()
                .position(|token| token.token == Token::LeftBlock)
                .expect("div head token");
            assert!(scanner.index.surplus_div_heads.contains(&head));
        });

        let tagged = PageInfo {
            tags: vec![Cow::Borrowed("a")],
            ..PageInfo::dummy()
        };
        let source = "\u{5b}\u{5b}div class=\"x\"]] \u{5b}\u{5b}/div\u{5b}\u{5b}iftags +a]]x\u{5b}\u{5b}/iftags]] ]]\n\u{5b}\u{5b}/div]]";
        with_scanner(source, &tagged, |scanner| {
            let head = scanner
                .tokens
                .iter()
                .position(|token| token.token == Token::LeftBlock)
                .expect("div head token");
            let head_byte = scanner.tokens[head].span_start();
            let code_candidates = crate::wikidot_code::candidates(source);
            let literal = crate::preproc::LiteralRegionIndex::new_with_code_candidates(
                source,
                &code_candidates,
            );
            let marks = crate::parsing::parser::wikidot_state::compute_wikidot_div_stream_marks_with_literal(
                scanner.tokens,
                source,
                &literal,
                &literal,
            );
            let mark = marks.get(&head_byte).expect("head div mark");
            assert_eq!(mark.balance_before, 0);
            assert!(mark.own_line_closers > 0);
            assert!(mark.line_initial_closers_after > 0);
            assert!(scanner.line_prefix_clean(head));
            assert!(
                scanner
                    .read_kind_head(head, WikidotBlockKind::Div)
                    .is_some_and(|head| head.has_args)
            );
            assert!(!scanner.index.surplus_div_heads.contains(&head));
        });

        let source = "\u{5b}\u{5b}footnote]]\n  \n   abc\ndef";
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 0..2,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "footnote",
                span: 2..10,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 10..12,
            },
            ExtractedToken {
                token: Token::RuntimeText,
                slice: &source[12..19],
                span: 12..19,
            },
            ExtractedToken {
                token: Token::RuntimeText,
                slice: &source[19..26],
                span: 19..26,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 26..26,
            },
        ];
        with_scanner_tokens(source, tokens, &info, |scanner| {
            assert!(!scanner.index.footnote_zones.is_empty());
        });

        let source = format!("\u{5b}\u{5b}div{}]]", "a.".repeat(4200));
        let tokenization = crate::tokenize(&source);
        let pairs = compute_wikidot_block_pairs(tokenization.tokens(), &source, &info);
        assert!(pairs.pairs().is_empty());

        let source = "\u{5b}\u{5b}div \"]]";
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 0..2,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "div",
                span: 2..5,
            },
            ExtractedToken {
                token: Token::Whitespace,
                slice: " ",
                span: 5..6,
            },
            ExtractedToken {
                token: Token::DoubleQuote,
                slice: "\"",
                span: 6..7,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 7..9,
            },
        ];
        with_scanner_tokens(source, tokens, &info, |scanner| {
            assert!(scanner.read_head(1, false).is_some());
        });
    }

    #[test]
    fn block_pairs_bare_closer_note_head_and_out_of_range_probes() {
        let info = PageInfo::dummy();
        with_scanner("\u{5b}\u{5b}tabview\u{000b}]]", &info, |scanner| {
            let discarded = scanner
                .tokens
                .iter()
                .position(|token| token.token == Token::DiscardedControl)
                .expect("discarded control token");
            assert!(
                scanner.bare_tabview_closer(&synthetic_head(discarded, discarded + 2))
            );
        });

        let source = "x";
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "x",
                span: 100..101,
            },
        ];
        with_scanner_tokens(source, tokens, &info, |scanner| {
            assert!(!scanner.bare_note_head_trailing_break(1));
            assert!(!scanner.spaced_close_head(1));
        });

        let source = "x";
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "x",
                span: 0..1,
            },
        ];
        with_scanner_tokens(source, tokens, &info, |scanner| {
            assert_eq!(scanner.bibliography_close_after(0), None);
        });
    }

    #[test]
    fn block_pairs_scored_alias_swallow_comment_and_alias_guards() {
        let info = PageInfo::dummy();
        for source in [
            "\u{5b}\u{5b}div class=\"x\"]]\n[!--c--]   \n\u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}div class=\"x\"]]\n[!--c--] x",
            "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}span]]x\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}div_]]x",
        ] {
            with_scanner(source, &info, |scanner| {
                let head = scanner.read_head(1, false).expect("div head");
                assert!(
                    scanner
                        .scored_alias_swallowed_close_end(
                            &head,
                            scanner.tokens.len(),
                            &[],
                        )
                        .is_none()
                );
            });
        }

        let source = "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}span_]]\u{5b}\u{5b}/div]]x\u{5b}\u{5b}/span]]   \n\u{5b}\u{5b}div]]\n\u{5b}\u{5b}/div]]";
        with_scanner(source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("div head");
            assert!(
                scanner
                    .scored_alias_swallowed_close_end(&head, scanner.tokens.len(), &[],)
                    .is_none()
            );
        });
    }

    #[test]
    fn block_pairs_scored_alias_swallow_tail_and_after_close_paths() {
        let info = PageInfo::dummy();
        let source = "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}span_]]\u{5b}\u{5b}/div]]x\u{5b}\u{5b}/span]]\n]]   \n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]";
        let events = vec![
            simple_event(WikidotBlockKind::Div, false, 0, 0),
            simple_event(WikidotBlockKind::Div, true, 0, 0),
        ];
        with_scanner(source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("div head");
            assert!(matches!(
                scanner.scored_alias_swallowed_close_end(
                    &head,
                    scanner.tokens.len(),
                    &events,
                ),
                Some(ScoredAliasSwallow::Accepted(_))
            ));
            let stray = source.find("]]   ").expect("stray right block");
            let first_close = stray
                + source[stray..]
                    .find("\u{5b}\u{5b}/div]]")
                    .expect("div closer");
            let close_tail = scanner
                .tokens
                .iter()
                .position(|token| {
                    token.token == Token::LeftBlockEnd
                        && token.span_start() == first_close
                })
                .expect("first div closer token");
            assert!(
                scanner
                    .scored_alias_swallowed_close_end(&head, close_tail, &events)
                    .is_none()
            );
        });

        let source = "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}note]]   \n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]";
        let events = vec![simple_event(WikidotBlockKind::Div, false, 0, 0)];
        with_scanner(source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("div head");
            assert!(matches!(
                scanner.scored_alias_swallowed_close_end(
                    &head,
                    scanner.tokens.len(),
                    &events,
                ),
                Some(ScoredAliasSwallow::Accepted(_))
            ));
        });

        let source = "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}/div]]   \u{5b}\u{5b}/div]]\u{5b}\u{5b}/span]]";
        with_scanner(source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("div head");
            assert!(
                scanner
                    .scored_alias_swallowed_close_end(&head, scanner.tokens.len(), &[],)
                    .is_none()
            );
        });

        let source = "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}span_]]\u{5b}\u{5b}/div]]x\u{5b}\u{5b}/span]] ]]   \n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]";
        with_scanner(source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("div head");
            assert!(matches!(
                scanner.scored_alias_swallowed_close_end(
                    &head,
                    scanner.tokens.len(),
                    &[],
                ),
                Some(ScoredAliasSwallow::Accepted(_))
            ));
        });
    }

    #[test]
    fn block_pairs_crossed_empty_note_and_module_scan_guards() {
        let info = PageInfo::dummy();
        let source = "\u{5b}\u{5b}collapsible]]\u{5b}\u{5b}note]]";
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 0..2,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "collapsible",
                span: 2..13,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 13..15,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 15..17,
            },
        ];
        with_scanner_tokens(source, tokens, &info, |scanner| {
            assert!(scanner.crossed_empty_note_pairs().is_empty());
        });

        let source =
            "\u{5b}\u{5b}collapsible]]\u{5b}\u{5b}note]]\u{5b}\u{5b}/collapsible]]x";
        with_scanner(source, &info, |scanner| {
            assert!(scanner.crossed_empty_note_pairs().is_empty());
        });

        let source = "\u{5b}\u{5b}collapsible]]\u{5b}\u{5b}note]]\u{5b}\u{5b}/collapsible]]\u{5b}\u{5b}/note]]";
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 0..2,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "collapsible",
                span: 2..13,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 13..15,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 15..17,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "note",
                span: 17..21,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 21..23,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 47..47,
            },
        ];
        with_scanner_tokens(source, tokens, &info, |scanner| {
            assert!(scanner.crossed_empty_note_pairs().is_empty());
        });

        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 0..2,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "collapsible",
                span: 2..13,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 13..15,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 15..17,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "note",
                span: 17..21,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 21..23,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "\u{5b}\u{5b}/",
                span: 39..42,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: 47..47,
            },
        ];
        with_scanner_tokens(source, tokens, &info, |scanner| {
            assert!(scanner.crossed_empty_note_pairs().is_empty());
        });

        let source =
            "\u{5b}\u{5b}module ListPages]]\n\u{5b}\u{5b}\n\u{5b}\u{5b}/module]]";
        with_scanner(source, &info, |scanner| {
            let mut events = Vec::new();
            assert!(scanner.scan_head(1, scanner.tokens.len(), 0, &mut events) > 1);
            assert!(
                scanner
                    .skip_construct_in_body(1, scanner.tokens.len(), 0)
                    .is_none()
            );
        });
    }

    #[test]
    fn block_pairs_table_and_tabview_measure_edge_paths() {
        let info = PageInfo::dummy();
        let source = "\u{5b}\u{5b}table]]\n\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\n\u{5b}\u{5b}/table]]";
        with_scanner(source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("table head");
            let cell_start = source.find("\u{5b}\u{5b}cell]]").expect("cell opener");
            scanner
                .output
                .footnote_body_ranges
                .borrow_mut()
                .insert((cell_start, cell_start + "\u{5b}\u{5b}cell]]".len()));
            assert!(
                scanner
                    .measure_table_inner(1, &head, scanner.tokens.len(), 0)
                    .is_some()
            );
        });

        let source = "\u{5b}\u{5b}tabview]]\n\u{5b}\u{5b} tab]]\n> \u{5b}\u{5b}/tab]]\n\u{5b}\u{5b}/tabview]]";
        with_scanner(source, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("tabview head");
            assert!(
                scanner
                    .measure_tabview(1, &head, scanner.tokens.len(), 0)
                    .is_none()
            );
        });

        let source = "\u{5b}\u{5b}table]]\u{5b}\u{5b}row]]\u{5b}\u{5b}cell]]x\u{5b}\u{5b}/cell]]\u{5b}\u{5b}/row]]\u{5b}\u{5b}/table]]";
        let close_byte = source.find("\u{5b}\u{5b}/table]]").expect("table closer");
        let tokens = vec![
            ExtractedToken {
                token: Token::InputStart,
                slice: "",
                span: 0..0,
            },
            ExtractedToken {
                token: Token::LeftBlock,
                slice: "\u{5b}\u{5b}",
                span: 0..2,
            },
            ExtractedToken {
                token: Token::Identifier,
                slice: "table",
                span: 2..7,
            },
            ExtractedToken {
                token: Token::RightBlock,
                slice: "]]",
                span: 7..9,
            },
            ExtractedToken {
                token: Token::LeftBlockEnd,
                slice: "\u{5b}\u{5b}/",
                span: close_byte..close_byte + 3,
            },
            ExtractedToken {
                token: Token::InputEnd,
                slice: "",
                span: source.len()..source.len(),
            },
        ];
        with_scanner_tokens(source, tokens, &info, |scanner| {
            let head = scanner.read_head(1, false).expect("table head");
            assert!(
                scanner
                    .measure_table_inner(1, &head, scanner.tokens.len(), 0)
                    .is_some()
            );
        });
    }

    #[test]
    fn block_pairs_exhibit_surgery_skips_inner_pair_and_missing_body() {
        let info = PageInfo::dummy();
        let source = "{{\u{5b}\u{5b}div]] \u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]] \u{5b}\u{5b}/div]]}}";
        with_scanner(source, &info, |scanner| {
            let opens: Vec<usize> = scanner
                .tokens
                .iter()
                .enumerate()
                .filter(|(_, token)| token.token == Token::LeftBlock)
                .map(|(index, _)| index)
                .collect();
            let closes: Vec<usize> = scanner
                .tokens
                .iter()
                .enumerate()
                .filter(|(_, token)| token.token == Token::LeftBlockEnd)
                .map(|(index, _)| index)
                .collect();
            let ox = opens[0];
            let h2 = opens[1];
            let c1 = closes[0];
            let c2 = closes[1];
            let mut open = simple_event(WikidotBlockKind::Div, false, h2, 0);
            open.head_end = h2 + 3;
            let mut close1 = simple_event(WikidotBlockKind::Div, true, 0, c1);
            close1.closer_end = c1 + 3;
            let mut close2 = simple_event(WikidotBlockKind::Div, true, 0, c2);
            close2.closer_end = c2 + 3;
            let mut events = vec![open, close1, close2];
            scanner.walk.rejected_div_heads.push((ox, ox + 3));
            scanner.exhibit_surgery(&mut events, 0, scanner.tokens.len());
            assert_eq!(events.len(), 3);
        });

        let source = "\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}div]]\n{{\u{5b}\u{5b}div]]}}\n\u{5b}\u{5b}/div]]";
        with_scanner(source, &info, |scanner| {
            let ox = scanner
                .tokens
                .iter()
                .position(|token| {
                    token.token == Token::LeftBlock
                        && token.span_start() == source.find("{{").unwrap() + 2
                })
                .expect("exhibited div head");
            let h0 = scanner
                .tokens
                .iter()
                .position(|token| {
                    token.token == Token::LeftBlock
                        && token.span_start()
                            == source.find("\n\u{5b}\u{5b}div]]").unwrap() + 1
                })
                .expect("real div head");
            let closes: Vec<usize> = scanner
                .tokens
                .iter()
                .enumerate()
                .filter(|(_, token)| token.token == Token::LeftBlockEnd)
                .map(|(index, _)| index)
                .collect();
            let orphan = closes[0];
            let paired = closes[1];
            let mut orphan_close = simple_event(WikidotBlockKind::Div, true, 0, orphan);
            orphan_close.closer_end = orphan + 3;
            let mut open = simple_event(WikidotBlockKind::Div, false, h0, 0);
            open.head_end = h0 + 3;
            let mut paired_close = simple_event(WikidotBlockKind::Div, true, 0, paired);
            paired_close.closer_end = paired + 3;
            let mut events = vec![orphan_close, open, paired_close];
            scanner.walk.rejected_div_heads.push((ox, ox + 3));
            scanner.exhibit_surgery(&mut events, 0, scanner.tokens.len());
            assert_eq!(events.len(), 3);
        });
    }

    #[test]
    fn block_pairs_tabview_swallow_and_collapsible_closer_edges() {
        let info = PageInfo::dummy();
        let source = "\u{5b}\u{5b}div class=\"x\"]]\n\u{5b}\u{5b}span_]]\u{5b}\u{5b}/div]]x\u{5b}\u{5b}/span]]\n]]   \n\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]";
        with_scanner(source, &info, |scanner| {
            let head = scanner
                .tokens
                .iter()
                .position(|token| token.token == Token::LeftBlock)
                .expect("div head token");
            let stray = source.find("]]   ").expect("stray right block");
            let first_close = stray
                + source[stray..]
                    .find("\u{5b}\u{5b}/div]]")
                    .expect("div closer");
            let close_tail = scanner
                .tokens
                .iter()
                .position(|token| {
                    token.token == Token::LeftBlockEnd
                        && token.span_start() == first_close
                })
                .expect("first div closer token");
            let mut measure = empty_measure();
            measure.children.push((head, close_tail));
            assert!(!scanner.tabview_measure_swallows_tab_close(
                &measure,
                scanner.tokens.len(),
                &[],
            ));
        });

        let source = "\u{5b}\u{5b}collapsible]]\n\u{5b}\u{5b}div]] x\n\u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let collapsible_close_start =
            source.find("\u{5b}\u{5b}/collapsible]]").expect("closer");
        let collapsible_right = base
            .tokens()
            .iter()
            .position(|token| {
                token.token == Token::RightBlock
                    && token.span_start() >= collapsible_close_start
            })
            .expect("collapsible right block");
        let tokens = base.tokens()[..=collapsible_right].to_vec();
        let tokenization = base.with_tokens(tokens);
        let pairs = compute_wikidot_block_pairs(tokenization.tokens(), source, &info);
        assert!(
            pairs
                .pairs()
                .iter()
                .any(|pair| pair.kind == WikidotBlockKind::Collapsible)
        );
    }

    #[test]
    fn block_pairs_test_helpers_cover_missing_and_serialization_paths() {
        let mut cases = Vec::new();
        collect_corpus_cases(
            &PathBuf::from("/nonexistent/ftml/coverage/missing"),
            &PathBuf::from("."),
            &mut cases,
        );
        assert!(cases.is_empty());

        let battery = concat!(
            "not json\n",
            "{\"layout\":\"wikijump\",\"case_id\":\"skip\",\"source\":\"x\"}\n",
            "{\"layout\":\"wikidot\",\"case_id\":\"keep\",\"source\":\"x\"}\n",
            "{\"layout\":\"wikidot\",\"case_id\":\"missing-source\"}\n",
        );
        load_battery_cases(battery, "battery", &mut cases);
        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].id, "battery-keep");

        let mut counts = BTreeMap::new();
        for value in [
            serde_json::json!({
                "element": "container",
                "data": {"type": {"align": "unknown"}},
            }),
            serde_json::json!({
                "element": "container",
                "data": {"type": {}},
            }),
            serde_json::json!({
                "element": "container",
                "data": {},
            }),
            serde_json::json!({
                "element": "tab-view",
                "data": {},
            }),
            serde_json::json!({
                "element": "table",
                "data": {"type": "advanced"},
            }),
            serde_json::json!({
                "element": "table",
                "data": {"type": "advanced", "rows": [{}]},
            }),
            serde_json::json!({
                "element": "container",
                "data": {"type": {"align": "center"}},
            }),
        ] {
            walk_tree_counts(&value, &mut counts);
        }
        assert_eq!(counts.get(&WikidotBlockKind::AlignCenter).copied(), Some(1));

        let mut findings = Vec::new();
        let mut violations = Vec::new();
        let findings_set =
            std::collections::HashSet::from([("case".to_string(), "detail".to_string())]);
        push_differential_detail(
            &findings_set,
            "case",
            "detail",
            &mut findings,
            &mut violations,
        );
        assert_eq!(findings, vec!["case: detail".to_string()]);
        assert!(violations.is_empty());
        push_differential_detail(
            &findings_set,
            "other",
            "detail",
            &mut findings,
            &mut violations,
        );
        assert_eq!(violations, vec!["other: detail".to_string()]);
        print_differential_entries(
            &["inexact".to_string()],
            &["finding".to_string()],
            &["violation".to_string()],
        );
    }

    #[test]
    fn block_pairs_handles_unclosed_comments_and_tabview_code() {
        for source in [
            "[[footnote]]\n[!-- unclosed",
            "[[div]]\n[!-- unclosed",
            "[[div]]\n[[span style=\"a\"]]x[[/span",
            "[[div]]\n[[span_ style=\"a\"]]x[[/span",
            "[[div class=\"a\"]]\n[!-- unclosed",
            "[!-- unclosed",
            "[[tabview]]\n[[tab a]]\n[[code]]\nx\n[[/code]]\n[[/tab]]\n[[/tabview]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = compute_wikidot_block_pairs(
                tokenization.tokens(),
                source,
                &PageInfo::dummy(),
            );
        }
    }

    #[test]
    fn find_exhibited_div_terminator_returns_none_when_only_skipped_events_b55() {
        let tokenization = crate::tokenize("[[div]]");
        let empty = std::collections::HashSet::new();
        let non_div_close = Event {
            kind: WikidotBlockKind::Note,
            scored: false,
            head: 0,
            head_end: 0,
            closer: 0,
            closer_end: 0,
            is_close: true,
            exhibited: false,
            body_start_byte: 0,
        };
        assert!(
            find_exhibited_div_terminator(
                tokenization.tokens(),
                &[non_div_close.clone(), non_div_close],
                0,
                None,
                false,
                &empty,
                &empty,
                &empty,
            )
            .is_none()
        );
    }
}
