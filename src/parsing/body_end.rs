/*
 * parsing/body_end.rs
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

use super::{Parser, Token};
use crate::parsing::parser::block_pairs::{WikidotBlockKind, WikidotBlockPair};
use std::rc::Rc;

/// The effective stopping predicate of the current body-end boundary
/// stack for a hard-boundary scan (`at_hard_body_end_boundary`): the set
/// of closer names accepted by qualifying (hard, non-confined)
/// boundaries in the footnote-shadowed suffix of the stack, plus how a
/// `footnote` closer is matched (0 = not accepted, 1 = exact case only,
/// 2 = case-insensitive). Two stacks with the same signature stop a
/// hard-boundary scan at exactly the same tokens, whatever their depth,
/// so closer-scan memo entries are keyed by this signature instead of
/// boundary depth. Maintained incrementally beside the boundary stack:
/// pushing a boundary that accepts `footnote` resets the shadowed
/// suffix, and a qualifying boundary unions its names in.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct BodyEndStopSignature {
    footnote_mode: u8,
    names: Rc<[&'static str]>,
}

impl BodyEndStopSignature {
    fn pushed(&self, boundary: &BodyEndBoundary) -> Self {
        let (mut footnote_mode, mut names) = if boundary.accepts("footnote") {
            (0, Vec::new())
        } else {
            (self.footnote_mode, self.names.to_vec())
        };
        if boundary_qualifies(boundary, true) {
            for &name in boundary.accepts_names {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            if boundary.accepts_names.contains(&"footnote") {
                footnote_mode = if boundary.footnote_case_exact {
                    footnote_mode.max(1)
                } else {
                    2
                };
            }
        }
        names.sort_unstable();
        names.dedup();
        Self {
            footnote_mode,
            names: names.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WikidotRowAbsorbStrayRun {
    /// The stray line carries trailing inline content (`[[/div]] y`): live
    /// eats the break run and the trailing text joins the previous line.
    TrailingContent,
    /// The stray line is bare (only the closer, then the break): live
    /// renders the break run as one `<br>`, following content unwrapped.
    BareLine,
}

#[derive(Debug, Copy, Clone)]
pub(super) struct BodyEndBoundary {
    accepts_names: &'static [&'static str],
    hard: bool,
    confined: bool,
    footnote_case_exact: bool,
}

impl<'r, 't> Parser<'r, 't> {
    pub(crate) fn push_body_end_boundary(
        &mut self,
        accepts_names: &'static [&'static str],
        hard: bool,
    ) {
        let crosses_later_list_line = self.settings().layout.legacy()
            && !self.in_wikidot_anchor_body()
            && accepts_names.iter().any(|name| {
                name.eq_ignore_ascii_case("footnote")
                    || name.eq_ignore_ascii_case("li")
                    || name.eq_ignore_ascii_case("ul")
                    || name.eq_ignore_ascii_case("ol")
            });
        let boundary = BodyEndBoundary {
            accepts_names,
            hard,
            confined: self.in_wikidot_single_line_content() && !crosses_later_list_line,
            footnote_case_exact: self.settings().layout.legacy(),
        };
        let mut cursor = self.shared.store.cursor.borrow_mut();
        let signature = cursor
            .body_end_stop_signatures
            .last()
            .cloned()
            .unwrap_or_default()
            .pushed(&boundary);
        cursor.body_end_stop_signatures.push(signature);
        cursor.body_end_boundaries.push(boundary);
    }

    pub(crate) fn pop_body_end_boundary(&mut self) {
        let mut cursor = self.shared.store.cursor.borrow_mut();
        cursor.body_end_boundaries.pop();
        cursor.body_end_stop_signatures.pop();
    }

    pub(crate) fn hard_body_end_stop_signature(&self) -> BodyEndStopSignature {
        self.shared
            .store
            .cursor
            .borrow()
            .body_end_stop_signatures
            .last()
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn body_end_boundary_fingerprint(&self) -> u64 {
        let cache = self.shared.store.cursor.borrow();
        let mix = |boundary: &BodyEndBoundary| -> u64 {
            let mut value = (boundary.accepts_names.as_ptr() as usize as u64)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15);
            value ^= (boundary.accepts_names.len() as u64).rotate_left(23);
            value ^= u64::from(boundary.hard) << 41;
            value ^= u64::from(boundary.confined) << 42;
            value ^= u64::from(boundary.footnote_case_exact) << 43;
            value ^= value >> 29;
            value
        };
        let Some((innermost, ancestors)) = cache.body_end_boundaries.split_last() else {
            return 0;
        };
        let mut sum = 0u64;
        let mut xor = 0u64;
        let mut unique = 0u64;
        for (index, boundary) in ancestors.iter().enumerate() {
            let mixed = mix(boundary);
            if ancestors[..index]
                .iter()
                .any(|earlier| mix(earlier) == mixed)
            {
                continue;
            }
            sum = sum.wrapping_add(mixed);
            xor ^= mixed;
            unique += 1;
        }
        let mut combined = mix(innermost).wrapping_add(sum.rotate_left(7))
            ^ xor.rotate_left(31)
            ^ unique.wrapping_mul(0xD1B5_4A32_D192_ED03);
        combined ^= combined >> 32;
        combined
    }

    pub(crate) fn body_end_boundary_depth(&self) -> usize {
        self.shared.store.cursor.borrow().body_end_boundaries.len()
    }

    pub(crate) fn body_end_boundaries_is_empty(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .body_end_boundaries
            .is_empty()
    }

    pub(crate) fn wikidot_li_inside_item_body(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        for boundary in cache.body_end_boundaries.iter().rev() {
            if boundary.confined {
                continue;
            }
            let accepts = |want: &str| {
                boundary
                    .accepts_names
                    .iter()
                    .any(|accepted| accepted.eq_ignore_ascii_case(want))
            };
            if accepts("li") {
                return true;
            }
            if accepts("ul") || accepts("ol") {
                return false;
            }
        }
        false
    }

    /// Whether the innermost (topmost) non-confined body boundary is a list
    /// item body (directly in `[[li]]`, not under a nested body such as a
    /// footnote that itself sits in an item). d4-46 (a): the li-span break
    /// doubling is direct-item only; the footnote pin
    /// `collapsible/in-list-content-paragraph-heading-footnote` shows a
    /// heading under a footnote in an item stays un-doubled.
    pub(crate) fn wikidot_top_boundary_is_li(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        for boundary in cache.body_end_boundaries.iter().rev() {
            if boundary.confined {
                continue;
            }
            return boundary
                .accepts_names
                .iter()
                .any(|accepted| accepted.eq_ignore_ascii_case("li"));
        }
        false
    }

    pub(crate) fn body_end_boundary_names(&self) -> Vec<&'static str> {
        let cache = self.shared.store.cursor.borrow();
        let mut names = Vec::new();
        for boundary in &cache.body_end_boundaries {
            names.extend_from_slice(boundary.accepts_names);
        }
        names
    }

    pub(crate) fn body_end_boundary_accepts(&self, name: &str) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .body_end_boundaries
            .iter()
            .any(|boundary| {
                boundary
                    .accepts_names
                    .iter()
                    .any(|accepted| accepted.eq_ignore_ascii_case(name))
            })
    }

    /// L85: whether the innermost body boundary accepts div/collapsible.
    /// Confines implicit-list parsing to genuine div/collapsible bodies.
    pub(crate) fn wikidot_top_boundary_is_div_or_collapsible(&self) -> bool {
        self.shared
            .store
            .cursor
            .borrow()
            .body_end_boundaries
            .last()
            .is_some_and(|boundary| {
                !boundary.confined
                    && boundary.accepts_names.iter().any(|accepted| {
                        accepted.eq_ignore_ascii_case("div")
                            || accepted.eq_ignore_ascii_case("collapsible")
                    })
            })
    }

    /// L85: whether a non-top (ancestor) body boundary accepts `name`.
    /// Used to confine explicit-list cross stops to genuinely outer opens.
    pub(crate) fn wikidot_ancestor_boundary_accepts(&self, name: &str) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let Some((_, ancestors)) = cache.body_end_boundaries.split_last() else {
            return false;
        };
        ancestors.iter().any(|boundary| {
            !boundary.confined
                && boundary
                    .accepts_names
                    .iter()
                    .any(|accepted| accepted.eq_ignore_ascii_case(name))
        })
    }

    pub(crate) fn wikidot_table_wrapped_by_flat_block(&self) -> bool {
        let cache = self.shared.store.cursor.borrow();
        let Some((_, ancestors)) = cache.body_end_boundaries.split_last() else {
            return false;
        };
        let accepts = |boundary: &BodyEndBoundary, name: &str| {
            !boundary.confined
                && boundary
                    .accepts_names
                    .iter()
                    .any(|accepted| accepted.eq_ignore_ascii_case(name))
        };
        let Some(table_idx) = ancestors
            .iter()
            .rposition(|boundary| accepts(boundary, "table"))
        else {
            return false;
        };
        ancestors[..table_idx]
            .iter()
            .any(|boundary| accepts(boundary, "div") || accepts(boundary, "collapsible"))
    }

    pub(crate) fn wikidot_ancestor_boundary_accepts_table_cell_end(&self) -> bool
    where
        'r: 't,
    {
        if self.current().token != Token::LeftBlockEnd {
            return false;
        }
        let mut probe = self.clone();
        let Ok(name) = probe.get_end_block() else {
            return false;
        };
        let bare = name.strip_suffix('_').unwrap_or(&name);
        if !bare.eq_ignore_ascii_case("cell") && !bare.eq_ignore_ascii_case("hcell") {
            return false;
        }
        let cache = self.shared.store.cursor.borrow();
        let Some((_, ancestors)) = cache.body_end_boundaries.split_last() else {
            return false;
        };
        for boundary in ancestors.iter().rev() {
            if boundary
                .accepts_names
                .iter()
                .any(|accepted| accepted.eq_ignore_ascii_case("footnote"))
            {
                return false;
            }
            if !boundary.confined
                && boundary
                    .accepts_names
                    .iter()
                    .any(|accepted| accepted.eq_ignore_ascii_case(bare))
            {
                return true;
            }
        }
        false
    }

    pub(crate) fn wikidot_stack_accepts_table_cell_end(&self) -> bool
    where
        'r: 't,
    {
        if self.current().token != Token::LeftBlockEnd {
            return false;
        }
        let mut probe = self.clone();
        let Ok(name) = probe.get_end_block() else {
            return false;
        };
        let bare = name.strip_suffix('_').unwrap_or(&name);
        if !bare.eq_ignore_ascii_case("cell") && !bare.eq_ignore_ascii_case("hcell") {
            return false;
        }
        let cache = self.shared.store.cursor.borrow();
        for boundary in cache.body_end_boundaries.iter().rev() {
            if boundary
                .accepts_names
                .iter()
                .any(|accepted| accepted.eq_ignore_ascii_case("footnote"))
            {
                return false;
            }
            if !boundary.confined
                && boundary
                    .accepts_names
                    .iter()
                    .any(|accepted| accepted.eq_ignore_ascii_case(bare))
            {
                return true;
            }
        }
        false
    }

    pub(crate) fn at_body_end_boundary(&self) -> bool
    where
        'r: 't,
    {
        self.at_body_end_boundary_in(false, false)
    }

    pub(crate) fn at_hard_body_end_boundary(&self) -> bool
    where
        'r: 't,
    {
        self.at_body_end_boundary_in(false, true)
    }

    pub(crate) fn at_ancestor_body_end_boundary(&self) -> bool
    where
        'r: 't,
    {
        self.at_body_end_boundary_in(true, true)
    }

    pub(crate) fn at_enclosing_flat_pair_closer(&self, body_start_byte: usize) -> bool
    where
        'r: 't,
    {
        if self.current().token != Token::LeftBlockEnd || !self.settings().layout.legacy()
        {
            return false;
        }
        let start = self.current().span_start();
        let Some(pair) = self.wikidot_block_pair_at_closer_byte(start) else {
            return false;
        };
        matches!(
            pair.kind,
            WikidotBlockKind::Div
                | WikidotBlockKind::Note
                | WikidotBlockKind::Collapsible
        ) && pair.head_byte < body_start_byte
            && self.wikidot_pair_goes_flat(&pair)
    }

    pub(crate) fn wikidot_footnote_at_enclosing_closer(&self) -> bool
    where
        'r: 't,
    {
        if !self.in_footnote() || !self.settings().layout.legacy() {
            return false;
        }
        if self.current().token != Token::LeftBlockEnd {
            return false;
        }
        let start = self.current().span_start();
        let mut probe = self.clone();
        let Ok(name) = probe.get_end_block() else {
            return false;
        };
        wikidot_footnote_yields_enclosing_closer(self, start, &name)
    }

    fn at_body_end_boundary_in(&self, ancestors_only: bool, hard_only: bool) -> bool
    where
        'r: 't,
    {
        if self.current().token != Token::LeftBlockEnd {
            return false;
        }
        if !self.qualifying_body_end_boundary_exists(ancestors_only, hard_only) {
            return false;
        }

        let start = self.current().span_start();
        {
            let source = self.full_text().inner();
            let Some(close_found) = self.cached_close_marker(source, start) else {
                return false;
            };
            if source[start..close_found]
                .chars()
                .last()
                .is_some_and(char::is_whitespace)
            {
                return false;
            }
        }

        let mut probe = self.clone();
        let parsed_name = probe.get_end_block().ok();
        let footnote_enclosing = ancestors_only
            && self.in_footnote()
            && self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && parsed_name.as_deref().is_some_and(|name| {
                wikidot_footnote_yields_enclosing_closer(self, start, name)
            });
        let accepted = footnote_enclosing || {
            let cache = self.shared.store.cursor.borrow();
            let boundaries = footnote_shadowed_boundaries(considered_boundaries(
                &cache.body_end_boundaries,
                ancestors_only,
            ));
            boundaries
                .iter()
                .filter(|boundary| boundary_qualifies(boundary, hard_only))
                .any(|boundary| {
                    parsed_name
                        .as_deref()
                        .is_some_and(|name| boundary.accepts(name))
                })
        };
        if accepted {
            let name = parsed_name.as_deref().expect("accepted closer has name");
            let bare = name.strip_suffix('_').unwrap_or(name);
            if (bare.eq_ignore_ascii_case("row") || bare.eq_ignore_ascii_case("table"))
                && self.wikidot_list_line_table_closer_is_item_text(start)
            {
                return false;
            }
            return true;
        }
        if !self.settings().layout.legacy() {
            return false;
        }

        let ahead = self.full_text().inner().get(start..).unwrap_or("");
        let cache = self.shared.store.cursor.borrow();
        let boundaries = footnote_shadowed_boundaries(considered_boundaries(
            &cache.body_end_boundaries,
            ancestors_only,
        ));
        boundaries
            .iter()
            .filter(|boundary| boundary_qualifies(boundary, hard_only))
            .any(|boundary| {
                boundary.accepts_names.iter().any(|name| {
                    let fused = format!("[[/{name}]]]");
                    ahead
                        .get(..fused.len())
                        .is_some_and(|head| head.eq_ignore_ascii_case(&fused))
                })
            })
    }

    fn qualifying_body_end_boundary_exists(
        &self,
        ancestors_only: bool,
        hard_only: bool,
    ) -> bool {
        let cache = self.shared.store.cursor.borrow();
        considered_boundaries(&cache.body_end_boundaries, ancestors_only)
            .iter()
            .any(|boundary| boundary_qualifies(boundary, hard_only))
    }
}

fn considered_boundaries(
    boundaries: &[BodyEndBoundary],
    ancestors_only: bool,
) -> &[BodyEndBoundary] {
    if !ancestors_only {
        return boundaries;
    }
    boundaries
        .split_last()
        .map(|(_, ancestors)| ancestors)
        .unwrap_or(&[])
}

fn footnote_shadowed_boundaries(boundaries: &[BodyEndBoundary]) -> &[BodyEndBoundary] {
    for index in (0..boundaries.len()).rev() {
        if boundaries[index].accepts("footnote") {
            return &boundaries[index..];
        }
    }
    boundaries
}

pub(crate) fn wikidot_footnote_yields_enclosing_closer(
    parser: &Parser<'_, '_>,
    closer_byte: usize,
    close_name: &str,
) -> bool {
    let Some(footnote_head) = parser.wikidot_footnote_body_head_byte() else {
        return false;
    };
    let bare = close_name.strip_suffix('_').unwrap_or(close_name);
    if !wikidot_footnote_enclosing_close_kind(bare) {
        return false;
    }
    let source = parser.full_text().inner();
    if wikidot_unclosed_block_opener_before_byte(source, closer_byte, bare)
        .is_some_and(|opener_byte| opener_byte >= footnote_head)
    {
        return false;
    }
    let Some(opener_byte) =
        wikidot_unclosed_block_opener_before_byte(source, footnote_head, bare)
    else {
        return false;
    };
    if !bare.eq_ignore_ascii_case("collapsible")
        && !bare.eq_ignore_ascii_case("span")
        && !wikidot_footnote_enclosing_opener_on_prior_line(
            source,
            opener_byte,
            footnote_head,
        )
    {
        return false;
    }
    if let Some(pair) = parser.wikidot_block_pair_at_closer_byte(closer_byte) {
        return pair.head_byte == opener_byte
            && wikidot_pair_accepts_close_name(&pair, bare)
            && parser.wikidot_pair_goes_flat(&pair);
    }
    parser
        .wikidot_block_pair_at_head_byte(opener_byte)
        .is_none_or(|pair| {
            pair.head_byte == opener_byte
                && wikidot_pair_accepts_close_name(&pair, bare)
                && parser.wikidot_pair_goes_flat(&pair)
        })
}

fn wikidot_footnote_enclosing_opener_on_prior_line(
    source: &str,
    opener_byte: usize,
    footnote_head: usize,
) -> bool {
    let line_start = source[..opener_byte]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_end = source[opener_byte..]
        .find(['\n', '\r'])
        .map_or(source.len(), |index| opener_byte + index);
    footnote_head >= line_end && opener_byte >= line_start
}

fn wikidot_footnote_enclosing_close_kind(bare: &str) -> bool {
    bare.eq_ignore_ascii_case("div")
        || bare.eq_ignore_ascii_case("collapsible")
        || bare.eq_ignore_ascii_case("note")
        || bare.eq_ignore_ascii_case("span")
        || bare == "="
}

fn wikidot_unclosed_block_opener_before_byte(
    source: &str,
    before: usize,
    name: &str,
) -> Option<usize> {
    let region = source.get(..before)?;
    let open = format!("[[{name}");
    let close = format!("[[/{name}");
    let open_bytes = open.as_bytes();
    let close_bytes = close.as_bytes();
    let bytes = region.as_bytes();
    let mut depth = 0i32;
    let mut last_open: Option<usize> = None;
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes
            .get(pos..)
            .is_some_and(|tail| tail.len() >= close_bytes.len())
            && bytes[pos..pos + close_bytes.len()].eq_ignore_ascii_case(close_bytes)
        {
            depth -= 1;
            pos += close_bytes.len();
            continue;
        }
        if bytes
            .get(pos..)
            .is_some_and(|tail| tail.len() >= open_bytes.len())
            && bytes[pos..pos + open_bytes.len()].eq_ignore_ascii_case(open_bytes)
            && bytes
                .get(pos + open_bytes.len())
                .is_none_or(|next| !next.is_ascii_alphanumeric())
        {
            depth += 1;
            if depth > 0 {
                last_open = Some(pos);
            }
            pos += open_bytes.len();
            continue;
        }
        pos += 1;
    }
    if depth > 0 { last_open } else { None }
}

fn wikidot_pair_accepts_close_name(pair: &WikidotBlockPair, bare: &str) -> bool {
    match pair.kind {
        WikidotBlockKind::Div => bare.eq_ignore_ascii_case("div") || bare == "=",
        WikidotBlockKind::Collapsible => bare.eq_ignore_ascii_case("collapsible"),
        WikidotBlockKind::Note => bare.eq_ignore_ascii_case("note"),
        WikidotBlockKind::AlignCenter
        | WikidotBlockKind::AlignRight
        | WikidotBlockKind::AlignLeft
        | WikidotBlockKind::AlignJustify => bare == "=",
        _ => false,
    }
}

fn boundary_qualifies(boundary: &BodyEndBoundary, hard_only: bool) -> bool {
    !boundary.confined && (!hard_only || boundary.hard)
}

impl BodyEndBoundary {
    fn accepts(&self, name: &str) -> bool {
        self.accepts_names.iter().any(|item| {
            if self.footnote_case_exact && *item == "footnote" {
                name == *item
            } else {
                name.eq_ignore_ascii_case(item)
            }
        })
    }
}

impl<'r, 't> Parser<'r, 't> {
    pub(crate) fn at_wikidot_row_absorb_div_close(&self) -> bool
    where
        'r: 't,
    {
        if self.current().token != Token::LeftBlockEnd
            || !self.wikidot_row_absorb_div_close()
        {
            return false;
        }
        let mut probe = self.clone();
        if probe.step().is_err() {
            return false;
        }
        let mut name = String::new();
        loop {
            match probe.current().token {
                Token::RightBlock => break,
                Token::InputEnd | Token::ParagraphBreak | Token::RightLink => {
                    return false;
                }
                _ => {
                    name.push_str(probe.token_slice(probe.current()));
                    if probe.step().is_err() {
                        return false;
                    }
                }
            }
        }
        name.eq_ignore_ascii_case("div")
    }

    pub(crate) fn wikidot_row_absorb_stray_break_run(
        &self,
    ) -> Option<WikidotRowAbsorbStrayRun>
    where
        'r: 't,
    {
        if !matches!(
            self.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            return None;
        }
        if !self.wikidot_row_absorb_div_close() {
            return None;
        }
        let mut probe = self.clone();
        while matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            if probe.step().is_err() {
                return None;
            }
        }
        if !probe.at_wikidot_row_absorb_div_close() {
            return None;
        }
        probe.step().ok();
        loop {
            match probe.current().token {
                Token::RightBlock => {
                    probe.step().ok();
                    break;
                }
                Token::InputEnd | Token::ParagraphBreak | Token::RightLink => {
                    unreachable!("row-absorb div close already verified RightBlock");
                }
                _ => {
                    if probe.step().is_err() {
                        unreachable!();
                    }
                }
            }
        }
        while probe.current().token == Token::Whitespace {
            if probe.step().is_err() {
                return None;
            }
        }
        if probe.current().token == Token::InputEnd {
            return None;
        }
        Some(
            if matches!(
                probe.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                WikidotRowAbsorbStrayRun::BareLine
            } else {
                WikidotRowAbsorbStrayRun::TrailingContent
            },
        )
    }

    /// Whether the break at the current token precedes an absorbed div
    /// closer that is itself followed by an enclosing-body closer line:
    /// consecutive closer lines share no break in live, so this break
    /// vanishes.
    pub(crate) fn wikidot_row_absorb_break_before_closer_line(&self) -> bool
    where
        'r: 't,
    {
        if self.current().token != Token::LineBreak {
            return false;
        }
        let mut probe = self.clone();
        if probe.step().is_err() {
            return false;
        }
        if !probe.at_wikidot_row_absorb_div_close() {
            return false;
        }
        probe.step().ok();
        loop {
            match probe.current().token {
                Token::RightBlock => {
                    probe.step().ok();
                    break;
                }
                Token::InputEnd | Token::ParagraphBreak | Token::RightLink => {
                    unreachable!("break row-absorb close already verified RightBlock");
                }
                _ => {
                    if probe.step().is_err() {
                        unreachable!();
                    }
                }
            }
        }
        while probe.current().token == Token::LineBreak {
            if probe.step().is_err() {
                return false;
            }
        }
        if probe.current().token != Token::LeftBlockEnd {
            return false;
        }
        let mut end = probe.clone();
        let Ok(name) = end.get_end_block() else {
            return false;
        };
        self.body_end_boundary_accepts(name.strip_suffix('_').unwrap_or(name.as_ref()))
    }
}

#[cfg(test)]
mod targeted_body_end_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn body_end_probe_methods_cover_empty_and_malformed_states() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "",
            "x",
            "[[/div]]",
            "[[/cell]]",
            "[[/hcell]]",
            "[[/footnote]]",
            "[[/div]]\n[[/div]]",
            "\n\n",
            "\n x",
            "[[/div]] trailing",
            "[[/row]]",
            "[[div]]\n> x\n[[/div]]",
            "[[footnote]]x[[/footnote]]",
            "[[table]]\n[[row]]\n[[cell]]x[[/cell]]\n[[/row]]\n[[/table]]",
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let pos = parser.current().span_start();
                let _ = parser.wikidot_ancestor_boundary_accepts("div");
                let _ = parser.wikidot_table_wrapped_by_flat_block();
                let _ = parser.wikidot_ancestor_boundary_accepts_table_cell_end();
                let _ = parser.wikidot_stack_accepts_table_cell_end();
                let _ = parser.wikidot_footnote_at_enclosing_closer();
                let _ = parser.at_ancestor_body_end_boundary();
                let _ = parser.at_body_end_boundary();
                let _ = parser.at_wikidot_row_absorb_div_close();
                let _ = parser.wikidot_row_absorb_stray_break_run();
                let _ = parser.wikidot_row_absorb_break_before_closer_line();
                let _ = parser.at_enclosing_flat_pair_closer(0);
                let _ = parser.at_enclosing_flat_pair_closer(100);
                let _ = wikidot_footnote_yields_enclosing_closer(&parser, pos, "div");
                let _ =
                    wikidot_footnote_yields_enclosing_closer(&parser, pos, "footnote");
                let _ = wikidot_footnote_yields_enclosing_closer(&parser, pos, "span");
                if parser.current().token == Token::InputEnd {
                    break;
                }
                parser.step().expect("advance");
            }
        }
    }

    #[test]
    fn body_end_row_table_list_closer_and_truncated_probes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("* \u{5b}\u{5b}/row]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.push_body_end_boundary(&["row"], false);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("step to row closer");
        }
        assert!(!parser.at_body_end_boundary());

        let tokenization = crate::tokenize("\u{5b}\u{5b}/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.push_body_end_boundary(&["div"], false);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("step to div closer");
        }
        assert!(parser.at_body_end_boundary());

        let base = crate::tokenize("\u{5b}\u{5b}/");
        let tokenization = base.with_tokens(base.tokens()[..2].to_vec());
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("left block end");
        parser.set_wikidot_row_absorb_div_close(true);
        assert!(!parser.at_wikidot_row_absorb_div_close());

        let base = crate::tokenize("\u{5b}\u{5b}/div");
        let tokenization = base.with_tokens(base.tokens()[..3].to_vec());
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("left block end");
        parser.set_wikidot_row_absorb_div_close(true);
        assert!(!parser.at_wikidot_row_absorb_div_close());

        let base = crate::tokenize("\n");
        let tokenization = base.with_tokens(base.tokens()[..2].to_vec());
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("line break");
        parser.set_wikidot_row_absorb_div_close(true);
        assert!(parser.wikidot_row_absorb_stray_break_run().is_none());
        assert!(!parser.wikidot_row_absorb_break_before_closer_line());

        let base = crate::tokenize("\n\u{5b}\u{5b}/div]] ");
        let mut tokens = base.tokens().to_vec();
        tokens.pop();
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("line break");
        parser.set_wikidot_row_absorb_div_close(true);
        assert!(parser.wikidot_row_absorb_stray_break_run().is_none());

        let base = crate::tokenize("\n\u{5b}\u{5b}/div]]\n");
        let mut tokens = base.tokens().to_vec();
        tokens.pop();
        let tokenization = base.with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("line break");
        parser.set_wikidot_row_absorb_div_close(true);
        assert!(!parser.wikidot_row_absorb_break_before_closer_line());
    }

    #[test]
    fn pair_accepts_close_name_rejects_unlisted_block_kinds() {
        let pair = WikidotBlockPair {
            kind: WikidotBlockKind::Table,
            scored: false,
            head: 0,
            head_end: 0,
            head_byte: 0,
            closer: 0,
            closer_end: 0,
            closer_byte: 0,
            flat: false,
            exhibited: false,
            body_start_byte: 0,
        };
        assert!(!wikidot_pair_accepts_close_name(&pair, "div"));
    }

    #[test]
    fn stop_signature_ignores_depth_and_shadows_at_footnote() {
        let boundary = |names: &'static [&'static str], hard: bool, confined: bool| {
            BodyEndBoundary {
                accepts_names: names,
                hard,
                confined,
                footnote_case_exact: true,
            }
        };
        let div = boundary(&["div"], true, false);
        let soft_li = boundary(&["li"], false, false);
        let confined_ul = boundary(&["ul"], true, true);
        let shallow = BodyEndStopSignature::default().pushed(&div);
        let deep = BodyEndStopSignature::default()
            .pushed(&div)
            .pushed(&soft_li)
            .pushed(&confined_ul)
            .pushed(&div);
        assert_eq!(shallow, deep);
        let footnote = boundary(&["footnote"], true, false);
        let shadowed = deep.pushed(&footnote);
        assert_ne!(shadowed, deep);
        assert_eq!(shadowed, BodyEndStopSignature::default().pushed(&footnote));
        let mut inexact = footnote;
        inexact.footnote_case_exact = false;
        assert_ne!(shadowed, BodyEndStopSignature::default().pushed(&inexact));
    }

    #[test]
    fn row_absorb_returns_none_and_false_on_unclosed_div_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\n[[/div\n\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_wikidot_row_absorb_div_close(true);
        assert!(parser.wikidot_row_absorb_stray_break_run().is_none());
        assert!(!parser.wikidot_row_absorb_break_before_closer_line());
    }
}
