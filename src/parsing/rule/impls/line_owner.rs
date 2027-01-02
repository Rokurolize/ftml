use super::block::blocks::{
    BLOCK_ALIGN_CENTER, BLOCK_ALIGN_JUSTIFY, BLOCK_ALIGN_LEFT, BLOCK_ALIGN_RIGHT,
    BLOCK_COLLAPSIBLE, BLOCK_DIV, BLOCK_NOTE, CollapsibleHead, parse_collapsible_head,
    wikidot_div_head_attributes,
};
use super::block::{BlockBodyStart, BlockRule};
use super::prelude::*;
use super::{RULE_LIST, RULE_PAGE};
use crate::parsing::collect::{collect_consume_keep_split, consume_valid_comment};
use crate::parsing::paragraph::gather_paragraphs;
use crate::tree::{
    Alignment, AttributeMap, Container, ContainerType, ListItem, ListType,
    PartialElement, WIKIDOT_IMPLIED_LIST_MARKER,
};
use std::borrow::Cow;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum LineOwner {
    Quote { depth: usize },
    List { depth: usize, ltype: ListType },
    DefinitionList,
}

#[derive(Debug)]
pub(crate) struct LostOwnerBlock<'t> {
    pub control: Option<Element<'t>>,
    pub body: Vec<Element<'t>>,
    pub errors: Vec<ParseError>,
    pub append_unquoted_close_break: bool,
    pub hoisted_list: bool,
    pub sibling_hoisted: bool,
    /// Unowned dissolution (item 65c): dissolved inner-list items emitted as
    /// run items at the given (depth, ltype) instead of as escaped/fused body.
    pub dissolved_run_items: Option<Vec<(usize, ListType, Vec<Element<'t>>)>>,
}

enum BlockHead<'t> {
    Div(AttributeMap<'t>),
    Align(Alignment),
    Collapsible(CollapsibleHead<'t>),
    Note,
}

pub(crate) fn try_consume_lost_owner_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    owner: LineOwner,
) -> Result<Option<LostOwnerBlock<'t>>, ParseError> {
    if parser.current().token != Token::LeftBlock {
        return Ok(None);
    }

    let state = parser.get_mutable_state();
    let mut candidate = parser.clone();
    let result = parse_lost_owner_block(&mut candidate, owner);
    match result {
        Ok(Some(block)) => {
            parser.update(&candidate);
            Ok(Some(block))
        }
        Ok(None) | Err(_) => {
            parser.reset_mutable_state(state);
            Ok(None)
        }
    }
}

pub(crate) fn try_consume_definition_list_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<Option<Vec<Element<'t>>>, ParseError> {
    if !parser.settings().layout.legacy()
        || !parser.start_of_line()
        || parser.current().token != Token::Colon
    {
        return Ok(None);
    }

    let state = parser.get_mutable_state();
    let mut candidate = parser.clone();
    let parsed: Result<Option<Vec<Element<'t>>>, ParseError> = (|| {
        candidate.step()?;
        if candidate.current().token != Token::Whitespace {
            return Ok(None);
        }
        candidate.step()?;
        let Some(lost) =
            parse_lost_owner_block(&mut candidate, LineOwner::DefinitionList)?
        else {
            return Ok(None);
        };
        Ok(Some(lost.body))
    })();

    match parsed {
        Ok(Some(body)) => {
            parser.update(&candidate);
            Ok(Some(body))
        }
        Ok(None) | Err(_) => {
            parser.reset_mutable_state(state);
            Ok(None)
        }
    }
}

pub(crate) fn try_consume_literal_list_alignment<'r, 't>(
    parser: &mut Parser<'r, 't>,
    depth: usize,
    ltype: ListType,
) -> Result<Option<Element<'t>>, ParseError> {
    if parser.current().token != Token::LeftBlock {
        return Ok(None);
    }

    let state = parser.get_mutable_state();
    let mut candidate = parser.clone();
    let opener_start = candidate.current().span_start();
    let parsed: Result<Option<Element<'t>>, ParseError> = (|| {
        let crate::parsing::rule::impls::block::BlockHeadName {
            name,
            in_head,
            had_segment: segment,
        } = candidate.get_block_name(false)?;
        let Some((block_rule, _, close_name)) = alignment_rule(&name) else {
            return Ok(None);
        };
        if !candidate.head_word_is_actionable(
            &name,
            matches!(name, Cow::Borrowed(_)),
            segment,
        ) {
            return Ok(None);
        }
        candidate.set_block(block_rule);
        let body_start = candidate.get_head_none_with_body_start(block_rule, in_head)?;
        if body_start != BlockBodyStart::NextPhysicalLine {
            return Ok(None);
        }
        if !first_matching_close_is_unprefixed(&candidate, close_name, depth, ltype) {
            return Ok(None);
        }

        let source = candidate.full_text().inner();
        let line_end = source[opener_start..]
            .find('\n')
            .map_or(source.len(), |offset| opener_start + offset);
        Ok(Some(text!(&source[opener_start..line_end])))
    })();

    match parsed {
        Ok(Some(literal)) => {
            parser.update(&candidate);
            Ok(Some(literal))
        }
        Ok(None) | Err(_) => {
            parser.reset_mutable_state(state);
            Ok(None)
        }
    }
}

fn first_matching_close_is_unprefixed(
    parser: &Parser<'_, '_>,
    close_name: &str,
    depth: usize,
    ltype: ListType,
) -> bool {
    let marker = match ltype {
        ListType::Bullet => '*',
        ListType::Numbered => '#',
        ListType::Generic => return false,
    };
    let source = &parser.full_text().inner()[parser.current().span_start()..];
    for line in source.lines() {
        crate::work::record_work(1);
        let line = line.trim_end_matches([' ', '\t', '\r']);
        if line_matches_close(line, close_name) {
            return true;
        }
        let Some(body) = line.get(depth..).filter(|_| {
            line.as_bytes()[..depth]
                .iter()
                .all(|byte| matches!(byte, b' ' | b'\t'))
        }) else {
            continue;
        };
        let Some(body) = body.strip_prefix(marker) else {
            continue;
        };
        let body = body.trim_start_matches([' ', '\t']);
        if line_matches_close(body, close_name) {
            return false;
        }
    }
    false
}

fn is_deep_marker_line(line: &str) -> bool {
    let mut depth = 0usize;
    let mut rest = line.trim_start_matches([' ', '\t']);
    while let Some(first) = rest.bytes().next() {
        crate::work::record_work(1);
        if first != b'*' && first != b'#' {
            break;
        }
        let run = rest.bytes().take_while(|byte| *byte == first).count();
        let after = &rest[run..];
        if !(after.is_empty() || after.starts_with(char::is_whitespace)) {
            break;
        }
        depth += run;
        rest = after.trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            break;
        }
    }
    depth >= 2
}

#[cfg(test)]
pub(crate) fn body_has_deep_marker(
    source: &str,
    from_byte: usize,
    to_byte: usize,
) -> bool {
    let from = from_byte.min(source.len());
    let to = to_byte.min(source.len());
    if from >= to {
        return false;
    }
    let mut pos = source[..from].rfind('\n').map_or(0, |offset| offset + 1);
    while let Some(rel_end) = source[pos..to].find('\n') {
        crate::work::record_work(1);
        let line = &source[pos..pos + rel_end];
        if is_deep_marker_line(line.trim()) {
            return true;
        }
        pos += rel_end + 1;
    }
    is_deep_marker_line(source[pos..to].trim())
}

/// The byte of the first `[[/li]]` closer that stands alone on its line
/// (case-insensitive, surrounding whitespace allowed) at or after `from_byte`.
/// Item-line closers (`* [[/li]]`) do not qualify: live allocates an
/// explicit item's body to the first own-line close (or to nothing), never
/// to an item-line close, so the lihoist p6 formation-vs-literal gate must
/// use the same bound. A closer later on a lead line (e.g. `[[/li]] zzzz`)
/// also does not qualify.
#[cfg(test)]
pub(crate) fn own_line_li_close_after(source: &str, from_byte: usize) -> Option<usize> {
    let from_byte = from_byte.min(source.len());
    let mut line_start = source[..from_byte]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let mut pos = from_byte;
    while pos < source.len() {
        crate::work::record_work(1);
        let line_end = source[pos..]
            .find('\n')
            .map_or(source.len(), |offset| pos + offset);
        let raw = &source[line_start..line_end];
        let trimmed = raw.trim_matches([' ', '\t']);
        if trimmed.eq_ignore_ascii_case("[[/li]]") {
            let lead = raw.len() - raw.trim_start_matches([' ', '\t']).len();
            return Some(line_start + lead);
        }
        pos = line_end + 1;
        line_start = pos;
    }
    None
}

/// Per-parse table of the lines that consist solely of an `[[/li]]`
/// closer: `(line_start, closer_byte)` pairs in document order, where
/// `closer_byte` is the position of the `[` after any leading blanks.
/// Built once from the full source so that repeated
/// `own_line_li_close_after` queries (one per list head inside an li
/// body) stop rescanning the same lines.
pub(crate) fn own_line_li_close_table(source: &str) -> Vec<(usize, usize)> {
    let mut table = Vec::new();
    let mut line_start = 0usize;
    for chunk in source.split_inclusive('\n') {
        crate::work::record_work(1);
        let raw = chunk.strip_suffix('\n').unwrap_or(chunk);
        let trimmed = raw.trim_matches([' ', '\t']);
        if trimmed.eq_ignore_ascii_case("[[/li]]") {
            let lead = raw.len() - raw.trim_start_matches([' ', '\t']).len();
            table.push((line_start, line_start + lead));
        }
        line_start += chunk.len();
    }
    table
}

/// Table-backed equivalent of `own_line_li_close_after`: the first
/// own-line `[[/li]]` on or after the line containing `from_byte`.
pub(crate) fn own_line_li_close_after_in_table(
    table: &[(usize, usize)],
    source: &str,
    from_byte: usize,
) -> Option<usize> {
    let from_byte = from_byte.min(source.len());
    if from_byte >= source.len() {
        // The scan's loop never runs at end of input, not even for a
        // closer on the final line.
        return None;
    }
    let line_start = source[..from_byte]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let index = table.partition_point(|(start, _)| *start < line_start);
    table.get(index).map(|(_, closer)| *closer)
}

/// Per-parse table of the start bytes of every deep-marker line in the
/// source (see `is_deep_marker_line`), in document order. Built once so
/// that repeated `body_has_deep_marker` queries (one per list head
/// inside an li body) stop rescanning the same lines.
pub(crate) fn deep_marker_line_table(source: &str) -> Vec<usize> {
    let mut table = Vec::new();
    let mut line_start = 0usize;
    for chunk in source.split_inclusive('\n') {
        crate::work::record_work(1);
        let raw = chunk.strip_suffix('\n').unwrap_or(chunk);
        if is_deep_marker_line(raw.trim()) {
            table.push(line_start);
        }
        line_start += chunk.len();
    }
    table
}

/// Table-backed equivalent of `body_has_deep_marker`. Lines that end
/// before `to_byte` are answered from the table; the one segment the
/// scan can cut short (the text between the last line start and
/// `to_byte`) is classified directly, exactly as the scan's final
/// segment is.
pub(crate) fn body_has_deep_marker_in_table(
    table: &[usize],
    source: &str,
    from_byte: usize,
    to_byte: usize,
) -> bool {
    let from = from_byte.min(source.len());
    let to = to_byte.min(source.len());
    if from >= to {
        return false;
    }
    let first_line = source[..from].rfind('\n').map_or(0, |offset| offset + 1);
    let final_start = if source.as_bytes()[to - 1] == b'\n' {
        to
    } else {
        source[..to].rfind('\n').map_or(0, |offset| offset + 1)
    };
    let index = table.partition_point(|start| *start < first_line);
    if table.get(index).is_some_and(|start| *start < final_start) {
        return true;
    }
    is_deep_marker_line(source[final_start..to].trim())
}

/// Classification of the physical line IMMEDIATELY after an enclosing
/// list's own-line closer (BRIEF-F7R83 (c) probes muse-probe-f7r-* /
/// f7r2-* / f7r3-* / f7r4-*, extended by BRIEF-RM83 shape 4 probes
/// muse-probe-rm83-fda*).
///
/// The follower decides two independent things:
///   * whether the list's items paragraph-wrap their post-heading chunk
///     (`wraps`: plain text, inline content, a stray block closer, an
///     unformed/paired code/math/align/blockquote block, or a blank line);
///   * whether it also suppresses the ENCLOSING-FRAME wrap
///     (`suppresses_frame`: only a formed flat-pair head, a heading line,
///     or `----`; a list head suppresses only the follower wrap, and EOF
///     suppresses nothing).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WikidotListFollower {
    Wrap,
    Quote,
    Eof,
    Heading,
    Hr,
    ListHead,
    FormedFlatHead,
}

impl WikidotListFollower {
    pub(crate) fn wraps(self) -> bool {
        matches!(self, Self::Wrap | Self::Quote)
    }

