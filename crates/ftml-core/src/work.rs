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
    static BUDGET: Cell<Budget> = const { Cell::new(Budget::UNLIMITED) };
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Exhaustion {
    InputTooLarge,
    WorkBudgetExceeded,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Budget {
    active: bool,
    metered: bool,
    bytes: usize,
    remaining: u64,
    failure: Option<Exhaustion>,
}

impl Budget {
    const UNLIMITED: Self = Self {
        active: false,
        metered: false,
        bytes: usize::MAX,
        remaining: u64::MAX,
        failure: None,
    };

    fn current() -> Self {
        BUDGET.get()
    }

    fn charge(&mut self, units: u64) {
        match self.remaining.checked_sub(units) {
            Some(left) => self.remaining = left,
            None => {
                self.remaining = 0;
                self.failure.get_or_insert(Exhaustion::WorkBudgetExceeded);
            }
        }
    }

    fn run<T>(self, f: impl FnOnce() -> T) -> (T, Self) {
        struct Restore(Budget);
        impl Drop for Restore {
            fn drop(&mut self) {
                BUDGET.set(self.0);
            }
        }
        let _restore = Restore(BUDGET.replace(self));
        (f(), Self::current())
    }
}

#[derive(Debug)]
pub struct WorkerOutput<T> {
    value: T,
    spent: u64,
    failure: Option<Exhaustion>,
    diagnostics: usize,
}

impl<T> WorkerOutput<T> {
    pub fn finish(self) -> T {
        let mut current = Budget::current();
        if current.active {
            if current.metered {
                current.charge(self.spent);
            }
            if let Some(error) = self.failure {
                current.failure.get_or_insert(error);
            }
            BUDGET.set(current);
        }
        diagnostic_work(self.diagnostics);
        self.value
    }
}

pub fn worker<T>(f: impl FnOnce() -> T) -> impl FnOnce() -> WorkerOutput<T> {
    let start = Budget::current();
    move || {
        let diag_before = work_units();
        let (value, end) = start.run(f);
        WorkerOutput {
            value,
            spent: start.remaining.saturating_sub(end.remaining),
            failure: end.failure,
            diagnostics: work_units().saturating_sub(diag_before),
        }
    }
}

pub fn with_limits<T>(
    bytes: Option<usize>,
    units: Option<u64>,
    f: impl FnOnce() -> T,
) -> Result<T, Exhaustion> {
    let mut parent = Budget::current();
    let budget = Budget {
        active: true,
        metered: parent.metered || units.is_some(),
        bytes: bytes.unwrap_or(usize::MAX).min(parent.bytes),
        remaining: units.unwrap_or(u64::MAX).min(parent.remaining),
        failure: parent.failure,
    };
    let (value, final_budget) = budget.run(f);
    if parent.active {
        parent.charge(budget.remaining - final_budget.remaining);
        parent.failure = final_budget.failure;
        BUDGET.set(parent);
    }
    match final_budget.failure {
        Some(error) => Err(error),
        None => Ok(value),
    }
}

pub fn exhaustion() -> Option<Exhaustion> {
    Budget::current().failure
}

pub fn metered() -> bool {
    Budget::current().metered
}

pub fn measure<T>(f: impl FnOnce() -> T) -> (T, u64) {
    let mut budget = Budget::current();
    budget.metered = true;
    let (result, end) = budget.run(f);
    let spent = budget.remaining - end.remaining;
    charge(spent);
    if let Some(error) = end.failure {
        let mut current = Budget::current();
        current.failure = Some(error);
        BUDGET.set(current);
    }
    (result, spent)
}

pub fn charge(units: u64) {
    let mut budget = Budget::current();
    if budget.metered {
        budget.charge(units);
        BUDGET.set(budget);
    }
}

fn diagnostic_work(units: usize) {
    WORK_UNITS.with(|counter| counter.set(counter.get().saturating_add(units)));
}

#[inline]
pub fn record_work(units: usize) {
    diagnostic_work(units);
    charge(units as u64);
}

#[inline]
pub fn record_work_units(units: usize) {
    record_work(units);
}

#[inline]
pub fn observe_input(bytes: usize) {
    INPUT_BYTES.with(|counter| counter.set(counter.get().max(bytes)));
    let mut budget = Budget::current();
    if bytes > budget.bytes {
        budget.failure.get_or_insert(Exhaustion::InputTooLarge);
        BUDGET.set(budget);
    }
}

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

    #[test]
    fn diagnostics_cannot_reset_or_consume_the_operation_budget() {
        assert_eq!(
            with_limits(Some(4), Some(7), || {
                observe_input(4);
                record_work(3);
                reset_work();
                assert_eq!(work_units(), 0);
                std::thread::spawn(worker(|| record_work(4)))
                    .join()
                    .unwrap()
                    .finish();
                assert_eq!(work_units(), 4);
                assert_eq!(exhaustion(), None);
                record_work(1);
                assert_eq!(exhaustion(), Some(Exhaustion::WorkBudgetExceeded));
                observe_input(5);
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(
            with_limits(Some(4), Some(7), || {
                observe_input(4);
                record_work(7);
            }),
            Ok(())
        );
    }

    #[test]
    fn nested_limits_and_checked_arithmetic() {
        assert_eq!(
            with_limits(None, Some(u64::MAX), || {
                charge(u64::MAX);
                assert_eq!(exhaustion(), None);
                charge(1);
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(
            with_limits(Some(3), Some(6), || {
                let (_, cost) = measure(|| record_work(2));
                assert_eq!(cost, 2);
                assert_eq!(with_limits(None, Some(99), || record_work(4)), Ok(()));
                assert_eq!(
                    with_limits(None, None, || record_work(1)),
                    Err(Exhaustion::WorkBudgetExceeded)
                );
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(
            with_limits(Some(3), None, || {
                let _ = with_limits(Some(4), None, || observe_input(4));
            }),
            Err(Exhaustion::InputTooLarge)
        );
        let _ = std::panic::catch_unwind(|| {
            with_limits(None, Some(0), || {
                record_work(1);
                panic!("cancel operation");
            })
        });
        assert_eq!(exhaustion(), None);
        assert!(!metered());
    }

    #[test]
    fn worker_finish_preserves_intervening_charges_and_failures() {
        assert_eq!(
            with_limits(None, Some(1), || {
                let worker = worker(|| ());
                record_work(2);
                worker().finish();
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(
            with_limits(Some(2), Some(5), || {
                let worker = worker(|| record_work(3));
                record_work(2);
                worker().finish();
                assert_eq!(exhaustion(), None);
                record_work(1);
            }),
            Err(Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(
            with_limits(Some(2), Some(5), || {
                let worker = worker(|| observe_input(3));
                worker().finish();
            }),
            Err(Exhaustion::InputTooLarge)
        );
    }
}
