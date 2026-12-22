/*
 * work.rs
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

use std::cell::Cell;

thread_local! {
    static WORK_UNITS: Cell<usize> = const { Cell::new(0) };
    static INPUT_BYTES: Cell<usize> = const { Cell::new(0) };
}

pub fn reset_work() {
    WORK_UNITS.with(|units| units.set(0));
    INPUT_BYTES.with(|bytes| bytes.set(0));
}

pub fn work_units() -> usize {
    WORK_UNITS.with(Cell::get)
}

pub fn input_bytes() -> usize {
    INPUT_BYTES.with(Cell::get)
}

pub fn work_within_linear_bound(factor: usize, slack: usize) -> bool {
    work_units() <= input_bytes().saturating_mul(factor).saturating_add(slack)
}

pub fn work_within_quadratic_bound(inverse_factor: usize, slack: usize) -> bool {
    let input = input_bytes();
    work_units().saturating_mul(inverse_factor)
        <= input.saturating_mul(input).saturating_add(slack)
}

#[cfg(any(test, feature = "test-support"))]
#[inline]
pub fn record_work(units: usize) {
    WORK_UNITS.with(|counter| counter.set(counter.get().saturating_add(units)));
}

#[cfg(not(any(test, feature = "test-support")))]
#[inline]
pub fn record_work(_units: usize) {}

#[cfg(any(test, feature = "test-support"))]
#[inline]
pub fn record_work_units(units: usize) {
    record_work(units);
}

#[cfg(any(test, feature = "test-support"))]
#[inline]
pub fn observe_input(bytes: usize) {
    INPUT_BYTES.with(|counter| counter.set(counter.get().max(bytes)));
}

#[cfg(not(any(test, feature = "test-support")))]
#[inline]
pub fn observe_input(_bytes: usize) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_include_slack_and_account_for_the_largest_input() {
        reset_work();
        observe_input(4);
        observe_input(2);
        record_work_units(8);
        record_work(1);
        assert!(!work_within_linear_bound(2, 0));
        assert!(work_within_linear_bound(2, 1));
        assert!(!work_within_quadratic_bound(2, 1));
        assert!(work_within_quadratic_bound(2, 2));
        record_work_units(usize::MAX);
        assert_eq!(work_units(), usize::MAX);
        reset_work();
        assert_eq!((input_bytes(), work_units()), (0, 0));
    }
}