    /// Whether the follower also suppresses the enclosing-frame wrap
    /// (BRIEF-RM83 shape 4: a formed flat-pair head / heading / `----`
    /// right after the enclosing list's closer keeps the item's trailing
    /// run bare even when a flat-pair frame spans the item).
    pub(crate) fn suppresses_frame(self) -> bool {
        matches!(self, Self::Heading | Self::Hr | Self::FormedFlatHead)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WikidotAnchorFollower {
    EndOfInput,
    InlineRun { blank: bool },
    CodeBlock { blank: bool },
    MathBlock { blank: bool },
    ListHead { blank: bool },
    BlockKeep,
    BlockBlank { blank: bool },
    TableBlank,
}

impl WikidotAnchorFollower {
    pub(crate) fn wraps(self) -> bool {
        !matches!(self, Self::EndOfInput | Self::BlockKeep | Self::TableBlank)
    }
}

pub(crate) fn deep_formation_in_source(source: &str) -> bool {
    source.lines().any(|line| {
        let trimmed = line.trim_start_matches([' ', '\t', '>']);
        let Some(rest) = trimmed
            .strip_prefix('*')
            .or_else(|| trimmed.strip_prefix('#'))
        else {
            return false;
        };
        let rest = rest.trim_start_matches([' ', '\t']).to_ascii_lowercase();
        rest.starts_with("[[ul")
            || rest.starts_with("[[ol")
            || rest.starts_with("[[li")
            || rest.starts_with("[[/ul")
            || rest.starts_with("[[/ol")
            || rest.starts_with("[[/li")
    })
}

pub(crate) fn strict_item_marker_line(source: &str) -> bool {
    source.lines().any(|line| {
        let trimmed = line.trim_start_matches([' ', '\t', '>']);
        let mut chars = trimmed.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !matches!(first, '*' | '#' | '-') {
            return false;
        }
        let after_marker = &trimmed[first.len_utf8()..];
        if !after_marker.starts_with([' ', '\t']) {
            return false;
        }
        let low = after_marker
            .trim_start_matches([' ', '\t'])
            .to_ascii_lowercase();
        if low.starts_with("[[") {
            let Some(head_end) = low.find("]]") else {
                return false;
            };
            let after = &low[head_end + 2..];
            return after.bytes().any(|byte| !matches!(byte, b' ' | b'\t'));
        }
        !low.is_empty() && !low.starts_with('#') && !low.starts_with('*')
    })
}

pub(crate) fn wikidot_anchor_follower_kind(
    source: &str,
    from_byte: usize,
) -> Option<WikidotAnchorFollower> {
    let from_byte = from_byte.min(source.len());
    let line_start = source[..from_byte]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let mut depth = 1usize;
    let mut pos = line_start;
    while pos < source.len() {
        crate::work::record_work(1);
        let line_end = source[pos..]
            .find('\n')
            .map_or(source.len(), |offset| pos + offset);
        let raw = &source[pos..line_end];
        let lower = raw.to_ascii_lowercase();
        let opens = lower.matches("[[ul]]").count() + lower.matches("[[ol]]").count();
        let closes = lower.matches("[[/ul]]").count() + lower.matches("[[/ol]]").count();
        depth += opens;
        depth = depth.saturating_sub(closes);
        if depth == 0 {
            return Some(wikidot_anchor_follower_after_close(
                source,
                line_end.saturating_add(1),
                false,
                false,
            ));
        }
        pos = line_end + 1;
    }
    None
}

pub(crate) fn wikidot_anchor_follower_after_close(
    source: &str,
    after_close: usize,
    gap_has_blank: bool,
    closer_newline_at_pos: bool,
) -> WikidotAnchorFollower {
    let mut pos = after_close.min(source.len());
    let mut blank = usize::from(gap_has_blank);
    if gap_has_blank {
        let line_end = source[pos..]
            .find('\n')
            .map_or(source.len(), |offset| pos + offset);
        pos = if line_end >= source.len() {
            source.len()
        } else {
            line_end + 1
        };
    } else if closer_newline_at_pos && source.as_bytes().get(pos) == Some(&b'\n') {
        pos += 1;
    }
    loop {
        if pos >= source.len() {
            return WikidotAnchorFollower::EndOfInput;
        }
        let line_end = source[pos..]
            .find('\n')
            .map_or(source.len(), |offset| pos + offset);
        let raw = &source[pos..line_end];
        let trimmed = raw.trim_matches([' ', '\t', '\r']);
        if trimmed.is_empty() {
            blank += 1;
            if line_end >= source.len() {
                return WikidotAnchorFollower::EndOfInput;
            }
            pos = line_end + 1;
            continue;
        }
        return classify_anchor_follower_line(raw, blank > 0);
    }
}

fn classify_anchor_follower_line(line: &str, blank: bool) -> WikidotAnchorFollower {
    let low = line.to_ascii_lowercase();
    let trimmed = low.trim_matches([' ', '\t', '\r']);
    let marker_head = trimmed
        .split_once([' ', '\t'])
        .map_or(trimmed, |(head, _)| head);
    if matches!(marker_head, "*" | "#" | "-")
        && trimmed[marker_head.len()..].starts_with([' ', '\t'])
    {
        return WikidotAnchorFollower::ListHead { blank };
    }
    if trimmed.len() >= 4 && trimmed.bytes().all(|byte| byte == b'-') {
        return if blank {
            WikidotAnchorFollower::BlockBlank { blank }
        } else {
            WikidotAnchorFollower::BlockKeep
        };
    }
    let plus_run = trimmed
        .as_bytes()
        .iter()
        .take_while(|byte| **byte == b'+')
        .count();
    if (1..=6).contains(&plus_run) && trimmed[plus_run..].starts_with([' ', '\t']) {
        return if blank {
            WikidotAnchorFollower::BlockBlank { blank }
        } else {
            WikidotAnchorFollower::BlockKeep
        };
    }
    if trimmed.starts_with('>') {
        return if blank {
            WikidotAnchorFollower::BlockBlank { blank }
        } else {
            WikidotAnchorFollower::BlockKeep
        };
    }
    if let Some(stripped) = trimmed.strip_prefix("[[") {
        let tag = stripped.to_ascii_lowercase();
        let name_end = tag.find([' ', '\t', ']']).unwrap_or(tag.len());
        let name = tag[..name_end].trim();
        match name {
            "code" | "raw" => return WikidotAnchorFollower::CodeBlock { blank },
            "math" | "math_" => return WikidotAnchorFollower::MathBlock { blank },
            "div" | "note" | "collapsible" | "align" | "size" | "center" | "span" => {
                if wikidot_single_line_pair(trimmed) {
                    return WikidotAnchorFollower::InlineRun { blank };
                }
                return if blank {
                    WikidotAnchorFollower::BlockBlank { blank }
                } else {
                    WikidotAnchorFollower::BlockKeep
                };
            }
            _ => {
                return if blank {
                    WikidotAnchorFollower::BlockBlank { blank }
                } else {
                    WikidotAnchorFollower::BlockKeep
                };
            }
        }
    }
    if trimmed.contains("||") {
        return if blank {
            WikidotAnchorFollower::TableBlank
        } else {
            WikidotAnchorFollower::InlineRun { blank }
        };
    }
    WikidotAnchorFollower::InlineRun { blank }
}

fn wikidot_single_line_pair(trimmed: &str) -> bool {
    let Some(open_end) = trimmed.find("]]") else {
        return false;
    };
    let inner = trimmed[2..open_end].trim().to_ascii_lowercase();
    let name_end = inner.find([' ', '\t']).unwrap_or(inner.len());
    let name = inner[..name_end].trim();
    if name.is_empty() {
        return false;
    }
    let closer = format!("[[/{}]]", name);
    trimmed[open_end + 2..]
        .to_ascii_lowercase()
        .contains(&closer)
}

/// A line that holds only an unscored list opener or closer.
#[derive(Debug)]
pub(crate) struct ListMarkerLine {
    start: usize,
    end: usize,
    opens: bool,
}

pub(crate) fn list_marker_lines(source: &str) -> Vec<ListMarkerLine> {
    let mut start = 0;
    source
        .split('\n')
        .filter_map(|line| {
            let end = start + line.len();
            let line_start = std::mem::replace(&mut start, end + 1);
            let trimmed = line.trim_matches([' ', '\t']);
            let is = |tags: [&str; 2]| {
                tags.iter().any(|tag| trimmed.eq_ignore_ascii_case(tag))
            };
            let opens = is(["[[ul]]", "[[ol]]"]);
            (opens || is(["[[/ul]]", "[[/ol]]"])).then_some(ListMarkerLine {
                start: line_start,
                end,
                opens,
            })
        })
        .collect()
}

pub(crate) fn wikidot_list_follower_kind(
    parser: &Parser<'_, '_>,
    from_byte: usize,
) -> Option<WikidotListFollower> {
    let markers = parser.wikidot_list_marker_lines();
    let mut depth = 1usize;
    for marker in &markers[markers.partition_point(|marker| marker.start <= from_byte)..]
    {
        crate::work::record_work(1);
        if marker.opens {
            depth += 1;
            continue;
        }
        depth -= 1;
        if depth == 0 {
            return Some(wikidot_list_follower_line_kind(
                parser.full_text().inner(),
                marker.end,
            ));
        }
    }
    None
}

/// Whether a `[[footnote]]` opening appears inside the innermost
/// enclosing explicit list of `from_byte`, anywhere in that list's
/// extent. Live keeps the math/table trailing run of every item in such
/// a list bare (harvest-ad75 probes muse-probe-ad75-c1..c8 and pool
/// 3760/3784), even when the footnote sits in a later item, an earlier
/// sibling item, or a nested footnote body inside the item — the
/// footnote zone owns the list's paragraph flow, so the text never
/// becomes a paragraph. The match is a source-level opening-token scan;
/// a literal `[[footnote]]` inside the list also suppresses, which is
/// live's own behavior for the assembled shapes.
pub(crate) fn wikidot_list_contains_footnote_open(
    parser: &Parser<'_, '_>,
    from_byte: usize,
) -> bool {
    let Some(last_footnote) = parser.wikidot_last_footnote_open() else {
        return false;
    };
    let source = parser.full_text().inner();
    let from_byte = from_byte.min(source.len());
    let mut list_start = 0usize;
    let mut pos = from_byte;
    loop {
        let line_start = source[..pos].rfind('\n').map_or(0, |offset| offset + 1);
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |offset| line_start + offset);
        let trimmed = source[line_start..line_end].trim_matches([' ', '\t']);
        if trimmed.eq_ignore_ascii_case("[[ul]]")
            || trimmed.eq_ignore_ascii_case("[[ol]]")
        {
            list_start = line_start;
            break;
        }
        if line_start == 0 {
            break;
        }
        pos = line_start - 1;
    }
    let mut depth = 1usize;
    let mut line_start = list_start;
    while line_start <= last_footnote {
        crate::work::record_work(1);
        let line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |offset| line_start + offset);
        let raw = &source[line_start..line_end];
        let trimmed = raw.trim_matches([' ', '\t']);
        if trimmed.eq_ignore_ascii_case("[[ul]]")
            || trimmed.eq_ignore_ascii_case("[[ol]]")
        {
            depth += 1;
        } else if trimmed.eq_ignore_ascii_case("[[/ul]]")
            || trimmed.eq_ignore_ascii_case("[[/ol]]")
        {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return false;
            }
        } else if contains_footnote_open(raw) {
            return true;
        }
        line_start = line_end + 1;
    }
    false
}

fn contains_footnote_open(line: &str) -> bool {
    const NEEDLE: &[u8] = b"[[footnote";
    let haystack = line.to_ascii_lowercase();
    let bytes = haystack.as_bytes();
    if bytes.len() < NEEDLE.len() {
        return false;
    }
    (0..=bytes.len() - NEEDLE.len()).any(|start| {
        bytes[start..start + NEEDLE.len()] == *NEEDLE
            && bytes
                .get(start + NEEDLE.len())
                .is_none_or(|next| matches!(next, b' ' | b'\t' | b']' | b'\n'))
    })
}

fn wikidot_list_follower_line_kind(
    source: &str,
    closer_line_end: usize,
) -> WikidotListFollower {
    if closer_line_end >= source.len() {
        return WikidotListFollower::Eof;
    }
    let next_start = closer_line_end + 1;
    let next_end = source[next_start..]
        .find('\n')
        .map_or(source.len(), |offset| next_start + offset);
    let next = &source[next_start..next_end];
    let trimmed = next.trim_matches([' ', '\t']);
    if trimmed.is_empty() {
        return WikidotListFollower::Wrap;
    }
    let plus_run = trimmed
        .as_bytes()
        .iter()
        .take_while(|byte| **byte == b'+')
        .count();
    if (1..=6).contains(&plus_run) && trimmed[plus_run..].starts_with([' ', '\t']) {
        return WikidotListFollower::Heading;
    }
    if trimmed.len() >= 4 && trimmed.bytes().all(|byte| byte == b'-') {
        return WikidotListFollower::Hr;
    }
    if trimmed.starts_with('>') {
        return WikidotListFollower::Quote;
    }
    if trimmed.eq_ignore_ascii_case("[[ul]]") || trimmed.eq_ignore_ascii_case("[[ol]]") {
        return WikidotListFollower::ListHead;
    }
    if let Some(kind) = wikidot_list_follower_flat_head(trimmed) {
        let closer = match kind {
            "div" => "[[/div]]",
            "note" => "[[/note]]",
            _ => "[[/collapsible]]",
        };
        let after = source[next_end..]
            .lines()
            .any(|line| line.trim_matches([' ', '\t']).eq_ignore_ascii_case(closer));
        return if after {
            WikidotListFollower::FormedFlatHead
        } else {
            WikidotListFollower::Wrap
        };
    }
    WikidotListFollower::Wrap
}

