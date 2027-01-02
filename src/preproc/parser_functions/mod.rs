/*
 * preproc/parser_functions/mod.rs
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

mod expression;
mod literal;

pub(super) use self::expression::WIKIDOT_TRUNCATED_UTF8_SENTINEL;
use self::expression::{
    ExpressionError, evaluate, format_syntax_near_tail_with_marker, format_value, truthy,
};
pub(crate) use self::literal::{
    LiteralRegionIndex, collect_wikidot_module_body_ranges,
    wikidot_earlier_literal_ranges, wikidot_form_block_end,
    wikidot_line_ended_block_closers, wikidot_module_name_range,
};
use crate::conditionals::ComposedSource;
use std::borrow::Cow;
use std::ops::Range;

const MAX_DOCUMENT_CANDIDATES: usize = 65_536;
const MAX_PARSER_FUNCTION_NESTING: usize = 1_024;
const MAX_UNMATCHED_DELIMITERS: usize = MAX_DOCUMENT_CANDIDATES;
const MAX_CONDITIONAL_SCAN_MULTIPLIER: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WikidotZeroOperatorPolicy {
    #[default]
    RuntimeError,

    ReplaceOperationWithZero,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WikidotParserFunctionOptions {
    pub zero_operator_policy: WikidotZeroOperatorPolicy,
}

impl WikidotParserFunctionOptions {
    pub(crate) fn resolve_composed(self, composed: &ComposedSource) -> ComposedSource {
        let syntax = composed.syntax();
        if !has_effective_parser_function_candidate(&syntax) {
            return composed.clone();
        }
        let source = FunctionSource {
            syntax: &syntax,
            values: composed.text(),
            provenance: Some(composed),
        };
        let mut budget = CandidateBudget::default();
        let mut scan_budget = ConditionalScanBudget::new(syntax.len());
        let literal_regions = LiteralRegionIndex::for_parser_functions(&syntax);
        let mut output = ComposedSource::default();
        let mut cursor = 0;
        for (range, replacement) in scan_replacements(
            source,
            self,
            false,
            false,
            &literal_regions,
            &mut budget,
            &mut scan_budget,
        ) {
            output.copy(composed, cursor..range.start);
            match replacement {
                FunctionValue::Authored(first, tail) => {
                    output.copy(composed, first);
                    if let Some(tail) = tail {
                        output.copy(composed, tail);
                    }
                }
                FunctionValue::Generated(text) => {
                    output.append(&ComposedSource::generated(&text))
                }
            }
            cursor = range.end;
        }
        output.copy(composed, cursor..syntax.len());
        output
    }
}

#[derive(Clone, Copy)]
struct FunctionSource<'a> {
    syntax: &'a str,
    values: &'a str,
    provenance: Option<&'a ComposedSource>,
}

#[derive(Debug, PartialEq, Eq)]
enum FunctionValue {
    Authored(Range<usize>, Option<Range<usize>>),
    Generated(String),
}

impl FunctionValue {
    fn into_text(self, source: &str) -> String {
        match self {
            Self::Authored(first, tail) => {
                let mut text = source[first].to_owned();
                if let Some(tail) = tail {
                    text.push_str(&source[tail]);
                }
                text
            }
            Self::Generated(text) => text,
        }
    }

    fn empty() -> Self {
        Self::Generated(String::new())
    }
}

/// Resolve parser functions using Wikidot's generic runtime-error behavior.
///
/// This targeted entry point can be called before include expansion. Functions
/// in code, HTML, raw, and escaped regions remain byte-preserving. Parser
/// functions inside initial comments are evaluated because Wikidot uses them
/// to generate comment delimiters before final comment parsing.
/// Invalid or resource-bounded expressions remain literal.
pub fn resolve_wikidot_parser_functions(source: &str) -> String {
    resolve_wikidot_parser_functions_with_options(
        source,
        WikidotParserFunctionOptions::default(),
    )
}

/// Resolve parser functions with an explicit context-free evaluation policy.
///
/// At most 8,192 parser-function candidates and a document-proportional amount
/// of parser-function scan work are examined per document. Content beyond
/// those bounds remains literal.
pub fn resolve_wikidot_parser_functions_with_options(
    source: &str,
    options: WikidotParserFunctionOptions,
) -> String {
    let mut budget = CandidateBudget::default();
    let mut scan_budget = ConditionalScanBudget::new(source.len());
    resolve_function_pass(
        source,
        options,
        false,
        false,
        false,
        &mut budget,
        &mut scan_budget,
    )
}

pub(super) fn substitute(text: &mut String) {
    if !text.contains("[[#") {
        return;
    }
    let mut budget = CandidateBudget::default();
    let mut scan_budget = ConditionalScanBudget::new(text.len());
    *text = resolve_function_pass(
        text,
        WikidotParserFunctionOptions::default(),
        false,
        false,
        true,
        &mut budget,
        &mut scan_budget,
    );
}

pub(super) fn substitute_wikidot(text: &mut String) {
    if !text.contains("[[#") {
        return;
    }
    let mut budget = CandidateBudget::default();
    let mut scan_budget = ConditionalScanBudget::new(text.len());
    *text = resolve_function_pass(
        text,
        WikidotParserFunctionOptions::default(),
        false,
        true,
        true,
        &mut budget,
        &mut scan_budget,
    );
}

#[derive(Debug)]
struct CandidateBudget {
    remaining: usize,
}

#[derive(Debug)]
struct ConditionalScanBudget {
    remaining: usize,
}

#[derive(Debug)]
struct WikidotDelimiterIndex {
    unmatched_openers: Vec<usize>,
    overflowed: bool,
}

impl Default for CandidateBudget {
    fn default() -> Self {
        Self {
            remaining: MAX_DOCUMENT_CANDIDATES,
        }
    }
}

impl ConditionalScanBudget {
    fn new(source_len: usize) -> Self {
        Self {
            remaining: source_len.saturating_mul(MAX_CONDITIONAL_SCAN_MULTIPLIER),
        }
    }

    fn take(&mut self) -> bool {
        self.charge(1)
    }

    fn charge(&mut self, units: usize) -> bool {
        let admitted = self.remaining >= units;
        self.remaining = self.remaining.saturating_sub(units);
        admitted
    }
}

impl WikidotDelimiterIndex {
    fn new(source: &str, literal_regions: &LiteralRegionIndex) -> Self {
        let bytes = source.as_bytes();
        let ranges = literal_regions.ranges();
        let mut range_index = 0usize;
        let mut cursor = 0usize;
        let mut unmatched_openers = Vec::new();
        let mut overflowed = false;
        while cursor + 1 < bytes.len() {
            while range_index < ranges.len() && ranges[range_index].end <= cursor {
                range_index += 1;
            }
            if range_index < ranges.len() && ranges[range_index].start <= cursor {
                cursor = ranges[range_index].end;
                continue;
            }
            if bytes[cursor..].starts_with(b"[[") {
                if unmatched_openers.len() == MAX_UNMATCHED_DELIMITERS {
                    overflowed = true;
                } else {
                    debug_assert!(!overflowed);
                    unmatched_openers.push(cursor);
                }
                cursor += 2;
            } else if bytes[cursor..].starts_with(b"]]") {
                if !overflowed {
                    unmatched_openers.pop();
                }
                cursor += 2;
            } else {
                cursor += 1;
            }
        }
        Self {
            unmatched_openers,
            overflowed,
        }
    }

    fn is_unmatched_opener(&self, offset: usize) -> bool {
        !self.overflowed && self.unmatched_openers.binary_search(&offset).is_ok()
    }
}

impl CandidateBudget {
    fn take(&mut self) -> bool {
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParserFunctionKind {
    If,
    IfExpr,
    Expr,
    Unsupported,
    UnsupportedEmptyName,
    WrongCase,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ParserFunctionCandidate {
    pub(crate) body_start: usize,
    pub(crate) kind: ParserFunctionKind,
}

#[derive(Debug)]
struct FlatConditionalParts {
    end: usize,
    condition: Range<usize>,
    when_true: Option<Range<usize>>,
    when_true_at_close: bool,
    when_false: Option<Range<usize>>,
    when_false_at_close: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanResult<T> {
    Found(T),
    NotFound,
    Exhausted,
}

#[derive(Debug)]
enum ConditionalSearch {
    Found(ConditionalParts),
    CrossingLink(ConditionalParts),
    NotFound,
    Exhausted,
}

#[derive(Debug)]
struct ConditionalParts {
    end: usize,
    condition: Range<usize>,
    when_true: Range<usize>,
    when_true_at_close: bool,
    when_false: Option<Range<usize>>,
    when_false_at_close: bool,
}

fn has_effective_parser_function_candidate(source: &str) -> bool {
    let function_finder = memchr::memmem::Finder::new(b"[[#");
    let mut search_start = 0usize;
    while let Some(relative_start) =
        function_finder.find(&source.as_bytes()[search_start..])
    {
        let function_start = search_start + relative_start;
        search_start = function_start + "[[#".len();
        if classify_candidate(source, function_start).is_some_and(|candidate| {
            matches!(
                candidate.kind,
                ParserFunctionKind::If
                    | ParserFunctionKind::IfExpr
                    | ParserFunctionKind::Expr
                    | ParserFunctionKind::WrongCase
            )
        }) {
            return true;
        }
    }
    false
}

fn resolve_function_pass(
    source: &str,
    options: WikidotParserFunctionOptions,
    post_comment: bool,
    wikidot_html_barrier: bool,
    guard_synthesized_delimiters: bool,
    budget: &mut CandidateBudget,
    scan_budget: &mut ConditionalScanBudget,
) -> String {
    if !has_effective_parser_function_candidate(source) {
        return source.to_owned();
    }
    let literal_regions = if post_comment {
        LiteralRegionIndex::for_post_comment_parser_functions(source)
    } else {
        LiteralRegionIndex::for_parser_functions(source)
    };
    let replacements = scan_replacements(
        FunctionSource {
            syntax: source,
            values: source,
            provenance: None,
        },
        options,
        wikidot_html_barrier,
        guard_synthesized_delimiters,
        &literal_regions,
        budget,
        scan_budget,
    )
    .into_iter()
    .map(|(range, value)| (range, value.into_text(source)))
    .collect();
    if guard_synthesized_delimiters {
        apply_replacements_with_guards(source, replacements, &literal_regions)
    } else {
        apply_replacements(source, replacements)
    }
}

fn scan_replacements(
    input: FunctionSource<'_>,
    options: WikidotParserFunctionOptions,
    wikidot_html_barrier: bool,
    guard_synthesized_delimiters: bool,
    literal_regions: &LiteralRegionIndex,
    budget: &mut CandidateBudget,
    scan_budget: &mut ConditionalScanBudget,
) -> Vec<(Range<usize>, FunctionValue)> {
    let source = input.syntax;
    let delimiter_index = WikidotDelimiterIndex::new(source, literal_regions);
    let mut replacements = Vec::new();
    let mut search_start = 0usize;
    let function_finder = memchr::memmem::Finder::new(b"[[#");

    while let Some(relative_start) =
        function_finder.find(&source.as_bytes()[search_start..])
    {
        if !budget.take() {
            break;
        }

        let function_start = search_start + relative_start;
        search_start = function_start + "[[#".len();
        let Some(candidate) = classify_candidate(source, function_start) else {
            continue;
        };

        if literal_regions.contains(function_start)
            || input.provenance.is_some_and(|composed| {
                !composed.authored_syntax(function_start..candidate.body_start)
            })
        {
            continue;
        }
        if matches!(
            candidate.kind,
            ParserFunctionKind::If | ParserFunctionKind::IfExpr
        ) && delimiter_index.is_unmatched_opener(function_start)
        {
            match recover_unmatched_conditional_prefix(
                source,
                function_start,
                scan_budget,
            ) {
                ScanResult::Found(end) => {
                    replacements.push((function_start..end, FunctionValue::empty()));
                    search_start = end;
                    continue;
                }
                ScanResult::NotFound => {}
                ScanResult::Exhausted => break,
            }
            if candidate.kind == ParserFunctionKind::IfExpr {
                match find_closer(
                    source,
                    candidate.body_start,
                    literal_regions,
                    scan_budget,
                ) {
                    ScanResult::Found(first_close) => {
                        let condition = &source[candidate.body_start..first_close];
                        if !scan_budget.charge(condition.len()) {
                            break;
                        }
                        if !condition.contains('|') {
                            continue;
                        }
                    }
                    ScanResult::NotFound => {}
                    ScanResult::Exhausted => break,
                }
            }
        }

        let truncated_utf8_marker = if wikidot_html_barrier {
            WIKIDOT_TRUNCATED_UTF8_SENTINEL
        } else {
            '\u{fffd}'
        };
        let resolution = match candidate.kind {
            ParserFunctionKind::If | ParserFunctionKind::IfExpr => {
                resolve_conditional_candidate(
                    input,
                    candidate,
                    options,
                    truncated_utf8_marker,
                    literal_regions,
                    &delimiter_index,
                    scan_budget,
                )
            }
            ParserFunctionKind::Expr => resolve_expression_candidate(
                input,
                candidate,
                options,
                truncated_utf8_marker,
                literal_regions,
                scan_budget,
            ),
            ParserFunctionKind::Unsupported
            | ParserFunctionKind::UnsupportedEmptyName => ScanResult::NotFound,
            ParserFunctionKind::WrongCase => {
                resolve_empty_candidate(source, candidate, literal_regions, scan_budget)
            }
        };

        match resolution {
            ScanResult::Found((end, replacement)) => {
                let replacement = if wikidot_html_barrier {
                    FunctionValue::Generated(neutralize_synthesized_html_openers(
                        source,
                        function_start..end,
                        replacement.into_text(source),
                        literal_regions,
                    ))
                } else {
                    replacement
                };
                replacements.push((function_start..end, replacement));
                search_start = end;
            }
            ScanResult::NotFound => {
                if guard_synthesized_delimiters
                    && matches!(
                        candidate.kind,
                        ParserFunctionKind::If
                            | ParserFunctionKind::IfExpr
                            | ParserFunctionKind::Expr
                    )
                {
                    match scan_same_line_literal_close_bracket(
                        source,
                        candidate.body_start,
                        literal_regions,
                        scan_budget,
                    ) {
                        ScanResult::Found(()) => replacements.push((
                            function_start..function_start + 2,
                            FunctionValue::Generated("[[@@@@".to_owned()),
                        )),
                        ScanResult::NotFound => {}
                        ScanResult::Exhausted => break,
                    }
                }
            }
            ScanResult::Exhausted => break,
        }
    }

    replacements
}

fn scan_same_line_literal_close_bracket(
    source: &str,
    start: usize,
    literal_regions: &LiteralRegionIndex,
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<()> {
    for (relative, &byte) in source.as_bytes()[start..].iter().enumerate() {
        if !scan_budget.take() {
            return ScanResult::Exhausted;
        }
        if byte == b'\n' {
            break;
        }
        if byte == b']' && literal_regions.contains(start + relative) {
            return ScanResult::Found(());
        }
    }
    ScanResult::NotFound
}

fn recover_unmatched_conditional_prefix(
    source: &str,
    start: usize,
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<usize> {
    const IF_EXPR: &str = "[[#ifexpr ";
    const IF: &str = "[[#if ";
    let mut cursor = start;
    loop {
        if !scan_budget.charge(IF_EXPR.len()) {
            return ScanResult::Exhausted;
        }
        let suffix = &source[cursor..];
        if suffix.starts_with(IF_EXPR) {
            cursor += IF_EXPR.len();
        } else if suffix.starts_with(IF) {
            cursor += IF.len();
        } else {
            break;
        }
    }
    if cursor == start || !source[cursor..].starts_with("[[a ") {
        return ScanResult::NotFound;
    }
    match find_bytes(source, cursor, b"]]", scan_budget) {
        ScanResult::Found(close) => ScanResult::Found(close + 2),
        ScanResult::NotFound => ScanResult::NotFound,
        ScanResult::Exhausted => ScanResult::Exhausted,
    }
}

pub(crate) fn classify_candidate(
    source: &str,
    start: usize,
) -> Option<ParserFunctionCandidate> {
    let bytes = source.as_bytes();
    let name_start = start + "[[#".len();
    let mut name_end = name_start;
    while bytes.get(name_end).is_some_and(u8::is_ascii_alphanumeric) {
        name_end += 1;
    }

    let separator = *bytes.get(name_end)?;
    if !matches!(separator, b' ' | b'\t') {
        return None;
    }

    let name = &source[name_start..name_end];
    let kind = match name {
        "if" => ParserFunctionKind::If,
        "ifexpr" => ParserFunctionKind::IfExpr,
        "expr" => ParserFunctionKind::Expr,
        _ if ["if", "ifexpr", "expr"]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known)) =>
        {
            ParserFunctionKind::WrongCase
        }
        "" => ParserFunctionKind::UnsupportedEmptyName,
        _ => ParserFunctionKind::Unsupported,
    };

    Some(ParserFunctionCandidate {
        body_start: name_end + 1,
        kind,
    })
}

fn resolve_conditional_candidate(
    input: FunctionSource<'_>,
    candidate: ParserFunctionCandidate,
    options: WikidotParserFunctionOptions,
    truncated_utf8_marker: char,
    literal_regions: &LiteralRegionIndex,
    delimiter_index: &WikidotDelimiterIndex,
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<(usize, FunctionValue)> {
    let source = input.syntax;
    let flat_parts = match find_flat_conditional_parts(
        source,
        candidate.body_start,
        literal_regions,
        scan_budget,
    ) {
        ScanResult::Found(parts) => parts,
        ScanResult::NotFound => return ScanResult::NotFound,
        ScanResult::Exhausted => return ScanResult::Exhausted,
    };

    let has_branches = flat_parts.when_true.is_some();
    let crossing_link_candidate = flat_parts
        .when_true
        .as_ref()
        .map(|range| source[range.start..].trim_start_matches([' ', '\t']))
        .is_some_and(is_wikidot_crossing_link_opener);
    if !crossing_link_candidate {
        match contains_wikidot_double_bracket_link(
            source,
            candidate.body_start,
            flat_parts.end - 2,
            scan_budget,
        ) {
            ScanResult::Found(true) => return ScanResult::NotFound,
            ScanResult::Found(false) | ScanResult::NotFound => {}
            ScanResult::Exhausted => return ScanResult::Exhausted,
        }
    }
    let mut crossing_link = false;
    let parts = if crossing_link_candidate {
        match find_conditional_parts_indexed(
            source,
            candidate.body_start,
            literal_regions,
            delimiter_index,
            scan_budget,
        ) {
            ConditionalSearch::Found(parts) => parts,
            ConditionalSearch::CrossingLink(parts) => {
                crossing_link = true;
                parts
            }
            ConditionalSearch::NotFound => return ScanResult::NotFound,
            ConditionalSearch::Exhausted => return ScanResult::Exhausted,
        }
    } else {
        ConditionalParts {
            end: flat_parts.end,
            condition: flat_parts.condition,
            when_true: flat_parts
                .when_true
                .unwrap_or(candidate.body_start..candidate.body_start),
            when_true_at_close: flat_parts.when_true_at_close,
            when_false: flat_parts.when_false,
            when_false_at_close: flat_parts.when_false_at_close,
        }
    };

    let raw_condition = &input.values[parts.condition.clone()];
    let truth = match candidate.kind {
        ParserFunctionKind::If => {
            if !has_branches {
                return ScanResult::Found((parts.end, FunctionValue::empty()));
            }
            Ok(simple_condition(raw_condition))
        }
        ParserFunctionKind::IfExpr => {
            let raw_expr = if has_branches {
                raw_condition
            } else {
                &input.values[candidate.body_start..parts.end - 2]
            };
            match evaluate_ifexpr_condition(raw_expr, options, truncated_utf8_marker) {
                Some(result) => result,
                None => return ScanResult::NotFound,
            }
        }
        _ => unreachable!("only conditionals reach conditional resolution"),
    };

    if crossing_link
        && (candidate.kind != ParserFunctionKind::IfExpr || !matches!(&truth, Ok(false)))
    {
        return ScanResult::NotFound;
    }

    let (branch, trim_end) = match truth {
        Ok(true) if has_branches => (Some(parts.when_true), parts.when_true_at_close),
        Ok(false) if has_branches => (parts.when_false, parts.when_false_at_close),
        Ok(_) => (None, false),
        Err(message) => {
            return ScanResult::Found((parts.end, FunctionValue::Generated(message)));
        }
    };
    let Some(mut branch) = branch else {
        return ScanResult::Found((parts.end, FunctionValue::empty()));
    };
    if trim_end {
        branch.end = branch.start
            + input.values[branch.clone()]
                .trim_end_matches([' ', '\t'])
                .len();
    }
    if let Some(recovered) = recover_branch_residual(
        source,
        parts.end,
        branch.clone(),
        literal_regions,
        scan_budget,
    ) {
        return ScanResult::Found(recovered);
    }
    ScanResult::Found((parts.end, FunctionValue::Authored(branch, None)))
}

fn recover_branch_residual(
    source: &str,
    replacement_end: usize,
    branch: Range<usize>,
    literal_regions: &LiteralRegionIndex,
    scan_budget: &mut ConditionalScanBudget,
) -> Option<(usize, FunctionValue)> {
    let replacement = &source[branch.clone()];
    for prefix in ["[[#expr ", "[[#if "] {
        let Some(payload) = replacement.strip_prefix(prefix) else {
            continue;
        };
        let payload = if prefix == "[[#if " {
            payload.split(" | ").next().unwrap_or(payload)
        } else {
            payload
        };
        if !is_safe_legacy_payload(payload) {
            return None;
        }
        let ScanResult::Found(close_start) =
            find_closer(source, replacement_end, literal_regions, scan_budget)
        else {
            return None;
        };
        let suffix = &source[replacement_end..close_start];
        if !is_safe_legacy_payload(suffix) {
            return None;
        }
        return Some((
            close_start + 2,
            FunctionValue::Authored(
                branch.start..branch.start + prefix.len() + payload.len(),
                Some(replacement_end..close_start + 2),
            ),
        ));
    }

    let opener = replacement.strip_prefix("[[")?;
    let name_end = opener
        .bytes()
        .position(|byte| !byte.is_ascii_alphanumeric())
        .unwrap_or(opener.len());
    let name = &opener[..name_end];
    if name.is_empty() {
        return None;
    }
    let closing = format!("[[/{name}]]");
    let ScanResult::Found(closing_start) =
        find_bytes(source, replacement_end, closing.as_bytes(), scan_budget)
    else {
        return None;
    };
    let after_closing = closing_start + closing.len();
    let ScanResult::Found(outer_close) =
        find_closer(source, after_closing, literal_regions, scan_budget)
    else {
        return None;
    };
    let before_closing = &source[replacement_end..closing_start];
    if before_closing.contains("]]") {
        return None;
    }
    let after_closing = &source[after_closing..outer_close];
    if after_closing.contains("[[") || after_closing.contains('\n') {
        return None;
    }
    Some((
        outer_close + 2,
        FunctionValue::Authored(branch, Some(replacement_end..outer_close + 2)),
    ))
}

fn is_safe_legacy_payload(payload: &str) -> bool {
    payload.bytes().all(|byte| {
        byte.is_ascii_alphanumeric()
            || byte.is_ascii_whitespace()
            || b"_|+-*/%<>=!().,".contains(&byte)
    })
}

