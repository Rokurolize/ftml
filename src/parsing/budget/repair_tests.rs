/*
 * parsing/budget/repair_tests.rs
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
use crate::layout::Layout;
use crate::settings::WikitextMode;
use crate::tokenize;

fn assert_budget_exceeded(outcome: &ParseOutcome<SyntaxTree<'_>>, source: &str) {
    assert_eq!(outcome.errors().len(), 1);
    let error = &outcome.errors()[0];
    assert_eq!(error.kind(), ParseErrorKind::WorkBudgetExceeded);
    assert_eq!(error.token(), Token::InputStart);
    assert_eq!(error.span(), 0..0);
    let tree = outcome.value();
    assert_eq!(tree.wikitext_len, source.len());
    assert_eq!(tree.elements, [Element::LiteralText(Cow::Borrowed(source))]);
}

#[test]
fn bracket_run_comment_probe_exhaustion_does_not_panic() {
    let source = "[[[!--]]";
    let page = PageInfo::dummy();
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    settings.max_work_units = Some(24);
    assert_budget_exceeded(&parse(&tokenize(source), &page, &settings), source);
    assert_budget_exceeded(&parse_owned(tokenize(source), &page, &settings), source);
}

#[test]
fn bracket_run_probes_stop_cleanly_across_every_budget_limit() {
    let page = PageInfo {
        tags: vec!["a".into()],
        ..PageInfo::dummy()
    };
    let inputs = ["[[[!--]]", "[[[[iftags +a]]x[[/iftags]]"];
    for layout in [Layout::Wikijump, Layout::Wikidot] {
        for source in inputs {
            let mut settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            settings.max_work_units = Some(u64::MAX);
            work::reset_work();
            let _ = parse(&tokenize(source), &page, &settings);
            let parse_cost = work::work_units() as u64;
            assert!(parse_cost > 0);
            for limit in 0..=parse_cost {
                settings.max_work_units = Some(limit);
                let borrowed = parse(&tokenize(source), &page, &settings);
                let owned = parse_owned(tokenize(source), &page, &settings);
                if limit < parse_cost {
                    assert_budget_exceeded(&borrowed, source);
                    assert_budget_exceeded(&owned, source);
                } else {
                    assert!(
                        borrowed
                            .errors()
                            .iter()
                            .all(|e| e.kind() != ParseErrorKind::WorkBudgetExceeded)
                    );
                    assert!(
                        owned
                            .errors()
                            .iter()
                            .all(|e| e.kind() != ParseErrorKind::WorkBudgetExceeded)
                    );
                }
            }

            settings.max_work_units = Some(u64::MAX);
            work::reset_work();
            let _ = preprocess_and_parse(source, &page, &settings);
            let preproc_cost = work::work_units() as u64;
            assert!(preproc_cost > 0);
            for limit in 0..=preproc_cost {
                settings.max_work_units = Some(limit);
                let outcome = preprocess_and_parse(source, &page, &settings);
                if limit < preproc_cost {
                    assert_budget_exceeded(&outcome, source);
                } else {
                    assert!(
                        outcome
                            .errors()
                            .iter()
                            .all(|e| e.kind() != ParseErrorKind::WorkBudgetExceeded)
                    );
                }
            }
        }
    }
}