fn wikidot_list_follower_flat_head(trimmed: &str) -> Option<&'static str> {
    let inner = trimmed.strip_prefix("[[")?.strip_suffix("]]")?;
    let name_end = inner
        .find(|c: char| c.is_whitespace() || c == ']')
        .unwrap_or(inner.len());
    let name = &inner[..name_end].trim();
    if name.eq_ignore_ascii_case("div") {
        Some("div")
    } else if name.eq_ignore_ascii_case("note") {
        Some("note")
    } else if name.eq_ignore_ascii_case("collapsible") {
        Some("collapsible")
    } else {
        None
    }
}

fn line_matches_close(line: &str, close_name: &str) -> bool {
    line.strip_prefix("[[/")
        .and_then(|inner| inner.strip_suffix("]]"))
        .is_some_and(|inner| inner.eq_ignore_ascii_case(close_name))
}

fn parse_lost_owner_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    owner: LineOwner,
) -> Result<Option<LostOwnerBlock<'t>>, ParseError> {
    let entry_parser = parser.clone();
    let head_byte = entry_parser.current().span_start();
    let crate::parsing::rule::impls::block::BlockHeadName {
        name,
        in_head,
        had_segment: segment,
    } = parser.get_block_name(false)?;
    if !parser.head_word_is_actionable(&name, matches!(name, Cow::Borrowed(_)), segment) {
        return Ok(None);
    }

    let view = name.strip_suffix('_').unwrap_or(&name);
    // lihoist p6 (discriminated per LT46 and MF65b probes): a list head on
    // an item line stays literal in live only when the enclosing explicit
    // list is UNORDERED, the head is not an `ol`, and the body has no deep
    // marker line; otherwise the head opens a lost-owner formation.
    if matches!(owner, LineOwner::List { .. })
        && (view.eq_ignore_ascii_case("ul") || view.eq_ignore_ascii_case("ol"))
        && !parser.wikidot_enclosing_list_numbered()
        && !view.eq_ignore_ascii_case("ol")
    {
        let li_head = entry_parser.wikidot_li_collect_head();
        let li_end = li_head.and_then(|head| entry_parser.wikidot_li_gate_body_end(head));
        let has_deep = li_end
            .is_some_and(|end| entry_parser.wikidot_body_has_deep_marker(head_byte, end));
        let head_in_body = li_head.is_none() || li_end.is_none_or(|end| head_byte < end);
        if !has_deep
            && head_in_body
            && !list_closer_in_range(
                &entry_parser,
                head_byte,
                li_end.unwrap_or(entry_parser.full_text().inner().len()),
            )
        {
            return Ok(None);
        }
    }
    if matches!(owner, LineOwner::Quote { .. } | LineOwner::List { .. })
        && (view.eq_ignore_ascii_case("ul") || view.eq_ignore_ascii_case("ol"))
        && lost_owner_list_body_is_unowned(
            &entry_parser,
            matches!(owner, LineOwner::Quote { .. }),
        )
        && !(matches!(owner, LineOwner::List { .. })
            && parser.wikidot_li_pairing_depth() == 0
            && list_head_line_has_text(&entry_parser))
    {
        // BRIEF-UE57b: a quoted explicit list head whose first body
        // line is shallower than the required quote depth dissolves in
        // live when a bare list close is ahead (the evaporation
        // family). Do not hoist the list to the top level; let the
        // quote run dissolve it instead.
        if let LineOwner::Quote {
            depth: physical_depth,
        } = owner
        {
            let (_, absolute_depth) =
                entry_parser.native_blockquote_depths(physical_depth);
            let block_rule = if view.eq_ignore_ascii_case("ul") {
                &super::block::blocks::BLOCK_UL
            } else {
                &super::block::blocks::BLOCK_OL
            };
            let mut body_probe = entry_parser.clone();
            while !matches!(
                body_probe.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                body_probe.step().expect("non-InputEnd token");
            }
            if body_probe.current().token == Token::LineBreak {
                let _ = body_probe.step();
            }
            if body_probe.has_shallower_quote_evaporation(block_rule, absolute_depth) {
                return Ok(None);
            }
        }
        // Item 65(c): unowned dissolution only applies inside an explicit
        // [[li]] body (pairing depth > 0). At top level / marker runs the
        // formation is a hoisted/degraded lost-owner block, not dissolved.
        let dissolve_run = match owner {
            LineOwner::List { depth, ltype } if parser.wikidot_li_pairing_depth() > 0 => {
                Some((depth, ltype))
            }
            _ => None,
        };
        let quote_owner = matches!(owner, LineOwner::Quote { .. });
        return parse_lost_owner_list_block(
            entry_parser,
            parser,
            None,
            dissolve_run,
            quote_owner,
        );
    }
    if let LineOwner::List { .. } = owner
        && (view.eq_ignore_ascii_case("ul") || view.eq_ignore_ascii_case("ol"))
        && let Some(sibling_ltype) =
            lost_owner_list_body_sibling_items_ltype(&entry_parser)
    {
        parser.note_wikidot_run_formation(
            parser.wikidot_li_pairing_depth(),
            view.eq_ignore_ascii_case("ol"),
        );
        return parse_lost_owner_list_block(
            entry_parser,
            parser,
            Some(sibling_ltype),
            None,
            false,
        );
    }

    let (head, close_name, body_start) = if name.eq_ignore_ascii_case("div") {
        parser.set_block(&BLOCK_DIV);
        let (mut arguments, body_start) =
            parser.get_head_map_with_body_start_wikidot(&BLOCK_DIV, in_head)?;
        let attributes = wikidot_div_head_attributes(parser, &mut arguments);
        (BlockHead::Div(attributes), "div", body_start)
    } else if name.eq_ignore_ascii_case("collapsible") {
        parser.set_block(&BLOCK_COLLAPSIBLE);
        let (head, body_start) = parse_collapsible_head(parser, &name, in_head)?;
        (BlockHead::Collapsible(head), "collapsible", body_start)
    } else if name.eq_ignore_ascii_case("note") {
        if !matches!(owner, LineOwner::DefinitionList) || parser.in_note() {
            return Ok(None);
        }
        parser.set_block(&BLOCK_NOTE);
        let (arguments, body_start) =
            parser.get_head_map_with_body_start_wikidot(&BLOCK_NOTE, in_head)?;
        if !arguments.is_empty() {
            return Ok(None);
        }
        (BlockHead::Note, "note", body_start)
    } else if let Some((block_rule, alignment, close_name)) = alignment_rule(&name) {
        parser.set_block(block_rule);
        let body_start = parser.get_head_none_with_body_start(block_rule, in_head)?;
        (BlockHead::Align(alignment), close_name, body_start)
    } else {
        return Ok(None);
    };

    if body_start != BlockBodyStart::NextPhysicalLine {
        return Ok(None);
    }
    if matches!(owner, LineOwner::List { .. }) {
        let stays_flat = match &head {
            BlockHead::Align(_) => true,
            BlockHead::Div(_) => parser.wikidot_li_collect_top().is_none(),
            _ => false,
        };
        if stays_flat {
            return Ok(None);
        }
    }
    if matches!(owner, LineOwner::DefinitionList) && matches!(head, BlockHead::Align(_)) {
        return Ok(None);
    }
    if matches!(head, BlockHead::Align(_))
        && parser.wikidot_scored_div_suppresses_align_at(head_byte, close_name)
    {
        return Ok(None);
    }
    if let LineOwner::Quote { depth } = owner
        && current_line_has_quote_owner(parser, depth)
    {
        return Ok(None);
    }
    if matches!(head, BlockHead::Collapsible(_))
        && parser.settings().layout.legacy()
        && parser.wikidot_block_pair_at_head_byte(head_byte).is_none()
        && (parser.discarding_hidden_body()
            || parser.wikidot_scan_shows_stolen_head(
                crate::parsing::parser::block_pairs::WikidotBlockKind::Collapsible,
                head_byte,
            ))
    {
        return Ok(None);
    }
    if !has_matching_close(parser, close_name, owner)? {
        return Ok(None);
    }

    let previous_depth = parser.native_blockquote_depth();
    let previous_cursor = parser.quote_body_cursor();
    let previous_quote_boundary = parser.quote_boundary_closes_body();
    let previous_collapsible = parser.in_wikidot_collapsible();
    let lost_div = matches!(head, BlockHead::Div(_));
    let lost_collapsible = matches!(head, BlockHead::Collapsible(_));
    parser.set_native_blockquote_depth(None);
    parser.set_quote_body_cursor(None);
    if matches!(owner, LineOwner::List { .. }) {
        parser.set_quote_boundary_closes_body(true);
        if lost_div {
            parser.enter_wikidot_div_body();
        }
        if lost_collapsible {
            parser.set_in_wikidot_collapsible(true);
        }
    }
    let mut append_unquoted_close_break = false;
    let mut residual_list_close = None;
    let mut close_tail = None;
    let body = gather_paragraphs(
        parser,
        RULE_PAGE,
        Some(|parser: &mut Parser<'r, 't>| {
            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && parser.wikidot_stack_accepts_table_cell_end()
                && parser.wikidot_flat_pair_open_at(parser.current().span_start())
            {
                return Ok(true);
            }
            consume_matching_close(
                parser,
                close_name,
                owner,
                &mut append_unquoted_close_break,
                &mut residual_list_close,
                &mut close_tail,
            )
        }),
    );
    if matches!(owner, LineOwner::List { .. }) {
        if lost_div {
            parser.leave_wikidot_div_body();
        }
        parser.set_in_wikidot_collapsible(previous_collapsible);
        parser.set_quote_boundary_closes_body(previous_quote_boundary);
    }
    parser.set_native_blockquote_depth(previous_depth);
    parser.set_quote_body_cursor(previous_cursor);
    let (mut body, mut errors, _) = body?.into();
    if matches!(owner, LineOwner::List { .. })
        && matches!(head, BlockHead::Collapsible(_))
    {
        absorb_post_close_lazy_lines(parser, &mut body, &mut errors);
    }
    trim_trailing_physical_break(&mut body);
    if let Some(tail) = close_tail {
        body.push(Element::Text(tail));
    }
    if let Some(ltype) = residual_list_close {
        append_residual_list_close(&mut body, ltype);
    }

    let control = match head {
        BlockHead::Note => None,
        _ if matches!(owner, LineOwner::DefinitionList) => None,
        BlockHead::Div(attributes) => {
            // Live keeps an empty shell only when the authored head carries a
            // non-empty attribute; a bare authored div head loses the line.
            let has_non_empty = attributes.get().values().any(|value| !value.is_empty());
            has_non_empty.then(|| {
                Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    Vec::new(),
                    attributes,
                )))
            })
        }
        BlockHead::Align(alignment) => {
            Some(Element::Container(Box::new(Container::new(
                ContainerType::Align(alignment),
                Vec::new(),
                AttributeMap::new(),
            ))))
        }
        BlockHead::Collapsible(head) => Some(head.into_element(Vec::new())),
    };
    if matches!(owner, LineOwner::List { .. })
        && lost_div
        && control.is_none()
        && parser.wikidot_li_collect_top().is_some()
    {
        // NL81 (E): a shadowed bare div region — markers consumed. Note
        // for region-end break positioning (content-inside and after cases).
        parser.note_wikidot_li_shadowed_div_region(head_byte);
        if body
            .iter()
            .all(|element| matches!(element, Element::LineBreak))
        {
            // The bare div vanished without a trace; live keeps the enclosing
            // explicit item as a bare break instead of dissolving the list.
            parser.note_wikidot_li_swallowed_block(head_byte);
        }
    }
    Ok(Some(LostOwnerBlock {
        control,
        body,
        errors,
        append_unquoted_close_break,
        hoisted_list: false,
        sibling_hoisted: false,
        dissolved_run_items: None,
    }))
}

/// Live keeps the lines after a list-line collapsible close in the item's
/// own run: they render as bare continuations (joined by breaks), never as
/// paragraphs, until a freshening block or a blank line ends the run. This
/// absorbs each following lazy line's inline elements into the body; the
/// caller gathers them with the saved close, so the run stays unwrapped.
fn absorb_post_close_lazy_lines<'r, 't>(
    parser: &mut Parser<'r, 't>,
    body: &mut Vec<Element<'t>>,
    errors: &mut Vec<ParseError>,
) {
    let lazy_line_closes = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
    ];
    loop {
        if !parser.start_of_line()
            || matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        {
            return;
        }
        if matches!(
            parser.current().token,
            Token::Quote | Token::BulletItem | Token::NumberedItem
        ) {
            return;
        }
        let state = parser.get_mutable_state();
        let mut candidate = parser.clone();
        let success = match collect_consume_keep_split(
            &mut candidate,
            RULE_LIST,
            &lazy_line_closes,
            &[],
            None,
        ) {
            Ok(success) => success,
            Err(_) => {
                parser.reset_mutable_state(state);
                return;
            }
        };
        let ((elements, _, _), line_errors, _) = success.into();
        if elements.is_empty()
            || elements.iter().all(Element::is_whitespace)
            || !elements.iter().all(Element::paragraph_safe)
        {
            parser.reset_mutable_state(state);
            return;
        }
        parser.update(&candidate);
        errors.extend(line_errors);
        body.push(Element::LineBreak);
        body.extend(elements);
        if parser.current().token == Token::LineBreak {
            parser.step().expect("step past LineBreak");
        }
    }
}