pub(crate) fn evaluate_ifexpr_condition(
    raw: &str,
    options: WikidotParserFunctionOptions,
    truncated_utf8_marker: char,
) -> Option<Result<bool, String>> {
    let normalized: Cow<'_, str> = if raw.contains(" _\n") {
        Cow::Owned(raw.replace(" _\n", "\n"))
    } else {
        Cow::Borrowed(raw)
    };
    let condition = normalized
        .trim_start_matches([' ', '\t'])
        .trim_end_matches([' ', '\t', '\n']);
    if condition.is_empty() {
        return Some(Ok(false));
    }
    if let Some(nl_pos) = condition.find('\n') {
        let prefix = &condition[..nl_pos];
        let err_pos = match evaluate(prefix, options) {
            Err(ExpressionError::SyntaxNear(tail)) => {
                find_syntax_error_offset(prefix, &tail).unwrap_or(nl_pos)
            }
            _ => nl_pos,
        };
        let excerpt = format_syntax_near_tail_with_marker(
            &condition[err_pos..],
            truncated_utf8_marker,
        );
        return Some(Err(format!("syntax error near `{excerpt}`")));
    }
    match evaluate(condition, options) {
        Ok(value) => Some(Ok(truthy(value))),
        Err(error) => error
            .runtime_message_with_marker(truncated_utf8_marker)
            .map(Err),
    }
}

