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

use super::mapping::get_module_rule_with_name;
use super::prelude::*;
use crate::parsing::ParagraphSplitKind;
use crate::parsing::rule::impls::block::parser::{
    BlockBodyStart, WikidotNestedModuleKind, classify_wikidot_nested_module,
    wikidot_has_later_line_start_module_closer, wikidot_nested_module_disqualifies_body,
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

    let (subname, arguments, body_start) = parser
        .get_module_head_name_map_with_body_start_wikidot(&BLOCK_MODULE, in_head)?;

    if parser.settings().layout.legacy()
        && let Some(literal) = wikidot_extra_bracket_css_literal(parser, opener_start)
    {
        return ok!(true; text!(literal));
    }

    if parser.settings().layout.legacy() && !wikidot_valid_module_name(subname) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let resolved_module = get_module_rule_with_name(subname);
    let owns_opener_line = resolved_module.is_some_and(|rule| rule.owns_opener_line);
    let wikidot_boundary = if parser.settings().layout.legacy() {
        let scan = scan_wikidot_module_boundary(parser, parser.current().span.start);
        (!scan.has_nested_module).then_some(scan)
    } else {
        None
    };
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
        let has_separator =
            parser.wikidot_module_head_has_separator(opener_start, name, subname);
        if has_separator
            && parser.consume_wikidot_module_same_line_close(&BLOCK_MODULE)?
        {
            same_line_close_consumed = true;
        } else {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }

    let module_rule = match resolved_module {
        Some(rule) => rule,
        None if parser.settings().layout.legacy() => {
            let is_standard_runtime = Module::is_wikidot_standard_runtime_name(subname);
            if reemit_code_or_html {
                if is_standard_runtime {
                    return ok!(false; Element::Module(Module::Runtime {
                        name: cow!(subname),
                        arguments: arguments.into_raw_vec(),
                        body: Cow::Borrowed(""),
                    }));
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
                let owner_end = if has_body_end {
                    let _ = parser.get_body_text(&BLOCK_MODULE)?;
                    parser.current().span.start
                } else {
                    parser.current().span.start
                };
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
                        return ok!(false; Element::Module(Module::Runtime {
                            name: cow!(subname),
                            arguments: arguments.into_raw_vec(),
                            body: Cow::Borrowed(""),
                        }));
                    }
                    Err(error) => return Err(error),
                };
                if wikidot_module_body_blank(&body) {
                    return ok!(false; Element::Module(Module::Runtime {
                        name: cow!(subname),
                        arguments: arguments.into_raw_vec(),
                        body: Cow::Borrowed(""),
                    }));
                }
                let mut body = body;
                match classify_wikidot_nested_module(&body) {
                    WikidotNestedModuleKind::None
                    | WikidotNestedModuleKind::EmptyInnerWhitespace => {}
                    WikidotNestedModuleKind::EmptyInnerZeroBytes
                        if !wikidot_has_later_line_start_module_closer(&probe) => {}
                    WikidotNestedModuleKind::EmptyInnerZeroBytes => {
                        return ok!(false; Element::Module(Module::Runtime {
                            name: cow!(subname),
                            arguments: arguments.into_raw_vec(),
                            body: Cow::Borrowed(""),
                        }));
                    }
                    WikidotNestedModuleKind::NonEmptyInner => {
                        let mut extra = Cow::Borrowed("");
                        let mut consumed_extra = false;
                        while wikidot_module_extra_closer_ahead(&probe) {
                            let mut next_probe = probe.clone();
                            let next = match next_probe.get_body_text(&BLOCK_MODULE) {
                                Ok(next) => next,
                                Err(_) => break,
                            };
                            probe = next_probe;
                            extra = Cow::Owned(format!("{extra}{next}"));
                            consumed_extra = true;
                        }
                        if !consumed_extra {
                            return ok!(false; Element::Module(Module::Runtime {
                                name: cow!(subname),
                                arguments: arguments.into_raw_vec(),
                                body: Cow::Borrowed(""),
                            }));
                        }
                        body = Cow::Owned(format!("{body}{extra}"));
                    }
                }
                parser.update(&probe);
                parser.record_wikidot_module_end(parser.current().span.start);
                return ok!(false; Element::Module(Module::Runtime {
                    name: cow!(subname),
                    arguments: arguments.into_raw_vec(),
                    body,
                }));
            }
            let body = if !same_line_close_consumed && has_body_end {
                match wikidot_boundary.as_ref().and_then(|scan| scan.closer) {
                    Some(closer) => consume_wikidot_module_body_at(parser, closer)?,
                    None => parser.get_body_text(&BLOCK_MODULE)?,
                }
            } else {
                Cow::Borrowed("")
            };
            parser.record_wikidot_module_end(parser.current().span.start);
            if is_standard_runtime {
                return ok!(false; Element::Module(Module::Runtime {
                    name: cow!(subname),
                    arguments: arguments.into_raw_vec(),
                    body,
                }));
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
                    && !body.trim().is_empty()
                    && !wikidot_nested_module_disqualifies_body(&body, &probe)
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

    parser.set_module(module_rule);

    let output = (module_rule.parse_fn)(parser, subname, arguments, opener_start)?;
    let (elements, errors, paragraph_safe) = output.into();
    let _ = parser.take_wikidot_module_empty_body();

    if parser.settings().layout.legacy() && !paragraph_safe {
        parser.record_wikidot_module_end(parser.current().span.start);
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

fn wikidot_module_body_blank(body: &str) -> bool {
    body.trim_matches(|ch: char| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\0' | '\u{b}'))
        .is_empty()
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

fn hidden_precedence_ranges(parser: &Parser<'_, '_>) -> Rc<Vec<Range<usize>>> {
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
    let mut ranges =
        crate::wikidot_code::active_ranges_from_candidates(source, candidates);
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

fn hidden_at(ranges: &[Range<usize>], offset: usize) -> bool {
    let insertion = ranges.partition_point(|range| range.start <= offset);
    insertion > 0 && offset < ranges[insertion - 1].end
}

fn simple_html_ranges(source: &str) -> Vec<std::ops::Range<usize>> {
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
            && let Some(close) = find_case_insensitive(source, "[[/html]]", line_end)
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
    let bytes = source.as_bytes();
    let needle = needle.as_bytes();
    if from >= bytes.len() || needle.len() > bytes.len() {
        return None;
    }
    (from..=bytes.len().saturating_sub(needle.len()))
        .find(|&index| bytes[index..index + needle.len()].eq_ignore_ascii_case(needle))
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
            && matches!(line.as_bytes().get("[[module".len()), Some(b' ' | b'\t'))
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
    let in_raw = |offset| raw_ranges.iter().any(|range| range.contains(&offset));
    if candidates
        .range(start..end)
        .any(|(open, candidate)| candidate.owner_end <= end && !in_raw(*open))
    {
        return true;
    }

    let mut cursor = start;
    while cursor < end {
        let line_end = source[cursor..end]
            .find('\n')
            .map_or(end, |relative| cursor + relative);
        let line = &source[cursor..line_end];
        if line.len() >= "[[html".len()
            && !in_raw(cursor)
            && line.as_bytes()[.."[[html".len()].eq_ignore_ascii_case(b"[[html")
            && matches!(
                line.as_bytes().get("[[html".len()),
                Some(b']' | b' ' | b'\t')
            )
        {
            let search_from = line_end.min(end);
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

fn simple_inline_raw_ranges(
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
) -> Result<Cow<'t, str>, ParseError>
where
    'r: 't,
{
    let source = parser.full_text().inner();
    let body_start = parser.current().span.start;
    while parser.current().span.start < closer.start {
        if parser.current().token == Token::InputEnd {
            return Err(parser.make_err(ParseErrorKind::EndOfInput));
        }
        parser.step()?;
    }
    if parser.current().span.start != closer.start {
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

fn wikidot_module_extra_closer_ahead<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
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

    source.get(opener_start..parser.current().span.start)
}

fn wikidot_unknown_module_error<'t>(name: &'t str) -> Element<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert("class", cow!("error-block"));
    let emphasized_name = Element::Container(Container::new(
        ContainerType::Italics,
        vec![text!(name)],
        AttributeMap::new(),
    ));
    let documentation_link = Element::Link {
        ltype: LinkType::Direct,
        link: LinkLocation::Url(cow!("https://www.wikidot.com/doc:modules")),
        label: LinkLabel::Text(cow!("check available modules")),
        target: Some(AnchorTarget::NewTab),
    };
    Element::Container(Container::new(
        ContainerType::Div,
        vec![
            text!("[[module "),
            emphasized_name,
            text!("]] No such module, please "),
            documentation_link,
            text!(" and fix this page."),
        ],
        attributes,
    ))
}

fn module_opener_has_leading_space(parser: &Parser<'_, '_>) -> bool {
    let head = &parser.full_text().inner()[..parser.current().span.start];
    head.rfind("[[").is_some_and(|start| {
        head[start + 2..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
    })
}

#[cfg(test)]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ParseErrorKind;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, Module};

    #[test]
    fn quoted_module_markers_remain_literal_like_wikidot() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for input in [
            "> [[module CSS]]\n> .OMEGA_CSS_DEPTH_ONE { color: red; }\n> [[/module]]",
            ">> [[module CSS]]\n>> .OMEGA_CSS_DEPTH_TWO { color: red; }\n>> [[/module]]",
            "> > [[module CSS]]\n> > .OMEGA_CSS_SPACED_INNER { color: red; }\n> > [[/module]]",
            ">> [[module CSS]]\n>> .OMEGA_CSS_SHALLOW_CLOSE { color: red; }\n> [[/module]]\n> OMEGA_AFTER_SHALLOW",
            "> [[module CSS]]\n> .OMEGA_CSS_DEEP_CLOSE { color: red; }\n>> [[/module]]\n> OMEGA_AFTER_DEEP",
            "> [[module CSS]]\n> .OMEGA_CSS_UNCLOSED { color: red; }\n> OMEGA_QUOTED_AFTER_UNCLOSED\nOMEGA_OUTSIDE_AFTER_UNCLOSED",
            "> [[module Rate show=\"OMEGA_RATE_DEPTH_ONE\"]]",
            ">> [[module Rate show=\"OMEGA_RATE_DEPTH_TWO\"]]",
            "> [[module CountPages category=\"OMEGA_COUNT_DEPTH_ONE\"]]",
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            let debug = format!("{tree:?}");
            assert!(!debug.contains("Style("), "{input:?}: {debug}");
            assert!(!debug.contains("Module("), "{input:?}: {debug}");
            assert!(debug.contains("Text(\"module\")"), "{input:?}: {debug}");
        }
    }

    #[test]
    fn wikidot_leading_space_module_openers_remain_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for input in [
            "[[ module BACKlinks ]]",
            "[[ module Rate ]]",
            "[[ module Categories ]]",
            "[[ module Join ]]",
            "[[ module PageTree ]]",
            "[[ module CSS ]]",
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            let debug = format!("{tree:?}");
            assert!(!debug.contains("Module("), "{input:?}: {debug}");
            assert!(debug.contains("Text(\"module\")"), "{input:?}: {debug}");
        }
    }

    #[test]
    fn wikijump_layout_keeps_leading_space_module_extension() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[ module Rate ]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(format!("{tree:?}").contains("Module(Rate)"));
    }

    #[test]
    fn wikidot_module_closer_inside_inline_markup_stays_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = concat!(
            "[[module Rate]]\n",
            "line-one\n",
            "**##var(--c-keyword)|[[/module]]##**\n",
            "line-two\n",
        );
        let tokenization = crate::tokenize(input);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(html.contains("TODO: module Rate"), "{html}");
        assert!(html.contains("line-one"), "{html}");
        assert!(html.contains("line-two"), "{html}");
        assert!(html.contains("[[/module]]"), "{html}");
    }

    #[test]
    fn wikidot_unknown_module_renders_the_live_error_block() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[module NoSuchModuleWithThisName]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            concat!(
                r#"<div class="error-block">[[module <em>NoSuchModuleWithThisName</em>]] No such module, please "#,
                r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
                " and fix this page.</div>",
            ),
        );
    }

    #[test]
    fn wikidot_empty_unknown_module_body_is_a_runtime_element() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = String::from("[[module Nosuch]]\n[[/module]]");
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(
            errors
                .iter()
                .all(|error| error.kind() == ParseErrorKind::NoRulesMatch),
            "{errors:#?}",
        );
        assert!(
            matches!(
                &tree.elements[0],
                Element::Module(Module::Runtime { name, body, .. })
                    if name == "Nosuch" && body.is_empty()
            ),
            "{tree:#?}",
        );
        assert!(
            HtmlRender
                .render(&tree, &page_info, &settings)
                .body
                .ends_with("<p>[[/module]]</p>"),
            "{tree:#?}",
        );
    }

    #[test]
    fn wikidot_unknown_inline_body_remains_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[[module UnknownOracleModule]]preserved body[[/module]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(
            errors.iter().any(|error| matches!(
                error.kind(),
                ParseErrorKind::RuleFailed | ParseErrorKind::BlockMissingCloseBrackets
            )),
            "{errors:#?}",
        );
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            "<p>[[module UnknownOracleModule]]preserved body[[/module]]</p>",
        );
    }

    #[test]
    fn wikidot_unknown_module_boundary_matches_live_source_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (input, literal) in [
            ("[[module UnknownOracleModule]]TAIL", true),
            ("[[module UnknownOracleModule]][[/module]]", true),
            ("[[module UnknownOracleModule]]\nbody\n[[/module]]", false),
            ("[[module UnknownOracleModule foo=\"bar\"]]", false),
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            let body = HtmlRender.render(&tree, &page_info, &settings).body;
            if literal {
                assert_eq!(body, format!("<p>{input}</p>"), "{input:?}");
                assert!(
                    errors
                        .iter()
                        .any(|error| error.kind() == ParseErrorKind::RuleFailed),
                    "{input:?}: {errors:#?}",
                );
            } else {
                assert!(errors.is_empty(), "{input:?}: {errors:#?}");
                assert!(
                    body.starts_with(r#"<div class="error-block">[[module <em>UnknownOracleModule</em>]] No such module"#),
                    "{input:?}: {body}",
                );
            }
        }
    }

    #[test]
    fn wikidot_runtime_module_does_not_consume_a_nested_module_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = String::from(concat!(
            "[[module Members]]\n",
            "INTERVENING\n",
            "[[div class=\"licensebox\"]]\n",
            "[[collapsible show=\"open\" hide=\"close\"]]\n",
            "COLLAPSIBLE\n",
            "[[module ListPages range=\".\"]]\n",
            "LISTBODY\n",
            "[[/module]]\n",
            "AFTER\n",
            "[[/collapsible]]\n",
            "[[/div]]\n",
            "TAIL\n",
        ));
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            matches!(
                &tree.elements[0],
                Element::Module(Module::Runtime { name, body, .. })
                    if name == "Members" && body.is_empty()
            ),
            "{tree:#?}",
        );
        assert!(
            output.body.contains("TODO: module ListPages"),
            "{}",
            output.body
        );
        assert!(output.body.contains("INTERVENING"));
        assert!(output.body.contains("AFTER"));
        assert!(output.body.contains("TAIL"));
    }

    #[test]
    fn wikidot_unknown_module_body_ownership_matches_live_boundaries() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let inline_tail =
            crate::tokenize("[[module UnknownOracleModule]]TAIL\n[[module RandomPage]]");
        let (tree, errors) = crate::parse(&inline_tail, &page_info, &settings).into();
        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::RuleFailed),
            "{errors:#?}",
        );
        assert!(
            HtmlRender
                .render(&tree, &page_info, &settings)
                .body
                .contains("[[module UnknownOracleModule]]TAIL</p>")
        );
        assert!(
            HtmlRender
                .render(&tree, &page_info, &settings)
                .body
                .contains("[[module <em>RandomPage</em>]] No such module")
        );

        let newline_unclosed = crate::tokenize(
            "[[module UnknownOracleModule]]\nbody\n[[module RandomPage]]",
        );
        let (tree, errors) =
            crate::parse(&newline_unclosed, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            concat!(
                r#"<div class="error-block">[[module <em>UnknownOracleModule</em>]] No such module, please "#,
                r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
                " and fix this page.</div>",
                "<p>body</p>\n",
                r#"<div class="error-block">[[module <em>RandomPage</em>]] No such module, please "#,
                r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
                " and fix this page.</div>",
            ),
        );
    }

    #[test]
    fn wikidot_invalid_module_heads_remain_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (input, expected_body) in [
            (
                r#"[[module foo="bar"]]"#,
                r#"<p>[[module foo=&quot;bar&quot;]]</p>"#,
            ),
            (
                "[[module https://example.com]]",
                r#"<p>[[module <a href="https://example.com">https://example.com</a>]]</p>"#,
            ),
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert_eq!(
                HtmlRender.render(&tree, &page_info, &settings).body,
                expected_body
            );
        }
    }

    #[test]
    fn wikidot_module654_keeps_the_live_name_boundary() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let valid_unknown = crate::tokenize("[[module654 UnknownOracleModule]]");
        let (tree, errors) = crate::parse(&valid_unknown, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(HtmlRender.render(&tree, &page_info, &settings)
            .body
            .starts_with(
                r#"<div class="error-block">[[module <em>UnknownOracleModule</em>]] No such module"#,
            ));

        let invalid =
            crate::tokenize("[[module654 class=\"\"]]\nv7 body\n[[/module654]]");
        let (tree, _errors) = crate::parse(&invalid, &page_info, &settings).into();
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            "<p>[[module654 class=&quot;&quot;]]<br />\nv7 body<br />\n[[/module654]]</p>",
        );
    }

    #[test]
    fn wikidot_module_alias_closers_do_not_cross() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for opener in ["module", "module654"] {
            let source = format!(
                "Before\n[[{opener} CSS]]\n.parity-gap {{ color: red; }}\n[[/module654]]\nAfter\n",
            );
            let tokenization = crate::tokenize(&source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert_eq!(
                HtmlRender.render(&tree, &page_info, &settings).body,
                concat!(
                    "<p>Before</p>",
                    "<p>.parity-gap { color: red; }<br />\n",
                    "[[/module654]]<br />\n",
                    "After</p>",
                ),
                "{opener}",
            );
        }
    }

    #[test]
    fn module654_closer_policy_is_layout_specific() {
        let page_info = PageInfo::dummy();
        for (layout, closer) in
            [(Layout::Wikidot, "module"), (Layout::Wikijump, "module654")]
        {
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            let source = format!(
                "[[module654 CSS]]\n.parity-gap {{ color: blue; }}\n[[/{closer}]]",
            );
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{layout:?}: {errors:#?}");
            assert!(
                tree.elements
                    .iter()
                    .any(|element| matches!(element, Element::Style(_))),
                "{layout:?}: {tree:#?}",
            );
        }
    }

    #[test]
    fn wikijump_unknown_module_remains_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[module NoSuchModuleWithThisName]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(!errors.is_empty());
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            "<p>[[module NoSuchModuleWithThisName]]</p>",
        );
    }

    #[test]
    fn repeated_css_modules_do_not_multiply_hidden_range_work() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = String::new();
        for index in 0..600 {
            source.push_str(&format!(
                "[[module CSS]]\n.rm-{index} {{ color: red; }}\n[[/module]]\n",
            ));
        }

        crate::reset_work();
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            tree.elements
                .iter()
                .filter(|element| matches!(element, Element::Style(_)))
                .count(),
            600,
            "{tree:#?}",
        );
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
    }

    #[test]
    fn wikidot_module_failure_fixture_recovers_without_changing_backlinks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = concat!(
            "[[module NoSuchModuleWithThisName]]\n\n",
            "[[module backlinks invalid=\"argument\"]]\n\n",
            "[[module CSS]]",
        );
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(tree.elements.len(), 2);
        assert!(matches!(
            &tree.elements[1],
            Element::Module(Module::Backlinks { page: None }),
        ));
    }

    #[test]
    fn wikidot_multiline_unclosed_module_head_consumes_to_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = "[[module ListPages category=\"a\"\n|| a || b ||\n[[/module]]";
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p>TODO: module ListPages</p>");
    }

    #[test]
    fn wikidot_standard_runtime_modules_are_recognized_without_error_block() {
        // Live-verified on sandbox-for-codex.wikidot.com:
        // ftml-m2-modules-20261208-105513-16386831 (rev 0, revision_id 1548877449).
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (input, expected_name, expected_body) in [
            (
                "[[module ListUsers users=\".\"]]\n%%title%%\n[[/module]]",
                "ListUsers",
                "%%title%%",
            ),
            (
                "[[module listusers users=\".\"]]\n%%title%%\n[[/module]]",
                "listusers",
                "%%title%%",
            ),
            (
                "[[module MailForm]]\n# name\n * title: Name\n[[/module]]",
                "MailForm",
                "# name\n * title: Name",
            ),
            ("[[module MailForm]]", "MailForm", ""),
            ("[[module ThemePreviewer]]", "ThemePreviewer", ""),
            ("[[module CountPages]]", "CountPages", ""),
            ("[[module Countpages]]", "Countpages", ""),
            (
                "[[module CountPages]]\n%%total%%\n[[/module]]",
                "CountPages",
                "%%total%%",
            ),
            ("[[module PageCalendar]]", "PageCalendar", ""),
            ("[[module Members]]", "Members", ""),
            ("[[module Comments]]", "Comments", ""),
            ("[[module NewPage]]", "NewPage", ""),
            ("[[module MembershipApply]]", "MembershipApply", ""),
            ("[[module SiteChanges]]", "SiteChanges", ""),
            (
                "[[module Feed src=\"https://example.com/rss.xml\"]]",
                "Feed",
                "",
            ),
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{input:?}: {errors:#?}");
            assert!(
                matches!(
                    tree.elements.as_slice(),
                    [Element::Module(Module::Runtime { name, body, .. })]
                        if name == expected_name && body == expected_body
                ),
                "{input:?}: {tree:#?}",
            );

            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(!html.contains("No such module"), "{input:?}: {html}");
            assert_eq!(
                html,
                format!("<p>TODO: module {expected_name}</p>"),
                "{input:?}",
            );
        }
    }

    #[test]
    fn wikidot_unknown_module_control_still_renders_no_such_module() {
        // Live-verified on sandbox-for-codex.wikidot.com:
        // ftml-m2-modules-20261208-105513-16386831 (rev 0, revision_id 1548877449).
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let expected = concat!(
            r#"<div class="error-block">[[module <em>UnknownModuleControl</em>]] No such module, please "#,
            r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
            " and fix this page.</div>",
        );

        for input in [
            "[[module UnknownModuleControl]]",
            "[[module UnknownModuleControl]]\nbody text\n[[/module]]",
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(errors.is_empty(), "{input:?}: {errors:#?}");
            assert_eq!(
                HtmlRender.render(&tree, &page_info, &settings).body,
                expected,
                "{input:?}",
            );
        }
    }

    #[test]
    fn wikidot_single_line_module_with_args_and_closer_invokes_module() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input =
            "[[module ListPages category=\"_none_r5\" limit=\"1\"]]%%title%%[[/module]]";
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p>TODO: module ListPages</p>");
        assert!(matches!(
            tree.elements.as_slice(),
            [Element::Module(Module::ListPages { body, .. })] if body.is_empty(),
        ));

        for literal_input in [
            "[[module ListPages]]%%title%%[[/module]]",
            "[[module ListPages category=\"_none_r5\"]]%%title%%",
        ] {
            let tok = crate::tokenize(literal_input);
            let (lit_tree, lit_errors) = crate::parse(&tok, &page_info, &settings).into();
            assert!(
                lit_errors.iter().any(|error| matches!(
                    error.kind(),
                    ParseErrorKind::RuleFailed
                        | ParseErrorKind::BlockMissingCloseBrackets
                )),
                "{literal_input:?}: {lit_errors:#?}",
            );
            assert!(
                !HtmlRender
                    .render(&lit_tree, &page_info, &settings)
                    .body
                    .contains("TODO: module"),
                "{literal_input:?}",
            );
        }
    }

    #[test]
    fn wikidot_module_opener_ignores_inner_closing_brackets_before_line_end() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for input in [
            "[[module ListPages prependLine=\"|| a ||\"]]\"]]\n|| b ||\n[[/module]]",
            "[[module ListPages prependLine=\"[[[a]]]\"]]\n|| b ||\n[[/module]]",
        ] {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;

            assert!(errors.is_empty(), "{input:?}: {errors:#?}");
            assert_eq!(html, "<p>TODO: module ListPages</p>", "{input:?}");
            assert!(
                matches!(
                    tree.elements.as_slice(),
                    [Element::Module(Module::ListPages { body, .. })] if body == "|| b ||"
                ),
                "{input:?}: {tree:#?}",
            );
        }

        let mut trailing = "[[module ListPages a=\"1\"]] trailing\nhello".to_owned();
        crate::preprocess_for_layout(&mut trailing, Layout::Wikidot);
        let tokenization = crate::tokenize(&trailing);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!html.contains("TODO: module ListPages"), "{html}");
        assert!(html.contains("trailing"), "{html}");
    }

    #[test]
    fn wikidot_module_body_preserves_trailing_backslash_continuations() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let mut list_pages = concat!(
            "[[module ListPages]]\n",
            "[[ul]][[li]]\\\n",
            "hello\\\n",
            "[[/li]][[/ul]]\\\n",
            "[[/module]]",
        )
        .to_owned();
        crate::preprocess_for_layout(&mut list_pages, Layout::Wikidot);
        let tokenization = crate::tokenize(&list_pages);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, "<p>TODO: module ListPages</p>");
        assert!(
            matches!(
                tree.elements.as_slice(),
                [Element::Module(Module::ListPages { body, .. })]
                    if body == "[[ul]][[li]]\\\nhello\\\n[[/li]][[/ul]]\\"
            ),
            "{tree:#?}",
        );

        let mut css = "[[module CSS]]\nbody { color: red; }\\\n[[/module]]".to_owned();
        crate::preprocess_for_layout(&mut css, Layout::Wikidot);
        let tokenization = crate::tokenize(&css);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            matches!(
                tree.elements.as_slice(),
                [Element::Style(style)] if style == "body { color: red; }\\"
            ),
            "{tree:#?}",
        );

        let mut combined =
            "[[module ListPages prependLine=\"|| a ||\"]]\"]]\n|| b ||\\\n[[/module]]"
                .to_owned();
        crate::preprocess_for_layout(&mut combined, Layout::Wikidot);
        let tokenization = crate::tokenize(&combined);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            matches!(
                tree.elements.as_slice(),
                [Element::Module(Module::ListPages { body, .. })] if body == "|| b ||\\"
            ),
            "{tree:#?}",
        );

        let mut unclosed = "[[module ListPages]]\nfoo\\\nbar".to_owned();
        crate::preprocess_for_layout(&mut unclosed, Layout::Wikidot);
        assert!(unclosed.contains("foobar"), "{unclosed:?}");
    }

    #[test]
    fn wikidot_module_triple_close_bracket_absorbs_extra_brackets() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for input in [
            "[[module ListPages order=\"random\"]]]\n%%title%%\n[[/module]]",
            "[[module ListPages order=\"random\"]]]]\n%%title%%\n[[/module]]",
            "[[module ListPages limit=\"1\"]]]",
        ] {
            let tokenization = crate::tokenize(input);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(errors.is_empty(), "{input:?}: {errors:#?}");
            assert_eq!(html, "<p>TODO: module ListPages</p>", "{input:?}");
        }
    }

    #[test]
    fn wikidot_nested_empty_body_module_is_consumed_by_outer_module() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let render = |input: &str| {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let has_style = tree
                .elements
                .iter()
                .any(|el| matches!(el, Element::Style(_)));
            (
                has_style,
                HtmlRender.render(&tree, &page_info, &settings).body,
                errors,
            )
        };

        let (_, unknown_html, errors) =
            render("[[module NoSuchMod]]\nx\n[[module CSS]]\n[[/module]]\nafter");
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            unknown_html,
            concat!(
                r#"<div class="error-block">[[module <em>NoSuchMod</em>]] No such module, please "#,
                r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
                " and fix this page.</div><p>after</p>",
            ),
        );

        for input in [
            "[[module Rate]]\nx\n[[module CSS]]\n[[/module]]\nafter",
            "[[module Rate]]\nx\n[[module CSS]]\n   \n[[/module]]\nafter",
            "[[module Rate]]\nx\n[[module CSS]]\n\n[[/module]]\nafter",
            "[[module Rate]]\n[[module CSS]]\n[[/module]]\nafter",
            "[[module Rate]]\nx\n[[module ListPages limit=\"1\"]]\n[[/module]]\nafter",
            "[[module Rate]]\nx\n[[module NoSuchA]]\ny\n[[module CSS]]\n[[/module]]\nafter",
        ] {
            let (_, html, errors) = render(input);
            assert!(errors.is_empty(), "{input:?}: {errors:#?}");
            assert_eq!(html, "<p>TODO: module Rate</p><p>after</p>", "{input:?}");
        }

        let (_, listpages_html, errors) =
            render("[[module ListPages]]\n%%title%%\n[[module CSS]]\n[[/module]]\nafter");
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(listpages_html, "<p>TODO: module ListPages</p><p>after</p>");

        let (css_has_style, css_html, errors) = render(
            "[[module CSS]]\nbody { color: red; }\n[[module Rate]]\n[[/module]]\nafter",
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(css_has_style);
        assert_eq!(css_html, "<p>after</p>");

        // Control: non-empty inner body stays owned by the inner module.
        let (_, nonempty_html, errors) =
            render("[[module Rate]]\nx\n[[module CSS]]\ny\n[[/module]]\nafter");
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            nonempty_html,
            "<p>TODO: module Rate</p><p>x</p><p>after</p>",
        );

        // Control: zero-byte inner body with two closers lets the inner module
        // consume both closers, leaving the outer module empty and `x` visible.
        let (_, two_closers_zero, errors) =
            render("[[module Rate]]\nx\n[[module CSS]]\n[[/module]]\n[[/module]]\nafter");
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            two_closers_zero,
            "<p>TODO: module Rate</p><p>x</p><p>after</p>",
        );

        // Control: whitespace-only inner body re-emits the first closer, so the
        // outer module stops at the first closer and the second stays literal.
        let (_, two_closers_ws, _) = render(
            "[[module Rate]]\nx\n[[module CSS]]\n   \n[[/module]]\n[[/module]]\nafter",
        );
        assert_eq!(
            two_closers_ws,
            "<p>TODO: module Rate</p><p>[[/module]]<br />\nafter</p>",
        );
    }
}