/// Whether the explicit list head on a line-owner line has an unowned body.
/// Live hoists the list out of the line container only when the body lines are
/// not themselves owned by it; a fully owned body (every line carries the same
/// quote or list prefix) keeps the list inside the container.
/// Whether the `[[...]]` head at `head_byte` begins a list-item line: the
/// line it is on carries only quote markers, list markers, and whitespace
/// before it.
pub(crate) fn head_on_list_item_line(source: &str, head_byte: usize) -> bool {
    list_item_line_marker(source, head_byte).is_some()
}

pub(crate) fn list_item_line_marker(source: &str, head_byte: usize) -> Option<char> {
    let from = head_byte.min(source.len());
    let line_start = source[..from].rfind('\n').map_or(0, |index| index + 1);
    let prefix = &source[line_start..from];
    let trimmed = prefix.trim_start_matches([' ', '\t', '>', '\r']);
    let (marker, rest) = if let Some(rest) = trimmed.strip_prefix('*') {
        ('*', rest)
    } else {
        let rest = trimmed.strip_prefix('#')?;
        ('#', rest)
    };
    rest.chars().all(char::is_whitespace).then_some(marker)
}

pub(crate) fn starred_list_closer_in_source(source: &str) -> bool {
    source.lines().any(|line| {
        let trimmed = line.trim_start_matches([' ', '\t', '>']);
        let Some(rest) = trimmed
            .strip_prefix('*')
            .or_else(|| trimmed.strip_prefix('#'))
        else {
            return false;
        };
        let lower = rest.trim_start_matches([' ', '\t']).to_ascii_lowercase();
        ["[[/ul]]", "[[/ul_]]", "[[/ol]]", "[[/ol_]]"]
            .iter()
            .any(|needle| lower.starts_with(needle))
    })
}

/// Whether a `[[ul]]` or `[[ol]]` closer line (starred or unstarred) exists
/// strictly between `from` and the `[[li]]` body end byte. Item 88: live
/// accepts either list close as forming the list, so cross-type closers
/// count as closers for the p6/item-line formation gate.
pub(crate) fn list_closer_in_range(
    parser: &Parser<'_, '_>,
    from: usize,
    to: usize,
) -> bool {
    closer_for_block_in_range(parser, from, to, "ul")
        || closer_for_block_in_range(parser, from, to, "ol")
}

pub(crate) fn closer_for_block_in_range(
    parser: &Parser<'_, '_>,
    from: usize,
    to: usize,
    name: &str,
) -> bool {
    let source = parser.full_text().inner();
    let from = from.min(source.len());
    let to = to.min(source.len());
    if to <= from {
        return false;
    }
    let range = &source[from..to];
    let lowered = range.to_ascii_lowercase();
    let needle = format!("[[/{name}");
    let name = name.to_ascii_lowercase();
    let _ = name;
    let mut pos = 0;
    while let Some(rel) = lowered[pos..].find(&needle) {
        crate::work::record_work(1);
        let at = pos + rel;
        let after = range.get(at + needle.len()..);
        if after.is_some_and(|rest| {
            rest.starts_with("]]")
                || rest.starts_with(' ')
                || rest.starts_with('\t')
                || rest.starts_with('_')
                || rest.starts_with('\n')
        }) {
            return true;
        }
        pos = at + needle.len();
    }
    false
}

/// The list marker (`*` or `#`) when the `[[name]]` closer consumed ending
/// at `to` sits on a list-item line (LT46: a closer on a list-item line
/// changes the post-list break: bullet drops it, numbered anchors).
pub(crate) fn consumed_closer_line_marker(
    parser: &Parser<'_, '_>,
    to: usize,
    name: &str,
) -> Option<char> {
    let source = parser.full_text().inner();
    let to = to.min(source.len());
    let range = &source[..to];
    let lowered = parser.full_text_lowered();
    let lowered = &lowered[..to];
    // Item 88: a cross-type list close consumes marker semantics the same
    // way (a marked `# [[/ol]]` closer anchors like same-name), so when the
    // cross-close probe is active, scan both list-close names and take the
    // last closer of either kind.
    let names: [&str; 2] = if parser.wikidot_li_cross_list_close()
        && (name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol"))
    {
        [
            name,
            if name.eq_ignore_ascii_case("ul") {
                "ol"
            } else {
                "ul"
            },
        ]
    } else {
        [name, name]
    };
    let mut closer_head: Option<usize> = None;
    for needle_name in names {
        crate::work::record_work(1);
        let needle = format!("[[/{}", needle_name.to_ascii_lowercase());
        let last = lowered
            .rmatch_indices(&needle)
            .map(|(at, _)| at)
            .find(|at| {
                crate::work::record_work(1);
                let rest = &range[at + needle.len()..];
                rest.starts_with("]]") || rest.starts_with([' ', '\t', '_', '\n'])
            });
        closer_head = closer_head.max(last);
        if needle_name == name && names[1] == name {
            break;
        }
    }
    closer_head.and_then(|head_byte| list_item_line_marker(source, head_byte))
}

fn list_head_line_has_text(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let line = source[parser.current().span_start()..]
        .split('\n')
        .next()
        .unwrap_or_default();
    line.split_once("]]")
        .is_some_and(|(_, text)| !text.trim().is_empty() && !text.contains("[["))
}

/// Whether the explicit list that opens `line` also closes on it.
fn list_closes_on_line(line: &str) -> bool {
    let mut depth = 0usize;
    for (index, _) in line.match_indices("[[") {
        let tag = &line[index + 2..];
        let (closes, name) = match tag.strip_prefix('/') {
            Some(name) => (true, name),
            None => (false, tag),
        };
        let is_list = name.get(..2).is_some_and(|name| {
            name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
        }) && name[2..].starts_with([']', '_', ' ', '\t']);
        if !is_list {
            continue;
        }
        if !closes {
            depth += 1;
        } else if depth <= 1 {
            return depth == 1;
        } else {
            depth -= 1;
        }
    }
    false
}

fn lost_owner_list_body_is_unowned(
    parser: &Parser<'_, '_>,
    skip_blank_lines: bool,
) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start().min(source.len());
    let Some(offset) = source[start..].find('\n') else {
        return false;
    };
    if list_closes_on_line(&source[start..start + offset]) {
        return false;
    }
    let body_start = start + offset + 1;
    let mut lines = source[body_start..].lines();
    let first = if skip_blank_lines {
        lines.find(|line| !line.trim().is_empty())
    } else {
        lines.next()
    };
    first.is_some_and(|line| line.trim_start().starts_with("[["))
}

/// The native list type of a sibling-items body: determined by the first
/// body line's own item marker (`*` bullet, `#` numbered). Item 88: live
/// decomposes sibling items by the sibling line's marker even when the
/// enclosing run marker differs (muse-probe-cl88 owned cross-marker
/// shapes); the enclosing run marker is not authoritative.
fn lost_owner_list_body_sibling_items_ltype(parser: &Parser<'_, '_>) -> Option<ListType> {
    let source = parser.full_text().inner();
    let start = parser.current().span_start().min(source.len());
    let offset = source[start..].find('\n')?;
    let body_start = start + offset + 1;
    let line = source[body_start..].lines().next()?.trim_start();
    let marker = line.chars().next()?;
    let rest = line.get(1..)?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    match marker {
        '*' => Some(ListType::Bullet),
        '#' => Some(ListType::Numbered),
        _ => None,
    }
}

/// One part of a decomposed hoist: either a run of list items (rendered
/// as a native list) or bare elements (un-item'd lines, which live keeps
/// between the split lists instead of gluing into an item).
enum HoistPart<'t> {
    Items(Vec<ListItem<'t>>),
    Bare(Vec<Element<'t>>),
}

fn hoisted_split_lists<'t>(element: Element<'t>, ltype: ListType) -> Vec<Element<'t>> {
    let Element::List {
        attributes, items, ..
    } = element
    else {
        return Vec::new();
    };
    let mut parts: Vec<HoistPart<'t>> = Vec::new();
    let mut current: Vec<ListItem<'t>> = Vec::new();
    let mut armed = false;
    for item in items.into_iter() {
        crate::work::record_work(1);
        collect_hoisted_chunk_item(item, &mut parts, &mut current, &mut armed);
    }
    if !current.is_empty() {
        parts.push(HoistPart::Items(current));
    }
    for part in &mut parts {
        crate::work::record_work(1);
        if let HoistPart::Items(items) = part {
            items.retain(|item| !hoisted_item_is_empty(item));
        }
    }
    parts
        .into_iter()
        .filter_map(|part| match part {
            HoistPart::Items(items) if !items.is_empty() => Some(vec![Element::List {
                ltype,
                attributes: attributes.clone(),
                items: Box::new(items),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }]),
            HoistPart::Bare(elements) => Some(elements),
            HoistPart::Items(_) => None,
        })
        .flatten()
        .collect()
}

fn start_new_hoisted_chunk<'t>(
    parts: &mut Vec<HoistPart<'t>>,
    current: &mut Vec<ListItem<'t>>,
) {
    if !current.is_empty() {
        parts.push(HoistPart::Items(std::mem::take(current)));
    }
}

fn seal_hoisted_bare<'t>(
    parts: &mut Vec<HoistPart<'t>>,
    current: &mut Vec<ListItem<'t>>,
    rest_run: &mut Vec<Element<'t>>,
) {
    if !rest_run.is_empty()
        && !rest_run
            .iter()
            .all(|element| matches!(element, Element::LineBreak))
    {
        start_new_hoisted_chunk(parts, current);
        parts.push(HoistPart::Bare(std::mem::take(rest_run)));
    }
}

struct HoistedList<'t> {
    items: Box<Vec<ListItem<'t>>>,
    wikidot_explicit_block: bool,
}

enum HoistedSeq<'t> {
    List(HoistedList<'t>),
    Rest(Vec<Element<'t>>),
}

#[derive(Default)]
struct HoistedSeqBuilder<'t> {
    parts: Vec<HoistedSeq<'t>>,
    rest: Vec<Element<'t>>,
}

impl<'t> HoistedSeqBuilder<'t> {
    fn push_rest(&mut self, element: Element<'t>) {
        self.rest.push(element);
    }

    fn push_list(&mut self, list: HoistedList<'t>) {
        if !self.rest.is_empty() {
            self.parts
                .push(HoistedSeq::Rest(std::mem::take(&mut self.rest)));
        }
        self.parts.push(HoistedSeq::List(list));
    }

    fn flush_rest(&mut self) {
        if !self.rest.is_empty() {
            self.parts
                .push(HoistedSeq::Rest(std::mem::take(&mut self.rest)));
        }
    }
}

fn push_hoisted_seq<'t>(builder: &mut HoistedSeqBuilder<'t>, element: Element<'t>) {
    match element {
        Element::List {
            items,
            wikidot_explicit_block,
            ..
        } => builder.push_list(HoistedList {
            items,
            wikidot_explicit_block,
        }),
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            elements,
            ..
        })) => {
            for element in elements.into_iter() {
                crate::work::record_work(1);
                push_hoisted_seq(builder, element);
            }
        }
        Element::Partial(PartialElement::ListItem(ListItem::SubList { element })) => {
            if let Element::List {
                items,
                wikidot_explicit_block,
                ..
            } = *element
            {
                builder.push_list(HoistedList {
                    items,
                    wikidot_explicit_block,
                });
            }
        }
        other => builder.push_rest(other),
    }
}

fn collect_hoisted_chunk_item<'t>(
    item: ListItem<'t>,
    parts: &mut Vec<HoistPart<'t>>,
    current: &mut Vec<ListItem<'t>>,
    armed: &mut bool,
) {
    match item {
        ListItem::SubList { element } => match *element {
            Element::List {
                items,
                wikidot_explicit_block: false,
                ..
            } => {
                if *armed || items.iter().any(hoisted_item_contains_collapsible) {
                    start_new_hoisted_chunk(parts, current);
                    *armed = true;
                }
                for sub in items.into_iter() {
                    crate::work::record_work(1);
                    let frame = hoisted_item_contains_frame(&sub);
                    collect_hoisted_chunk_item(sub, parts, current, armed);
                    if frame {
                        // A frame opener in a list item ends the live run:
                        // its following sibling items start a new list.
                        start_new_hoisted_chunk(parts, current);
                    }
                }
            }
            other => {
                collect_hoisted_leaf_items(
                    ListItem::SubList {
                        element: Box::new(other),
                    },
                    current,
                );
            }
        },
        ListItem::Elements {
            attributes,
            elements,
        } => {
            let mut builder = HoistedSeqBuilder::default();
            for element in elements.into_iter() {
                crate::work::record_work(1);
                push_hoisted_seq(&mut builder, element);
            }
            if builder.parts.is_empty() {
                current.push(ListItem::Elements {
                    attributes,
                    elements: Box::new(builder.rest),
                });
                return;
            }
            builder.flush_rest();
            let mut rest_run: Vec<Element<'t>> = Vec::new();
            for part in builder.parts {
                crate::work::record_work(1);
                match part {
                    HoistedSeq::List(list) => {
                        seal_hoisted_bare(parts, current, &mut rest_run);
                        if !list.wikidot_explicit_block {
                            if *armed
                                || list
                                    .items
                                    .iter()
                                    .any(hoisted_item_contains_collapsible)
                            {
                                start_new_hoisted_chunk(parts, current);
                                *armed = true;
                            }
                            for sub in list.items.into_iter() {
                                crate::work::record_work(1);
                                let frame = hoisted_item_contains_frame(&sub);
                                collect_hoisted_chunk_item(sub, parts, current, armed);
                                if frame {
                                    start_new_hoisted_chunk(parts, current);
                                }
                            }
                        } else {
                            for sub in list.items.into_iter() {
                                crate::work::record_work(1);
                                collect_hoisted_leaf_items(sub, current);
                            }
                        }
                    }
                    HoistedSeq::Rest(run) => rest_run.extend(run),
                }
            }
            seal_hoisted_bare(parts, current, &mut rest_run);
        }
    }
}