fn find_syntax_error_offset(prefix: &str, tail: &str) -> Option<usize> {
    if tail.is_empty() {
        return None;
    }
    if prefix.ends_with(tail) {
        return Some(prefix.len() - tail.len());
    }
    prefix.rfind(tail)
}

pub(crate) fn branch_start_after(bytes: &[u8], sep: usize) -> usize {
    if bytes.get(sep + 1) == Some(&b' ') {
        sep + 2
    } else {
        sep + 1
    }
}

pub(crate) fn branch_end_before(bytes: &[u8], sep: usize) -> usize {
    if sep > 0 && bytes[sep - 1] == b' ' {
        sep - 1
    } else {
        sep
    }
}

fn find_flat_conditional_parts(
    source: &str,
    condition_start: usize,
    literal_regions: &LiteralRegionIndex,
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<FlatConditionalParts> {
    let bytes = source.as_bytes();
    let mut cursor = condition_start;
    let mut first_separator = None;
    let mut second_separator = None;
    let mut third_separator = None;
    let mut min_sep_ws_start =
        if condition_start > 0 && bytes[condition_start - 1] == b'\t' {
            condition_start - 1
        } else {
            condition_start
        };
    let mut nested_candidates = 0usize;

    while cursor + 1 < bytes.len() {
        if !scan_budget.take() {
            return ScanResult::Exhausted;
        }
        if let Some(region) = literal_regions.range_containing(cursor) {
            cursor = region.end;
            continue;
        }
        if bytes[cursor..].starts_with(b"]]") {
            let condition_end = first_separator.unwrap_or(cursor);
            let when_true = first_separator.map(|first| {
                let true_start = branch_start_after(bytes, first);
                let true_end = second_separator
                    .map_or(cursor, |second| branch_end_before(bytes, second));
                true_start.min(true_end)..true_end
            });
            let when_false = second_separator.map(|second| {
                let false_start = branch_start_after(bytes, second);
                let false_end = third_separator
                    .map_or(cursor, |third| branch_end_before(bytes, third));
                false_start.min(false_end)..false_end
            });
            return ScanResult::Found(FlatConditionalParts {
                end: cursor + 2,
                condition: condition_start..condition_end,
                when_true,
                when_true_at_close: second_separator.is_none(),
                when_false,
                when_false_at_close: third_separator.is_none(),
            });
        }
        if cursor > condition_start && bytes[cursor..].starts_with(b"[[#") {
            nested_candidates += 1;
            if nested_candidates > MAX_PARSER_FUNCTION_NESTING {
                return ScanResult::Exhausted;
            }
        }
        if bytes[cursor] == b'|'
            && cursor > min_sep_ws_start
            && matches!(bytes[cursor - 1], b' ' | b'\t')
            && bytes
                .get(cursor + 1)
                .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            if first_separator.is_none() {
                first_separator = Some(cursor);
            } else if second_separator.is_none() {
                second_separator = Some(cursor);
            } else if third_separator.is_none() {
                third_separator = Some(cursor);
            }
            min_sep_ws_start = cursor + 2;
        }
        cursor += 1;
    }
    ScanResult::NotFound
}

