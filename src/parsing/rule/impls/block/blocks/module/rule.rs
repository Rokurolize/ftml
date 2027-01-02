/*
 * parsing/rule/impls/block/blocks/module/rule.rs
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

use super::ModuleRule;
use super::mapping::get_module_rule_with_name;
use super::plan::{
    build_wikidot_module_empty_plan, has_later_line_start_module_closer_outside_hidden,
};
use super::prelude::*;
use crate::parsing::ParagraphSplitKind;
use crate::parsing::rule::impls::block::parser::{
    BlockBodyStart, WikidotNestedModuleKind, classify_wikidot_nested_module,
    wikidot_has_later_line_start_module_closer,
};
use crate::tree::{
    AnchorTarget, AttributeMap, LinkLabel, LinkLocation, LinkType, Module,
};
use crate::wikidot_code::WikidotCodeCandidate;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

pub const BLOCK_MODULE: BlockRule = BlockRule {
    kind: BlockKind::Module,
    name: "block-module",
    accepts_names: &["module", "module654"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn,
};

fn empty_runtime_module_element<'t>(
    subname: &'t str,
    arguments: Arguments<'t>,
) -> Element<'t> {
    runtime_module_element(subname, arguments, Cow::Borrowed(""))
}

fn runtime_module_element<'t>(
    name: &'t str,
    arguments: Arguments<'t>,
    body: Cow<'t, str>,
) -> Element<'t> {
    let arguments = arguments.into_raw_vec();
    let module = if name.eq_ignore_ascii_case("CountPages") {
        Module::CountPages { arguments, body }
    } else {
        Module::Runtime {
            name: Cow::Borrowed(name),
            arguments,
            body,
        }
    };
    Element::Module(Box::new(module))
}

fn consume_module_same_line_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    name: &str,
    subname: &str,
) -> Result<bool, ParseError> {
    let has_separator =
        parser.wikidot_module_head_has_separator(opener_start, name, subname);
    if has_separator && parser.consume_wikidot_module_same_line_close(&BLOCK_MODULE)? {
        return Ok(true);
    }
    let _ = parser.take_wikidot_module_empty_body();
    Err(parser.make_err(ParseErrorKind::RuleFailed))
}

fn resolve_inline_unknown_module_owner_end<'r, 't>(
    parser: &mut Parser<'r, 't>,
    has_body_end: bool,
) -> Result<usize, ParseError> {
    if has_body_end {
        let _ = parser.get_body_text(&BLOCK_MODULE)?;
    }
    Ok(parser.current().span_start())
}

fn consume_module_body_or_closer<'r, 't>(
    parser: &mut Parser<'r, 't>,
    closer: Option<WikidotModuleCloser>,
) -> Result<Cow<'t, str>, ParseError> {
    match closer {
        Some(closer) => consume_wikidot_module_body_at(parser, closer),
        None => parser.get_body_text(&BLOCK_MODULE),
    }
}

fn resolve_nested_module_body<'r, 't>(
    nested_kind: WikidotNestedModuleKind,
    probe: &mut Parser<'r, 't>,
    body: Cow<'t, str>,
) -> Option<Cow<'t, str>> {
    if should_emit_empty_nested_module(nested_kind, probe) {
        return None;
    }
    match nested_kind {
        WikidotNestedModuleKind::None
        | WikidotNestedModuleKind::EmptyInnerWhitespace
        | WikidotNestedModuleKind::EmptyInnerZeroBytes => Some(body),
        WikidotNestedModuleKind::NonEmptyInner => {
            let mut extra = Cow::Borrowed("");
            let mut consumed_extra = false;
            while wikidot_module_extra_closer_ahead(probe) {
                let mut next_probe = probe.clone();
                let Ok(next) = next_probe.get_body_text(&BLOCK_MODULE) else {
                    break;
                };
                *probe = next_probe;
                extra = Cow::Owned(format!("{extra}{next}"));
                consumed_extra = true;
            }
            consumed_extra.then(|| Cow::Owned(format!("{body}{extra}")))
        }
    }
}

fn should_emit_empty_nested_module(
    nested_kind: WikidotNestedModuleKind,
    probe: &Parser<'_, '_>,
) -> bool {
    matches!(nested_kind, WikidotNestedModuleKind::EmptyInnerZeroBytes)
        && wikidot_has_later_line_start_module_closer(probe)
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing module block (in-head {in_head})");
    parser.check_page_syntax()?;
    assert!(!flag_star, "Module doesn't allow star flag");
    assert!(!flag_score, "Module doesn't allow score flag");
    assert_block_name(&BLOCK_MODULE, name);

    if parser.native_blockquote_depth().is_some() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.wikidot_footnote_zone_blocks(opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy() && module_opener_has_leading_space(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !wikidot_module_opener_has_separator(parser, opener_start, name)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && name.eq_ignore_ascii_case("module")
        && let Some(module) = super::legacy_list_pages::recover(parser, opener_start)
    {
        parser.record_wikidot_module_end(parser.current().span_start());
        return ok!(false; Element::Module(Box::new(module)));
    }

    let (subname, arguments, body_start) = parser
        .get_module_head_name_map_with_body_start_wikidot(&BLOCK_MODULE, in_head)?;

    if parser.settings().layout.legacy()
        && let Some(literal) = wikidot_extra_bracket_css_literal(parser, opener_start)
    {
        let (lines, end) = match literal.strip_suffix('\n') {
            Some(lines) => (lines, "\n"),
            None => (literal, ""),
        };
        let mut elements = Vec::new();
        for line in lines.split('\n') {
            if !elements.is_empty() {
                elements.push(Element::LineBreak);
            }
            elements.push(text!(line));
        }
        if !end.is_empty() {
            elements.push(text!(end));
        }
        return ok!(true; elements);
    }

    if parser.settings().layout.legacy() && !wikidot_valid_module_name(subname) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let resolved_module = get_module_rule_with_name(subname).filter(|rule| {
        !(parser.settings().layout.legacy() && rule.name == "module-count-pages")
    });
    let owns_opener_line = resolved_module.is_some_and(|rule| rule.owns_opener_line);
    let (wikidot_boundary, has_nested_module) = if parser.settings().layout.legacy() {
        let scan = scan_wikidot_module_boundary(parser, parser.current().span_start());
        let nested = scan.has_nested_module;
        ((!nested).then_some(scan), nested)
    } else {
        (None, false)
    };
    let zero_byte_closer = (parser.settings().layout.legacy()
        && body_start == BlockBodyStart::NextPhysicalLine)
        .then(|| wikidot_boundary.as_ref().and_then(|scan| scan.closer))
        .flatten()
        .filter(|closer| closer.start == parser.current().span_start())
        .map(|closer| closer.start);
    let should_consult_plan = parser.settings().layout.legacy()
        && body_start == BlockBodyStart::NextPhysicalLine
        && (has_nested_module
            || zero_byte_closer.is_some_and(|closer_start| {
                let hidden = hidden_precedence_ranges(parser);
                has_later_line_start_module_closer_outside_hidden(
                    parser.full_text().inner().as_bytes(),
                    &hidden,
                    closer_start + "[[/module]]".len(),
                )
            }));
    let cached_plan = if should_consult_plan {
        Some(match parser.wikidot_module_empty_plan() {
            Some(plan) => plan,
            None => {
                let plan = Rc::new(build_wikidot_module_empty_plan(parser));
                parser.cache_wikidot_module_empty_plan(Rc::clone(&plan));
                plan
            }
        })
    } else if parser.settings().layout.legacy() {
        parser.wikidot_module_empty_plan()
    } else {
        None
    };
    if let Some(plan) = cached_plan.as_ref()
        && body_start == BlockBodyStart::NextPhysicalLine
        && plan.literal_upper.contains(&opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let empty_plan_entry = cached_plan
        .as_ref()
        .and_then(|plan| plan.entries.get(&opener_start).copied())
        .filter(|entry| {
            should_consult_plan
                || (body_start == BlockBodyStart::Inline && entry.synthetic_newline)
        })
        .filter(|entry| {
            !(entry.consumed_closer.is_some()
                && zero_byte_closer.is_none()
                && resolved_module.is_some_and(|rule| rule.name == "module-css"))
        });

    if let Some(entry) = empty_plan_entry {
        if let Some(closer_start) = entry.consumed_closer
            && resolved_module.is_some_and(|rule| rule.name == "module-css")
        {
            let closer = WikidotModuleCloser {
                start: closer_start,
                body_end: closer_start,
            };
            let css = consume_wikidot_module_body_at(parser, closer)?;
            parser.record_wikidot_module_end(parser.current().span_start());
            let elements = Elements::from(super::modules::wikidot_css_output(
                css,
                arguments,
                subname.eq_ignore_ascii_case("SCSS"),
            ));
            return success_elements_with_paragraph_safety(false, elements, Vec::new());
        }
        parser.mark_wikidot_module_empty_body();
        let result = (|| {
            if let Some(closer_start) = entry.consumed_closer {
                let closer = WikidotModuleCloser {
                    start: closer_start,
                    body_end: closer_start,
                };
                let _ = consume_wikidot_module_body_at(parser, closer)?;
                parser.record_wikidot_module_end(parser.current().span_start());
            }
            match resolved_module {
                Some(module_rule) => invoke_module_rule(
                    parser,
                    module_rule,
                    subname,
                    arguments,
                    opener_start,
                ),
                None => ok!(false; empty_runtime_module_element(subname, arguments)),
            }
        })();
        let _ = parser.take_wikidot_module_empty_body();
        return result;
    }

    let reemit_code_or_html = wikidot_boundary
        .as_ref()
        .is_some_and(|scan| scan.closer.is_some() && scan.has_code_or_html);
    if reemit_code_or_html {
        parser.mark_wikidot_module_empty_body();
    }

    let mut same_line_close_consumed = false;
    if parser.settings().layout.legacy()
        && !owns_opener_line
        && body_start == BlockBodyStart::Inline
        && !parser.wikidot_module_head_rest_is_line_end()?
    {
        same_line_close_consumed =
            consume_module_same_line_close(parser, opener_start, name, subname)?;
    }

    let module_rule = match resolved_module {
        Some(rule) => rule,
        None if parser.settings().layout.legacy() => {
            let is_standard_runtime = Module::is_wikidot_standard_runtime_name(subname);
            if reemit_code_or_html {
                if is_standard_runtime {
                    return ok!(false; empty_runtime_module_element(subname, arguments));
                }
                return ok!(false; wikidot_unknown_module_error(subname));
            }
            let has_body_end = match wikidot_boundary.as_ref() {
                Some(scan) => scan.closer.is_some(),
                None => parser.has_body_end_block(&BLOCK_MODULE),
            };
            if arguments.is_empty()
                && body_start == BlockBodyStart::Inline
                && !same_line_close_consumed
                && parser.current().token != Token::InputEnd
            {
                let source = parser.full_text().inner();
                let owner_end =
                    resolve_inline_unknown_module_owner_end(parser, has_body_end)?;
                return ok!(true; text!(&source[opener_start..owner_end]));
            }
            if has_body_end && body_start == BlockBodyStart::NextPhysicalLine {
                let mut probe = parser.clone();
                probe.module_line_start_closer = true;
                let body = match wikidot_boundary.as_ref().and_then(|scan| scan.closer) {
                    Some(closer) => consume_wikidot_module_body_at(&mut probe, closer),
                    None => probe.get_body_text(&BLOCK_MODULE),
                };
                let body = match body {
                    Ok(body) => body,
                    Err(error) if error.kind() == ParseErrorKind::EndOfInput => {
                        return ok!(false; empty_runtime_module_element(subname, arguments));
                    }
                    Err(error) => return Err(error),
                };
                if wikidot_module_body_blank(&body) {
                    return ok!(false; empty_runtime_module_element(subname, arguments));
                }
                let nested_kind = if wikidot_boundary.is_some() {
                    WikidotNestedModuleKind::None
                } else {
                    classify_wikidot_nested_module(&body)
                };
                let Some(body) =
                    resolve_nested_module_body(nested_kind, &mut probe, body)
                else {
                    return ok!(false; empty_runtime_module_element(subname, arguments));
                };
                parser.update(&probe);
                parser.record_wikidot_module_end(parser.current().span_start());
                return ok!(false; runtime_module_element(subname, arguments, body));
            }
            let body = if !same_line_close_consumed && has_body_end {
                consume_module_body_or_closer(
                    parser,
                    wikidot_boundary.as_ref().and_then(|scan| scan.closer),
                )?
            } else {
                Cow::Borrowed("")
            };
            parser.record_wikidot_module_end(parser.current().span_start());
            if is_standard_runtime {
                return ok!(false; runtime_module_element(subname, arguments, body));
            }
            return ok!(false; wikidot_unknown_module_error(subname));
        }
        None => return Err(parser.make_err(ParseErrorKind::NoSuchModule)),
    };

    if same_line_close_consumed {
        parser.mark_wikidot_module_empty_body();
    } else if parser.settings().layout.legacy() && !module_rule.reads_body {
        match wikidot_boundary.as_ref() {
            Some(scan) if scan.closer.is_none() => {
                parser.mark_wikidot_module_empty_body()
            }
            Some(scan) if scan.closer.is_some() && !reemit_code_or_html => {
                let closer = scan.closer.expect("closer presence checked");
                let mut probe = parser.clone();
                if let Ok(body) = consume_wikidot_module_body_at(&mut probe, closer)
                    && !wikidot_module_body_blank(&body)
                {
                    parser.update(&probe);
                }
            }
            _ => parser.skip_wikidot_module_body(&BLOCK_MODULE),
        }
    }

    if parser.settings().layout.legacy()
        && module_rule.reads_body
        && body_start == BlockBodyStart::NextPhysicalLine
        && wikidot_boundary
            .as_ref()
            .is_some_and(|scan| scan.closer.is_none())
    {
        parser.mark_wikidot_module_empty_body();
    }

    invoke_module_rule(parser, module_rule, subname, arguments, opener_start)
}

fn invoke_module_rule<'r, 't>(
    parser: &mut Parser<'r, 't>,
    module_rule: &'static ModuleRule,
    subname: &'t str,
    arguments: Arguments<'t>,
    opener_start: usize,
) -> ParseResult<'r, 't, Elements<'t>> {
    parser.set_module(module_rule);

    let output = (module_rule.parse_fn)(parser, subname, arguments, opener_start)?;
    let (elements, errors, paragraph_safe) = output.into();
    let _ = parser.take_wikidot_module_empty_body();

    if parser.settings().layout.legacy() && !paragraph_safe {
        parser.record_wikidot_module_end(parser.current().span_start());
    }

    let mut success =
        success_elements_with_paragraph_safety(paragraph_safe, elements, errors);
    if parser.take_wikidot_module_line_vanished()
        && let Ok(success) = &mut success
    {
        let count = match &success.item {
            Elements::None => 0,
            Elements::Single(_) => 1,
            Elements::Multiple(elements) => elements.len(),
        };
        if count > 0 {
            success.paragraph_split = Some(vec![
                (0, true, ParagraphSplitKind::Paragraph),
                (count, true, ParagraphSplitKind::Paragraph),
            ]);
        }
    }
    success
}

#[derive(Clone, Copy)]
struct WikidotModuleCloser {
    start: usize,
    body_end: usize,
}

pub(crate) fn wikidot_module_body_blank(body: &str) -> bool {
    body.trim_matches(|ch: char| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\0' | '\u{b}'))
        .is_empty()
}

pub(crate) fn consume_wikidot_module_boundary_body<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<Cow<'t, str>> {
    let body_start = parser.current().span_start();
    let scan = scan_wikidot_module_boundary(parser, body_start);
    if scan.has_nested_module {
        return None;
    }
    let closer = scan.closer?;
    let source = parser.full_text().inner();
    let code_ranges = crate::preproc::merge_sorted_ranges(
        crate::wikidot_code::active_ranges_from_candidates(
            source,
            &parser.wikidot_code_candidates(),
        ),
    );
    let has_form_before_closer =
        crate::parsing::rule::impls::block::blocks::form::wikidot_form_ranges(
            source,
            &code_ranges,
        )
        .iter()
        .any(|range| range.start >= body_start && range.start < closer.start);
    if !has_form_before_closer {
        return None;
    }
    let mut probe = parser.clone();
    probe.module_line_start_closer = true;
    let body = consume_wikidot_module_body_at(&mut probe, closer).ok()?;
    parser.update(&probe);
    Some(body)
}

struct WikidotModuleBoundaryScan {
    closer: Option<WikidotModuleCloser>,
    has_nested_module: bool,
    has_code_or_html: bool,
}

fn scan_wikidot_module_boundary(
    parser: &Parser<'_, '_>,
    body_start: usize,
) -> WikidotModuleBoundaryScan {
    let source = parser.full_text().inner();
    let hidden_ranges = hidden_precedence_ranges(parser);
    let hidden = |offset| hidden_at(&hidden_ranges, offset);
    let mut close_cursor = body_start;
    let mut closer = None;
    while let Some(close) = find_case_insensitive(source, "[[/module]]", close_cursor) {
        crate::work::record_work(1);
        if (close == 0 || source.as_bytes()[close - 1] == b'\n') && !hidden(close) {
            let mut body_end = close;
            if body_end > body_start && source.as_bytes()[body_end - 1] == b'\n' {
                body_end -= 1;
                if body_end > body_start && source.as_bytes()[body_end - 1] == b'\r' {
                    body_end -= 1;
                }
            }
            closer = Some(WikidotModuleCloser {
                start: close,
                body_end,
            });
            break;
        }
        close_cursor = close + "[[/module]]".len();
    }

    let scan_end = closer.map_or(source.len(), |closer| closer.start);
    let candidates = parser.wikidot_code_candidates();
    WikidotModuleBoundaryScan {
        closer,
        has_nested_module: has_line_module_opener(source, body_start, scan_end, &hidden),
        has_code_or_html: closer.is_some()
            && has_complete_code_or_html_block(source, body_start, scan_end, &candidates),
    }
}

pub(super) fn hidden_precedence_ranges(parser: &Parser<'_, '_>) -> Rc<Vec<Range<usize>>> {
    if let Some(ranges) = parser.wikidot_module_hidden_ranges() {
        return ranges;
    }
    let source = parser.full_text().inner();
    let candidates = parser.wikidot_code_candidates();
    let ranges = Rc::new(higher_precedence_ranges(source, &candidates));
    parser.cache_wikidot_module_hidden_ranges(Rc::clone(&ranges));
    ranges
}

fn higher_precedence_ranges(
    source: &str,
    candidates: &BTreeMap<usize, WikidotCodeCandidate>,
) -> Vec<Range<usize>> {
    crate::work::record_work(source.len());
    let code_ranges = crate::preproc::merge_sorted_ranges(
        crate::wikidot_code::active_ranges_from_candidates(source, candidates),
    );
    let mut ranges = code_ranges.clone();
    ranges.extend(
        crate::parsing::rule::impls::block::blocks::form::wikidot_form_ranges(
            source,
            &code_ranges,
        ),
    );
    ranges.extend(simple_html_ranges(source));
    ranges.extend(simple_inline_raw_ranges(source, 0, source.len()));
    ranges.sort_by_key(|range| range.start);
    merge_ranges(ranges)
}

fn merge_ranges(ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

pub(super) fn hidden_at(ranges: &[Range<usize>], offset: usize) -> bool {
    let insertion = ranges.partition_point(|range| range.start <= offset);
    insertion > 0 && offset < ranges[insertion - 1].end
}

pub(super) fn simple_html_ranges(source: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0usize;
    while cursor < source.len() {
        let line_end = source[cursor..]
            .find('\n')
            .map_or(source.len(), |relative| cursor + relative);
        let line = &source[cursor..line_end];
        if line.len() >= "[[html".len()
            && line.as_bytes()[.."[[html".len()].eq_ignore_ascii_case(b"[[html")
            && matches!(
                line.as_bytes().get("[[html".len()),
                Some(b']' | b' ' | b'\t')
            )
            && let Some(close) = find_case_insensitive(
                source,
                "[[/html]]",
                line.find("]]")
                    .map_or(line_end, |close_head| cursor + close_head + 2),
            )
        {
            ranges.push(cursor..close + "[[/html]]".len());
            cursor = close + "[[/html]]".len();
            continue;
        }
        cursor = line_end + 1;
    }
    ranges
}

fn find_case_insensitive(source: &str, needle: &str, from: usize) -> Option<usize> {
    crate::text::find_ascii_case_insensitive(source.as_bytes(), needle.as_bytes(), from)
}

fn has_line_module_opener(
    source: &str,
    start: usize,
    end: usize,
    hidden: &dyn Fn(usize) -> bool,
) -> bool {
    let mut cursor = start;
    while cursor < end {
        let line_end = source[cursor..end]
            .find('\n')
            .map_or(end, |relative| cursor + relative);
        let line = &source[cursor..line_end];
        if line.len() >= "[[module ".len()
            && !hidden(cursor)
            && line.as_bytes()[.."[[module".len()].eq_ignore_ascii_case(b"[[module")
            && line["[[module".len()..].starts_with([' ', '\t', '\u{a0}'])
        {
            return true;
        }
        cursor = line_end + 1;
    }
    false
}

fn has_complete_code_or_html_block(
    source: &str,
    start: usize,
    end: usize,
    candidates: &BTreeMap<usize, WikidotCodeCandidate>,
) -> bool {
    let raw_ranges = simple_inline_raw_ranges(source, start, end);
    let form_ranges =
        if find_case_insensitive(source, "[[form", start).is_some_and(|pos| pos < end) {
            let code_ranges = crate::preproc::merge_sorted_ranges(
                crate::wikidot_code::active_ranges_from_candidates(source, candidates),
            );
            crate::parsing::rule::impls::block::blocks::form::wikidot_form_ranges(
                source,
                &code_ranges,
            )
        } else {
            Vec::new()
        };
    let in_raw_or_form = |offset| {
        raw_ranges.iter().any(|range| range.contains(&offset))
            || form_ranges.iter().any(|range| range.contains(&offset))
    };
    if candidates.range(start..end).any(|(open, candidate)| {
        candidate.owner_end <= end
            && (*open == 0 || source.as_bytes()[*open - 1] == b'\n')
            && !in_raw_or_form(*open)
    }) {
        return true;
    }

    let mut cursor = start;
    while cursor < end {
        let line_end = source[cursor..end]
            .find('\n')
            .map_or(end, |relative| cursor + relative);
        let line = &source[cursor..line_end];
        if line.len() >= "[[html".len()
            && !in_raw_or_form(cursor)
            && line.as_bytes()[.."[[html".len()].eq_ignore_ascii_case(b"[[html")
            && matches!(
                line.as_bytes().get("[[html".len()),
                Some(b']' | b' ' | b'\t')
            )
        {
            let search_from = line
                .find("]]")
                .map_or(line_end, |close_head| cursor + close_head + 2)
                .min(end);
            if find_case_insensitive(source, "[[/html]]", search_from)
                .is_some_and(|close| close < end)
            {
                return true;
            }
        }
        cursor = line_end + 1;
    }
    false
}

pub(super) fn simple_inline_raw_ranges(
    source: &str,
    start: usize,
    end: usize,
) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = start;
    while cursor + 2 <= end {
        let Some(relative_open) = source[cursor..end].find("@@") else {
            break;
        };
        let open = cursor + relative_open;
        let body_start = open + 2;
        let Some(relative_close) = source[body_start..end].find("@@") else {
            break;
        };
        let close = body_start + relative_close;
        ranges.push(open..close + 2);
        cursor = close + 2;
    }
    ranges
}

fn consume_wikidot_module_body_at<'r, 't>(
    parser: &mut Parser<'r, 't>,
    closer: WikidotModuleCloser,
) -> Result<Cow<'t, str>, ParseError> {
    let source = parser.full_text().inner();
    let body_start = parser.current().span_start();
    while parser.current().span_start() < closer.start {
        if parser.current().token == Token::InputEnd {
            return Err(parser.make_err(ParseErrorKind::EndOfInput));
        }
        parser.step()?;
    }
    if parser.current().span_start() != closer.start {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let name = parser.get_end_block()?;
    if !name.eq_ignore_ascii_case("module") {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    Ok(Cow::Borrowed(&source[body_start..closer.body_end]))
}

// snapshot-108 (ftml-batch-verify-20261207-085913-a1a102d6 rev 0): live accepts
// one-or-more whitespace separators between `module` and the module name.
fn wikidot_module_opener_has_separator(
    parser: &Parser<'_, '_>,
    opener_start: usize,
    name: &str,
) -> bool {
    let source = parser.full_text().inner().as_bytes();
    let prefix_len = 2 + name.len();
    if !source
        .get(opener_start..opener_start + prefix_len)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(format!("[[{name}").as_bytes()))
    {
        return false;
    }
    let mut index = opener_start + prefix_len;
    let separator_start = index;
    while source
        .get(index)
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        index += 1;
    }
    index > separator_start
        && source.get(index).is_some_and(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/')
        })
}

fn wikidot_valid_module_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/')
        })
}

fn wikidot_module_extra_closer_ahead<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    let mut probe = parser.clone();
    loop {
        match probe.current().token {
            Token::Whitespace
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::Identifier => {}
            Token::LeftBlockEnd => {
                let Ok(name) = probe.get_end_block() else {
                    return false;
                };
                return name
                    .strip_suffix('_')
                    .unwrap_or(&name)
                    .eq_ignore_ascii_case("module");
            }
            _ => return false,
        }
        if probe.step().is_err() {
            return false;
        }
    }
}

fn wikidot_extra_bracket_css_literal<'t>(
    parser: &Parser<'_, 't>,
    opener_start: usize,
) -> Option<&'t str> {
    let source = parser.full_text().inner();
    let prefix = source[opener_start..].get(.."[[module CSS]]]".len())?;
    if !prefix.eq_ignore_ascii_case("[[module CSS]]]") {
        return None;
    }

    source.get(opener_start..parser.current().span_start())
}

fn wikidot_unknown_module_error<'t>(name: &'t str) -> Element<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert("class", cow!("error-block"));
    let emphasized_name = Element::Container(Box::new(Container::new(
        ContainerType::Italics,
        vec![text!(name)],
        AttributeMap::new(),
    )));
    let documentation_link = Element::Link {
        ltype: LinkType::Direct,
        link: Box::new(LinkLocation::Url(cow!(
            "https://www.wikidot.com/doc:modules"
        ))),
        label: Box::new(LinkLabel::Text(cow!("check available modules"))),
        target: Some(AnchorTarget::NewTab),
    };
    Element::Container(Box::new(Container::new(
        ContainerType::Div,
        vec![
            text!("[[module "),
            emphasized_name,
            text!("]] No such module, please "),
            documentation_link,
            text!(" and fix this page."),
        ],
        attributes,
    )))
}

fn module_opener_has_leading_space(parser: &Parser<'_, '_>) -> bool {
    let head = &parser.full_text().inner()[..parser.current().span_start()];
    head.rfind("[[").is_some_and(|start| {
        head[start + 2..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
    })
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn module_helper_checks_cover_invalid_openers_and_separators() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("[[ x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 3 {
            parser.step().expect("token before x");
        }
        assert!(module_opener_has_leading_space(&parser));

        let tokenization = crate::tokenize("[[x y");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 4 {
            parser.step().expect("token before y");
        }
        assert!(!module_opener_has_leading_space(&parser));

        for (source, opener_start, name, expected) in [
            ("[[module css", 0, "module", true),
            ("[[modulecss", 0, "module", false),
            ("[[other css", 0, "module", false),
            ("[[module ", 0, "module", false),
        ] {
            let tokenization = crate::tokenize(source);
            let parser = Parser::new(&tokenization, &page_info, &settings);
            assert_eq!(
                wikidot_module_opener_has_separator(&parser, opener_start, name),
                expected,
                "{source:?}",
            );
        }
    }

    #[test]
    fn module_body_consumer_reports_eof_and_wrong_end_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("input end");
        let error = consume_wikidot_module_body_at(
            &mut parser,
            WikidotModuleCloser {
                start: 100,
                body_end: 100,
            },
        )
        .expect_err("missing closer should reach eof");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);

        let tokenization = crate::tokenize("[[/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("reach end block token");
        }
        let closer_start = parser.current().span_start();
        let error = consume_wikidot_module_body_at(
            &mut parser,
            WikidotModuleCloser {
                start: closer_start,
                body_end: closer_start,
            },
        )
        .expect_err("wrong closer name should fail");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn wikidot_module_runtime_branches_cover_same_line_and_code_reemit() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            "[[module Rate]][[/module]]",
            "[[module CountPages]][[code]]x[[/code]][[/module]]",
            "[[module CountPages]]\n[[code]]x[[/code]]\n[[/module]]",
            "[[module CountPages]]\nbody\n[[/module]]",
            "[[module CountPages]]\n",
            "[[module Foo]]\nbody\n[[/module]]",
            "[[module CountPages]]\n[[module Rate]][[/module]]\n[[/module]]",
            "[[module CountPages]]\n[[module Rate]]\nbody\n[[/module]]\n[[/module]]",
            "[[module Foo]]\n[[module Bar]]\nbody\n[[/module]]\n[[/module]]",
            "[[module Foo]]\n[[module Bar]][[/module]]\n[[/module]]",
            "[[ module Rate]]\n[[/module]]",
            "[[\tmodule Rate]]\n[[/module]]",
            "[[moduleRate]]",
            "[[module PageTree]][[/module]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = (tree, errors);
        }

        let source = "[[module CountPages]][[code]]x[[/code]][[/module]]";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = (tree, errors);

        let source = "[[module CountPages]]\nbody\n[[/module]]";
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = (tree, errors);
    }
}

#[cfg(test)]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn module_leading_space_and_same_line_closer_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[ module";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 3 {
            parser.step().unwrap();
        }
        assert!(
            parse_fn(&mut parser, "module", 0, false, false, false)
                .err()
                .is_some_and(|error| error.kind() == ParseErrorKind::RuleFailed)
        );

        for source in [
            "[[module Rate id=\"x\"]][[/module]]",
            "[[module Rate a]][[/module]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!tree.elements.is_empty() || !errors.is_empty());
        }
    }

    #[test]
    fn module_extra_closer_scan_stops_at_input_end() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "x";
        let tokenization = crate::tokenize(source).with_tokens(vec![
            crate::parsing::ExtractedToken::new(Token::Identifier, "x", 0..1),
        ]);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_module_extra_closer_ahead(&parser));
    }
}

#[cfg(test)]
mod targeted_batch5_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn module_same_line_close_and_nested_unknown_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}module Rate x=\"1\"]]\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo x=\"1\"]]\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\n\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = (tree, errors);
        }
    }
}

#[cfg(test)]
mod targeted_batch6_tests {
    use super::super::modules::MODULE_CSS;
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn token(kind: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(kind, slice, span)
    }

    #[test]
    fn module_batch6_nested_unknown_and_same_line_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}module Rate[!--c--]]]\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\nbody\n\u{5b}\u{5b}/module]]\nnext \u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\nbody\n\u{5b}\u{5b}/module]] \u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module Foo]]\n\u{5b}\u{5b}module Bar]]\nbody\n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module ]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = (tree, errors);
        }
        let source = "\u{5b}\u{5b}module Foo x=\"1\"]] \n\u{5b}\u{5b}/module]]";
        let foo_start = source.find("Foo").unwrap();
        let args_start = source.find("x=").unwrap();
        let right_end = source.find("]]").unwrap() + 2;
        let space_pos = right_end;
        let tokens = vec![
            token(Token::Identifier, "Foo", foo_start..foo_start + 3),
            token(Token::Whitespace, " ", foo_start + 3..args_start),
            token(Token::Identifier, "x", args_start..args_start + 1),
            token(Token::Equals, "=", args_start + 1..args_start + 2),
            token(Token::DoubleQuote, "\"", args_start + 2..args_start + 3),
            token(Token::Identifier, "1", args_start + 3..args_start + 4),
            token(Token::DoubleQuote, "\"", args_start + 4..args_start + 5),
            token(Token::RightBlock, "]]", args_start + 5..right_end),
            token(Token::Whitespace, " ", space_pos..space_pos + 1),
            token(Token::InputEnd, "", source.len()..source.len()),
        ];
        let tokenization = crate::tokenize(source).with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.set_block(&BLOCK_MODULE);
        let result = parse_fn(&mut parser, "module", 0, false, false, true);
        assert!(result.is_err());

        let source = "\u{5b}\u{5b}module CSS]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::InputEnd {
            parser.step().unwrap();
        }
        parser.mark_wikidot_module_line_vanished();
        let result =
            invoke_module_rule(&mut parser, &MODULE_CSS, "CSS", Arguments::new(), 0)
                .expect("module result");
        assert!(matches!(result.item, Elements::None));

        let source =
            "\u{5b}\u{5b}module CSS show=\"true\"]]\n.a{}\n\u{5b}\u{5b}/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let body_start = source.find(".a").unwrap();
        while parser.current().span_start() < body_start {
            parser.step().unwrap();
        }
        parser.mark_wikidot_module_line_vanished();
        let mut arguments = Arguments::new();
        arguments.insert("show", Cow::Borrowed("true"));
        let result = invoke_module_rule(&mut parser, &MODULE_CSS, "CSS", arguments, 0)
            .expect("module result");
        assert!(matches!(
            result.item,
            Elements::Single(Element::Module(module))
                if matches!(module.as_ref(), Module::Css { arguments, body, is_scss: false }
                    if arguments.len() == 1 && body == ".a{}")
        ));
    }

    #[test]
    fn module_same_line_close_inline_unknown_and_nested_empty_inner() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "x \u{5b}\u{5b}module Rate]]\u{5b}\u{5b}/module]]",
            "x \u{5b}\u{5b}module Rate]] \u{5b}\u{5b}/module]]",
            "x \u{5b}\u{5b}module Rate]]body\u{5b}\u{5b}/module]]",
            "x \u{5b}\u{5b}module CSS]] \u{5b}\u{5b}/module]]",
            "x \u{5b}\u{5b}module UnknownMod]]\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module UnknownMod]] \n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module UnknownMod]][!--c--]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module UnknownMod]] x\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module UnknownOuter]]\n\u{5b}\u{5b}module UnknownInner]]\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module UnknownOuter]]\n\u{5b}\u{5b}module UnknownInner]]\u{5b}\u{5b}/module]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = tree;
        }
    }

    #[test]
    fn module_direct_same_line_close_hits_empty_body_marker() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}module Rate ]]body\u{5b}\u{5b}/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 9 {
            parser.step().unwrap();
        }
        parser.set_block(&BLOCK_MODULE);
        let result = parse_fn(&mut parser, "module", 0, false, false, true);
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn module_same_line_close_and_empty_nested_helpers_cover_all_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "\u{5b}\u{5b}module Rate ]]body\u{5b}\u{5b}/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 16 {
            parser.step().unwrap();
        }
        assert!(matches!(
            consume_module_same_line_close(&mut parser, 0, "module", "Rate"),
            Ok(true)
        ));

        let source = "\u{5b}\u{5b}module Rate]]body";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 15 {
            parser.step().unwrap();
        }
        assert!(
            consume_module_same_line_close(&mut parser, 0, "module", "Rate").is_err()
        );

        let source = "\n\u{5b}\u{5b}/module]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(should_emit_empty_nested_module(
            WikidotNestedModuleKind::EmptyInnerZeroBytes,
            &parser
        ));
        assert!(!should_emit_empty_nested_module(
            WikidotNestedModuleKind::None,
            &parser
        ));

        let empty_source = "plain";
        let tokenization = crate::tokenize(empty_source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!should_emit_empty_nested_module(
            WikidotNestedModuleKind::EmptyInnerZeroBytes,
            &parser
        ));
    }

    #[test]
    fn module_body_and_owner_end_helpers_cover_both_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let source = "body\n\u{5b}\u{5b}/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let end = resolve_inline_unknown_module_owner_end(&mut parser, true)
            .expect("owner end with body");
        assert_eq!(end, source.len());

        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let end = resolve_inline_unknown_module_owner_end(&mut parser, false)
            .expect("owner end without body");
        assert_eq!(end, 0);

        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let body = consume_module_body_or_closer(&mut parser, None).expect("body text");
        assert_eq!(body.as_ref(), "body");
    }

    #[test]
    fn module_batch31_nested_unknown_extra_closer_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}module UnknownOuter]]\n\u{5b}\u{5b}module UnknownInner]]x\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]\n",
            "\u{5b}\u{5b}module UnknownOuter]]\n\u{5b}\u{5b}module UnknownInner]]x\u{5b}\u{5b}/module]]\n",
            "\u{5b}\u{5b}module UnknownOuter]]\n\u{5b}\u{5b}module UnknownInner]]\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]\n",
            "\u{5b}\u{5b}module UnknownOuter]]\n\u{5b}\u{5b}module UnknownInner]]x\u{5b}\u{5b}/module]]\nfoo \u{5b}\u{5b}/module]]\n",
            "x \u{5b}\u{5b}module Rate ]]body\u{5b}\u{5b}/module]]\n",
            "x \u{5b}\u{5b}module Rate ]]\u{5b}\u{5b}/module]]\n",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = tree;
        }
    }

    #[test]
    fn module_batch41_same_line_close_with_separator() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}module Rate ]]\u{5b}\u{5b}/module]]";
        let tok = |token, start: usize, end: usize| {
            crate::parsing::ExtractedToken::new(token, &source[start..end], start..end)
        };
        let tokens = vec![
            tok(Token::LeftBlock, 0, 2),
            tok(Token::Identifier, 2, 8),
            tok(Token::Whitespace, 8, 9),
            tok(Token::Identifier, 9, 14),
            tok(Token::RightBlock, 14, 16),
            tok(Token::LeftBlockEnd, 16, 19),
            tok(Token::Identifier, 19, 25),
            tok(Token::RightBlock, 25, 27),
            tok(Token::InputEnd, 27, 27),
        ];
        let tokenization = crate::tokenize(source).with_tokens(tokens);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 9 {
            parser.step().expect("step to module subname");
        }
        parser.set_block(&BLOCK_MODULE);
        let result = parse_fn(&mut parser, "module", 0, false, false, true);
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn module_b55_resolve_nested_module_body_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let src_empty = "[[/module]]\n";
        let tok_empty = crate::tokenize(src_empty);
        let mut p_empty = Parser::new(&tok_empty, &page_info, &settings);
        p_empty.step().unwrap();
        assert!(
            resolve_nested_module_body(
                WikidotNestedModuleKind::EmptyInnerZeroBytes,
                &mut p_empty,
                Cow::Borrowed("inner"),
            )
            .is_none()
        );

        let mut p_none = Parser::new(&tok_empty, &page_info, &settings);
        p_none.step().unwrap();
        assert_eq!(
            resolve_nested_module_body(
                WikidotNestedModuleKind::None,
                &mut p_none,
                Cow::Borrowed("body"),
            )
            .as_deref(),
            Some("body")
        );

        let base_err = crate::tokenize("x[[/module]]");
        let mut p_err = Parser::new(&base_err, &page_info, &settings);
        p_err.step().unwrap();
        p_err.module_line_start_closer = true;
        assert!(
            resolve_nested_module_body(
                WikidotNestedModuleKind::NonEmptyInner,
                &mut p_err,
                Cow::Borrowed("body"),
            )
            .is_none()
        );

        let src_ok = "[[/module]]\n";
        let tok_ok = crate::tokenize(src_ok);
        let mut p_ok = Parser::new(&tok_ok, &page_info, &settings);
        p_ok.step().unwrap();
        let res_ok = resolve_nested_module_body(
            WikidotNestedModuleKind::NonEmptyInner,
            &mut p_ok,
            Cow::Borrowed("body"),
        );
        assert_eq!(res_ok.as_deref(), Some("body"));
    }
}