fn hoisted_item_contains_frame(item: &ListItem<'_>) -> bool {
    match item {
        ListItem::Elements { elements, .. } => {
            elements.iter().any(hoisted_element_contains_frame)
        }
        ListItem::SubList { element } => match &**element {
            Element::List { items, .. } => items.iter().any(hoisted_item_contains_frame),
            other => hoisted_element_contains_frame(other),
        },
    }
}

fn hoisted_element_contains_frame(element: &Element<'_>) -> bool {
    match element {
        Element::Partial(PartialElement::WikidotBlockOpen(_)) => true,
        Element::Partial(PartialElement::ListItem(item)) => {
            hoisted_item_contains_frame(item)
        }
        Element::List { items, .. } => items.iter().any(hoisted_item_contains_frame),
        Element::Container(container) => container
            .elements()
            .iter()
            .any(hoisted_element_contains_frame),
        _ => false,
    }
}

fn hoisted_item_contains_collapsible(item: &ListItem<'_>) -> bool {
    match item {
        ListItem::Elements { elements, .. } => {
            elements.iter().any(hoisted_element_contains_collapsible)
        }
        ListItem::SubList { element } => match &**element {
            Element::List { items, .. } => {
                items.iter().any(hoisted_item_contains_collapsible)
            }
            other => hoisted_element_contains_collapsible(other),
        },
    }
}

fn hoisted_element_contains_collapsible(element: &Element<'_>) -> bool {
    match element {
        Element::Collapsible { .. } => true,
        Element::Partial(PartialElement::ListItem(item)) => {
            hoisted_item_contains_collapsible(item)
        }
        Element::List { items, .. } => {
            items.iter().any(hoisted_item_contains_collapsible)
        }
        Element::Container(container) => container
            .elements()
            .iter()
            .any(hoisted_element_contains_collapsible),
        _ => false,
    }
}

fn collect_hoisted_leaf_items<'t>(item: ListItem<'t>, leaves: &mut Vec<ListItem<'t>>) {
    match item {
        ListItem::SubList { element } => {
            if let Element::List { items, .. } = *element {
                for sub in items.into_iter() {
                    crate::work::record_work(1);
                    collect_hoisted_leaf_items(sub, leaves);
                }
            }
        }
        ListItem::Elements {
            attributes,
            elements,
        } => {
            let mut lists = Vec::new();
            let mut rest = Vec::new();
            partition_hoisted_elements(*elements, &mut lists, &mut rest);
            if lists.is_empty() {
                leaves.push(ListItem::Elements {
                    attributes,
                    elements: Box::new(rest),
                });
                return;
            }
            if !rest
                .iter()
                .all(|element| matches!(element, Element::LineBreak))
            {
                leaves.push(ListItem::Elements {
                    attributes,
                    elements: Box::new(rest),
                });
            }
            for items in lists {
                crate::work::record_work(1);
                for sub in items.into_iter() {
                    crate::work::record_work(1);
                    collect_hoisted_leaf_items(sub, leaves);
                }
            }
        }
    }
}

fn partition_hoisted_elements<'t>(
    elements: Vec<Element<'t>>,
    lists: &mut Vec<Box<Vec<ListItem<'t>>>>,
    rest: &mut Vec<Element<'t>>,
) {
    for element in elements {
        crate::work::record_work(1);
        match element {
            Element::List { items, .. } => lists.push(items),
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements,
                ..
            })) => partition_hoisted_elements(*elements, lists, rest),
            Element::Partial(PartialElement::ListItem(ListItem::SubList { element })) => {
                if let Element::List { items, .. } = *element {
                    lists.push(items);
                }
            }
            _ => rest.push(element),
        }
    }
}

fn hoisted_item_is_empty(item: &ListItem<'_>) -> bool {
    match item {
        ListItem::Elements { elements, .. } => {
            elements.iter().all(hoisted_element_is_empty)
        }
        ListItem::SubList { element } => match &**element {
            Element::List { items, .. } => items.iter().all(hoisted_item_is_empty),
            _ => false,
        },
    }
}

fn hoisted_element_is_empty(element: &Element<'_>) -> bool {
    match element {
        Element::LineBreak => true,
        Element::Partial(PartialElement::ListItem(item)) => hoisted_item_is_empty(item),
        Element::List { items, .. } => items.iter().all(hoisted_item_is_empty),
        _ => false,
    }
}

fn parse_lost_owner_list_block<'r, 't>(
    entry: Parser<'r, 't>,
    parser: &mut Parser<'r, 't>,
    decompose_siblings: Option<ListType>,
    dissolve_run: Option<(usize, ListType)>,
    quote_owner: bool,
) -> Result<Option<LostOwnerBlock<'t>>, ParseError> {
    // Item 88: a lost-owner list candidate accepts either list close as
    // its terminator (live any-list-close) when it is either an unowned
    // dissolve or a sibling decomposition inside an explicit `[[li]]`
    // body — probed identically on saved pages for both paths
    // (muse-probe-cl88 owned/unowned). Other candidates stay strict.
    // Save/restore around the probe so nested candidates nest correctly.
    let prev_cross = parser.set_wikidot_li_cross_list_close(
        dissolve_run.is_some() || decompose_siblings.is_some(),
    );
    let mut candidate = entry.clone_with_rule(super::RULE_BLOCK);
    let previous_depth = candidate.native_blockquote_depth();
    let previous_cursor = candidate.quote_body_cursor();
    candidate.set_native_blockquote_depth(None);
    candidate.set_quote_body_cursor(None);
    let parsed = super::RULE_BLOCK.try_consume(&mut candidate);
    parser.set_wikidot_li_cross_list_close(prev_cross);
    candidate.set_native_blockquote_depth(previous_depth);
    candidate.set_quote_body_cursor(previous_cursor);
    let success = match parsed {
        Ok(success) => success,
        Err(_) => return Ok(None),
    };
    let (elements, errors, _) = success.into();
    let elements: Vec<Element<'t>> = elements.into_iter().collect();
    let explicit_list_at_start = matches!(
        elements.first(),
        Some(Element::List {
            wikidot_explicit_block: true,
            ..
        })
    ) && elements[1..]
        .iter()
        .all(|element| matches!(element, Element::LineBreak));
    if !explicit_list_at_start {
        if quote_owner
            && decompose_siblings.is_none()
            && dissolve_run.is_none()
            && elements
                .iter()
                .all(|element| matches!(element, Element::LineBreak))
        {
            if !parser.body_end_boundaries_is_empty() {
                parser.update(&candidate);
                return Ok(Some(LostOwnerBlock {
                    control: None,
                    body: Vec::new(),
                    errors,
                    append_unquoted_close_break: false,
                    hoisted_list: false,
                    sibling_hoisted: false,
                    dissolved_run_items: None,
                }));
            }
            if candidate.current().token == Token::InputEnd {
                let source = parser.full_text().inner();
                let head_start = entry.current().span_start().min(source.len());
                let is_ordered =
                    source[head_start..].strip_prefix("[[").is_some_and(|rest| {
                        rest.get(..2)
                            .is_some_and(|tag| tag.eq_ignore_ascii_case("ol"))
                    });
                let body = if is_ordered {
                    let mut item_attributes = AttributeMap::new();
                    item_attributes.insert("style", cow!("list-style: none"));
                    vec![Element::List {
                        ltype: ListType::Bullet,
                        items: Box::new(vec![ListItem::Elements {
                            elements: Box::new(vec![Element::LineBreak]),
                            attributes: item_attributes,
                        }]),
                        attributes: AttributeMap::new(),
                        wikidot_explicit_block: false,
                        wikidot_marker_head_spawn: false,
                        wikidot_unclosed: true,
                    }]
                } else {
                    vec![Element::LineBreak]
                };
                parser.update(&candidate);
                return Ok(Some(LostOwnerBlock {
                    control: None,
                    body,
                    errors,
                    append_unquoted_close_break: false,
                    hoisted_list: false,
                    sibling_hoisted: false,
                    dissolved_run_items: None,
                }));
            }
        }
        return Ok(None);
    }
    // Item 88: cross-type close (shapes like `# [[ul]]` consumed by
    // `[[/ol]]`) — live resolves a list close of either kind as the
    // inner formation's own terminated close, so dissolution must not
    // bail on spelling. The safety constraint is positional: the
    // consumed close must lie inside the enclosing explicit `[[li]]`
    // body. A candidate that consumed past the li body end stole the
    // outer list's close (no inner list closer of any kind: [`# [[ul]]`
    // with only the outer `[[/ol]]` after the li close) and must not
    // dissolve (live leaves it literal there).
    let mut closer_hash_marker = false;
    if dissolve_run.is_some() {
        let source = parser.full_text().inner();
        let end = candidate.current().span_start().min(source.len());
        // Item 88 follow-up (closer-line anchor): a hash marker on the
        // consumed closer's line anchors like a numbered item close on
        // live, so the enclosing numbered list re-emits an anchor chrome
        // (saved-page probes muse-probe-x88f-g2-*).
        let lowered = source[..end].to_ascii_lowercase();
        closer_hash_marker = lowered
            .rfind("[[/")
            .is_some_and(|head| list_item_line_marker(source, head) == Some('#'));
        let li_bound = entry
            .wikidot_li_collect_head()
            .and_then(|head| entry.wikidot_li_gate_body_end(head));
        match li_bound {
            Some(bound) => {
                if end > bound {
                    return Ok(None);
                }
                // The enclosing list must retain its own later close: when
                // the candidate's close is the last list close of any kind
                // in the source, it is (also) the enclosing list's closer
                // (outer list unclosed after dissolving), and live leaves
                // the inner formation unresolved there (muse-probe-cl88
                // no-outer). A cross-close whose list-type match is
                // unavailable inside the li body was rationed to the
                // enclosing list by live's pairing.
                if !list_closer_in_range(&entry, end, source.len()) {
                    return Ok(None);
                }
            }
            None => {
                // No charged li body bound (unclosed outer): keep the
                // historic spelling guard; live leaves the cross-close
                // formation unresolved there (muse-probe-cl88 no-outer).
                let consumed_tail =
                    source[..end].trim_end_matches(|c: char| c.is_whitespace());
                let lower_tail = consumed_tail.to_ascii_lowercase();
                let head_was_numbered = matches!(
                    elements.first(),
                    Some(Element::List {
                        ltype: ListType::Numbered,
                        ..
                    })
                );
                let bad_close = if head_was_numbered {
                    lower_tail.ends_with("[[/ul]]") || lower_tail.ends_with("[[/ul_]]")
                } else {
                    lower_tail.ends_with("[[/ol]]") || lower_tail.ends_with("[[/ol_]]")
                };
                if bad_close {
                    if parser.accepts_partial() == crate::tree::AcceptsPartial::ListItem
                        && list_closer_in_range(&entry, end, source.len())
                    {
                        parser.update(&candidate);
                        let body = list_items_as_partials(elements.into_iter().next());
                        return Ok(Some(LostOwnerBlock {
                            control: None,
                            body,
                            errors,
                            append_unquoted_close_break: false,
                            hoisted_list: true,
                            sibling_hoisted: false,
                            dissolved_run_items: None,
                        }));
                    }
                    return Ok(None);
                }
            }
        }
    }
    let mut elements = elements;
    let mut quote_loose_control = None;
    if quote_owner && decompose_siblings.is_none() && dissolve_run.is_none() {
        let source = parser.full_text().inner();
        let head_start = entry.current().span_start();
        let line_end = source[head_start..]
            .find('\n')
            .map_or(source.len(), |offset| head_start + offset);
        let head_line = &source[head_start..line_end];
        let has_inline_loose_text = head_line
            .find("]]")
            .is_some_and(|close| !head_line[close + 2..].trim().is_empty());
        if has_inline_loose_text
            && let Some(Element::List {
                ltype,
                items,
                attributes,
                ..
            }) = elements.first_mut()
            && items.len() >= 2
            && matches!(
                items.first(),
                Some(ListItem::Elements { attributes, .. })
                    if attributes
                        .get()
                        .get("style")
                        .is_some_and(|style| style == "list-style: none")
            )
        {
            let first_item = items.remove(0);
            quote_loose_control = Some(Element::List {
                ltype: *ltype,
                items: Box::new(vec![first_item]),
                attributes: attributes.clone(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            });
        }
    }
    let scored_head = entry.full_text().inner()[entry.current().span_start()..]
        .get(..5)
        .is_some_and(|head| head.eq_ignore_ascii_case("[[ol_"));
    let flipped_numbered = matches!(
        elements.first(),
        Some(Element::List {
            ltype: ListType::Numbered,
            ..
        })
    );
    if flipped_numbered {
        let implied =
            !quote_owner && decompose_siblings.is_none() && dissolve_run.is_none();
        let mut popped_trailing_break = false;
        while (scored_head || !implied)
            && matches!(elements.last(), Some(Element::LineBreak))
        {
            crate::work::record_work(1);
            elements.pop();
            popped_trailing_break = true;
        }
        if let Some(Element::List {
            ltype,
            items,
            attributes,
            wikidot_unclosed,
            ..
        }) = elements.first_mut()
        {
            *ltype = ListType::Bullet;
            *wikidot_unclosed = true;
            if implied {
                let score = if scored_head { "scored" } else { "" };
                attributes.insert(WIKIDOT_IMPLIED_LIST_MARKER, cow!(score));
            }
            if popped_trailing_break && !scored_head {
                let mut item_attributes = AttributeMap::new();
                item_attributes.insert("style", cow!("list-style: none"));
                items.push(ListItem::Elements {
                    elements: Box::new(vec![Element::LineBreak]),
                    attributes: item_attributes,
                });
            }
        }
    }
    parser.update(&candidate);
    // The flipped list carries a synthetic break item; when this list's
    // decomposition (via the sibling-items branch below) drops both it
    // and the unclosed flag, the anchor is live's remaining "anchor
    // list tail": stash it for the enclosing list's return to re-emit
    // when the enclosing list is numbered (LT46 p23-ord). The same
    // anchor must be stashed for an unowned dissolution (c1 / item 65c):
    // the numbered formation dissolves its content but keeps the anchor.
    let stash_anchor = flipped_numbered
        && (decompose_siblings.is_some() || dissolve_run.is_some())
        && elements.first().is_some_and(|element| {
            matches!(
                element,
                Element::List {
                    ltype: ListType::Bullet,
                    wikidot_marker_head_spawn: _,
                    wikidot_unclosed: true,
                    ..
                }
            )
        });
    let formation_unstarred = !starred_list_closer_in_source(
        &parser.full_text().inner()
            [entry.current().span_start()..parser.current().span_start()],
    );
    if stash_anchor && let Some(Element::List { attributes, .. }) = elements.first() {
        let anchor = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![Element::LineBreak]),
                attributes: {
                    let mut item_attributes = AttributeMap::new();
                    item_attributes.insert("style", cow!("list-style: none"));
                    item_attributes
                },
            }]),
            attributes: attributes.clone(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: true,
        };
        let stash_depth = if dissolve_run.is_some() {
            1
        } else {
            parser.wikidot_li_pairing_depth()
        };
        parser.stash_wikidot_list_anchor_chrome(stash_depth, anchor, formation_unstarred);
    }
    // Item 88 follow-up: an unflipped (bullet) formation closed on a
    // hash-marked line anchors like a numbered item close, so stash the
    // anchor chrome for the enclosing numbered list to re-emit after its
    // own close (live renders the unclosed none-item shell for
    // muse-probe-x88f-g2-hash-ul-hash-olclose and its same-name twin).
    if !stash_anchor && !flipped_numbered && dissolve_run.is_some() && closer_hash_marker
    {
        let anchor = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![Element::LineBreak]),
                attributes: {
                    let mut item_attributes = AttributeMap::new();
                    item_attributes.insert("style", cow!("list-style: none"));
                    item_attributes
                },
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: true,
        };
        parser.stash_wikidot_list_anchor_chrome(1, anchor, formation_unstarred);
    }
    if let Some((run_depth, run_ltype)) = dissolve_run
        && decompose_siblings.is_none()
    {
        let items = dissolve_list_items(elements.into_iter().next(), flipped_numbered);
        let dissolve_head = entry.current().span_start();
        let dissolved_run_items: Vec<(usize, ListType, Vec<Element<'t>>)> = items
            .into_iter()
            .map(|item| match item {
                ListItem::Elements { elements, .. } => (run_depth, run_ltype, *elements),
                ListItem::SubList { element } => (run_depth, run_ltype, vec![*element]),
            })
            .collect();
        parser.note_wikidot_li_unowned_dissolve(dissolve_head);
        return Ok(Some(LostOwnerBlock {
            control: None,
            body: Vec::new(),
            errors,
            append_unquoted_close_break: false,
            hoisted_list: true,
            sibling_hoisted: false,
            dissolved_run_items: Some(dissolved_run_items),
        }));
    }
    let body = if let Some(sibling_ltype) = decompose_siblings {
        hoist_first_split_list(elements, sibling_ltype)
    } else {
        elements
    };
    Ok(Some(LostOwnerBlock {
        control: quote_loose_control,
        body,
        errors,
        append_unquoted_close_break: false,
        hoisted_list: true,
        sibling_hoisted: decompose_siblings.is_some(),
        dissolved_run_items: None,
    }))
}