fn contains_wikidot_double_bracket_link(
    source: &str,
    start: usize,
    end: usize,
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<bool> {
    let mut cursor = start;
    while cursor + 1 < end {
        if !scan_budget.take() {
            return ScanResult::Exhausted;
        }
        if source.is_char_boundary(cursor)
            && is_wikidot_crossing_link_opener(&source[cursor..])
        {
            return ScanResult::Found(true);
        }
        cursor += 1;
    }
    ScanResult::Found(false)
}

fn resolve_expression_candidate(
    input: FunctionSource<'_>,
    candidate: ParserFunctionCandidate,
    options: WikidotParserFunctionOptions,
    truncated_utf8_marker: char,
    literal_regions: &LiteralRegionIndex,
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<(usize, FunctionValue)> {
    let close_start = match find_closer(
        input.syntax,
        candidate.body_start,
        literal_regions,
        scan_budget,
    ) {
        ScanResult::Found(close_start) => close_start,
        ScanResult::NotFound => return ScanResult::NotFound,
        ScanResult::Exhausted => return ScanResult::Exhausted,
    };
    let raw = &input.values[candidate.body_start..close_start];
    match evaluate_expression_text(raw, options, truncated_utf8_marker) {
        Some(value) => {
            ScanResult::Found((close_start + 2, FunctionValue::Generated(value)))
        }
        None => ScanResult::NotFound,
    }
}

pub(crate) fn evaluate_expression_text(
    raw: &str,
    options: WikidotParserFunctionOptions,
    truncated_utf8_marker: char,
) -> Option<String> {
    let normalized: Cow<'_, str> = if raw.contains(" _\n") {
        Cow::Owned(raw.replace(" _\n", "\n"))
    } else {
        Cow::Borrowed(raw)
    };
    let expression = normalized
        .trim_start_matches([' ', '\t'])
        .trim_end_matches([' ', '\t', '\n']);
    Some(if expression.is_empty() {
        String::new()
    } else if let Some(nl_pos) = expression.find('\n') {
        let prefix = &expression[..nl_pos];
        let err_pos = match evaluate(prefix, options) {
            Err(ExpressionError::SyntaxNear(tail)) => {
                find_syntax_error_offset(prefix, &tail).unwrap_or(nl_pos)
            }
            _ => nl_pos,
        };
        let excerpt = format_syntax_near_tail_with_marker(
            &expression[err_pos..],
            truncated_utf8_marker,
        );
        format!("syntax error near `{excerpt}`")
    } else {
        match evaluate(expression, options) {
            Ok(value) => format_value(value),
            Err(error) => error.runtime_message_with_marker(truncated_utf8_marker)?,
        }
    })
}

fn resolve_empty_candidate(
    source: &str,
    candidate: ParserFunctionCandidate,
    literal_regions: &LiteralRegionIndex,
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<(usize, FunctionValue)> {
    match find_closer(source, candidate.body_start, literal_regions, scan_budget) {
        ScanResult::Found(close_start) => {
            ScanResult::Found((close_start + 2, FunctionValue::empty()))
        }
        ScanResult::NotFound => ScanResult::NotFound,
        ScanResult::Exhausted => ScanResult::Exhausted,
    }
}

fn find_closer(
    source: &str,
    start: usize,
    literal_regions: &LiteralRegionIndex,
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<usize> {
    let bytes = source.as_bytes();
    let mut cursor = start;
    while cursor + 1 < bytes.len() {
        if !scan_budget.take() {
            return ScanResult::Exhausted;
        }
        if let Some(end) = literal_regions.range_end_containing(cursor) {
            cursor = end;
            continue;
        }
        if bytes[cursor..].starts_with(b"]]") {
            return ScanResult::Found(cursor);
        }
        cursor += 1;
    }
    ScanResult::NotFound
}

fn find_bytes(
    source: &str,
    start: usize,
    needle: &[u8],
    scan_budget: &mut ConditionalScanBudget,
) -> ScanResult<usize> {
    let bytes = source.as_bytes();
    let mut cursor = start;
    while cursor.saturating_add(needle.len()) <= bytes.len() {
        if !scan_budget.take() {
            return ScanResult::Exhausted;
        }
        if bytes[cursor..].starts_with(needle) {
            return ScanResult::Found(cursor);
        }
        cursor += 1;
    }
    ScanResult::NotFound
}

pub(crate) fn simple_condition(condition: &str) -> bool {
    let authored = condition.strip_suffix(' ').unwrap_or(condition);
    let semantic = condition.trim_matches(' ');
    !authored.is_empty() && semantic != "0" && semantic != "null" && semantic != "false"
}

fn find_conditional_parts_indexed(
    source: &str,
    condition_start: usize,
    literal_regions: &LiteralRegionIndex,
    delimiter_index: &WikidotDelimiterIndex,
    scan_budget: &mut ConditionalScanBudget,
) -> ConditionalSearch {
    let bytes = source.as_bytes();
    let mut cursor = condition_start;
    let mut depth = 1usize;
    let mut separators = [None, None];
    let mut true_branch_whitespace_only = true;
    let mut crossing_link_depth = None;
    let mut crossing_link_fallback = None;
    let mut crossing_link_confirmed = false;
    let mut expected_adjacent_conditional = None;
    let mut adjacent_conditional_depth = None;
    let mut adjacent_conditional_has_separator = false;
    let mut crossing_suffix_is_adjacent_conditionals = false;

    while cursor < bytes.len() {
        if !scan_budget.take() {
            return ConditionalSearch::Exhausted;
        }
        if let Some(end) = literal_regions.range_end_containing(cursor) {
            cursor = end;
            continue;
        }
        if bytes[cursor..].starts_with(b"[[") {
            if depth == 1 && crossing_link_confirmed {
                if crossing_suffix_is_adjacent_conditionals
                    && delimiter_index.is_unmatched_opener(cursor)
                    && is_wikidot_ifexpr_opener(&source[cursor..])
                {
                    return crossing_link_fallback.map_or(
                        ConditionalSearch::NotFound,
                        ConditionalSearch::CrossingLink,
                    );
                }
                if !is_wikidot_conditional_opener(&source[cursor..]) {
                    crossing_suffix_is_adjacent_conditionals = false;
                }
            }
            let next_depth = depth + 1;
            if expected_adjacent_conditional == Some(cursor) {
                adjacent_conditional_depth = Some(next_depth);
                expected_adjacent_conditional = None;
            }
            let in_true_branch =
                depth == 1 && separators[0].is_some() && separators[1].is_none();
            let crossing_link = in_true_branch
                && true_branch_whitespace_only
                && crossing_link_fallback.is_none()
                && is_wikidot_crossing_link_opener(&source[cursor..]);
            if in_true_branch {
                true_branch_whitespace_only = false;
            }
            depth = next_depth;
            if crossing_link {
                crossing_link_depth = Some(depth);
            }
            cursor += 2;
            continue;
        }
        if bytes[cursor..].starts_with(b"]]") {
            if depth == 1 {
                let Some(first) = separators[0] else {
                    return ConditionalSearch::NotFound;
                };
                let true_start = branch_start_after(bytes, first);
                let true_end = separators[1]
                    .map_or(cursor, |second| branch_end_before(bytes, second));
                return ConditionalSearch::Found(ConditionalParts {
                    end: cursor + 2,
                    condition: condition_start..first,
                    when_true: true_start.min(true_end)..true_end,
                    when_true_at_close: separators[1].is_none(),
                    when_false: separators[1].map(|second| {
                        let false_start = branch_start_after(bytes, second);
                        false_start.min(cursor)..cursor
                    }),
                    when_false_at_close: true,
                });
            }
            if crossing_link_depth == Some(depth)
                && let Some(first) = separators[0]
            {
                let close_end = cursor + 2;
                if close_end == source.len()
                    || is_wikidot_conditional_opener(&source[close_end..])
                {
                    crossing_link_fallback = Some(ConditionalParts {
                        end: close_end,
                        condition: condition_start..first,
                        when_true: branch_start_after(bytes, first).min(close_end)
                            ..close_end,
                        when_true_at_close: true,
                        when_false: None,
                        when_false_at_close: true,
                    });
                    if close_end == source.len() {
                        crossing_link_confirmed = true;
                    } else {
                        expected_adjacent_conditional = Some(close_end);
                    }
                }
            }
            if crossing_link_depth == Some(depth) {
                crossing_link_depth = None;
            }
            if adjacent_conditional_depth == Some(depth) {
                adjacent_conditional_depth = None;
                if adjacent_conditional_has_separator {
                    crossing_link_confirmed = true;
                    crossing_suffix_is_adjacent_conditionals = true;
                }
                adjacent_conditional_has_separator = false;
            }
            depth -= 1;
            cursor += 2;
            continue;
        }
        if bytes[cursor] == b'|' {
            if bytes.get(cursor + 1) == Some(&b'|') {
                if depth == 1 && separators[0].is_some() && separators[1].is_none() {
                    true_branch_whitespace_only = false;
                }
                if depth == 1 && crossing_link_confirmed {
                    crossing_suffix_is_adjacent_conditionals = false;
                }
                cursor += 2;
                continue;
            }
            if depth == 1 {
                if crossing_link_confirmed {
                    crossing_suffix_is_adjacent_conditionals = false;
                }
                if separators[0].is_none() {
                    separators[0] = Some(cursor);
                } else if separators[1].is_none() {
                    separators[1] = Some(cursor);
                }
            } else if adjacent_conditional_depth == Some(depth) {
                adjacent_conditional_has_separator = true;
            }
            cursor += 1;
            continue;
        }
        if depth == 1
            && separators[0].is_some()
            && separators[1].is_none()
            && !bytes[cursor].is_ascii_whitespace()
        {
            true_branch_whitespace_only = false;
            if crossing_link_confirmed {
                crossing_suffix_is_adjacent_conditionals = false;
            }
        }
        cursor += 1;
    }
    if depth == 1
        && separators[1].is_none()
        && crossing_link_confirmed
        && expected_adjacent_conditional.is_none()
        && adjacent_conditional_depth.is_none()
    {
        crossing_link_fallback
            .map_or(ConditionalSearch::NotFound, ConditionalSearch::CrossingLink)
    } else {
        ConditionalSearch::NotFound
    }
}

fn is_wikidot_crossing_link_opener(source: &str) -> bool {
    ["[[a", "[[/a"].iter().any(|prefix| {
        source
            .get(..prefix.len())
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
            && source
                .as_bytes()
                .get(prefix.len())
                .is_some_and(u8::is_ascii_whitespace)
    })
}

fn is_wikidot_conditional_opener(source: &str) -> bool {
    is_wikidot_ifexpr_opener(source) || has_wikidot_opener(source, "[[#if")
}

fn is_wikidot_ifexpr_opener(source: &str) -> bool {
    has_wikidot_opener(source, "[[#ifexpr")
}

fn has_wikidot_opener(source: &str, prefix: &str) -> bool {
    source
        .get(..prefix.len())
        .is_some_and(|candidate| candidate == prefix)
        && source
            .as_bytes()
            .get(prefix.len())
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
}

fn apply_replacements(source: &str, replacements: Vec<(Range<usize>, String)>) -> String {
    if replacements.is_empty() {
        return source.to_owned();
    }

    let mut resolved = source.to_owned();
    for (range, replacement) in replacements.into_iter().rev() {
        resolved.replace_range(range, &replacement);
    }
    resolved
}

fn starts_with_html_block_opener(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("[[") else {
        return false;
    };
    let Some(prefix) = rest.get(..4) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case("html") {
        return false;
    }
    match rest.as_bytes().get(4) {
        None => true,
        Some(byte) => matches!(byte, b']' | b' ' | b'\t' | b'\n' | b'\r'),
    }
}

fn neutralize_synthesized_html_openers(
    source: &str,
    range: Range<usize>,
    replacement: String,
    literal_regions: &LiteralRegionIndex,
) -> String {
    let at_line_start = range.start == 0 || source.as_bytes()[range.start - 1] == b'\n';
    if replacement.is_empty() {
        if at_line_start && starts_with_html_block_opener(&source[range.end..]) {
            return "\0".to_owned();
        }
        return replacement;
    }
    let has_preexisting_html = literal_regions.ranges().iter().any(|region| {
        region.start >= range.start
            && region.end <= range.end
            && starts_with_html_block_opener(&source[region.start..region.end])
    });
    if has_preexisting_html {
        return replacement;
    }
    let mut needs_barrier = at_line_start && starts_with_html_block_opener(&replacement);
    if !needs_barrier && replacement.contains('\n') {
        needs_barrier = replacement
            .split('\n')
            .skip(1)
            .any(starts_with_html_block_opener);
    }
    if !needs_barrier {
        return replacement;
    }
    let mut out = String::with_capacity(replacement.len() + 4);
    for (index, line) in replacement.split_inclusive('\n').enumerate() {
        if (index > 0 || at_line_start) && starts_with_html_block_opener(line) {
            out.push('\0');
        }
        out.push_str(line);
    }
    out
}

fn apply_replacements_with_guards(
    source: &str,
    replacements: Vec<(Range<usize>, String)>,
    literal_regions: &LiteralRegionIndex,
) -> String {
    if replacements.is_empty() {
        return source.to_owned();
    }

    let mut resolved = source.to_owned();
    for (range, mut replacement) in replacements.into_iter().rev() {
        let before = &resolved[..range.start];
        let after = &resolved[range.end..];

        if replacement != "[[@@@@" {
            guard_synthesized_block_openers(before, &mut replacement, after);
            guard_synthesized_raw_seams(
                before,
                &mut replacement,
                after,
                range.start,
                literal_regions,
            );
        }
        resolved.replace_range(range, &replacement);
    }
    resolved
}

fn guard_synthesized_block_openers(before: &str, replacement: &mut String, after: &str) {
    if after.contains("]]") {
        let lower = replacement.to_ascii_lowercase();
        if let Some(open_pos) = lower.rfind("[[")
            && !lower[open_pos + 2..].contains("]]")
        {
            let tag = &lower[open_pos + 2..];
            if tag == "code"
                || (tag.starts_with("code")
                    && tag.as_bytes().get(4).is_some_and(u8::is_ascii_whitespace))
            {
                replacement.insert_str(open_pos + 4, "@@@@");
            } else if tag.starts_with("module")
                && tag.as_bytes().get(6).is_some_and(u8::is_ascii_whitespace)
            {
                replacement.insert_str(open_pos + 5, "@@@@");
            }
        }
    }

    let line_start = before.rfind('\n').map_or(0, |nl| nl + 1);
    let before_line = &before[line_start..];
    if let Some(rel_open) = before_line.rfind("[[")
        && !before_line[rel_open + 2..].contains("]]")
    {
        let after_line_end = after.find('\n').unwrap_or(after.len());
        let after_line = &after[..after_line_end];
        if after_line.contains("]]") {
            let combined =
                format!("{}{}{}", &before_line[rel_open..], replacement, after_line);
            let lower = combined.to_ascii_lowercase();
            let is_split_code = lower.starts_with("[[code")
                && lower
                    .as_bytes()
                    .get(6)
                    .is_some_and(|b| b.is_ascii_whitespace() || *b == b']');
            let is_split_module = lower.starts_with("[[module")
                && lower.as_bytes().get(8).is_some_and(u8::is_ascii_whitespace);
            if is_split_code || is_split_module {
                replacement.insert_str(0, "@@@@");
            }
        }
    }
}

fn guard_synthesized_raw_seams(
    before: &str,
    replacement: &mut String,
    after: &str,
    range_start: usize,
    literal_regions: &LiteralRegionIndex,
) {
    let before_ends_at = before.ends_with('@')
        && range_start > 0
        && !literal_regions.contains(range_start - 1);
    let after_starts_raw_tail = after.starts_with('@') || after.starts_with('<');

    if replacement.is_empty() {
        if before_ends_at && after_starts_raw_tail {
            replacement.push_str("{{}}");
        }
        return;
    }

    if before_ends_at && (replacement.starts_with('@') || replacement.starts_with('<')) {
        replacement.insert_str(0, "{{}}");
    }
    if replacement.ends_with('@')
        && !replacement.ends_with("@@")
        && !replacement.ends_with(">@")
        && after_starts_raw_tail
    {
        replacement.push_str("{{}}");
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;

    #[test]
    fn function_pass_keeps_legacy_invalid_candidate_recovery() {
        let options = WikidotParserFunctionOptions::default();
        assert_eq!(
            resolve_wikidot_parser_functions_with_options(
                "[[#IF test | yes | no]] [[#unsupported x]]",
                options,
            ),
            " [[#unsupported x]]",
        );
        assert_eq!(
            resolve_wikidot_parser_functions_with_options(
                "[[#if [[#ifexpr [[a href=\"/x\" | link]]tail",
                options,
            ),
            "tail",
        );

        let mut guarded = "[[#if 1 | @@]]@@".to_owned();
        substitute_wikidot(&mut guarded);
        assert_eq!(guarded, "[[@@@@#if 1 | @@]]@@");
    }

    #[test]
    fn resolves_expr_ifexpr_and_simple_if() {
        let source = concat!(
            "[[#expr 7*6]] ",
            "[[#ifexpr 2*(2-1) == 2 | true branch | false branch]] ",
            "[[#if 0 | hidden | shown]]",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            "42 true branch shown",
        );
    }

    #[test]
    fn resolves_expr_error_fidelity_cases() {
        let source = concat!(
            "[[#expr unknown_func(1)]]\n",
            "[[#expr 1..2]]\n",
            "[[#expr ]]\n",
            "[[#expr 2+2]]",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            concat!(
                "run-time error: undefined function \"unknown_func\"\n",
                "run-time error: too many values in the stack\n",
                "\n",
                "4",
            ),
        );
    }

    #[test]
    fn simple_if_uses_wikidot_nonempty_string_truthiness() {
        for (condition, expected) in [
            ("foo", "true branch"),
            ("no", "true branch"),
            ("aroace", "true branch"),
            ("{$code}", "true branch"),
            ("", "false branch"),
            ("0", "false branch"),
            ("false", "false branch"),
            ("FALSE", "true branch"),
            ("null", "false branch"),
            ("NULL", "true branch"),
        ] {
            let source = format!("[[#if {condition} | true branch | false branch]]",);
            assert_eq!(
                resolve_wikidot_parser_functions(&source),
                expected,
                "{condition:?}",
            );
        }
    }

    #[test]
    fn conditional_scan_preserves_utf8_branch_text() {
        for branch in ["\u{041e}", "\u{2003}"] {
            let source = format!("[[#if 1 | {branch} | hidden]]");

            assert_eq!(resolve_wikidot_parser_functions(&source), branch);
        }
    }

    #[test]
    fn first_closer_owns_block_and_nested_branch_text() {
        let source = concat!(
            "[[#ifexpr 1 | [[span data-value=\"a|b\"]]shown[[/span]] | hidden]]",
            "[[#if 1 | [[#ifexpr 0 | no | nested]] | outer-hidden]]",
            "[[#if 1 | [[a href=\"/target\" | linked ]][[#if 1 | adjacent | no]] | hidden]]",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            concat!(
                "[[span data-value=\"a|b\"shown[[/span]] | hidden]]",
                "[[#ifexpr 0 | outer-hidden]]",
                "[[a href=\"/target\" | linked ]][[#if 1 | adjacent | no]]",
            ),
        );
    }

    #[test]
    fn resolves_crossing_listpages_link_conditionals() {
        let source = concat!(
            "[[#ifexpr 0-0>0 | [[a class=\"point\" href=\"https://scp-jp.wikidot.com/example\" ",
            "style=\"bottom: calc(172px + 0px * sin(56)); left: calc(172px + 0px * cos(56));\" | ",
            "]][[#ifexpr 0-0>0 | ] | ]][[#ifexpr 0-0>0 | ] | ]]",
            "[[#ifexpr 0-0>0 | [[/a | ]][[#ifexpr 0-0>0 | ] | ]][[#ifexpr 0-0>0 | ] | ]]",
        );

        assert_eq!(resolve_wikidot_parser_functions(source), "");
    }

    #[test]
    fn crossing_link_fallback_rejects_an_unclosed_explicit_false_branch() {
        for (source, expected) in [
            (
                concat!(
                    "[[#if 1 | selected | [[a href=\"/x\" | hidden ]]",
                    "[[#if 1 | adjacent | no]]",
                ),
                "[[#if 1 | selected | [[a href=\"/x\" | hidden ]]adjacent",
            ),
            (
                concat!(
                    "[[#if 0 | prefix [[a href=\"/x\" | hidden ]]",
                    "[[#if 1 | adjacent | no]]",
                ),
                "[[#if 0 | prefix [[a href=\"/x\" | hidden ]]adjacent",
            ),
            (
                concat!(
                    "[[#if 0 | [[a href=\"/target\" | linked ]]",
                    "[[#if 1 | nested | no]] | explicit false",
                ),
                "[[#if 0 | [[a href=\"/target\" | linked ]]nested | explicit false",
            ),
        ] {
            assert_eq!(resolve_wikidot_parser_functions(source), expected);
        }
    }

    #[test]
    fn crossing_link_fallback_requires_a_complete_adjacent_conditional() {
        let source = concat!(
            "[[#ifexpr 0 | [[a href=\"/x\" | hidden ]]",
            "[[#if 1 | open",
        );

        assert_eq!(resolve_wikidot_parser_functions(source), source);
    }

    #[test]
    fn crossing_link_must_be_the_first_structural_true_branch_token() {
        for (source, expected) in [
            (
                concat!(
                    "[[#ifexpr 0 | [[#if 1 | prefix | no]] ",
                    "[[a href=\"/x\" | hidden ]]",
                    "[[#if 1 | adjacent | no]]",
                ),
                "prefix [[a href=\"/x\" | hidden ]]adjacent",
            ),
            (
                concat!(
                    "[[#ifexpr 0 | [[a href=\"/one\" | first ]] ",
                    "[[a href=\"/two\" | second ]]",
                    "[[#if 1 | adjacent | no]]",
                ),
                concat!(
                    "[[#ifexpr 0 | [[a href=\"/one\" | first ]] ",
                    "[[a href=\"/two\" | second ]]adjacent",
                ),
            ),
        ] {
            assert_eq!(resolve_wikidot_parser_functions(source), expected);
        }
    }

    #[test]
    fn crossing_link_rejects_a_double_pipe_true_branch_prefix() {
        let source = concat!(
            "[[#ifexpr 0 | || [[a href=\"/x\" | hidden ]]",
            "[[#if 1 | adjacent | no]]",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            "[[#ifexpr 0 | || [[a href=\"/x\" | hidden ]]adjacent",
        );
    }

    #[test]
    fn crossing_link_rejects_a_terminal_false_separator() {
        let source = concat!(
            "[[#ifexpr 0 | [[a href=\"/x\" | hidden ]]",
            "[[#if 1 | adjacent | no]]|",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            "[[#ifexpr 0 | [[a href=\"/x\" | hidden ]]adjacent|",
        );
    }

    #[test]
    fn crossing_link_requires_a_structurally_valid_adjacent_conditional() {
        let source = concat!(
            "[[#ifexpr 0 | [[a href=\"/x\" | hidden ]]",
            "[[#if malformed]]",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            "[[#ifexpr 0 | [[a href=\"/x\" | hidden ]]",
        );
    }

    #[test]
    fn crossing_link_fallback_keeps_the_first_candidate() {
        let source = concat!(
            "[[#ifexpr 0 | [[a href=\"/one\" | first ]]",
            "[[#if 1 | adjacent | no]]",
            "[[a href=\"/two\" | outside ]]",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            "adjacent[[a href=\"/two\" | outside ]]",
        );
    }

    #[test]
    fn crossing_link_lookahead_is_strictly_anchored() {
        assert!(is_wikidot_conditional_opener("[[#ifexpr 1 | yes | no]]"));
        assert!(!is_wikidot_conditional_opener("[[#IF 1 | yes | no]]"));
        assert!(!is_wikidot_conditional_opener(
            "prefix [[#ifexpr 1 | yes | no]]",
        ));
        assert!(!is_wikidot_conditional_opener("[[#ifexpr]"));

        let links = "[[a href=\"/x\" | x ]]x".repeat(2_000);
        let source = format!("[[#ifexpr 0 | {links}");
        assert_eq!(resolve_wikidot_parser_functions(&source), source);
    }

    #[test]
    fn repeated_crossing_links_do_not_rescan_the_remaining_document() {
        let unit = concat!(
            "[[#ifexpr 0 | [[a href=\"/x\" | ]]",
            "[[#ifexpr 0 | ] | ]]",
            "[[#ifexpr 0 | ] | ]]",
            "[[#ifexpr 0 | [[/a | ]]",
            "[[#ifexpr 0 | ] | ]]",
            "[[#ifexpr 0 | ] | ]]",
        );
        let source = unit.repeat(200);
        let literal_regions = LiteralRegionIndex::for_parser_functions(&source);
        let delimiter_index = WikidotDelimiterIndex::new(&source, &literal_regions);
        assert!(delimiter_index.is_unmatched_opener(0));
        assert!(delimiter_index.is_unmatched_opener(unit.len()));
        let mut scan_budget = ConditionalScanBudget { remaining: 256 };
        let result = find_conditional_parts_indexed(
            &source,
            "[[#ifexpr ".len(),
            &literal_regions,
            &delimiter_index,
            &mut scan_budget,
        );

        assert!(
            matches!(result, ConditionalSearch::CrossingLink(_),),
            "{result:?}"
        );

        let resolved = resolve_wikidot_parser_functions(&source);
        assert!(
            resolved.is_empty(),
            "{} bytes of repeated crossing source remain after the bounded passes",
            resolved.len(),
        );

        let scan_work = |source: &str| {
            let mut candidate_budget = CandidateBudget::default();
            let mut scan_budget = ConditionalScanBudget::new(source.len());
            let initial = scan_budget.remaining;
            let _ = resolve_function_pass(
                source,
                WikidotParserFunctionOptions::default(),
                false,
                false,
                false,
                &mut candidate_budget,
                &mut scan_budget,
            );
            initial - scan_budget.remaining
        };
        let work_200 = scan_work(&source);
        let source_400 = unit.repeat(400);
        let work_400 = scan_work(&source_400);
        assert!(
            work_400 <= work_200.saturating_mul(2).saturating_add(unit.len()),
            "conditional scan work must scale linearly: 200={work_200}, 400={work_400}",
        );
    }

    #[test]
    fn crossing_link_fallback_rejects_unevidenced_conditions() {
        for (source, expected) in [
            (
                concat!(
                    "[[#if 0 | [[a href=\"/x\" | hidden ]]",
                    "[[#if 1 | adjacent | no]]",
                ),
                "[[#if 0 | [[a href=\"/x\" | hidden ]]adjacent",
            ),
            (
                concat!(
                    "[[#ifexpr 1 | [[a href=\"/x\" | selected ]]",
                    "[[#if 1 | adjacent | no]]",
                ),
                "[[#ifexpr 1 | [[a href=\"/x\" | selected ]]adjacent",
            ),
            (
                concat!(
                    "[[#ifexpr 1/0 | [[a href=\"/x\" | error ]]",
                    "[[#if 1 | adjacent | no]]",
                ),
                "[[#ifexpr 1/0 | [[a href=\"/x\" | error ]]adjacent",
            ),
        ] {
            assert_eq!(resolve_wikidot_parser_functions(source), expected);
        }
    }

    #[test]
    fn first_nested_closer_recovers_an_unclosed_outer_conditional() {
        let source = concat!(
            "[[#ifexpr 0 || 1 | chosen | hidden]] ",
            "[[#if 1 | open [[#if 1 | nested | no]]",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            "chosen open [[#if 1",
        );
    }

    #[test]
    fn preserves_parser_functions_in_literal_regions() {
        let source = concat!(
            "[[code]]\n[[#expr 1+1]]\n[[/code]]\n",
            "> [[html]]\n> [[#ifexpr 1 | html | hidden]]\n> [[/html]]\n",
            "[[raw]]\n[[#if 1 | raw | hidden]]\n[[/raw]]\n",
            "@@[[#expr 2+2]]@@\n",
            "[!-- [[#if 1 | comment | hidden]] --]\n",
            "[[code]]same-line[[/code]][[#expr 4+4]]\n",
            "[[#expr 3+3]]",
        );

        assert_eq!(
            resolve_wikidot_parser_functions(source),
            concat!(
                "[[code]]\n[[#expr 1+1]]\n[[/code]]\n",
                "> [[html]]\n> html\n> [[/html]]\n",
                "[[raw]]\nraw\n[[/raw]]\n",
                "@@[[#expr 2+2]]@@\n",
                "[!-- comment --]\n",
                "[[code]]same-line[[/code]]8\n",
                "6",
            ),
        );
    }

    #[test]
    fn emits_exact_generic_runtime_errors() {
        for (source, expected) in [
            (
                "[[#expr unknown(1)]]",
                r#"run-time error: undefined function "unknown""#,
            ),
            ("[[#expr 1/0]]", "run-time error: division by zero"),
            ("[[#expr 1/0+1]]", "run-time error: division by zero"),
            ("[[#expr 1%0]]", "run-time error: rest-division by zero"),
            (
                "[[#ifexpr 1/0 | leaked | hidden]]",
                "run-time error: division by zero",
            ),
        ] {
            assert_eq!(resolve_wikidot_parser_functions(source), expected);
        }
    }

    #[test]
    fn options_api_supports_caller_evidenced_zero_operator_policy() {
        let options = WikidotParserFunctionOptions {
            zero_operator_policy: WikidotZeroOperatorPolicy::ReplaceOperationWithZero,
        };
        assert_eq!(
            resolve_wikidot_parser_functions_with_options(
                "[[#expr 1/0+1]] [[#expr 5%0+2]]",
                options,
            ),
            "1 2",
        );
    }

    #[test]
    fn invalid_inputs_emit_the_live_runtime_diagnostics() {
        for (source, expected) in [
            (
                "[[#expr abs(1,2)]]",
                "run-time error: too many arguments for function \"abs\"(1 -> 2)",
            ),
            (
                "[[#expr 1 + <script>]]",
                "run-time error: too few parameters for operator \"+\" (2 -> 1)",
            ),
        ] {
            assert_eq!(resolve_wikidot_parser_functions(source), expected);
        }
    }

    #[test]
    fn expressions_beyond_the_old_256_byte_limit_still_evaluate() {
        let expression = format!("{}1", "1+".repeat(129));
        let source = format!("[[#expr {expression}]]");
        assert_eq!(resolve_wikidot_parser_functions(&source), "130");
    }

    #[test]
    fn document_candidate_limit_is_deterministic() {
        let source = "[[#expr 1]]".repeat(MAX_DOCUMENT_CANDIDATES + 1);
        let resolved = resolve_wikidot_parser_functions(&source);

        assert_eq!(resolved.matches("[[#expr 1]]").count(), 1);
        assert_eq!(resolved.matches('1').count(), MAX_DOCUMENT_CANDIDATES + 1);
        assert!(resolved.ends_with("[[#expr 1]]"));
    }

    #[test]
    fn malformed_conditional_scan_work_is_document_bounded() {
        let malformed = "[[#if ".repeat(MAX_DOCUMENT_CANDIDATES);
        let valid = "[[#if 1 | selected | hidden]]";
        let source = format!("{malformed}{valid}");

        let resolved = resolve_wikidot_parser_functions(&source);

        assert_eq!(resolved, source);
    }

    #[test]
    fn unmatched_ifexpr_prefix_recovery_spends_a_document_budget() {
        let source = "[[#ifexpr ".repeat(60_000) + "]]";
        let regions = LiteralRegionIndex::for_parser_functions(&source);
        let mut candidates = CandidateBudget::default();
        let mut scan_budget = ConditionalScanBudget::new(source.len());

        let replacements = scan_replacements(
            FunctionSource {
                syntax: &source,
                values: &source,
                provenance: None,
            },
            WikidotParserFunctionOptions::default(),
            false,
            false,
            &regions,
            &mut candidates,
            &mut scan_budget,
        );

        assert!(replacements.is_empty());
        assert_eq!(scan_budget.remaining, 0);
        assert!(candidates.remaining > MAX_DOCUMENT_CANDIDATES / 2);
    }

    #[test]
    fn incomplete_parser_function_recovery_stops_at_the_scan_budget() {
        let two_probes = 2 * "[[#ifexpr ".len();
        for (source, remaining) in [
            ("[[#if [[a href=x]]", two_probes),
            ("[[#ifexpr [[a]]", two_probes - 1),
            ("[[#ifexpr [[a]]", two_probes),
            ("[[#ifexpr [[a]]", two_probes + "[[a]".len()),
            ("[[#expr x", 0),
        ] {
            let regions = LiteralRegionIndex::for_parser_functions(source);
            let mut budget = ConditionalScanBudget { remaining };
            let replacements = scan_replacements(
                FunctionSource {
                    syntax: source,
                    values: source,
                    provenance: None,
                },
                WikidotParserFunctionOptions::default(),
                false,
                true,
                &regions,
                &mut CandidateBudget::default(),
                &mut budget,
            );
            assert!(replacements.is_empty(), "{source}");
            assert_eq!(budget.remaining, 0, "{source}");
        }
        let options = WikidotParserFunctionOptions::default();
        for source in ["[[#if [[a href=x", "[[#ifexpr missing"] {
            assert_eq!(
                resolve_wikidot_parser_functions_with_options(source, options),
                source
            );
        }
        let mut source = "[[#expr \n".to_owned();
        substitute_wikidot(&mut source);
        assert_eq!(source, "[[#expr \n");
    }

    #[test]
    fn standard_preprocess_resolves_before_quote_compatibility_and_typography() {
        let mut source =
            concat!(">[[#expr 7*6]]\n", "> [[#if 1 | ``selected'' | hidden]]\n",)
                .to_owned();

        crate::preprocess_for_layout(&mut source, crate::layout::Layout::Wikidot);

        assert_eq!(source, "> “selected”");
    }

    #[test]
    fn nested_if_and_ifexpr_preserve_single_pass_live_boundaries() {
        let mut nested_if = "[[#if 1 | [[#if 0 | X | Y ]] | Z ]]".to_owned();
        crate::preprocess_for_layout(&mut nested_if, crate::layout::Layout::Wikidot);
        assert_eq!(nested_if, "[[#if 0 | Z ]]");

        let mut nested_ifexpr = "[[#ifexpr 1 | [[#expr 2+3]] | NO ]]".to_owned();
        crate::preprocess_for_layout(&mut nested_ifexpr, crate::layout::Layout::Wikidot);
        assert_eq!(nested_ifexpr, "[[#expr 2+3 | NO ]]");

        let mut comment_in_ifexpr = "[[#ifexpr 1 [!-- c --] == 1 | yes | no]]".to_owned();
        crate::preprocess_for_layout(
            &mut comment_in_ifexpr,
            crate::layout::Layout::Wikidot,
        );
        assert_eq!(comment_in_ifexpr, "syntax error near ``");
    }

    #[test]
    fn ifexpr_chained_comparisons_match_left_to_right_rpn_semantics() {
        for (source, expected) in [
            ("[[#ifexpr 1==2<3 | yes | no]]", "yes"),
            ("[[#ifexpr 1<2==1 | yes | no]]", "yes"),
            ("[[#ifexpr 1<2<3 | yes | no]]", "no"),
            ("[[#ifexpr 3>2>1 | yes | no]]", "no"),
            ("[[#ifexpr 1==2==0 | yes | no]]", "yes"),
            ("[[#expr 1==2<3]]", "true"),
            ("[[#expr 1<2==1]]", "true"),
            ("[[#expr 1<2<3]]", "false"),
        ] {
            let mut output = source.to_owned();
            crate::preprocess_for_layout(&mut output, crate::layout::Layout::Wikidot);
            assert_eq!(output, expected, "{source}");
        }
    }

    #[test]
    fn expr_and_ifexpr_match_live_null_comparison_and_superseded_s107_cases() {
        for (source, expected) in [
            ("[[#expr null < -1]]", "true"),
            ("[[#expr null > -1]]", "false"),
            ("[[#ifexpr null < -1 | yes | no]]", "yes"),
            ("[[#ifexpr null > -1 | yes | no]]", "no"),
            (
                "[[#expr ABS(-2)]]",
                r#"run-time error: undefined function "ABS""#,
            ),
            (
                "[[#expr Abs(-2)]]",
                r#"run-time error: undefined function "Abs""#,
            ),
            (
                "[[#expr abs(4]]",
                "parser error: incorrect nesting of `(` and `)`",
            ),
            ("[[#expr\n1+1]]", "[[#expr\n1+1]]"),
            ("[[#ifexpr\n1 | yes | no]]", "[[#ifexpr\n1 | yes | no]]"),
            ("[[#expr\x0b1+1]]", "[[#expr\x0b1+1]]"),
            ("[[#expr\x0c1+1]]", "[[#expr\x0c1+1]]"),
        ] {
            assert_eq!(
                resolve_wikidot_parser_functions(source),
                expected,
                "{source}"
            );
        }
    }

    #[test]
    fn crossing_bracket_if_and_residual_recovery_match_wikidot_render() {
        fn render_wikidot(source: &str) -> String {
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, crate::layout::Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        }

        for (source, expected) in [
            ("[[#if 1 | [[a]] | no]]", "<p>[[a | no]]</p>"),
            ("[[#if 0 | yes | [[a]]]]", "<p>[[a]]</p>"),
            (
                "[[#if 1 | [[#expr 1+1]] | no]]",
                "<p>[<a href=\"#expr\">1+1 | no</a>]</p>",
            ),
            (
                "[[#if 0 | yes | [[#expr 1+1]]]]",
                "<p>[<a href=\"#expr\">1+1</a>]</p>",
            ),
            (
                "[[#if 1 | [[code]]x[[/code]] | no]]",
                "<p>[[codex[<a href=\"/code]]\">| no</a>]</p>",
            ),
            (
                "[[#if 0 | yes | [[code]]x[[/code]]]]",
                "<p>[[codex[[/code]]]]</p>",
            ),
            (
                "[[#if 0 | yes | [[code]]x[[/code]]y]]",
                "<p>[[codex[[/code]]y]]</p>",
            ),
            (
                "[[#if 1 | [[code]]x[[/code]]| no]]",
                "<p>[[codex[<a href=\"/code]]|\">no</a>]</p>",
            ),
            ("[[#if 0 | yes | [[a]]x[[/a]]]]", "<p>[[ax[[/a]]]]</p>"),
            (
                "[[#ifexpr 0 | yes | [[code]]x[[/code]]]]",
                "<p>[[codex[[/code]]]]</p>",
            ),
            ("[!--[[#ifexpr |b --]", ""),
            ("[!--[[#if |b --]", ""),
            ("[!--[[#expr 1 --]", ""),
            ("[!--[[#ifexpr |b --]x]", "<p>x]</p>"),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source}");
        }
    }

    #[test]
    fn expr_and_ifexpr_preserve_utf8_truncation_marker_and_strip_authored_ufffd() {
        fn render_wikidot(source: &str) -> String {
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, crate::layout::Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        }
        for (source, expected) in [
            ("[[#expr 1 + 日本語]]", "<p>syntax error near `日本語`</p>"),
            (
                "[[#expr 1 \"あいうえおかきくけこさしすせそ\"]]",
                "<p>syntax error near `&quot;あいう`</p>",
            ),
            (
                "[[#expr 1 あいうえおかきくけこ]]",
                "<p>syntax error near `あいう\u{fffd}`</p>",
            ),
            (
                "[[#expr 1 + 2 * 🎉🎊🎈]]",
                "<p>syntax error near `🎉🎊\u{fffd}`</p>",
            ),
            (
                "[[#expr 1 あいうえお\n+ 2]]",
                "<p>syntax error near `あいう\u{fffd}`</p>",
            ),
            (
                "[[#ifexpr 1 あいうえお\n+ 2 | yes | no]]",
                "<p>syntax error near `あいう\u{fffd}`</p>",
            ),
            (
                "[[#ifexpr 1/0 + @ | yes | no]]",
                "<p>syntax error near `@`</p>",
            ),
            ("[[#expr 1 + \u{fffd}]]", "<p>syntax error near ``</p>"),
            (
                "[[#expr 1 + \u{fffd}abc]]",
                "<p>syntax error near `abc`</p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source}");
        }
    }
}

#[cfg(test)]
mod targeted_parser_function_edge_tests {
    use super::*;

    #[test]
    fn budgets_and_delimiter_index_cover_exhaustion_and_overflow() {
        let mut scan = ConditionalScanBudget { remaining: 0 };
        assert!(!scan.take());
        let mut candidate = CandidateBudget { remaining: 0 };
        assert!(!candidate.take());

        let overflow = "[[".repeat(MAX_UNMATCHED_DELIMITERS + 1);
        let literal = LiteralRegionIndex::for_parser_functions(&overflow);
        let delimiter = WikidotDelimiterIndex::new(&overflow, &literal);
        assert!(!delimiter.is_unmatched_opener(0));

        let source = "[[a]] [[b";
        let literal = LiteralRegionIndex::for_parser_functions(source);
        let delimiter = WikidotDelimiterIndex::new(source, &literal);
        assert!(delimiter.is_unmatched_opener(6));
    }

    #[test]
    fn post_comment_pass_resolves_expressions() {
        let source = "[[#expr 1+1]]";
        let mut budget = CandidateBudget::default();
        let mut scan = ConditionalScanBudget::new(source.len());
        let resolved = resolve_function_pass(
            source,
            WikidotParserFunctionOptions::default(),
            true,
            false,
            false,
            &mut budget,
            &mut scan,
        );
        assert_eq!(resolved, "2");
    }

    #[test]
    fn conditional_resolution_reports_exhausted_scan_branches() {
        let options = WikidotParserFunctionOptions::default();
        let source = "[[#if 1 | x | y]]";
        let body_start = "[[#if ".len();
        let close = source.find("]]").unwrap();
        let literal = LiteralRegionIndex::for_parser_functions(source);
        let delimiter = WikidotDelimiterIndex::new(source, &literal);
        let candidate = ParserFunctionCandidate {
            body_start,
            kind: ParserFunctionKind::If,
        };
        let mut scan = ConditionalScanBudget {
            remaining: close - body_start + 1,
        };
        let result = resolve_conditional_candidate(
            FunctionSource {
                syntax: source,
                values: source,
                provenance: None,
            },
            candidate,
            options,
            '\u{fffd}',
            &literal,
            &delimiter,
            &mut scan,
        );
        assert!(matches!(result, ScanResult::Exhausted));

        let crossing = "[[#if 1 | [[a href=\"/x\" | y]] | z]]";
        let close = crossing.find("]]").unwrap();
        let literal = LiteralRegionIndex::for_parser_functions(crossing);
        let delimiter = WikidotDelimiterIndex::new(crossing, &literal);
        let candidate = ParserFunctionCandidate {
            body_start,
            kind: ParserFunctionKind::If,
        };
        let mut scan = ConditionalScanBudget {
            remaining: close - body_start + 1,
        };
        let result = resolve_conditional_candidate(
            FunctionSource {
                syntax: crossing,
                values: crossing,
                provenance: None,
            },
            candidate,
            options,
            '\u{fffd}',
            &literal,
            &delimiter,
            &mut scan,
        );
        assert!(matches!(result, ScanResult::Exhausted));
    }

    #[test]
    fn ifexpr_invalid_condition_returns_not_found() {
        let source = "[[#ifexpr () 1 | yes | no]]";
        let literal = LiteralRegionIndex::for_parser_functions(source);
        let delimiter = WikidotDelimiterIndex::new(source, &literal);
        let candidate = ParserFunctionCandidate {
            body_start: "[[#ifexpr ".len(),
            kind: ParserFunctionKind::IfExpr,
        };
        let mut scan = ConditionalScanBudget::new(source.len());
        let result = resolve_conditional_candidate(
            FunctionSource {
                syntax: source,
                values: source,
                provenance: None,
            },
            candidate,
            WikidotParserFunctionOptions::default(),
            '\u{fffd}',
            &literal,
            &delimiter,
            &mut scan,
        );
        assert!(matches!(result, ScanResult::NotFound));
    }

    #[test]
    fn residual_recovery_and_syntax_helpers_cover_rejections() {
        let literal = LiteralRegionIndex::for_parser_functions("]]");
        let mut scan = ConditionalScanBudget::new(8);
        assert_eq!(
            recover_branch_residual("[[#expr a@]]", 12, 0..12, &literal, &mut scan),
            None,
        );
        let mut scan = ConditionalScanBudget::new(8);
        assert_eq!(
            recover_branch_residual("[[#expr 1a@]]", 9, 0..9, &literal, &mut scan),
            None,
        );
        assert_eq!(find_syntax_error_offset("abc", ""), None);
        assert_eq!(find_syntax_error_offset("abc", "bc"), Some(1));
        assert_eq!(find_syntax_error_offset("xbc y", "bc"), Some(1));
    }

    #[test]
    fn helper_scans_return_exhausted_when_budget_is_zero() {
        let literal = LiteralRegionIndex::default();
        let delimiter = WikidotDelimiterIndex::new("", &literal);
        let candidate = ParserFunctionCandidate {
            body_start: 0,
            kind: ParserFunctionKind::Expr,
        };
        let mut scan = ConditionalScanBudget { remaining: 0 };
        assert!(matches!(
            find_flat_conditional_parts("[[#if 1 | x | y]]", 6, &literal, &mut scan),
            ScanResult::Exhausted,
        ));
        let mut scan = ConditionalScanBudget { remaining: 0 };
        assert!(matches!(
            contains_wikidot_double_bracket_link("[[a]]", 0, 3, &mut scan),
            ScanResult::Exhausted,
        ));
        let mut scan = ConditionalScanBudget { remaining: 0 };
        assert!(matches!(
            resolve_expression_candidate(
                FunctionSource {
                    syntax: "[[#expr 1]]",
                    values: "[[#expr 1]]",
                    provenance: None,
                },
                candidate,
                WikidotParserFunctionOptions::default(),
                '\u{fffd}',
                &literal,
                &mut scan,
            ),
            ScanResult::Exhausted,
        ));
        let mut scan = ConditionalScanBudget { remaining: 0 };
        assert!(matches!(
            resolve_empty_candidate("abc]]", candidate, &literal, &mut scan),
            ScanResult::Exhausted,
        ));
        let mut scan = ConditionalScanBudget { remaining: 0 };
        assert!(matches!(
            find_closer("]]", 0, &literal, &mut scan),
            ScanResult::Exhausted,
        ));
        let mut scan = ConditionalScanBudget { remaining: 0 };
        assert!(matches!(
            find_bytes("abc", 0, b"b", &mut scan),
            ScanResult::Exhausted,
        ));
        let mut scan = ConditionalScanBudget { remaining: 0 };
        assert!(matches!(
            find_conditional_parts_indexed("abc", 0, &literal, &delimiter, &mut scan),
            ConditionalSearch::Exhausted,
        ));
    }

    #[test]
    fn indexed_conditional_scan_covers_literal_skips_and_double_pipes() {
        let literal_source = "@@abc@@";
        let literal = LiteralRegionIndex::for_parser_functions(literal_source);
        let delimiter = WikidotDelimiterIndex::new(literal_source, &literal);
        let mut scan = ConditionalScanBudget::new(literal_source.len() * 32);
        let result = find_conditional_parts_indexed(
            literal_source,
            1,
            &literal,
            &delimiter,
            &mut scan,
        );
        assert!(matches!(result, ConditionalSearch::NotFound));

        let source = "[[#if 1 | [[x]] | y]]";
        let literal = LiteralRegionIndex::for_parser_functions(source);
        let delimiter = WikidotDelimiterIndex::new(source, &literal);
        let mut scan = ConditionalScanBudget::new(source.len() * 32);
        let result = find_conditional_parts_indexed(
            source,
            "[[#if ".len(),
            &literal,
            &delimiter,
            &mut scan,
        );
        assert!(matches!(result, ConditionalSearch::Found(_)));

        let no_separator = "[[#if 1]]";
        let literal = LiteralRegionIndex::for_parser_functions(no_separator);
        let delimiter = WikidotDelimiterIndex::new(no_separator, &literal);
        let mut scan = ConditionalScanBudget::new(no_separator.len() * 32);
        let result = find_conditional_parts_indexed(
            no_separator,
            "[[#if ".len(),
            &literal,
            &delimiter,
            &mut scan,
        );
        assert!(matches!(result, ConditionalSearch::NotFound));

        let pipes = "[[#ifexpr 1 | x || y | z]]";
        let literal = LiteralRegionIndex::for_parser_functions(pipes);
        let delimiter = WikidotDelimiterIndex::new(pipes, &literal);
        let mut scan = ConditionalScanBudget::new(pipes.len() * 32);
        let result = find_conditional_parts_indexed(
            pipes,
            "[[#ifexpr ".len(),
            &literal,
            &delimiter,
            &mut scan,
        );
        assert!(matches!(result, ConditionalSearch::Found(_)));

        for suffix in [" ||", "x"] {
            let confirmed = format!(
                "[[#ifexpr 0 | [[a href=\"/x\" | hidden ]][[#if 1 | adjacent | no]]{suffix}"
            );
            let literal = LiteralRegionIndex::for_parser_functions(&confirmed);
            let delimiter = WikidotDelimiterIndex::new(&confirmed, &literal);
            let mut scan = ConditionalScanBudget::new(confirmed.len() * 32);
            let result = find_conditional_parts_indexed(
                &confirmed,
                "[[#ifexpr ".len(),
                &literal,
                &delimiter,
                &mut scan,
            );
            assert!(matches!(result, ConditionalSearch::CrossingLink(_)));
        }

        for source in [
            "[[#if [[x]] | y | z]]",
            "[[#ifexpr 1 || 2 | y | z]]",
            "[[#ifexpr 1 | y | z | w]]",
        ] {
            let literal = LiteralRegionIndex::for_parser_functions(source);
            let delimiter = WikidotDelimiterIndex::new(source, &literal);
            let mut scan = ConditionalScanBudget::new(source.len() * 32);
            let result = find_conditional_parts_indexed(
                source,
                source.find(' ').unwrap() + 1,
                &literal,
                &delimiter,
                &mut scan,
            );
            assert!(!matches!(result, ConditionalSearch::Exhausted));
        }
    }

    #[test]
    fn synthesized_guard_helpers_cover_split_blocks_and_raw_seams() {
        let mut code = "de".to_owned();
        guard_synthesized_block_openers("[[co", &mut code, "]]");
        assert_eq!(code, "@@@@de");
        let mut module = "le ".to_owned();
        guard_synthesized_block_openers("[[modu", &mut module, "x]]");
        assert_eq!(module, "@@@@le ");
        let mut untouched = "x".to_owned();
        guard_synthesized_block_openers("abc", &mut untouched, "]]");
        assert_eq!(untouched, "x");
        let mut no_close = "de".to_owned();
        guard_synthesized_block_openers("[[co", &mut no_close, "x");
        assert_eq!(no_close, "de");

        let literal = LiteralRegionIndex::default();
        let mut empty = String::new();
        guard_synthesized_raw_seams("@", &mut empty, "@", 1, &literal);
        assert_eq!(empty, "{{}}");
        let mut raw = "@x".to_owned();
        guard_synthesized_raw_seams("@", &mut raw, "", 1, &literal);
        assert_eq!(raw, "{{}}@x");
    }
}
