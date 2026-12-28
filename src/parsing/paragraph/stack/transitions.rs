/*
 * parsing/paragraph/stack/transitions.rs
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

use super::*;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum StashBrState {
    #[default]
    Unarmed,
    Armed,
    AfterBlank,
}

impl StashBrState {
    pub(crate) fn note_blank(&mut self) {
        if *self == Self::Armed {
            *self = Self::AfterBlank;
        }
    }

    pub(crate) fn take_needs_leading_break(&mut self) -> bool {
        std::mem::take(self) == Self::AfterBlank
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NextParagraphLeadingBr {
    pub(crate) math: bool,
    pub(crate) toc: bool,
    pub(crate) quote_boundary: bool,
}

impl NextParagraphLeadingBr {
    pub(crate) fn take_any(&mut self) -> bool {
        let triggered = self.math || self.toc || self.quote_boundary;
        *self = Self::default();
        triggered
    }

    pub(crate) fn take_quote_boundary(&mut self) -> bool {
        std::mem::take(&mut self.quote_boundary)
    }
}

#[derive(Debug, Default)]
pub(crate) struct SuppressionSeamState<'t> {
    pub(crate) pending: Vec<Element<'t>>,
    pub(crate) dropped_post_list_break: bool,
    pub(crate) keep_post_list_break: bool,
    pub(crate) keep_pending_unwrap: bool,
    pub(crate) wrap_paragraph: bool,
}

impl<'t> SuppressionSeamState<'t> {
    pub(crate) fn push(&mut self, element: Element<'t>) {
        self.pending.push(element);
    }

    pub(crate) fn append_from(&mut self, elements: &mut Vec<Element<'t>>) {
        self.pending.append(elements);
    }

    pub(crate) fn flush_into(&mut self, target: &mut Vec<Element<'t>>) {
        target.append(&mut self.pending);
    }

    pub(crate) fn splice_at(&mut self, target: &mut Vec<Element<'t>>, index: usize) {
        target.splice(index..index, self.pending.drain(..));
    }

    pub(crate) fn flush_before_trailing_breaks(
        &mut self,
        run: &mut Vec<Element<'t>>,
        finished: &mut Vec<Element<'t>>,
    ) {
        if run.is_empty() {
            finished.append(&mut self.pending);
        } else {
            let index = run
                .iter()
                .rposition(|element| *element != Element::LineBreak)
                .map_or(0, |index| index + 1);
            run.splice(index..index, self.pending.drain(..));
        }
    }

    pub(crate) fn take_dropped_post_list_break(&mut self) -> bool {
        std::mem::take(&mut self.dropped_post_list_break)
    }

    pub(crate) fn take_keep_post_list_break(&mut self) -> bool {
        std::mem::take(&mut self.keep_post_list_break)
    }

    pub(crate) fn take_wrap_paragraph(&mut self) -> bool {
        std::mem::take(&mut self.wrap_paragraph)
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LiteralDivRunState {
    pub(crate) line: bool,
    pub(crate) wrap_enabled: bool,
    pub(crate) range: Option<(usize, usize)>,
    pub(crate) bare: bool,
    pub(crate) pending: bool,
    pub(crate) next_joined: bool,
}

impl LiteralDivRunState {
    pub(crate) fn mark_line(&mut self) {
        self.line = true;
    }

    pub(crate) fn clear_line(&mut self) {
        self.line = false;
    }

    pub(crate) fn enable_wrap(&mut self) {
        self.wrap_enabled = true;
    }

    pub(crate) fn note_pending(&mut self) {
        if self.wrap_enabled {
            self.pending = true;
        }
    }

    pub(crate) fn take_pending(&mut self) -> bool {
        std::mem::take(&mut self.pending)
    }

    pub(crate) fn clear_pending(&mut self) {
        self.pending = false;
    }

    pub(crate) fn take_closable_range(
        &mut self,
        joined_to_div: bool,
        finished_len: usize,
    ) -> Option<(usize, usize)> {
        if !self.wrap_enabled {
            return None;
        }
        let (start, end) = self.range.take()?;
        let bare = std::mem::take(&mut self.bare);
        if bare || joined_to_div || start >= end || end > finished_len {
            return None;
        }
        Some((start, end))
    }

    pub(crate) fn shift_before(&mut self, removed: usize) {
        if let Some((start, end)) = &mut self.range {
            if removed < *start {
                *start -= 1;
                *end -= 1;
            } else if removed < *end {
                *end -= 1;
            }
        }
    }

    pub(crate) fn adjust_after_unwrap(&mut self, index: usize, count: usize) {
        if let Some((start, end)) = &mut self.range {
            let delta = count as isize - 1;
            if *start > index {
                *start = start.saturating_add_signed(delta);
                *end = end.saturating_add_signed(delta);
            } else if *end > index {
                *end = end.saturating_add_signed(delta);
            }
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CurrentRunLifecycle {
    pub(crate) unwrapped: bool,
    pub(crate) has_discarded_control: bool,
    pub(crate) has_empty_line_control: bool,
    pub(crate) complete_raw_line_occupied: bool,
    pub(crate) complete_raw_run_after_block: bool,
    pub(crate) demoted_comment_break: bool,
    pub(crate) pending_unwrapped_separator: bool,
    pub(crate) unwrapped_after_block_line: bool,
    pub(crate) footnote_joined_math_break: bool,
    pub(crate) literal_iftags_line: bool,
    pub(crate) embed_error_residual: bool,
    pub(crate) trim_unwrapped_trailing_line_break: bool,
    pub(crate) suppress_next_line_break: bool,
    pub(crate) underscore_break_before_pre_break_line: bool,
}

impl CurrentRunLifecycle {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_div_range_shift_and_unwrap_adjustments() {
        let mut state = LiteralDivRunState {
            range: Some((3, 6)),
            ..LiteralDivRunState::default()
        };
        state.shift_before(2);
        assert_eq!(state.range, Some((2, 5)));
        state.shift_before(3);
        assert_eq!(state.range, Some((2, 4)));
        state.shift_before(9);
        assert_eq!(state.range, Some((2, 4)));

        let mut state = LiteralDivRunState {
            range: Some((2, 6)),
            ..LiteralDivRunState::default()
        };
        state.adjust_after_unwrap(1, 3);
        assert_eq!(state.range, Some((4, 8)));
        state.adjust_after_unwrap(4, 2);
        assert_eq!(state.range, Some((4, 9)));
        state.adjust_after_unwrap(4, 1);
        assert_eq!(state.range, Some((4, 9)));

        let mut untouched = LiteralDivRunState {
            range: Some((2, 5)),
            ..LiteralDivRunState::default()
        };
        untouched.adjust_after_unwrap(5, 3);
        assert_eq!(untouched.range, Some((2, 5)));
    }
}