fn list_items_as_partials<'t>(first: Option<Element<'t>>) -> Vec<Element<'t>> {
    match first {
        Some(Element::List { items, .. }) => items
            .into_iter()
            .map(|item| Element::Partial(PartialElement::ListItem(item)))
            .collect(),
        _ => Vec::new(),
    }
}

fn dissolve_list_items<'t>(
    first: Option<Element<'t>>,
    flipped_numbered: bool,
) -> Vec<ListItem<'t>> {
    let mut items = match first {
        Some(Element::List { mut items, .. }) => {
            if flipped_numbered
                && matches!(
                    items.last(),
                    Some(ListItem::Elements { elements, attributes })
                        if elements.len() == 1
                            && matches!(elements[0], Element::LineBreak)
                            && attributes.get().get("style").is_some_and(|s| s == "list-style: none")
                )
            {
                items.pop();
            }
            items
        }
        _ => Box::new(Vec::new()),
    };
    items.retain(|item| match item {
        ListItem::Elements { elements, .. } => {
            !elements.iter().all(|e| matches!(e, Element::LineBreak))
        }
        ListItem::SubList { element } => match &**element {
            Element::List { items, .. } => !items.is_empty(),
            _ => true,
        },
    });
    *items
}

fn hoist_first_split_list<'t>(
    elements: Vec<Element<'t>>,
    sibling_ltype: ListType,
) -> Vec<Element<'t>> {
    match elements.into_iter().next() {
        Some(list) => hoisted_split_lists(list, sibling_ltype),
        None => Vec::new(),
    }
}

fn has_matching_close<'r, 't>(
    parser: &Parser<'r, 't>,
    close_name: &'static str,
    owner: LineOwner,
) -> Result<bool, ParseError> {
    let (owner_kind, owner_depth) = match owner {
        LineOwner::Quote { depth } => {
            (crate::parsing::parser::LostOwnerKind::Quote, depth)
        }
        LineOwner::List {
            depth,
            ltype: ListType::Bullet,
        } => (crate::parsing::parser::LostOwnerKind::BulletList, depth),
        LineOwner::List {
            depth,
            ltype: ListType::Numbered,
        } => (crate::parsing::parser::LostOwnerKind::NumberedList, depth),
        LineOwner::List {
            depth,
            ltype: ListType::Generic,
        } => (crate::parsing::parser::LostOwnerKind::GenericList, depth),
        LineOwner::DefinitionList => {
            (crate::parsing::parser::LostOwnerKind::DefinitionList, 0)
        }
    };
    let mut scan = parser.clone();
    let mut visited = Vec::new();
    loop {
        let token_start = scan.current().span_start();
        let start_of_line = scan.start_of_line();
        if let Some(outcome) = scan.lost_owner_scan_outcome((
            close_name,
            owner_kind,
            owner_depth,
            token_start,
            start_of_line,
        )) {
            parser.cache_lost_owner_scan_outcomes(
                close_name,
                owner_kind,
                owner_depth,
                &visited,
                outcome,
            );
            return Ok(outcome);
        }
        visited.push((token_start, start_of_line));
        #[cfg(test)]
        parser.increment_lost_owner_scan_token_visits();

        if let Some(literal_end) = scan.lost_owner_literal_range_end(token_start) {
            while scan.current().token != Token::InputEnd
                && scan.current().span_start() < literal_end
            {
                scan.step()?;
            }
            continue;
        }
        if scan.current().token == Token::LeftComment {
            let mut comment = scan.clone();
            if consume_valid_comment(&mut comment).is_ok() {
                scan.update(&comment);
                continue;
            }
        }

        let mut ignored_break = false;
        let mut ignored_residual_close = None;
        let mut ignored_tail = None;
        if consume_matching_close(
            &mut scan,
            close_name,
            owner,
            &mut ignored_break,
            &mut ignored_residual_close,
            &mut ignored_tail,
        )? {
            parser.cache_lost_owner_scan_outcomes(
                close_name,
                owner_kind,
                owner_depth,
                &visited,
                true,
            );
            return Ok(true);
        }
        if scan.current().token == Token::InputEnd {
            parser.cache_lost_owner_scan_outcomes(
                close_name,
                owner_kind,
                owner_depth,
                &visited,
                false,
            );
            return Ok(false);
        }
        scan.step()?;
    }
}

fn alignment_rule(name: &str) -> Option<(&'static BlockRule, Alignment, &'static str)> {
    match name {
        "<" => Some((&BLOCK_ALIGN_LEFT, Alignment::Left, "<")),
        ">" => Some((&BLOCK_ALIGN_RIGHT, Alignment::Right, ">")),
        "=" => Some((&BLOCK_ALIGN_CENTER, Alignment::Center, "=")),
        "==" => Some((&BLOCK_ALIGN_JUSTIFY, Alignment::Justify, "==")),
        _ => None,
    }
}

fn trim_trailing_physical_break(elements: &mut Vec<Element<'_>>) {
    if matches!(elements.last(), Some(Element::LineBreak)) {
        elements.pop();
        return;
    }
    let Some(Element::Container(container)) = elements.last_mut() else {
        return;
    };
    if container.ctype() == ContainerType::Paragraph
        && matches!(container.elements().last(), Some(Element::LineBreak))
    {
        container.elements_mut().pop();
    }
}

fn append_residual_list_close<'t>(elements: &mut Vec<Element<'t>>, ltype: ListType) {
    let marker = match ltype {
        ListType::Bullet => "*",
        ListType::Numbered => "#",
        ListType::Generic => return,
    };
    if let Some(Element::Container(container)) = elements.last_mut()
        && container.ctype() == ContainerType::Paragraph
    {
        container.elements_mut().push(Element::LineBreak);
        container.elements_mut().push(text!(marker));
        return;
    }
    elements.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        vec![text!(marker)],
        AttributeMap::new(),
    ))));
}

fn current_line_has_quote_owner(parser: &Parser<'_, '_>, required_depth: usize) -> bool {
    parser.start_of_line()
        && parser.current().token == Token::Quote
        && parser.current_slice().len() >= required_depth
}

fn consume_matching_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
    close_name: &str,
    owner: LineOwner,
    append_unquoted_close_break: &mut bool,
    residual_list_close: &mut Option<ListType>,
    close_tail: &mut Option<Cow<'t, str>>,
) -> Result<bool, ParseError> {
    if !parser.start_of_line() {
        return Ok(false);
    }

    for prefixed in [false, true] {
        let mut close = parser.clone();
        if prefixed && !consume_owner_prefix(&mut close, owner)? {
            continue;
        }
        if !prefixed && close.current().token != Token::LeftBlockEnd {
            continue;
        }

        let Ok(name) = close.get_end_block() else {
            continue;
        };
        if !name.eq_ignore_ascii_case(close_name) {
            continue;
        }
        close.get_optional_space()?;
        if !matches!(
            close.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            if !matches!(owner, LineOwner::DefinitionList) {
                continue;
            }
            let source = close.full_text().inner();
            let start = close.current().span_start();
            let end = source[start..]
                .find('\n')
                .map_or(source.len(), |offset| start + offset);
            *close_tail = Some(Cow::Borrowed(source[start..end].trim_end_matches('\r')));
            while close.current().span_start() < end
                && close.current().token != Token::InputEnd
            {
                close.step()?;
            }
            parser.update(&close);
            return Ok(true);
        }
        let trailing_line_break = close.current().token == Token::LineBreak;
        if trailing_line_break {
            close.step()?;
        }
        if matches!(owner, LineOwner::Quote { .. }) && !prefixed && trailing_line_break {
            *append_unquoted_close_break = true;
        }
        if let LineOwner::List { depth, ltype } = owner
            && depth > 0
            && prefixed
        {
            *residual_list_close = Some(ltype);
        }
        parser.update(&close);
        return Ok(true);
    }

    Ok(false)
}

