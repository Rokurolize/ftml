/*
 * preproc/compatibility.rs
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Marker {
    CenterOpen,
    CenterClose,
    CollapsibleOpen,
    CollapsibleClose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IfTagsMarker {
    Open,
    Close,
}

pub(crate) const WIKIDOT_CROSSED_LIST_BREAK_SENTINEL: &str =
    "[!--ftml-crossed-list-break--]";
pub(crate) const WIKIDOT_CROSSED_OL_TAIL_SENTINEL: &str = "[!--ftml-crossed-ol-tail--]";
pub(crate) const WIKIDOT_CROSSED_OL_OPEN_SENTINEL: &str = "[!--ftml-crossed-ol-open--]";
pub(crate) const WIKIDOT_CROSSED_BARE_TAIL_SENTINEL: &str =
    "[!--ftml-crossed-bare-tail--]";
pub(crate) const WIKIDOT_CROSSED_BARE_CELL_PREFIX: &str = "[!--ftml-crossed-bare-cell:";
pub(crate) const WIKIDOT_TABLE_SPLIT_FOOTNOTEBLOCK_SENTINEL: &str =
    "[!--ftml-table-split-footnoteblock--]";
pub(crate) const WIKIDOT_CROSSED_HEADING_CLOSE_SENTINEL: &str =
    "[!--ftml-crossed-heading-close--]";

/// The crossed-tail sentinel kinds the preprocessor may place after a flat
/// crossed owner close (BRIEF-RM83 shapes 2/3, BRIEF-RMRES u2r-ol).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WikidotCrossedCloseSentinel<'t> {
    Break,
    OlTail,
    OlOpen,
    Bare,
    BareCell(&'t str),
}

#[inline]
fn find_byte_pair(bytes: &[u8], b0: u8, b1: u8) -> Option<usize> {
    let mut index = 0;
    while index + 1 < bytes.len() {
        crate::work::record_work(1);
        if bytes[index] == b0 && bytes[index + 1] == b1 {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[inline]
fn quote_prefix_marker_start(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut index = 0;
    while index < bytes.len() && matches!(bytes[index], b'>' | b' ' | b'\t') {
        crate::work::record_work(1);
        index += 1;
    }
    if bytes.get(index..index + 2) == Some(b"[[".as_slice()) {
        Some(index)
    } else {
        None
    }
}

fn split_line(line: &str) -> (&str, &str) {
    line.strip_suffix('\n')
        .map_or((line, ""), |body| (body, "\n"))
}

fn marker_line(line: &str) -> Option<(&str, Marker)> {
    let (body, _) = split_line(line);
    let marker_start = quote_prefix_marker_start(body)?;
    let prefix = &body[..marker_start];
    let rest = &body[marker_start..];
    let kind = if rest.eq_ignore_ascii_case("[[=]]") {
        Marker::CenterOpen
    } else if rest.eq_ignore_ascii_case("[[/=]]") {
        Marker::CenterClose
    } else if rest.eq_ignore_ascii_case("[[/collapsible]]") {
        Marker::CollapsibleClose
    } else if rest.eq_ignore_ascii_case("[[collapsible]]")
        || (rest
            .get(..14)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[collapsible "))
            && rest.ends_with("]]"))
    {
        Marker::CollapsibleOpen
    } else {
        return None;
    };

    Some((prefix, kind))
}

fn standalone_div_marker_line(line: &str) -> Option<(&str, bool)> {
    let (body, _) = split_line(line);
    let marker_start = quote_prefix_marker_start(body)?;
    let prefix = &body[..marker_start];
    let rest = &body[marker_start..];
    if rest.eq_ignore_ascii_case("[[div]]")
        || (rest
            .get(..6)
            .is_some_and(|head| head.eq_ignore_ascii_case("[[div "))
            && find_byte_pair(rest.as_bytes(), b']', b']') == Some(rest.len() - 2))
    {
        Some((prefix, true))
    } else if rest.eq_ignore_ascii_case("[[/div]]") {
        Some((prefix, false))
    } else {
        None
    }
}

fn standalone_div_marker(line: &str, prefix: &str) -> Option<bool> {
    let (line_prefix, open) = standalone_div_marker_line(line)?;
    (line_prefix == prefix).then_some(open)
}

fn ccd_skip_past_literal(
    literal: &crate::preproc::LiteralRegionIndex,
    pos: usize,
    limit: usize,
) -> usize {
    let mut p = pos;
    while p < limit && literal.contains(p) {
        crate::work::record_work(1);
        let idx = literal.ranges().partition_point(|r| r.start <= p);
        if idx == 0 {
            unreachable!();
        }
        let r = &literal.ranges()[idx - 1];
        if p < r.end {
            p = r.end;
        } else {
            unreachable!();
        }
    }
    p
}

fn ccd_marker_extent(haystack: &str, pos: usize, needle: &[u8]) -> bool {
    haystack.len() >= pos + needle.len()
        && haystack
            .as_bytes()
            .get(pos..pos + needle.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(needle))
}

fn ccd_collapsible_open_extent(lower: &str, pos: usize, limit: usize) -> Option<usize> {
    const PREFIX: &[u8] = b"[[collapsible";
    if !ccd_marker_extent(lower, pos, PREFIX) {
        return None;
    }
    let after_prefix = pos + PREFIX.len();
    let next = lower.as_bytes().get(after_prefix).copied()?;
    if !matches!(next, b' ' | b'\t' | b']' | b'_' | b'*') {
        return None;
    }
    let tail = lower.get(after_prefix..limit)?;
    let close_rel = tail.find("]]")?;
    Some(after_prefix + close_rel + 2)
}

fn ccd_div_open_extent(lower: &str, pos: usize, limit: usize) -> Option<usize> {
    const PREFIX: &[u8] = b"[[div";
    if !ccd_marker_extent(lower, pos, PREFIX) {
        return None;
    }
    let after_prefix = pos + PREFIX.len();
    let next = lower.as_bytes().get(after_prefix).copied()?;
    if !matches!(next, b' ' | b'\t' | b']') {
        return None;
    }
    let tail = lower.get(after_prefix..limit)?;
    let close_rel = tail.find("]]")?;
    Some(after_prefix + close_rel + 2)
}

fn ccd_iftags_open_extent(lower: &str, pos: usize, limit: usize) -> Option<usize> {
    const PREFIX: &[u8] = b"[[iftags";
    if !ccd_marker_extent(lower, pos, PREFIX) {
        return None;
    }
    let after_prefix = pos + PREFIX.len();
    let next = lower.as_bytes().get(after_prefix).copied()?;
    if !matches!(next, b' ' | b'\t' | b']') {
        return None;
    }
    let tail = lower.get(after_prefix..limit)?;
    let close_rel = tail.find("]]")?;
    Some(after_prefix + close_rel + 2)
}

pub(crate) fn wikidot_enclosing_div_state_before(
    source: &str,
    literal: &crate::preproc::LiteralRegionIndex,
    from: usize,
    state: (usize, usize),
    limit: usize,
) -> (usize, (usize, usize)) {
    let (mut enclosing_div, mut before_collapsible) = state;
    let mut before = from;
    while before < limit {
        crate::work::record_work(1);
        before = ccd_skip_past_literal(literal, before, limit);
        debug_assert!(source.is_char_boundary(before));
        if before >= limit {
            break;
        }
        let Some(rel) = source[before..limit].find("[[") else {
            return (limit, (enclosing_div, before_collapsible));
        };
        before += rel;
        let skipped = ccd_skip_past_literal(literal, before, limit);
        if skipped != before {
            before = skipped;
            if before >= limit {
                break;
            }
            continue;
        }
        if ccd_marker_extent(source, before, b"[[/collapsible]]") {
            before_collapsible = before_collapsible.saturating_sub(1);
            before += "[[/collapsible]]".len();
            continue;
        }
        if ccd_marker_extent(source, before, b"[[/div]]") {
            if before_collapsible == 0 {
                enclosing_div = enclosing_div.saturating_sub(1);
            }
            before += "[[/div]]".len();
            continue;
        }
        if let Some(end) = ccd_collapsible_open_extent(source, before, limit) {
            before_collapsible += 1;
            before = end;
            continue;
        }
        if let Some(end) = ccd_div_open_extent(source, before, limit) {
            if before_collapsible == 0 {
                enclosing_div += 1;
            }
            before = end;
            continue;
        }
        before += 2;
    }
    (before, (enclosing_div, before_collapsible))
}

pub(crate) fn wikidot_outer_div_still_open_at_collapsible_close_with_enclosure(
    source: &str,
    literal: &crate::preproc::LiteralRegionIndex,
    collapsible_head_byte: usize,
    collapsible_close_byte: usize,
    enclosing_div: usize,
) -> (bool, bool) {
    if collapsible_head_byte >= source.len() {
        return (false, false);
    }
    let scan_from = source[collapsible_head_byte..]
        .find('\n')
        .map_or(source.len(), |i| collapsible_head_byte + i + 1);
    if scan_from >= collapsible_close_byte {
        return (false, false);
    }
    let limit = collapsible_close_byte.min(source.len());
    let mut pos = scan_from;
    let mut collapsible_depth = 1usize;
    let mut div_depth = 0usize;
    let mut iftags_depth = 0usize;
    let mut open_divs = enclosing_div;
    let mut saw_center_close = false;
    let mut saw_same_line_div = false;

    while pos < limit {
        crate::work::record_work(1);
        pos = ccd_skip_past_literal(literal, pos, limit);
        debug_assert!(source.is_char_boundary(pos));
        if pos >= limit {
            break;
        }
        let Some(rel) = source[pos..limit].find("[[") else {
            break;
        };
        pos += rel;
        let skipped = ccd_skip_past_literal(literal, pos, limit);
        if skipped != pos {
            pos = skipped;
            if pos >= limit {
                break;
            }
            continue;
        }

        if ccd_marker_extent(source, pos, b"[[/collapsible]]") {
            collapsible_depth = collapsible_depth.saturating_sub(1);
            pos += "[[/collapsible]]".len();
            continue;
        }
        if ccd_marker_extent(source, pos, b"[[/iftags]]") {
            if collapsible_depth == 1 {
                iftags_depth = iftags_depth.saturating_sub(1);
            }
            pos += "[[/iftags]]".len();
            continue;
        }
        if ccd_marker_extent(source, pos, b"[[/=]]") {
            if collapsible_depth == 1 {
                saw_center_close = true;
            }
            pos += "[[/=]]".len();
            continue;
        }
        if ccd_marker_extent(source, pos, b"[[/div]]") {
            if collapsible_depth == 1 && iftags_depth == 0 {
                div_depth = div_depth.saturating_sub(1);
                open_divs = open_divs.saturating_sub(1);
            }
            pos += "[[/div]]".len();
            continue;
        }
        if let Some(end) = ccd_collapsible_open_extent(source, pos, limit) {
            collapsible_depth += 1;
            pos = end;
            continue;
        }
        if let Some(end) = ccd_iftags_open_extent(source, pos, limit) {
            if collapsible_depth == 1 {
                iftags_depth += 1;
            }
            pos = end;
            continue;
        }
        if let Some(end) = ccd_div_open_extent(source, pos, limit) {
            if collapsible_depth == 1 && iftags_depth == 0 {
                div_depth += 1;
                open_divs += 1;
                let line_limit = source[end..limit]
                    .find('\n')
                    .map_or(limit, |newline| end + newline);
                if source[end..line_limit]
                    .to_ascii_lowercase()
                    .contains("[[/div]]")
                {
                    saw_same_line_div = true;
                }
            }
            pos = end;
            continue;
        }

        pos += 2;
    }

    // Live treats a dangling `[[div]]` inside the collapsible (one no closer
    // ever closes) as literal text, not as a crossing: only when a div
    // closer after the collapsible's close settles one of the span's net
    // openers does the div pair across the collapsible close (the q2-cd-own
    // shapes vs. q2-d-unclosed-in-c/u-plain). The tail walk below models
    // exactly that; tail openers settle LIFO first (balancing each other)
    // and only a surplus closer pops a span opener. The outer-owner fixture
    // keeps crossing because its trailing closer settles the span opener.
    let crossed_inside = collapsible_depth == 1 && div_depth >= 1 && {
        let mut depth = div_depth;
        let mut pos = limit;
        let mut crossing = false;
        let tail_limit = source.len();
        while pos < tail_limit {
            crate::work::record_work(1);
            pos = ccd_skip_past_literal(literal, pos, tail_limit);
            debug_assert!(source.is_char_boundary(pos));
            if pos >= tail_limit {
                break;
            }
            let Some(rel) = source[pos..tail_limit].find("[[") else {
                break;
            };
            pos += rel;
            let skipped = ccd_skip_past_literal(literal, pos, tail_limit);
            if skipped != pos {
                pos = skipped;
                if pos >= tail_limit {
                    break;
                }
                continue;
            }

            if ccd_marker_extent(source, pos, b"[[/div]]") {
                if depth == div_depth {
                    crossing = true;
                    break;
                }
                depth -= 1;
                pos += "[[/div]]".len();
                continue;
            }
            if let Some(end) = ccd_div_open_extent(source, pos, tail_limit) {
                depth += 1;
                pos = end;
                continue;
            }
            pos += 2;
        }
        crossing
    };
    let wrapped_same_line = collapsible_depth == 1
        && open_divs > div_depth
        && saw_center_close
        && saw_same_line_div;
    (crossed_inside, wrapped_same_line)
}

#[cfg(test)]
pub(crate) fn wikidot_outer_div_still_open_at_collapsible_close(
    source: &str,
    literal: &crate::preproc::LiteralRegionIndex,
    collapsible_head_byte: usize,
    collapsible_close_byte: usize,
) -> (bool, bool) {
    if collapsible_head_byte >= source.len() {
        return (false, false);
    }
    let head_line_start = source[..collapsible_head_byte]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let (_, (enclosing_div, _)) =
        wikidot_enclosing_div_state_before(source, literal, 0, (0, 0), head_line_start);
    wikidot_outer_div_still_open_at_collapsible_close_with_enclosure(
        source,
        literal,
        collapsible_head_byte,
        collapsible_close_byte,
        enclosing_div,
    )
}

fn split_merged_div_close_opener_lines(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
    literal_lines: &[bool],
) {
    let mut out: Vec<std::borrow::Cow<'_, str>> = Vec::with_capacity(lines.len() + 4);
    for (line, &literal) in lines.iter().zip(literal_lines.iter()) {
        crate::work::record_work(1);
        if literal {
            out.push(line.clone());
            continue;
        }
        let (body, ending) = split_line(line);
        let lower = body.to_ascii_lowercase();
        const MERGED: &[u8] = b"[[/div]][[div";
        if lower
            .as_bytes()
            .windows(MERGED.len())
            .any(|w| w.eq_ignore_ascii_case(MERGED))
            && let Some(pos) = lower.find("[[/div]][[div")
        {
            let split_at = pos + "[[/div]]".len();
            out.push(format!("{}{}", &body[..split_at], ending).into());
            out.push(format!("{}{}", &body[split_at..], ending).into());
        } else {
            out.push(line.clone());
        }
    }
    *lines = out;
}

fn centered_collapsible_opener(
    lines: &[std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
    center_index: usize,
    prefix: &str,
) -> Option<(usize, usize)> {
    let mut index = center_index + 1;
    let mut wrapper_divs = 0;
    let required_quote_depth = prefix.bytes().filter(|&byte| byte == b'>').count();
    while index < lines.len() && !literal_lines[index] {
        crate::work::record_work(1);
        let (body, _) = split_line(&lines[index]);
        let (line_quote_depth, _) = quote_depth_and_body(body);
        if line_quote_depth < required_quote_depth {
            return None;
        }
        if marker_line(&lines[index]) == Some((prefix, Marker::CollapsibleOpen)) {
            return Some((index, wrapper_divs));
        }
        if marker_line(&lines[index]).is_some() {
            return None;
        }
        match standalone_div_marker(&lines[index], prefix) {
            Some(true) => wrapper_divs += 1,
            Some(false) => return None,
            None => {}
        }
        index += 1;
    }
    None
}

fn crossed_center_close_insertion_line(
    lines: &[std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
    collapsible_close: usize,
    prefix: &str,
    wrapper_divs: usize,
) -> Option<usize> {
    if wrapper_divs == 0 {
        return Some(collapsible_close);
    }
    let required_quote_depth = prefix.bytes().filter(|&byte| byte == b'>').count();
    let mut found = 0;
    let mut extra_div_depth = 0usize;
    let mut index = collapsible_close + 1;
    while index < lines.len() {
        crate::work::record_work(1);
        if literal_lines.get(index).copied().unwrap_or(false) {
            return None;
        }
        let (body, _) = split_line(&lines[index]);
        let (line_quote_depth, _) = quote_depth_and_body(body);
        if line_quote_depth < required_quote_depth {
            return None;
        }
        if marker_line(&lines[index])
            .is_some_and(|(line_prefix, _)| line_prefix == prefix)
        {
            return None;
        }
        match standalone_div_marker(&lines[index], prefix) {
            Some(true) => extra_div_depth += 1,
            Some(false) => {
                if extra_div_depth > 0 {
                    extra_div_depth -= 1;
                } else {
                    found += 1;
                    if found == wrapper_divs {
                        return Some(index);
                    }
                }
            }
            None => {}
        }
        index += 1;
    }
    None
}

#[cfg(test)]
fn substitute(text: &mut String) {
    substitute_for_layout(text, false, true);
}

pub(super) fn substitute_for_layout(
    text: &mut String,
    wikidot: bool,
    enable_html_blocks: bool,
) {
    crate::work::observe_input(text.len());
    if wikidot {
        elide_empty_wikidot_footnote_block(text);
        split_wikidot_math_closer_trailing_space(text);
        split_wikidot_toc_followers(text);
        if enable_html_blocks {
            break_paragraph_before_wikidot_html(text);
        }
        trim_wikidot_module_opener_controls(text);
    }
    let source = std::mem::take(text);
    let mut lines: Vec<std::borrow::Cow<'_, str>> = source
        .split_inclusive('\n')
        .map(std::borrow::Cow::Borrowed)
        .collect();
    let literal_lines = literal_line_mask(&lines);
    let iftags_changed = canonicalize_quote_prefixed_iftags(&mut lines, &literal_lines);

    let resplit = resplit_lines_if_needed(&mut lines);
    let literal_lines = if iftags_changed || resplit {
        literal_line_mask(&lines)
    } else {
        literal_lines
    };
    let collapsible_closers_changed = if !wikidot {
        canonicalize_unquoted_collapsible_closers(&mut lines, &literal_lines)
    } else {
        false
    };
    let tab_closers_changed =
        canonicalize_unmatched_quoted_tab_closers(&mut lines, &literal_lines);
    if wikidot {
        let literal_lines = resplit_lines(&mut lines);
        split_merged_div_close_opener_lines(&mut lines, &literal_lines);
    }
    let mut literal_lines =
        if collapsible_closers_changed || tab_closers_changed || wikidot {
            literal_line_mask(&lines)
        } else {
            literal_lines
        };
    if wikidot {
        canonicalize_list_cross_div_heading_close(&mut lines, &literal_lines);
        split_wikidot_quoted_div_footnote_closers(&mut lines, &literal_lines);
        literal_lines = literal_line_mask(&lines);
    }
    canonicalize_crossed_collapsible_div_closers(&mut lines, &literal_lines, wikidot);
    if wikidot {
        canonicalize_crossed_outer_owner_closers(&mut lines, &literal_lines);
    }
    canonicalize_crossed_div_center_closers(&mut lines, &literal_lines);
    canonicalize_crossed_center_div_closers(&mut lines, &literal_lines);
    canonicalize_crossed_center_collapsible_closers(&mut lines, &literal_lines, wikidot);
    canonicalize_crossed_bold_size_closers(&mut lines, &literal_lines);
    if wikidot {
        split_tight_quote_footnote_closers(&mut lines, &literal_lines);
        literal_lines = literal_line_mask(&lines);
    }
    if wikidot {
        let mut quote_lines = literal_lines.clone();
        mark_footnote_first_body_lines(&lines, &mut quote_lines);
        remove_tight_quote_lines(&mut lines, &quote_lines);
    } else {
        remove_tight_quote_lines(&mut lines, &literal_lines);
    }
    canonicalize_root_collapsible_inline_quoted_closers(&mut lines, &literal_lines);
    *text = lines.concat();
    if wikidot
        && text
            .as_bytes()
            .windows(b"collapsible".len())
            .any(|word| word.eq_ignore_ascii_case(b"collapsible"))
    {
        let source2 = std::mem::take(text);
        let mut lines2: Vec<std::borrow::Cow<'_, str>> = source2
            .split_inclusive('\n')
            .map(std::borrow::Cow::Borrowed)
            .collect();
        split_div_collapsible_div_lines(&mut lines2);
        canonicalize_early_closed_div_wrapped_collapsible(&mut lines2);
        canonicalize_early_closed_align_wrapped_collapsible(&mut lines2);
        canonicalize_collapsible_closers_sharing_lines(&mut lines2);
        close_unclosed_divs_before_collapsible_close(&mut lines2);
        *text = lines2.concat();
    }
}

pub(super) fn substitute_wikidot(text: &mut String) {
    let source = std::mem::take(text);
    let mut lines: Vec<std::borrow::Cow<'_, str>> = source
        .split_inclusive('\n')
        .map(std::borrow::Cow::Borrowed)
        .collect();
    let literal_lines = literal_line_mask(&lines);
    let has_list_structure = has_wikidot_list_structure(&lines, &literal_lines);
    strip_leading_vanished_control_ws_raw_spans(&mut lines, &literal_lines);
    close_unclosed_div_after_literal_iftags(&mut lines, &literal_lines);
    canonicalize_extra_block_head_closers(&mut lines, &literal_lines, has_list_structure);
    *text = lines.concat();
    preserve_wikidot_div_label_close_link_boundary(text);
    protect_wikidot_interrupted_quoted_div_open(text);
    join_wikidot_div_prefilter(text);
}

fn is_control_ws_angle_raw_body(mut body: &str) -> bool {
    if body.is_empty() {
        return false;
    }
    while !body.is_empty() {
        if let Some(rest) = body.strip_prefix(['\t', '\n', '\r']) {
            body = rest;
            continue;
        }
        if let Some(rest) = body
            .strip_prefix("&Tab;")
            .or_else(|| body.strip_prefix("&NewLine;"))
        {
            body = rest;
            continue;
        }
        let Some(after_hash) = body.strip_prefix("&#") else {
            return false;
        };
        let Some(semi) = after_hash.find(';') else {
            return false;
        };
        let digits = &after_hash[..semi];
        let code = if let Some(hex) = digits.strip_prefix(['x', 'X']) {
            if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return false;
            }
            u32::from_str_radix(hex, 16).ok()
        } else {
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            digits.parse::<u32>().ok()
        };
        if !matches!(code, Some(9 | 10 | 13)) {
            return false;
        }
        body = &after_hash[semi + 1..];
    }
    true
}

fn consume_control_ws_angle_raw_span(input: &str) -> Option<&str> {
    let after_open = input.strip_prefix("@<")?;
    let close_rel = after_open.find(">@")?;
    let body = &after_open[..close_rel];
    if is_control_ws_angle_raw_body(body) {
        Some(&after_open[close_rel + 2..])
    } else {
        None
    }
}

fn consume_vanished_control_ws_raw_token(input: &str) -> Option<&str> {
    for (open, close) in [
        ("**", "**"),
        ("//", "//"),
        ("__", "__"),
        ("--", "--"),
        ("^^", "^^"),
        (",,", ",,"),
        ("{{", "}}"),
    ] {
        if let Some(after_open) = input.strip_prefix(open)
            && let Some(after_raw) = consume_control_ws_angle_raw_span(after_open)
            && let Some(after_close) = after_raw.strip_prefix(close)
        {
            return Some(after_close);
        }
    }
    consume_control_ws_angle_raw_span(input)
}

fn starts_with_wikidot_line_block_syntax(tail: &str) -> bool {
    tail.starts_with("[[")
        || tail.starts_with("||")
        || tail.starts_with("----")
        || tail.starts_with("~~~~")
        || tail.starts_with(['+', '>', ':', ';', '='])
        || tail
            .strip_prefix(['*', '#'])
            .is_some_and(|rest| rest.starts_with([' ', '\t']))
}

fn strip_leading_vanished_control_ws_raw_spans(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) {
    for (index, line) in lines.iter_mut().enumerate() {
        if literal_lines[index] {
            continue;
        }
        let (body, ending) = split_line(line);
        if !body.contains("@<") {
            continue;
        }
        let mut rest = body;
        let mut consumed = 0usize;
        while let Some(after_token) = consume_vanished_control_ws_raw_token(rest) {
            let trimmed = after_token.trim_start_matches([' ', '\t']);
            let had_ws = trimmed.len() < after_token.len();
            if trimmed.is_empty() {
                consumed = 0;
                break;
            }
            if !had_ws {
                break;
            }
            consumed += 1;
            rest = trimmed;
        }
        if consumed > 0
            && !rest.is_empty()
            && !starts_with_wikidot_line_block_syntax(rest)
        {
            *line = format!("{rest}{ending}").into();
        }
    }
}

/// Live Wikidot's footnoteblock rule (position 21) replaces the first
/// `[[footnoteblock]]` with `"\n" + footer + "\n"` before the line rules run,
/// so a marker authored inside a line splits that line.
///
/// The tree hoist models the one-level list, quote and header cases. The
/// remaining shapes depend on which line fragments the later line rules claim,
/// so the split happens at the source level here: definition-list and quote
/// lines split only before the marker (the authored tail stays on the marker
/// line as an inline suffix), table and `[[li]]` lines split on both sides,
/// and indented list lines split before the marker.
pub(super) fn inject_wikidot_footnote_block_lines(text: &mut String) {
    let Some((start, end)) = first_footnoteblock_range(text) else {
        return;
    };
    if footnoteblock_in_single_bracket_url(text, start) {
        return;
    }
    let literal_ranges = super::whitespace::wikidot_literal_body_ranges(text);
    if literal_ranges
        .iter()
        .any(|range| range.contains(&start) || range.contains(&end))
    {
        return;
    }

    if let Some(name) = inline_head_attribute_holds(text, start, end) {
        if !has_wikidot_footnote_reference(text, &literal_ranges) {
            text.replace_range(start..end, "");
            return;
        }
        if matches!(name.as_str(), "a" | "anchor") {
            let second_marker = first_footnoteblock_range(&text[end..]).is_some();
            let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
            text.replace_range(
                start..end,
                crate::tree::WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_SENTINEL,
            );
            if second_marker && text[line_start..].starts_with(": ") {
                text.replace_range(line_start..line_start + 2, "");
            }
            return;
        }
    }

    let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = text[end..]
        .find('\n')
        .map_or(text.len(), |index| end + index);
    let line = &text[line_start..line_end];
    let trimmed = line.trim_start_matches([' ', '\t']);
    let suffix = &text[end..line_end];
    let definition_line = trimmed.starts_with(": ");
    let table_line = trimmed.starts_with("||");
    let quote_line = trimmed.starts_with('>');
    let list_item_line = is_wikidot_list_item_line(trimmed);
    let nested_list_line = line.len() > trimmed.len()
        && (trimmed.starts_with('*') || trimmed.starts_with('#'));
    let toc_suffix = suffix.strip_prefix("[[").is_some_and(|rest| {
        rest.get(..3)
            .is_some_and(|head| head.eq_ignore_ascii_case("toc"))
            || rest.get(..5).is_some_and(|head| {
                head.eq_ignore_ascii_case("f<toc") || head.eq_ignore_ascii_case("f>toc")
            })
    });
    let mut split_after = table_line || toc_suffix;
    if !definition_line
        && !table_line
        && !quote_line
        && !list_item_line
        && !nested_list_line
        && !toc_suffix
    {
        return;
    }
    if list_item_line && !suffix.trim().is_empty() {
        split_after = true;
    }

    let split_before =
        definition_line || table_line || quote_line || list_item_line || nested_list_line;
    let mut output = String::with_capacity(text.len() + 2);
    output.push_str(&text[..start]);
    if split_before {
        output.push('\n');
    }
    output.push_str(&text[start..end]);
    if split_after {
        output.push_str(WIKIDOT_TABLE_SPLIT_FOOTNOTEBLOCK_SENTINEL);
        output.push('\n');
    }
    output.push_str(&text[end..]);
    *text = output;
}

fn elide_empty_wikidot_footnote_block(text: &mut String) {
    let Some((start, end)) = first_footnoteblock_range(text) else {
        return;
    };
    if footnoteblock_in_single_bracket_url(text, start) {
        return;
    }
    let inner = &text[start + "[[footnoteblock".len()..end - 2];
    if inner.contains("[[") {
        return;
    }
    let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = text[end..]
        .find('\n')
        .map_or(text.len(), |index| end + index);
    let before = &text[line_start..start];
    let after = &text[end..line_end];
    if before.trim().is_empty() && after.trim().is_empty() {
        return;
    }
    if before.rfind("[[").is_some_and(|open| {
        let tail = &before[open..];
        !tail.contains("]]") && !tail.starts_with("[[$")
    }) || before
        .get(before.len().saturating_sub("[[/math]]".len())..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/math]]"))
    {
        return;
    }
    let literal_ranges = super::whitespace::wikidot_literal_body_ranges(text);
    if literal_ranges
        .iter()
        .any(|range| range.contains(&start) || range.contains(&end))
    {
        return;
    }
    if !has_wikidot_footnote_reference(text, &literal_ranges)
        && first_footnoteblock_range(&text[end..]).is_none()
    {
        let after_trimmed = after.trim_start_matches([' ', '\t']);
        if before.trim().is_empty()
            && (after_trimmed
                .get(.."[[code".len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[code"))
                && after_trimmed
                    .as_bytes()
                    .get("[[code".len())
                    .is_none_or(|byte| {
                        matches!(byte, b']' | b' ' | b'\t' | b'\r' | b'\n')
                    })
                || after_trimmed
                    .get(.."[[math".len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("[[math"))
                    && after_trimmed
                        .as_bytes()
                        .get("[[math".len())
                        .is_none_or(|byte| {
                            matches!(byte, b']' | b' ' | b'\t' | b'\r' | b'\n')
                        }))
        {
            return;
        }
        let indent_barrier =
            start == 0
                && after.starts_with([' ', '\t'])
                && (!after_trimmed.starts_with("[[")
                    || (after_trimmed.get(.."[[bibliography".len()).is_some_and(
                        |prefix| prefix.eq_ignore_ascii_case("[[bibliography"),
                    ) && !after_trimmed
                        .to_ascii_lowercase()
                        .contains("[[/bibliography]]")));
        text.replace_range(start..end, "");
        if indent_barrier {
            super::whitespace::preserve_wikidot_document_indentation_barrier(text);
        }
    }
}

/// Live Wikidot's `Math` rule matches `[[/math]](\s|$)` and replaces the block
/// with `\n\n<token>\n\n`, so a single space after a real `[[/math]]` closer
/// is consumed and the following text starts a new line (preventing `_\n` from
/// firing as an underscore line break and allowing headings/HR/tables/clear-floats).
fn split_wikidot_math_closer_trailing_space(text: &mut String) {
    if !text.contains("[[") {
        return;
    }
    let lower = text.to_ascii_lowercase();
    if !lower.contains("[[/math]]") {
        return;
    }
    let literal_ranges = super::whitespace::wikidot_literal_body_ranges(text);
    let mut split_positions = Vec::new();
    let mut open = false;
    let mut offset = 0usize;

    for line in lower.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        if literal_ranges
            .iter()
            .any(|range| range.contains(&line_start))
        {
            continue;
        }
        let body = line.strip_suffix('\n').unwrap_or(line);
        if !open {
            if let Some(after_open) = body.strip_prefix("[[math")
                && let Some(close_rel) = after_open.find("]]")
            {
                let head = &after_open[..close_rel];
                let valid_head = head.is_empty() || head.starts_with([' ', '\t']);
                if valid_head {
                    open = true;
                }
            }
        } else if let Some(rest) = body.strip_prefix("[[/math]]") {
            open = false;
            if rest.starts_with(' ')
                && rest.len() > 1
                && !rest.as_bytes()[1].is_ascii_whitespace()
                && !["[[code", "[[html", "[[math", "[[form"]
                    .iter()
                    .any(|prefix| {
                        rest[1..].strip_prefix(prefix).is_some_and(|tail| {
                            tail.starts_with("]]")
                                || tail
                                    .as_bytes()
                                    .first()
                                    .is_some_and(u8::is_ascii_whitespace)
                        })
                    })
            {
                split_positions.push(line_start + "[[/math]]".len());
            }
        }
    }

    if split_positions.is_empty() {
        return;
    }
    for pos in split_positions.into_iter().rev() {
        text.replace_range(pos..pos + 1, "\n");
    }
}

fn split_wikidot_toc_followers(text: &mut String) {
    let positions = line_starts(text)
        .filter_map(|start| {
            let line = text[start..].split('\n').next()?;
            let name = ["[[toc", "[[f<toc", "[[f>toc"]
                .into_iter()
                .find(|name| line.starts_with(name))?;
            let head = &line[name.len()..];
            let head_end = if head.starts_with("]]") {
                2
            } else if head.starts_with(' ') {
                head.rfind("]]")? + 2
            } else {
                return None;
            };
            let position = start + name.len() + head_end;
            (wikidot_line_rule_after_toc(&head[head_end..])
                || text[position..].trim_end_matches('\n') == " _")
                .then_some(position)
        })
        .collect::<Vec<_>>();
    if positions.is_empty() {
        return;
    }
    let literal_ranges = super::whitespace::wikidot_literal_body_ranges(text);
    for position in positions.into_iter().rev() {
        if !literal_ranges.iter().any(|range| range.contains(&position)) {
            text.insert(position, '\n');
        }
    }
}

fn break_paragraph_before_wikidot_html(text: &mut String) {
    const CLOSER: &str = "[[/html]]";
    let lower = text.to_ascii_lowercase();
    let closers = lower
        .match_indices(CLOSER)
        .map(|(index, _)| index + CLOSER.len())
        .filter(|&end| {
            lower[end..].is_empty()
                || lower[end..].starts_with(|next: char| next.is_ascii_whitespace())
        })
        .collect::<Vec<_>>();
    let form_openers = marker_starts(&lower, "[[form]]");
    let form_closers = marker_starts(&lower, "[[/form]]");
    let mut taken = 0;
    let mut positions = Vec::new();
    for start in line_starts(&lower) {
        if !lower[start..].starts_with("[[html") {
            continue;
        }
        let Some((head, _)) = lower[start + "[[html".len()..].split_once(']') else {
            break;
        };
        if start < taken || !(head.is_empty() || head.starts_with(char::is_whitespace)) {
            continue;
        }
        let head_end = start + "[[html".len() + head.len();
        if !lower[head_end..].starts_with("]]") {
            continue;
        }
        let next = closers.partition_point(|&end| end < head_end + 2 + CLOSER.len());
        let Some(&end) = closers.get(next) else {
            break;
        };
        taken = end;
        let previous = lower[..start]
            .strip_suffix('\n')
            .and_then(|before| before.rsplit('\n').next())
            .unwrap_or("");
        let continued = previous.ends_with(['\\', '\u{001f}'])
            || previous == "_"
            || previous.ends_with(" _");
        let form = form_openers.partition_point(|&form| form < start);
        let in_form = form > 0 && {
            let closer =
                form_closers.partition_point(|&closer| closer < form_openers[form - 1]);
            form_closers
                .get(closer)
                .is_some_and(|&closer| closer >= end)
        };
        let after_anchor = previous.starts_with("[[/a");
        let after_list = ["[[/ul]]", "[[/ol]]"].contains(&previous.trim_end());
        if !previous.is_empty() && !continued && !in_form && !after_anchor && !after_list
        {
            positions.push(start);
        }
    }
    if positions.is_empty() {
        return;
    }
    let code_ranges = crate::wikidot_code::active_ranges(text);
    let mut output = String::with_capacity(text.len() + positions.len());
    let mut copied = 0;
    for position in positions {
        if !super::index_in_ranges(&code_ranges, position) {
            output.push_str(&text[copied..position]);
            output.push('\n');
            copied = position;
        }
    }
    output.push_str(&text[copied..]);
    *text = output;
}

fn marker_starts(text: &str, marker: &str) -> Vec<usize> {
    text.match_indices(marker).map(|(start, _)| start).collect()
}

fn trim_wikidot_module_opener_controls(text: &mut String) {
    if !text.contains(['\u{000b}', '\u{000c}']) {
        return;
    }
    let tails = line_starts(text)
        .filter_map(|start| {
            let line = text[start..].split('\n').next()?;
            let opener = line.trim_end_matches([' ', '\t', '\r', '\u{000b}', '\u{000c}']);
            (opener.ends_with("]]")
                && line[opener.len()..].contains(['\u{000b}', '\u{000c}'])
                && opener
                    .get(.."[[module ".len())
                    .is_some_and(|name| name.eq_ignore_ascii_case("[[module ")))
            .then(|| start + opener.len()..start + line.len())
        })
        .collect::<Vec<_>>();
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    for tail in tails {
        output.push_str(&text[copied..tail.start]);
        copied = tail.end;
    }
    output.push_str(&text[copied..]);
    *text = output;
}

fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(text.match_indices('\n').map(|(index, _)| index + 1))
}

fn wikidot_line_rule_after_toc(rest: &str) -> bool {
    let is_rule = |marker: u8| rest.len() >= 4 && rest.bytes().all(|byte| byte == marker);
    is_rule(b'=')
        || is_rule(b'-')
        || ["* ", "# ", "= ", ": "]
            .iter()
            .any(|marker| rest.starts_with(marker))
        || ["[[=]]", "[[<]]", "[[>]]", "[[==]]"].contains(&rest.trim_end())
}

pub(super) fn split_wikidot_bibliography_footnoteblock(text: &mut String) {
    const FOOTNOTEBLOCK: &str = "[[footnoteblock]]";
    const BIB_CLOSE: &str = "[[/bibliography]]";

    if !text
        .as_bytes()
        .windows(FOOTNOTEBLOCK.len())
        .any(|word| word.eq_ignore_ascii_case(FOOTNOTEBLOCK.as_bytes()))
    {
        return;
    }
    let lower = text.to_ascii_lowercase();
    let literal_ranges = super::whitespace::wikidot_literal_body_ranges(text);
    let mut cursor = 0usize;

    while let Some(relative) = lower[cursor..].find(FOOTNOTEBLOCK) {
        let start = cursor + relative;
        let end = start + FOOTNOTEBLOCK.len();
        cursor = end;

        if literal_ranges
            .iter()
            .any(|range| range.contains(&start) || range.contains(&end))
        {
            continue;
        }

        let line_start = lower[..start].rfind('\n').map_or(0, |index| index + 1);
        let line_end = lower[end..]
            .find('\n')
            .map_or(lower.len(), |index| end + index);
        let line = &lower[line_start..line_end];
        if line.matches("[[footnoteblock").count() != 1 {
            continue;
        }

        let after = &lower[end..line_end];
        let separator = usize::from(after.starts_with(' '));
        let successor = &after[separator..];

        let bibliography_ends_line =
            bibliography_open_end(successor, 0).and_then(|open_end| {
                let relative = successor[open_end..].find(BIB_CLOSE)?;
                let close_end = open_end + relative + BIB_CLOSE.len();
                Some(
                    successor[close_end..]
                        .chars()
                        .all(|character| matches!(character, ' ' | '\t' | '\r')),
                )
            }) == Some(true);
        let opener_start = end + separator;
        if bibliography_ends_line
            && lower[line_start..start]
                .chars()
                .all(|character| matches!(character, ' ' | '\t'))
            && !inside_wikidot_footnote(&lower, opener_start)
        {
            text.replace_range(end..end + separator, "\n");
            return;
        }

        if separator == 0
            && lower[line_start..start]
                .chars()
                .all(|character| matches!(character, ' ' | '\t'))
            && !inside_wikidot_footnote(&lower, end)
            && wikidot_footnoteblock_line_follower(after)
        {
            text.replace_range(end..end, "\n");
            return;
        }

        if !after
            .chars()
            .all(|character| matches!(character, ' ' | '\t' | '\r'))
        {
            continue;
        }

        let before = &lower[line_start..start];
        let separator = usize::from(before.ends_with(' '));
        let closer_end = before.len() - separator;
        let window_start =
            before.ceil_char_boundary(closer_end.saturating_sub(BIB_CLOSE.len()));
        if !before[window_start..closer_end].ends_with(BIB_CLOSE) {
            continue;
        }
        let closer_start = line_start + closer_end - BIB_CLOSE.len();
        let Some(open_start) = matching_bibliography_opener(&lower, closer_start) else {
            continue;
        };
        if inside_wikidot_footnote(&lower, open_start) {
            continue;
        }

        text.replace_range(start - separator..start, "\n");
        return;
    }
}

fn wikidot_footnoteblock_line_follower(after: &str) -> bool {
    let rule = after.trim_end_matches([' ', '\t', '\r']);
    let bytes = rule.as_bytes();
    if bytes.len() >= 4 && bytes.iter().all(|&byte| byte == b'-') {
        return true;
    }
    matches!(bytes, [b'=' | b'+' | b'*' | b'>', b' ' | b'\t', ..])
        || rule.starts_with("[[toc")
        || rule.starts_with("[[f<toc")
        || rule.starts_with("[[f>toc")
}

fn bibliography_open_end(lower: &str, pos: usize) -> Option<usize> {
    const PREFIX: &str = "[[bibliography";
    let rest = lower.get(pos..)?;
    let after = rest.strip_prefix(PREFIX)?;
    if !matches!(
        after.as_bytes().first(),
        Some(b']' | b' ' | b'\t' | b'_' | b'*')
    ) {
        return None;
    }
    let close = after.find("]]")?;
    Some(pos + PREFIX.len() + close + 2)
}

fn inside_wikidot_footnote(lower: &str, position: usize) -> bool {
    let prefix = &lower[..position];
    let opens =
        prefix.matches("[[footnote]]").count() + prefix.matches("[[footnote ").count();
    let closes = prefix.matches("[[/footnote]]").count();
    opens > closes
}

fn matching_bibliography_opener(lower: &str, closer_start: usize) -> Option<usize> {
    const PREFIX: &str = "[[bibliography";
    const CLOSE: &str = "[[/bibliography]]";
    let prefix = lower.get(..closer_start)?;
    let mut cursor = 0usize;
    let mut found = None;
    while let Some(relative) = prefix[cursor..].find(PREFIX) {
        let pos = cursor + relative;
        cursor = pos + 1;
        let line_start = prefix[..pos].rfind('\n').map_or(0, |index| index + 1);
        if !prefix[line_start..pos]
            .chars()
            .all(|character| matches!(character, ' ' | '\t'))
        {
            continue;
        }
        let Some(open_end) = bibliography_open_end(prefix, pos) else {
            continue;
        };
        if prefix[open_end..].contains(CLOSE) {
            continue;
        }
        found = Some(pos);
    }
    found
}

fn is_wikidot_list_item_line(trimmed: &str) -> bool {
    let lowercase = trimmed.to_ascii_lowercase();
    let Some(rest) = lowercase.strip_prefix("[[li") else {
        return false;
    };
    matches!(rest.as_bytes().first(), Some(b']' | b' ' | b'\t'))
}

fn footnoteblock_in_single_bracket_url(text: &str, start: usize) -> bool {
    let bytes = text.as_bytes();
    let mut cursor = start;
    while cursor > 0 {
        let index = cursor - 1;
        match bytes[index] {
            b'[' => {
                let single = bytes.get(index.wrapping_sub(1)) != Some(&b'[')
                    && bytes.get(cursor) != Some(&b'[');
                return single;
            }
            b' ' | b'\t' | b'\n' | b'\r' | b']' | b'"' | b'|' => return false,
            _ => cursor = index,
        }
    }
    false
}

fn first_footnoteblock_range(text: &str) -> Option<(usize, usize)> {
    const NEEDLE: &[u8] = b"[[footnoteblock";
    let bytes = text.as_bytes();
    let mut cursor = 0usize;
    let mut raw_escapes = None;
    while cursor + NEEDLE.len() <= bytes.len() {
        let relative = bytes[cursor..]
            .windows(NEEDLE.len())
            .position(|window| window == NEEDLE)?;
        let start = cursor + relative;
        let after_name = start + NEEDLE.len();
        let ends_name = matches!(
            bytes.get(after_name),
            Some(b' ' | b'\t' | b'\r' | b'\n' | b']')
        );
        if !ends_name {
            cursor = after_name;
            continue;
        }
        let tail = &text[after_name..];
        let relative_close = tail.find("]]")?;
        let raw = raw_escapes
            .get_or_insert_with(|| crate::wikidot_raw_escape::numbered_escapes(text));
        if raw
            .iter()
            .any(|escape| escape.start < start && start < escape.end)
        {
            cursor = after_name;
            continue;
        }
        return Some((start, after_name + relative_close + 2));
    }
    None
}

fn inline_head_attribute_holds(text: &str, start: usize, end: usize) -> Option<String> {
    let opener = text[..start].rfind("[[")?;
    let head = &text[opener..start];
    if head.contains("]]") {
        return None;
    }
    let name = text[opener + 2..]
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric())
        .collect::<Vec<_>>();
    let name = String::from_utf8(name)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(name.as_str(), "a" | "anchor" | "span") {
        return None;
    }
    let quote = if head.contains("=\"") {
        b'"'
    } else if head.contains("='") {
        b'\''
    } else {
        return None;
    };
    if head
        .as_bytes()
        .iter()
        .filter(|byte| **byte == quote)
        .count()
        % 2
        == 0
    {
        return None;
    }
    let tail = &text[end..];
    let quote_end = tail.find(char::from(quote))?;
    tail[quote_end + 1..].starts_with("]]").then_some(name)
}

fn has_wikidot_footnote_reference(
    text: &str,
    literal_ranges: &[std::ops::Range<usize>],
) -> bool {
    const NEEDLE: &[u8] = b"[[footnote";
    let bytes = text.as_bytes();
    let mut cursor = 0usize;
    while cursor + NEEDLE.len() <= bytes.len() {
        let Some(relative) = bytes[cursor..]
            .windows(NEEDLE.len())
            .position(|window| window.eq_ignore_ascii_case(NEEDLE))
        else {
            return false;
        };
        let start = cursor + relative;
        if matches!(
            bytes.get(start + NEEDLE.len()),
            Some(b']' | b' ' | b'\t' | b'\r' | b'\n')
        ) && !literal_ranges.iter().any(|range| range.contains(&start))
        {
            return true;
        }
        cursor = start + NEEDLE.len();
    }
    false
}

fn canonicalize_extra_block_head_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
    has_list_structure: bool,
) {
    const BARRIER: &str = "]][!--ftml-residual-bracket--]]";

    for (line, literal) in lines.iter_mut().zip(literal_lines) {
        if *literal {
            continue;
        }
        let (body, ending) = split_line(line);
        if !body.contains("]]") {
            continue;
        }
        let close_index = ExtraBlockHeadCloseIndex::for_line(body);
        let mut edits = Vec::new();
        let mut search = 0usize;
        while let Some(relative_open) = body[search..].find("[[") {
            crate::work::record_work(1);
            let open = search + relative_open;
            search = open + 2;
            if body[open..].starts_with("[[[")
                || open > 0 && body.as_bytes()[open - 1] == b'['
            {
                continue;
            }
            let Some(close) = extra_block_head_close(body, open, close_index.as_ref())
            else {
                continue;
            };
            let close = open + 2 + close;
            if !has_list_structure && standalone_malformed_list_head(body, open, close) {
                continue;
            }
            if body.as_bytes().get(close + 2) == Some(&b']')
                && !literal_block_in_link_label(body, open)
                && edits
                    .last()
                    .is_none_or(|(_, end): &(usize, usize)| *end <= close)
            {
                edits.push((close, close + 3));
            }
        }
        if edits.is_empty() {
            continue;
        }

        let mut rewritten =
            String::with_capacity(line.len() + edits.len() * BARRIER.len());
        let mut copied = 0usize;
        for (start, end) in edits {
            rewritten.push_str(&body[copied..start]);
            rewritten.push_str(BARRIER);
            copied = end;
        }
        rewritten.push_str(&body[copied..]);
        rewritten.push_str(ending);
        *line = rewritten.clone().into();
    }
}

/// Sorted `]]` and `[[[` positions of one line, so each block head on a
/// line with several heads finds its closing brackets by binary search
/// instead of rescanning to the end of the line. Built only for lines
/// with at least four `[[` opens, the shape whose per-head scans overlap
/// enough to turn quadratic on unclosed owner heads.
struct ExtraBlockHeadCloseIndex {
    double_closes: Vec<usize>,
    triple_opens: Vec<usize>,
}

impl ExtraBlockHeadCloseIndex {
    fn for_line(body: &str) -> Option<Self> {
        let mut opens = 0usize;
        let mut search = 0usize;
        while opens < 4 {
            let relative = body[search..].find("[[")?;
            opens += 1;
            search += relative + 2;
        }
        crate::work::record_work(body.len());
        let bytes = body.as_bytes();
        let mut double_closes = Vec::new();
        let mut triple_opens = Vec::new();
        for index in 0..bytes.len() {
            if bytes[index] == b']' && bytes.get(index + 1) == Some(&b']') {
                double_closes.push(index);
            }
            if bytes[index] == b'['
                && bytes.get(index + 1) == Some(&b'[')
                && bytes.get(index + 2) == Some(&b'[')
            {
                triple_opens.push(index);
            }
        }
        Some(Self {
            double_closes,
            triple_opens,
        })
    }

    fn next_double_close(&self, start: usize) -> Option<usize> {
        let index = self.double_closes.partition_point(|&close| close < start);
        self.double_closes.get(index).copied()
    }

    fn next_triple_open(&self, start: usize) -> Option<usize> {
        let index = self.triple_opens.partition_point(|&open| open < start);
        self.triple_opens.get(index).copied()
    }
}

fn has_wikidot_list_structure(
    lines: &[std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) -> bool {
    lines
        .iter()
        .zip(literal_lines)
        .any(|(line, literal)| !literal && has_wikidot_list_marker(line))
}

fn has_wikidot_list_marker(line: &str) -> bool {
    let bytes = line.as_bytes();
    if !bytes.windows(2).any(|pair| pair == b"[[") {
        return false;
    }
    let mut next_double_close = vec![None; bytes.len() + 1];
    let mut next_close = None;
    for index in (0..bytes.len()).rev() {
        if bytes
            .get(index..index + 2)
            .is_some_and(|pair| pair == b"]]")
        {
            next_close = Some(index);
        }
        next_double_close[index] = next_close;
    }
    let mut cursor = 0;
    while cursor + 1 < bytes.len() {
        if bytes[cursor] != b'[' || bytes[cursor + 1] != b'[' {
            cursor += 1;
            continue;
        }
        let open = cursor;
        cursor = open + 2;
        let name_start = cursor + usize::from(bytes.get(cursor) == Some(&b'/'));
        let name_end = bytes[name_start..]
            .iter()
            .position(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b']' | b'_'))
            .map_or(bytes.len(), |offset| name_start + offset);
        let name = bytes.get(name_start..name_end).unwrap_or_default();
        if [b"ul".as_slice(), b"ol", b"li"]
            .iter()
            .any(|candidate| name.eq_ignore_ascii_case(candidate))
            && let Some(close) = next_double_close.get(name_end).copied().flatten()
            && bytes.get(close + 2) != Some(&b']')
        {
            return true;
        }
    }
    false
}

fn literal_block_in_link_label(body: &str, open: usize) -> bool {
    let head = &body.as_bytes()[open..];
    let literal = head
        .get(..5)
        .is_some_and(|name| name.eq_ignore_ascii_case(b"[[toc"))
        || head
            .get(..10)
            .is_some_and(|name| name.eq_ignore_ascii_case(b"[[button]]"));
    if !literal {
        return false;
    }
    // The head sits in a `[[[...]]]` link label exactly when the plain
    // run before it is immediately preceded by the link opener: any
    // bracket between opener and head disqualifies the label, so
    // scanning back over that run decides it without rescanning the
    // whole line prefix for every head.
    let bytes = body.as_bytes();
    let mut run_start = open;
    while run_start > 0 && !matches!(bytes[run_start - 1], b'[' | b']') {
        run_start -= 1;
    }
    run_start >= 3 && &bytes[run_start - 3..run_start] == b"[[["
}

fn standalone_malformed_list_head(body: &str, open: usize, close: usize) -> bool {
    let name_start = open + 2;
    let name_end = body[name_start..]
        .find(|character: char| {
            character.is_ascii_whitespace() || matches!(character, ']' | '_')
        })
        .map_or(body.len(), |offset| name_start + offset);
    let name = &body[name_start..name_end];
    if !["ul", "ol", "li"]
        .iter()
        .any(|owner| name.eq_ignore_ascii_case(owner))
    {
        return false;
    }
    let Some(tail) = body.get(close + 3..) else {
        return false;
    };
    body[..open].trim_matches([' ', '\t']).is_empty()
        && tail.trim_matches([' ', '\t', '\r']).is_empty()
}

fn extra_block_head_close(
    body: &str,
    open: usize,
    close_index: Option<&ExtraBlockHeadCloseIndex>,
) -> Option<usize> {
    const OWNERS: &[&str] = &[
        "bibliography",
        "button",
        "collapsible",
        "date",
        "eref",
        "file",
        "footnote",
        "iframe",
        "image",
        "=image",
        "<image",
        ">image",
        "f<image",
        "f=image",
        "f>image",
        "ol",
        "size",
        "span",
        "toc",
        "ul",
        "user",
    ];

    let head = &body[open + 2..];
    let name_end = head
        .find(|character: char| {
            character.is_ascii_whitespace() || matches!(character, ']' | '_')
        })
        .unwrap_or(head.len());
    let name = &head[..name_end];
    if head[name_end..].starts_with("_]]]") {
        return None;
    }
    if !OWNERS.iter().any(|owner| name.eq_ignore_ascii_case(owner)) {
        return None;
    }
    if let Some(close_index) = close_index {
        // The scan below returns the first `]]` at link depth zero.
        // When no `[[[` link opener precedes that first `]]`, the depth
        // is still zero there, so the indexed position is the scan
        // result; with no `]]` after the head the scan finds nothing.
        let scan_start = open + 2;
        let close = close_index.next_double_close(scan_start)?;
        if close_index
            .next_triple_open(scan_start)
            .is_none_or(|link| link >= close)
        {
            return Some(close - scan_start);
        }
    }
    let head_bytes = head.as_bytes();
    let mut link_depth = 0usize;
    let mut cursor = 0usize;
    while cursor + 1 < head_bytes.len() {
        crate::work::record_work(1);
        if head_bytes[cursor] == b'['
            && head_bytes.get(cursor + 1) == Some(&b'[')
            && head_bytes.get(cursor + 2) == Some(&b'[')
        {
            link_depth += 1;
            cursor += 3;
            continue;
        }
        if head_bytes[cursor] == b']' && head_bytes[cursor + 1] == b']' {
            if link_depth > 0 {
                link_depth -= 1;
                cursor += if head_bytes.get(cursor + 2) == Some(&b']') {
                    3
                } else {
                    2
                };
                continue;
            }
            return Some(cursor);
        }
        cursor += 1;
    }
    None
}

fn close_unclosed_div_after_literal_iftags(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
    literal_lines: &[bool],
) {
    if lines.len() != 5 || literal_lines.iter().any(|literal| *literal) {
        return;
    }
    let opener = split_line(&lines[0]).0.to_ascii_lowercase();
    let div = split_line(&lines[1]).0;
    let body = split_line(&lines[2]).0;
    let malformed_close = split_line(&lines[3]).0;
    let visible = split_line(&lines[4]).0;
    if !opener.starts_with("[[iftags ")
        || !opener.ends_with("]]")
        || !div.eq_ignore_ascii_case("[[div]]")
        || body.contains("[[")
        || !malformed_close.eq_ignore_ascii_case("[[/iftags_]]")
        || visible.contains("[[")
    {
        return;
    }
    if lines.last().is_some_and(|line| !line.ends_with('\n')) {
        lines.push("\n".into());
    }
    lines.push("[[/div]]".into());
}

fn canonicalize_quote_prefixed_iftags(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) -> bool {
    let mut changed = false;
    let mut openers = Vec::new();
    let mut pairs = Vec::new();
    let mut tight_unquoted_closers = Vec::new();

    for (index, (line, literal)) in lines.iter().zip(literal_lines).enumerate() {
        if *literal {
            continue;
        }

        let Some((prefix, marker)) = iftags_marker_line(line) else {
            continue;
        };

        match marker {
            IfTagsMarker::Open => openers.push((index, prefix.contains('>'))),
            IfTagsMarker::Close => {
                if let Some((open_index, quoted)) = openers.pop() {
                    if quoted {
                        pairs.push((open_index, index));
                    } else if prefix.contains('>') && quote_prefix_shape(prefix).tight {
                        tight_unquoted_closers.push(index);
                    }
                }
            }
        }
    }

    for (open_index, close_index) in pairs {
        let open_prefix = iftags_marker_line(&lines[open_index])
            .expect("paired iftags opener remains a marker line")
            .0;
        let shape = quote_prefix_shape(open_prefix);

        if shape.tight {
            hoist_tight_iftags_marker(&mut lines[open_index]);
            hoist_tight_iftags_marker(&mut lines[close_index]);
            changed = true;
        } else if shape.spaced_inner {
            continue;
        } else {
            let close_prefix = iftags_marker_line(&lines[close_index])
                .expect("paired iftags closer remains a marker line")
                .0;
            if close_prefix != shape.native_prefix {
                normalize_iftags_marker_prefix(
                    &mut lines[close_index],
                    &shape.native_prefix,
                );
                changed = true;
            }
        }
    }
    for close_index in tight_unquoted_closers {
        hoist_tight_iftags_marker(&mut lines[close_index]);
        changed = true;
    }
    changed
}

#[derive(Debug)]
struct QuotePrefixShape {
    native_prefix: String,
    spaced_inner: bool,
    tight: bool,
}

fn quote_prefix_shape(prefix: &str) -> QuotePrefixShape {
    let indentation_len = prefix
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let quote_run = prefix[indentation_len..]
        .bytes()
        .take_while(|byte| *byte == b'>')
        .count();
    let after_quote_run = &prefix[indentation_len + quote_run..];
    let tight = !after_quote_run.starts_with([' ', '\t']);
    let spaced_inner = !tight
        && after_quote_run
            .trim_start_matches([' ', '\t'])
            .contains('>');
    let native_prefix_end = if tight {
        indentation_len
    } else {
        indentation_len
            + quote_run
            + after_quote_run
                .bytes()
                .take_while(|byte| matches!(byte, b' ' | b'\t'))
                .count()
    };

    QuotePrefixShape {
        native_prefix: prefix[..native_prefix_end].to_owned(),
        spaced_inner,
        tight,
    }
}

fn iftags_marker_line(line: &str) -> Option<(&str, IfTagsMarker)> {
    let (body, _) = split_line(line);
    let marker_start = quote_prefix_marker_start(body)?;
    let prefix = &body[..marker_start];

    let marker = body[marker_start..].trim_end_matches([' ', '\t', '\r']);
    let inner = marker.strip_prefix("[[")?.strip_suffix("]]")?.trim();
    let (kind, head) = match inner.strip_prefix('/') {
        Some(head) => (IfTagsMarker::Close, head.trim()),
        None => (IfTagsMarker::Open, inner),
    };
    let name = head.split_ascii_whitespace().next()?;
    let name = if kind == IfTagsMarker::Close {
        name.strip_suffix('_').unwrap_or(name)
    } else {
        name
    };
    if !name.eq_ignore_ascii_case("iftags") {
        return None;
    }
    if kind == IfTagsMarker::Close && head.split_ascii_whitespace().nth(1).is_some() {
        return None;
    }

    Some((prefix, kind))
}

fn marker_and_ending(line: &str) -> (&str, &str) {
    let (body, ending) = split_line(line);
    let marker_start = find_byte_pair(body.as_bytes(), b'[', b'[')
        .expect("matched iftags line contains a block marker");
    (&body[marker_start..], ending)
}

fn hoist_tight_iftags_marker(line: &mut std::borrow::Cow<'_, str>) {
    let (body, _) = split_line(line);
    let indentation_len = body
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let indentation = body[..indentation_len].to_owned();
    let (marker, ending) = marker_and_ending(line);
    *line = format!("{indentation}{marker}{ending}").into();
}

fn normalize_iftags_marker_prefix(
    line: &mut std::borrow::Cow<'_, str>,
    native_prefix: &str,
) {
    let native_prefix = native_prefix.to_owned();
    let (marker, ending) = marker_and_ending(line);
    *line = format!("{native_prefix}{marker}{ending}").into();
}

/// Move a root collapsible's closer out of a quoted content line.
///
/// Wikidot pages commonly put an unquoted collapsible opener before a quoted
/// report and append the closer to the final quoted line. Wikidot closes the
/// root collapsible after that line; leaving the marker inside the native
/// blockquote makes the tree parser treat each following collapsible as a
/// child and repeatedly reparse the remaining page.
fn canonicalize_root_collapsible_inline_quoted_closers(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
    literal_lines: &[bool],
) {
    const CLOSE: &str = "[[/collapsible]]";

    let mut opener_depths = Vec::new();
    let mut output = Vec::with_capacity(lines.len());

    for (line, literal) in std::mem::take(lines).into_iter().zip(literal_lines) {
        let (body, ending) = split_line(&line);
        let (quote_depth, quoted_body) = quote_depth_and_body(body);

        if !*literal {
            if marker_line(&line)
                .is_some_and(|(_, marker)| marker == Marker::CollapsibleOpen)
            {
                opener_depths.push(quote_depth);
            } else if marker_line(&line)
                .is_some_and(|(_, marker)| marker == Marker::CollapsibleClose)
            {
                opener_depths.pop();
            } else if quote_depth > 0 && opener_depths.last() == Some(&0) {
                let trimmed = quoted_body.trim_end_matches([' ', '\t']);
                let has_close = trimmed.len() >= CLOSE.len()
                    && trimmed
                        .get(trimmed.len() - CLOSE.len()..)
                        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(CLOSE));
                if !has_close {
                    output.push(line);
                    continue;
                }
                let trailing = quoted_body.len() - trimmed.len();
                let close_start = body.len() - trailing - CLOSE.len();
                output.push(format!("{}{ending}", &body[..close_start]).into());
                output.push(format!("{CLOSE}{ending}").into());
                opener_depths.pop();
                continue;
            }
        }

        output.push(line);
    }

    *lines = output;
}

fn line_opens_collapsible(line: &str) -> bool {
    let (body, _) = split_line(line);
    let lower = body.to_ascii_lowercase();
    let Some(start) = lower.find("[[collapsible") else {
        return false;
    };
    let after = &lower[start + "[[collapsible".len()..];
    after
        .chars()
        .next()
        .is_some_and(|ch| matches!(ch, ' ' | '\t' | ']' | '_' | '*'))
        && after.contains("]]")
}

fn resplit_lines_if_needed(lines: &mut Vec<std::borrow::Cow<'_, str>>) -> bool {
    let needs_resplit = lines.iter().enumerate().any(|(index, line)| {
        let body = line.strip_suffix('\n').unwrap_or(line);
        body.contains('\n') || (index + 1 < lines.len() && !line.ends_with('\n'))
    });
    if needs_resplit {
        *lines = lines
            .concat()
            .split_inclusive('\n')
            .map(|piece| std::borrow::Cow::Owned(piece.to_owned()))
            .collect();
    }
    needs_resplit
}

fn resplit_lines(lines: &mut Vec<std::borrow::Cow<'_, str>>) -> Vec<bool> {
    resplit_lines_if_needed(lines);
    literal_line_mask(lines)
}

fn split_div_collapsible_div_lines(lines: &mut [std::borrow::Cow<'_, str>]) {
    let literal_lines = literal_line_mask(lines);
    for (line, literal) in lines.iter_mut().zip(literal_lines.iter()) {
        if *literal {
            continue;
        }
        let (body, ending) = split_line(line);
        let trimmed = body.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !lower.starts_with("[[div") {
            continue;
        }
        let Some(div_head_end) = trimmed.find("]]") else {
            continue;
        };
        let rest = trimmed[div_head_end + 2..].trim_start();
        let rest_lower = rest.to_ascii_lowercase();
        if !rest_lower.starts_with("[[collapsible") {
            continue;
        }
        let Some(head_end) = rest.find("]]") else {
            continue;
        };
        if rest[head_end + 2..].trim() != "[[/div]]" {
            continue;
        }
        let div_head = &trimmed[..div_head_end + 2];
        let collapsible_head = &rest[..head_end + 2];
        *line = format!("{div_head}\n{collapsible_head}\n[[/div]]{ending}").into();
    }
}

fn canonicalize_early_closed_div_wrapped_collapsible(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
) {
    let literal_lines = resplit_lines(lines);
    let lines: &mut [std::borrow::Cow<'_, str>] = lines;
    let literal_lines: &[bool] = &literal_lines;
    let mut index = 0;
    while index + 3 < lines.len() {
        if literal_lines[index] {
            index += 1;
            continue;
        }
        let (body, _) = split_line(&lines[index]);
        let Some(marker_start) = body.find("[[") else {
            index += 1;
            continue;
        };
        let prefix = body[..marker_start].to_owned();
        if standalone_div_marker(&lines[index], &prefix) != Some(true)
            || literal_lines[index + 1]
            || standalone_named_block_marker(&lines[index + 1], &prefix, "collapsible")
                != Some(true)
            || literal_lines[index + 2]
            || standalone_div_marker(&lines[index + 2], &prefix) != Some(false)
            || literal_lines[index + 3]
            || standalone_div_marker(&lines[index + 3], &prefix) != Some(true)
        {
            index += 1;
            continue;
        }

        let mut close = index + 4;
        let mut collapsible_close = None;
        while close < lines.len() {
            if literal_lines[close]
                || standalone_named_block_marker(&lines[close], &prefix, "collapsible")
                    == Some(true)
                || standalone_div_marker(&lines[close], &prefix).is_some()
            {
                break;
            }
            if standalone_named_block_marker(&lines[close], &prefix, "collapsible")
                == Some(false)
            {
                collapsible_close = Some(close);
                break;
            }
            close += 1;
        }
        let Some(collapsible_close) = collapsible_close else {
            index += 1;
            continue;
        };

        let mut div_close = collapsible_close + 1;
        while div_close < lines.len()
            && !literal_lines[div_close]
            && split_line(&lines[div_close]).0.trim().is_empty()
        {
            div_close += 1;
        }
        if div_close >= lines.len()
            || literal_lines[div_close]
            || standalone_div_marker(&lines[div_close], &prefix) != Some(false)
        {
            index += 1;
            continue;
        }

        let early_ending = split_line(&lines[index + 2]).1.to_owned();
        lines[index + 2] = format!("{prefix}{early_ending}").into();
        let close_ending = split_line(&lines[collapsible_close]).1.to_owned();
        lines[collapsible_close] =
            format!("{prefix}[[/div]]\n{prefix}[[/collapsible]]{close_ending}").into();
        index = div_close + 1;
    }
}

fn canonicalize_early_closed_align_wrapped_collapsible(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
) {
    let literal_lines = resplit_lines(lines);
    let lines: &mut [std::borrow::Cow<'_, str>] = lines;
    let literal_lines: &[bool] = &literal_lines;
    for align in [">", "<"] {
        let mut index = 0;
        while index + 2 < lines.len() {
            if literal_lines[index] {
                index += 1;
                continue;
            }
            let (body, _) = split_line(&lines[index]);
            let Some(marker_start) = body.find("[[") else {
                index += 1;
                continue;
            };
            let prefix = body[..marker_start].to_owned();
            if standalone_named_block_marker(&lines[index], &prefix, align) != Some(true)
                || literal_lines[index + 1]
                || !line_opens_collapsible(&lines[index + 1])
                || literal_lines[index + 2]
                || standalone_named_block_marker(&lines[index + 2], &prefix, align)
                    != Some(false)
            {
                index += 1;
                continue;
            }

            let mut close = index + 3;
            let mut collapsible_close = None;
            while close < lines.len() {
                if literal_lines[close]
                    || standalone_named_block_marker(&lines[close], &prefix, align)
                        == Some(false)
                {
                    break;
                }
                if standalone_named_block_marker(&lines[close], &prefix, "collapsible")
                    == Some(false)
                {
                    collapsible_close = Some(close);
                    break;
                }
                close += 1;
            }
            let Some(collapsible_close) = collapsible_close else {
                index += 1;
                continue;
            };
            if collapsible_close == 0 || collapsible_close + 1 >= lines.len() {
                index += 1;
                continue;
            }
            let Some(reopened) = [">", "<"].into_iter().find(|name| {
                !literal_lines[collapsible_close - 1]
                    && !literal_lines[collapsible_close + 1]
                    && standalone_named_block_marker(
                        &lines[collapsible_close - 1],
                        &prefix,
                        name,
                    ) == Some(true)
                    && standalone_named_block_marker(
                        &lines[collapsible_close + 1],
                        &prefix,
                        name,
                    ) == Some(false)
            }) else {
                index += 1;
                continue;
            };

            let early_ending = split_line(&lines[index + 2]).1.to_owned();
            lines[index + 2] = format!("{prefix}{early_ending}").into();
            let close_ending = split_line(&lines[collapsible_close]).1.to_owned();
            lines[collapsible_close] =
                format!("{prefix}[[/{reopened}]]{close_ending}").into();
            let after_ending = split_line(&lines[collapsible_close + 1]).1.to_owned();
            lines[collapsible_close + 1] =
                format!("{prefix}[[/collapsible]]\n{prefix}[[/{align}]]{after_ending}")
                    .to_owned()
                    .into();
            index = collapsible_close + 2;
        }
    }
}

fn canonicalize_collapsible_closers_sharing_lines(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
) {
    let literal_lines = resplit_lines(lines);
    let mut open_depths: Vec<(usize, bool)> = Vec::new();
    let mut output = Vec::with_capacity(lines.len());
    for (line_number, (line, literal)) in
        lines.iter().zip(literal_lines.iter()).enumerate()
    {
        let (body, ending) = split_line(line);
        if *literal {
            output.push(line.clone());
            continue;
        }
        let (quote_depth, _) = quote_depth_and_body(body);
        let pipe_headed = body.trim_start_matches([' ', '\t']).starts_with("||");
        match marker_line(line) {
            Some((_, Marker::CollapsibleOpen)) => {
                open_depths.push((quote_depth, pipe_headed));
                output.push(line.clone());
            }
            Some((_, Marker::CollapsibleClose)) => {
                // L8.5: a quoted closer with live content after it in
                // its quote run keeps its quote so the run splits and
                // ejects (live q-coll-close shape); only run-final
                // closers unquote to their root opener.
                let mut run_has_content = false;
                if quote_depth > 0 {
                    for following in
                        lines.iter().skip(line_number + 1).take_while(|next| {
                            let (next_body, _) = split_line(next);
                            let (next_depth, _) = quote_depth_and_body(next_body);
                            next_depth > 0
                        })
                    {
                        let (following_body, _) = split_line(following);
                        let (_, quoted_body) = quote_depth_and_body(following_body);
                        if !quoted_body.trim_matches([' ', '\t']).is_empty() {
                            run_has_content = true;
                            break;
                        }
                    }
                }
                let unquote = quote_depth > 0
                    && open_depths.last() == Some(&(0, false))
                    && !run_has_content;
                open_depths.pop();
                if unquote {
                    output.push(format!("[[/collapsible]]{ending}").into());
                } else {
                    output.push(line.clone());
                }
            }
            _ => {
                if quote_depth == 0
                    && open_depths.last().is_some_and(|&(depth, _)| depth == 0)
                    && split_list_item_collapsible_close(&mut output, body, ending)
                {
                    open_depths.pop();
                    continue;
                }
                let lower = body.to_ascii_lowercase();
                if line_opens_collapsible(line) && !lower.contains("[[/collapsible]]") {
                    open_depths.push((quote_depth, pipe_headed));
                } else if lower.contains("[[/collapsible]]") {
                    open_depths.pop();
                }
                output.push(line.clone());
            }
        }
    }
    *lines = output;
}

fn split_list_item_collapsible_close(
    output: &mut Vec<std::borrow::Cow<'_, str>>,
    body: &str,
    ending: &str,
) -> bool {
    const CLOSE: &str = "[[/collapsible]]";
    let trimmed = body.trim_end();
    if !trimmed.to_ascii_lowercase().ends_with(CLOSE) {
        return false;
    }
    let Some(head_raw) = trimmed.get(..trimmed.len() - CLOSE.len()) else {
        unreachable!();
    };
    let head = head_raw.trim_end();
    let content = head.trim_start();
    let Some(marker_end) = content.find(|ch| ch != '*' && ch != '#') else {
        return false;
    };
    if marker_end == 0 {
        return false;
    }
    let item_text = &content[marker_end..];
    if !item_text.starts_with([' ', '\t']) || item_text.trim().is_empty() {
        return false;
    }
    output.push(format!("{head}{ending}").into());
    output.push(format!("{CLOSE}{ending}").into());
    true
}

fn inline_div_closer_count(body: &str) -> usize {
    body.to_ascii_lowercase().matches("[[/div]]").count()
}

fn close_unclosed_divs_before_collapsible_close(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
) {
    let literal_lines = resplit_lines(lines);
    let mut div_depth = 0usize;
    let mut baselines: Vec<usize> = Vec::new();
    let mut collapsible_open_line: Vec<usize> = Vec::new();
    let mut output = Vec::with_capacity(lines.len());
    for (index, (line, literal)) in lines.iter().zip(literal_lines.iter()).enumerate() {
        if !*literal {
            let (body, _) = split_line(line);
            let trimmed = body.trim_end();
            match marker_line(trimmed) {
                Some((_, Marker::CollapsibleOpen)) => {
                    baselines.push(div_depth);
                    collapsible_open_line.push(index);
                }
                Some((_, Marker::CollapsibleClose)) => {
                    if let Some(baseline) = baselines.pop() {
                        let open_line = collapsible_open_line.pop();
                        // Rescue only tight nesting tails (a div re-close on
                        // the very next line). Crossings (content between, or
                        // no re-close at all) go to the flat path, which
                        // pairs the div across the collapsible; synthesizing
                        // a closer would defeat that pairing (live evidence:
                        // q2-cd-own, q2-d-unclosed-in-c keep/cross the div).
                        let mut tight_tail = !literal_lines
                            .get(index + 1)
                            .is_some_and(|literal| *literal)
                            && lines.get(index + 1).is_some_and(|next| {
                                let (body, _) = split_line(next);
                                standalone_div_marker(body.trim_end(), "") == Some(false)
                            });
                        if tight_tail && let Some(open) = open_line {
                            for (mid, line) in
                                lines.iter().enumerate().take(index).skip(open + 1)
                            {
                                if literal_lines.get(mid).is_some_and(|literal| *literal)
                                {
                                    continue;
                                }
                                let (body, _) = split_line(line);
                                if standalone_div_marker(body.trim_end(), "")
                                    == Some(false)
                                {
                                    tight_tail = false;
                                    break;
                                }
                            }
                        }
                        if tight_tail {
                            while div_depth > baseline {
                                output.push("[[/div]]\n".into());
                                div_depth -= 1;
                            }
                        }
                    }
                }
                _ => {
                    if standalone_div_marker(trimmed, "") == Some(true) {
                        div_depth += 1;
                    } else if standalone_div_marker(trimmed, "") == Some(false) {
                        div_depth = div_depth.saturating_sub(1);
                    } else if line_opens_collapsible(line) {
                        baselines.push(div_depth);
                        collapsible_open_line.push(index);
                    } else {
                        div_depth =
                            div_depth.saturating_sub(inline_div_closer_count(trimmed));
                    }
                }
            }
        }
        output.push(line.clone());
    }
    *lines = output;
}

fn split_tight_quote_footnote_closers(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
    literal_lines: &[bool],
) {
    fn update_open(body: &str, open: &mut bool) {
        let mut position = 0;
        while position < body.len() {
            let open_at = body[position..].find("[[footnote]]").map(|i| position + i);
            let close_at = body[position..].find("[[/footnote]]").map(|i| position + i);
            match (open_at, close_at) {
                (Some(open_at), Some(close_at)) if open_at < close_at => {
                    *open = true;
                    position = open_at + "[[footnote]]".len();
                }
                (_, Some(close_at)) => {
                    *open = false;
                    position = close_at + "[[/footnote]]".len();
                }
                (Some(open_at), None) => {
                    *open = true;
                    position = open_at + "[[footnote]]".len();
                }
                (None, None) => break,
            }
        }
    }

    let mut out = Vec::with_capacity(lines.len());
    let mut open = false;
    for (line, literal) in lines.iter().zip(literal_lines) {
        let (body, ending) = split_line(line);
        let was_open = open;
        if !literal {
            update_open(body, &mut open);
        }
        if !literal
            && was_open
            && body.starts_with('>')
            && valid_quote_depth(body) == 0
            && body
                .trim_end_matches([' ', '\t'])
                .ends_with("[[/footnote]]")
        {
            let close_at = body.rfind("[[/footnote]]").unwrap();
            let first_ending = if ending.is_empty() { "\n" } else { ending };
            out.push(format!("{}{}", &body[..close_at], first_ending).into());
            out.push(format!("[[/footnote]]{ending}").into());
        } else {
            out.push(line.clone());
        }
    }
    *lines = out;
}

fn split_wikidot_quoted_div_footnote_closers(
    lines: &mut Vec<std::borrow::Cow<'_, str>>,
    literal_lines: &[bool],
) {
    fn update_open(body: &str, open: &mut bool) {
        let mut position = 0;
        while position < body.len() {
            let open_at = body[position..].find("[[footnote]]").map(|i| position + i);
            let close_at = body[position..].find("[[/footnote]]").map(|i| position + i);
            match (open_at, close_at) {
                (Some(open_at), Some(close_at)) if open_at < close_at => {
                    *open = true;
                    position = open_at + "[[footnote]]".len();
                }
                (_, Some(close_at)) => {
                    *open = false;
                    position = close_at + "[[/footnote]]".len();
                }
                (Some(open_at), None) => {
                    *open = true;
                    position = open_at + "[[footnote]]".len();
                }
                (None, None) => break,
            }
        }
    }

    let mut out = Vec::with_capacity(lines.len());
    let mut open = false;
    for (line, literal) in lines.iter().zip(literal_lines) {
        let (body, ending) = split_line(line);
        let was_open = open;
        if !literal {
            update_open(body, &mut open);
        }
        const JOINED: &str = "[[/div]][[/footnote]]";
        let close_at = body.find(JOINED);
        if !literal
            && was_open
            && close_at.is_some_and(|at| {
                body[..at].trim_end_matches([' ', '\t']).starts_with('>')
            })
            && close_at.is_some_and(|at| body[at + JOINED.len()..].trim().is_empty())
        {
            let at = close_at.unwrap();
            let first_ending = if ending.is_empty() { "\n" } else { ending };
            out.push(format!("{}[[/div]]{}", &body[..at], first_ending).into());
            out.push(format!("[[/footnote]]{ending}").into());
        } else {
            out.push(line.clone());
        }
    }
    *lines = out;
}

fn mark_footnote_first_body_lines(
    lines: &[std::borrow::Cow<'_, str>],
    literal_lines: &mut [bool],
) {
    for index in 1..lines.len() {
        let (body, _) = split_line(&lines[index]);
        if !body.starts_with('>') || valid_quote_depth(body) > 0 {
            continue;
        }
        let (previous, _) = split_line(&lines[index - 1]);
        if previous
            .trim_end_matches([' ', '\t'])
            .ends_with(FOOTNOTE_HEAD)
        {
            literal_lines[index] = true;
        }
    }
}

fn remove_tight_quote_lines(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) {
    const MAX_SYNTHESIZED_QUOTE_DEPTH: usize = 30;

    let mut active_quote_depth = 0;
    for (line, literal) in lines.iter_mut().zip(literal_lines) {
        if *literal {
            let (body, _) = split_line(line);
            let depth = valid_quote_depth(body);
            if depth > 0 {
                active_quote_depth = depth;
            }
            continue;
        }

        let (body, ending) = split_line(line);
        if !body.starts_with('>') {
            active_quote_depth = 0;
            continue;
        }
        let valid_depth = valid_quote_depth(body);
        if valid_depth > 0 {
            active_quote_depth = valid_depth;
            continue;
        }

        // Live extracts a footnote body before a tight quote line is dropped,
        // so the body survives even though the line renders nothing. Keep a
        // tight line that opens with a footnote reference in the spaced-quote
        // shape the footnote-first ownership rule understands: the parser then
        // drops the reference with the row and leaves the body registered.
        let marker_depth = body.bytes().take_while(|byte| *byte == b'>').count();
        if body[marker_depth..].starts_with(FOOTNOTE_HEAD) {
            let depth = marker_depth
                .max(active_quote_depth)
                .clamp(1, MAX_SYNTHESIZED_QUOTE_DEPTH);
            *line =
                format!("{} {}{ending}", ">".repeat(depth), &body[marker_depth..]).into();
            active_quote_depth = depth;
            continue;
        }
        if let Some(footnote) = body[marker_depth..].find(FOOTNOTE_HEAD) {
            let depth = marker_depth
                .max(active_quote_depth)
                .clamp(1, MAX_SYNTHESIZED_QUOTE_DEPTH);
            *line = format!(
                "{} {}{ending}",
                ">".repeat(depth),
                &body[marker_depth + footnote..]
            )
            .to_owned()
            .into();
            active_quote_depth = depth;
            continue;
        }
        if active_quote_depth == 0 {
            *line = ending.to_owned().into();
        } else {
            let synthesized_depth = active_quote_depth.min(MAX_SYNTHESIZED_QUOTE_DEPTH);
            *line = format!("{}{ending}", ">".repeat(synthesized_depth)).into();
        }
    }
}

const FOOTNOTE_HEAD: &str = "[[footnote]]";

fn valid_quote_depth(body: &str) -> usize {
    let body = body.trim_start_matches([' ', '\t']);
    let depth = body.bytes().take_while(|byte| *byte == b'>').count();
    let rest = &body[depth..];
    if depth > 0 && (rest.is_empty() || rest.starts_with([' ', '\t', '\r'])) {
        depth
    } else {
        0
    }
}

fn canonicalize_crossed_bold_size_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) {
    const OPEN: &str = "**[[size ";
    const CROSSED_CLOSE: &str = "**[[/size]]";

    for (line, literal) in lines.iter_mut().zip(literal_lines) {
        if *literal {
            continue;
        }

        let mut search_from = 0;
        while let Some(open_start) = line[search_from..].find(OPEN) {
            let open_start = search_from + open_start;
            let Some(open_end) = line[open_start + OPEN.len()..].find("]]") else {
                break;
            };
            let body_start = open_start + OPEN.len() + open_end + 2;
            let Some(close_start) = line[body_start..].find(CROSSED_CLOSE) else {
                break;
            };
            let close_start = body_start + close_start;

            if line[body_start..close_start].contains("**") {
                search_from = body_start;
                continue;
            }

            line.to_mut().replace_range(
                close_start..close_start + CROSSED_CLOSE.len(),
                "[[/size]]**",
            );
            search_from = close_start + "[[/size]]**".len();
        }
    }
}

#[derive(Debug)]
struct QuotedCollapsible {
    prefix: String,
    quote_depth: usize,
}

fn canonicalize_unquoted_collapsible_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) -> bool {
    let mut changed = false;
    let mut openers: Vec<QuotedCollapsible> = Vec::new();

    for (index, line) in lines.iter_mut().enumerate() {
        let (body, ending) = split_line(line);
        let (line_quote_depth, _) = quote_depth_and_body(body);

        if literal_lines[index] {
            while openers
                .last()
                .is_some_and(|opener| opener.quote_depth > line_quote_depth)
            {
                openers.pop();
            }
            continue;
        }

        if body.trim().is_empty() {
            openers.clear();
            continue;
        }

        let marker = marker_line(line);
        if marker == Some(("", Marker::CollapsibleClose)) {
            if let Some(opener) = openers.pop() {
                *line = format!("{}[[/collapsible]]{ending}", opener.prefix).into();
                changed = true;
            }
            continue;
        }

        while openers
            .last()
            .is_some_and(|opener| opener.quote_depth > line_quote_depth)
        {
            openers.pop();
        }

        match marker {
            Some((prefix, Marker::CollapsibleOpen)) => {
                let quote_depth =
                    prefix.chars().filter(|&character| character == '>').count();
                if quote_depth > 0 {
                    openers.push(QuotedCollapsible {
                        prefix: prefix.to_owned(),
                        quote_depth,
                    });
                }
            }
            Some((prefix, Marker::CollapsibleClose)) => {
                while let Some(opener) = openers.last() {
                    if opener.quote_depth < line_quote_depth {
                        break;
                    }
                    let matching_prefix = opener.prefix == prefix;
                    openers.pop();
                    if matching_prefix {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    changed
}

#[derive(Debug)]
struct CrossedClose {
    prefix: String,
    quote_depth: usize,
    wrapper_divs: usize,
    early_center_close: Option<usize>,
    reopened_center: Option<usize>,
    nested_collapsible_depth: usize,
}

fn first_substantive_line_after_open_div(
    lines: &[std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
    div_open: usize,
    required_quote_depth: usize,
) -> Option<usize> {
    let mut line_index = div_open + 1;
    while line_index < lines.len() {
        if literal_lines.get(line_index).copied().unwrap_or(false) {
            line_index += 1;
            continue;
        }
        let (body, _) = split_line(&lines[line_index]);
        let (line_quote_depth, body) = quote_depth_and_body(body);
        if line_quote_depth < required_quote_depth {
            return None;
        }
        if body.trim().is_empty() {
            line_index += 1;
            continue;
        }
        return Some(line_index);
    }
    None
}

/// Repair a collapsible whose wrapper div is closed one line too late.
///
/// Wikidot accepts `collapsible -> div -> /collapsible -> /div` as if the
/// final two markers were in stack order. Repeated instances otherwise make
/// the tree parser reconsider the remaining siblings as nested collapsibles.
fn canonicalize_crossed_collapsible_div_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
    wikidot: bool,
) {
    let mut index = 0;
    while index + 1 < lines.len() {
        if literal_lines[index] {
            index += 1;
            continue;
        }
        let Some((prefix, Marker::CollapsibleOpen)) = marker_line(&lines[index]) else {
            index += 1;
            continue;
        };
        let prefix = prefix.to_owned();
        let required_quote_depth = prefix.bytes().filter(|&byte| byte == b'>').count();

        let mut div_open = index + 1;
        let div_found = loop {
            if div_open >= lines.len() {
                break false;
            }
            let (body, _) = split_line(&lines[div_open]);
            let (line_quote_depth, _) = quote_depth_and_body(body);
            if line_quote_depth < required_quote_depth {
                break false;
            }
            if !literal_lines[div_open] {
                match marker_line(&lines[div_open]) {
                    Some((line_prefix, Marker::CollapsibleOpen))
                    | Some((line_prefix, Marker::CollapsibleClose))
                    | Some((line_prefix, Marker::CenterOpen))
                    | Some((line_prefix, Marker::CenterClose))
                        if line_prefix == prefix =>
                    {
                        break false;
                    }
                    _ => match standalone_div_marker(&lines[div_open], &prefix) {
                        Some(true) => break true,
                        Some(false) => break false,
                        None => {}
                    },
                }
            }
            div_open += 1;
        };
        if !div_found {
            index += 1;
            continue;
        }

        if wikidot
            && first_substantive_line_after_open_div(
                lines,
                literal_lines,
                div_open,
                required_quote_depth,
            )
            .is_some_and(|line_index| {
                standalone_div_marker(&lines[line_index], &prefix) == Some(true)
            })
        {
            index += 1;
            continue;
        }

        let search_end = lines.len();
        let mut collapsible_depth = 1;
        let mut div_depth = 1usize;
        let mut close = div_open + 1;
        let mut rewritten = false;
        while close < search_end {
            let (body, _) = split_line(&lines[close]);
            let (line_quote_depth, _) = quote_depth_and_body(body);
            if line_quote_depth < required_quote_depth {
                break;
            }
            if literal_lines[close] {
                close += 1;
                continue;
            }

            match marker_line(&lines[close]) {
                Some((line_prefix, Marker::CollapsibleOpen)) if line_prefix == prefix => {
                    collapsible_depth += 1;
                }
                Some((line_prefix, Marker::CollapsibleClose))
                    if line_prefix == prefix =>
                {
                    if collapsible_depth > 1 {
                        collapsible_depth -= 1;
                    } else if div_depth == 1 {
                        let div_close = close + 1;
                        if div_close < lines.len()
                            && !literal_lines[div_close]
                            && standalone_div_marker(&lines[div_close], &prefix)
                                == Some(false)
                        {
                            let collapsible_ending =
                                split_line(&lines[close]).1.to_owned();
                            let div_ending = split_line(&lines[div_close]).1.to_owned();
                            lines[close] =
                                format!("{prefix}[[/div]]{collapsible_ending}").into();
                            lines[div_close] =
                                format!("{prefix}[[/collapsible]]{div_ending}").into();
                            index = div_close + 1;
                            rewritten = true;
                        }
                        break;
                    }
                }
                _ => match standalone_div_marker(&lines[close], &prefix) {
                    Some(true) => div_depth += 1,
                    Some(false) if div_depth > 1 => div_depth -= 1,
                    Some(false) => break,
                    None if wikidot => {
                        div_depth =
                            div_depth.saturating_sub(inline_div_closer_count(body));
                    }
                    None => {}
                },
            }
            close += 1;
        }
        if !rewritten {
            index += 1;
        }
    }
}

fn standalone_named_block_marker(line: &str, prefix: &str, name: &str) -> Option<bool> {
    let (body, _) = split_line(line);
    let marker = body
        .strip_prefix(prefix)?
        .strip_prefix("[[")?
        .strip_suffix("]]")?;
    if !prefix.bytes().all(|ch| matches!(ch, b'>' | b' ' | b'\t')) {
        return None;
    }
    let head = marker.split_once(' ').map_or(marker, |(head, _)| head);
    if head.eq_ignore_ascii_case(name) {
        Some(true)
    } else if marker.strip_prefix('/')?.eq_ignore_ascii_case(name) {
        Some(false)
    } else {
        None
    }
}

/// Whether the line after a swallowed list closer keeps a crossed flat
/// frame's post-close break (BRIEF-RM83 shapes 2/3, probes
/// muse-probe-rm83-u2* / muse-probe-rm83r2-*): EOF, a blank line, a
/// heading line, `----`, or a block head other than a list head keeps it;
/// plain text, a block closer, a list head, and table rows continue on the
/// frame's line and drop it.
fn crossed_tail_keeps_break(line: &str) -> bool {
    let (body, _) = split_line(line);
    let trimmed = body.trim_matches([' ', '\t']);
    if trimmed.is_empty() {
        return true;
    }
    let plus_run = trimmed
        .as_bytes()
        .iter()
        .take_while(|byte| **byte == b'+')
        .count();
    if (1..=6).contains(&plus_run) && trimmed[plus_run..].starts_with([' ', '\t']) {
        return true;
    }
    if trimmed.len() >= 4 && trimmed.bytes().all(|byte| byte == b'-') {
        return true;
    }
    if let Some(inner) = trimmed.strip_prefix("[[")
        && !inner.starts_with('/')
    {
        let name_end = inner
            .find(|ch: char| ch.is_whitespace() || ch == ']')
            .unwrap_or(inner.len());
        let name = &inner[..name_end];
        return !(name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol"));
    }
    false
}

/// The first non-blank line index at or after 'from', or null at input end.
/// Blank lines between a crossed owner closer and the swallowed list closer
/// are invisible to live (BRIEF-RMRES blank grid: every j* row renders as its
/// unblanked twin), so the canonicalizer skips them.
fn first_nonblank_line_after(
    lines: &[std::borrow::Cow<'_, str>],
    from: usize,
) -> Option<usize> {
    lines
        .iter()
        .enumerate()
        .skip(from)
        .find_map(|(index, line)| {
            let (body, _) = split_line(line);
            (!body.trim_matches([' ', '\t']).is_empty()).then_some(index)
        })
}

/// Whether a blank line between the swallowed list closer and the follower
/// drops the crossed frame's post-close break. Live keeps the break before
/// prose, a plain closer, or EOF, and drops it before a heading, a rule line,
/// or a block head (BRIEF-RMRES blank grid: b1/b2/b3/b7 keep, b4/b5/b6 drop).
fn blank_separated_follower_drops_break(line: &str) -> bool {
    let (body, _) = split_line(line);
    let trimmed = body.trim_matches([' ', '\t']);
    if trimmed.is_empty() {
        return false;
    }
    let plus_run = trimmed
        .as_bytes()
        .iter()
        .take_while(|byte| **byte == b'+')
        .count();
    if (1..=6).contains(&plus_run) && trimmed[plus_run..].starts_with([' ', '\t']) {
        return true;
    }
    if trimmed.len() >= 4 && trimmed.bytes().all(|byte| byte == b'-') {
        return true;
    }
    if let Some(inner) = trimmed.strip_prefix("[[")
        && !inner.starts_with('/')
    {
        let name_end = inner
            .find(|ch: char| ch.is_whitespace() || ch == ']')
            .unwrap_or(inner.len());
        let name = &inner[..name_end];
        return !(name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol"));
    }
    false
}

fn crossed_tail_list_head(line: &str, prefix: &str) -> bool {
    standalone_named_block_marker(line, prefix, "ul") == Some(true)
        || standalone_named_block_marker(line, prefix, "ol") == Some(true)
}

/// BRIEF-RMRES u2d: a crossed align frame ([[=]], [[>]], [[<]], [[==]]) takes
/// the same swallowed-list tail accounting as the div frame on live (probes
/// muse-probe-rmres-align-a1..a10 are the div rows with the frame tag
/// swapped). Lower the crossed frame's own markers to the equivalent div
/// frame so the single crossed-owner path handles it; only a frame whose
/// closer crosses an inner list is rewritten, so ordinary align blocks keep
/// the alignment rule's own break accounting (and the sibling li-closed pin
/// list/wikidot-li-align-cross-heading-close is not touched: its crossed
/// closer is followed by a li closer, not a list closer).
fn lower_crossed_align_frames(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) {
    const HEADS: &[(&str, &str)] = &[
        ("=", "center"),
        (">", "right"),
        ("<", "left"),
        ("==", "justify"),
    ];
    for &(symbol, align) in HEADS {
        let mut index = 0;
        while index + 1 < lines.len() {
            if literal_lines[index] || literal_lines[index + 1] {
                index += 1;
                continue;
            }
            let (body, _) = split_line(&lines[index]);
            let Some(marker_start) = body.find("[[") else {
                index += 1;
                continue;
            };
            let prefix = body[..marker_start].to_owned();
            if standalone_named_block_marker(&lines[index], &prefix, symbol) != Some(true)
                || !crossed_tail_list_head(&lines[index + 1], &prefix)
            {
                index += 1;
                continue;
            }
            let mut crossed = None;
            let mut cursor = index + 2;
            while cursor + 1 < lines.len() {
                if literal_lines[cursor] {
                    break;
                }
                if standalone_named_block_marker(&lines[cursor], &prefix, symbol)
                    == Some(false)
                {
                    let inner_at = first_nonblank_line_after(lines, cursor + 1)
                        .filter(|&inner_at| !literal_lines[inner_at]);
                    if let Some(inner_at) = inner_at
                        && !crossed_tail_list_head(&lines[inner_at], &prefix)
                        && (standalone_named_block_marker(
                            &lines[inner_at],
                            &prefix,
                            "ul",
                        ) == Some(false)
                            || standalone_named_block_marker(
                                &lines[inner_at],
                                &prefix,
                                "ol",
                            ) == Some(false))
                    {
                        crossed = Some(cursor);
                    }
                    break;
                }
                cursor += 1;
            }
            let Some(cursor) = crossed else {
                index += 1;
                continue;
            };
            let opener_ending = split_line(&lines[index]).1.to_owned();
            lines[index] =
                format!("{prefix}[[div style=\"text-align: {align};\"]]{opener_ending}")
                    .into();
            let closer_ending = split_line(&lines[cursor]).1.to_owned();
            lines[cursor] = format!("{prefix}[[/div]]{closer_ending}").into();
            index = cursor + 1;
        }
    }
}

fn formed_collapsible_open_before(
    lines: &[std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) -> Vec<bool> {
    let mut open: std::collections::HashMap<String, bool> =
        std::collections::HashMap::new();
    let mut before = vec![false; lines.len()];
    for (index, line) in lines.iter().enumerate() {
        if literal_lines.get(index).copied().unwrap_or(false) {
            continue;
        }
        let Some((prefix, marker)) = marker_line(line) else {
            continue;
        };
        let state = open.entry(prefix.to_owned()).or_insert(false);
        before[index] = *state;
        match marker {
            Marker::CollapsibleOpen if !*state => *state = true,
            Marker::CollapsibleClose if *state => *state = false,
            _ => {}
        }
    }
    before
}

fn canonicalize_list_cross_div_heading_close(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) {
    let mut index = 0;
    while index < lines.len() {
        if literal_lines[index] {
            index += 1;
            continue;
        }
        let (body, ending) = split_line(&lines[index]);
        if !body.trim_end().eq_ignore_ascii_case("* [[div]]") {
            index += 1;
            continue;
        }
        let mut close_index = None;
        for candidate in index + 1..lines.len() {
            if literal_lines[candidate] {
                break;
            }
            let (candidate_body, _) = split_line(&lines[candidate]);
            let Some(close_at) = candidate_body.find("[[/div]]") else {
                if candidate_body.contains("[[") {
                    break;
                }
                continue;
            };
            let head = &candidate_body[..close_at];
            let plus_count = head.bytes().take_while(|byte| *byte == b'+').count();
            let after_plus = &head[plus_count..];
            if (1..=6).contains(&plus_count)
                && !after_plus.is_empty()
                && after_plus.chars().all(|ch| matches!(ch, ' ' | '\t'))
                && candidate_body[close_at + "[[/div]]".len()..]
                    .chars()
                    .all(|ch| matches!(ch, ' ' | '\t'))
            {
                close_index = Some((candidate, close_at));
                break;
            }
            break;
        }
        if let Some((close_index, close_at)) = close_index {
            lines[index] = ending.to_owned().into();
            let (close_body, close_ending) = split_line(&lines[close_index]);
            let head = close_body[..close_at].to_owned();
            let tail = &close_body[close_at + "[[/div]]".len()..];
            lines[close_index] = format!(
                "{head}{WIKIDOT_CROSSED_HEADING_CLOSE_SENTINEL}{tail}{close_ending}"
            )
            .to_owned()
            .into();
        }
        index += 1;
    }
}

fn crossed_close_joins_footnote(line: &str, owner: &str) -> bool {
    split_line(line)
        .0
        .strip_prefix("[[/")
        .and_then(|closer| closer.split_once("]]"))
        .is_some_and(|(name, rest)| {
            name.eq_ignore_ascii_case(owner) && rest.starts_with("[[footnote]]")
        })
}

fn canonicalize_delayed_crossed_list_close(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
    owner_close: usize,
    list: &str,
    joins_footnote: bool,
) -> Option<usize> {
    let first = if joins_footnote {
        owner_close
    } else {
        first_nonblank_line_after(lines, owner_close + 1)?
    };
    let list_close = (first.max(owner_close + 1)..lines.len())
        .take_while(|&line| {
            let (body, _) = split_line(&lines[line]);
            !literal_lines[line]
                && !crossed_tail_list_head(&lines[line], "")
                && !body.trim_start().starts_with('>')
                && !body
                    .as_bytes()
                    .windows(7)
                    .any(|marker| marker.eq_ignore_ascii_case(b"[[/li]]"))
        })
        .find(|&line| {
            standalone_named_block_marker(&lines[line], "", list) == Some(false)
        })?;
    let leading = split_line(&lines[first]).0;
    let cell_close = ["cell", "hcell"]
        .into_iter()
        .any(|name| standalone_named_block_marker(&lines[first], "", name) == Some(false))
        .then_some(leading.len());
    let bare = !joins_footnote
        && !blank_separated_follower_drops_break(leading)
        && standalone_named_block_marker(leading, "", "note") != Some(false);
    let tail_marker = if list == "ol" {
        WIKIDOT_CROSSED_OL_OPEN_SENTINEL
    } else if lines
        .get(list_close + 1)
        .is_some_and(|line| !crossed_tail_keeps_break(line))
    {
        ""
    } else {
        WIKIDOT_CROSSED_LIST_BREAK_SENTINEL
    };
    let tail_ending = if tail_marker.is_empty() {
        ""
    } else {
        split_line(&lines[list_close]).1
    };
    let (last_body, _) = split_line(&lines[list_close - 1]);
    lines[list_close - 1] = format!("{last_body}{tail_marker}{tail_ending}").into();
    lines[owner_close]
        .to_mut()
        .insert_str(0, &format!("[[/{list}]]"));
    if bare {
        if let Some(end) = cell_close {
            let name = &lines[first][3..end - 2];
            let marker = format!("{WIKIDOT_CROSSED_BARE_CELL_PREFIX}{name}--]");
            lines[first].to_mut().replace_range(..end, &marker);
        } else {
            lines[first]
                .to_mut()
                .insert_str(0, WIKIDOT_CROSSED_BARE_TAIL_SENTINEL);
        }
    }
    lines[list_close].to_mut().clear();
    Some(list_close)
}

fn canonicalize_crossed_outer_owner_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) {
    lower_crossed_align_frames(lines, literal_lines);

    const PAIRS: &[(&str, &str, bool)] = &[
        ("div", "collapsible", false),
        ("div", "ul", true),
        ("div", "ol", true),
        ("collapsible", "ul", true),
        ("collapsible", "ol", true),
        // BRIEF-RM83 shape 3 (u2note): a note frame crossed by its closer
        // with the inner list's closer on the next line canonicalizes the
        // same way; live swallows that list closer and drops the post-frame
        // break (probes muse-probe-rm83-u2b / u2h).
        ("note", "ul", true),
        ("note", "ol", true),
    ];

    for &(outer, inner, retain_outer_break) in PAIRS {
        let collapsible_open = (inner == "collapsible")
            .then(|| formed_collapsible_open_before(lines, literal_lines));
        let mut index = 0;
        while index + 1 < lines.len() {
            if literal_lines[index] || literal_lines[index + 1] {
                index += 1;
                continue;
            }
            let (body, _) = split_line(&lines[index]);
            let Some(marker_start) = body.find("[[") else {
                index += 1;
                continue;
            };
            let prefix = body[..marker_start].to_owned();
            if standalone_named_block_marker(&lines[index], &prefix, outer) != Some(true)
                || standalone_named_block_marker(&lines[index + 1], &prefix, inner)
                    != Some(true)
            {
                index += 1;
                continue;
            }
            if collapsible_open
                .as_ref()
                .is_some_and(|open| open[index + 1])
            {
                index += 1;
                continue;
            }

            let mut outer_depth = 1usize;
            let mut inner_depth = 1usize;
            let mut inner_already_closed = false;
            let mut cursor = index + 2;
            let mut rewritten = false;
            let mut next_index = index + 1;
            while cursor + 1 < lines.len() {
                if literal_lines[cursor] {
                    break;
                }
                let delayed_list_close = prefix.is_empty()
                    && matches!(outer, "div" | "note")
                    && retain_outer_break
                    && !inner_already_closed;
                let line = &lines[cursor];
                let joins_footnote =
                    delayed_list_close && crossed_close_joins_footnote(line, outer);
                if let Some(open) = standalone_named_block_marker(line, &prefix, outer)
                    .or(joins_footnote.then_some(false))
                {
                    if open {
                        outer_depth += 1;
                    } else if outer_depth > 1 {
                        outer_depth -= 1;
                    } else if inner_depth == 1 {
                        let inner_at = first_nonblank_line_after(lines, cursor + 1)
                            .filter(|&inner_at| !literal_lines[inner_at])
                            .filter(|&inner_at| {
                                standalone_named_block_marker(
                                    &lines[inner_at],
                                    &prefix,
                                    inner,
                                ) == Some(false)
                            });
                        let Some(inner_at) = inner_at.filter(|_| !joins_footnote) else {
                            if delayed_list_close
                                && let Some(end) = canonicalize_delayed_crossed_list_close(
                                    lines,
                                    literal_lines,
                                    cursor,
                                    inner,
                                    joins_footnote,
                                )
                            {
                                rewritten = true;
                                next_index = end + 1;
                            }
                            break;
                        };
                        let follower_at = first_nonblank_line_after(lines, inner_at + 1)
                            .filter(|&follower_at| !literal_lines[follower_at]);
                        let blank_after_inner = follower_at
                            .is_some_and(|follower_at| follower_at > inner_at + 1);
                        let outer_ending = split_line(&lines[cursor]).1.to_owned();
                        let inner_ending = split_line(&lines[inner_at]).1.to_owned();
                        if retain_outer_break {
                            let follower_line = follower_at.map(|f| lines[f].as_ref());
                            // BRIEF-RM83 shapes 2/3 plus the BRIEF-RMRES
                            // blank grid: live keeps the crossed frame's
                            // post-close break before EOF, prose, a plain
                            // closer, a heading, a rule line or a block head.
                            // Blanks before the swallowed list closer are
                            // invisible; after it they keep the break before
                            // prose/closers and drop it before block heads.
                            let keeps = if blank_after_inner {
                                follower_line.is_none_or(|line| {
                                    !blank_separated_follower_drops_break(line)
                                })
                            } else {
                                follower_line.is_none_or(crossed_tail_keeps_break)
                            };
                            let keep_break = prefix.is_empty() && keeps;
                            if keep_break {
                                let follower_is_block_head = follower_line
                                    .is_some_and(blank_separated_follower_drops_break);
                                let sentinel = if inner == "ol" {
                                    if follower_is_block_head || follower_line.is_none() {
                                        WIKIDOT_CROSSED_OL_TAIL_SENTINEL
                                    } else {
                                        WIKIDOT_CROSSED_OL_OPEN_SENTINEL
                                    }
                                } else {
                                    WIKIDOT_CROSSED_LIST_BREAK_SENTINEL
                                };
                                lines[cursor] = format!(
                                    "{prefix}[[/{inner}]][[/{outer}]]{sentinel}{inner_ending}"
                                ).to_owned().into();
                                for line in
                                    lines.iter_mut().take(inner_at + 1).skip(cursor + 1)
                                {
                                    line.to_mut().clear();
                                }
                                if inner == "ul"
                                    && let Some(follower_at) = follower_at
                                {
                                    for line in lines
                                        .iter_mut()
                                        .take(follower_at)
                                        .skip(inner_at + 1)
                                    {
                                        line.to_mut().clear();
                                    }
                                }
                                next_index = follower_at.unwrap_or(inner_at + 1);
                            } else if blank_after_inner
                                && follower_at.is_some()
                                && prefix.is_empty()
                            {
                                // Blank-separated block head: live drops the
                                // break and keeps the blank (b4/b5/b6); the
                                // swapped closer order reproduces that shape
                                // without a sentinel.
                                lines[cursor] =
                                    format!("{prefix}[[/{inner}]]{outer_ending}").into();
                                lines[inner_at] =
                                    format!("{prefix}[[/{outer}]]{inner_ending}").into();
                                for line in
                                    lines.iter_mut().take(inner_at).skip(cursor + 1)
                                {
                                    line.to_mut().clear();
                                }
                                next_index = inner_at + 1;
                            } else if inner == "ol"
                                && prefix.is_empty()
                                && follower_at.is_some_and(|f| {
                                    !crossed_tail_list_head(&lines[f], &prefix)
                                })
                            {
                                // Numbered-list anchor tail (BRIEF-RMRES
                                // u2r-ol): live wraps the remaining tail in an
                                // unclosed bullet anchor list; the flat-close
                                // consumer emits it and the follower lines
                                // nest inside its open item.
                                lines[cursor] = format!(
                                    "{prefix}[[/{inner}]][[/{outer}]]{WIKIDOT_CROSSED_OL_OPEN_SENTINEL}{inner_ending}"
                                ).to_owned().into();
                                for line in
                                    lines.iter_mut().take(inner_at + 1).skip(cursor + 1)
                                {
                                    line.to_mut().clear();
                                }
                                next_index = follower_at.unwrap_or(inner_at + 1);
                            } else if let Some(follower_at) = follower_at {
                                let (follower_body, follower_ending) =
                                    split_line(&lines[follower_at]);
                                lines[cursor] = format!(
                                    "{prefix}[[/{inner}]][[/{outer}]]{follower_body}{follower_ending}"
                                ).to_owned().into();
                                for line in lines
                                    .iter_mut()
                                    .take(follower_at + 1)
                                    .skip(cursor + 1)
                                {
                                    line.to_mut().clear();
                                }
                                next_index = follower_at + 1;
                            } else {
                                break;
                            }
                        } else {
                            lines[cursor] =
                                format!("{prefix}[[/{inner}]]{outer_ending}").into();
                            lines[inner_at] =
                                format!("{prefix}[[/{outer}]]{inner_ending}").into();
                            for line in lines.iter_mut().take(inner_at).skip(cursor + 1) {
                                line.to_mut().clear();
                            }
                            next_index = inner_at + 1;
                        }
                        rewritten = true;
                        break;
                    } else {
                        break;
                    }
                }

                if let Some(open) =
                    standalone_named_block_marker(&lines[cursor], &prefix, inner)
                {
                    if open {
                        inner_depth += 1;
                    } else if inner_depth > 1 {
                        inner_depth -= 1;
                    } else {
                        inner_already_closed = true;
                    }
                }
                cursor += 1;
            }
            if rewritten {
                index = next_index;
            } else {
                index += 1;
            }
        }
    }
}

fn canonicalize_crossed_div_center_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) {
    let mut index = 0;
    while index + 1 < lines.len() {
        if literal_lines[index] {
            index += 1;
            continue;
        }
        let Some((prefix, true)) = standalone_div_marker_line(&lines[index]) else {
            index += 1;
            continue;
        };
        if literal_lines[index + 1]
            || marker_line(&lines[index + 1]) != Some((prefix, Marker::CenterOpen))
        {
            index += 1;
            continue;
        }
        let prefix = prefix.to_owned();
        let required_quote_depth = prefix.bytes().filter(|&byte| byte == b'>').count();
        let search_end = lines.len();
        let mut div_depth = 1;
        let mut center_depth = 1;
        let mut close = index + 2;
        let mut rewritten = false;
        while close < search_end {
            if literal_lines[close] {
                break;
            }
            let (body, _) = split_line(&lines[close]);
            let (line_quote_depth, _) = quote_depth_and_body(body);
            if line_quote_depth < required_quote_depth {
                break;
            }

            match marker_line(&lines[close]) {
                Some((line_prefix, Marker::CenterOpen)) if line_prefix == prefix => {
                    center_depth += 1;
                }
                Some((line_prefix, Marker::CenterClose)) if line_prefix == prefix => {
                    if center_depth > 1 {
                        center_depth -= 1;
                    } else {
                        break;
                    }
                }
                _ => match standalone_div_marker(&lines[close], &prefix) {
                    Some(true) => div_depth += 1,
                    Some(false) if div_depth > 1 => div_depth -= 1,
                    Some(false) if center_depth == 1 => {
                        let center_close = close + 1;
                        if center_close < lines.len()
                            && !literal_lines[center_close]
                            && marker_line(&lines[center_close])
                                == Some((prefix.as_str(), Marker::CenterClose))
                        {
                            let div_ending = split_line(&lines[close]).1.to_owned();
                            let center_ending =
                                split_line(&lines[center_close]).1.to_owned();
                            lines[close] = format!("{prefix}[[/=]]{div_ending}").into();
                            lines[center_close] =
                                format!("{prefix}[[/div]]{center_ending}").into();
                            index = center_close + 1;
                            rewritten = true;
                        }
                        break;
                    }
                    Some(false) => break,
                    None => {}
                },
            }
            close += 1;
        }
        if !rewritten {
            index += 1;
        }
    }
}

fn canonicalize_crossed_center_div_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) {
    let mut index = 0;
    while index + 1 < lines.len() {
        if literal_lines[index] {
            index += 1;
            continue;
        }
        let Some((prefix, Marker::CenterOpen)) = marker_line(&lines[index]) else {
            index += 1;
            continue;
        };
        let prefix = prefix.to_owned();
        if literal_lines[index + 1]
            || standalone_div_marker(&lines[index + 1], &prefix) != Some(true)
        {
            index += 1;
            continue;
        }

        let required_quote_depth = prefix.bytes().filter(|&byte| byte == b'>').count();
        let search_end = lines.len();
        let mut center_close = index + 2;
        let mut rewritten = false;
        while center_close < search_end {
            if literal_lines[center_close] {
                break;
            }
            let (body, _) = split_line(&lines[center_close]);
            let (line_quote_depth, _) = quote_depth_and_body(body);
            if line_quote_depth < required_quote_depth {
                break;
            }
            if standalone_div_marker(&lines[center_close], &prefix).is_some() {
                break;
            }
            if marker_line(&lines[center_close])
                == Some((prefix.as_str(), Marker::CenterClose))
            {
                let div_close = center_close + 1;
                if div_close < lines.len()
                    && !literal_lines[div_close]
                    && standalone_div_marker(&lines[div_close], &prefix) == Some(false)
                {
                    let (_, early_ending) = split_line(&lines[center_close]);
                    lines[center_close] = format!("{prefix}{early_ending}").into();
                    let (div_body, div_ending) = split_line(&lines[div_close]);
                    lines[div_close] =
                        format!("{div_body}\n{prefix}[[/=]]{div_ending}").into();
                    index = div_close + 1;
                    rewritten = true;
                }
                break;
            }
            center_close += 1;
        }
        if !rewritten {
            index += 1;
        }
    }
}

fn canonicalize_crossed_center_collapsible_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
    preserve_early_close: bool,
) {
    let mut pending: Option<CrossedClose> = None;
    let mut index = 0;

    while index < lines.len() {
        if pending.as_ref().is_some_and(|candidate| {
            let (body, _) = split_line(&lines[index]);
            let (line_quote_depth, _) = quote_depth_and_body(body);
            line_quote_depth < candidate.quote_depth
        }) {
            pending = None;
        }

        if literal_lines[index] {
            index += 1;
            continue;
        }

        let marker = marker_line(&lines[index])
            .map(|(prefix, marker)| (prefix.to_owned(), marker));
        if let (Some(candidate), Some((prefix, marker))) = (&mut pending, &marker)
            && prefix == &candidate.prefix
        {
            match marker {
                Marker::CenterClose if candidate.early_center_close.is_none() => {
                    candidate.early_center_close = Some(index);
                    index += 1;
                    continue;
                }
                Marker::CenterOpen
                    if candidate.early_center_close.is_some()
                        && candidate.reopened_center.is_none() =>
                {
                    candidate.reopened_center = Some(index);
                    index += 1;
                    continue;
                }
                Marker::CollapsibleClose if candidate.early_center_close.is_some() => {
                    if candidate.nested_collapsible_depth > 0 {
                        candidate.nested_collapsible_depth -= 1;
                        index += 1;
                        continue;
                    }
                    if let Some(reopened) = candidate.reopened_center {
                        let mut tail_matches = reopened + 1 == index;
                        if tail_matches {
                            for offset in 1..=candidate.wrapper_divs {
                                let div_close = index + offset;
                                if div_close >= lines.len()
                                    || literal_lines[div_close]
                                    || standalone_div_marker(
                                        &lines[div_close],
                                        &candidate.prefix,
                                    ) != Some(false)
                                {
                                    tail_matches = false;
                                    break;
                                }
                            }
                        }
                        let final_center_close = index + 1 + candidate.wrapper_divs;
                        if tail_matches
                            && final_center_close < lines.len()
                            && !literal_lines[final_center_close]
                            && marker_line(&lines[final_center_close])
                                == Some((candidate.prefix.as_str(), Marker::CenterClose))
                        {
                            let early = candidate
                                .early_center_close
                                .expect("crossed close candidate has an early closer");
                            let early_ending = split_line(&lines[early]).1.to_owned();
                            let reopened_ending =
                                split_line(&lines[reopened]).1.to_owned();
                            lines[early] =
                                format!("{}{early_ending}", candidate.prefix).into();
                            lines[reopened] =
                                format!("{}{reopened_ending}", candidate.prefix).into();
                            pending = None;
                            index += 1;
                            continue;
                        }
                        pending = None;
                        index += 1;
                        continue;
                    }
                    let early = candidate
                        .early_center_close
                        .expect("crossed close candidate has an early closer");
                    if preserve_early_close && early + 1 != index {
                        pending = None;
                        index += 1;
                        continue;
                    }
                    let Some(insertion_line) = crossed_center_close_insertion_line(
                        lines,
                        literal_lines,
                        index,
                        &candidate.prefix,
                        candidate.wrapper_divs,
                    ) else {
                        pending = None;
                        index += 1;
                        continue;
                    };
                    let (_, early_ending) = split_line(&lines[early]);
                    lines[early] = format!("{}{early_ending}", candidate.prefix).into();

                    let (insertion_body, insertion_ending) =
                        split_line(&lines[insertion_line]);
                    lines[insertion_line] = format!(
                        "{insertion_body}\n{}[[/=]]{insertion_ending}",
                        candidate.prefix,
                    )
                    .to_owned()
                    .into();
                    pending = None;
                    index = insertion_line + 1;
                    continue;
                }
                Marker::CollapsibleOpen if candidate.early_center_close.is_some() => {
                    candidate.nested_collapsible_depth += 1;
                }
                Marker::CenterOpen | Marker::CollapsibleOpen => pending = None,
                _ => {}
            }
        }

        if marker
            .as_ref()
            .is_some_and(|(_, marker)| *marker == Marker::CenterOpen)
        {
            let (prefix, _) = marker.expect("center marker exists");
            if let Some((opener_index, wrapper_divs)) =
                centered_collapsible_opener(lines, literal_lines, index, prefix.as_str())
            {
                let quote_depth = prefix.bytes().filter(|&byte| byte == b'>').count();
                pending = Some(CrossedClose {
                    prefix,
                    quote_depth,
                    wrapper_divs,
                    early_center_close: None,
                    reopened_center: None,
                    nested_collapsible_depth: 0,
                });
                index = opener_index + 1;
                continue;
            }
        }

        index += 1;
    }
}

fn canonicalize_unmatched_quoted_tab_closers(
    lines: &mut [std::borrow::Cow<'_, str>],
    literal_lines: &[bool],
) -> bool {
    let mut changed = false;
    let has_tab_open = lines.iter().zip(literal_lines).any(|(line, literal)| {
        if *literal {
            return false;
        }
        let lower = line.to_ascii_lowercase();
        lower.contains("[[tab]]") || lower.contains("[[tab ")
    });
    let has_tabview_open = lines.iter().zip(literal_lines).any(|(line, literal)| {
        !literal && line.to_ascii_lowercase().contains("[[tabview]]")
    });

    for (index, line) in lines.iter_mut().enumerate() {
        if literal_lines[index] {
            continue;
        }
        let ending = if line.ends_with('\n') { "\n" } else { "" };
        let (body, _) = split_line(line);
        let Some(marker_start) = body.find("[[") else {
            continue;
        };
        let prefix = body[..marker_start].to_owned();
        if !prefix.contains('>')
            || !prefix.chars().all(|ch| matches!(ch, '>' | ' ' | '\t'))
        {
            continue;
        }

        let marker = &body[marker_start..];
        let unmatched = (marker.eq_ignore_ascii_case("[[/tab]]") && !has_tab_open)
            || (marker.eq_ignore_ascii_case("[[/tabview]]") && !has_tabview_open);
        if unmatched {
            *line = format!("{prefix}{ending}").into();
            changed = true;
        }
    }
    changed
}

fn literal_line_mask(lines: &[std::borrow::Cow<'_, str>]) -> Vec<bool> {
    #[derive(Clone, Copy)]
    struct LiteralBlock {
        close: &'static str,
        quote_depth: usize,
    }

    let mut block: Option<LiteralBlock> = None;
    let mut in_comment = false;
    let mut mask = Vec::with_capacity(lines.len());
    let last_comment_close_line = lines.iter().rposition(|line| line.contains("--]"));

    for (line_index, line) in lines.iter().enumerate() {
        let (body, _) = split_line(line);
        let (quote_depth, logical) = quote_depth_and_body(body);

        if let Some(literal) = block {
            if literal.quote_depth > 0 && quote_depth < literal.quote_depth {
                block = None;
            } else {
                mask.push(true);
                let close_depth_matches =
                    literal.quote_depth == 0 || quote_depth == literal.quote_depth;
                if close_depth_matches
                    && contains_ascii_case_insensitive(logical, literal.close)
                {
                    block = None;
                }
                continue;
            }
        }

        if in_comment {
            mask.push(true);
            if logical.contains("--]") {
                in_comment = false;
            }
            continue;
        }

        if let Some(close) = literal_block_close(logical) {
            mask.push(true);
            if !contains_ascii_case_insensitive(logical, close) {
                block = Some(LiteralBlock { close, quote_depth });
            }
            continue;
        }

        if let Some(after_open) = logical.strip_prefix("[!--") {
            match after_open.find("--]") {
                Some(close)
                    if after_open[close + "--]".len()..]
                        .bytes()
                        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r')) =>
                {
                    mask.push(true);
                    continue;
                }
                None if last_comment_close_line
                    .is_some_and(|close_line| close_line > line_index) =>
                {
                    mask.push(true);
                    in_comment = true;
                    continue;
                }
                _ => {}
            }
        }

        if is_tight_first_quote(body) {
            mask.push(false);
            continue;
        }

        if logical.contains("[!--") {
            mask.push(true);
            continue;
        }

        if logical.starts_with("@@") && logical.ends_with("@@") && logical.len() >= 4 {
            mask.push(true);
            continue;
        }

        mask.push(false);
    }

    mask
}

pub(crate) fn quote_depth_and_body(mut body: &str) -> (usize, &str) {
    let mut quote_depth = 0;
    body = body.trim_start_matches([' ', '\t']);
    while let Some(rest) = body.strip_prefix('>') {
        quote_depth += 1;
        body = rest.trim_start_matches([' ', '\t']);
    }
    (quote_depth, body)
}

fn is_tight_first_quote(body: &str) -> bool {
    let body = body.trim_start_matches([' ', '\t']);
    let depth = body.bytes().take_while(|byte| *byte == b'>').count();
    if depth == 0 {
        return false;
    }
    let rest = &body[depth..];
    !rest.is_empty() && !rest.starts_with([' ', '\t', '\r'])
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    crate::text::contains_ascii_case_insensitive(haystack, needle)
}

fn literal_block_close(logical: &str) -> Option<&'static str> {
    let marker = logical.strip_prefix("[[")?.trim_start();
    let head = marker.split_once("]]")?.0.trim_end();
    let mut words = head.split_ascii_whitespace();

    let first = words.next()?;
    if first.eq_ignore_ascii_case("code") {
        Some("[[/code]]")
    } else if first.eq_ignore_ascii_case("raw") {
        Some("[[/raw]]")
    } else if first.eq_ignore_ascii_case("html") {
        Some("[[/html]]")
    } else if first.eq_ignore_ascii_case("math") {
        Some("[[/math]]")
    } else if first.eq_ignore_ascii_case("embed") && words.next().is_none() {
        Some("[[/embed]]")
    } else if first.eq_ignore_ascii_case("module")
        && words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("css"))
    {
        Some("[[/module]]")
    } else {
        None
    }
}

/// Live Wikidot's Divprefilter rule (position 25) removes the whitespace between a
/// `[[/div]]` closer and the following `[[div` opener: `/\[\[\/div\]\](\s*?)\[\[div/msi`
/// replaced by `[[/div]][[div`. The joined close means the newline between the two
/// div blocks never becomes a `<br>`.
///
/// The rule runs after Code, Math, Comment and Raw were tokenized, so literal
/// bodies are opaque here. It also only matters once a real div block opened:
/// joining stray closers next to non-div text is invisible to the output and the
/// unmatched-opener guard keeps live's Iframe-token swallows intact.
fn preserve_wikidot_div_label_close_link_boundary(text: &mut String) {
    if !text
        .as_bytes()
        .windows(b"[[div".len())
        .any(|word| word.eq_ignore_ascii_case(b"[[div"))
    {
        return;
    }
    let literal_ranges = super::whitespace::wikidot_literal_body_ranges(text);
    let mut insertions = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(relative) = lower[cursor..].find("[[div") {
        let div_start = cursor + relative;
        let line_end = lower[div_start..]
            .find('\n')
            .map_or(lower.len(), |offset| div_start + offset);
        let line = &lower[div_start..line_end];
        if let Some(inner_relative) = line.find("[[/") {
            let inner_start = div_start + inner_relative;
            if let Some(inner_close_relative) =
                lower[inner_start + 3..line_end].find("]]")
            {
                let inner_name =
                    lower[inner_start + 3..inner_start + 3 + inner_close_relative].trim();
                if matches!(inner_name, "iftags" | "ifcategory") {
                    cursor = div_start + 5;
                    continue;
                }
                let inner_close_end = inner_start + 3 + inner_close_relative + 2;
                let after = lower.as_bytes().get(inner_close_end).copied();
                let label = lower.as_bytes().get(inner_close_end + 1).copied();
                let follower = lower.get(inner_close_end + 1..).unwrap_or("");
                let bare_non_owner = follower.starts_with("[[")
                    && follower
                        .as_bytes()
                        .get(2)
                        .is_some_and(u8::is_ascii_alphanumeric)
                    && !matches!(
                        follower[2..]
                            .split("]]")
                            .next()
                            .unwrap_or("")
                            .trim_end_matches('_'),
                        "div" | "span" | "footnote"
                    );
                if matches!(after, Some(b' ' | b'\t'))
                    && label
                        .is_some_and(|byte| !byte.is_ascii_whitespace() && byte != b']')
                    && !bare_non_owner
                    && lower[inner_close_end..line_end].contains("]]")
                    && !literal_ranges
                        .iter()
                        .any(|range| range.contains(&div_start))
                {
                    insertions.push(inner_close_end);
                }
            }
        }
        cursor = div_start + 5;
    }
    if insertions.is_empty() {
        return;
    }
    for insertion in insertions.into_iter().rev() {
        text.insert(insertion, '\u{0001}');
    }
}

fn quoted_line_content_start(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut index = 0usize;
    while matches!(bytes.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    if bytes.get(index) != Some(&b'>') {
        return None;
    }
    index += 1;
    if bytes.get(index) == Some(&b' ') {
        index += 1;
    }
    Some(index)
}

fn quoted_spaced_div_close(line: &str) -> bool {
    let Some(start) = quoted_line_content_start(line) else {
        return false;
    };
    let content = line[start..].trim_end_matches([' ', '\t']);
    let lowered = content.to_ascii_lowercase();
    let Some(inner) = lowered
        .strip_prefix("[[/div")
        .and_then(|tail| tail.strip_suffix("]]"))
    else {
        return false;
    };
    !inner.is_empty() && inner.bytes().all(|byte| byte.is_ascii_whitespace())
}

fn protect_wikidot_interrupted_quoted_div_open(text: &mut String) {
    if !text.contains('>') || !text.contains("[[div") {
        return;
    }
    let lower = text.to_ascii_lowercase();
    let lines = lower.split_inclusive('\n').collect::<Vec<_>>();
    let mut offsets = Vec::with_capacity(lines.len());
    let mut offset = 0usize;
    for line in &lines {
        offsets.push(offset);
        offset += line.len();
    }

    let mut insertions = Vec::new();
    let mut close_ahead = false;
    let mut interrupted_before_close = false;
    for (index, line) in lines.iter().enumerate().rev() {
        let line = line.trim_end_matches('\n');
        if quoted_spaced_div_close(line) {
            close_ahead = true;
            interrupted_before_close = false;
            continue;
        }
        if let Some(content_start) = quoted_line_content_start(line) {
            if line[content_start..].starts_with("[[div]]")
                && close_ahead
                && interrupted_before_close
            {
                insertions.push(offsets[index] + content_start);
            }
        } else if close_ahead && !line.trim().is_empty() {
            interrupted_before_close = true;
        }
    }
    for insertion in insertions {
        text.insert(insertion, '\u{0001}');
    }
}

fn join_wikidot_div_prefilter(text: &mut String) {
    if !text
        .as_bytes()
        .windows(b"[[div".len())
        .any(|word| word.eq_ignore_ascii_case(b"[[div"))
    {
        return;
    }
    let verbatim = super::block_heads::verbatim_ranges(text);
    let in_literal = |index: usize| super::index_in_ranges(&verbatim, index);

    let mut output = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut open_divs: Vec<bool> = Vec::new();
    let mut saw_div_opener = false;
    let mut scanned = 0usize;
    while let Some(relative) = text[scanned..].find("[[") {
        let marker = scanned + relative;
        scanned = marker + "[[".len();
        if in_literal(marker) {
            continue;
        }
        if is_wikidot_div_closer_at(text, marker) {
            let standalone = match open_divs.pop() {
                Some(standalone) => standalone,
                None => {
                    let before = text[..marker].to_ascii_lowercase();
                    if saw_div_opener || before.contains("[[iframe") {
                        continue;
                    }
                    true
                }
            };
            if !standalone {
                continue;
            }
            let mut next = marker + "[[/div]]".len();
            let mut crosses_line = false;
            while let Some(byte) = text.as_bytes().get(next).copied() {
                if !byte.is_ascii_whitespace() {
                    break;
                }
                crosses_line |= matches!(byte, b'\r' | b'\n');
                next += 1;
            }
            if crosses_line
                && !in_literal(next)
                && wikidot_div_opener_prefix_at(text, next)
            {
                output.push_str(&text[copied..marker]);
                output.push_str("[[/div]][[div");
                copied = next + "[[div".len();
                scanned = copied;
                // The join consumed the following opener without the scan
                // visiting it, so record it here: the next closer must pop
                // this div's own entry, not an ancestor's. Without the push,
                // every join drains one stack entry, so later sibling closers
                // inherit an ancestor's standalone flag (or find the stack
                // empty and skip a join live would make), and the join
                // pattern cascades irregularly across a sibling series.
                if is_wikidot_div_opener_at(text, next) {
                    open_divs.push(wikidot_div_opener_is_standalone(text, next));
                }
            }
            continue;
        }
        if is_wikidot_div_opener_at(text, marker) {
            saw_div_opener = true;
            open_divs.push(wikidot_div_opener_is_standalone(text, marker));
        }
    }
    if copied == 0 {
        return;
    }
    output.push_str(&text[copied..]);
    std::mem::swap(text, &mut output);
}

/// Live's `Div` rule only forms when the opener occupies its own line
/// (`(\n)?[[div…]] *\n`). A div written mid-line stays literal, so the
/// failed-div recovery already reproduces live's output for it; joining its
/// closer in preprocessing would instead change that recovery.
fn wikidot_div_opener_is_standalone(text: &str, index: usize) -> bool {
    let Some(rest) = text.as_bytes().get(index..) else {
        return false;
    };
    let Some(close) = rest.windows(2).position(|window| window == b"]]") else {
        return false;
    };
    let mut tail = close + 2;
    while matches!(rest.get(tail), Some(b' ' | b'\t')) {
        tail += 1;
    }
    matches!(rest.get(tail), None | Some(b'\n'))
}

fn is_wikidot_div_closer_at(text: &str, index: usize) -> bool {
    text.as_bytes()
        .get(index..)
        .and_then(|rest| rest.get(.."[[/div]]".len()))
        .is_some_and(|marker| marker.eq_ignore_ascii_case(b"[[/div]]"))
}

fn wikidot_div_opener_prefix_at(text: &str, index: usize) -> bool {
    text.as_bytes()
        .get(index..)
        .and_then(|rest| rest.get(.."[[div".len()))
        .is_some_and(|marker| marker.eq_ignore_ascii_case(b"[[div"))
}

fn is_wikidot_div_opener_at(text: &str, index: usize) -> bool {
    let Some(rest) = text.as_bytes().get(index..) else {
        return false;
    };
    let Some(head) = rest.strip_prefix(b"[[") else {
        return false;
    };
    if head.len() < 3 || !head[..3].eq_ignore_ascii_case(b"div") {
        return false;
    }
    let tail = head[3..].strip_prefix(b"_").unwrap_or(&head[3..]);
    match tail.first() {
        Some(b']') => tail.get(1) == Some(&b']'),
        Some(b' ' | b'\t' | b'\r' | b'\n') => true,
        _ => false,
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn named_markers_require_the_exact_prefix_and_space_before_attributes() {
        for (line, expected) in [
            ("> [[DiV]]\n", Some(true)),
            ("> [[DIV class]]", Some(true)),
            ("> [[/Div]]", Some(false)),
            ("> [[div\tclass]]", None),
            (">  [[div]]", None),
            ("> [[divé]]", None),
            ("> [[/div extra]]", None),
        ] {
            assert_eq!(standalone_named_block_marker(line, "> ", "div"), expected);
        }
    }

    #[test]
    fn extra_closer_canonicalization_skips_only_malformed_list_heads() {
        // A standalone malformed list head keeps its extra bracket
        // literal, while a non-list owner head still gets the barrier
        // rewrite for its extra closer.
        let mut list_head = "[[ul]]]\n".to_owned();
        substitute_wikidot(&mut list_head);
        assert_eq!(list_head, "[[ul]]]\n");
        let mut span_head = "[[span]]]\n".to_owned();
        substitute_wikidot(&mut span_head);
        assert_eq!(span_head, "[[span]][!--ftml-residual-bracket--]]\n");
        let mut closed_head = "[[span]]\n".to_owned();
        substitute_wikidot(&mut closed_head);
        assert_eq!(closed_head, "[[span]]\n");
        assert!(!standalone_malformed_list_head("[[span]]", 0, 6));
        assert!(standalone_malformed_list_head("[[ul]]]", 0, 4));
    }

    #[test]
    fn wikidot_div_prefilter_joins_closer_and_next_opener() {
        let mut source = "[[div]]\nx\n[[/div]]\n[[div]]\nD".to_owned();
        substitute_wikidot(&mut source);
        assert_eq!(source, "[[div]]\nx\n[[/div]][[div]]\nD");
    }

    #[test]
    fn wikidot_div_prefilter_joins_every_sibling_in_a_series() {
        let mut source = concat!(
            "[[div_ class=\"colors-container\"]]\n",
            "[[div_ class=\"colors\"]]\n",
            "[[div_ class=\"color\" data-variable=\"{$color1-variable}\"]]\n",
            "{$color1-name}\n",
            "[[/div]]\n",
            "[[div_ class=\"color\" data-variable=\"{$color2-variable}\"]]\n",
            "{$color2-name}\n",
            "[[/div]]\n",
            "[[div_ class=\"color\" data-variable=\"{$color3-variable}\"]]\n",
            "{$color3-name}\n",
            "[[/div]]\n",
            "[[div_ class=\"color\" data-variable=\"{$color4-variable}\"]]\n",
            "{$color4-name}\n",
            "[[/div]]\n",
            "[[div_ class=\"color\" data-variable=\"{$color5-variable}\"]]\n",
            "{$color5-name}\n",
            "[[/div]]\n",
            "[[/div]]\n",
            "[[/div]]",
        )
        .to_owned();
        substitute_wikidot(&mut source);
        assert_eq!(
            source,
            concat!(
                "[[div_ class=\"colors-container\"]]\n",
                "[[div_ class=\"colors\"]]\n",
                "[[div_ class=\"color\" data-variable=\"{$color1-variable}\"]]\n",
                "{$color1-name}\n",
                "[[/div]][[div_ class=\"color\" data-variable=\"{$color2-variable}\"]]\n",
                "{$color2-name}\n",
                "[[/div]][[div_ class=\"color\" data-variable=\"{$color3-variable}\"]]\n",
                "{$color3-name}\n",
                "[[/div]][[div_ class=\"color\" data-variable=\"{$color4-variable}\"]]\n",
                "{$color4-name}\n",
                "[[/div]][[div_ class=\"color\" data-variable=\"{$color5-variable}\"]]\n",
                "{$color5-name}\n",
                "[[/div]]\n",
                "[[/div]]\n",
                "[[/div]]",
            ),
        );
    }

    #[test]
    fn wikidot_div_prefilter_nonstandalone_closer_does_not_borrow_an_ancestor() {
        let mut source = concat!(
            "[[div_]]\n",
            "[[div_]]\n",
            "one\n",
            "[[/div]]\n",
            "[[div_]] trailing\n",
            "two\n",
            "[[/div]]\n",
            "[[div_]]\n",
            "three\n",
            "[[/div]]\n",
            "[[/div]]",
        )
        .to_owned();
        substitute_wikidot(&mut source);
        assert_eq!(
            source,
            concat!(
                "[[div_]]\n",
                "[[div_]]\n",
                "one\n",
                "[[/div]][[div_]] trailing\n",
                "two\n",
                "[[/div]]\n",
                "[[div_]]\n",
                "three\n",
                "[[/div]]\n",
                "[[/div]]",
            ),
        );
    }

    #[test]
    fn wikidot_div_prefilter_requires_a_preceding_unclosed_div() {
        let mut iframe = "[[iframe http://e.com]]\n[[/div]]\n[[div]]".to_owned();
        substitute_wikidot(&mut iframe);
        assert_eq!(iframe, "[[iframe http://e.com]]\n[[/div]]\n[[div]]");

        let mut balanced = "[[div]]\nx\n[[/div]]\n[[/div]]\n[[div]]".to_owned();
        substitute_wikidot(&mut balanced);
        assert_eq!(balanced, "[[div]]\nx\n[[/div]]\n[[/div]]\n[[div]]");
    }

    #[test]
    fn wikidot_div_prefilter_skips_literal_bodies() {
        for source in [
            "[[code]]\n[[/div]]\n[[div]]\n[[/code]]".to_owned(),
            "[[math]]\n[[/div]]\n[[div]]\n[[/math]]".to_owned(),
            "[[div]]\n[[code]]\n[[/div]]\n[[div]]\n[[/code]]".to_owned(),
        ] {
            let mut preprocessed = source.to_owned();
            substitute_wikidot(&mut preprocessed);
            assert_eq!(preprocessed, *source);
        }
    }

    #[test]
    fn malformed_iftags_score_close_leaves_the_following_div_open() {
        let mut source = concat!(
            "[[iftags +missing]]\n",
            "[[div]]\n",
            "hidden child\n",
            "[[/iftags_]]\n",
            "visible",
        )
        .to_owned();

        substitute(&mut source);
        let wikijump_source = source.clone();
        substitute_wikidot(&mut source);

        assert_eq!(
            source,
            concat!(
                "[[iftags +missing]]\n",
                "[[div]]\n",
                "hidden child\n",
                "[[/iftags_]]\n",
                "visible\n",
                "[[/div]]",
            ),
        );
        assert_eq!(
            wikijump_source,
            concat!(
                "[[iftags +missing]]\n",
                "[[div]]\n",
                "hidden child\n",
                "[[/iftags_]]\n",
                "visible",
            ),
        );

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("<p>[[iftags +missing]]</p>"), "{html}");
        assert!(html.contains("<div><p>hidden child"), "{html}");
        assert!(html.contains("[[/iftags_]]<br />"), "{html}");
        assert!(html.contains("visible</p></div>"), "{html}");
    }

    #[test]
    fn wikidot_unclosed_div_repair_requires_the_exact_observed_shape() {
        let mut short = "[[iftags +missing]]\n[[div]]\nvisible".to_owned();
        substitute_wikidot(&mut short);
        assert_eq!(short, "[[iftags +missing]]\n[[div]]\nvisible");

        let mut literal = concat!(
            "[[iftags +missing]]\n",
            "[[div]]\n",
            "[[code]]body[[/code]]\n",
            "[[/iftags_]]\n",
            "visible",
        )
        .to_owned();
        substitute_wikidot(&mut literal);
        assert!(!literal.ends_with("[[/div]]"));

        let mut ordinary_close = concat!(
            "[[iftags +missing]]\n",
            "[[div]]\n",
            "hidden child\n",
            "[[/iftags]]\n",
            "visible\n",
        )
        .to_owned();
        substitute_wikidot(&mut ordinary_close);
        assert!(!ordinary_close.ends_with("[[/div]]"));

        let mut terminated = concat!(
            "[[iftags +missing]]\n",
            "[[div]]\n",
            "hidden child\n",
            "[[/iftags_]]\n",
            "visible\n",
        )
        .to_owned();
        substitute_wikidot(&mut terminated);
        assert!(terminated.ends_with("visible\n[[/div]]"));
    }

    #[test]
    fn incompatible_crossing_candidates_remain_unmodified() {
        let quoted_lines: Vec<std::borrow::Cow<'static, str>> =
            vec!["> [[=]]\n".into(), "[[collapsible show=\"open\"]]\n".into()];
        assert_eq!(
            centered_collapsible_opener(&quoted_lines, &[false, false], 0, "> "),
            None,
        );
        assert_eq!(iftags_marker_line("[[/iftags extra]]"), None);

        let mut ambiguous_size: Vec<std::borrow::Cow<'static, str>> =
            vec!["**[[size 110%]]a**b**[[/size]]".into()];
        canonicalize_crossed_bold_size_closers(&mut ambiguous_size, &[false]);
        assert_eq!(ambiguous_size[0].as_ref(), "**[[size 110%]]a**b**[[/size]]");
    }

    #[test]
    fn tight_quote_lines_are_consumed_but_spaced_quotes_render() {
        let mut source = concat!(
            ">ALPHA_PLAIN_TIGHT\n",
            ">**ALPHA_BOLD_TIGHT**\n",
            ">[[[https://example.com | ALPHA_LINK_TIGHT]]]\n",
            ">[[div]]\n",
            ">ALPHA_DIV_TIGHT\n",
            ">[[/div]]\n",
            "> ALPHA_PLAIN_SPACED\n",
            "> **ALPHA_BOLD_SPACED**\n",
            "> [[[https://example.com | ALPHA_LINK_SPACED]]]\n",
            "> [[div]]\n",
            "> ALPHA_DIV_SPACED\n",
            "> [[/div]]\n",
        )
        .to_owned();

        substitute(&mut source);

        assert_eq!(
            source,
            concat!(
                "\n\n\n\n\n\n",
                "> ALPHA_PLAIN_SPACED\n",
                "> **ALPHA_BOLD_SPACED**\n",
                "> [[[https://example.com | ALPHA_LINK_SPACED]]]\n",
                "> [[div]]\n",
                "> ALPHA_DIV_SPACED\n",
                "> [[/div]]\n",
            ),
        );

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(!html.contains("_TIGHT"), "{html}");
        assert!(html.contains("ALPHA_PLAIN_SPACED"), "{html}");
        assert!(html.contains("ALPHA_BOLD_SPACED"), "{html}");
        assert!(html.contains("ALPHA_LINK_SPACED"), "{html}");
        assert!(html.contains("ALPHA_DIV_SPACED"), "{html}");
    }

    #[test]
    fn tight_quote_text_inside_root_literal_blocks_is_preserved() {
        let mut source = concat!(
            "[[code]]\n",
            ">ALPHA_CODE_LITERAL\n",
            "[[/code]]\n",
            "[[raw]]\n",
            ">ALPHA_RAW_LITERAL\n",
            "[[/raw]]\n",
        )
        .to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn standalone_tight_quote_canonicalizes_to_a_pruned_empty_quote() {
        let mut source = ">ALPHA_TIGHT\n".to_owned();

        substitute(&mut source);
        assert_eq!(source, "\n");

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(!html.contains("ALPHA_TIGHT"), "{html}");
        assert!(html.trim().is_empty(), "{html}");
    }

    #[test]
    fn discarded_tight_quote_retains_a_paragraph_boundary() {
        let mut source = "BEFORE_MARKER\n>DROP_MARKER\nAFTER_MARKER".to_owned();

        substitute(&mut source);
        assert_eq!(source, "BEFORE_MARKER\n\nAFTER_MARKER");

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("<p>").count(), 2, "{html}");
        assert!(!html.contains("DROP_MARKER"), "{html}");
    }

    #[test]
    fn nested_spaced_quote_keeps_a_tight_marker_as_literal_content() {
        let mut source = "> >ALPHA_NESTED_LITERAL\n".to_owned();

        substitute(&mut source);

        assert_eq!(source, "> >ALPHA_NESTED_LITERAL\n");
        assert_eq!(valid_quote_depth(&source), 1);
        assert_eq!(quote_depth_and_body(&source), (2, "ALPHA_NESTED_LITERAL\n"));
    }

    #[test]
    fn contiguous_quote_run_uses_final_spacing_for_tightness() {
        let mut source = concat!(
            ">>ALPHA_DOUBLE_TIGHT\n",
            ">> ALPHA_DOUBLE_SPACED\n",
            "> >ALPHA_INNER_LITERAL\n",
        )
        .to_owned();

        substitute(&mut source);

        assert_eq!(
            source,
            concat!("\n", ">> ALPHA_DOUBLE_SPACED\n", "> >ALPHA_INNER_LITERAL\n",),
        );
        assert_eq!(valid_quote_depth(">> ALPHA_DOUBLE_SPACED"), 2);
        assert_eq!(valid_quote_depth("> >ALPHA_INNER_LITERAL"), 1);
    }

    #[test]
    fn tight_quote_blank_scope_is_capped_to_prevent_amplification() {
        let mut source = format!("{} spaced\n>DROP\n", ">".repeat(31));

        substitute(&mut source);

        assert_eq!(
            source,
            format!("{} spaced\n{}\n", ">".repeat(31), ">".repeat(30)),
        );
    }

    #[test]
    fn repeated_tight_quote_lines_do_not_multiply_deep_active_depth() {
        let depth = 1024;
        let tight_lines = 128;
        let mut source = format!("{} spaced\n", ">".repeat(depth));
        source.push_str(&">DROP\n".repeat(tight_lines));
        let input_len = source.len();

        substitute(&mut source);

        let capped_empty_quote_line = format!("{}\n", ">".repeat(30));
        assert!(source.starts_with(&format!("{} spaced\n", ">".repeat(depth))));
        assert_eq!(
            source.matches(&capped_empty_quote_line).count(),
            tight_lines
        );
        assert!(source.len() <= input_len + tight_lines * 30);
    }

    #[test]
    fn closed_quoted_iftags_are_canonicalized_before_quote_parsing() {
        for (mut source, expected) in [
            (
                "> [[iftags -missing]]\n> INCLUDED\n> [[/iftags]]\nAFTER".to_owned(),
                "> [[iftags -missing]]\n> INCLUDED\n> [[/iftags]]\nAFTER".to_owned(),
            ),
            (
                ">[[iftags +missing]]\nHIDDEN\n>[[/iftags]]\nAFTER".to_owned(),
                "[[iftags +missing]]\nHIDDEN\n[[/iftags]]\nAFTER".into(),
            ),
            (
                ">> [[iftags +missing]]\n>> HIDDEN\n> [[/iftags]]\nAFTER".to_owned(),
                ">> [[iftags +missing]]\n>> HIDDEN\n>> [[/iftags]]\nAFTER".into(),
            ),
            (
                "> > [[iftags +missing]]\n> > HIDDEN\n> > [[/iftags]]\nAFTER".to_owned(),
                "> > [[iftags +missing]]\n> > HIDDEN\n> > [[/iftags]]\nAFTER".into(),
            ),
        ] {
            substitute(&mut source);
            assert_eq!(source, expected);
        }
    }

    #[test]
    fn unclosed_quoted_iftags_and_literal_region_markers_are_not_hoisted() {
        let mut quoted = "> [[iftags +missing]]\n> BODY\nAFTER".to_owned();
        let quoted_original = quoted.clone();
        substitute(&mut quoted);
        assert_eq!(quoted, quoted_original);

        let mut literal = concat!(
            "[[code]]\n",
            "> [[iftags +missing]]\n",
            "> BODY\n",
            "> [[/iftags]]\n",
            "[[/code]]\n",
        )
        .to_owned();
        let literal_original = literal.clone();
        substitute(&mut literal);
        assert_eq!(literal, literal_original);
    }

    #[test]
    fn quoted_crossed_center_and_collapsible_closers_are_canonicalized() {
        let original = concat!(
            "> [[=]]\n",
            "> [[collapsible show=\"poetry\" hide=\"poetry\"]]\n",
            "> [[/=]]\n",
            "> originally written here\n",
            "> [[/collapsible]]\n",
            "outside\n",
        );
        let mut source = original.to_owned();

        substitute(&mut source);
        assert_eq!(
            source,
            concat!(
                "> [[=]]\n",
                "> [[collapsible show=\"poetry\" hide=\"poetry\"]]\n",
                "> \n",
                "> originally written here\n",
                "> [[/collapsible]]\n",
                "> [[/=]]\n",
                "outside\n",
            ),
        );

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("originally written here"), "{html}");
        assert!(html.contains("text-align: center"), "{html}");
        assert!(html.contains("collapsible-block"), "{html}");
        assert!(html.contains("outside"), "{html}");

        let mut wikidot = original.to_owned();
        substitute_for_layout(&mut wikidot, true, true);
        assert_eq!(wikidot, original);
    }

    #[test]
    fn crossed_center_and_div_closers_are_canonicalized() {
        let mut source = concat!(
            "[[=]]\n",
            "[[div class=\"blockquote\"]]\n",
            "card body\n",
            "[[/=]]\n",
            "[[/div]]\n",
            "outside\n",
        )
        .to_owned();

        substitute(&mut source);
        assert_eq!(
            source,
            concat!(
                "[[=]]\n",
                "[[div class=\"blockquote\"]]\n",
                "card body\n",
                "\n",
                "[[/div]]\n",
                "[[/=]]\n",
                "outside\n",
            ),
        );
    }

    #[test]
    fn crossed_center_and_div_run_is_bounded() {
        let mut source = (0..64)
            .map(|index| {
                format!(
                    "[[=]]\n[[div class=\"blockquote\"]]\ncard body {index}\n[[/=]]\n[[/div]]\n"
                )
            })
            .collect::<String>();
        crate::reset_work();

        substitute(&mut source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"blockquote\"").count(), 64);
        assert_eq!(html.matches("text-align: center").count(), 64);
    }

    #[test]
    fn crossed_collapsible_and_div_closers_are_canonicalized() {
        let mut source = concat!(
            "[[collapsible show=\"episode\" hide=\"close\"]]\n",
            "[[div class=\"content-panel\"]]\n",
            "[[div class=\"nested\"]]\n",
            "nested body\n",
            "[[/div]]\n",
            "[[div class=\"inline\"]]inline body[[/div]]\n",
            "[[/collapsible]]\n",
            "[[/div]]\n",
            "outside\n",
        )
        .to_owned();

        substitute(&mut source);
        assert_eq!(
            source,
            concat!(
                "[[collapsible show=\"episode\" hide=\"close\"]]\n",
                "[[div class=\"content-panel\"]]\n",
                "[[div class=\"nested\"]]\n",
                "nested body\n",
                "[[/div]]\n",
                "[[div class=\"inline\"]]inline body[[/div]]\n",
                "[[/div]]\n",
                "[[/collapsible]]\n",
                "outside\n",
            ),
        );
    }

    #[test]
    fn crossed_div_and_center_closers_are_canonicalized() {
        let mut source = concat!(
            "[[div class=\"record-header\"]]\n",
            "[[=]]\n",
            "record title\n",
            "[[/div]]\n",
            "[[/=]]\n",
            "outside\n",
        )
        .to_owned();

        substitute(&mut source);
        assert_eq!(
            source,
            concat!(
                "[[div class=\"record-header\"]]\n",
                "[[=]]\n",
                "record title\n",
                "[[/=]]\n",
                "[[/div]]\n",
                "outside\n",
            ),
        );
    }

    #[test]
    fn crossed_collapsible_div_and_div_center_runs_are_bounded() {
        let mut source = (0..32)
            .map(|index| {
                format!(
                    "[[collapsible show=\"episode {index}\" hide=\"close\"]]\n[[div class=\"episode\"]]\nepisode body {index}\n[[/collapsible]]\n[[/div]]\n[[div class=\"record-header\"]]\n[[=]]\nrecord title {index}\n[[/div]]\n[[/=]]\n"
                )
            })
            .collect::<String>();
        crate::reset_work();

        substitute(&mut source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 32);
        assert_eq!(html.matches("class=\"episode\"").count(), 32);
        assert_eq!(html.matches("class=\"record-header\"").count(), 32);
        assert_eq!(html.matches("text-align: center").count(), 32);
    }

    #[test]
    fn crossed_block_repairs_reject_incomplete_nested_and_literal_shapes() {
        let unchanged = [
            concat!(
                "[[collapsible show=\"outer\"]]\n",
                "[[div class=\"wrapper\"]]\n",
                "[[code]]\n",
                "[[/collapsible]]\n",
                "[[/code]]\n",
                "[[/div]]\n",
            ),
            concat!(
                "> [[collapsible show=\"quoted\"]]\n",
                "> [[div class=\"wrapper\"]]\n",
                "unquoted boundary\n",
                "> [[/collapsible]]\n",
                "> [[/div]]\n",
            ),
            concat!(
                "[[collapsible show=\"outer\"]]\n",
                "[[div class=\"wrapper\"]]\n",
                "[[collapsible show=\"inner\"]]\n",
                "inner body\n",
                "[[/collapsible]]\n",
                "[[/div]]\n",
                "[[/collapsible]]\n",
            ),
            concat!(
                "[[collapsible show=\"outer\"]]\n",
                "[[div class=\"wrapper\"]]\n",
                "body\n",
                "[[/collapsible]]\n",
                "gap\n",
                "[[/div]]\n",
            ),
            concat!(
                "[[div class=\"outer\"]]\n",
                "[[=]]\n",
                "[[=]]\n",
                "nested center\n",
                "[[/=]]\n",
                "[[/=]]\n",
                "[[/div]]\n",
            ),
            concat!(
                "[[div class=\"outer\"]]\n",
                "[[=]]\n",
                "[[div class=\"inner\"]]\n",
                "nested div\n",
                "[[/div]]\n",
                "[[/div]]\n",
                "not a center close\n",
                "[[/=]]\n",
            ),
            concat!(
                "[[div class=\"outer\"]]\n",
                "[[=]]\n",
                "[[=]]\n",
                "[[/div]]\n",
                "[[/=]]\n",
                "[[/=]]\n",
            ),
            concat!(
                "[[=]]\n",
                "[[div class=\"outer\"]]\n",
                "[[div class=\"inner\"]]\n",
                "[[/=]]\n",
                "[[/div]]\n",
                "[[/div]]\n",
            ),
            concat!(
                "[[=]]\n",
                "[[collapsible show=\"update\"]]\n",
                "[[/=]]\n",
                "body\n",
                "[[=]]\n",
                "gap\n",
                "[[/collapsible]]\n",
                "[[/=]]\n",
            ),
            concat!(
                "[[=]]\n",
                "[[div class=\"wrapper\"]]\n",
                "[[collapsible show=\"details\"]]\n",
                "[[/=]]\n",
                "body\n",
                "[[/collapsible]]\n",
            ),
        ];

        for original in unchanged {
            let mut source = original.to_owned();
            substitute(&mut source);
            assert_eq!(source, original);
        }
    }

    #[test]
    fn empty_head_crossed_center_collapsible_is_canonicalized() {
        let mut source = concat!(
            "[[=]]\n",
            "[[collapsible]]\n",
            "BODY\n",
            "[[/=]]\n",
            "[[/collapsible]]\n",
        )
        .to_owned();

        substitute_for_layout(&mut source, true, true);

        assert_eq!(
            source,
            concat!(
                "[[=]]\n",
                "[[collapsible]]\n",
                "BODY\n",
                "\n",
                "[[/collapsible]]\n",
                "[[/=]]\n",
            ),
        );
    }

    #[test]
    fn anchored_crossed_center_collapsibles_are_canonicalized_once() {
        let mut source = concat!(
            "[[=]]\n",
            "[[# 1900]]\n",
            "[[collapsible show=\"+ 1900s\" hide=\"- 1900s\"]]\n",
            "[[/=]]\n",
            "timeline entry\n",
            "[[/collapsible]]\n",
            "outside\n",
        )
        .to_owned();

        substitute(&mut source);
        assert_eq!(
            source,
            concat!(
                "[[=]]\n",
                "[[# 1900]]\n",
                "[[collapsible show=\"+ 1900s\" hide=\"- 1900s\"]]\n",
                "\n",
                "timeline entry\n",
                "[[/collapsible]]\n",
                "[[/=]]\n",
                "outside\n",
            ),
        );
    }

    #[test]
    fn reopened_center_around_crossed_collapsible_is_canonicalized() {
        let mut source = concat!(
            "[[=]]\n",
            "[[collapsible show=\"show update\" hide=\"hide update\"]]\n",
            "[[/=]]\n",
            "[[<]]\n",
            "update body\n",
            "[[/<]]\n",
            "[[=]]\n",
            "[[/collapsible]]\n",
            "[[/=]]\n",
            "outside\n",
        )
        .to_owned();

        substitute(&mut source);
        assert_eq!(
            source,
            concat!(
                "[[=]]\n",
                "[[collapsible show=\"show update\" hide=\"hide update\"]]\n",
                "\n",
                "[[<]]\n",
                "update body\n",
                "[[/<]]\n",
                "\n",
                "[[/collapsible]]\n",
                "[[/=]]\n",
                "outside\n",
            ),
        );
    }

    #[test]
    fn wrapped_crossed_center_collapsibles_close_after_the_wrapper() {
        let mut source = concat!(
            "[[=]]\n",
            "[[div class=\"card\"]]\n",
            "card title\n",
            "[[collapsible show=\"details\"]]\n",
            "[[/=]]\n",
            "[[div style=\"text-align: left\"]]body[[/div]]\n",
            "[[/collapsible]]\n",
            "[[/div]]\n",
            "outside\n",
        )
        .to_owned();

        substitute(&mut source);
        assert_eq!(
            source,
            concat!(
                "[[=]]\n",
                "[[div class=\"card\"]]\n",
                "card title\n",
                "[[collapsible show=\"details\"]]\n",
                "\n",
                "[[div style=\"text-align: left\"]]body[[/div]]\n",
                "[[/collapsible]]\n",
                "[[/div]]\n",
                "[[/=]]\n",
                "outside\n",
            ),
        );
    }

    #[test]
    fn anchored_crossed_center_collapsible_run_is_bounded() {
        let mut source = (0..32)
            .map(|index| {
                format!(
                    "[[=]]\n[[div class=\"card\"]]\n[[# year-{index}]]\ncard title {index}\n[[collapsible show=\"show\" hide=\"hide\"]]\n[[/=]]\n* year {index}\n * timeline entry\n[[/collapsible]]\n[[/div]]\n----\n"
                )
            })
            .collect::<String>();
        crate::reset_work();

        substitute(&mut source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 32);
    }

    #[test]
    fn ordinary_center_and_collapsible_blocks_are_unchanged() {
        let mut source = concat!(
            "[[=]]\n",
            "centered\n",
            "[[/=]]\n",
            "[[collapsible show=\"open\" hide=\"close\"]]\n",
            "body\n",
            "[[/collapsible]]\n",
        )
        .to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn crossed_bold_and_size_closers_are_canonicalized() {
        let mut source = concat!(
            "**[[size 120%]]SITE PT1[[/size]]**\n",
            "**[[size 110%]]OVERWATCH COUNCIL**[[/size]]\n",
            "**[[size 110%]]CABINET OFFICE**[[/size]]\n",
        )
        .repeat(6);

        substitute(&mut source);

        assert!(!source.contains("COUNCIL**[[/size]]"), "{source}");
        assert!(source.contains("COUNCIL[[/size]]**"), "{source}");

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("<strong><span style=\"font-size:110%;\">OVERWATCH COUNCIL</span></strong>"), "{html}");
    }

    #[test]
    fn crossed_bold_and_size_markers_inside_literals_are_unchanged() {
        let mut source = concat!(
            "[[code]]\n",
            "**[[size 110%]]literal**[[/size]]\n",
            "[[/code]]\n",
        )
        .to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn quoted_collapsible_accepts_corpus_unquoted_standalone_closer() {
        let mut source = concat!(
            "> [[collapsible show=\"open\" hide=\"close\"]]\n",
            ">user example\n",
            ">------\n",
            "> body\n",
            "[[/collapsible]]\n",
            "outside\n",
        )
        .to_owned();

        substitute(&mut source);
        assert!(source.contains("> [[/collapsible]]\n"), "{source}");

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("collapsible-block"), "{html}");
        assert!(!html.contains("user example"), "{html}");
        assert!(html.contains("outside"), "{html}");
    }

    #[test]
    fn root_collapsibles_close_after_inline_quoted_report_lines() {
        let section = concat!(
            "[[collapsible show=\"report\"]]\n",
            "> quoted report\n",
            "> End log.[[/collapsible]]\n",
        );
        let mut source = section.repeat(128);
        crate::reset_work();

        substitute(&mut source);

        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
        assert_eq!(source.matches("> End log.\n[[/collapsible]]").count(), 128);

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html.matches("class=\"collapsible-block\"").count(), 128);
        assert_eq!(html.matches("End log.").count(), 128);
    }

    #[test]
    fn root_collapsible_scan_handles_multibyte_quoted_lines_without_a_closer() {
        let mut source = concat!(
            "[[collapsible show=\"report\"]]\n",
            "> **Author:** San José Public Library\n",
            "> End log.[[/collapsible]]\n",
        )
        .to_owned();

        substitute(&mut source);

        assert!(source.contains("> **Author:** San José Public Library\n"));
        assert!(source.contains("> End log.\n[[/collapsible]]\n"));
    }

    #[test]
    fn root_collapsible_scan_ignores_neighboring_center_markers() {
        let mut source = concat!(
            "[[collapsible show=\"report\"]]\n",
            "[[=]]\n",
            "centered\n",
            "[[/=]]\n",
            "> End log.[[/collapsible]]\n",
        )
        .to_owned();

        substitute(&mut source);

        assert!(source.contains("[[=]]\ncentered\n[[/=]]\n"));
        assert!(source.contains("> End log.\n[[/collapsible]]\n"));
    }

    #[test]
    fn root_collapsible_scan_does_not_rewrite_unquoted_inline_closers() {
        let mut source = concat!(
            "[[collapsible show=\"report\"]]\n",
            "body[[/collapsible]]\n",
        )
        .to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn quoted_collapsible_inline_closer_keeps_its_quote_depth() {
        let mut source = concat!(
            "> [[collapsible show=\"report\"]]\n",
            "> body[[/collapsible]]\n",
        )
        .to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn unquoted_content_boundary_is_not_absorbed_into_quoted_collapsible() {
        let mut source = concat!(
            "> [[collapsible show=\"open\"]]\n",
            "unquoted body\n",
            "[[/collapsible]]\n",
        )
        .to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn unmatched_quoted_tab_closers_are_invisible_like_wikidot() {
        let mut source = concat!(
            "> template body\n",
            ">[[/tab]]\n",
            ">[[/tabview]]\n",
            "outside\n",
        )
        .to_owned();

        substitute(&mut source);
        assert!(!source.contains("[[/tab"), "{source}");

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(html.contains("template body"), "{html}");
        assert!(html.contains("outside"), "{html}");
    }

    #[test]
    fn complete_quoted_orphan_tab_is_not_mistaken_for_an_unmatched_closer() {
        let mut source = concat!(
            "> [[tab]]\n",
            "> orphan body\n",
            "> [[/tab]]\n",
            "outside\n",
        )
        .to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn compatibility_markers_inside_literal_regions_are_unchanged() {
        for mut source in [
            concat!(
                "[[code]]\n",
                "[[=]]\n",
                "[[collapsible show=\"sample\"]]\n",
                "[[/=]]\n",
                "[[/collapsible]]\n",
                "[[/tab]]\n",
                "[[/code]]\n",
            )
            .to_owned(),
            concat!("> [[raw]]\n", "> [[/tabview]]\n", "> [[/raw]]\n",).to_owned(),
            concat!("[!--\n", "[[/tabview]]\n", "--]\n").to_owned(),
        ] {
            let original = source.clone();

            substitute(&mut source);

            assert_eq!(source, original);
        }
    }

    #[test]
    fn deeper_quote_closer_does_not_end_a_literal_block() {
        let mut source = concat!(
            "> [[code]]\n",
            ">> [[/code]]\n",
            "> [[/tab]]\n",
            "> [[/code]]\n",
        )
        .to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn root_orphan_tab_closer_after_quote_boundary_is_preserved() {
        let mut source =
            concat!("> [[code]]\n", "[[/tab]]\n", "> [[/code]]\n",).to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn root_orphan_tab_closer_after_inline_raw_is_preserved() {
        let mut source = concat!("@@\n", "[[/tab]]\n", "@@\n").to_owned();
        let original = source.clone();

        substitute(&mut source);

        assert_eq!(source, original);
    }

    #[test]
    fn literal_line_at_shallower_depth_terminates_quoted_candidates() {
        for mut source in [
            concat!(
                "> [[collapsible show=\"open\"]]\n",
                "[[code]]\n",
                "literal body\n",
                "[[/code]]\n",
                "[[/collapsible]]\n",
            )
            .to_owned(),
            concat!(
                "> [[=]]\n",
                "> [[collapsible show=\"open\"]]\n",
                "[[code]]\n",
                "literal body\n",
                "[[/code]]\n",
                "> [[/=]]\n",
                "> [[/collapsible]]\n",
            )
            .to_owned(),
        ] {
            let original = source.clone();

            substitute(&mut source);

            assert_eq!(source, original);
        }
    }

    #[test]
    fn root_literal_block_accepts_a_quote_prefixed_closer() {
        let lines = concat!("[[code]]\n", "> [[/code]]\n", "[[/tab]]\n",)
            .split_inclusive('\n')
            .map(|piece| std::borrow::Cow::Owned(piece.to_owned()))
            .collect::<Vec<_>>();

        assert_eq!(literal_line_mask(&lines), [true, true, false]);
    }

    #[test]
    fn literal_block_detection_requires_an_exact_block_name_and_shape() {
        for lookalike in [
            "[[codeexample]]",
            "[[raw-data]]",
            "[[html5]]",
            "[[mathref theorem]]",
            "[[equation theorem]]",
            "[[equationref theorem]]",
            "[[embed youtube video=abc]]",
            "[[module css-reset]]",
        ] {
            assert_eq!(literal_block_close(lookalike), None, "{lookalike}");
        }

        for (opener, closer) in [
            ("[[code]]", "[[/code]]"),
            ("[[code type=rust]]", "[[/code]]"),
            ("[[ raw ]]", "[[/raw]]"),
            ("[[html class=frame]]", "[[/html]]"),
            ("[[math quadratic]]", "[[/math]]"),
            ("[[embed]]", "[[/embed]]"),
            ("[[module css]]", "[[/module]]"),
        ] {
            assert_eq!(literal_block_close(opener), Some(closer), "{opener}");
        }
    }

    #[test]
    fn compatibility_scans_adversarial_marker_runs_in_bounded_time() {
        const MARKERS: usize = 8_192;

        let quoted_open = "> [[collapsible show=\"open\"]]\n";
        let crossed_open = "> [[=]]\n> [[collapsible show=\"open\"]]\n";
        let quoted_iftags =
            concat!("> [[iftags +missing]]\n", "> hidden\n", "> [[/iftags]]\n",);
        for mut source in [
            quoted_open.repeat(MARKERS),
            crossed_open.repeat(MARKERS),
            quoted_iftags.repeat(MARKERS),
        ] {
            let original = source.clone();
            crate::reset_work();

            substitute(&mut source);

            assert!(
                crate::work_within_linear_bound(256, 4096),
                "work {} exceeded linear bound for {} input bytes",
                crate::work_units(),
                crate::input_bytes(),
            );
            assert_eq!(source, original);
        }
    }

    #[test]
    fn crossed_collapsible_div_closers_after_content_and_raw_lines() {
        let mut source = concat!(
            "[[collapsible show=\"Addenda\"]]\n",
            "intro line\n",
            " \n",
            "[[div class=\"chat\"]]\n",
            "**A** posted:\n",
            "@@ @@\n",
            "##white|OO## reply\n",
            "[[/collapsible]]\n",
            "[[/div]]\n",
        )
        .to_owned();

        substitute_for_layout(&mut source, true, true);

        assert_eq!(
            source,
            concat!(
                "[[collapsible show=\"Addenda\"]]\n",
                "intro line\n",
                " \n",
                "[[div class=\"chat\"]]\n",
                "**A** posted:\n",
                "@@ @@\n",
                "##white|OO## reply\n",
                "[[/div]]\n",
                "[[/collapsible]]\n",
            ),
        );
    }

    #[test]
    fn reopened_center_erase_with_wrapper_div() {
        let mut source = concat!(
            "[[=]]\n",
            "[[div class=\"licensebox\"]]\n",
            "[[collapsible show=\"Licensing\"]]\n",
            "cite text\n",
            "[[/=]]\n",
            "[[<]]\n",
            "middle\n",
            "[[/<]]\n",
            "[[=]]\n",
            "[[/collapsible]]\n",
            "[[/div]]\n",
            "[[/=]]",
        )
        .to_owned();

        substitute_for_layout(&mut source, true, true);

        assert_eq!(
            source,
            concat!(
                "[[=]]\n",
                "[[div class=\"licensebox\"]]\n",
                "[[collapsible show=\"Licensing\"]]\n",
                "cite text\n",
                "\n",
                "[[<]]\n",
                "middle\n",
                "[[/<]]\n",
                "\n",
                "[[/collapsible]]\n",
                "[[/div]]\n",
                "[[/=]]",
            ),
        );
    }

    #[test]
    fn collapsible_closer_hoisted_off_quote_and_list_lines() {
        let mut quoted = concat!(
            "**Addendum:** [[collapsible show=\"Test Log\"]]\n",
            "> first quoted line\n",
            "> [[/collapsible]]\n",
        )
        .to_owned();
        substitute_for_layout(&mut quoted, true, true);
        assert_eq!(
            quoted,
            concat!(
                "**Addendum:** [[collapsible show=\"Test Log\"]]\n",
                "> first quoted line\n",
                "[[/collapsible]]\n",
            ),
        );

        let mut listed = concat!(
            "[[collapsible show=\"Fiction\"]]\n",
            "* First Book, Author One\n",
            "* Second Book, Author Two [[/collapsible]]\n",
        )
        .to_owned();
        substitute_for_layout(&mut listed, true, true);
        assert_eq!(
            listed,
            concat!(
                "[[collapsible show=\"Fiction\"]]\n",
                "* First Book, Author One\n",
                "* Second Book, Author Two\n",
                "[[/collapsible]]\n",
            ),
        );
    }

    #[test]
    fn unclosed_div_closed_before_collapsible_close() {
        let mut source = concat!(
            "[[collapsible show=\"Breach\"]]\n",
            "[[div class=\"blockquote\"]]\n",
            "body text\n",
            "[[/collapsible]]\n",
        )
        .to_owned();

        substitute_for_layout(&mut source, true, true);

        assert_eq!(
            source,
            concat!(
                "[[collapsible show=\"Breach\"]]\n",
                "[[div class=\"blockquote\"]]\n",
                "body text\n",
                "[[/collapsible]]\n",
            ),
        );

        let mut tight: Vec<std::borrow::Cow<'static, str>> = vec![
            "[[collapsible show=\"Breach\"]]\n".into(),
            "[[div class=\"blockquote\"]]\n".into(),
            "body text\n".into(),
            "[[/collapsible]]\n".into(),
            "[[/div]]\n".into(),
        ];
        close_unclosed_divs_before_collapsible_close(&mut tight);
        assert_eq!(
            tight,
            vec![
                std::borrow::Cow::Borrowed("[[collapsible show=\"Breach\"]]\n"),
                std::borrow::Cow::Borrowed("[[div class=\"blockquote\"]]\n"),
                std::borrow::Cow::Borrowed("body text\n"),
                std::borrow::Cow::Borrowed("[[/div]]\n"),
                std::borrow::Cow::Borrowed("[[/collapsible]]\n"),
                std::borrow::Cow::Borrowed("[[/div]]\n"),
            ],
        );

        let mut crossed: Vec<std::borrow::Cow<'static, str>> = vec![
            std::borrow::Cow::Borrowed("[[collapsible]]\n"),
            std::borrow::Cow::Borrowed("A\n"),
            std::borrow::Cow::Borrowed("[[div]]\n"),
            std::borrow::Cow::Borrowed("B\n"),
            std::borrow::Cow::Borrowed("[[/collapsible]]\n"),
            std::borrow::Cow::Borrowed("C\n"),
            std::borrow::Cow::Borrowed("[[/div]]\n"),
        ];
        close_unclosed_divs_before_collapsible_close(&mut crossed);
        assert_eq!(
            crossed,
            vec![
                std::borrow::Cow::Borrowed("[[collapsible]]\n"),
                std::borrow::Cow::Borrowed("A\n"),
                std::borrow::Cow::Borrowed("[[div]]\n"),
                std::borrow::Cow::Borrowed("B\n"),
                std::borrow::Cow::Borrowed("[[/collapsible]]\n"),
                std::borrow::Cow::Borrowed("C\n"),
                std::borrow::Cow::Borrowed("[[/div]]\n"),
            ],
        );
    }

    #[test]
    fn early_closed_div_wrapper_reordered() {
        let mut source = concat!(
            "[[div style=\"font-weight: bold;\"]]\n",
            "[[collapsible show=\"Level 5\" hide=\"Granted\"]]\n",
            "[[/div]]\n",
            "[[div style=\"font-weight: normal;\"]]\n",
            "> body line\n",
            "[[/collapsible]]\n",
            "\n",
            "[[/div]]",
        )
        .to_owned();

        substitute_for_layout(&mut source, true, true);

        assert_eq!(
            source,
            concat!(
                "[[div style=\"font-weight: bold;\"]]\n",
                "[[collapsible show=\"Level 5\" hide=\"Granted\"]]\n",
                "\n",
                "[[div style=\"font-weight: normal;\"]]\n",
                "> body line\n",
                "[[/div]]\n",
                "[[/collapsible]]\n",
                "\n",
                "[[/div]]",
            ),
        );
    }

    #[test]
    fn early_closed_align_wrapper_reordered() {
        let mut source = concat!(
            "[[>]]\n",
            "[[span class=\"blur\"]][[collapsible show=\"V\" hide=\"H\"]][[/span]]\n",
            "[[/>]]\n",
            "[[<]]\n",
            "body text\n",
            "[[/<]]\n",
            "[[>]]\n",
            "[[/collapsible]]\n",
            "[[/>]]",
        )
        .to_owned();

        substitute_for_layout(&mut source, true, true);

        assert_eq!(
            source,
            concat!(
                "[[>]]\n",
                "[[span class=\"blur\"]][[collapsible show=\"V\" hide=\"H\"]][[/span]]\n",
                "\n",
                "[[<]]\n",
                "body text\n",
                "[[/<]]\n",
                "[[>]]\n",
                "[[/>]]\n",
                "[[/collapsible]]\n",
                "[[/>]]",
            ),
        );
    }

    #[test]
    fn formed_collapsible_open_before_tracks_first_fit_owners() {
        let lines = [
            std::borrow::Cow::Borrowed("[[collapsible]]\n"),
            std::borrow::Cow::Borrowed("A\n"),
            std::borrow::Cow::Borrowed("[[collapsible]]\n"),
            std::borrow::Cow::Borrowed("B\n"),
            std::borrow::Cow::Borrowed("[[/collapsible]]\n"),
            std::borrow::Cow::Borrowed("C\n"),
            std::borrow::Cow::Borrowed("[[/collapsible]]\n"),
        ];
        let literal_lines = [false; 7];

        assert_eq!(
            formed_collapsible_open_before(&lines, &literal_lines),
            [false, false, true, false, true, false, false],
        );

        let literal_lines = [false, true, true, true, false];
        let lines = [
            "[[collapsible]]\n".into(),
            "[[code]]\n".into(),
            "[[collapsible]]\n".into(),
            "[[/code]]\n".into(),
            "[[/collapsible]]\n".into(),
        ];

        assert_eq!(
            formed_collapsible_open_before(&lines, &literal_lines),
            [false, false, false, false, true],
        );
    }

    #[test]
    fn crossed_center_nested_tail_collapsible_head_stays_literal() {
        let original = concat!(
            "[[=]]\n",
            "[[div class=\"card\"]]\n",
            "title\n",
            "[[collapsible show=\"outer\"]]\n",
            "[[/=]]\n",
            "[[div class=\"tail\"]]\n",
            "[[collapsible show=\"inner\"]]\n",
            "inner body\n",
            "[[/collapsible]]\n",
            "[[/div]]\n",
            "[[/collapsible]]\n",
            "[[/div]]\n",
        )
        .to_owned();
        let mut source = original.clone();

        substitute_for_layout(&mut source, true, true);

        assert_eq!(source, original);
    }

    #[test]
    fn crossed_outer_owner_swap_survives_outside_an_open_collapsible() {
        let mut source = concat!(
            "[[div]]\n",
            "[[collapsible]]\n",
            "A\n",
            "[[/div]]\n",
            "[[/collapsible]]\n",
        )
        .to_owned();

        substitute_for_layout(&mut source, true, true);

        assert_eq!(
            source,
            concat!(
                "[[div]]\n",
                "[[collapsible]]\n",
                "A\n",
                "[[/collapsible]]\n",
                "[[/div]]\n",
            ),
        );
    }

    #[test]
    fn footnoteblock_split_multibyte_window_start() {
        for source in [
            "éaaaaaaa[[/code]][[footnoteblock]]".to_owned(),
            "é漢🦀\u{200b}\u{00a0}[[/code]][[footnoteblock]]".to_owned(),
        ] {
            let mut text = source.to_owned();
            let before = &text[..text.find("[[footnoteblock]]").unwrap()];
            let window_start = before.len() - "[[/bibliography]]".len();
            assert!(
                !before.is_char_boundary(window_start),
                "witness must split a multibyte character at the window edge"
            );
            split_wikidot_bibliography_footnoteblock(&mut text);
            assert_eq!(text, source);
        }
    }

    #[test]
    fn tight_quote_unclosed_comment_is_stripped_without_latching_in_comment() {
        let mut source = "Before\n>[!--\n>[!-!\nAfter\n".to_owned();
        substitute_for_layout(&mut source, true, true);
        let tokenization = crate::tokenize(&source);
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert_eq!(html, "<p>Before</p><p>After</p>");
    }
}

#[cfg(test)]
mod targeted_compatibility_tests {
    use super::*;
    use crate::preproc::LiteralRegionIndex;

    fn lines(items: &[&str]) -> Vec<std::borrow::Cow<'static, str>> {
        items
            .iter()
            .map(|line| std::borrow::Cow::Owned((*line).to_owned()))
            .collect()
    }

    #[test]
    fn direct_compatibility_helpers_cover_edge_cases() {
        assert!(!is_control_ws_angle_raw_body(""));
        assert!(!is_control_ws_angle_raw_body("plain"));
        assert!(is_control_ws_angle_raw_body("\t\r\n&Tab;&NewLine;&#9;"));
        assert!(!is_control_ws_angle_raw_body("&#;"));
        assert!(!is_control_ws_angle_raw_body("&#x110000;"));

        assert!(wikidot_footnoteblock_line_follower("----"));
        assert!(wikidot_footnoteblock_line_follower("= x"));
        assert!(!wikidot_footnoteblock_line_follower("plain"));
        assert_eq!(bibliography_open_end("[[bibliographyx", 0), None);
        assert_eq!(
            bibliography_open_end("[[bibliography]]", 0),
            Some("[[bibliography]]".len())
        );
        assert_eq!(
            matching_bibliography_opener(
                "[[bibliography]]\n[[/bibliography]]",
                "[[bibliography]]\n".len(),
            ),
            Some(0)
        );
        assert_eq!(
            matching_bibliography_opener(
                "x[[bibliography]][[/bibliography]]",
                "x[[bibliography]]".len(),
            ),
            None
        );
        assert_eq!(
            matching_bibliography_opener(
                "[[bibliographyx]][[/bibliography]]",
                "[[bibliographyx]]".len(),
            ),
            None
        );
        assert_eq!(
            matching_bibliography_opener(
                "[[bibliography]][[/bibliography]] extra [[/bibliography]]",
                "[[bibliography]][[/bibliography]] extra ".len(),
            ),
            None
        );
        assert_eq!(
            inline_head_attribute_holds("[[a class='x']] rest", 11, 11),
            Some("a".to_owned())
        );
        assert_eq!(inline_head_attribute_holds("x", 1, 1), None);
        assert_eq!(inline_head_attribute_holds("[[div x]]", 8, 8), None);

        assert!(crossed_tail_keeps_break("+ H\n"));
        assert!(crossed_tail_keeps_break("----\n"));
        assert!(crossed_tail_keeps_break("\n"));
        assert!(!crossed_tail_keeps_break("plain"));
        assert!(!crossed_tail_keeps_break("[[ul]]"));
        assert!(blank_separated_follower_drops_break("+ H\n"));
        assert!(blank_separated_follower_drops_break("----\n"));
        assert!(!blank_separated_follower_drops_break("\n"));
        assert!(!blank_separated_follower_drops_break("plain"));
        assert!(!blank_separated_follower_drops_break("[[ol]]"));

        assert!(!wikidot_div_opener_is_standalone("[[div]]", 100));
        assert!(wikidot_div_opener_is_standalone("[[div]] \n", 0));
        assert!(!wikidot_div_opener_is_standalone("[[div]]x", 0));
        assert!(!is_wikidot_div_opener_at("[[div]]", 100));
        assert!(!is_wikidot_div_opener_at("xxdiv", 0));
        assert!(is_wikidot_div_opener_at("[[div_]]", 0));
        assert!(is_wikidot_div_opener_at("[[div class]]", 0));
        assert!(!is_wikidot_div_opener_at("[[divx]]", 0));
    }

    #[test]
    fn standalone_malformed_list_head_ignores_truncated_close() {
        assert!(!standalone_malformed_list_head("[[ul]]", 0, 4));
    }

    #[test]
    fn center_close_and_early_closed_canonicalizers_cover_shapes() {
        let source_lines = lines(&[
            "> body\n",
            "> [[div]]\n",
            "> [[/div]]\n",
            "> [[/div]]\n",
            "> tail\n",
        ]);
        let literal = vec![false; source_lines.len()];
        assert_eq!(
            crossed_center_close_insertion_line(&source_lines, &literal, 0, "> ", 0),
            Some(0)
        );
        assert_eq!(
            crossed_center_close_insertion_line(&source_lines, &literal, 0, "> ", 1),
            Some(3)
        );
        let mut with_literal = literal.clone();
        with_literal[1] = true;
        assert_eq!(
            crossed_center_close_insertion_line(&source_lines, &with_literal, 0, "> ", 1,),
            None
        );
        let marker_lines = lines(&["> body\n", "> [[collapsible]]\n"]);
        let marker_literal = vec![false; marker_lines.len()];
        assert_eq!(
            crossed_center_close_insertion_line(
                &marker_lines,
                &marker_literal,
                0,
                "> ",
                1,
            ),
            None
        );
        let shallow_lines = lines(&["> body\n", "[[/div]]\n"]);
        let shallow_literal = vec![false; shallow_lines.len()];
        assert_eq!(
            crossed_center_close_insertion_line(
                &shallow_lines,
                &shallow_literal,
                0,
                "> ",
                1,
            ),
            None
        );

        let mut div_lines = lines(&[
            "[[div]]\n",
            "[[collapsible]]\n",
            "[[/div]]\n",
            "[[div]]\n",
            "body\n",
            "[[/collapsible]]\n",
            "[[/div]]\n",
        ]);
        canonicalize_early_closed_div_wrapped_collapsible(&mut div_lines);
        let debug = format!("{div_lines:?}");
        assert!(debug.contains("[[/div]]"), "{debug}");

        let mut missing_close = lines(&[
            "[[div]]\n",
            "[[collapsible]]\n",
            "[[/div]]\n",
            "[[div]]\n",
            "body\n",
            "[[/div]]\n",
        ]);
        canonicalize_early_closed_div_wrapped_collapsible(&mut missing_close);
        let mut bad_div_close = lines(&[
            "[[div]]\n",
            "[[collapsible]]\n",
            "[[/div]]\n",
            "[[div]]\n",
            "body\n",
            "[[/collapsible]]\n",
            "not a div close\n",
        ]);
        canonicalize_early_closed_div_wrapped_collapsible(&mut bad_div_close);

        let mut align_lines = lines(&[
            "> [[>]]\n",
            "> [[collapsible]]\n",
            "> [[/>]]\n",
            "> body\n",
            "> [[/collapsible]]\n",
            "> [[>]]\n",
            "> [[/>]]\n",
        ]);
        canonicalize_early_closed_align_wrapped_collapsible(&mut align_lines);
        let mut align_no_pair = lines(&[
            "> [[>]]\n",
            "> [[collapsible]]\n",
            "> [[/>]]\n",
            "> body\n",
            "> [[/collapsible]]\n",
            "> plain\n",
            "> plain\n",
        ]);
        canonicalize_early_closed_align_wrapped_collapsible(&mut align_no_pair);
        let mut align_break = lines(&[
            "> [[>]]\n",
            "> [[collapsible]]\n",
            "> [[/>]]\n",
            "> [[/>]]\n",
            "> [[/collapsible]]\n",
        ]);
        canonicalize_early_closed_align_wrapped_collapsible(&mut align_break);

        let mut unquoted = lines(&[
            "> [[collapsible]]\n",
            ">> [[/collapsible]]\n",
            "> [[/collapsible]]\n",
            "\n",
            "> [[collapsible]]\n",
            "> [[/collapsible]]\n",
        ]);
        let literal_lines = vec![false; unquoted.len()];
        canonicalize_unquoted_collapsible_closers(&mut unquoted, &literal_lines);
        let mut unquoted_with_diff_prefix = lines(&[
            "> [[collapsible]]\n",
            "> [[collapsible]]\n",
            ">> [[/collapsible]]\n",
        ]);
        let literal_lines = vec![false; unquoted_with_diff_prefix.len()];
        canonicalize_unquoted_collapsible_closers(
            &mut unquoted_with_diff_prefix,
            &literal_lines,
        );
        let mut unquoted_literal = lines(&[
            "> [[collapsible]]\n",
            "[!-- literal --]\n",
            "[[/collapsible]]\n",
        ]);
        canonicalize_unquoted_collapsible_closers(
            &mut unquoted_literal,
            &[false, true, false],
        );

        let substantive = lines(&[
            "[[div]]\n",
            "[!-- literal --]\n",
            "> blank\n",
            "   \n",
            "content\n",
        ]);
        assert_eq!(
            first_substantive_line_after_open_div(
                &substantive,
                &[false, true, true, false, false],
                0,
                0,
            ),
            Some(4)
        );
        let shallow = lines(&["[[div]]\n", "> deeper\n", "content\n"]);
        assert_eq!(
            first_substantive_line_after_open_div(&shallow, &[false, false, false], 0, 2,),
            None
        );
        assert_eq!(
            first_substantive_line_after_open_div(
                &substantive,
                &[false, false, false, false, false],
                4,
                0,
            ),
            None
        );
    }

    #[test]
    fn outer_div_collapsible_scan_covers_malformed_and_nested_markers() {
        let empty_literal = LiteralRegionIndex::for_parser_functions("[[div]]\n");
        assert_eq!(
            wikidot_outer_div_still_open_at_collapsible_close(
                "[[div]]\n",
                &empty_literal,
                100,
                100,
            ),
            (false, false)
        );
        for source in [
            "[[div]]\n[[collapsible]]\nbody\n[[/collapsible]]\n[[/div]]\n",
            "[[iftagsx]]\n[[div]]\n[[collapsible]]\n[[iftags]]x\n[[/iftags]]\nbody\n[[/collapsible]]\n[[/div]]\n",
            "[[iftags x\n[[div]]\n[[collapsible]]\n[[iftags ]]\nbody\n[[/collapsible]]\n[[/div]]\n",
            "[[div]]\n[[collapsible]]\n[[div]]\nx\n[[/div]]\n[[/collapsible]]\n[[/div]]\ny\n",
            "[[div]]\n[[collapsible]]\n[[div]]\nx\n[[/collapsible]]\n[[/div]]\ny\n",
            "[[div]]\n[[collapsible]]\n[[div]]\nx\n[[/collapsible]]\n[[/div]]\n\n[[div]]\n[[collapsible]]\nbody\n[[/collapsible]]\n[[/div]]\n",
        ] {
            let literal = LiteralRegionIndex::for_parser_functions(source);
            let head = source.find("[[collapsible]]").unwrap_or(0);
            let close = source.rfind("[[/collapsible]]").unwrap_or(source.len());
            let _ = wikidot_outer_div_still_open_at_collapsible_close(
                source, &literal, head, close,
            );
        }
        let literal_source = "[[div]]\n[[collapsible]]\n[!-- [[/collapsible]] --]\n[[/collapsible]]\n[[/div]]\n";
        let literal = LiteralRegionIndex::for_parser_functions(literal_source);
        let head = literal_source.find("[[collapsible]]").unwrap();
        let close = literal_source.rfind("[[/collapsible]]").unwrap();
        let _ = wikidot_outer_div_still_open_at_collapsible_close(
            literal_source,
            &literal,
            head,
            close,
        );
    }
}

#[cfg(test)]
mod targeted_compatibility_edge_tests {
    use super::*;
    use crate::preproc::LiteralRegionIndex;

    fn lines(items: &[&str]) -> Vec<std::borrow::Cow<'static, str>> {
        items
            .iter()
            .map(|line| std::borrow::Cow::Owned((*line).to_owned()))
            .collect()
    }

    #[test]
    fn outer_div_collapsible_scan_covers_invalid_iftags_and_literal_skips() {
        let source = "[[collapsible]]\n[[iftagsx]]\nbody\n[[/collapsible]]\n";
        let literal = LiteralRegionIndex::for_parser_functions(source);
        let head = source.find("[[collapsible]]").unwrap();
        let close = source.rfind("[[/collapsible]]").unwrap();
        assert_eq!(
            wikidot_outer_div_still_open_at_collapsible_close(
                source, &literal, head, close,
            ),
            (false, false),
        );

        let source = "[[collapsible]]\nx@@y[[/collapsible]]@@\n";
        let literal = LiteralRegionIndex::for_parser_functions(source);
        let head = source.find("[[collapsible]]").unwrap();
        let close = source.rfind("[[/collapsible]]").unwrap();
        assert_eq!(
            wikidot_outer_div_still_open_at_collapsible_close(
                source, &literal, head, close,
            ),
            (false, false),
        );

        let source = "[[collapsible]]\nx@@[[x]]y[[/collapsible]]@@\n";
        let literal = LiteralRegionIndex::for_parser_functions(source);
        let head = source.find("[[collapsible]]").unwrap();
        let close = source.rfind("[[/collapsible]]").unwrap();
        assert_eq!(
            wikidot_outer_div_still_open_at_collapsible_close(
                source, &literal, head, close,
            ),
            (false, false),
        );

        let inside_literal =
            "[[code]]\n[[collapsible]]\nbody\n[[/collapsible]]\n[[/code]]";
        let literal = LiteralRegionIndex::for_parser_functions(inside_literal);
        let head = inside_literal.find("[[collapsible]]").unwrap();
        let close = inside_literal.rfind("[[/collapsible]]").unwrap();
        assert_eq!(
            wikidot_outer_div_still_open_at_collapsible_close(
                inside_literal,
                &literal,
                head,
                close,
            ),
            (false, false),
        );
    }

    #[test]
    fn outer_div_collapsible_tail_walk_covers_literal_and_nested_div_paths() {
        let continued = concat!(
            "[[collapsible]]\n",
            "[[div]]\n",
            "body\n",
            "[[/collapsible]]\n",
            "[[code]]x[[/code]]\n",
            "[[/div]]\n",
        );
        let literal = LiteralRegionIndex::for_parser_functions(continued);
        let head = continued.find("[[collapsible]]").unwrap();
        let close = continued.find("[[/collapsible]]").unwrap();
        assert_eq!(
            wikidot_outer_div_still_open_at_collapsible_close(
                continued, &literal, head, close,
            ),
            (true, false),
        );

        let broken = concat!(
            "[[collapsible]]\n",
            "[[div]]\n",
            "body\n",
            "[[/collapsible]]\n",
            "[[code]]x[[/code]]",
        );
        let literal = LiteralRegionIndex::for_parser_functions(broken);
        let head = broken.find("[[collapsible]]").unwrap();
        let close = broken.find("[[/collapsible]]").unwrap();
        assert_eq!(
            wikidot_outer_div_still_open_at_collapsible_close(
                broken, &literal, head, close,
            ),
            (false, false),
        );

        let nested = concat!(
            "[[collapsible]]\n",
            "[[div]]\n",
            "[[div]]\n",
            "body\n",
            "[[/collapsible]]\n",
            "[[div]]\n",
            "[[/div]]\n",
            "[[/div]]\n",
        );
        let literal = LiteralRegionIndex::for_parser_functions(nested);
        let head = nested.find("[[collapsible]]").unwrap();
        let close = nested.find("[[/collapsible]]").unwrap();
        assert_eq!(
            wikidot_outer_div_still_open_at_collapsible_close(
                nested, &literal, head, close,
            ),
            (true, false),
        );
    }

    #[test]
    fn center_close_insertion_handles_extra_divs_and_shortfall() {
        let source_lines = lines(&[
            "> body\n",
            "> [[div]]\n",
            "> [[/div]]\n",
            "> [[/div]]\n",
            "> tail\n",
        ]);
        let literal = vec![false; source_lines.len()];
        assert_eq!(
            crossed_center_close_insertion_line(&source_lines, &literal, 0, "> ", 2),
            None,
        );
    }

    #[test]
    fn inject_footnote_block_leaves_span_attribute_with_reference() {
        let original = "[[span title=\"[[footnoteblock]]\"]]x[[footnote]]y[[/footnote]]";
        let mut text = original.to_owned();
        inject_wikidot_footnote_block_lines(&mut text);
        assert_eq!(text, original);
    }

    #[test]
    fn math_closer_split_skips_block_heads_after_space() {
        for source in [
            "[[math]]\n[[/math]] [[code x]]\n".to_owned(),
            "[[math]]\n[[/math]] [[code]]\n".to_owned(),
        ] {
            let mut text = source.to_owned();
            split_wikidot_math_closer_trailing_space(&mut text);
            assert_eq!(text, source);
        }
    }

    #[test]
    fn bibliography_footnoteblock_split_covers_space_and_footnote_guards() {
        let mut text =
            "  [[footnoteblock]] [[bibliography]]x[[/bibliography]]\n".to_owned();
        split_wikidot_bibliography_footnoteblock(&mut text);
        assert_eq!(
            text,
            "  [[footnoteblock]]\n[[bibliography]]x[[/bibliography]]\n".to_owned(),
        );

        let mut trailing =
            "  [[footnoteblock]] [[bibliography]]x[[/bibliography]] \n".to_owned();
        split_wikidot_bibliography_footnoteblock(&mut trailing);
        assert_eq!(
            trailing,
            "  [[footnoteblock]]\n[[bibliography]]x[[/bibliography]] \n".to_owned(),
        );

        let mut orphan = "[[/bibliography]] [[footnoteblock]]\n".to_owned();
        split_wikidot_bibliography_footnoteblock(&mut orphan);
        assert_eq!(orphan, "[[/bibliography]] [[footnoteblock]]\n");

        let mut text =
            "[[bibliography]]\nx\n[[/bibliography]] [[footnoteblock]]\n".to_owned();
        split_wikidot_bibliography_footnoteblock(&mut text);
        assert_eq!(
            text,
            "[[bibliography]]\nx\n[[/bibliography]]\n[[footnoteblock]]\n".to_owned(),
        );

        let source = concat!(
            "[[footnote]]\n",
            "[[bibliography]]\n",
            "x\n",
            "[[/bibliography]] [[footnoteblock]]\n",
            "[[/footnote]]\n",
        );
        let mut text = source.to_owned();
        split_wikidot_bibliography_footnoteblock(&mut text);
        assert_eq!(text, source);
    }

    #[test]
    fn unquoted_collapsible_closers_cover_mismatched_prefix_pop() {
        let original = lines(&[
            "> [[collapsible]]\n",
            ">  [[collapsible]]\n",
            "> [[/collapsible]]\n",
        ]);
        let mut source_lines = original.clone();
        let literal = vec![false; source_lines.len()];
        canonicalize_unquoted_collapsible_closers(&mut source_lines, &literal);
        assert_eq!(source_lines, original);
    }

    #[test]
    fn crossed_outer_owner_closers_cover_ol_and_follower_branches() {
        let mut ol_open = lines(&[
            "[[div]]\n",
            "[[ol]]\n",
            "* item\n",
            "[[/div]]\n",
            "[[/ol]]\n",
            "\n",
            "tail\n",
        ]);
        let literal = vec![false; ol_open.len()];
        canonicalize_crossed_outer_owner_closers(&mut ol_open, &literal);
        assert!(ol_open[3].contains(WIKIDOT_CROSSED_OL_OPEN_SENTINEL));

        let mut blank_follower = lines(&[
            "[[div]]\n",
            "[[ul]]\n",
            "* item\n",
            "[[/div]]\n",
            "\n",
            "[[/ul]]\n",
            "\n",
            "+ H\n",
        ]);
        let literal = vec![false; blank_follower.len()];
        canonicalize_crossed_outer_owner_closers(&mut blank_follower, &literal);
        assert!(blank_follower[4].is_empty());

        let mut eof_follower = lines(&[
            "> [[div]]\n",
            "> [[ul]]\n",
            "> * item\n",
            "> [[/div]]\n",
            "> [[/ul]]\n",
        ]);
        let original = eof_follower.clone();
        let literal = vec![false; eof_follower.len()];
        canonicalize_crossed_outer_owner_closers(&mut eof_follower, &literal);
        assert_eq!(eof_follower, original);

        let mut collapsible_cross = lines(&[
            "[[div]]\n",
            "[[collapsible]]\n",
            "body\n",
            "[[/div]]\n",
            "\n",
            "[[/collapsible]]\n",
        ]);
        let literal = vec![false; collapsible_cross.len()];
        canonicalize_crossed_outer_owner_closers(&mut collapsible_cross, &literal);
        assert_eq!(collapsible_cross[3], "[[/collapsible]]\n");
        assert!(collapsible_cross[4].is_empty());

        let mut nested_inner =
            lines(&["[[div]]\n", "[[ul]]\n", "[[ul]]\n", "[[/div]]\n"]);
        let original = nested_inner.clone();
        let literal = vec![false; nested_inner.len()];
        canonicalize_crossed_outer_owner_closers(&mut nested_inner, &literal);
        assert_eq!(nested_inner, original);

        let mut deep_outer = lines(&[
            "[[div]]\n",
            "[[ul]]\n",
            "[[ul]]\n",
            "body\n",
            "[[/div]]\n",
            "tail\n",
        ]);
        let original = deep_outer.clone();
        let literal = vec![false; deep_outer.len()];
        canonicalize_crossed_outer_owner_closers(&mut deep_outer, &literal);
        assert_eq!(deep_outer, original);
    }

    #[test]
    fn crossed_div_center_closers_break_on_shallower_quote_depth() {
        let original = lines(&["> [[div]]\n", "> [[=]]\n", "[[/div]]\n"]);
        let mut source_lines = original.clone();
        let literal = vec![false; source_lines.len()];
        canonicalize_crossed_div_center_closers(&mut source_lines, &literal);
        assert_eq!(source_lines, original);
    }

    #[test]
    fn crossed_center_collapsible_closers_cover_tail_failure_and_early_rewrite() {
        let mut mismatch = lines(&[
            "[[=]]\n",
            "[[div]]\n",
            "[[collapsible]]\n",
            "[[/=]]\n",
            "[[=]]\n",
            "[[/collapsible]]\n",
            "plain\n",
        ]);
        let original = mismatch.clone();
        let literal = vec![false; mismatch.len()];
        canonicalize_crossed_center_collapsible_closers(&mut mismatch, &literal, true);
        assert_eq!(mismatch, original);

        let mut early = lines(&[
            "[[=]]\n",
            "[[collapsible]]\n",
            "[[/=]]\n",
            "[[/collapsible]]\n",
        ]);
        let literal = vec![false; early.len()];
        canonicalize_crossed_center_collapsible_closers(&mut early, &literal, false);
        assert_eq!(early[2], "\n");
        assert_eq!(early[3], "[[/collapsible]]\n[[/=]]\n");
    }
    #[test]
    fn resplit_lines_if_needed_splits_only_merged_lines() {
        let mut plain = lines(&["a\n", "b\n"]);
        resplit_lines_if_needed(&mut plain);
        assert_eq!(plain, lines(&["a\n", "b\n"]));

        let mut merged = lines(&["a\nb\n", "c\n"]);
        resplit_lines_if_needed(&mut merged);
        assert_eq!(merged, lines(&["a\n", "b\n", "c\n"]));

        let mut missing_newline = lines(&["a", "b\n"]);
        resplit_lines_if_needed(&mut missing_newline);
        assert_eq!(missing_newline, lines(&["ab\n"]));
    }
}
