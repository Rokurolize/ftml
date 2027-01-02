/*
 * parsing/paragraph/tests.rs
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

use super::stack::{
    CurrentRunLifecycle, ExplicitPreState, LiteralDivRunState, NextParagraphLeadingBr,
    StashBrState, SuppressionSeamState, wikidot_run_is_lone_literal_div_close,
};
use super::*;
use crate::data::PageInfo;
use crate::delayed::DelayedElement;
use crate::layout::Layout;
use crate::render::{Render, html::HtmlRender};
use crate::settings::{WikitextMode, WikitextSettings};
use crate::tree::{
    Alignment, FileSource, FloatAlignment, ImageSource, Table, TableCell, TableRow,
    TableType,
};
use std::cell::RefCell;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind};

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    crate::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = crate::tokenize(&source);
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn non_paragraph_safe_multiple_elements_do_not_reserve_current_paragraph() {
    let mut stack = ParagraphStack::new();
    push_elements(
        &mut stack,
        Elements::Multiple(vec![Element::HorizontalRule, Element::HorizontalRule]),
        false,
        false,
    );

    assert_eq!(stack.current_capacity(), 0);
}

#[test]
fn empty_non_paragraph_safe_result_unwraps_pending_content() {
    let mut stack = ParagraphStack::new();
    stack.push_element(text!("alpha"), true);
    stack.push_element(Element::LineBreak, true);

    push_elements(&mut stack, Elements::None, false, false);

    assert_eq!(
        stack.into_elements(),
        vec![text!("alpha"), Element::LineBreak],
    );
}

#[test]
fn hidden_boundary_propagates_a_mismatched_child_close_error() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("plain");
    let parser = Parser::new(&tokenization, &page_info, &settings);
    let finished =
        finish_hidden_boundary(true, parser.make_err(ParseErrorKind::BlockExpectedEnd))
            .unwrap();
    let error = parser.make_err(ParseErrorKind::BlockExpectedEnd);
    let propagated = finish_hidden_boundary(false, error).unwrap_err();

    assert!(finished);
    assert_eq!(propagated.kind(), ParseErrorKind::BlockExpectedEnd);
}

#[test]
fn utf8_multibyte_paragraph_helpers_do_not_panic() {
    // Byte 5 is a char boundary ("aaあ" = 2 + 3 bytes), while byte 4 is mid-char.
    assert!(!wikidot_note_head_eaten_by_scored_anchor(
        "[[note]]\naaあ",
        0
    ));
    assert!(!wikidot_note_head_eaten_by_scored_anchor(
        "[[note]]\na😀",
        0
    ));
    // Byte 6 is a char boundary ("aaaあ" = 3 + 3 bytes), while byte 5 is mid-char.
    assert!(wikidot_scored_explicit_list_span_end("aaaあ").is_none());
    assert!(wikidot_scored_explicit_list_span_end("aa😀").is_none());
    let html = render_wikidot("[[note]]\naaあ\n[[/note]]\n\naaaあ");
    assert!(html.contains("aaあ"));
}

fn paragraph<'t>(elements: Vec<Element<'t>>) -> Element<'t> {
    Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        elements,
        AttributeMap::new(),
    )))
}

#[test]
fn pop_line_break_removes_trailing_break_before_finishing() {
    let mut stack = ParagraphStack::new();

    stack.push_element(text!("alpha"), true);
    stack.push_element(Element::LineBreak, true);
    stack.pop_line_break();

    assert_eq!(stack.into_elements(), vec![paragraph(vec![text!("alpha")])]);
}

#[test]
fn non_paragraph_safe_elements_finish_pending_paragraph() {
    let mut stack = ParagraphStack::new();

    stack.push_element(text!("alpha"), true);
    stack.push_element(Element::HorizontalRule, false);

    assert_eq!(
        stack.into_elements(),
        vec![paragraph(vec![text!("alpha")]), Element::HorizontalRule],
    );
}

#[test]
fn an_empty_unsafe_construct_can_leave_the_current_paragraph_unwrapped() {
    let mut stack = ParagraphStack::new();
    stack.push_element(text!("alpha"), true);
    stack.push_element(Element::LineBreak, true);
    stack.mark_current_unwrapped();

    assert_eq!(
        stack.into_elements(),
        vec![text!("alpha"), Element::LineBreak],
    );
}

#[test]
fn an_empty_unsafe_construct_does_not_unwrap_future_content() {
    let mut stack = ParagraphStack::new();
    stack.mark_current_unwrapped();
    stack.push_element(text!("alpha"), true);

    assert_eq!(stack.into_elements(), vec![paragraph(vec![text!("alpha")])]);
}

#[test]
fn paragraph_safe_elements_adopt_vectors_and_skip_empty_leading_breaks() {
    let mut stack = ParagraphStack::new();

    stack.push_paragraph_safe_elements(vec![
        Element::LineBreak,
        text!("alpha"),
        Element::LineBreak,
    ]);

    assert_eq!(
        stack.into_elements(),
        vec![paragraph(vec![text!("alpha"), Element::LineBreak])],
    );
}

#[test]
fn paragraph_safe_elements_ignore_all_leading_breaks() {
    let mut stack = ParagraphStack::new();

    stack.push_paragraph_safe_elements(vec![Element::LineBreak, Element::LineBreak]);

    assert_eq!(stack.into_elements(), Vec::<Element>::new());
}

#[test]
fn paragraph_safe_elements_append_to_existing_paragraph() {
    let mut stack = ParagraphStack::new();

    stack.push_element(text!("alpha"), true);
    stack.push_paragraph_safe_elements(vec![Element::LineBreak, text!("beta")]);

    assert_eq!(
        stack.into_elements(),
        vec![paragraph(vec![
            text!("alpha"),
            Element::LineBreak,
            text!("beta"),
        ])],
    );
}

#[test]
fn empty_inline_construct_space_is_trimmed_before_break_or_paragraph_end() {
    let mut before_break = ParagraphStack::new();
    before_break.push_element(text!("alpha"), true);
    before_break.push_element(text!(" "), true);
    before_break.push_element(Element::LineBreak, true);
    before_break.push_element(text!("beta"), true);
    assert_eq!(
        before_break.into_elements(),
        vec![paragraph(vec![
            text!("alpha"),
            Element::LineBreak,
            text!("beta"),
        ])],
    );

    let mut at_end = ParagraphStack::new();
    at_end.push_element(text!("alpha"), true);
    at_end.push_element(text!(" "), true);
    assert_eq!(
        at_end.into_elements(),
        vec![paragraph(vec![text!("alpha")])],
    );
}

#[test]
fn discarded_control_trims_surrounding_spaces_but_preserves_a_line_break() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.mark_wikidot_invisible_line_occupancy();
    stack.push_element(text!(" "), true);
    stack.push_element(Element::LineBreak, true);
    stack.push_element(text!("omega"), true);

    assert_eq!(
        stack.into_elements(),
        vec![paragraph(vec![Element::LineBreak, text!("omega")])],
    );

    let mut between_spaces = ParagraphStack::new_wikidot();
    between_spaces.push_element(text!("alpha"), true);
    between_spaces.push_element(text!(" "), true);
    between_spaces.mark_wikidot_invisible_line_occupancy();
    between_spaces.push_element(text!(" "), true);
    between_spaces.push_element(text!("omega"), true);

    assert_eq!(
        between_spaces.into_elements(),
        vec![paragraph(vec![text!("alpha"), text!(" "), text!("omega")])],
    );
}

#[test]
fn paragraph_break_after_unwrapped_image_preserves_wikidot_separator() {
    let mut stack = ParagraphStack::new();
    stack.push_element(text!("alpha"), true);
    stack.current_run.unwrapped = true;
    stack.end_paragraph_at_break();
    stack.push_element(text!("beta"), true);

    assert_eq!(
        stack.into_elements(),
        vec![text!("alpha"), text!(" "), paragraph(vec![text!("beta")])],
    );
}

#[test]
fn paragraph_break_after_lone_literal_div_closer_uses_newline_separator() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.push_element(text!("[[/"), true);
    stack.push_element(text!("div"), true);
    stack.push_element(text!("]]"), true);
    stack.current_run.unwrapped = true;
    stack.end_paragraph_at_break();
    stack.push_element(text!("post"), true);

    assert_eq!(
        stack.into_elements(),
        vec![
            text!("[[/"),
            text!("div"),
            text!("]]"),
            text!("\n"),
            paragraph(vec![text!("post")]),
        ],
    );
}

#[test]
fn paragraph_break_after_lone_literal_div_closer_keeps_space_separator_outside_wikidot() {
    let mut stack = ParagraphStack::new();
    stack.push_element(text!("[[/"), true);
    stack.push_element(text!("div"), true);
    stack.push_element(text!("]]"), true);
    stack.current_run.unwrapped = true;
    stack.end_paragraph_at_break();
    stack.push_element(text!("post"), true);

    assert_eq!(
        stack.into_elements(),
        vec![
            text!("[[/"),
            text!("div"),
            text!("]]"),
            text!(" "),
            paragraph(vec![text!("post")]),
        ],
    );
}

#[test]
fn paragraph_break_after_visible_text_before_literal_div_closer_keeps_space_separator() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.push_element(Element::AngleRaw(cow!("caption")), true);
    stack.push_element(text!("[[/"), true);
    stack.push_element(text!("div"), true);
    stack.push_element(text!("]]"), true);
    stack.current_run.unwrapped = true;
    stack.end_paragraph_at_break();
    stack.push_element(text!("post"), true);

    assert_eq!(
        stack.into_elements(),
        vec![
            Element::AngleRaw(cow!("caption")),
            text!("[[/"),
            text!("div"),
            text!("]]"),
            text!(" "),
            paragraph(vec![text!("post")]),
        ],
    );
}

#[test]
fn lone_literal_div_close_run_tolerates_only_inert_prefix_and_trailing_breaks() {
    let seam = || Element::Delayed(DelayedElement::typography_boundary());
    assert!(wikidot_run_is_lone_literal_div_close(&[
        text!("[[/"),
        text!("div]]"),
    ]));
    assert!(wikidot_run_is_lone_literal_div_close(&[
        Element::Raw(cow!(" ")),
        text!("[[/div]]"),
        Element::LineBreak,
        seam(),
    ]));
    assert!(wikidot_run_is_lone_literal_div_close(&[
        seam(),
        text!("[[/div]]"),
    ]));
    assert!(!wikidot_run_is_lone_literal_div_close(&[
        Element::AngleRaw(cow!("caption")),
        text!("[[/div]]"),
    ]));
    assert!(!wikidot_run_is_lone_literal_div_close(&[
        text!("alpha"),
        text!("[[/div]]"),
    ]));
    assert!(!wikidot_run_is_lone_literal_div_close(&[
        Element::LineBreak
    ]));
    assert!(!wikidot_run_is_lone_literal_div_close(&[
        text!("[[/div]]"),
        text!("post"),
    ]));
}

#[test]
fn wikidot_definition_list_unwraps_adjacent_prose_with_a_break() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.push_element(text!("alpha"), true);
    stack.push_element(Element::DefinitionList(Vec::new()), false);

    assert_eq!(
        stack.into_elements(),
        vec![
            text!("alpha"),
            Element::LineBreak,
            Element::DefinitionList(Vec::new()),
        ],
    );
}

#[test]
fn footnote_after_seam_flushed_past_a_break_does_not_reopen_the_paragraph() {
    let mut stack = ParagraphStack::new_wikidot();

    stack.push_element(text!("alpha"), true);
    stack.end_paragraph_at_break();
    stack.defer_suppression_seam(
        Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
        false,
    );
    stack.end_paragraph();
    stack.push_element(Element::Footnote(0.into()), true);

    let elements = stack.into_elements();
    assert!(elements.contains(&paragraph(vec![text!("alpha")])));
    assert!(elements.contains(&paragraph(vec![Element::Footnote(0.into())])));
}

#[test]
fn stash_br_state_transitions_and_reset() {
    let mut state = StashBrState::default();
    assert_eq!(state, StashBrState::Unarmed);
    state.note_blank();
    assert_eq!(state, StashBrState::Unarmed);

    state = StashBrState::Armed;
    assert!(!state.take_needs_leading_break());
    assert_eq!(state, StashBrState::Unarmed);

    state = StashBrState::Armed;
    state.note_blank();
    assert_eq!(state, StashBrState::AfterBlank);
    assert!(state.take_needs_leading_break());
    assert_eq!(state, StashBrState::Unarmed);
}

#[test]
fn next_paragraph_leading_br_tracks_and_clears_triggers() {
    let mut flags = NextParagraphLeadingBr::default();
    assert!(!flags.take_any());
    assert!(!flags.take_quote_boundary());

    flags.math = true;
    flags.toc = true;
    flags.quote_boundary = true;
    assert!(flags.take_quote_boundary());
    assert!(!flags.take_quote_boundary());
    assert!(flags.math);
    assert!(flags.toc);

    assert!(flags.take_any());
    assert_eq!(flags, NextParagraphLeadingBr::default());
    assert!(!flags.take_any());
}

#[test]
fn suppression_seam_state_flushes_and_consumes_flags_independently() {
    let mut seams = SuppressionSeamState::default();
    let mut run = Vec::new();
    let mut finished = Vec::new();

    seams.push(text!("s1"));
    seams.flush_before_trailing_breaks(&mut run, &mut finished);
    assert_eq!(finished, vec![text!("s1")]);
    assert!(run.is_empty());

    run.push(text!("a"));
    run.push(Element::LineBreak);
    seams.push(text!("s2"));
    seams.flush_before_trailing_breaks(&mut run, &mut finished);
    assert_eq!(run, vec![text!("a"), text!("s2"), Element::LineBreak]);

    let mut target = vec![text!("x")];
    seams.push(text!("s3"));
    seams.splice_at(&mut target, 0);
    assert_eq!(target, vec![text!("s3"), text!("x")]);

    seams.dropped_post_list_break = true;
    seams.keep_post_list_break = true;
    seams.wrap_paragraph = true;
    assert!(seams.take_dropped_post_list_break());
    assert!(!seams.take_dropped_post_list_break());
    assert!(seams.keep_post_list_break);
    assert!(seams.wrap_paragraph);
    assert!(seams.take_keep_post_list_break());
    assert!(!seams.take_keep_post_list_break());
    assert!(seams.wrap_paragraph);
    assert!(seams.take_wrap_paragraph());
    assert!(!seams.take_wrap_paragraph());
}

#[test]
fn literal_div_run_state_tracks_ranges_shifts_and_close_conditions() {
    let mut run = LiteralDivRunState::default();
    run.note_pending();
    assert!(!run.take_pending());

    run.enable_wrap();
    run.note_pending();
    assert!(run.take_pending());
    assert!(!run.take_pending());

    run.range = Some((2, 5));
    run.shift_before(1);
    assert_eq!(run.range, Some((1, 4)));
    run.shift_before(2);
    assert_eq!(run.range, Some((1, 3)));
    run.adjust_after_unwrap(0, 3);
    assert_eq!(run.range, Some((3, 5)));

    run.bare = true;
    assert_eq!(run.take_closable_range(false, 10), None);
    assert!(!run.bare);
    assert_eq!(run.range, None);

    run.range = Some((1, 4));
    assert_eq!(run.take_closable_range(true, 10), None);
    run.range = Some((1, 4));
    assert_eq!(run.take_closable_range(false, 3), None);
    run.range = Some((1, 4));
    assert_eq!(run.take_closable_range(false, 4), Some((1, 4)));
    assert_eq!(run.range, None);
}

#[test]
fn explicit_pre_state_preserves_suppression_across_candidate_transitions() {
    let mut pre = ExplicitPreState::default();
    pre.arm_formed(true);
    assert!(pre.candidate);
    assert!(pre.started_line);
    assert!(pre.take_formed_for_dissolve());
    assert!(!pre.candidate);
    assert!(!pre.started_line);

    pre.arm_dissolved();
    assert!(pre.take_dissolved_for_dissolve());
    assert!(!pre.dissolved_candidate);

    pre.arm_formed(true);
    pre.arm_dissolved();
    pre.clear_candidates();
    assert_eq!(pre, ExplicitPreState::default());

    pre.suppress();
    pre.arm_formed(true);
    pre.arm_dissolved();
    assert!(!pre.take_formed_for_dissolve());
    assert!(!pre.take_dissolved_for_dissolve());
    assert!(!pre.candidate);
    assert!(!pre.started_line);
    assert!(!pre.dissolved_candidate);
    assert!(pre.suppress_dissolve);
}

#[test]
fn current_run_lifecycle_reset_clears_all_per_run_flags() {
    let mut run = CurrentRunLifecycle {
        unwrapped: true,
        has_discarded_control: true,
        complete_raw_line_occupied: true,
        complete_raw_run_after_block: true,
        demoted_comment_break: true,
        pending_unwrapped_separator: true,
        unwrapped_after_block_line: true,
        footnote_joined_math_break: true,
        literal_iftags_line: true,
        embed_error_residual: true,
        trim_unwrapped_trailing_line_break: true,
        suppress_next_line_break: true,
        underscore_break_before_pre_break_line: true,
    };
    run.reset();
    assert_eq!(run, CurrentRunLifecycle::default());
}

const OPS: &[&str] = &[
    "push-text",
    "push-line-break",
    "push-block(hr)",
    "push-footnote",
    "push-simple-table",
    "push-aligned-image",
    "push-plain-image",
    "push-explicit-list",
    "push-unsafe-break",
    "mark-empty-list-break",
    "defer-seam",
    "end-paragraph",
    "end-paragraph-at-break",
    "pop-line-break",
    "merge-adjacent-tables",
    "mark-current-unwrapped",
    "mark-next-unwrapped",
    "mark-terminal-backslash",
    "ensure-trailing-line-break",
    "mark-discarded-control",
    "mark-advanced-table-cell",
    "mark-keep-lone-break-before-list",
    "clear-paired-close-break-marks",
    "mark-post-list-follower-wrap-armed",
];

fn image(alignment: Option<FloatAlignment>) -> Element<'static> {
    Element::Image(Box::new(crate::tree::ImageElement {
        source: ImageSource::Direct(FileSource::Url("https://example.test/a.png".into())),
        link: None,
        alignment,
        attributes: AttributeMap::new(),
        target: None,
    }))
}

fn simple_table() -> Element<'static> {
    Element::Table(Box::new(Table {
        table_type: TableType::Simple,
        attributes: AttributeMap::new(),
        rows: vec![TableRow {
            attributes: AttributeMap::new(),
            cells: vec![TableCell {
                header: false,
                column_span: NonZeroU32::new(1).unwrap(),
                align: None,
                attributes: AttributeMap::new(),
                elements: vec![text!("c")],
            }],
        }],
    }))
}

fn explicit_list() -> Element<'static> {
    Element::List {
        ltype: ListType::Bullet,
        attributes: AttributeMap::new(),
        items: Box::new(Vec::new()),
        wikidot_explicit_block: true,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    }
}

fn apply(stack: &mut ParagraphStack<'static>, op: usize) {
    match op {
        0 => stack.push_element(text!("t"), true),
        1 => stack.push_element(Element::LineBreak, true),
        2 => stack.push_element(Element::HorizontalRule, false),
        3 => stack.push_element(Element::Footnote(0.into()), true),
        4 => stack.push_element(simple_table(), false),
        5 => stack.push_element(
            image(Some(FloatAlignment {
                align: Alignment::Left,
                float: false,
                recognized: true,
            })),
            true,
        ),
        6 => stack.push_element(image(None), true),
        7 => stack.push_element(explicit_list(), false),
        8 => stack.push_element(Element::LineBreak, false),
        9 => stack.mark_wikidot_empty_list_break(),
        10 => stack.defer_suppression_seam(
            Element::Delayed(DelayedElement::typography_boundary()),
            false,
        ),
        11 => stack.end_paragraph(),
        12 => stack.end_paragraph_at_break(),
        13 => stack.pop_line_break(),
        14 => stack.merge_wikidot_adjacent_simple_tables(),
        15 => stack.mark_current_unwrapped(),
        16 => stack.mark_next_unwrapped(),
        17 => stack.mark_wikidot_terminal_backslash(),
        18 => stack.ensure_wikidot_trailing_line_break(),
        19 => stack.mark_wikidot_invisible_line_occupancy(),
        20 => stack.mark_wikidot_advanced_table_cell(),
        21 => stack.mark_keep_lone_break_before_list(),
        22 => stack.clear_wikidot_paired_close_break_marks(),
        23 => stack.set_wikidot_post_list_follower_wrap_armed(true),
        _ => unreachable!("operation table and apply() disagree"),
    }
}

thread_local! {
    static LAST_PANIC: RefCell<String> = const { RefCell::new(String::new()) };
}

fn replay(wikidot: bool, ops: &[usize]) -> Option<String> {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut stack = if wikidot {
            ParagraphStack::new_wikidot()
        } else {
            ParagraphStack::new()
        };
        for &op in ops {
            apply(&mut stack, op);
        }
        let _ = stack.into_elements();
    }));
    result
        .err()
        .map(|_| LAST_PANIC.with(|m| m.borrow().clone()))
}

fn explore(
    wikidot: bool,
    prefix: &mut Vec<usize>,
    max_len: usize,
    found: &mut Vec<String>,
) {
    if prefix.len() == max_len {
        return;
    }
    for op in 0..OPS.len() {
        prefix.push(op);
        if let Some(message) = replay(wikidot, prefix) {
            let names: Vec<&str> = prefix.iter().map(|&i| OPS[i]).collect();
            found.push(format!(
                "MINIMAL-FAILURE wikidot={wikidot} ops=[{}] panic={message}",
                names.join(", ")
            ));
        } else {
            explore(wikidot, prefix, max_len, found);
        }
        prefix.pop();
    }
}

#[test]
#[ignore = "run through verification/paragraph-stack/run.sh"]
fn no_operation_order_panics_the_paragraph_stack() {
    let max_len: usize = std::env::var("FTML_STACK_OPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);

    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        LAST_PANIC.with(|m| *m.borrow_mut() = format!("{payload} at {location}"));
    }));

    let mut found = Vec::new();
    for wikidot in [false, true] {
        explore(wikidot, &mut Vec::new(), max_len, &mut found);
    }
    let _ = std::panic::take_hook();

    for line in &found {
        println!("{line}");
    }
    println!("ORDERS-BOUND max_ops={max_len} operations={}", OPS.len());
    assert!(
        found.is_empty(),
        "{} shortest failing operation orders (listed above)",
        found.len()
    );
}

#[test]
fn deflist_break_flushes_bare_run_and_trims_trailing_break() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.mark_wikidot_bare_after_explicit_list();
    stack.push_element(text!("tail"), true);
    stack.push_element(Element::LineBreak, true);
    stack.mark_wikidot_deflist_break(0);
    assert_eq!(stack.wikidot_deflist_break_at(), Some(0));

    stack.wikidot_break_post_list_run();

    assert_eq!(stack.wikidot_deflist_break_at(), None);
    assert_eq!(stack.into_elements(), vec![text!("tail")]);
}

#[test]
fn deflist_break_decrements_a_trailing_break_run() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.mark_wikidot_bare_after_explicit_list();
    stack.push_element(text!("tail"), true);
    stack.push_element(Element::LineBreaks(NonZeroU32::new(2).unwrap()), true);
    stack.mark_wikidot_deflist_break(0);

    stack.wikidot_break_post_list_run();

    assert_eq!(
        stack.into_elements(),
        vec![
            text!("tail"),
            Element::LineBreaks(NonZeroU32::new(1).unwrap()),
        ],
    );
}

#[test]
fn deflist_break_flushes_bare_run_without_trailing_break() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.mark_wikidot_bare_after_explicit_list();
    stack.push_element(text!("tail"), true);
    stack.mark_wikidot_deflist_break(0);

    stack.wikidot_break_post_list_run();

    assert_eq!(stack.into_elements(), vec![text!("tail")]);
}

#[test]
fn deflist_break_leaves_a_wrapped_run_alone() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.push_element(text!("tail"), true);
    stack.mark_wikidot_deflist_break(0);

    stack.wikidot_break_post_list_run();

    assert_eq!(stack.wikidot_deflist_break_at(), None);
    assert_eq!(stack.into_elements(), vec![paragraph(vec![text!("tail")])],);
}

#[test]
fn scored_list_break_batch_keeps_paragraph_separated_lead() {
    // A lead separated from a scored list by a paragraph break is not
    // an empty-scope lead: the break-ended batch path must leave it
    // wrapped (the drop only consumes scope-open runs).
    let html = render_wikidot("one\n\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n+ after");
    assert!(html.contains("<p>one</p>"), "{html}");
}

#[test]
fn scored_list_break_batch_keeps_text_lead() {
    // A plain text lead before a break-ended scored list batch is not
    // dropped either; live leaves it bare against the list.
    let html = render_wikidot("one\n[[ol_]]\n[[li]]a[[/li]]\n[[/ol]]\n+ after");
    assert!(html.contains("one<ol>"), "{html}");
}

#[test]
fn scored_explicit_list_bare_mark_depends_on_paragraph_safety() {
    let mut safe_stack = ParagraphStack::new_wikidot();
    safe_stack.push_element(text!("tail"), true);
    mark_wikidot_bare_after_explicit_list_if_unsafe(&mut safe_stack, true);
    safe_stack.mark_wikidot_deflist_break(0);
    safe_stack.wikidot_break_post_list_run();
    assert_eq!(
        safe_stack.into_elements(),
        vec![paragraph(vec![text!("tail")])],
    );

    let mut unsafe_stack = ParagraphStack::new_wikidot();
    unsafe_stack.push_element(text!("tail"), true);
    mark_wikidot_bare_after_explicit_list_if_unsafe(&mut unsafe_stack, false);
    unsafe_stack.mark_wikidot_deflist_break(0);
    unsafe_stack.wikidot_break_post_list_run();
    assert_eq!(unsafe_stack.into_elements(), vec![text!("tail")]);
}

#[test]
fn shown_post_list_seam_keeps_pending_unwrap() {
    let mut stack = ParagraphStack::new_wikidot();
    stack.push_element(explicit_list(), false);
    stack.push_element(Element::LineBreak, false);
    stack.end_paragraph();
    let mut elements = Elements::Multiple(vec![
        Element::Delayed(DelayedElement::typography_boundary()),
        text!("tail"),
    ]);

    assert!(defer_suppression_seams(&mut stack, &mut elements));
    assert_eq!(elements, Elements::Single(text!("tail")));

    stack.push_element(text!("tail"), true);
    stack.end_paragraph();
    assert_eq!(
        stack.into_elements(),
        vec![
            explicit_list(),
            Element::LineBreak,
            Element::Delayed(DelayedElement::typography_boundary()),
            text!("tail"),
        ],
    );
}

#[test]
fn blockquote_scored_anchor_followers_scale_with_many_nested_quotes() {
    let repetitions = 1024;
    let source = "> [[a_ href=\"x\"]]y[[/a]]\n>> z\n".repeat(repetitions);
    let html = render_wikidot(&source);

    assert_eq!(html.matches("href=\"x\"").count(), repetitions);
    assert_eq!(html.matches("z").count(), repetitions);
}

#[test]
fn refcorr363_cz30_scored_list_drops_empty_span_lead() {
    let html = render_wikidot(
        "[[span]]\n[[ol_]]\n[[li]]a\n> q\n> next[[/li]]\n[[/ol]]\n[[/span]]\n\n[reader@example.org [[$scopeL$]]]",
    );
    assert!(
        html.starts_with("<ol>\n<li><span>a<br />\n<br /></span>"),
        "{html}",
    );
}

#[test]
fn refcorr363_dh09_scored_list_keeps_textual_span_lead() {
    let html = render_wikidot(
        "[[span]]\ngamma212\n[[ol_]]\n\n[[li]]\na\n\nb[[/li]]\n[[/ol]]\n[[/span]]\n\n[reader@example.org [[$lcB$]]]",
    );
    assert!(
        html.starts_with("<p><span><br />\ngamma212</span></p>"),
        "{html}",
    );
}