fn consume_owner_prefix(
    parser: &mut Parser<'_, '_>,
    owner: LineOwner,
) -> Result<bool, ParseError> {
    match owner {
        LineOwner::Quote { depth } => {
            if parser.current().token != Token::Quote
                || parser.current_slice().len() != depth
            {
                return Ok(false);
            }
            parser.step()?;
            parser.get_optional_space()?;
            Ok(true)
        }
        LineOwner::DefinitionList => {
            if parser.current().token != Token::Colon {
                return Ok(false);
            }
            parser.step()?;
            parser.get_optional_space()?;
            Ok(true)
        }
        LineOwner::List { depth, ltype } => {
            if depth > 0 {
                if parser.current().token != Token::Whitespace
                    || parser.current_slice().len() != depth
                {
                    return Ok(false);
                }
                parser.step()?;
            }
            let expected = match ltype {
                ListType::Bullet => Token::BulletItem,
                ListType::Numbered => Token::NumberedItem,
                ListType::Generic => return Ok(false),
            };
            if parser.current().token != expected {
                return Ok(false);
            }
            parser.step()?;
            if parser.current().token != Token::Whitespace {
                return Ok(false);
            }
            parser.step()?;
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn with_lost(
        source: &str,
        owner: LineOwner,
        test: impl FnOnce(Option<LostOwnerBlock<'_>>),
    ) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        test(try_consume_lost_owner_block(&mut parser, owner).unwrap());
    }

    #[test]
    fn rejected_lazy_line_candidate_collects_footnotes_once() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        // The heading line after the list-owned collapsible close is parsed
        // speculatively as a lazy continuation and rejected as not
        // paragraph-safe; the real parse must still collect each footnote
        // exactly once.
        let mut source = "* [[collapsible show=\"+\" hide=\"-\"]]\nbody\n[[/collapsible]]\n++ head [[footnote]]n1[[/footnote]]\nafter[[footnote]]n2[[/footnote]]".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(tree.footnotes.len(), 2, "{source}");
        #[cfg(feature = "html")]
        {
            use crate::render::{Render, html::HtmlRender};
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(html.contains("footnote-1"), "{html}");
            assert!(html.contains("footnote-2"), "{html}");
            assert!(!html.contains("footnote-3"), "{html}");
        }
    }

    #[test]
    fn lost_quote_owner_parses_unquoted_body_and_consumes_marked_close() {
        with_lost(
            "[[div]]\nbody\n> [[/div]]",
            LineOwner::Quote { depth: 1 },
            |lost| {
                let lost = lost.unwrap();
                assert!(lost.control.is_none());
                assert!(!lost.body.is_empty());
            },
        );
    }

    #[test]
    fn fully_quoted_body_keeps_normal_block_authority() {
        with_lost(
            "[[div]]\n> body\n> [[/div]]",
            LineOwner::Quote { depth: 1 },
            |lost| assert!(lost.is_none()),
        );
    }

    #[test]
    fn missing_lost_owner_closes_scan_each_token_once() {
        let source = "[[div]]\nbody\n".repeat(256);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();

        let mut openers = 0;
        while parser.current().token != Token::InputEnd {
            if parser.current().token == Token::LeftBlock {
                assert!(
                    try_consume_lost_owner_block(
                        &mut parser,
                        LineOwner::Quote { depth: 1 },
                    )
                    .unwrap()
                    .is_none()
                );
                openers += 1;
            }
            parser.step().unwrap();
        }

        assert_eq!(openers, 256);
        assert!(
            parser.lost_owner_scan_token_visits() <= tokenization.tokens().len(),
            "visited {} tokens for {} input tokens",
            parser.lost_owner_scan_token_visits(),
            tokenization.tokens().len(),
        );
    }

    #[test]
    fn lost_owner_operation_count_scales_with_input_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for repetitions in [32, 64, 128, 256, 512] {
            let source = "[[div]]\nbody\n".repeat(repetitions);
            let tokenization = crate::tokenize(&source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();

            while parser.current().token != Token::InputEnd {
                if parser.current().token == Token::LeftBlock {
                    assert!(
                        try_consume_lost_owner_block(
                            &mut parser,
                            LineOwner::Quote { depth: 1 },
                        )
                        .unwrap()
                        .is_none()
                    );
                }
                parser.step().unwrap();
            }

            assert!(
                parser.lost_owner_scan_token_visits() <= tokenization.tokens().len(),
                "{repetitions} repetitions visited {} tokens for {} input tokens",
                parser.lost_owner_scan_token_visits(),
                tokenization.tokens().len(),
            );
        }
    }

    #[test]
    fn literal_owner_closes_do_not_satisfy_lost_owner_lookahead() {
        let unit = concat!(
            "[[div]]\n",
            "[[code]]\n[[/div]]\n[[/code]]\n",
            "[[raw]]\n[[/div]]\n[[/raw]]\n",
            "[[html]]\n[[/div]]\n[[/html]]\n",
            "@@[[/div]]@@\n",
            "[!-- [[/div]] --]\n",
        );
        let source = unit.repeat(128);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();

        let mut openers = 0;
        while parser.current().token != Token::InputEnd {
            let start = parser.current().span_start();
            if parser.current().token == Token::LeftBlock
                && source[start..].starts_with("[[div]]")
            {
                assert!(
                    try_consume_lost_owner_block(
                        &mut parser,
                        LineOwner::Quote { depth: 1 },
                    )
                    .unwrap()
                    .is_none()
                );
                openers += 1;
            }
            parser.step().unwrap();
        }

        assert_eq!(openers, 128);
        assert!(
            parser.lost_owner_scan_token_visits() <= tokenization.tokens().len(),
            "visited {} tokens for {} input tokens",
            parser.lost_owner_scan_token_visits(),
            tokenization.tokens().len(),
        );
    }

    #[test]
    fn lost_owner_close_cache_keeps_list_depths_separate() {
        let source = "[[div]]\n * [[/div]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        let crate::parsing::rule::impls::block::BlockHeadName { name, in_head, .. } =
            parser.get_block_name(false).unwrap();
        assert!(name.eq_ignore_ascii_case("div"));
        parser.set_block(&BLOCK_DIV);
        let (_, body_start) = parser
            .get_head_map_with_body_start_wikidot(&BLOCK_DIV, in_head)
            .unwrap();
        assert_eq!(body_start, BlockBodyStart::NextPhysicalLine);

        assert!(
            has_matching_close(
                &parser,
                "div",
                LineOwner::List {
                    depth: 1,
                    ltype: ListType::Bullet,
                },
            )
            .unwrap()
        );
        assert!(
            !has_matching_close(
                &parser,
                "div",
                LineOwner::List {
                    depth: 2,
                    ltype: ListType::Bullet,
                },
            )
            .unwrap()
        );
    }
}

#[cfg(test)]
mod targeted_line_owner_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, CollapsibleElement, Container, ContainerType, Element, ListItem,
        ListType, PartialElement, WikidotBlockShell,
    };

    fn list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    #[test]
    fn targeted_line_owner_helpers_cover_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[/div]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!first_matching_close_is_unprefixed(
            &parser,
            "div",
            1,
            ListType::Generic
        ));
        assert!(first_matching_close_is_unprefixed(
            &parser,
            "div",
            1,
            ListType::Bullet
        ));
        let tokenization = crate::tokenize("  x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!first_matching_close_is_unprefixed(
            &parser,
            "div",
            1,
            ListType::Bullet
        ));
        let tokenization = crate::tokenize(" [[/div]]");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!first_matching_close_is_unprefixed(
            &parser,
            "div",
            1,
            ListType::Bullet
        ));

        assert_eq!(
            wikidot_anchor_follower_after_close("x", 0, true, false),
            WikidotAnchorFollower::EndOfInput
        );
        assert_eq!(
            wikidot_anchor_follower_after_close("x\n", 0, true, false),
            WikidotAnchorFollower::EndOfInput
        );
        assert_eq!(
            wikidot_anchor_follower_after_close("x\n   \n", 0, true, false),
            WikidotAnchorFollower::EndOfInput
        );
        assert_eq!(
            wikidot_anchor_follower_after_close("\n ----", 0, false, true),
            WikidotAnchorFollower::BlockKeep
        );
        assert_eq!(
            wikidot_anchor_follower_after_close("\n\n----", 0, false, true),
            WikidotAnchorFollower::BlockBlank { blank: true }
        );

        assert_eq!(
            classify_anchor_follower_line("----", true),
            WikidotAnchorFollower::BlockBlank { blank: true }
        );
        assert_eq!(
            classify_anchor_follower_line("----", false),
            WikidotAnchorFollower::BlockKeep
        );
        assert_eq!(
            classify_anchor_follower_line("+ x", true),
            WikidotAnchorFollower::BlockBlank { blank: true }
        );
        assert_eq!(
            classify_anchor_follower_line("+ x", false),
            WikidotAnchorFollower::BlockKeep
        );
        assert_eq!(
            classify_anchor_follower_line("> x", true),
            WikidotAnchorFollower::BlockBlank { blank: true }
        );
        assert_eq!(
            classify_anchor_follower_line("> x", false),
            WikidotAnchorFollower::BlockKeep
        );
        assert_eq!(
            classify_anchor_follower_line("* x", true),
            WikidotAnchorFollower::ListHead { blank: true }
        );
        assert_eq!(
            classify_anchor_follower_line("|| x ||", true),
            WikidotAnchorFollower::TableBlank
        );
        assert_eq!(
            classify_anchor_follower_line("[[code]]x[[/code]]", true),
            WikidotAnchorFollower::CodeBlock { blank: true }
        );
        assert_eq!(
            classify_anchor_follower_line("[[math_]]x[[/math]]", false),
            WikidotAnchorFollower::MathBlock { blank: false }
        );
        assert_eq!(
            classify_anchor_follower_line("[[div]]x[[/div]]", false),
            WikidotAnchorFollower::InlineRun { blank: false }
        );
        assert_eq!(
            classify_anchor_follower_line("[[div]]x", true),
            WikidotAnchorFollower::BlockBlank { blank: true }
        );
        assert_eq!(
            classify_anchor_follower_line("[[foo]]x", false),
            WikidotAnchorFollower::BlockKeep
        );
        assert!(!wikidot_single_line_pair("[[ ]]"));
        assert!(wikidot_single_line_pair("[[div]]x[[/div]]"));

        assert!(
            hoisted_split_lists(Element::Text(cow!("x")), ListType::Bullet).is_empty()
        );
        let mut builder = HoistedSeqBuilder::default();
        push_hoisted_seq(
            &mut builder,
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(list(Vec::new())),
            })),
        );
        assert_eq!(builder.parts.len(), 1);
        let mut builder = HoistedSeqBuilder::default();
        push_hoisted_seq(
            &mut builder,
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(Element::Text(cow!("x"))),
            })),
        );
        assert!(builder.parts.is_empty());
        assert!(builder.rest.is_empty());
        let mut builder = HoistedSeqBuilder::default();
        push_hoisted_seq(&mut builder, Element::Text(cow!("x")));
        push_hoisted_seq(&mut builder, Element::Text(cow!("y")));
        assert!(builder.parts.is_empty());
        builder.flush_rest();
        assert_eq!(builder.parts.len(), 1);
        let mut parts = Vec::new();
        let mut current = Vec::new();
        let mut armed = false;
        collect_hoisted_chunk_item(
            item(vec![Element::Text(cow!("x"))]),
            &mut parts,
            &mut current,
            &mut armed,
        );
        assert_eq!(current.len(), 1);
        assert!(!hoisted_item_contains_frame(&ListItem::SubList {
            element: Box::new(Element::Text(cow!("x"))),
        }));
        assert!(!hoisted_item_contains_collapsible(&ListItem::SubList {
            element: Box::new(Element::Text(cow!("x"))),
        }));
        assert!(hoisted_item_contains_collapsible(&ListItem::SubList {
            element: Box::new(Element::Collapsible(Box::new(CollapsibleElement {
                elements: Vec::new(),
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: AttributeMap::new(),
                start_open: false,
                show_text: None,
                hide_text: None,
                show_top: true,
                show_bottom: true,
            }))),
        }));
        let mut leaves = Vec::new();
        collect_hoisted_leaf_items(
            ListItem::SubList {
                element: Box::new(Element::Text(cow!("x"))),
            },
            &mut leaves,
        );
        let mut leaves = Vec::new();
        collect_hoisted_leaf_items(
            ListItem::SubList {
                element: Box::new(list(vec![item(vec![Element::Text(cow!("x"))])])),
            },
            &mut leaves,
        );
        assert!(!leaves.is_empty());
        let mut leaves = Vec::new();
        collect_hoisted_leaf_items(
            item(vec![
                list(vec![item(vec![Element::Text(cow!("x"))])]),
                Element::LineBreak,
                Element::Text(cow!("rest")),
            ]),
            &mut leaves,
        );
        assert!(!leaves.is_empty());

        let mut lists = Vec::new();
        let mut rest = Vec::new();
        partition_hoisted_elements(
            vec![
                Element::Partial(PartialElement::ListItem(ListItem::Elements {
                    elements: Box::new(vec![Element::Text(cow!("x"))]),
                    attributes: AttributeMap::new(),
                })),
                Element::Partial(PartialElement::ListItem(ListItem::SubList {
                    element: Box::new(list(Vec::new())),
                })),
                Element::Partial(PartialElement::ListItem(ListItem::SubList {
                    element: Box::new(Element::Text(cow!("x"))),
                })),
                list(Vec::new()),
                Element::Text(cow!("y")),
            ],
            &mut lists,
            &mut rest,
        );
        assert_eq!(lists.len(), 2);
        assert_eq!(rest.len(), 2);

        assert!(hoisted_item_is_empty(&ListItem::SubList {
            element: Box::new(list(Vec::new())),
        }));
        assert!(!hoisted_item_is_empty(&ListItem::SubList {
            element: Box::new(Element::Text(cow!("x"))),
        }));
        assert!(hoisted_element_is_empty(&Element::Partial(
            PartialElement::ListItem(item(vec![Element::LineBreak]))
        )));
        assert!(hoisted_element_is_empty(&list(Vec::new())));
        assert!(!hoisted_element_is_empty(&Element::Text(cow!("x"))));

        let mut elements = Vec::new();
        append_residual_list_close(&mut elements, ListType::Generic);
        assert!(elements.is_empty());
        append_residual_list_close(&mut elements, ListType::Bullet);
        assert_eq!(elements.len(), 1);
        crate::test::element_container_mut(&mut elements[0])
            .expect("residual list container")
            .elements_mut()
            .push(Element::Text(cow!("x")));
        append_residual_list_close(&mut elements, ListType::Numbered);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![Element::LineBreak];
        trim_trailing_physical_break(&mut elements);
        assert!(elements.is_empty());
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::LineBreak],
            AttributeMap::new(),
        )))];
        trim_trailing_physical_break(&mut elements);
        assert!(
            crate::test::element_container(&elements[0])
                .expect("paragraph container")
                .elements()
                .is_empty()
        );
        let mut elements = vec![Element::Text(cow!("x"))];
        trim_trailing_physical_break(&mut elements);
        assert_eq!(elements.len(), 1);

        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let _ = has_matching_close(
            &parser,
            "div",
            LineOwner::List {
                depth: 1,
                ltype: ListType::Generic,
            },
        );
        let mut p = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            consume_owner_prefix(
                &mut p,
                LineOwner::List {
                    depth: 0,
                    ltype: ListType::Generic,
                }
            ),
            Ok(false)
        );
    }

    #[test]
    fn hoisted_chunk_sequence_covers_list_and_explicit_paths() {
        let mut builder = HoistedSeqBuilder::default();
        push_hoisted_seq(&mut builder, Element::Text(cow!("a")));
        push_hoisted_seq(
            &mut builder,
            list(vec![item(vec![Element::Text(cow!("b"))])]),
        );
        push_hoisted_seq(&mut builder, Element::Text(cow!("c")));
        assert_eq!(builder.parts.len(), 2);
        assert_eq!(builder.rest.len(), 1);

        let mut builder = HoistedSeqBuilder::default();
        push_hoisted_seq(
            &mut builder,
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements: Box::new(vec![
                    Element::Text(cow!("nested")),
                    list(vec![item(vec![Element::Text(cow!("inner"))])]),
                ]),
                attributes: AttributeMap::new(),
            })),
        );
        assert_eq!(builder.parts.len(), 2);
        assert!(builder.rest.is_empty());

        let collapsible = || {
            Element::Collapsible(Box::new(CollapsibleElement {
                elements: Vec::new(),
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: AttributeMap::new(),
                start_open: false,
                show_text: None,
                hide_text: None,
                show_top: true,
                show_bottom: true,
            }))
        };
        let frame = || {
            Element::Partial(PartialElement::WikidotBlockOpen(WikidotBlockShell::Note {
                head: 0,
                outer_close_eof: false,
            }))
        };

        let mut parts = Vec::new();
        let mut current = Vec::new();
        let mut armed = false;
        collect_hoisted_chunk_item(
            item(vec![
                Element::Text(cow!("pre")),
                list(vec![
                    item(vec![collapsible()]),
                    item(vec![frame()]),
                    item(vec![Element::Text(cow!("leaf"))]),
                ]),
                Element::Text(cow!("post")),
            ]),
            &mut parts,
            &mut current,
            &mut armed,
        );
        assert!(armed);

        let mut parts = Vec::new();
        let mut current = Vec::new();
        let mut armed = false;
        collect_hoisted_chunk_item(
            item(vec![
                Element::Text(cow!("pre")),
                list(vec![item(vec![Element::Text(cow!("plain"))])]),
            ]),
            &mut parts,
            &mut current,
            &mut armed,
        );
        assert!(!armed);

        let explicit = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![item(vec![Element::Text(cow!("explicit"))])]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut parts = Vec::new();
        let mut current = Vec::new();
        let mut armed = true;
        collect_hoisted_chunk_item(
            item(vec![explicit]),
            &mut parts,
            &mut current,
            &mut armed,
        );
        assert!(armed);
    }
}

