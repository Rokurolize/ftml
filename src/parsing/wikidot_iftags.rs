/*
 * parsing/wikidot_iftags.rs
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

use crate::data::PageInfo;
use crate::parsing::ElementCondition;
use crate::parsing::rule::impls::block::blocks::iftags_conditions_match;
use crate::preproc::{LiteralRegionIndex, merge_sorted_ranges};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

pub(crate) enum WikidotIftagsResolution {
    NotApplicable,
    Unchanged,
    Rewritten(String),
}

struct MatchedBlock {
    spec: Range<usize>,
    body: Range<usize>,
    end: usize,
}

pub(crate) fn resolve_wikidot_iftags(
    source: &str,
    page_info: &PageInfo<'_>,
    enable_html_blocks: bool,
) -> WikidotIftagsResolution {
    if !contains_iftags_opener(source) {
        if crate::preproc::has_comment_interrupted_iftags_opener(source) {
            let mut rewritten = source.to_owned();
            crate::preproc::substitute_wikidot_comments_after_iftags(&mut rewritten);
            if rewritten != source {
                return WikidotIftagsResolution::Rewritten(rewritten);
            }
        }
        return WikidotIftagsResolution::NotApplicable;
    }

    let opaque = collect_opaque_ranges(source);
    let mut block_memo: HashMap<usize, Option<MatchedBlock>> = HashMap::new();
    let mut body_memo: HashMap<usize, Option<(usize, usize)>> = HashMap::new();

    let mut output = String::with_capacity(source.len());
    let mut kept_slices: Vec<(Range<usize>, usize)> = Vec::new();
    let mut last = 0usize;
    let mut pos = 0usize;
    let mut changed = false;

    while pos < source.len() {
        crate::work::record_work(1);
        let Some(cand) = find_iftags_opener_from(source, pos) else {
            break;
        };
        if let Some(region) = range_containing(&opaque, cand) {
            pos = region.end;
            continue;
        }
        let Some(matched) =
            scan_iftags_block(source, cand, &opaque, &mut block_memo, &mut body_memo)
        else {
            pos = cand + 1;
            continue;
        };

        if last < cand {
            if output.ends_with('@') && source[last..cand].starts_with('@') {
                output.push('\0');
            }
            let out_start = output.len();
            output.push_str(&source[last..cand]);
            kept_slices.push((last..cand, out_start));
        }

        let spec = &source[matched.spec.clone()];
        let conditions = if spec.is_empty() {
            Vec::new()
        } else {
            ElementCondition::parse_with_commas(spec)
        };
        if iftags_conditions_match(&conditions, &page_info.tags)
            && !matched.body.is_empty()
        {
            if output.ends_with('@') && source[matched.body.clone()].starts_with('@') {
                output.push('\0');
            }
            let out_start = output.len();
            output.push_str(&source[matched.body.clone()]);
            kept_slices.push((matched.body.clone(), out_start));
        }

        last = matched.end;
        pos = matched.end;
        changed = true;
    }

    if !changed {
        if source.contains("[!--") {
            let mut rewritten = source.to_owned();
            crate::preproc::substitute_wikidot_comments_after_iftags(&mut rewritten);
            if rewritten != source {
                return WikidotIftagsResolution::Rewritten(rewritten);
            }
        }
        return WikidotIftagsResolution::Unchanged;
    }

    if last < source.len() {
        if output.ends_with('@') && source[last..].starts_with('@') {
            output.push('\0');
        }
        let out_start = output.len();
        output.push_str(&source[last..]);
        kept_slices.push((last..source.len(), out_start));
    }

    let surviving_pre_iftags_starts =
        map_surviving_pre_iftags_starts(source, &opaque, &kept_slices);
    neutralize_newly_formed_pre_iftags(&mut output, &surviving_pre_iftags_starts);
    preserve_post_iftags_space_only_para_leads(&mut output);

    crate::preproc::substitute_wikidot_post_iftags(&mut output, enable_html_blocks);
    WikidotIftagsResolution::Rewritten(output)
}

fn contains_iftags_opener(source: &str) -> bool {
    find_iftags_opener_from(source, 0).is_some()
}

fn find_iftags_opener_from(source: &str, from: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if from + 8 > bytes.len() {
        return None;
    }
    let mut cursor = from;
    while let Some(rel) = source[cursor..].find("[[") {
        let pos = cursor + rel;
        if pos + 8 > bytes.len() {
            return None;
        }
        if bytes[pos + 2..pos + 8].eq_ignore_ascii_case(b"iftags") {
            return Some(pos);
        }
        cursor = pos + 1;
    }
    None
}

fn match_iftags_opener(source: &str, at: usize) -> Option<(Range<usize>, usize)> {
    let bytes = source.as_bytes();
    if !bytes
        .get(at..at + 8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"[[iftags"))
    {
        return None;
    }
    let after_name = at + 8;
    if bytes.get(after_name..after_name + 2) == Some(b"]]" as &[u8]) {
        return Some((after_name..after_name, after_name + 2));
    }
    let first = *bytes.get(after_name)?;
    if !matches!(first, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        return None;
    }
    let mut cursor = after_name + 1;
    while cursor < bytes.len() && bytes[cursor] != b']' {
        cursor += 1;
    }
    if bytes.get(cursor..cursor + 2) == Some(b"]]" as &[u8]) {
        Some((after_name..cursor, cursor + 2))
    } else {
        None
    }
}

fn matches_iftags_closer(source: &str, at: usize) -> bool {
    source
        .as_bytes()
        .get(at..at + 11)
        .is_some_and(|slice| slice.eq_ignore_ascii_case(b"[[/iftags]]"))
}

fn has_any_iftags_closer_after(source: &str, from: usize) -> bool {
    let bytes = source.as_bytes();
    if from + 11 > bytes.len() {
        return false;
    }
    bytes[from..]
        .windows(11)
        .any(|window| window.eq_ignore_ascii_case(b"[[/iftags]]"))
}

fn scan_iftags_block(
    source: &str,
    at: usize,
    opaque: &[Range<usize>],
    block_memo: &mut HashMap<usize, Option<MatchedBlock>>,
    body_memo: &mut HashMap<usize, Option<(usize, usize)>>,
) -> Option<MatchedBlock> {
    if let Some(cached) = block_memo.get(&at) {
        return cached.as_ref().map(|b| MatchedBlock {
            spec: b.spec.clone(),
            body: b.body.clone(),
            end: b.end,
        });
    }
    let Some((spec, body_start)) = match_iftags_opener(source, at) else {
        block_memo.insert(at, None);
        return None;
    };
    if !has_any_iftags_closer_after(source, body_start) {
        block_memo.insert(at, None);
        return None;
    }
    let Some((closer_start, closer_end)) =
        scan_iftags_body(source, body_start, opaque, block_memo, body_memo)
    else {
        block_memo.insert(at, None);
        return None;
    };
    let result = MatchedBlock {
        spec: spec.clone(),
        body: body_start..closer_start,
        end: closer_end,
    };
    block_memo.insert(
        at,
        Some(MatchedBlock {
            spec,
            body: body_start..closer_start,
            end: closer_end,
        }),
    );
    Some(result)
}

fn scan_iftags_body(
    source: &str,
    pos: usize,
    opaque: &[Range<usize>],
    block_memo: &mut HashMap<usize, Option<MatchedBlock>>,
    body_memo: &mut HashMap<usize, Option<(usize, usize)>>,
) -> Option<(usize, usize)> {
    if let Some(cached) = body_memo.get(&pos) {
        return *cached;
    }
    crate::work::record_work(1);

    let mut cursor = pos;
    while cursor < source.len() {
        if let Some(region) = range_containing(opaque, cursor) {
            cursor = region.end;
            continue;
        }
        if matches_iftags_closer(source, cursor) {
            let found = Some((cursor, cursor + 11));
            body_memo.insert(pos, found);
            return found;
        }
        if source
            .as_bytes()
            .get(cursor..cursor + 8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"[[iftags"))
            && let Some(sub) =
                scan_iftags_block(source, cursor, opaque, block_memo, body_memo)
            && let Some(rest) =
                scan_iftags_body(source, sub.end, opaque, block_memo, body_memo)
        {
            body_memo.insert(pos, Some(rest));
            return Some(rest);
        }
        let Some(rel_next) = source.as_bytes()[cursor + 1..]
            .windows(2)
            .position(|window| window == b"[[")
        else {
            break;
        };
        cursor = cursor + 1 + rel_next;
    }

    body_memo.insert(pos, None);
    None
}

fn range_containing(ranges: &[Range<usize>], index: usize) -> Option<&Range<usize>> {
    let candidate = ranges.partition_point(|range| range.end <= index);
    ranges
        .get(candidate)
        .filter(|range| range.start <= index && index < range.end)
}

fn collect_opaque_ranges(source: &str) -> Vec<Range<usize>> {
    let base = LiteralRegionIndex::for_parser_functions(source);
    let mut ranges = base.ranges().to_vec();
    collect_closed_module_ranges(source, &base, &mut ranges);
    merge_sorted_ranges(ranges)
}

fn collect_closed_module_ranges(
    source: &str,
    base: &LiteralRegionIndex,
    out: &mut Vec<Range<usize>>,
) {
    let bytes = source.as_bytes();
    let mut openers: Vec<(usize, usize)> = Vec::new();
    let mut line_start = 0usize;
    while line_start < source.len() {
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |rel| line_start + rel);
        if !base.contains(line_start) {
            if bytes
                .get(line_start..line_start + 11)
                .is_some_and(|slice| slice.eq_ignore_ascii_case(b"[[/module]]"))
            {
                if let Some(&(opener_start, body_start)) = openers.last()
                    && line_start > body_start
                    && !source[body_start..line_start].trim().is_empty()
                {
                    openers.pop();
                    out.push(opener_start..line_start + 11);
                }
            } else if bytes
                .get(line_start..line_start + 8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"[[module"))
                && bytes.get(line_start + 8).is_some_and(|b| {
                    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
                })
                && let Some(body_start) = find_module_head_newline_end(source, line_start)
            {
                openers.push((line_start, body_start));
                line_start = body_start;
                continue;
            }
        }
        line_start = if line_end < source.len() {
            line_end + 1
        } else {
            source.len()
        };
    }
}

fn find_module_head_close_end(source: &str, opener: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut cursor = opener + 8;
    let ws_start = cursor;
    while cursor < bytes.len()
        && matches!(bytes[cursor], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
    {
        cursor += 1;
    }
    if cursor == ws_start {
        return None;
    }
    let name_start = cursor;
    while cursor < bytes.len()
        && (bytes[cursor].is_ascii_alphanumeric()
            || matches!(bytes[cursor], b'_' | b'-' | b'/'))
    {
        cursor += 1;
    }
    if cursor == name_start {
        return None;
    }
    if bytes.get(cursor..cursor + 2) == Some(b"]]" as &[u8]) {
        return Some(cursor + 2);
    }
    if !bytes
        .get(cursor)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
    {
        return None;
    }
    let rel_close = source[cursor..].find("]]")?;
    Some(cursor + rel_close + 2)
}

fn find_module_head_newline_end(source: &str, opener: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut after_close = find_module_head_close_end(source, opener)?;
    while after_close < bytes.len() && bytes[after_close] == b' ' {
        after_close += 1;
    }
    if bytes.get(after_close) == Some(&b'\n') {
        Some(after_close + 1)
    } else {
        None
    }
}

fn map_surviving_pre_iftags_starts(
    source: &str,
    opaque: &[Range<usize>],
    kept_slices: &[(Range<usize>, usize)],
) -> BTreeSet<usize> {
    let mut original_starts: Vec<usize> =
        opaque.iter().map(|range| range.start).collect();
    collect_line_start_module_openers(source, &mut original_starts);

    let mut mapped = BTreeSet::new();
    for orig_start in original_starts {
        for (src_range, out_start) in kept_slices {
            if orig_start >= src_range.start && orig_start < src_range.end {
                mapped.insert(out_start + (orig_start - src_range.start));
                break;
            }
        }
    }
    mapped
}

fn collect_line_start_module_openers(source: &str, out: &mut Vec<usize>) {
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let trimmed_start = line.len() - line.trim_start_matches([' ', '\t']).len();
        let rest = &line[trimmed_start..];
        if rest.len() >= 8 && rest.as_bytes()[..8].eq_ignore_ascii_case(b"[[module") {
            let opener = offset + trimmed_start;
            if find_module_head_close_end(source, opener).is_some() {
                out.push(opener);
            }
        }
        offset += line.len();
    }
}

fn preserve_post_iftags_space_only_para_leads(output: &mut String) {
    let opaque = LiteralRegionIndex::for_parser_functions(output);
    let bytes = output.as_bytes();
    let mut replacements: Vec<Range<usize>> = Vec::new();
    let mut line_start = 0usize;
    while line_start < bytes.len() {
        let line_end = output[line_start..]
            .find('\n')
            .map_or(bytes.len(), |rel| line_start + rel);
        let next_line_start = if line_end < bytes.len() {
            line_end + 1
        } else {
            bytes.len()
        };
        if line_end > line_start
            && next_line_start < bytes.len()
            && bytes[next_line_start] != b'\n'
            && !opaque.contains(line_start)
            && bytes[line_start..line_end]
                .iter()
                .all(|b| matches!(b, b' ' | b'\t'))
        {
            let at_para_start = line_start == 0
                || output[..line_start].ends_with("\n\n")
                || bytes[..line_start].iter().all(|&b| b == b'\n');
            if at_para_start {
                replacements.push(line_start..line_end);
            }
        }
        line_start = next_line_start;
    }
    if replacements.is_empty() {
        return;
    }
    let mut patched = String::with_capacity(output.len());
    let mut cursor = 0usize;
    for range in replacements {
        patched.push_str(&output[cursor..range.start]);
        patched.push('\0');
        cursor = range.end;
    }
    patched.push_str(&output[cursor..]);
    *output = patched;
}

fn neutralize_newly_formed_pre_iftags(
    output: &mut String,
    surviving_starts: &BTreeSet<usize>,
) {
    let new_opaque = LiteralRegionIndex::for_parser_functions(output);
    let mut barriers: BTreeSet<usize> = BTreeSet::new();

    for range in new_opaque.ranges() {
        if surviving_starts.contains(&range.start) {
            continue;
        }
        let slice = &output[range.clone()];
        if slice.starts_with("[[") {
            barriers.insert(range.start + 2);
        } else if slice.starts_with("@@") || slice.starts_with("@<") {
            barriers.insert(range.start + 1);
        }
    }

    let mut module_openers = Vec::new();
    collect_line_start_module_openers(output, &mut module_openers);
    for opener in module_openers {
        if !surviving_starts.contains(&opener) && !new_opaque.contains(opener) {
            barriers.insert(opener + 2);
        }
    }

    if barriers.is_empty() {
        return;
    }

    let mut patched = String::with_capacity(output.len() + barriers.len());
    let mut cursor = 0usize;
    for barrier in barriers {
        debug_assert!(barrier >= cursor && barrier <= output.len());
        patched.push_str(&output[cursor..barrier]);
        patched.push('\0');
        cursor = barrier;
    }
    patched.push_str(&output[cursor..]);
    *output = patched;
}

#[cfg(test)]
mod targeted_tests {
    use super::*;

    fn page() -> PageInfo<'static> {
        PageInfo::dummy()
    }

    #[test]
    fn targeted_iftags_helpers_cover_edges() {
        let page = page();
        assert!(matches!(
            resolve_wikidot_iftags("plain", &page, true),
            WikidotIftagsResolution::NotApplicable
        ));
        assert!(matches!(
            resolve_wikidot_iftags("[[iftags +x]]gone[[/iftags]]", &page, true),
            WikidotIftagsResolution::Rewritten(_)
        ));
        assert!(matches!(
            resolve_wikidot_iftags("[[iftags +x]]gone[[/iftags]]", &page, true),
            WikidotIftagsResolution::Rewritten(_)
        ));
        assert!(matches!(
            resolve_wikidot_iftags(
                "a@[[iftags +x]]b[[/iftags]]@[[iftags -x]]c[[/iftags]]",
                &page,
                true
            ),
            WikidotIftagsResolution::Rewritten(_)
        ));
        assert!(matches!(
            resolve_wikidot_iftags("a@[[iftags -x]]@b[[/iftags]]", &page, true),
            WikidotIftagsResolution::Rewritten(_)
        ));
        assert!(matches!(
            resolve_wikidot_iftags("[[iftags +x]]unclosed", &page, true),
            WikidotIftagsResolution::Unchanged
        ));
        assert!(matches!(
            resolve_wikidot_iftags("[[iftags +x]]unclosed [!-- x --]", &page, true),
            WikidotIftagsResolution::Rewritten(_)
        ));
        assert!(matches!(
            resolve_wikidot_iftags("plain [!-- comment --]", &page, true),
            WikidotIftagsResolution::NotApplicable
        ));
        for source in [
            "@@[[if[!--x--]tags +x]]@@",
            "[[iftags[!--x--]",
            "[!--[[if[!--x--]tags--]",
        ] {
            let _ = resolve_wikidot_iftags(source, &page, true);
        }
        assert_eq!(match_iftags_opener("nope", 0), None);
        assert_eq!(match_iftags_opener("[[iftags", 0), None);
        assert_eq!(match_iftags_opener("[[iftags x]]", 0), Some((8..10, 12)));
    }
}