#[cfg(test)]
mod targeted_line_owner_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn parser_at_left_block<'r, 't>(
        tokenization: &'r crate::Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new(tokenization, page_info, settings);
        while parser.current().token != Token::LeftBlock {
            assert_ne!(parser.current().token, Token::InputEnd);
            parser.step().expect("left block token");
        }
        parser
    }

    #[test]
    fn line_owner_batch4_direct_helpers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("xx");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!first_matching_close_is_unprefixed(
            &parser,
            "div",
            1,
            ListType::Bullet
        ));

        assert_eq!(
            wikidot_anchor_follower_after_close("x\n   ", 2, false, false),
            WikidotAnchorFollower::EndOfInput
        );
        assert_eq!(
            wikidot_anchor_follower_after_close("x\n", 0, true, true),
            WikidotAnchorFollower::EndOfInput
        );

        let tokenization =
            crate::tokenize("\u{5b}\u{5b}note class=\"x\"]]\nbody\n\u{5b}\u{5b}/note]]");
        let mut parser = parser_at_left_block(&tokenization, &page_info, &settings);
        assert!(
            try_consume_lost_owner_block(&mut parser, LineOwner::DefinitionList)
                .expect("parse")
                .is_none()
        );

        let tokenization =
            crate::tokenize("\u{5b}\u{5b}note]]\nbody\n\u{5b}\u{5b}/note]]");
        let mut parser = parser_at_left_block(&tokenization, &page_info, &settings);
        let lost = try_consume_lost_owner_block(&mut parser, LineOwner::DefinitionList)
            .expect("parse")
            .expect("note block");
        assert!(lost.control.is_none());
    }
}

#[cfg(test)]
mod targeted_line_owner_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, ListType};

    #[test]
    fn line_owner_batch5_literal_list_alignment_non_actionable() {
        use crate::parsing::ExtractedToken;

        fn tok(
            token: Token,
            slice: &str,
            span: std::ops::Range<usize>,
        ) -> ExtractedToken {
            ExtractedToken::new(token, slice, span)
        }

        let source = "\u{5b}\u{5b}\u{5b}\u{5b}iftags -zzz]]=\u{5b}\u{5b}/iftags]]]]\nbody\n\u{5b}\u{5b}/=]]";
        let base = crate::tokenize(source);
        let custom = base.with_tokens(vec![
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 0..2),
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 2..4),
            tok(Token::Identifier, "iftags", 4..10),
            tok(Token::Whitespace, " ", 10..11),
            tok(Token::Other, "-", 11..12),
            tok(Token::Identifier, "zzz", 12..15),
            tok(Token::RightBlock, "]]", 15..17),
            tok(Token::Equals, "=", 17..18),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 18..21),
            tok(Token::Identifier, "iftags", 21..27),
            tok(Token::RightBlock, "]]", 27..29),
            tok(Token::RightBlock, "]]", 29..31),
            tok(Token::LineBreak, "\n", 31..32),
            tok(Token::Identifier, "body", 32..36),
            tok(Token::LineBreak, "\n", 36..37),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 37..40),
            tok(Token::Equals, "=", 40..41),
            tok(Token::RightBlock, "]]", 41..43),
            tok(Token::InputEnd, "", 43..43),
        ]);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let result = try_consume_literal_list_alignment(&mut parser, 1, ListType::Bullet);
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn line_owner_batch5_absorb_lazy_lines_error() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("abc");
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        parser.step().expect("identifier");
        let mut body = Vec::new();
        let mut errors = Vec::new();
        absorb_post_close_lazy_lines(&mut parser, &mut body, &mut errors);
        assert!(body.is_empty());

        let tokenization = crate::tokenize("abc\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let mut body = Vec::new();
        let mut errors = Vec::new();
        absorb_post_close_lazy_lines(&mut parser, &mut body, &mut errors);
        assert!(!body.is_empty());

        let source = "abc\n\n";
        let tok =
            |token, slice: &'static str, span| ExtractedToken::new(token, slice, span);
        let custom = crate::tokenize(source).with_tokens(vec![
            tok(Token::Identifier, "abc", 0..3),
            tok(Token::LineBreak, "\n", 3..4),
            tok(Token::LineBreak, "\n", 4..5),
            tok(Token::InputEnd, "", 5..5),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        let mut body = Vec::new();
        let mut errors = Vec::new();
        absorb_post_close_lazy_lines(&mut parser, &mut body, &mut errors);
        assert!(!body.is_empty());
        assert_eq!(parser.current().token, Token::InputEnd);
    }

    #[test]
    fn line_owner_batch5_dissolve_numbered_list_candidates() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}ol]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n",
            "\u{5b}\u{5b}ol]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\nx",
            "\u{5b}\u{5b}ol]]\n\u{5b}\u{5b}/ol]]\n",
            "\u{5b}\u{5b}ol]]\n\u{5b}\u{5b}/ol]]\nx",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}/ul]]\n",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}/ul]]\nx",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("left block");
            }
            parser.set_wikidot_li_pairing_depth(1);
            let _ = try_consume_lost_owner_block(
                &mut parser,
                LineOwner::List {
                    depth: 1,
                    ltype: ListType::Numbered,
                },
            );
            let _ = Element::LineBreak;
        }
    }

    #[test]
    fn line_owner_batch5_implied_flipped_numbered_list() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected_score, has_trailing_break) in [
            (
                "\u{5b}\u{5b}ol]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n",
                "",
                true,
            ),
            (
                "\u{5b}\u{5b}ol_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n",
                "scored",
                false,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("left block");
            }
            let lost = try_consume_lost_owner_block(
                &mut parser,
                LineOwner::List {
                    depth: 1,
                    ltype: ListType::Numbered,
                },
            )
            .expect("parse")
            .expect("lost list");
            assert!(lost.hoisted_list);
            assert_eq!(lost.body.len(), if has_trailing_break { 2 } else { 1 });
            assert_eq!(
                matches!(lost.body.get(1), Some(Element::LineBreak)),
                has_trailing_break
            );
            assert!(matches!(
                lost.body.first(),
                Some(Element::List {
                    ltype: ListType::Bullet,
                    attributes,
                    wikidot_unclosed: true,
                    ..
                }) if attributes
                    .get()
                    .get(WIKIDOT_IMPLIED_LIST_MARKER)
                    .is_some_and(|value| value == expected_score)
            ));
        }
    }

    #[test]
    fn line_owner_list_fallback_helpers_cover_non_list_and_empty() {
        assert!(list_items_as_partials(None).is_empty());
        assert!(list_items_as_partials(Some(Element::LineBreak)).is_empty());
        assert!(dissolve_list_items(None, false).is_empty());
        let non_list_sub = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::LineBreak),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        assert_eq!(dissolve_list_items(Some(non_list_sub), false).len(), 1);
        assert!(hoist_first_split_list(Vec::new(), ListType::Bullet).is_empty());
    }

    #[test]
    fn li_gate_line_tables_match_the_reference_scans() {
        // The per-parse line tables that answer the li gate queries must
        // agree with the direct scans on every input and position,
        // including cuts through marker runs and closer lines.
        let line_kinds = [
            "",
            "x",
            "[[ul]]",
            "[[li]]",
            "[[/li]]",
            "  [[/li]]  ",
            "\t[[/li]]",
            "[[/LI]]",
            "[[/li]] x",
            "x [[/li]]",
            "** deep",
            "* shallow",
            "**x notdeep",
            "# # deep",
            "* * deep",
            "** [[/li]]",
            "> ** quoted deep",
            "𐐀** unicode",
        ];
        let mut documents: Vec<String> = Vec::new();
        for &a in &line_kinds {
            documents.push(format!("{a}\n"));
            documents.push(a.to_string());
            for &b in &line_kinds {
                documents.push(format!("{a}\n{b}\n"));
                for &c in &line_kinds {
                    documents.push(format!("{a}\n{b}\n{c}"));
                }
            }
        }
        documents.push("[[ul]]\n[[li]]\n** deep\n[[/li]]\n[[/ul]]\n".to_string());
        documents.push("[[li]]\r\n** deep\r\n[[/li]]\r\n".to_string());
        documents.push("**\n**[[/li]]\n".to_string());
        for source in &documents {
            let closes = own_line_li_close_table(source);
            let deep = deep_marker_line_table(source);
            let mut positions: Vec<usize> = (0..=source.len())
                .filter(|pos| source.is_char_boundary(*pos))
                .collect();
            positions.push(source.len());
            for &from in &positions {
                assert_eq!(
                    own_line_li_close_after(source, from),
                    own_line_li_close_after_in_table(&closes, source, from),
                    "own-line close mismatch in {source:?} from {from}",
                );
                for &to in &positions {
                    assert_eq!(
                        body_has_deep_marker(source, from, to),
                        body_has_deep_marker_in_table(&deep, source, from, to),
                        "deep marker mismatch in {source:?} from {from} to {to}",
                    );
                }
            }
        }
    }
}
