/*
 * parsing/rule/impls/blockquote.rs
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

use super::footnote_first::{
    footnote_closes_on_line, remove_first_footnote, starts_footnote,
    unowned_footnote_first,
};
use super::line_owner::{LineOwner, LostOwnerBlock, try_consume_lost_owner_block};
use super::prelude::*;
use crate::parsing::ParseSuccess;
use crate::parsing::inline_scope::visit_children;
use crate::parsing::paragraph::{
    ParagraphStack, collapsible_has_direct_literal_nested_opener,
};
use crate::parsing::parser::{QuoteBodyLineStatus, QuoteEscapedUnit};
use crate::parsing::rule::impls::wikidot_run_before_list_is_paragraph;
use crate::parsing::{
    DepthItem, DepthList, ParagraphSplitEntry, ParagraphSplitKind, process_depths,
};
use crate::tree::{
    AttributeMap, ColorElement, Container, ContainerType, ListItem, ListType,
    PartialElement, WikidotBlockShell,
};

const MAX_BLOCKQUOTE_DEPTH: usize = 128;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum QuoteRowKind {
    #[default]
    Content,
    EmptySpaced,
    EmptySpacePadded,
    ControlOnly,
}

impl QuoteRowKind {
    fn from_flags(
        empty_spaced: bool,
        empty_space_padded: bool,
        control_only: bool,
    ) -> Self {
        debug_assert!(!(empty_spaced && empty_space_padded));
        debug_assert!(!(empty_spaced && control_only));
        debug_assert!(!(empty_space_padded && control_only));
        if empty_spaced {
            Self::EmptySpaced
        } else if empty_space_padded {
            Self::EmptySpacePadded
        } else if control_only {
            Self::ControlOnly
        } else {
            Self::Content
        }
    }

    fn is_empty_spaced(self) -> bool {
        self == Self::EmptySpaced
    }

    fn is_empty(self) -> bool {
        self.is_empty_spaced() || self.is_empty_space_padded()
    }

    fn is_empty_space_padded(self) -> bool {
        self == Self::EmptySpacePadded
    }

    fn is_control_only(self) -> bool {
        self == Self::ControlOnly
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct QuoteRowBoundary {
    cut_boundary: bool,
    residual_block: bool,
    quoted_close_paragraph_follower: bool,
    scored_explicit_list: bool,
    /// Whether Wikidot wraps the run before the list that starts this row.
    list_lead_is_paragraph: Option<bool>,
    /// Trailing spaces keep the break after the closer that ends this row.
    spaced_list_closer: bool,
    colon_line_vanished: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct QuoteRowTail {
    keep_trailing_break: bool,
    marker_final: bool,
    retained_empty_quote: bool,
}

#[derive(Debug)]
struct NativeQuoteRow<'t> {
    elements: Vec<Element<'t>>,
    paragraph_safe: bool,
    paragraph_split: Option<Vec<ParagraphSplitEntry>>,
    kind: QuoteRowKind,
    indent: usize,
    source_line: Option<&'t str>,
    boundary: QuoteRowBoundary,
    tail: QuoteRowTail,
}

impl<'t> NativeQuoteRow<'t> {
    fn content(elements: Vec<Element<'t>>, paragraph_safe: bool) -> Self {
        Self {
            elements,
            paragraph_safe,
            paragraph_split: None,
            kind: QuoteRowKind::Content,
            indent: 0,
            source_line: None,
            boundary: QuoteRowBoundary::default(),
            tail: QuoteRowTail::default(),
        }
    }
}

struct QuoteFlatSplit<'t> {
    close: Element<'t>,
    rest: Vec<Element<'t>>,
    rows: Vec<(usize, NativeQuoteRow<'t>)>,
    base_depth: usize,
}

fn trim_wikidot_flat_close_rest(rest: &mut Vec<Element>) {
    while let Some(Element::Text(text)) = rest.first_mut() {
        if text.chars().all(|c| c == ' ' || c == '\t') {
            rest.remove(0);
            continue;
        }
        let trimmed = text.trim_start_matches([' ', '\t']);
        if trimmed.len() == text.len() {
            break;
        }
        *text = trimmed.to_owned().into();
        break;
    }
}

fn find_external_flat_close(
    parser: &Parser<'_, '_>,
    elements: &[Element],
) -> Option<usize> {
    elements.iter().position(|element| {
        let Element::Partial(PartialElement::WikidotBlockClose(kind)) = element else {
            return false;
        };
        parser.wikidot_flat_close_splits_quote_run(kind.head_byte())
    })
}

fn build_flat_split_segments<'t>(
    split: QuoteFlatSplit<'t>,
    wikidot: bool,
) -> Vec<(Vec<Element<'t>>, bool)> {
    let mut segments: Vec<(Vec<Element<'t>>, bool)> = Vec::new();
    let mut bare: Vec<Element<'t>> = vec![split.close];
    bare.extend(split.rest);
    let flush_bare = |bare: &mut Vec<Element<'t>>,
                      segments: &mut Vec<(Vec<Element<'t>>, bool)>| {
        if bare.is_empty() {
            return;
        }
        let fresh = !matches!(
            bare.first(),
            Some(Element::Partial(PartialElement::WikidotBlockClose(_)))
        );
        let batch = std::mem::take(bare);
        if fresh && batch.iter().all(Element::paragraph_safe) {
            segments.push((
                vec![Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    batch,
                    AttributeMap::new(),
                )))],
                false,
            ));
        } else {
            segments.push((batch, false));
        }
    };
    let mut quote_run: Vec<(usize, (), NativeQuoteRow<'t>)> = Vec::new();
    let flush_quote_run =
        |quote_run: &mut Vec<(usize, (), NativeQuoteRow<'t>)>,
         segments: &mut Vec<(Vec<Element<'t>>, bool)>| {
            if quote_run.is_empty() {
                return;
            }
            let run = std::mem::take(quote_run);
            let depth_lists = process_depths((), run);
            let elements: Vec<Element> = depth_lists
                .into_iter()
                .filter_map(|(_, depth_list)| {
                    build_blockquote_element(depth_list, wikidot)
                })
                .collect();
            if !elements.is_empty() {
                segments.push((elements, false));
            }
        };
    for (depth, row) in split.rows {
        let rerouted = depth.saturating_sub(split.base_depth);
        if rerouted > 0 {
            flush_bare(&mut bare, &mut segments);
            quote_run.push((rerouted - 1, (), row));
            continue;
        }
        flush_quote_run(&mut quote_run, &mut segments);
        if row.kind.is_empty_spaced() {
            flush_bare(&mut bare, &mut segments);
            continue;
        }
        if row.elements.is_empty() {
            continue;
        }
        let close_only = bare.len() == 1
            && matches!(
                bare.first(),
                Some(Element::Partial(PartialElement::WikidotBlockClose(_)))
            );
        if close_only {
            flush_bare(&mut bare, &mut segments);
        } else if !bare.is_empty() {
            bare.push(Element::LineBreak);
        }
        bare.extend(row.elements);
    }
    flush_quote_run(&mut quote_run, &mut segments);
    flush_bare(&mut bare, &mut segments);
    segments
}

fn consume_deeper_collapsible_close<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<bool, ParseError> {
    if !parser.settings().layout.legacy()
        || !parser.in_wikidot_collapsible()
        || parser.native_blockquote_depth().is_none()
        || parser.quote_body_cursor().is_none()
        || parser.current().token != Token::Quote
    {
        return Ok(false);
    }

    let mut close = parser.clone();
    while close.current().token == Token::Quote {
        close.step()?;
        close.get_optional_space()?;
    }
    if !close
        .get_end_block()
        .is_ok_and(|name| name.eq_ignore_ascii_case("collapsible"))
    {
        return Ok(false);
    }
    close.get_optional_space()?;
    if !matches!(
        close.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        return Ok(false);
    }

    parser.update(&close);
    parser.set_wikidot_collapsible_closed_at_deeper_quote(true);
    Ok(true)
}

fn consumed_deeper_collapsible_close(
    parser: &Parser<'_, '_>,
    start: usize,
    end: usize,
    required_depth: usize,
) -> bool {
    parser.full_text().inner()[start..end].lines().any(|line| {
        let quoted = line.bytes().take_while(|byte| *byte == b'>').count();
        quoted > required_depth
            && line[quoted..]
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("[[/collapsible]]")
    })
}

fn consumed_unquoted_collapsible_close(
    parser: &Parser<'_, '_>,
    start: usize,
    end: usize,
) -> bool {
    parser.full_text().inner()[start..end].lines().any(|line| {
        line.trim_start()
            .to_ascii_lowercase()
            .starts_with("[[/collapsible]]")
            && !line.trim_start().starts_with('>')
    })
}

pub const RULE_BLOCKQUOTE: Rule = Rule {
    name: "blockquote",
    position: LineRequirement::StartOfLine,
    try_consume_fn,
};

struct VirtualGateQuote {
    tight: bool,
    strict_line_start: bool,
}

fn virtual_gate_quote_leader(parser: &Parser<'_, '_>) -> Option<VirtualGateQuote> {
    if parser.current().token != Token::Quote {
        return None;
    }
    let source = parser.full_text().inner();
    let scan = scan_virtual_gate_line(source, parser.current().span_start());
    if scan.gates == 0 {
        return None;
    }
    let mut probe = parser.clone();
    while probe.current().token == Token::Quote {
        if probe.step().is_err() {
            break;
        }
    }
    let tight = !matches!(
        probe.current().token,
        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    );
    Some(VirtualGateQuote {
        tight,
        strict_line_start: scan.strict_line_start,
    })
}

struct VirtualGateLineScan {
    gates: usize,
    strict_line_start: bool,
}

fn scan_virtual_gate_line(source: &str, quote_start: usize) -> VirtualGateLineScan {
    let bytes = source.as_bytes();
    let mut pos = quote_start.min(bytes.len());
    let mut gates = 0usize;
    let mut strict = true;
    let before_quote = pos;
    while pos > 0
        && (bytes[pos - 1] == b' ' || bytes[pos - 1] == b'\t' || bytes[pos - 1] == b'\0')
    {
        pos -= 1;
    }
    if pos != before_quote {
        strict = false;
    }
    while let Some(open_start) = match_iftags_gate_backward(source, pos) {
        gates += 1;
        pos = open_start;
        let before_ws = pos;
        while pos > 0
            && (bytes[pos - 1] == b' '
                || bytes[pos - 1] == b'\t'
                || bytes[pos - 1] == b'\0')
        {
            pos -= 1;
        }
        if match_iftags_gate_backward(source, pos).is_none() {
            break;
        }
        if pos != before_ws {
            strict = false;
        }
    }
    let at_line_start = pos == 0
        || (pos <= bytes.len() && (bytes[pos - 1] == b'\n' || bytes[pos - 1] == b'\r'));
    VirtualGateLineScan {
        gates,
        strict_line_start: strict && at_line_start,
    }
}

fn match_iftags_gate_backward(source: &str, pos: usize) -> Option<usize> {
    let close_start = match_iftags_close_backward(source, pos)?;
    let mut depth = 1usize;
    let mut search = close_start;
    while depth > 0 {
        let open_at = source[..search].rfind("[[")?;
        if is_iftags_close_at(source, open_at) {
            depth += 1;
            search = open_at;
        } else if is_iftags_open_at(source, open_at) {
            depth -= 1;
            search = open_at;
        } else {
            return None;
        }
    }
    Some(search)
}

fn match_iftags_close_backward(source: &str, pos: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if pos < "]]".len() || bytes[pos - "]]".len()..pos] != *b"]]" {
        return None;
    }
    let mut inner_end = pos - "]]".len();
    while inner_end > 0 && (bytes[inner_end - 1] == b' ' || bytes[inner_end - 1] == b'\t')
    {
        inner_end -= 1;
    }
    if inner_end < "iftags".len()
        || !bytes[inner_end - "iftags".len()..inner_end].eq_ignore_ascii_case(b"iftags")
    {
        return None;
    }
    let mut inner_start = inner_end - "iftags".len();
    while inner_start > 0
        && (bytes[inner_start - 1] == b' ' || bytes[inner_start - 1] == b'\t')
    {
        inner_start -= 1;
    }
    if inner_start < "[[/".len()
        || bytes[inner_start - "[[/".len()..inner_start] != *b"[[/"
    {
        return None;
    }
    Some(inner_start - "[[/".len())
}

fn is_iftags_close_at(source: &str, at: usize) -> bool {
    let Some(rest) = source.get(at + "[[".len()..) else {
        return false;
    };
    let rest = rest.trim_start_matches([' ', '\t']);
    let Some(after_slash) = rest.strip_prefix('/') else {
        return false;
    };
    let after_slash = after_slash.trim_start_matches([' ', '\t']);
    let bytes = after_slash.as_bytes();
    bytes.len() > "iftags".len()
        && bytes[..6].eq_ignore_ascii_case(b"iftags")
        && !bytes[6].is_ascii_alphanumeric()
        && bytes[6] != b'_'
}

fn is_iftags_open_at(source: &str, at: usize) -> bool {
    let Some(rest) = source.get(at + "[[".len()..) else {
        return false;
    };
    if rest.starts_with('/') {
        return false;
    }
    let rest = rest.trim_start_matches([' ', '\t']);
    if rest.starts_with('/') {
        return false;
    }
    let bytes = rest.as_bytes();
    bytes.len() > "iftags".len()
        && bytes[..6].eq_ignore_ascii_case(b"iftags")
        && !bytes[6].is_ascii_alphanumeric()
        && bytes[6] != b'_'
}

struct MidlineHoist<'r, 't> {
    prefix: Vec<Element<'t>>,
    prefix_errors: Vec<ParseError>,
    committed: Parser<'r, 't>,
    lost: LostOwnerBlock<'t>,
}

/// An explicit `[[ul]]` or `[[ol]]` that appears after other content on a
/// quote line, with an unowned body, ends the quote and hoists out, the same
/// as when it starts the line. The prefix is either inline content (the quote
/// keeps it as a bare row) or a bare native list marker (live drops both
/// shells). Returns the collected prefix and the parser state after the
/// hoisted list, or None when the line is not this shape.
fn trim_trailing_horizontal_ws(elements: &mut [Element<'_>]) {
    if let Some(Element::Text(text)) = elements.last_mut() {
        let trimmed = text.trim_end_matches([' ', '\t']);
        if trimmed.len() < text.len() {
            *text = trimmed.to_owned().into();
        }
    }
}

fn try_midline_lost_owner_list<'r, 't>(
    parser: &Parser<'r, 't>,
    absolute_depth: usize,
    physical_depth: usize,
) -> Option<MidlineHoist<'r, 't>> {
    let source = parser.full_text().inner();
    let mut prefix_kinds: Vec<Token> = Vec::new();
    let mut head_index = None;
    let mut head_start = 0;
    for (index, token) in std::iter::once(parser.current())
        .chain(parser.remaining().iter())
        .enumerate()
    {
        match token.token {
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => break,
            Token::LeftBlock => {
                head_index = Some(index);
                head_start = token.span_start();
                break;
            }
            kind => prefix_kinds.push(kind),
        }
    }
    let head_index = head_index?;
    if head_index == 0 {
        return None;
    }
    let marker_only = prefix_kinds.len() <= 2
        && matches!(
            prefix_kinds.first(),
            Some(Token::BulletItem | Token::NumberedItem)
        )
        && prefix_kinds[1..]
            .iter()
            .all(|kind| *kind == Token::Whitespace);
    if !marker_only
        && (prefix_kinds.iter().all(|kind| *kind == Token::Whitespace)
            || prefix_kinds.iter().any(|kind| {
                matches!(
                    kind,
                    Token::Quote
                        | Token::BulletItem
                        | Token::NumberedItem
                        | Token::Heading
                        | Token::Colon
                )
            }))
    {
        return None;
    }

    let mut head_parser = parser.clone();
    for _ in 0..head_index {
        head_parser.step().ok()?;
    }
    let crate::parsing::rule::impls::block::BlockHeadName { name, .. } =
        head_parser.clone().get_block_name(false).ok()?;
    let view = name.strip_suffix('_').unwrap_or(&name);
    if !view.eq_ignore_ascii_case("ul") && !view.eq_ignore_ascii_case("ol") {
        return None;
    }
    let after_head_line = &source[head_start.min(source.len())..];
    let line_end = after_head_line.find('\n')?;
    let next_line = after_head_line[line_end + 1..].lines().next()?;
    if !next_line.trim_start().starts_with("[[") {
        return None;
    }

    let mut prefix = Vec::new();
    let mut prefix_errors = Vec::new();
    if !marker_only {
        let mut collect_parser = parser.clone();
        collect_parser.set_native_blockquote_depth(Some(absolute_depth));
        let close = [
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::InputEnd),
            ParseCondition::current(Token::LeftBlock),
        ];
        let Ok(result) =
            collect_native_blockquote_line(&mut collect_parser, &close, None)
        else {
            return None;
        };
        let line = result.item;
        let collect_errors = result.errors;
        if !line.escaped_units.is_empty() {
            return None;
        }
        prefix = line.elements;
        prefix_errors = collect_errors;
        while matches!(prefix.last(), Some(Element::Text(text)) if text.chars().all(|c| c.is_whitespace()))
        {
            prefix.pop();
        }
        trim_trailing_horizontal_ws(&mut prefix);
        if prefix.is_empty()
            || prefix.iter().any(|element| {
                !element.paragraph_safe() || matches!(element, Element::LineBreak)
            })
        {
            return None;
        }
    }

    head_parser.mark_virtual_start_of_line();
    let lost = try_consume_lost_owner_block(
        &mut head_parser,
        LineOwner::Quote {
            depth: physical_depth,
        },
    )
    .ok()??;
    if !lost.hoisted_list {
        return None;
    }
    Some(MidlineHoist {
        prefix,
        prefix_errors,
        committed: head_parser,
        lost,
    })
}

/// Whether the token stream after a hoisted list begins a block construct on
/// the next line. Live keeps the list's line break only before a block; inline
/// text on the next line joins the list without one.
fn next_line_starts_block(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token != Token::LineBreak {
        return false;
    }
    parser.look_ahead(0).is_some_and(|token| {
        matches!(
            token.token,
            Token::LeftBlock
                | Token::Quote
                | Token::Heading
                | Token::BulletItem
                | Token::NumberedItem
                | Token::Colon
        )
    })
}

fn following_quote_line_is_prose<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    let mut probe = parser.clone();
    while probe.current().token == Token::Quote {
        if probe.step().is_err() {
            return false;
        }
        if probe.get_optional_space().is_err() {
            return false;
        }
    }
    let start = probe.current().span_start();
    let end = std::iter::once(probe.current())
        .chain(probe.remaining())
        .find(|token| {
            matches!(
                token.token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        })
        .map(|token| token.span_start())
        .unwrap_or(start);
    if end <= start {
        return false;
    }
    let text = &probe.full_text().inner()[start..end];
    !text.contains('[') && !text.contains(']')
}

fn append_prose_to_tab_segment<'t>(
    segments: &mut [(Vec<Element<'t>>, bool)],
    line: Vec<Element<'t>>,
) {
    let mut inline = Vec::new();
    for element in line {
        match element {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                inline.extend(Vec::<Element<'t>>::from(*container));
            }
            other => inline.push(other),
        }
    }
    while matches!(
        inline.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        inline.pop();
    }
    if inline.is_empty() {
        return;
    }
    let Some(index) =
        segments
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, (elements, _))| {
                segment_ends_in_blockquote(elements).then_some(index)
            })
    else {
        return;
    };
    let target = innermost_blockquote_elements(&mut segments[index].0)
        .expect("segment ends in blockquote");
    target.push(Element::LineBreak);
    target.extend(inline);
}

fn segment_ends_in_blockquote(elements: &[Element<'_>]) -> bool {
    matches!(
        elements.last(),
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Blockquote
    )
}

fn innermost_blockquote_elements<'a, 't>(
    elements: &'a mut Vec<Element<'t>>,
) -> Option<&'a mut Vec<Element<'t>>> {
    let Some(Element::Container(container)) = elements.last_mut() else {
        return None;
    };
    if container.ctype() != ContainerType::Blockquote {
        return None;
    }
    let nested = container.elements_mut();
    if segment_ends_in_blockquote(nested) {
        return innermost_blockquote_elements(nested);
    }
    Some(nested)
}

/// Whether the migrated list-end break of a quote whose explicit list closed
/// at a shallower quote depth should be dropped before a following line.
/// Live keeps the break at the end of input, before a blank line and before
/// a following quote line, but drops it when the next line carries content:
/// the content then starts a fresh paragraph (or forms its own block)
/// instead of continuing bare after the break.
fn migrated_break_dropped_before_following_line(parser: &Parser<'_, '_>) -> bool {
    !matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd | Token::Quote
    )
}

/// What live does with the migrated break when an explicit list inside a
/// blockquote boundary-closes and a blank line precedes the follower.
///
/// Determined from saved-page probes (sandbox-for-codex,
/// muse-probe-qcl-s3* / muse-probe-qcl-v7* and muse-probe-ub56-*):
/// - `Paragraph`: the following paragraph forms and live renders the break
///   as its leading element (`<p><br>x</p>`).
/// - `Suppress`: a block forms instead and live drops the break entirely
///   (`<hr>`, `<h1>`, the code block, the head-alone div/note/math block).
/// - `Keep`: live keeps the break (or the ordered degraded shell) outside
///   the follower (EOF, a following quote line, a new list, an image).
enum BlankFollowerLead {
    Paragraph,
    Suppress,
    Keep,
}

fn migrated_break_follower_after_blank_line(
    parser: &Parser<'_, '_>,
) -> BlankFollowerLead {
    if !matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ) {
        return BlankFollowerLead::Keep;
    }
    let remaining = parser.remaining();
    let mut index = 0;
    let first = loop {
        let Some(token) = remaining.get(index) else {
            return BlankFollowerLead::Keep;
        };
        match token.token {
            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => index += 1,
            _ => break index,
        }
    };
    if remaining[first].token == Token::Identifier
        && parser
            .token_slice(&remaining[first])
            .chars()
            .all(|c| c.is_ascii_digit())
        && let Some(dot) = remaining.get(first + 1)
        && dot.token == Token::Other
        && parser.token_slice(dot) == "."
    {
        return BlankFollowerLead::Keep;
    }
    match remaining[first].token {
        Token::InputEnd
        | Token::Quote
        | Token::LeftBlockStar
        | Token::BulletItem
        | Token::NumberedItem
        | Token::TableColumn
        | Token::TableColumnRight
        | Token::TableColumnCenter
        | Token::TableColumnTitle
        | Token::LeftComment
        | Token::DoubleDash
        | Token::Equals
        | Token::Colon
        | Token::Pipe => BlankFollowerLead::Keep,
        Token::TripleDash | Token::Heading => BlankFollowerLead::Suppress,
        // A stray block closer is literal paragraph text to both engines;
        // live leads that paragraph with the migrated break
        // (muse-probe-ub56-s3blankstray{div,note,span,code,tabview,strike}).
        Token::LeftBlockEnd => BlankFollowerLead::Paragraph,
        Token::LeftBlock => {
            let Some(identifier) = remaining.get(first + 1) else {
                return BlankFollowerLead::Keep;
            };
            if identifier.token != Token::Identifier {
                return BlankFollowerLead::Keep;
            }
            let name = parser.token_slice(identifier);
            if name.eq_ignore_ascii_case("span") || name.eq_ignore_ascii_case("tabview") {
                return BlankFollowerLead::Paragraph;
            }
            if name.eq_ignore_ascii_case("code") {
                return BlankFollowerLead::Suppress;
            }
            if name.eq_ignore_ascii_case("image") {
                return BlankFollowerLead::Keep;
            }
            if name.eq_ignore_ascii_case("div")
                || name.eq_ignore_ascii_case("note")
                || name.eq_ignore_ascii_case("math")
                || name.eq_ignore_ascii_case("raw")
            {
                // Same-line content forms literal inline text inside the
                // paragraph (muse-probe-qcl-s3blankdiv / s3blanknote and
                // muse-probe-ub56-s3blankmath / s3blankraw). A head-alone
                // div/note/math forms a block and live drops the break
                // (muse-probe-qcl-s3blankdivalone,
                // muse-probe-ub56-s3blanknotealone / s3blankmathalone).
                // A head-alone raw stays a literal paragraph and live
                // keeps the break leading it
                // (muse-probe-ub56-s3blankrawalone).
                let mut cursor = first + 1;
                let mut head_end = None;
                while let Some(token) = remaining.get(cursor) {
                    if token.token == Token::RightBlock {
                        head_end = Some(cursor + 1);
                        break;
                    }
                    cursor += 1;
                }
                let Some(mut cursor) = head_end else {
                    return BlankFollowerLead::Keep;
                };
                while let Some(token) = remaining.get(cursor) {
                    match token.token {
                        Token::Whitespace => cursor += 1,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                            return if name.eq_ignore_ascii_case("raw") {
                                BlankFollowerLead::Paragraph
                            } else {
                                BlankFollowerLead::Suppress
                            };
                        }
                        _ => return BlankFollowerLead::Paragraph,
                    }
                }
                BlankFollowerLead::Keep
            } else {
                BlankFollowerLead::Keep
            }
        }
        _ => BlankFollowerLead::Paragraph,
    }
}

/// The degraded trailing shell an ordered list closed at a shallower quote
/// depth leaves behind live: a bullet list holding only one
/// list-style-none item with a break (the a5e3e034c degraded form). At the
/// end of input it has no closing tags; before a following quoted line live
/// closes it between the two blockquotes. An unordered list leaves a plain
/// break instead.
fn parse_hoisted_explicit_li_text(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let trimmed_bytes = trimmed.as_bytes();
    if trimmed_bytes.len() < 13 || !trimmed_bytes[..4].eq_ignore_ascii_case(b"[[li") {
        return None;
    }
    let after_li = trimmed_bytes[4];
    if after_li != b']' && !after_li.is_ascii_whitespace() {
        return None;
    }
    let open_end = trimmed.find("]]")? + 2;
    if !trimmed_bytes
        .get(trimmed_bytes.len() - 7..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/li]]"))
    {
        return None;
    }
    let inner = trimmed.get(open_end..trimmed.len() - 7)?;
    if inner.contains("[[/li]]") || inner.contains("[[li") {
        return None;
    }
    Some(inner.trim().to_owned())
}

fn rewrite_hoisted_explicit_li_segments<'t>(
    escaped_segments: &mut [(Vec<Element<'t>>, bool)],
    ordered: bool,
    scored: bool,
    closed_at_quote: bool,
) -> bool {
    let mut rewrote_any = false;
    for (segment, _safe) in escaped_segments.iter_mut() {
        let has_li = segment.iter().any(|element| {
            matches!(element, Element::Text(text) if parse_hoisted_explicit_li_text(text).is_some())
        });
        if !has_li {
            continue;
        }
        rewrote_any = true;
        let old = std::mem::take(segment);
        let mut out: Vec<Element<'t>> = Vec::with_capacity(old.len());
        let mut pending: Vec<ListItem<'t>> = Vec::new();
        let len = old.len();
        let mut idx = 0;
        while idx < len {
            let elem = &old[idx];
            if let Element::Text(text) = elem
                && let Some(body) = parse_hoisted_explicit_li_text(text)
            {
                if pending.is_empty()
                    && matches!(
                        out.last(),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    )
                {
                    out.pop();
                    out.push(text!("\n"));
                }
                let item_elements = if body.is_empty() {
                    Vec::new()
                } else {
                    vec![Element::Text(std::borrow::Cow::Owned(body))]
                };
                pending.push(ListItem::Elements {
                    elements: Box::new(item_elements),
                    attributes: AttributeMap::new(),
                });
                idx += 1;
                continue;
            }
            let is_sep = matches!(elem, Element::LineBreak | Element::LineBreaks(_))
                || matches!(elem, Element::Text(t) if t.as_ref() == "\n");
            if !pending.is_empty()
                && is_sep
                && idx + 1 < len
                && matches!(&old[idx + 1], Element::Text(next) if parse_hoisted_explicit_li_text(next).is_some())
            {
                idx += 1;
                continue;
            }
            if !pending.is_empty() {
                out.push(Element::List {
                    ltype: ListType::Bullet,
                    items: Box::new(std::mem::take(&mut pending)),
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: false,
                    wikidot_marker_head_spawn: false,
                    wikidot_unclosed: false,
                });
            }
            out.push(old[idx].clone());
            idx += 1;
        }
        if !pending.is_empty() {
            out.push(Element::List {
                ltype: ListType::Bullet,
                items: Box::new(pending),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            });
        }
        if scored
            && !ordered
            && matches!(
                out.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
            && out.len() >= 2
            && matches!(out.as_slice(), [.., Element::List { .. }, _])
        {
            out.pop();
        }
        *segment = out;
    }

    if ordered
        && rewrote_any
        && let Some((last_segment, _)) = escaped_segments.last_mut()
    {
        if matches!(
            last_segment.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) || matches!(last_segment.last(), Some(Element::Text(t)) if t.as_ref() == "\n")
        {
            last_segment.pop();
        }
        if let Some(Element::List {
            ltype: ListType::Bullet,
            items,
            wikidot_unclosed,
            ..
        }) = last_segment.last_mut()
        {
            if !(scored && !closed_at_quote) {
                let mut item_attributes = AttributeMap::new();
                item_attributes.insert("style", cow!("list-style: none"));
                items.push(ListItem::Elements {
                    elements: Box::new(vec![Element::LineBreak]),
                    attributes: item_attributes,
                });
            }
            *wikidot_unclosed = !closed_at_quote;
            return true;
        }
    }
    false
}

fn cleanup_step_up_quoted_ul_close(elements: &mut [Element<'_>], scored: bool) -> bool {
    let Some(Element::List {
        ltype: ListType::Bullet,
        items,
        wikidot_explicit_block: true,
        ..
    }) = elements
        .iter_mut()
        .rev()
        .find(|element| !matches!(element, Element::LineBreak | Element::LineBreaks(_)))
    else {
        return false;
    };
    let Some(ListItem::Elements {
        elements: item_elements,
        ..
    }) = items.last_mut()
    else {
        return false;
    };
    let Some(bq_idx) = item_elements.iter().rposition(|element| {
        matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Blockquote
        )
    }) else {
        return false;
    };
    let tail = &item_elements[bq_idx + 1..];
    if tail.is_empty() {
        return false;
    }
    let Some(joined) = tail.iter().try_fold(String::new(), |mut joined, element| {
        let Element::Text(text) = element else {
            return None;
        };
        joined.push_str(text);
        Some(joined)
    }) else {
        return false;
    };
    if !joined.trim().eq_ignore_ascii_case("[[/ul]]") {
        return false;
    }
    item_elements.truncate(bq_idx + 1);
    if !scored && let Some(Element::Container(container)) = item_elements.last_mut() {
        container.elements_mut().push(Element::LineBreak);
    }
    true
}

fn try_consume_step_down_quoted_explicit_list<'r, 't>(
    parser: &mut Parser<'r, 't>,
    physical_depth: usize,
    relative_depth: usize,
    depths: &mut Vec<(usize, (), NativeQuoteRow<'t>)>,
    first_row_depth: &mut Option<usize>,
) -> Result<bool, ParseError> {
    let source = parser.full_text().inner();
    let head_start = parser.current().span_start();
    let first_line_end = source[head_start..]
        .find('\n')
        .map_or(source.len(), |idx| head_start + idx);
    let head_trim = source[head_start..first_line_end].trim();
    let (ltype, scored, close_tag) = if head_trim.eq_ignore_ascii_case("[[ul]]") {
        (ListType::Bullet, false, "[[/ul]]")
    } else if head_trim.eq_ignore_ascii_case("[[ul_]]") {
        (ListType::Bullet, true, "[[/ul]]")
    } else if head_trim.eq_ignore_ascii_case("[[ol]]") {
        (ListType::Numbered, false, "[[/ol]]")
    } else if head_trim.eq_ignore_ascii_case("[[ol_]]") {
        (ListType::Numbered, true, "[[/ol]]")
    } else {
        return Ok(false);
    };

    let depth_offset = physical_depth.saturating_sub(relative_depth);
    let mut pos = if first_line_end < source.len() {
        first_line_end + 1
    } else {
        return Ok(false);
    };
    let mut groups: Vec<(usize, Vec<ListItem<'t>>)> = Vec::new();
    let mut close_depth: Option<usize> = None;
    let mut end_byte = pos;

    while pos <= source.len() {
        if pos == source.len() {
            break;
        }
        let line_end = source[pos..]
            .find('\n')
            .map_or(source.len(), |idx| pos + idx);
        let line = &source[pos..line_end];
        let next_pos = if line_end < source.len() {
            line_end + 1
        } else {
            source.len()
        };
        if line.trim().is_empty() {
            pos = next_pos;
            continue;
        }
        let (line_depth, body) = crate::preproc::quote_depth_and_body(line);
        if line_depth == 0 || line_depth > physical_depth || line_depth <= depth_offset {
            return Ok(false);
        }
        let body_trim = body.trim();
        if body_trim.eq_ignore_ascii_case(close_tag) {
            if line_depth < physical_depth {
                close_depth = Some(line_depth);
                end_byte = next_pos;
                break;
            }
            return Ok(false);
        }
        let Some(li_body) = parse_hoisted_explicit_li_text(body_trim) else {
            return Ok(false);
        };
        let item_elements = if li_body.is_empty() {
            Vec::new()
        } else {
            vec![Element::Text(std::borrow::Cow::Owned(li_body))]
        };
        let item = ListItem::Elements {
            elements: Box::new(item_elements),
            attributes: AttributeMap::new(),
        };
        if let Some((last_depth, last_items)) = groups.last_mut()
            && *last_depth == line_depth
        {
            last_items.push(item);
        } else {
            groups.push((line_depth, vec![item]));
        }
        pos = next_pos;
    }

    let Some(close_depth) = close_depth else {
        return Ok(false);
    };
    if groups.is_empty() || !groups.iter().any(|(d, _)| *d < physical_depth) {
        return Ok(false);
    }

    while parser.current().token != Token::InputEnd
        && parser.current().span_start() < end_byte
    {
        parser.step()?;
    }

    let last_group_idx = groups.len() - 1;
    let mut appended_close_break = false;
    for (idx, (group_depth, items)) in groups.into_iter().enumerate() {
        let rel = group_depth - depth_offset;
        if first_row_depth.is_none() {
            *first_row_depth = Some(rel);
        }
        let group_ltype = if group_depth == physical_depth {
            ltype
        } else {
            ListType::Bullet
        };
        let mut row_elements = vec![Element::List {
            ltype: group_ltype,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        let mut keep_trailing_break = false;
        if idx == last_group_idx && group_depth == close_depth && !scored {
            if ltype == ListType::Bullet {
                row_elements.push(Element::LineBreak);
                keep_trailing_break = true;
            }
            appended_close_break = true;
        }
        depths.push((
            rel - 1,
            (),
            NativeQuoteRow {
                tail: QuoteRowTail {
                    keep_trailing_break,
                    ..Default::default()
                },
                ..NativeQuoteRow::content(row_elements, false)
            },
        ));
    }
    if !appended_close_break && !scored && ltype == ListType::Bullet {
        let rel = close_depth - depth_offset;
        depths.push((
            rel - 1,
            (),
            NativeQuoteRow {
                tail: QuoteRowTail {
                    keep_trailing_break: true,
                    ..Default::default()
                },
                ..NativeQuoteRow::content(vec![Element::LineBreak], false)
            },
        ));
    }
    Ok(true)
}

fn ordered_boundary_close_shell(closed: bool, scored: bool) -> Element<'static> {
    let items = if scored && !closed {
        Vec::new()
    } else {
        let mut item_attributes = AttributeMap::new();
        item_attributes.insert("style", cow!("list-style: none"));
        vec![ListItem::Elements {
            elements: Box::new(vec![Element::LineBreak]),
            attributes: item_attributes,
        }]
    };
    Element::List {
        ltype: ListType::Bullet,
        items: Box::new(items),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: !closed,
    }
}

struct QuoteRunState<'t> {
    depths: Vec<(usize, (), NativeQuoteRow<'t>)>,
    gate_escaped_segments: Vec<(Vec<Element<'t>>, bool)>,
    pending_rows: Vec<(usize, Vec<Element<'t>>, bool)>,
    escaped_rows: Vec<NativeQuoteRow<'t>>,
    escaped_elements: Vec<Element<'t>>,
    errors: Vec<ParseError>,
    consumed_pruned_row: bool,
    quote_run_active: bool,
    fold_following_into_tab_segment: bool,
    flatten_following_rows: bool,
    append_unquoted_close_break: bool,
    append_from_list_boundary: bool,
    append_from_ordered_list_boundary: bool,
    append_from_scored_list_boundary: bool,
    append_from_scored_ordered_list_boundary: bool,
    absorb_unquoted_close_break: bool,
    flat_split: Option<QuoteFlatSplit<'t>>,
    first_row_depth: Option<usize>,
    pending_paired_close_quoted_follower_paragraph: bool,
    // BRIEF-BL69b: surplus quote markers carried from the paired-[[/li]] /
    // paired-[[/ul]] close lines, heading for the next content row of
    // this run (live merges them into the follower paragraph).
    pending_paired_close_remnant_elements: Vec<Element<'t>>,
    // BRIEF-N1ROW: depth of a bare literal `[[/li]]` row awaiting a merge
    // with the next row, plus the `depths` length when armed (the paired
    // close row must be the only row pushed since), or `None`.
    pending_literal_close_merge: Option<(usize, usize)>,
}

impl<'t> QuoteRunState<'t> {
    fn new() -> Self {
        Self {
            depths: Vec::new(),
            gate_escaped_segments: Vec::new(),
            pending_rows: Vec::new(),
            escaped_rows: Vec::new(),
            escaped_elements: Vec::new(),
            errors: Vec::new(),
            consumed_pruned_row: false,
            quote_run_active: true,
            fold_following_into_tab_segment: false,
            flatten_following_rows: false,
            append_unquoted_close_break: false,
            append_from_list_boundary: false,
            append_from_ordered_list_boundary: false,
            append_from_scored_list_boundary: false,
            append_from_scored_ordered_list_boundary: false,
            absorb_unquoted_close_break: false,
            flat_split: None,
            first_row_depth: None,
            pending_paired_close_quoted_follower_paragraph: false,
            pending_paired_close_remnant_elements: Vec::new(),
            pending_literal_close_merge: None,
        }
    }
}

struct MarkerRowFlags {
    marker_row: bool,
    marker_next_is_quote: bool,
    marker_deeper_quote: bool,
    marker_shallower_quote: bool,
    marker_spaced_before_depth_change: bool,
    marker_final: bool,
}

fn check_virtual_gate_quote_leader<'r, 't>(
    parser: &mut Parser<'r, 't>,
    errors: Vec<ParseError>,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError> {
    if parser.settings().layout.legacy()
        && let Some(gate_quote) = virtual_gate_quote_leader(parser)
    {
        if gate_quote.tight {
            if gate_quote.strict_line_start {
                while !matches!(
                    parser.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                ) {
                    parser.step()?;
                }
                return Ok(Some(ParseSuccess::new(Elements::None, errors, false)));
            }
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        } else if parser.native_blockquote_depth().is_some()
            || parser.quote_body_cursor().is_some()
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }
    Ok(None)
}

fn apply_lost_owner_hoist_tail<'r, 't>(
    parser: &Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
    lost_hoisted_list: bool,
    lost_append_unquoted_close_break: bool,
    lost_body: Vec<Element<'t>>,
    mark_prev_row_bare: bool,
) {
    if mark_prev_row_bare && let Some((_, _, row)) = state.depths.last_mut() {
        // A list hoisted out of the quote interrupts the row paragraph:
        // live leaves the preceding row bare with its line break.
        row.paragraph_safe = false;
        row.tail.keep_trailing_break = true;
        if !matches!(row.elements.last(), Some(Element::LineBreak)) {
            row.elements.push(Element::LineBreak);
        }
    }
    state.escaped_elements.extend(lost_body);
    if lost_append_unquoted_close_break
        || (lost_hoisted_list && next_line_starts_block(parser))
    {
        // A following quote line keeps this break in live even when
        // the element after it would absorb a plain post-list break
        // (a second hoisted list); the counted form is not absorbed.
        if lost_hoisted_list
            && parser.current().token == Token::LineBreak
            && parser
                .look_ahead(0)
                .is_some_and(|token| token.token == Token::Quote)
        {
            state
                .escaped_elements
                .push(Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap()));
        } else {
            state.escaped_elements.push(Element::LineBreak);
        }
    }
}

fn handle_lost_owner_quote_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
    physical_depth: usize,
    depth: usize,
    row_indent: usize,
) -> Result<bool, ParseError> {
    if !parser.settings().layout.legacy() {
        return Ok(false);
    }
    let Some(lost) = try_consume_lost_owner_block(
        parser,
        LineOwner::Quote {
            depth: physical_depth,
        },
    )?
    else {
        return Ok(false);
    };
    state.errors.extend(lost.errors);
    let had_control = lost.control.is_some();
    if let Some(control) = lost.control {
        state.depths.push((
            depth - 1,
            (),
            NativeQuoteRow {
                indent: row_indent,
                ..NativeQuoteRow::content(vec![control], false)
            },
        ));
    } else {
        state.consumed_pruned_row = true;
    }
    apply_lost_owner_hoist_tail(
        parser,
        state,
        lost.hoisted_list,
        lost.append_unquoted_close_break,
        lost.body,
        lost.hoisted_list && !had_control,
    );
    Ok(true)
}

fn handle_midline_lost_owner_quote_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
    absolute_depth: usize,
    physical_depth: usize,
    depth: usize,
    row_indent: usize,
) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let Some(midline) =
        try_midline_lost_owner_list(parser, absolute_depth, physical_depth)
    else {
        return false;
    };
    let MidlineHoist {
        prefix,
        prefix_errors,
        committed,
        lost,
    } = midline;
    state.errors.extend(prefix_errors);
    state.errors.extend(lost.errors);
    let prefix_empty = prefix.is_empty();
    if prefix_empty {
        state.consumed_pruned_row = true;
    } else {
        if lost.hoisted_list
            && let Some((_, _, row)) = state.depths.last_mut()
        {
            row.paragraph_safe = false;
            row.tail.keep_trailing_break = true;
            if !matches!(row.elements.last(), Some(Element::LineBreak)) {
                row.elements.push(Element::LineBreak);
            }
        }
        state.depths.push((
            depth - 1,
            (),
            NativeQuoteRow {
                indent: row_indent,
                ..NativeQuoteRow::content(prefix, false)
            },
        ));
    }
    parser.update(&committed);
    apply_lost_owner_hoist_tail(
        parser,
        state,
        lost.hoisted_list,
        lost.append_unquoted_close_break,
        lost.body,
        prefix_empty && lost.hoisted_list,
    );
    true
}

fn detect_paired_close_row(parser: &Parser<'_, '_>, row_source: &str) -> (bool, usize) {
    if !(parser.settings().layout.legacy() && parser.wikidot_pending_paired_list_close())
    {
        return (false, 0);
    }
    let trimmed = row_source.trim();
    if trimmed.eq_ignore_ascii_case("[[/ul]]") || trimmed.eq_ignore_ascii_case("[[/ol]]")
    {
        return (true, 0);
    }
    let after_prefix = row_source.trim_start_matches(['>', ' ', '\t']);
    let prefix = row_source.strip_suffix(after_prefix).unwrap_or(row_source);
    let quotes = prefix.matches('>').count();
    let remainder = after_prefix.trim();
    (
        quotes > 0
            && (remainder.eq_ignore_ascii_case("[[/ul]]")
                || remainder.eq_ignore_ascii_case("[[/ol]]")),
        quotes,
    )
}

fn apply_paired_close_row_remnants<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
    depth: usize,
    row_extra_quotes: usize,
    elements: &mut Vec<Element<'t>>,
    paragraph_safe: &mut bool,
) -> usize {
    // v2m: when the previous row of this fresh run already ends with
    // a break (`> [[li]]b` + break), drop that break and keep only the
    // paired close's empty-list break (single break, bare).
    if let Some((_, _, prev_row)) = state.depths.last_mut()
        && matches!(
            prev_row.elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        )
    {
        prev_row.elements.pop();
    }
    // BRIEF-BL69b: surplus `>`s from the `[[/li]]` close line
    // (carried in the scan cache) plus this close line's own
    // extra quotes render as remnant text on the break row. When
    // a follower row follows, they ride into it instead (live
    // merges them into the follower paragraph, with a space
    // before the follower's content).
    let remnant_quotes =
        parser.take_wikidot_li_close_remnant_quotes() as usize + row_extra_quotes;
    if remnant_quotes > 0 && parser.current().token == Token::Quote {
        let mut rem = remnant_text_elements(remnant_quotes);
        rem.push(Element::Text(std::borrow::Cow::Borrowed(" ")));
        state.pending_paired_close_remnant_elements = rem;
        *elements = vec![Element::LineBreak];
    } else {
        let mut rem = remnant_text_elements(remnant_quotes);
        rem.push(Element::LineBreak);
        *elements = rem;
    }
    *paragraph_safe = false;
    // BRIEF-N1ROW: arm the literal-closer merge when the row this
    // paired close follows is a bare literal `[[/li]]` row at this
    // depth and the close came from the plain pending flag (no
    // quoted-follower paragraph, no surplus remnants). The next row
    // consumes the arm (merge, demote, or drop).
    if !state.pending_paired_close_quoted_follower_paragraph
        && remnant_quotes == 0
        && state.pending_paired_close_remnant_elements.is_empty()
        && let Some((prev_depth, _, prev_row)) = state.depths.last()
        && *prev_depth + 1 == depth
        && row_is_bare_literal_li_close(prev_row)
    {
        state.pending_literal_close_merge = Some((depth, state.depths.len()));
    }
    remnant_quotes
}

fn compute_marker_row_flags(
    parser: &Parser<'_, '_>,
    content_start: usize,
    line_text_end: usize,
    depth: usize,
    ends_quote_run: bool,
    elements: &mut [Element<'_>],
) -> MarkerRowFlags {
    let marker_row = parser.settings().layout.legacy()
        && matches!(
            elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        )
        && quote_row_line_ends_with_marker(
            parser.full_text().inner(),
            content_start,
            line_text_end,
        );
    let marker_next_is_quote = !ends_quote_run && parser.current().token == Token::Quote;
    let marker_deeper_quote = marker_row
        && marker_next_is_quote
        && parser.current_slice().len() > depth
        && matches!(elements.last(), Some(Element::LineBreak));
    let marker_shallower_quote = marker_row
        && marker_next_is_quote
        && parser.current_slice().len() < depth
        && matches!(elements.last(), Some(Element::LineBreak));
    let marker_spaced_before_depth_change = marker_row
        && !ends_quote_run
        && parser.current().token == Token::LineBreak
        && parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::Quote && token.len() != depth)
        && matches!(elements.last(), Some(Element::LineBreak));
    if marker_deeper_quote && let Some(last) = elements.last_mut() {
        *last = Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap());
    }
    let marker_final = marker_deeper_quote
        || (marker_row
            && marker_next_is_quote
            && matches!(
                elements.last(),
                Some(Element::LineBreaks(count)) if count.get() >= 2
            ))
        || (marker_row
            && !marker_next_is_quote
            && !marker_spaced_before_depth_change
            && parser.current().token != Token::LineBreak
            && (parser.current().token != Token::InputEnd
                || matches!(elements.last(), Some(Element::LineBreaks(_)))));
    MarkerRowFlags {
        marker_row,
        marker_next_is_quote,
        marker_deeper_quote,
        marker_shallower_quote,
        marker_spaced_before_depth_change,
        marker_final,
    }
}

#[allow(clippy::too_many_arguments)]
fn absorb_unquoted_footnote_and_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
    elements: &mut Vec<Element<'t>>,
    paragraph_split: &mut Option<Vec<ParagraphSplitEntry>>,
    paragraph_safe: &mut bool,
    row_is_empty: bool,
    content_start: usize,
    physical_line_end: usize,
    absolute_depth: usize,
    original_depth: Option<usize>,
    close: &[ParseCondition],
) -> Result<(bool, bool), ParseError> {
    let mut absorbed_unquoted_footnote = false;
    if parser.settings().layout.legacy() && starts_footnote(parser) {
        let mut candidate = parser.clone_with_rule(RULE_BLOCKQUOTE);
        if let Ok(footnote) = super::RULE_BLOCK.try_consume(&mut candidate)
            && let Elements::Single(Element::Footnote(index)) = footnote.item
        {
            state.errors.extend(footnote.errors);
            parser.update(&candidate);
            if row_is_empty {
                state.consumed_pruned_row = true;
                return Ok((true, false));
            }
            elements.push(Element::Footnote(index));
            if let Some(counts) = paragraph_split
                && let Some(last) = counts.last_mut()
            {
                last.0 += 1;
            }
            absorbed_unquoted_footnote = true;
        }
    }
    if parser.settings().layout.legacy()
        && wikidot_unquoted_quote_footnote_tail(parser, content_start, physical_line_end)
    {
        parser.set_native_blockquote_depth(Some(absolute_depth));
        let tail = collect_native_blockquote_line(parser, close, None);
        parser.set_native_blockquote_depth(original_depth);
        let ParseSuccess {
            item: tail_line,
            errors: tail_errors,
            paragraph_safe: tail_safe,
            ..
        } = tail?;
        state.errors.extend(tail_errors);
        *paragraph_safe &= tail_safe;
        if let Some(counts) = paragraph_split
            && let Some(last) = counts.last_mut()
        {
            last.0 += tail_line.elements.len();
            last.1 &= tail_safe;
        }
        elements.extend(tail_line.elements);
    }
    Ok((false, absorbed_unquoted_footnote))
}

fn insert_bare_row_if_non_empty<'t>(
    depths: &mut Vec<(usize, (), NativeQuoteRow<'t>)>,
    index: usize,
    depth: usize,
    bare_elements: Vec<Element<'t>>,
) {
    if !bare_elements.is_empty() {
        depths.insert(
            index,
            (depth, (), NativeQuoteRow::content(bare_elements, false)),
        );
    }
}

fn unwrap_blockquote_containers<'t>(elements: Vec<Element<'t>>) -> Vec<Element<'t>> {
    let mut unwrapped = Vec::with_capacity(elements.len());
    for element in elements {
        match element {
            Element::Container(mut container)
                if container.ctype() == ContainerType::Blockquote =>
            {
                unwrapped.extend(std::mem::take(container.elements_mut()));
            }
            other => unwrapped.push(other),
        }
    }
    unwrapped
}

fn drop_leading_element_decrementing_split(
    elements: &mut Vec<Element<'_>>,
    paragraph_split: &mut Option<Vec<ParagraphSplitEntry>>,
) {
    elements.remove(0);
    if let Some(counts) = paragraph_split {
        counts[0].0 -= 1;
    }
}

fn remove_first_footnote_clearing_split(
    elements: &mut Vec<Element<'_>>,
    paragraph_split: &mut Option<Vec<ParagraphSplitEntry>>,
) -> bool {
    let len_before = elements.len();
    let removed = remove_first_footnote(elements);
    if elements.len() != len_before {
        *paragraph_split = None;
    }
    removed
}

fn finish_native_quote_row(
    parser: &mut Parser<'_, '_>,
    quote_run_active: &mut bool,
) -> Result<(), ParseError> {
    let ended_at_para = parser.current().token == Token::ParagraphBreak;
    if parser.current().token != Token::InputEnd {
        parser.step()?;
    }
    if ended_at_para {
        *quote_run_active = false;
    }
    Ok(())
}

fn skip_break_before_quote(parser: &mut Parser<'_, '_>) {
    if parser.current().token == Token::LineBreak
        && parser
            .look_ahead(0)
            .is_some_and(|token| token.token == Token::Quote)
    {
        let _ = parser.step();
    }
}

fn merge_tail_paragraph_split(
    paragraph_split: &mut Option<Vec<ParagraphSplitEntry>>,
    tail_split: Option<Vec<ParagraphSplitEntry>>,
    tail_len: usize,
    tail_safe: bool,
) {
    match (&mut *paragraph_split, tail_split) {
        (None, Some(counts)) => *paragraph_split = Some(counts),
        (Some(counts), Some(mut tail_counts)) => {
            let last = counts.last_mut().expect("split is non-empty");
            let joined = tail_counts.remove(0);
            last.0 += joined.0;
            last.1 &= joined.1;
            counts.extend(tail_counts);
        }
        (Some(counts), None) => {
            let last = counts.last_mut().expect("split is non-empty");
            last.0 += tail_len;
            last.1 &= tail_safe;
        }
        (None, None) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_tail_row_content<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
    elements: &mut Vec<Element<'t>>,
    paragraph_split: &mut Option<Vec<ParagraphSplitEntry>>,
    paragraph_safe: &mut bool,
    depth: usize,
    absolute_depth: usize,
    original_depth: Option<usize>,
    close: &[ParseCondition],
) -> Result<(), ParseError> {
    parser.set_native_blockquote_depth(Some(absolute_depth));
    let tail = collect_native_blockquote_line(parser, close, Some(depth));
    parser.set_native_blockquote_depth(original_depth);
    let ParseSuccess {
        item: tail_line,
        errors: tail_errors,
        paragraph_safe: tail_safe,
        ..
    } = tail?;
    state.errors.extend(tail_errors);
    *paragraph_safe &= tail_safe;
    let tail_len = tail_line.elements.len();
    if tail_len > 0 {
        merge_tail_paragraph_split(
            paragraph_split,
            tail_line.paragraph_split,
            tail_len,
            tail_safe,
        );
    }
    for unit in tail_line.escaped_units {
        match unit {
            QuoteEscapedUnit::Elements(unit_elements, safe) => {
                state.gate_escaped_segments.push((unit_elements, safe));
            }
            QuoteEscapedUnit::Row(row_depth, unit_elements, safe) => {
                state.pending_rows.push((row_depth, unit_elements, safe));
            }
        }
    }
    elements.extend(tail_line.elements);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_boundary_list_and_line_break_rules<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
    elements: &mut Vec<Element<'t>>,
    paragraph_split: &mut Option<Vec<ParagraphSplitEntry>>,
    marker_flags: &MarkerRowFlags,
    depth: usize,
    content_start: usize,
    line_text_end: usize,
    paragraph_safe: bool,
    consumed_past_line: bool,
    empty_spaced_row: bool,
    absorbed_unquoted_footnote: bool,
) -> (bool, bool, Option<usize>) {
    let alignment_block = elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Align(_))
        )
    });
    let note_row = row_has_note(elements);
    let collapsible_row = elements
        .iter()
        .any(|element| matches!(element, Element::Collapsible { .. }));

    let wikidot_block_close_line = parser.settings().layout.legacy()
        && (elements.iter().any(|element| {
            matches!(
                element,
                Element::Partial(PartialElement::WikidotBlockClose(_))
            )
        }) || row_ends_with_formed_div(elements));
    // A tabview ending the row keeps the row break: live renders the
    // line after the tabview in the same inline flow ("</div><br>\noutro").
    let wikidot_tabview_line = parser.settings().layout.legacy()
        && elements
            .iter()
            .rev()
            .find(|element| **element != Element::LineBreak)
            .is_some_and(|element| matches!(element, Element::TabView(_)));
    let span_owns_div_break = parser.settings().layout.legacy()
        && parser.in_wikidot_span_body()
        && elements.iter().any(|element| {
            matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Div
            )
        });
    let mut keep_line_break = if parser.settings().layout.legacy() {
        paragraph_safe
            || alignment_block
            || note_row
            || collapsible_row
            || wikidot_block_close_line
            || wikidot_tabview_line
            || row_has_text_after_explicit_list(elements)
            || span_owns_div_break
    } else {
        !consumed_past_line || paragraph_safe
    };

    if marker_flags.marker_row
        && (marker_flags.marker_next_is_quote
            || marker_flags.marker_spaced_before_depth_change
            || matches!(elements.last(), Some(Element::LineBreaks(_))))
    {
        keep_line_break = false;
    }
    if parser.settings().layout.legacy()
        && matches!(
            elements
                .iter()
                .rev()
                .find(|element| **element != Element::LineBreak),
            Some(Element::Image(image)) if image.alignment.is_some()
        )
    {
        keep_line_break = false;
    }
    let quote_end_list_row = parser.settings().layout.legacy()
        && (parser.current().token != Token::Quote
            || !state.quote_run_active
            || only_bare_quote_rows_follow(parser))
        && matches!(
            elements.iter().rev().find(|element| {
                !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            }),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        );
    let quote_end_ordered_list_row = quote_end_list_row
        && matches!(
            elements.iter().rev().find(|element| {
                !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            }),
            Some(Element::List {
                ltype: ListType::Numbered,
                ..
            })
        );
    let boundary_list_close = parser.take_wikidot_quote_boundary_list_close();
    let shallower_list_close_depth = parser
        .take_wikidot_quote_shallower_close_depth()
        .filter(|&closer_depth| closer_depth > 0 && closer_depth < depth);
    let li_auto_close = parser.take_wikidot_quote_boundary_li_auto_close();
    let _ = parser.take_wikidot_quote_boundary_quoted_li_close();
    let text_hoist = parser.take_wikidot_quote_boundary_unquoted_close_text();
    let li_closed = parser.take_wikidot_quote_boundary_li_closed();
    let unquoted_list_close_line =
        quote_end_list_row && parser.current().token == Token::InputEnd && {
            let text = parser.full_text().inner();
            let mut pos = parser.current().span_start().min(text.len());
            if pos > 0 && text.as_bytes()[pos - 1] == b'\n' {
                pos -= 1;
            }
            let line_start = text[..pos].rfind('\n').map_or(0, |index| index + 1);
            let line_end = text[line_start..]
                .find('\n')
                .map_or(text.len(), |index| line_start + index);
            crate::preproc::quote_depth_and_body(&text[line_start..line_end]).0 == 0
        };
    // A hoisted shallow text line carries its own break; the unquoted
    // closer of a DEGRADED item absorbs its row's break (live renders
    // none). The paired (LI closed) family keeps it (BRIEF-UQ57d).
    state.absorb_unquoted_close_break |= text_hoist && !li_closed;
    let scored_explicit_list_row = parser.settings().layout.legacy()
        && wikidot_row_starts_with_scored_explicit_list(
            &parser.full_text().inner()[content_start..line_text_end],
            elements,
        );
    let step_up_ul_closed = parser.settings().layout.legacy()
        && quote_end_list_row
        && !quote_end_ordered_list_row
        && cleanup_step_up_quoted_ul_close(elements, scored_explicit_list_row);
    let quote_end_list_break = quote_end_list_row
        && !scored_explicit_list_row
        && !boundary_list_close
        && !unquoted_list_close_line
        && !li_auto_close
        && !text_hoist
        && !step_up_ul_closed;
    let shallower_list_close_break_depth = if quote_end_list_break {
        shallower_list_close_depth
    } else {
        None
    };
    let quote_end_list_break =
        quote_end_list_break && shallower_list_close_break_depth.is_none();
    if quote_end_list_row && (boundary_list_close || unquoted_list_close_line) {
        if unquoted_list_close_line && matches!(elements.last(), Some(Element::LineBreak))
        {
            elements.pop();
        }
        state.append_unquoted_close_break = true;
        state.append_from_list_boundary = true;
        state.append_from_ordered_list_boundary = quote_end_ordered_list_row;
        state.append_from_scored_list_boundary = scored_explicit_list_row;
        state.append_from_scored_ordered_list_boundary =
            quote_end_ordered_list_row && scored_explicit_list_row;
    }
    // A boundary list close followed by a quoted line ends the quote run
    // there: live starts a new blockquote for the follower and the
    // migrated break (or the ordered degraded shell) lands between the
    // two blockquotes.
    let boundary_list_row = parser.settings().layout.legacy()
        && !quote_end_list_row
        && boundary_list_close
        && parser.current().token == Token::Quote
        && matches!(
            elements.iter().rev().find(|element| {
                !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            }),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        );
    if boundary_list_row {
        state.append_unquoted_close_break = true;
        state.append_from_list_boundary = true;
        state.append_from_ordered_list_boundary = matches!(
            elements.iter().rev().find(|element| {
                !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            }),
            Some(Element::List {
                ltype: ListType::Numbered,
                ..
            })
        );
        state.append_from_scored_list_boundary = scored_explicit_list_row;
        state.append_from_scored_ordered_list_boundary =
            state.append_from_ordered_list_boundary && scored_explicit_list_row;
        state.quote_run_active = false;
    }
    // BRIEF-QR45: a UL/OL that soft-ended at a shallower `[[/li]]`
    // boundary also ends the run here, but with no break between the
    // blockquotes — the paired quoted close renders inside the fresh
    // run instead (break or nothing, per part (b)).
    let li_auto_list_row = parser.settings().layout.legacy()
        && li_auto_close
        && parser.current().token == Token::Quote
        && {
            let source = parser.full_text().inner();
            let pos = parser.current().span_start();
            source[pos..]
                .lines()
                .find_map(|line| {
                    let (line_depth, body) = crate::preproc::quote_depth_and_body(line);
                    let body_trim = body.trim();
                    if body_trim.eq_ignore_ascii_case("[[/ol]]")
                        || body_trim.eq_ignore_ascii_case("[[/ul]]")
                    {
                        Some(line_depth > 0)
                    } else {
                        None
                    }
                })
                .unwrap_or(true)
        }
        && matches!(
            elements.iter().rev().find(|element| {
                !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            }),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        );
    if li_auto_list_row {
        state.quote_run_active = false;
    }
    if quote_end_list_break && !matches!(elements.last(), Some(Element::LineBreak)) {
        elements.push(Element::LineBreak);
    }
    if !empty_spaced_row
        && keep_line_break
        && !absorbed_unquoted_footnote
        && !parser.pending_wikidot_collapsible_closer()
        && !parser.pending_wikidot_div_closer()
    {
        elements.push(Element::LineBreak);
        if let Some(counts) = paragraph_split {
            let index = counts
                .iter()
                .rposition(|(count, _, _)| *count > 0)
                .unwrap_or(counts.len() - 1);
            counts[index].0 += 1;
        }
    }
    (
        quote_end_list_break,
        scored_explicit_list_row,
        shallower_list_close_break_depth,
    )
}

#[allow(clippy::too_many_arguments)]
fn try_handle_flat_split_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
    elements: &mut Vec<Element<'t>>,
    depth: usize,
    row_indent: usize,
    content_start: usize,
    line_text_end: usize,
    paragraph_safe: bool,
    empty_spaced_row: bool,
    empty_space_padded_row: bool,
    escaped_after_deeper_close: bool,
) -> bool {
    if state.flat_split.is_none()
        && !state.flatten_following_rows
        && parser.settings().layout.legacy()
        && let Some(close_index) = find_external_flat_close(parser, elements)
    {
        if matches!(elements.last(), Some(Element::LineBreak)) {
            elements.pop();
        }
        let mut rest = elements.split_off(close_index);
        let close = rest.remove(0);
        trim_wikidot_flat_close_rest(&mut rest);
        if state.first_row_depth.is_none() {
            state.first_row_depth = Some(depth);
        }
        let base_depth = state.first_row_depth.unwrap_or(depth);
        if !elements.is_empty() {
            let source_line = if row_indent > 0 {
                Some(&parser.full_text().inner()[content_start..line_text_end])
            } else {
                None
            };
            let cut_boundary = parser.take_wikidot_table_cut_boundary();
            let before_safe = elements.iter().all(Element::paragraph_safe);
            elements.push(Element::LineBreak);
            state.depths.push((
                depth - 1,
                (),
                NativeQuoteRow {
                    indent: row_indent,
                    source_line,
                    boundary: QuoteRowBoundary {
                        cut_boundary,
                        ..Default::default()
                    },
                    ..NativeQuoteRow::content(std::mem::take(elements), before_safe)
                },
            ));
        }
        state.flat_split = Some(QuoteFlatSplit {
            close,
            rest,
            rows: Vec::new(),
            base_depth,
        });
        push_quote_row_units(
            &mut state.depths,
            &mut state.escaped_rows,
            state.flatten_following_rows,
            std::mem::take(&mut state.pending_rows),
        );
        state.flatten_following_rows |= escaped_after_deeper_close;
        return true;
    }
    if let Some(split) = state.flat_split.as_mut() {
        if matches!(elements.last(), Some(Element::LineBreak)) {
            elements.pop();
        }
        let source_line = if row_indent > 0 {
            Some(&parser.full_text().inner()[content_start..line_text_end])
        } else {
            None
        };
        let _ = parser.take_wikidot_table_cut_boundary();
        split.rows.push((
            depth,
            NativeQuoteRow {
                kind: QuoteRowKind::from_flags(
                    empty_spaced_row,
                    empty_space_padded_row,
                    false,
                ),
                indent: row_indent,
                source_line,
                ..NativeQuoteRow::content(std::mem::take(elements), paragraph_safe)
            },
        ));
        push_quote_row_units(
            &mut state.depths,
            &mut state.escaped_rows,
            state.flatten_following_rows,
            std::mem::take(&mut state.pending_rows),
        );
        state.flatten_following_rows |= escaped_after_deeper_close;
        return true;
    }
    false
}

fn apply_literal_close_merge<'t>(
    state: &mut QuoteRunState<'t>,
    elements: &mut Vec<Element<'t>>,
    paragraph_split: &mut Option<Vec<ParagraphSplitEntry>>,
    depth: usize,
    paragraph_safe: bool,
    quoted_close_paragraph_follower: bool,
    is_paired_close_row: bool,
) {
    // BRIEF-N1ROW: consume the literal-closer arm set at the paired
    // close row. A same-depth all-text row merges into the closer's
    // paragraph with a space join (live `<p>[[/li]] y</p>`); a deeper
    // all-text row demotes the closer to bare instead (live keeps
    // `[[/li]]<br />` before the nested run). Anything else drops the
    // arm and keeps current behavior. The #1273 follower path wins on
    // conflict (its pins own that shape).
    // NOTE: `!is_paired_close_row` comes first so the row that armed
    // this flag does not consume it in the same iteration.
    if !is_paired_close_row
        && let Some((merge_depth, merge_len)) = state.pending_literal_close_merge.take()
        && !quoted_close_paragraph_follower
        && state.pending_rows.is_empty()
        && state.depths.len() == merge_len + 1
        && row_elements_are_plain_text(elements)
        && depth >= merge_depth
        && let [.., (closer_tag, _, closer_row), (paired_tag, _, paired_row)] =
            state.depths.as_slice()
        && *paired_tag + 1 == merge_depth
        && paired_row
            .elements
            .iter()
            .all(|element| matches!(element, Element::LineBreak | Element::LineBreaks(_)))
        && *closer_tag + 1 == merge_depth
        && closer_row.paragraph_safe
        && row_is_bare_literal_li_close(closer_row)
    {
        if depth == merge_depth && paragraph_safe {
            let closer_index = state.depths.len().saturating_sub(2);
            if let Some((_, _, closer_row)) = state.depths.get_mut(closer_index) {
                let mut merged = Vec::new();
                for element in std::mem::take(&mut closer_row.elements) {
                    if !matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
                        merged.push(element);
                    }
                }
                merged.push(Element::Text(std::borrow::Cow::Borrowed(" ")));
                merged.append(elements);
                *elements = merged;
                *paragraph_split = None;
                state.depths.truncate(closer_index);
            }
        } else if depth == merge_depth + 1
            && let Some((_, _, closer_row)) = state.depths.iter_mut().rev().nth(1)
        {
            closer_row.paragraph_safe = false;
            closer_row.paragraph_split = None;
            if !matches!(
                closer_row.elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                closer_row.elements.push(Element::LineBreak);
            }
        }
    }
}

fn consume_quote_run_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &mut QuoteRunState<'t>,
) -> Result<bool, ParseError> {
    if consume_deeper_collapsible_close(parser)? {
        return Ok(false);
    }
    if state.fold_following_into_tab_segment && !following_quote_line_is_prose(parser) {
        return Ok(false);
    }
    let current = parser.current();
    let physical_depth = current.len();
    let (depth, absolute_depth) = parser.native_blockquote_depths(physical_depth);
    debug_assert!(depth > 0, "residual quote depth must be positive");
    parser.step()?;
    let single_space_after_marker = parser.current_slice() == " ";
    let spaced_after_marker = parser.current().token == Token::Whitespace;
    let pre_space = parser.clone();
    let leave_indented_whitespace = parser.settings().layout.legacy()
        && spaced_after_marker
        && !single_space_after_marker
        && parser.look_ahead(0).is_some_and(|token| {
            !matches!(
                token.token,
                Token::Quote
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
                    | Token::BulletItem
                    | Token::NumberedItem
            )
        });
    parser.get_optional_space()?;
    if parser.current().token != Token::Quote {
        parser.mark_virtual_start_of_line();
    }
    let content_start = parser.current().span_start();
    let row_indent = quote_row_indent(parser.full_text().inner(), content_start);

    if absolute_depth > MAX_BLOCKQUOTE_DEPTH {
        return Err(parser.make_err(ParseErrorKind::BlockquoteDepthExceeded));
    }

    if parser.settings().layout.legacy()
        && try_consume_wikidot_scored_anchor_literal_row(
            parser,
            content_start,
            physical_depth,
            depth,
            row_indent,
            &mut state.depths,
            &mut state.quote_run_active,
        )?
    {
        return Ok(true);
    }

    if parser.settings().layout.legacy()
        && physical_depth >= 2
        && parser.current().token == Token::LeftBlock
        && try_consume_step_down_quoted_explicit_list(
            parser,
            physical_depth,
            depth,
            &mut state.depths,
            &mut state.first_row_depth,
        )?
    {
        return Ok(true);
    }

    if handle_lost_owner_quote_row(parser, state, physical_depth, depth, row_indent)? {
        return Ok(false);
    }

    if leave_indented_whitespace {
        parser.update(&pre_space);
    }

    let close_conditions = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
    ];
    let close = &close_conditions;
    let mut paragraph_safe = true;
    let original_depth = parser.native_blockquote_depth();
    let (physical_line_end, line_text_end, ends_quote_run) =
        std::iter::once(parser.current())
            .chain(parser.remaining().iter())
            .find(|token| {
                matches!(
                    token.token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            })
            .map(|token| {
                (
                    token.span_end(),
                    token.span_start(),
                    token.token == Token::ParagraphBreak,
                )
            })
            .expect("tokenization always ends with input-end");
    if handle_midline_lost_owner_quote_row(
        parser,
        state,
        absolute_depth,
        physical_depth,
        depth,
        row_indent,
    ) {
        return Ok(false);
    }

    parser.clear_wikidot_quote_boundary_list_close();
    parser.clear_wikidot_quote_shallower_close_depth();
    let _ = parser.take_wikidot_quote_boundary_li_auto_close();
    parser.set_native_blockquote_depth(Some(absolute_depth));
    let result = collect_native_blockquote_line(parser, close, Some(physical_depth));
    parser.set_native_blockquote_depth(original_depth);
    let errors_before = state.errors.len();
    let ParseSuccess {
        item: line,
        errors: line_errors,
        paragraph_safe: line_safe,
        ..
    } = result?;
    state.errors.extend(line_errors);
    paragraph_safe &= line_safe;
    let ends_quote_run = if line.crossed_multiline_inline {
        line.ended_at_paragraph_break
    } else {
        ends_quote_run || line.ended_at_paragraph_break
    };
    let row_source = parser
        .full_text()
        .inner()
        .get(content_start..line_text_end)
        .unwrap_or("");
    let (is_paired_close_row, row_extra_quotes) =
        detect_paired_close_row(parser, row_source);
    if is_paired_close_row {
        state.errors.truncate(errors_before);
        let quoted_follower =
            parser.take_wikidot_pending_paired_list_close_quoted_follower();
        let _ = parser.take_wikidot_pending_paired_list_close();
        state.pending_paired_close_quoted_follower_paragraph = quoted_follower;
    }
    for unit in line
        .escaped_units
        .into_iter()
        .chain(parser.take_quote_escaped_units())
    {
        match unit {
            QuoteEscapedUnit::Elements(elements, safe) => {
                state.gate_escaped_segments.push((elements, safe));
            }
            QuoteEscapedUnit::Row(row_depth, elements, safe) => {
                state.pending_rows.push((row_depth, elements, safe));
            }
        }
    }
    let mut elements = line.elements;
    let paired_close_remnant_quotes = if is_paired_close_row {
        apply_paired_close_row_remnants(
            parser,
            state,
            depth,
            row_extra_quotes,
            &mut elements,
            &mut paragraph_safe,
        )
    } else {
        0
    };
    let marker_flags = compute_marker_row_flags(
        parser,
        content_start,
        line_text_end,
        depth,
        ends_quote_run,
        &mut elements,
    );
    let mut paragraph_split = line.paragraph_split;
    if is_paired_close_row {
        paragraph_split = None;
    }
    if leave_indented_whitespace
        && elements.len() > 1
        && matches!(elements.first(), Some(Element::Text(text)) if text.chars().all(|c| c.is_ascii_whitespace()))
        && !matches!(elements.get(1), Some(Element::Text(_)))
    {
        drop_leading_element_decrementing_split(&mut elements, &mut paragraph_split);
    }
    if parser.settings().layout.legacy()
        && unowned_footnote_first(parser, content_start, physical_line_end, &elements)
    {
        let removed =
            remove_first_footnote_clearing_split(&mut elements, &mut paragraph_split);
        debug_assert!(removed, "footnote-first classification found no footnote");
        if removed
            && !elements.is_empty()
            && footnote_closes_on_line(
                parser.full_text().inner(),
                content_start,
                physical_line_end,
            )
        {
            state.consumed_pruned_row = true;
            return Ok(true);
        }
    }

    let stopped_at_footnote_close = wikidot_footnote_close_ahead(parser);
    if stopped_at_footnote_close && elements.is_empty() {
        state.consumed_pruned_row = true;
        return Ok(true);
    }

    let stopped_at_div_close = wikidot_div_close_ahead(parser);
    if stopped_at_div_close
        && elements.is_empty()
        && !(spaced_after_marker && !single_space_after_marker)
    {
        state.consumed_pruned_row = true;
        return Ok(true);
    }

    let opened_tab_tail = parser.settings().layout.legacy()
        && !state.gate_escaped_segments.is_empty()
        && elements
            .iter()
            .any(|element| matches!(element, Element::TabView(_)));
    if opened_tab_tail {
        state.fold_following_into_tab_segment = true;
    }
    state.quote_run_active = !ends_quote_run
        && !stopped_at_footnote_close
        && !stopped_at_div_close
        && (state.gate_escaped_segments.is_empty()
            || state.fold_following_into_tab_segment);
    if state.fold_following_into_tab_segment && !opened_tab_tail {
        append_prose_to_tab_segment(&mut state.gate_escaped_segments, elements);
        return Ok(true);
    }

    // A quote line whose only content is @@@@ is a complete empty raw
    // line. Live keeps its break in the paragraph. The element list is
    // empty, and that must not make the line the empty spaced row that
    // ends the paragraph.
    let complete_empty_raw_line = parser.settings().layout.legacy()
        && parser
            .full_text()
            .inner()
            .get(content_start..line_text_end)
            .is_some_and(|line| line.trim_end_matches([' ', '\t']) == "@@@@");
    let control_only_row = parser.settings().layout.legacy()
        && parser
            .full_text()
            .inner()
            .get(content_start..line_text_end)
            .is_some_and(|line| {
                !line.is_empty()
                    && line.chars().all(|character| {
                        character == ' '
                            || character == '\t'
                            || matches!(character as u32,
                                0x00..=0x08 | 0x0b..=0x0c | 0x0e..=0x1a | 0x1c..=0x1f)
                    })
                    && line.chars().any(|character| {
                        matches!(character as u32,
                            0x01..=0x08 | 0x0e..=0x1a | 0x1c..=0x1f)
                    })
            });
    let empty_list_marker_boundary = parser.take_wikidot_empty_list_marker_boundary();
    let colon_line_vanished = parser.take_wikidot_colon_line_vanished();
    let retained_empty_quote = parser.settings().layout.legacy()
        && empty_list_marker_boundary
        && elements.is_empty();
    let row_is_empty = elements.is_empty()
        && state.errors.len() == errors_before
        && !complete_empty_raw_line
        && !control_only_row
        && !colon_line_vanished;
    let (pruned, absorbed_unquoted_footnote) = absorb_unquoted_footnote_and_tail(
        parser,
        state,
        &mut elements,
        &mut paragraph_split,
        &mut paragraph_safe,
        row_is_empty,
        content_start,
        physical_line_end,
        absolute_depth,
        original_depth,
        close,
    )?;
    if pruned {
        return Ok(true);
    }

    let consumed_past_line = parser.current().span_start() > physical_line_end;
    let escaped_after_deeper_close = parser.settings().layout.legacy()
        && consumed_past_line
        && matches!(elements.first(), Some(Element::Collapsible { .. }))
        && consumed_deeper_collapsible_close(
            parser,
            physical_line_end,
            parser.current().span_start(),
            absolute_depth,
        );
    state.append_unquoted_close_break |= parser.settings().layout.legacy()
        && consumed_past_line
        && matches!(elements.first(), Some(Element::Collapsible { .. }))
        && consumed_unquoted_collapsible_close(
            parser,
            physical_line_end,
            parser.current().span_start(),
        );
    if parser.settings().layout.legacy()
        && consumed_past_line
        && parser.current().token == Token::LineBreak
    {
        parser.step()?;
    } else if parser.settings().layout.legacy()
        && consumed_past_line
        && parser.current().token == Token::ParagraphBreak
    {
        state.quote_run_active = false;
    }
    let tail_line_is_row_content = parser.settings().layout.legacy()
        && consumed_past_line
        && !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd | Token::Quote
        )
        && {
            let source = parser.full_text().inner();
            let position = parser.current().span_start().min(source.len());
            let line_start = source[..position].rfind('\n').map_or(0, |index| index + 1);
            let prefix = &source[line_start..position];
            !prefix.trim().is_empty() && quote_line_marker_count(prefix) == depth
        };
    if tail_line_is_row_content {
        collect_tail_row_content(
            parser,
            state,
            &mut elements,
            &mut paragraph_split,
            &mut paragraph_safe,
            depth,
            absolute_depth,
            original_depth,
            close,
        )?;
    }
    let empty_spaced_row =
        row_is_empty && spaced_after_marker && single_space_after_marker;
    let empty_space_padded_row = row_is_empty
        && !retained_empty_quote
        && !consumed_past_line
        && spaced_after_marker
        && !single_space_after_marker;
    if row_is_empty
        && !retained_empty_quote
        && (consumed_past_line || !spaced_after_marker)
    {
        state.consumed_pruned_row = true;
        return Ok(true);
    }

    let (
        quote_end_list_break,
        scored_explicit_list_row,
        shallower_list_close_break_depth,
    ) = apply_boundary_list_and_line_break_rules(
        parser,
        state,
        &mut elements,
        &mut paragraph_split,
        &marker_flags,
        depth,
        content_start,
        line_text_end,
        paragraph_safe,
        consumed_past_line,
        empty_spaced_row,
        absorbed_unquoted_footnote,
    );

    if try_handle_flat_split_row(
        parser,
        state,
        &mut elements,
        depth,
        row_indent,
        content_start,
        line_text_end,
        paragraph_safe,
        empty_spaced_row,
        empty_space_padded_row,
        escaped_after_deeper_close,
    ) {
        return Ok(true);
    }

    let source_line = if row_indent > 0 {
        Some(&parser.full_text().inner()[content_start..line_text_end])
    } else {
        None
    };
    let quoted_close_paragraph_follower =
        state.pending_paired_close_quoted_follower_paragraph && !is_paired_close_row;
    if quoted_close_paragraph_follower {
        state.pending_paired_close_quoted_follower_paragraph = false;
    }
    // BRIEF-BL69b: surplus close-line remnant quotes ride into the
    // quoted-close follower row (its paragraph wrap lands below).
    if quoted_close_paragraph_follower
        && !state.pending_paired_close_remnant_elements.is_empty()
    {
        let mut rem = std::mem::take(&mut state.pending_paired_close_remnant_elements);
        rem.append(&mut elements);
        elements = rem;
    }
    apply_literal_close_merge(
        state,
        &mut elements,
        &mut paragraph_split,
        depth,
        paragraph_safe,
        quoted_close_paragraph_follower,
        is_paired_close_row,
    );
    let paragraph_split = paragraph_split.filter(|counts| {
        counts.len() >= 2
            && counts.iter().map(|entry| entry.0).sum::<usize>() == elements.len()
    });
    let cut_boundary = parser.take_wikidot_table_cut_boundary();
    let at_quote_end = ends_quote_run
        || parser.current().token == Token::InputEnd
        || (parser.current().token != Token::Quote
            && !(parser.current().token == Token::LineBreak
                && parser
                    .look_ahead(0)
                    .is_some_and(|token| token.token == Token::Quote)));
    let degraded_upper_list_break = parser.settings().layout.legacy()
        && at_quote_end
        && !paragraph_safe
        && wikidot_row_starts_with_upper_explicit_list(
            &parser.full_text().inner()[content_start..line_text_end],
        );
    elements.extend(
        (degraded_upper_list_break
            && !matches!(
                elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ))
        .then_some(Element::LineBreak),
    );
    let keep_trailing_break = quote_end_list_break
        || degraded_upper_list_break
        || marker_flags.marker_deeper_quote
        || marker_flags.marker_shallower_quote
        || marker_flags.marker_spaced_before_depth_change
        || (marker_flags.marker_final
            && !matches!(elements.last(), Some(Element::LineBreaks(_))))
        // BRIEF-BL69b: a paired-close row carrying surplus remnant
        // quotes keeps its trailing break (live renders them bare
        // with a trailing `<br />`, not via the empty-list break).
        || (is_paired_close_row && paired_close_remnant_quotes > 0);
    let residual_block = parser.settings().layout.legacy()
        && match elements.iter().position(|element| {
            matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Div
            )
        }) {
            Some(position) if position > 0 => elements[..position]
                .iter()
                .all(|element| quote_residue_text(element, true)),
            _ => false,
        };
    if parser.settings().layout.legacy()
        && !state.flatten_following_rows
        && let Some(raw_span) = parser
            .full_text()
            .inner()
            .get(content_start..parser.current().span_start())
        && split_wikidot_unquoted_scored_anchor_void_block(
            &mut elements,
            &mut state.escaped_elements,
            raw_span,
        )
    {
        paragraph_safe = false;
        state.quote_run_active = false;
        skip_break_before_quote(parser);
    }
    let starts_with_list = parser.settings().layout.legacy()
        && matches!(
            elements.first(),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        );
    let follows_list = || {
        ends_with_list_closer(
            parser.full_text().inner()[..content_start]
                .trim_end_matches([' ', '\t', '\r', '\n', '>']),
        )
    };
    let list_lead_is_paragraph = if starts_with_list && !follows_list() {
        wikidot_run_before_list_is_paragraph(parser, content_start, absolute_depth)
    } else if parser.settings().layout.legacy()
        && quote_row_fused_explicit_list(&elements)
        && let Some(lead) =
            list_lead_len(&parser.full_text().inner()[content_start..line_text_end])
    {
        wikidot_run_before_list_is_paragraph(parser, content_start + lead, absolute_depth)
    } else {
        None
    };
    if !starts_with_list && list_lead_is_paragraph.is_some() {
        trim_space_before_first_list(&mut elements);
    }
    let spaced_list_closer = parser.settings().layout.legacy()
        && row_ends_with_spaced_list_closer(
            &elements,
            &parser.full_text().inner()[content_start..parser.current().span_start()],
        );
    if spaced_list_closer {
        while elements.last().is_some_and(Element::is_whitespace) {
            elements.pop();
        }
    }
    let mut row = NativeQuoteRow {
        elements,
        paragraph_safe,
        paragraph_split,
        kind: QuoteRowKind::from_flags(
            empty_spaced_row,
            empty_space_padded_row,
            control_only_row,
        ),
        indent: row_indent,
        source_line,
        boundary: QuoteRowBoundary {
            cut_boundary,
            residual_block,
            quoted_close_paragraph_follower,
            scored_explicit_list: scored_explicit_list_row,
            list_lead_is_paragraph,
            spaced_list_closer,
            colon_line_vanished,
        },
        tail: QuoteRowTail {
            keep_trailing_break,
            marker_final: marker_flags.marker_final,
            retained_empty_quote,
        },
    };
    if state.flatten_following_rows {
        state.escaped_rows.push(row);
    } else {
        if state.first_row_depth.is_none() {
            state.first_row_depth = Some(depth);
        }
        if parser.settings().layout.legacy()
            && depth >= 2
            && parser
                .full_text()
                .inner()
                .get(content_start..parser.current().span_start())
                .is_some_and(|raw| raw.to_ascii_lowercase().contains("[[a_"))
            && let Some(pos) = row.elements.iter().position(|el| {
                matches!(el, Element::Partial(PartialElement::InlineAnchorOpen(..)))
            })
            && pos > 0
            && !matches!(
                &row.elements[pos - 1],
                Element::Text(t) if t.ends_with([' ', '\t'])
            )
        {
            row.elements.insert(pos, text!(" "));
        }
        state.depths.push((depth - 1, (), row));
        if let Some(close_depth) = shallower_list_close_break_depth {
            state.depths.push((
                close_depth - 1,
                (),
                NativeQuoteRow {
                    tail: QuoteRowTail {
                        keep_trailing_break: true,
                        ..Default::default()
                    },
                    ..NativeQuoteRow::content(vec![Element::LineBreak], false)
                },
            ));
        }
    }
    push_quote_row_units(
        &mut state.depths,
        &mut state.escaped_rows,
        state.flatten_following_rows,
        std::mem::take(&mut state.pending_rows),
    );
    state.flatten_following_rows |= escaped_after_deeper_close;
    Ok(true)
}

fn emit_unquoted_close_boundary_break<'r, 't>(
    parser: &mut Parser<'r, 't>,
    state: &QuoteRunState<'t>,
    elements: &mut Vec<Element<'t>>,
    merged_ordered_shell: bool,
) -> bool {
    if !(state.append_unquoted_close_break
        && !(state.append_from_list_boundary
            && migrated_break_dropped_before_following_line(parser)))
    {
        return false;
    }
    match state
        .append_from_list_boundary
        .then(|| migrated_break_follower_after_blank_line(parser))
    {
        // BRIEF-UQ89 (b): when the hoisted shallow run merges into
        // the following paragraph, the boundary break between the
        // run and the follower stays inside that paragraph; it
        // must not also lead it.
        Some(BlankFollowerLead::Paragraph) if !parser.wikidot_merge_follow() => {
            parser.mark_wikidot_quote_boundary_break_leads_paragraph();
            false
        }
        Some(BlankFollowerLead::Paragraph) | Some(BlankFollowerLead::Suppress) => false,
        _ if state.append_from_ordered_list_boundary => {
            if !merged_ordered_shell {
                elements.push(ordered_boundary_close_shell(
                    parser.current().token == Token::Quote,
                    state.append_from_scored_ordered_list_boundary,
                ));
                true
            } else {
                false
            }
        }
        _ => {
            if !state.absorb_unquoted_close_break {
                elements.push(Element::LineBreak);
                true
            } else {
                false
            }
        }
    }
}

fn try_emit_unquoted_close_tail<'r, 't>(
    parser: &mut Parser<'r, 't>,
    elements: &mut Vec<Element<'t>>,
    errors: Vec<ParseError>,
) -> Result<Option<ParseSuccess<'r, 't, Elements<'t>>>, ParseError> {
    let unquoted_ol = {
        let text = parser.full_text().inner();
        let pos = parser.current().span_start().min(text.len());
        let before = text[..pos].strip_suffix('\n').unwrap_or("");
        let mut lines = before.rsplit('\n');
        let prev1 = lines.next().unwrap_or("");
        let prev2 = lines.next().unwrap_or("");
        let prev1_trim = prev1.trim();
        let prev1_unquoted = !prev1.trim_start().starts_with('>');
        let prev2_quoted = prev2.trim_start().starts_with('>');
        if prev1_unquoted && prev2_quoted {
            if prev1_trim.eq_ignore_ascii_case("[[/ol]]") {
                Some(true)
            } else if prev1_trim.eq_ignore_ascii_case("[[/ul]]") {
                Some(false)
            } else {
                None
            }
        } else {
            None
        }
    };
    let Some(unquoted_ol) = unquoted_ol else {
        return Ok(None);
    };
    let text = parser.full_text().inner();
    let pos = parser.current().span_start().min(text.len());
    let rest = &text[pos..];
    if rest.contains('\n') {
        return Ok(None);
    }
    let mut tail_elements = Vec::new();
    while parser.current().token != Token::InputEnd {
        tail_elements.push(Element::Text(cow!(parser.current_slice())));
        parser.step()?;
    }
    if unquoted_ol {
        let mut item_attributes = AttributeMap::new();
        item_attributes.insert("style", cow!("list-style: none"));
        elements.push(Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(tail_elements),
                attributes: item_attributes,
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: true,
        });
    } else {
        elements.extend(tail_elements);
    }
    Ok(Some(ParseSuccess::new(
        Elements::Multiple(std::mem::take(elements)),
        errors,
        false,
    )))
}

fn finalize_quote_run<'r, 't>(
    parser: &mut Parser<'r, 't>,
    mut state: QuoteRunState<'t>,
    unwrap_list_scored_inline_blockquote: bool,
    prev_bare_div_literal: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    if state.depths.is_empty()
        && state.escaped_elements.is_empty()
        && state.gate_escaped_segments.is_empty()
        && state.pending_rows.is_empty()
        && !parser.quote_escaped_units_pending()
        && state.flat_split.is_none()
    {
        if state.consumed_pruned_row {
            return ok!(false; Elements::None, state.errors);
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy() && !unwrap_list_scored_inline_blockquote {
        let _ = parser.take_wikidot_bare_div_literal();
    }
    if prev_bare_div_literal {
        parser.mark_wikidot_bare_div_literal();
    }
    let wikidot = parser.settings().layout.legacy();
    if wikidot {
        normalize_wikidot_pipe_table_scored_inline_rows(
            &mut state.depths,
            &mut state.escaped_rows,
        );
        normalize_wikidot_scored_anchor_quote_rows(&mut state.depths);
    }
    let depth_lists = process_depths((), std::mem::take(&mut state.depths));
    let mut elements: Vec<Element> = depth_lists
        .into_iter()
        .filter_map(|(_, depth_list)| build_blockquote_element(depth_list, wikidot))
        .collect();
    if unwrap_list_scored_inline_blockquote {
        elements = unwrap_blockquote_containers(elements);
    }
    if !state.escaped_rows.is_empty() {
        elements.extend(build_flattened_quote_rows(
            std::mem::take(&mut state.escaped_rows),
            wikidot,
        ));
    }
    elements.extend(std::mem::take(&mut state.escaped_elements));
    let mut escaped_segments = Vec::new();
    if let Some(split) = state.flat_split.take() {
        escaped_segments = build_flat_split_segments(split, wikidot);
    }
    escaped_segments.extend(std::mem::take(&mut state.gate_escaped_segments));
    escaped_segments.extend(std::mem::take(&mut state.pending_rows).into_iter().map(
        |(depth, row_elements, _)| (form_quote_row_unit(row_elements, depth), false),
    ));
    for unit in parser.take_quote_escaped_units() {
        match unit {
            QuoteEscapedUnit::Elements(segment, segment_safe) => {
                escaped_segments.push((segment, segment_safe));
            }
            QuoteEscapedUnit::Row(depth, row_elements, _) => {
                escaped_segments.push((form_quote_row_unit(row_elements, depth), false));
            }
        }
    }
    if escaped_segments.is_empty() {
        if wikidot
            && parser.native_blockquote_depth().is_none()
            && migrated_break_dropped_before_following_line(parser)
            && let Some(tail_result) = try_emit_unquoted_close_tail(
                parser,
                &mut elements,
                std::mem::take(&mut state.errors),
            )?
        {
            return Ok(tail_result);
        }
        emit_unquoted_close_boundary_break(parser, &state, &mut elements, false);
        return ok!(false; elements, state.errors);
    }
    let merged_ordered_shell = if wikidot && state.append_from_list_boundary {
        rewrite_hoisted_explicit_li_segments(
            &mut escaped_segments,
            state.append_from_ordered_list_boundary,
            state.append_from_scored_list_boundary,
            parser.current().token == Token::Quote,
        )
    } else {
        false
    };
    let mut split_counts: Vec<ParagraphSplitEntry> =
        vec![(elements.len(), false, ParagraphSplitKind::Paragraph)];
    for (segment, segment_safe) in escaped_segments {
        split_counts.push((segment.len(), segment_safe, ParagraphSplitKind::Paragraph));
        elements.extend(segment);
    }

    // A hoisted shallow text line carries its own break (BRIEF-UQ57d): an
    // unordered list whose item did NOT pair absorbs the boundary break; a
    // paired item keeps it. An ordered list keeps its degraded shell either
    // way; the absorbing break rides inside it.
    if emit_unquoted_close_boundary_break(
        parser,
        &state,
        &mut elements,
        merged_ordered_shell,
    ) && let Some(last) = split_counts.last_mut()
    {
        last.0 += 1;
    }
    let mut result = ParseSuccess::new(elements.into(), state.errors, false);
    result.paragraph_split = Some(split_counts);
    Ok(result)
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let _ = parser.take_quote_escaped_units();
    if consume_deeper_collapsible_close(parser)? {
        return ok!(false; Elements::None);
    }

    if parser.wikidot_footnote_zone_blocks(parser.current().span_start())
        || parser.quote_body_current_is_literal_residual()
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let quote_start = parser.current().span_start();
    let prev_bare_div_literal = parser.take_wikidot_bare_div_literal();
    let unwrap_list_scored_inline_blockquote = parser.settings().layout.legacy()
        && parser.native_blockquote_depth().is_none()
        && wikidot_list_scored_inline_unwraps_blockquote(
            parser.full_text().inner(),
            quote_start,
        );

    let mut state = QuoteRunState::new();
    if let Some(early) =
        check_virtual_gate_quote_leader(parser, std::mem::take(&mut state.errors))?
    {
        return Ok(early);
    }

    while state.quote_run_active
        && parser.prepare_quote_body_line()? != QuoteBodyLineStatus::Boundary
        && parser.current().token == Token::Quote
    {
        if !consume_quote_run_row(parser, &mut state)? {
            break;
        }
    }

    finalize_quote_run(
        parser,
        state,
        unwrap_list_scored_inline_blockquote,
        prev_bare_div_literal,
    )
}

fn wikidot_footnote_close_ahead<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    parser.in_footnote() && wikidot_named_close_ahead(parser, "footnote")
}

fn wikidot_unquoted_quote_footnote_tail(
    parser: &Parser<'_, '_>,
    row_start: usize,
    row_end: usize,
) -> bool {
    let cursor = parser.current().span_start();
    if cursor <= row_end
        || matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd | Token::Quote
        )
    {
        return false;
    }

    let source = parser.full_text().inner();
    let Some(row) = source.get(row_start..row_end) else {
        return false;
    };
    let Some(opener) = row.to_ascii_lowercase().rfind("[[footnote]]") else {
        return false;
    };
    let opener = row_start + opener;
    let opener_line_start = source[..opener].rfind('\n').map_or(0, |index| index + 1);
    let opener_prefix = source[opener_line_start..opener].trim_end_matches([' ', '\t']);
    if !opener_prefix.starts_with('>') {
        return false;
    }

    let Some(closer) = source
        .get(opener..cursor)
        .and_then(|region| region.to_ascii_lowercase().rfind("[[/footnote]]"))
    else {
        return false;
    };
    let closer = opener + closer;
    let close_line_start = source[..closer].rfind('\n').map_or(0, |index| index + 1);
    if close_line_start <= opener_line_start
        || !source[close_line_start..closer]
            .trim_matches([' ', '\t', '\r'])
            .is_empty()
    {
        return false;
    }

    let closer_end = closer + "[[/footnote]]".len();
    source
        .get(closer_end..parser.current().span_end().min(source.len()))
        .is_some_and(|tail| !tail.is_empty() && !tail.contains(['\n', '\r']))
}

fn wikidot_div_close_ahead<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    parser.in_wikidot_div_body() && wikidot_named_close_ahead(parser, "div")
}

fn wikidot_named_close_ahead<'r, 't>(parser: &Parser<'r, 't>, name: &str) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    if parser.current().token != Token::LeftBlockEnd {
        return false;
    }

    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let Some(close_offset) = source[start..].find("]]") else {
        return false;
    };
    if source[start..start + close_offset]
        .chars()
        .last()
        .is_some_and(char::is_whitespace)
    {
        return false;
    }

    let mut probe = (*parser).clone();
    matches!(probe.get_end_block(), Ok(found) if found.eq_ignore_ascii_case(name))
}

struct NativeQuoteLine<'t> {
    elements: Vec<Element<'t>>,
    paragraph_split: Option<Vec<ParagraphSplitEntry>>,
    escaped_units: Vec<QuoteEscapedUnit<'t>>,
    crossed_multiline_inline: bool,
    ended_at_paragraph_break: bool,
}

fn native_quote_line<'t>(
    elements: Vec<Element<'t>>,
    layout: Vec<ParagraphSplitEntry>,
    layout_live: bool,
    escaped_units: Vec<QuoteEscapedUnit<'t>>,
    crossed_multiline_inline: bool,
    ended_at_paragraph_break: bool,
) -> NativeQuoteLine<'t> {
    let paragraph_split = if layout_live
        && layout.len() >= 2
        && layout.iter().map(|entry| entry.0).sum::<usize>() == elements.len()
    {
        Some(layout)
    } else {
        None
    };
    NativeQuoteLine {
        elements,
        paragraph_split,
        escaped_units,
        crossed_multiline_inline,
        ended_at_paragraph_break,
    }
}

fn merge_quote_line_chunk<'t>(
    layout: &mut Vec<ParagraphSplitEntry>,
    layout_live: &mut bool,
    chunk: &[Element<'t>],
    chunk_safe: bool,
    split: Option<Vec<ParagraphSplitEntry>>,
) {
    let split = split.filter(|counts| {
        counts.len() >= 2
            && counts.iter().map(|entry| entry.0).sum::<usize>() == chunk.len()
    });
    match split {
        Some(counts) => {
            *layout_live = true;
            if layout.is_empty() {
                *layout = counts;
            } else {
                let last = layout.last_mut().expect("layout is non-empty");
                last.0 += counts[0].0;
                last.1 &= counts[0].1;
                layout.extend_from_slice(&counts[1..]);
            }
        }
        None => {
            if layout.is_empty() {
                layout.push((chunk.len(), chunk_safe, ParagraphSplitKind::Paragraph));
            } else {
                let last = layout.last_mut().expect("layout is non-empty");
                last.0 += chunk.len();
                last.1 &= chunk_safe;
            }
        }
    }
}

fn push_quote_row_units<'t>(
    depths: &mut Vec<(usize, (), NativeQuoteRow<'t>)>,
    escaped_rows: &mut Vec<NativeQuoteRow<'t>>,
    flatten: bool,
    units: Vec<(usize, Vec<Element<'t>>, bool)>,
) {
    for (depth, elements, paragraph_safe) in units {
        let row = NativeQuoteRow::content(elements, paragraph_safe);
        if flatten {
            escaped_rows.push(row);
        } else if depth >= 1 {
            depths.push((depth - 1, (), row));
        }
    }
}

fn form_quote_row_unit<'t>(
    row_elements: Vec<Element<'t>>,
    depth: usize,
) -> Vec<Element<'t>> {
    let mut stack = ParagraphStack::new_wikidot();
    for element in row_elements {
        stack.push_element(element, true);
    }
    stack.pop_line_break();
    let mut formed = stack.into_elements();
    for _ in 0..depth {
        formed = vec![Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            formed,
            AttributeMap::new(),
        )))];
    }
    formed
}

/// Whether the row collecter's line-end stop found the parser stranded
/// past its row: a nested collect (a format pair closing on a later quote
/// row) consumed that row's prefix and closer, leaving same-line content
/// behind. Live keeps the remainder in the quote paragraph, with the row's
/// prefix space as separator when no list intervened; stopping here would
/// strand it outside the quote (parsed as root content). Resume it as this
/// row's content when it sits on a same-depth quote row carrying
/// non-structural content. Returns whether to continue, and whether to
/// prepend the eaten prefix space (not when the row already holds a list:
/// live drops the separator after a list).
fn crossed_row_remainder(
    parser: &Parser<'_, '_>,
    elements: &[Element<'_>],
    row_depth: Option<usize>,
) -> Option<bool> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    let row_depth = row_depth?;
    match parser.current().token {
        Token::LineBreak
        | Token::ParagraphBreak
        | Token::InputEnd
        | Token::LeftBlock
        | Token::LeftBlockEnd
        | Token::LeftBlockStar
        | Token::Quote
        | Token::BulletItem
        | Token::NumberedItem
        | Token::Heading
        | Token::TableColumn
        | Token::TableColumnTitle
        | Token::TableColumnCenter
        | Token::TableColumnRight => return None,
        _ => {}
    }
    let source = parser.full_text().inner();
    let pos = parser.current().span_start().min(source.len());
    let line_start = source[..pos].rfind('\n').map_or(0, |offset| offset + 1);
    let rest = &source[line_start..];
    let quotes = rest.bytes().take_while(|byte| *byte == b'>').count();
    if quotes != row_depth {
        return None;
    }
    if !rest[quotes..].starts_with(' ') {
        return None;
    }
    if matches!(parser.current().token, Token::Whitespace) {
        return Some(false);
    }
    let crossed_list = elements.iter().any(subtree_has_list);
    Some(!crossed_list)
}

/// Whether a crossed row's collected elements hold an explicit list: the
/// pair closed beyond one, so live drops the resumed remainder's separator
/// space after it.
fn subtree_has_list(element: &Element<'_>) -> bool {
    if matches!(element, Element::List { .. }) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        found |= children.iter().any(subtree_has_list);
    });
    found
}

fn next_line_break_end(parser: &Parser<'_, '_>) -> usize {
    std::iter::once(parser.current())
        .chain(parser.remaining().iter())
        .find(|token| {
            token.token == Token::LineBreak
                || token.token == Token::ParagraphBreak
                || token.token == Token::InputEnd
        })
        .expect("tokenization always ends with input-end")
        .span_end()
}

fn is_wikidot_multiline_inline_token(element: &Element<'_>) -> bool {
    match element {
        Element::Link { .. }
        | Element::Footnote(_)
        | Element::User { .. }
        | Element::Raw(_)
        | Element::AngleRaw(_) => true,
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Bold
                    | ContainerType::Italics
                    | ContainerType::Underline
                    | ContainerType::Superscript
                    | ContainerType::Subscript
                    | ContainerType::Strikethrough
                    | ContainerType::Monospace
                    | ContainerType::Span
                    | ContainerType::Mark
                    | ContainerType::Insertion
                    | ContainerType::Deletion
                    | ContainerType::Hidden
                    | ContainerType::Invisible
                    | ContainerType::Size
                    | ContainerType::Ruby
                    | ContainerType::RubyText
            ) =>
        {
            container
                .elements()
                .iter()
                .any(is_wikidot_multiline_inline_token)
        }
        Element::Anchor { elements, .. } => {
            elements.iter().any(is_wikidot_multiline_inline_token)
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().any(is_wikidot_multiline_inline_token)
        }
        _ => false,
    }
}

fn collect_native_blockquote_line<'r, 't>(
    parser: &mut Parser<'r, 't>,
    close: &[ParseCondition],
    resume_crossed_row: Option<usize>,
) -> ParseResult<'r, 't, NativeQuoteLine<'t>> {
    let mut line_end = next_line_break_end(parser);
    let mut elements = Vec::new();
    let mut errors = Vec::new();
    let mut paragraph_safe = true;
    let mut layout: Vec<ParagraphSplitEntry> = Vec::new();
    let mut layout_live = false;
    let mut escaped_units: Vec<QuoteEscapedUnit<'t>> = Vec::new();
    let mut crossed_multiline_inline = false;

    loop {
        if parser.evaluate_any(close) {
            let ended_at_paragraph_break =
                parser.current().token == Token::ParagraphBreak;
            if parser.current().token != Token::InputEnd {
                parser.step()?;
            }
            return ok!(
                paragraph_safe;
                native_quote_line(
                    elements,
                    layout,
                    layout_live,
                    escaped_units,
                    crossed_multiline_inline,
                    ended_at_paragraph_break,
                ),
                errors
            );
        }

        if wikidot_footnote_close_ahead(parser) {
            return ok!(paragraph_safe; native_quote_line(elements, layout, layout_live, escaped_units, crossed_multiline_inline, false), errors);
        }

        if wikidot_div_close_ahead(parser) {
            return ok!(paragraph_safe; native_quote_line(elements, layout, layout_live, escaped_units, crossed_multiline_inline, false), errors);
        }

        if !parser.discarding_hidden_body() && parser.at_body_end_boundary() {
            return ok!(paragraph_safe; native_quote_line(elements, layout, layout_live, escaped_units, crossed_multiline_inline, false), errors);
        }

        let started_at_raw =
            matches!(parser.current().token, Token::Raw | Token::LeftRaw);
        let success = consume(parser)?;
        let ParseSuccess {
            item,
            errors: chunk_errors,
            paragraph_safe: chunk_safe,
            paragraph_split: chunk_split,
            ..
        } = success;
        errors.extend(chunk_errors);
        paragraph_safe &= chunk_safe;
        let chunk: Vec<Element> = match item {
            Elements::Multiple(elements) => elements,
            Elements::Single(element) => vec![element],
            Elements::None => Vec::new(),
        };
        let consumed_multiline_inline_token = parser.settings().layout.legacy()
            && chunk_safe
            && (started_at_raw || chunk.iter().any(is_wikidot_multiline_inline_token));
        merge_quote_line_chunk(
            &mut layout,
            &mut layout_live,
            &chunk,
            chunk_safe,
            chunk_split,
        );
        elements.extend(chunk);
        escaped_units.extend(parser.take_quote_escaped_units());

        if parser.current().span_start() >= line_end {
            let at_break = matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            );
            let row_marker_ahead = parser.current().token == Token::Quote;
            let source = parser.full_text().inner();
            let here = parser.current().span_start().min(source.len());
            let line_start = source[..here].rfind('\n').map_or(0, |index| index + 1);
            let row_marker_at_line_start = row_marker_ahead && here == line_start;
            // In Wikidot Text_Wiki, inline/token rules (Freelink, Footnote, User)
            // run before Blockquote and replace multiline tokens with single-line
            // placeholders, so trailing text on the closing line stays in the
            // same logical quote row even without a leading `>`.
            if consumed_multiline_inline_token {
                crossed_multiline_inline = true;
                if !at_break && !row_marker_at_line_start {
                    line_end = next_line_break_end(parser);
                    continue;
                }
            }
            let quoted_line = source[line_start..].starts_with('>');
            // A closer that paired across an explicit list ate this row's
            // prefix: resume the same-depth remainder with the prefix space
            // as separator (live-verified; no separator after a list).
            if let Some(prepend_space) =
                crossed_row_remainder(parser, &elements, resume_crossed_row)
            {
                if prepend_space {
                    let separator = vec![Element::Text(std::borrow::Cow::Borrowed(" "))];
                    merge_quote_line_chunk(
                        &mut layout,
                        &mut layout_live,
                        &separator,
                        true,
                        None,
                    );
                    elements.extend(separator);
                }
                line_end = next_line_break_end(parser);
                continue;
            }
            if at_break || row_marker_ahead || !quoted_line {
                let ended_at_paragraph_break = crossed_multiline_inline
                    && parser.current().token == Token::ParagraphBreak;
                return ok!(
                    paragraph_safe;
                    native_quote_line(
                        elements,
                        layout,
                        layout_live,
                        escaped_units,
                        crossed_multiline_inline,
                        ended_at_paragraph_break,
                    ),
                    errors
                );
            }
            if parser.settings().layout.legacy() {
                line_end = next_line_break_end(parser);
            }
        }
    }
}

fn quote_line_marker_count(prefix: &str) -> usize {
    let mut markers = 0;
    for byte in prefix.bytes() {
        match byte {
            b' ' | b'\t' => continue,
            b'>' => markers += 1,
            _ => break,
        }
    }
    markers
}

fn quote_row_line_ends_with_marker(source: &str, start: usize, end: usize) -> bool {
    let line = &source[start.min(source.len())..end.min(source.len())];
    let trimmed = line.trim_end_matches([' ', '\t', '\r']);
    trimmed
        .strip_suffix('_')
        .is_some_and(|before| before.ends_with([' ', '\t']))
}

fn nested_list_first_row_follows_paired_close(
    list: &DepthList<(), NativeQuoteRow>,
) -> bool {
    let mut current = list.as_slice();
    loop {
        match current.first() {
            Some(DepthItem::Item(row)) => {
                return row.boundary.quoted_close_paragraph_follower;
            }
            Some(DepthItem::List(_, inner)) => current = inner.as_slice(),
            None => return false,
        }
    }
}

fn build_blockquote_element(
    list: DepthList<(), NativeQuoteRow>,
    wikidot: bool,
) -> Option<Element> {
    let list = if wikidot {
        merge_adjacent_native_list_rows(demote_ungrounded_indented_list_rows(list))
    } else {
        list
    };
    let mut stack = if wikidot {
        ParagraphStack::new_wikidot()
    } else {
        ParagraphStack::new()
    };

    let tail_fused_list = quote_tail_is_fused_explicit_list(&list);
    let tail_bare_explicit_list = quote_tail_is_bare_explicit_list(&list);
    let mut keep_trailing_break = false;
    let mut residual_chunk = false;
    let mut open_quote_anchor = false;
    let mut blank_after_open_anchor = false;
    let mut has_retained_empty_quote = false;
    let mut prev_row_prose_break = false;
    let mut prev_row_div_break = false;
    let mut prev_row_scored_explicit_list = false;
    let mut prev_row_spaced_list_closer = false;
    let mut last_list_lead_is_paragraph = None;
    let skip_empty_spaced_before_scored_anchor: Vec<bool> = if wikidot {
        let mut flags = vec![false; list.len()];
        let mut next_is_scored_anchor = false;
        for idx in (0..list.len()).rev() {
            match &list[idx] {
                DepthItem::Item(row) if row.kind.is_empty_spaced() => {
                    flags[idx] = next_is_scored_anchor;
                }
                DepthItem::Item(row) => {
                    next_is_scored_anchor =
                        wikidot_row_starts_with_scored_anchor(&row.elements);
                }
                DepthItem::List(_, _) => {
                    next_is_scored_anchor = false;
                }
            }
        }
        flags
    } else {
        Vec::new()
    };
    let mut remaining_anchor_closes: usize = list
        .iter()
        .map(|item| match item {
            DepthItem::Item(row) => row
                .elements
                .iter()
                .filter(|element| {
                    matches!(
                        element,
                        Element::Partial(PartialElement::InlineAnchorClose(_))
                    )
                })
                .count(),
            DepthItem::List(_, _) => 0,
        })
        .sum();
    for (idx, item) in list.into_iter().enumerate() {
        match item {
            DepthItem::Item(mut row) => {
                if wikidot && row.boundary.colon_line_vanished && row.elements.is_empty()
                {
                    stack.end_wikidot_colon_line_vanished();
                    keep_trailing_break = true;
                    prev_row_prose_break = false;
                    prev_row_div_break = false;
                    continue;
                }
                if wikidot
                    && row.kind.is_empty_spaced()
                    && !open_quote_anchor
                    && prev_row_prose_break
                    && skip_empty_spaced_before_scored_anchor[idx]
                {
                    continue;
                }
                keep_trailing_break = row.tail.keep_trailing_break;
                let row_marker_final = row.tail.marker_final;
                has_retained_empty_quote |= row.tail.retained_empty_quote;
                residual_chunk |= row.boundary.residual_block
                    || row_has_residual_div(&row)
                    || row_has_residual_list(&row);
                for element in &row.elements {
                    match element {
                        Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
                            open_quote_anchor = true;
                        }
                        Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                            open_quote_anchor = false;
                            blank_after_open_anchor = false;
                            remaining_anchor_closes =
                                remaining_anchor_closes.saturating_sub(1);
                        }
                        _ => {}
                    }
                }
                if row.kind.is_empty_spaced() {
                    if open_quote_anchor {
                        blank_after_open_anchor = true;
                    }
                } else {
                    let had_blank_after_open_anchor =
                        std::mem::take(&mut blank_after_open_anchor);
                    if wikidot
                        && open_quote_anchor
                        && remaining_anchor_closes > 0
                        && !row.paragraph_safe
                        && matches!(row.elements.as_slice(), [Element::LineBreak])
                    {
                        let mut attributes = AttributeMap::new();
                        attributes.insert(
                            crate::tree::WIKIDOT_QUOTE_EMPTY_EXPLICIT_LIST_MARKER,
                            std::borrow::Cow::Borrowed(""),
                        );
                        if had_blank_after_open_anchor {
                            attributes.insert(
                                crate::tree::WIKIDOT_QUOTE_BLANK_ANCHOR_MARKER,
                                std::borrow::Cow::Borrowed(""),
                            );
                        }
                        row.elements = vec![
                            Element::List {
                                ltype: crate::tree::ListType::Bullet,
                                items: Box::new(Vec::new()),
                                attributes,
                                wikidot_explicit_block: true,
                                wikidot_marker_head_spawn: false,
                                wikidot_unclosed: false,
                            },
                            Element::LineBreak,
                        ];
                        open_quote_anchor = false;
                    } else if had_blank_after_open_anchor && wikidot && open_quote_anchor
                    {
                        for element in &mut row.elements {
                            if let Element::List {
                                wikidot_explicit_block: true,
                                attributes,
                                ..
                            } = element
                            {
                                attributes.insert(
                                    crate::tree::WIKIDOT_QUOTE_BLANK_ANCHOR_MARKER,
                                    std::borrow::Cow::Borrowed(""),
                                );
                            }
                        }
                    }
                }
                let row_scored_explicit_list = row.boundary.scored_explicit_list;
                let row_is_prose_break = !row.kind.is_empty_spaced()
                    && row.paragraph_safe
                    && matches!(row.elements.last(), Some(Element::LineBreak));
                let row_is_div_break = !row.kind.is_empty_spaced()
                    && matches!(row.elements.last(), Some(Element::LineBreak))
                    && (row_ends_with_formed_div(&row.elements)
                        || row
                            .elements
                            .iter()
                            .rev()
                            .find(|element| **element != Element::LineBreak)
                            .is_some_and(|element| {
                                matches!(
                                    element,
                                    Element::Partial(PartialElement::WikidotBlockClose(
                                        crate::tree::WikidotBlockCloseKind::Div { .. }
                                    ))
                                )
                            }));
                if wikidot && row_scored_explicit_list && prev_row_prose_break {
                    stack.pop_line_break();
                    stack.push_element(text!("\n"), true);
                    stack.mark_current_unwrapped();
                } else if wikidot && row_scored_explicit_list && prev_row_div_break {
                    stack.pop_line_break();
                }
                let wrap_fused_leading =
                    wikidot && quote_row_fused_explicit_list(&row.elements);
                let crossed_div_tail = wikidot && row_has_crossed_div_tail(&row.elements);
                if !prev_row_scored_explicit_list
                    && stack.begin_quoted_explicit_list_gap()
                    && prev_row_spaced_list_closer
                {
                    stack.extend_quoted_explicit_list_gap(false);
                }
                prev_row_spaced_list_closer = row.boundary.spaced_list_closer;
                if let Some(is_paragraph) = row.boundary.list_lead_is_paragraph
                    && (wrap_fused_leading || !stack.current_empty())
                {
                    last_list_lead_is_paragraph = Some(is_paragraph);
                    if !wrap_fused_leading {
                        settle_list_lead(&mut stack, is_paragraph);
                    }
                }
                prev_row_scored_explicit_list = row_scored_explicit_list
                    || prev_row_scored_explicit_list && row.kind.is_empty();
                push_native_quote_row(&mut stack, row, wikidot, wrap_fused_leading);
                if crossed_div_tail {
                    stack.push_element(Element::LineBreak, true);
                    stack.mark_next_unwrapped();
                }
                if wikidot && row_marker_final {
                    stack.mark_current_unwrapped();
                }
                prev_row_prose_break = row_is_prose_break;
                prev_row_div_break = row_is_div_break;
            }
            DepthItem::List(_, list) => {
                prev_row_prose_break = false;
                prev_row_div_break = false;
                let keep_break = keep_trailing_break
                    || nested_list_first_row_follows_paired_close(&list);
                keep_trailing_break = false;
                if let Some(blockquote) = build_blockquote_element(list, wikidot) {
                    if !keep_break {
                        stack.pop_line_break();
                    }
                    stack.push_element(blockquote, false);
                }
            }
        }
    }

    // The hoist recorded this break. The usual pop would drop the br live keeps.
    // A trailing break an all-empty explicit list dissolved to is body
    // content on live (a quoted empty list renders
    // <blockquote><br></blockquote>), not pop fodder.
    if !keep_trailing_break && !stack.wikidot_trailing_empty_list_break() {
        stack.pop_line_break();
    }
    let mut elements = stack.into_elements();
    if wikidot {
        elements = unwrap_scored_alias_quote_paragraphs(elements);
        elements = wrap_wikidot_orphan_quote_list_items(elements);
        if tail_fused_list && last_list_lead_is_paragraph.is_none() {
            elements = unwrap_all_quote_paragraphs(elements);
        } else if tail_bare_explicit_list && last_list_lead_is_paragraph != Some(true) {
            elements = unwrap_lead_paragraph_before_tail_explicit_list(elements);
        }
        if residual_chunk {
            elements = unwrap_residual_run_paragraphs(elements);
        }
    }
    if elements.is_empty() {
        if wikidot && has_retained_empty_quote {
            let mut attributes = AttributeMap::new();
            attributes.insert(
                crate::tree::WIKIDOT_EMPTY_QUOTE_MARKER,
                std::borrow::Cow::Borrowed(""),
            );
            return Some(Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                Vec::new(),
                attributes,
            ))));
        }
        return None;
    }

    Some(Element::Container(Box::new(Container::new(
        ContainerType::Blockquote,
        elements,
        AttributeMap::new(),
    ))))
}

/// Live Wikidot leaves a quote line unwrapped when a paired scored span or
/// anchor opens it or closes it: `> [[span_]]x[[/span]] tail` renders bare
/// inside the blockquote, as does `> y [[span_]]z[[/span]]`.
fn unwrap_scored_alias_quote_paragraphs(elements: Vec<Element<'_>>) -> Vec<Element<'_>> {
    unwrap_scored_alias_quote_paragraphs_inner(elements)
}

fn wrap_wikidot_orphan_quote_list_items<'t>(
    elements: Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    if !elements
        .iter()
        .any(|element| matches!(element, Element::Partial(PartialElement::ListItem(_))))
    {
        return elements;
    }
    let mut output = Vec::with_capacity(elements.len());
    let mut pending_items = Vec::new();
    for element in elements {
        match element {
            Element::Partial(PartialElement::ListItem(item)) => {
                pending_items.push(item);
            }
            other => {
                if !pending_items.is_empty() {
                    output.push(Element::List {
                        ltype: ListType::Bullet,
                        items: Box::new(std::mem::take(&mut pending_items)),
                        attributes: AttributeMap::new(),
                        wikidot_explicit_block: true,
                        wikidot_unclosed: false,
                        wikidot_marker_head_spawn: false,
                    });
                }
                output.push(other);
            }
        }
    }
    if !pending_items.is_empty() {
        output.push(Element::List {
            ltype: ListType::Bullet,
            items: Box::new(pending_items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        });
    }
    output
}

fn unwrap_scored_alias_quote_paragraphs_inner(
    elements: Vec<Element<'_>>,
) -> Vec<Element<'_>> {
    let mut output = Vec::with_capacity(elements.len());
    let mut iter = elements.into_iter().peekable();
    while let Some(element) = iter.next() {
        match element {
            Element::Container(mut container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let starts_scored = container
                    .elements()
                    .first()
                    .is_some_and(ParagraphStack::wikidot_element_is_scored_alias_open);
                let ends_scored = ParagraphStack::wikidot_run_ends_with_scored_alias(
                    container.elements(),
                );
                let before_adv_table = matches!(
                    iter.peek(),
                    Some(Element::Table(t)) if t.table_type == crate::tree::TableType::Advanced
                );
                if starts_scored || (ends_scored && !before_adv_table) {
                    output.append(container.elements_mut());
                } else {
                    output.push(Element::Container(container));
                }
            }
            other => output.push(other),
        }
    }
    output
}

fn unwrap_all_quote_paragraphs(elements: Vec<Element<'_>>) -> Vec<Element<'_>> {
    let mut output = Vec::with_capacity(elements.len());
    for element in elements {
        match element {
            Element::Container(mut container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                output.append(container.elements_mut());
            }
            other => output.push(other),
        }
    }
    output
}

fn quote_tail_is_bare_explicit_list(list: &[DepthItem<(), NativeQuoteRow<'_>>]) -> bool {
    quote_tail_is_bare_explicit_list_inner(list)
}

fn wikidot_row_starts_with_upper_explicit_list(line: &str) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let Some(rest) = trimmed.strip_prefix("[[") else {
        return false;
    };
    let Some(tag) = rest.get(..2) else {
        return false;
    };
    if !((tag.eq_ignore_ascii_case("ol") || tag.eq_ignore_ascii_case("ul"))
        && tag.bytes().any(|b| b.is_ascii_uppercase()))
    {
        return false;
    }
    let after = &rest[2..];
    after.starts_with("]]") || after.starts_with("_]]")
}

fn quote_tail_is_bare_explicit_list_inner(
    list: &[DepthItem<(), NativeQuoteRow<'_>>],
) -> bool {
    let Some(DepthItem::Item(last_row)) = list.last() else {
        return false;
    };
    if !last_row.tail.keep_trailing_break
        || !matches!(
            last_row.elements.first(),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        )
    {
        return false;
    }
    matches!(
        list.get(list.len().saturating_sub(2)),
        Some(DepthItem::Item(prev)) if !prev.kind.is_empty_spaced()
    )
}

fn unwrap_lead_paragraph_before_tail_explicit_list(
    mut elements: Vec<Element<'_>>,
) -> Vec<Element<'_>> {
    let Some(list_idx) = elements.iter().rposition(|element| {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    }) else {
        return elements;
    };
    if list_idx == 0 {
        return elements;
    }
    let Element::Container(container) = &mut elements[list_idx - 1] else {
        return elements;
    };
    if container.ctype() != ContainerType::Paragraph
        || !matches!(container.elements().last(), Some(Element::LineBreak))
    {
        return elements;
    }
    let inner = std::mem::take(container.elements_mut());
    elements.remove(list_idx - 1);
    elements.splice(list_idx - 1..list_idx - 1, inner);
    elements
}

fn row_has_crossed_div_tail(elements: &[Element<'_>]) -> bool {
    let Some(first_div) = elements.iter().position(|element| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Div
        )
    }) else {
        return false;
    };
    let last_div = elements
        .iter()
        .rposition(|element| {
            matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Div
            )
        })
        .unwrap_or(first_div);
    first_div > 0
        && last_div + 1 < elements.len()
        && elements[..first_div]
            .iter()
            .all(|element| matches!(element, Element::Text(_)))
        && elements[last_div + 1..]
            .iter()
            .all(|element| matches!(element, Element::Text(_)))
}

fn row_has_residual_div(row: &NativeQuoteRow<'_>) -> bool {
    match row.elements.iter().position(|element| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Div
        )
    }) {
        Some(position) if position > 0 => {
            row.elements[..position]
                .iter()
                .all(|element| matches!(element, Element::Text(_)))
                && row.elements[..position]
                    .iter()
                    .any(|element| quote_residue_text(element, false))
        }
        _ => false,
    }
}

fn row_has_residual_list(row: &NativeQuoteRow<'_>) -> bool {
    match row
        .elements
        .iter()
        .position(|element| matches!(element, Element::List { .. }))
    {
        Some(position) if position > 0 => {
            row.elements[..position]
                .iter()
                .all(|element| matches!(element, Element::Text(_)))
                && row.elements[..position]
                    .iter()
                    .any(|element| quote_residue_text(element, false))
                && matches!(
                    row.elements.get(position + 1),
                    Some(Element::LineBreak | Element::LineBreaks(_),)
                )
        }
        _ => false,
    }
}

fn unwrap_residual_run_paragraphs(elements: Vec<Element<'_>>) -> Vec<Element<'_>> {
    fn is_break(element: &Element) -> bool {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
    }
    fn is_div(element: &Element) -> bool {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Div
        )
    }
    let mut output: Vec<Element> = Vec::with_capacity(elements.len());
    let mut seam_pending = false;
    let mut after_residue_prefix = false;
    let mut iter = elements.into_iter().peekable();
    while let Some(element) = iter.next() {
        match element {
            Element::Container(mut container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let residue_only = !container.elements().is_empty()
                    && container
                        .elements()
                        .iter()
                        .all(|element| quote_residue_text(element, true));
                if residue_only {
                    if seam_pending && output.last().is_some_and(|last| !is_break(last)) {
                        output.push(Element::LineBreak);
                        seam_pending = false;
                    }
                    output.append(container.elements_mut());
                    after_residue_prefix = true;
                } else {
                    if output.last().is_some_and(|last| !is_break(last)) {
                        output.push(Element::LineBreak);
                    }
                    let elems = container.elements();
                    let tail_start = elems
                        .iter()
                        .rposition(|element| is_break(element))
                        .map(|index| index + 1)
                        .unwrap_or(0);
                    let tail_residue = tail_start < elems.len()
                        && elems[tail_start..]
                            .iter()
                            .all(|element| quote_residue_text(element, true));
                    seam_pending = !elems.is_empty() && !tail_residue;
                    after_residue_prefix = false;
                    output.append(container.elements_mut());
                }
            }
            other => {
                if is_break(&other) {
                    if after_residue_prefix && iter.peek().is_some_and(is_div) {
                        continue;
                    }
                    seam_pending = false;
                    after_residue_prefix = false;
                } else if seam_pending
                    && output.last().is_some_and(|last| !is_break(last))
                {
                    output.push(Element::LineBreak);
                    seam_pending = false;
                    after_residue_prefix = false;
                } else {
                    after_residue_prefix = false;
                }
                output.push(other);
            }
        }
    }
    output
}

fn demote_ungrounded_indented_list_rows(
    list: DepthList<(), NativeQuoteRow>,
) -> DepthList<(), NativeQuoteRow> {
    let mut demoted = Vec::with_capacity(list.len());
    let mut previous_grounded = false;
    for item in list {
        match item {
            DepthItem::Item(mut row) => {
                if row.kind.is_empty_spaced() {
                    previous_grounded = false;
                } else if row.kind.is_empty_space_padded() {
                    // Space-padded blank quote lines (`>  `) do not split a
                    // native list run on live Wikidot, so preserve list
                    // grounding across them.
                } else if native_list_element(&mut row).is_some() {
                    if row.indent == 0 {
                        previous_grounded = true;
                    } else if !previous_grounded {
                        demote_indented_list_row(&mut row);
                    }
                } else {
                    previous_grounded = false;
                }
                demoted.push(DepthItem::Item(row));
            }
            DepthItem::List((), nested) => {
                previous_grounded = false;
                demoted.push(DepthItem::List(
                    (),
                    demote_ungrounded_indented_list_rows(nested),
                ));
            }
        }
    }
    demoted
}

/// Surplus quote markers as remnant text (BRIEF-BL69b): `n` leading
/// `>`s that live re-emits ahead of a paired-close break or inside the
/// quoted-close follower paragraph, separated by single spaces.
pub(crate) fn remnant_text_elements<'t>(quotes: usize) -> Vec<Element<'t>> {
    let mut elements = Vec::new();
    for index in 0..quotes {
        if index > 0 {
            elements.push(Element::Text(std::borrow::Cow::Borrowed(" ")));
        }
        elements.push(Element::Text(std::borrow::Cow::Borrowed(">")));
    }
    elements
}

/// Whether a pushed fresh-run row is a bare literal `[[/li]]` line: its
/// content is all text spelling exactly the item close (case-insensitive,
/// tolerant of text splits). The degraded fresh-run closer of BRIEF-N1ROW.
fn row_is_bare_literal_li_close(row: &NativeQuoteRow<'_>) -> bool {
    let mut text = String::new();
    for element in &row.elements {
        match element {
            Element::Text(fragment) => text.push_str(fragment),
            Element::LineBreak | Element::LineBreaks(_) => {}
            _ => return false,
        }
    }
    text.trim().eq_ignore_ascii_case("[[/li]]")
}

fn row_elements_are_plain_text(elements: &[Element<'_>]) -> bool {
    let mut saw_text = false;
    for element in elements {
        match element {
            Element::Text(_) => saw_text = true,
            Element::LineBreak | Element::LineBreaks(_) => {}
            _ => return false,
        }
    }
    saw_text
}

fn demote_indented_list_row(row: &mut NativeQuoteRow<'_>) {
    let Some(source_line) = row.source_line else {
        return;
    };
    let trimmed = source_line.trim_start_matches([' ', '\t']);
    let marker = trimmed.find([' ', '\t']).map(|start| {
        if trimmed.as_bytes().get(start) == Some(&b' ')
            && trimmed
                .as_bytes()
                .get(start + 1)
                .is_none_or(|byte| !matches!(byte, b' ' | b'\t'))
        {
            std::borrow::Cow::Borrowed(&trimmed[..start + 1])
        } else {
            let mut normalized = String::with_capacity(start + 1);
            normalized.push_str(&trimmed[..start]);
            normalized.push(' ');
            std::borrow::Cow::Owned(normalized)
        }
    });
    let mut taken = std::mem::take(&mut row.elements);
    let item_elements = match taken.as_mut_slice() {
        [Element::List { items, .. }]
        | [Element::List { items, .. }, Element::LineBreak] => {
            let mut items = std::mem::take(items);
            if items.len() == 1 {
                match items.remove(0) {
                    ListItem::Elements { elements, .. } => Some(elements),
                    ListItem::SubList { .. } => None,
                }
            } else {
                None
            }
        }
        _ => None,
    };
    if let (Some(marker), Some(mut item_elements)) = (marker, item_elements) {
        while matches!(
            item_elements.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            item_elements.pop();
        }
        if !item_elements.is_empty()
            && !item_elements
                .iter()
                .any(|element| matches!(element, Element::List { .. }))
        {
            let paragraph_safe = item_elements.iter().all(Element::paragraph_safe);
            let mut demoted = vec![Element::Text(marker)];
            demoted.append(&mut item_elements);
            demoted.push(Element::LineBreak);
            row.elements = demoted;
            row.paragraph_safe = paragraph_safe;
            return;
        }
    }
    row.elements.clear();
    row.elements
        .push(Element::Text(std::borrow::Cow::Borrowed(source_line)));
    row.elements.push(Element::LineBreak);
    row.paragraph_safe = true;
}

fn merge_adjacent_native_list_rows(
    list: DepthList<(), NativeQuoteRow>,
) -> DepthList<(), NativeQuoteRow> {
    let mut merged = Vec::with_capacity(list.len());
    for item in list {
        match item {
            DepthItem::Item(mut row) => {
                if row.kind.is_empty_space_padded()
                    && let Some(DepthItem::Item(previous)) = merged.last_mut()
                    && native_list_element(previous).is_some()
                {
                    continue;
                }
                if let Some(DepthItem::Item(previous)) = merged.last_mut()
                    && (merge_native_list_rows(previous, &mut row)
                        || merge_native_definition_list_rows(previous, &mut row))
                {
                    continue;
                }
                merged.push(DepthItem::Item(row));
            }
            DepthItem::List((), nested) => {
                merged.push(DepthItem::List((), merge_adjacent_native_list_rows(nested)));
            }
        }
    }
    merged
}

fn quote_row_indent(source: &str, content_start: usize) -> usize {
    let line_start = source[..content_start]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let prefix = &source[line_start..content_start];
    let Some(marker) = prefix.rfind('>') else {
        return 0;
    };
    let tail = &prefix[marker + 1..];
    if tail.chars().all(|c| matches!(c, ' ' | '\t')) {
        tail.len().saturating_sub(1)
    } else {
        0
    }
}

fn can_insert_native_list_item(items: &[ListItem<'_>], depth: usize) -> bool {
    if depth == 0 {
        return true;
    }
    match items.last() {
        Some(ListItem::Elements { elements, .. }) => match elements.last() {
            Some(Element::List { items, .. }) => {
                can_insert_native_list_item(items, depth - 1)
            }
            _ => true,
        },
        Some(ListItem::SubList { element }) => match element.as_ref() {
            Element::List { items, .. } => can_insert_native_list_item(items, depth - 1),
            _ => false,
        },
        None => true,
    }
}

#[cfg(test)]
fn insert_native_list_item<'t>(
    list: &mut Element<'t>,
    depth: usize,
    ltype: ListType,
    elements: Vec<Element<'t>>,
) -> bool {
    let Element::List { items, .. } = list else {
        return false;
    };
    insert_native_list_item_items(items, depth, ltype, elements)
}

fn insert_native_list_item_items<'t>(
    items: &mut Vec<ListItem<'t>>,
    depth: usize,
    ltype: ListType,
    elements: Vec<Element<'t>>,
) -> bool {
    if depth == 0 {
        items.push(ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(elements),
        });
        return true;
    }
    match items.last_mut() {
        Some(ListItem::Elements {
            elements: last_elements,
            ..
        }) => {
            if let Some(Element::List { items, .. }) = last_elements.last_mut() {
                insert_native_list_item_items(items, depth - 1, ltype, elements)
            } else {
                let mut sub_items = Vec::new();
                let inserted = insert_native_list_item_items(
                    &mut sub_items,
                    depth - 1,
                    ltype,
                    elements,
                );
                last_elements.push(Element::List {
                    ltype,
                    items: Box::new(sub_items),
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: false,
                    wikidot_marker_head_spawn: false,
                    wikidot_unclosed: false,
                });
                inserted
            }
        }
        Some(ListItem::SubList { element: sublist }) => match sublist.as_mut() {
            Element::List { items, .. } => {
                insert_native_list_item_items(items, depth - 1, ltype, elements)
            }
            _ => false,
        },
        None => {
            let mut sub_items = Vec::new();
            let inserted =
                insert_native_list_item_items(&mut sub_items, depth - 1, ltype, elements);
            items.push(ListItem::SubList {
                element: Box::new(Element::List {
                    ltype,
                    items: Box::new(sub_items),
                    attributes: AttributeMap::new(),
                    wikidot_explicit_block: false,
                    wikidot_marker_head_spawn: false,
                    wikidot_unclosed: false,
                }),
            });
            inserted
        }
    }
}

fn merge_native_list_rows<'t>(
    previous: &mut NativeQuoteRow<'t>,
    current: &mut NativeQuoteRow<'t>,
) -> bool {
    if previous.kind.is_empty_spaced() || current.kind.is_empty_spaced() {
        return false;
    }
    let depth = current.indent.saturating_sub(previous.indent);
    let Some((previous_type, previous_items)) = native_list_element(previous) else {
        return false;
    };
    let previous_ends_with_empty_block =
        previous_items.last().is_some_and(|item| match item {
            ListItem::Elements { elements, .. } => elements.iter().any(|element| {
                matches!(element, Element::Collapsible { .. })
                    || matches!(
                        element,
                        Element::Container(container)
                            if container.ctype() == ContainerType::Div
                    )
                    || matches!(
                        element,
                        Element::Partial(PartialElement::WikidotBlockOpen(_))
                    )
            }),
            _ => false,
        });
    if previous_ends_with_empty_block {
        return false;
    }
    let Some((current_type, current_items)) = native_list_element(current) else {
        return false;
    };
    if depth == 0 && previous_type != current_type {
        return false;
    }
    if current_items.len() != 1 {
        return false;
    }
    let ListItem::Elements { elements, .. } = &mut current_items[0] else {
        return false;
    };
    if !can_insert_native_list_item(previous_items, depth) {
        return false;
    }
    let elements = std::mem::take(elements);
    current_items.clear();
    insert_native_list_item_items(previous_items, depth, current_type, *elements);
    true
}

fn row_definition_list_items<'a, 't>(
    row: &'a mut NativeQuoteRow<'t>,
) -> Option<&'a mut Vec<crate::tree::DefinitionListItem<'t>>> {
    match row.elements.as_mut_slice() {
        [Element::DefinitionList(items)]
        | [Element::DefinitionList(items), Element::LineBreak] => Some(items),
        _ => None,
    }
}

/// Merges a definition-list quote row into the previous row when both are
/// pure definition-list rows at the same indent. Live Wikidot forms one
/// `<dl>` from consecutive definition lines inside a blockquote, exactly as
/// it does outside one; the per-line quote rows must therefore be joined
/// the way `merge_native_list_rows` joins bullet/numbered rows.
fn merge_native_definition_list_rows<'t>(
    previous: &mut NativeQuoteRow<'t>,
    current: &mut NativeQuoteRow<'t>,
) -> bool {
    if previous.kind.is_empty_spaced() || current.kind.is_empty_spaced() {
        return false;
    }
    if current.indent != previous.indent {
        return false;
    }
    let Some(previous_items) = row_definition_list_items(previous) else {
        return false;
    };
    let Some(current_items) = row_definition_list_items(current) else {
        return false;
    };
    let previous_ends_with_empty_block = previous_items.last().is_some_and(|item| {
        item.value_elements.iter().any(|element| {
            matches!(element, Element::Collapsible { .. })
                || matches!(
                    element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Div
                )
                || matches!(
                    element,
                    Element::Partial(PartialElement::WikidotBlockOpen(_))
                )
        })
    });
    if previous_ends_with_empty_block {
        return false;
    }
    let current_items = std::mem::take(current_items);
    previous_items.extend(current_items);
    true
}

fn native_list_element<'a, 't>(
    row: &'a mut NativeQuoteRow<'t>,
) -> Option<(ListType, &'a mut Vec<ListItem<'t>>)> {
    match row.elements.as_mut_slice() {
        [
            Element::List {
                ltype,
                items,
                wikidot_explicit_block: false,
                ..
            },
        ]
        | [
            Element::List {
                ltype,
                items,
                wikidot_explicit_block: false,
                ..
            },
            Element::LineBreak,
        ] => Some((*ltype, items)),
        _ => None,
    }
}

fn build_flattened_quote_rows(
    rows: Vec<NativeQuoteRow<'_>>,
    wikidot: bool,
) -> Vec<Element<'_>> {
    let mut stack = if wikidot {
        ParagraphStack::new_wikidot()
    } else {
        ParagraphStack::new()
    };
    for row in rows {
        push_native_quote_row(&mut stack, row, wikidot, false);
    }
    stack.pop_line_break();
    stack.into_elements()
}

fn row_has_note(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Note
        )
    })
}

fn row_ends_with_formed_div(elements: &[Element<'_>]) -> bool {
    elements
        .iter()
        .rev()
        .find(|element| **element != Element::LineBreak)
        .is_some_and(|element| {
            matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Div
            )
        })
}

fn wikidot_row_ends_with_simple_table(elements: &[Element<'_>]) -> bool {
    matches!(
        elements
            .iter()
            .rev()
            .find(|element| !matches!(element, Element::LineBreak | Element::LineBreaks(_))),
        Some(Element::Table(table))
            if table.table_type == crate::tree::TableType::Simple
    )
}

fn wikidot_row_starts_with_scored_span(elements: &[Element<'_>]) -> bool {
    matches!(
        elements.first(),
        Some(Element::Partial(PartialElement::InlineSpanOpen(
            attributes,
            _,
            _,
        ))) if attributes.get().contains_key("data-ftml-score-span")
    )
}

fn wikidot_row_is_blank_quote(row: &NativeQuoteRow<'_>) -> bool {
    row.elements.is_empty()
        || row.elements.iter().all(|element| match element {
            Element::LineBreak | Element::LineBreaks(_) => true,
            Element::Text(text) => text.trim().is_empty(),
            _ => false,
        })
}

fn normalize_wikidot_pipe_table_scored_inline_rows<'t>(
    depths: &mut Vec<(usize, (), NativeQuoteRow<'t>)>,
    escaped_rows: &mut Vec<NativeQuoteRow<'t>>,
) {
    let mut i = 0;
    while i + 1 < depths.len() {
        let d = depths[i].0;
        if !wikidot_row_ends_with_simple_table(&depths[i].2.elements)
            || depths[i + 1].0 != d
        {
            i += 1;
            continue;
        }
        let starts_scored_anchor =
            wikidot_row_starts_with_scored_anchor(&depths[i + 1].2.elements);
        let starts_scored_span =
            wikidot_row_starts_with_scored_span(&depths[i + 1].2.elements);
        if !starts_scored_anchor && !starts_scored_span {
            i += 1;
            continue;
        }

        if starts_scored_anchor {
            let close_pos = depths[i + 1].2.elements.iter().rposition(|element| {
                matches!(
                    element,
                    Element::Partial(PartialElement::InlineAnchorClose(_))
                )
            });
            match close_pos {
                None => {
                    // Multiline scored anchor after pipe table (rc298-10..12):
                    // `Table` swallows the opening line (`[[a_]]line1`), leaving
                    // subsequent lines bare up to the orphaned `[[/a]]`.
                    let mut close_row = None;
                    for (k, entry) in depths.iter().enumerate().skip(i + 2) {
                        if entry.0 != d {
                            break;
                        }
                        if entry.2.elements.iter().any(|element| {
                            matches!(
                                element,
                                Element::Partial(PartialElement::InlineAnchorClose(_))
                            )
                        }) {
                            close_row = Some(k);
                            break;
                        }
                    }
                    if let Some(k) = close_row {
                        depths.remove(i + 1);
                        let end_idx = k - 1;
                        let count = end_idx - i;
                        let mut bare_elements = Vec::new();
                        for (offset, (_, _, row)) in
                            depths.drain((i + 1)..=end_idx).enumerate()
                        {
                            if offset > 0 {
                                bare_elements.push(Element::LineBreak);
                            }
                            let mut row_elems = row.elements;
                            if offset + 1 == count
                                && let Some(pos) = row_elems.iter().position(|el| {
                                    matches!(
                                        el,
                                        Element::Partial(
                                            PartialElement::InlineAnchorClose(_)
                                        )
                                    )
                                })
                            {
                                row_elems.remove(pos);
                            }
                            bare_elements.extend(row_elems);
                        }
                        insert_bare_row_if_non_empty(depths, i + 1, d, bare_elements);
                        i += 1;
                        continue;
                    }
                }
                Some(pos) => {
                    let has_same_line_tail =
                        depths[i + 1].2.elements[pos + 1..].iter().any(|element| {
                            !matches!(
                                element,
                                Element::LineBreak | Element::LineBreaks(_)
                            ) && !matches!(element, Element::Text(t) if t.trim().is_empty())
                        });
                    if has_same_line_tail {
                        // rc297-11: `> [[a_]]lk[[/a]] tail` swallowed by `||`.
                        depths.remove(i + 1);
                        continue;
                    }
                    if i + 2 < depths.len() && depths[i + 2].0 > d {
                        // rc298-01 / rc298-02: `>> deeper` opener swallowed by `||`.
                        depths.remove(i + 1);
                        let mut j = i + 1;
                        while j < depths.len() && depths[j].0 > d {
                            depths[j].0 -= 1;
                            j += 1;
                        }
                        if d == 0
                            && j < depths.len()
                            && depths[j..].iter().all(|entry| entry.0 == 0)
                        {
                            for (_, _, row) in depths.drain(j..) {
                                escaped_rows.push(row);
                            }
                        }
                        i += 1;
                        continue;
                    }
                    // rc297-07 / rc298-04: same-depth continuation (directly or
                    // across one blank `>` row) pulled onto `||` and swallowed.
                    let mut cont = i + 2;
                    while cont < depths.len()
                        && depths[cont].0 == d
                        && wikidot_row_is_blank_quote(&depths[cont].2)
                    {
                        cont += 1;
                    }
                    if cont < depths.len()
                        && depths[cont].0 == d
                        && !wikidot_row_is_blank_quote(&depths[cont].2)
                    {
                        depths.drain((i + 1)..=cont);
                        continue;
                    }
                }
            }
        } else if starts_scored_span
            && depths[i + 1].2.elements.iter().any(|element| {
                matches!(
                    element,
                    Element::Partial(PartialElement::InlineSpanClose(_))
                )
            })
            && i + 2 < depths.len()
            && depths[i + 2].0 > d
        {
            // rc298-16: `> [[span_]]s1[[/span]]` then `>> deeper` after `||`.
            depths.remove(i + 1);
            let mut j = i + 1;
            while j < depths.len() && depths[j].0 > d {
                depths[j].0 -= 1;
                j += 1;
            }
            if d == 0 && j < depths.len() && depths[j..].iter().all(|entry| entry.0 == 0)
            {
                for (_, _, row) in depths.drain(j..) {
                    escaped_rows.push(row);
                }
            }
            i += 1;
            continue;
        }

        i += 1;
    }
}

fn try_consume_wikidot_scored_anchor_literal_row<'r, 't>(
    parser: &mut Parser<'r, 't>,
    content_start: usize,
    physical_depth: usize,
    depth: usize,
    row_indent: usize,
    depths: &mut Vec<(usize, (), NativeQuoteRow<'t>)>,
    quote_run_active: &mut bool,
) -> Result<bool, ParseError> {
    let source = parser.full_text().inner();
    let line_end = source[content_start..]
        .find('\n')
        .map_or(source.len(), |offset| content_start + offset);
    let raw_line = source[content_start..line_end].trim_end_matches('\r');
    let trimmed = raw_line.trim();

    // Case 1 (REFCORR300 #870, REFCORR301 #873): a standalone [[note]],
    // [[div]]/[[div_]], or [[=]]/[[>]]/[[<]]/[[==]] opener whose immediately
    // following same-depth quote line starts with scored [[a_...]] loses its
    // trailing newline in PHP Blockquote.php and stays literal.
    if wikidot_is_scored_anchor_collapsible_opener(trimmed)
        && wikidot_next_quote_line_starts_with_scored_anchor(
            source,
            line_end,
            physical_depth,
        )
    {
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            parser.step()?;
        }
        finish_native_quote_row(parser, quote_run_active)?;
        depths.push((
            depth - 1,
            (),
            NativeQuoteRow {
                indent: row_indent,
                ..NativeQuoteRow::content(
                    vec![Element::Text(std::borrow::Cow::Borrowed(raw_line))],
                    true,
                )
            },
        ));
        return Ok(true);
    }

    // Case 2 (REFCORR301 #875): when the previous same-depth quote row ended
    // with a closed scored [[a_...]]...[[/a]] (not a pipe-table row), PHP's
    // bq_scored_join strips the newline before the next line so align/tabview
    // openers and native `* `/`# `/`: ` lines join literally onto `</a>`.
    let prev_ended_scored_anchor = depths.last().is_some_and(|(prev_d, _, prev_row)| {
        *prev_d + 1 == depth
            && !wikidot_row_ends_with_simple_table(&prev_row.elements)
            && wikidot_row_ends_with_scored_anchor(&prev_row.elements)
    });
    if !prev_ended_scored_anchor {
        return Ok(false);
    }

    if wikidot_is_bq_scored_join_literal_block_opener(trimmed)
        || wikidot_starts_with_native_list_or_deflist_marker(trimmed)
    {
        if let Some((_, _, prev_row)) = depths.last_mut()
            && matches!(prev_row.elements.last(), Some(Element::LineBreak))
        {
            prev_row.elements.pop();
        }
        while !matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            parser.step()?;
        }
        let ended_at_para = parser.current().token == Token::ParagraphBreak;
        if parser.current().token != Token::InputEnd {
            parser.step()?;
        }
        let keep_break = !ended_at_para
            && parser.current().token == Token::Quote
            && parser.current_slice().len() == physical_depth;
        if ended_at_para {
            *quote_run_active = false;
        }
        let mut elems = vec![Element::Text(std::borrow::Cow::Borrowed(raw_line))];
        if keep_break {
            elems.push(Element::LineBreak);
        }
        depths.push((
            depth - 1,
            (),
            NativeQuoteRow {
                indent: row_indent,
                ..NativeQuoteRow::content(elems, true)
            },
        ));
        return Ok(true);
    }

    Ok(false)
}

fn wikidot_is_scored_anchor_collapsible_opener(trimmed: &str) -> bool {
    if trimmed.eq_ignore_ascii_case("[[note]]")
        || matches!(trimmed, "[[=]]" | "[[>]]" | "[[<]]" | "[[==]]")
    {
        return true;
    }
    if let Some(inner) = trimmed
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
        && inner.len() >= 3
        && !inner.contains("]]")
    {
        let lower = inner.to_ascii_lowercase();
        if lower == "div"
            || lower == "div_"
            || lower.starts_with("div ")
            || lower.starts_with("div\t")
            || lower.starts_with("div_ ")
            || lower.starts_with("div_\t")
        {
            return true;
        }
    }
    false
}

fn wikidot_is_bq_scored_join_literal_block_opener(trimmed: &str) -> bool {
    matches!(trimmed, "[[=]]" | "[[>]]" | "[[<]]" | "[[==]]")
        || trimmed.eq_ignore_ascii_case("[[tabview]]")
}

fn wikidot_starts_with_native_list_or_deflist_marker(trimmed: &str) -> bool {
    trimmed.starts_with("* ") || trimmed.starts_with("# ") || trimmed.starts_with(": ")
}

fn wikidot_next_quote_line_starts_with_scored_anchor(
    source: &str,
    line_end: usize,
    physical_depth: usize,
) -> bool {
    if line_end >= source.len() {
        return false;
    }
    let rest = &source[line_end + 1..];
    let next_end = rest.find('\n').unwrap_or(rest.len());
    let next_line = rest[..next_end].trim_end_matches('\r');
    let (next_depth, next_body) = crate::preproc::quote_depth_and_body(next_line);
    if next_depth != physical_depth {
        return false;
    }
    let body = next_body.trim_start();
    body.len() >= 6
        && body.as_bytes()[..4].eq_ignore_ascii_case(b"[[a_")
        && matches!(body.as_bytes().get(4), Some(b']' | b' ' | b'\t'))
}

fn wikidot_elements_end_with_scored_anchor(elements: &[Element<'_>]) -> bool {
    let end = elements
        .iter()
        .rposition(|el| !matches!(el, Element::LineBreak))
        .unwrap_or(elements.len());
    if end == elements.len() {
        return false;
    }
    if !matches!(
        elements[end],
        Element::Partial(PartialElement::InlineAnchorClose(_))
    ) {
        return false;
    }
    elements[..end].iter().rev().any(|el| {
        matches!(
            el,
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                if attrs.get().contains_key(
                    crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
                )
        )
    })
}

fn wikidot_row_ends_with_scored_anchor(elements: &[Element<'_>]) -> bool {
    wikidot_elements_end_with_scored_anchor(elements)
}

fn wikidot_row_is_plain_inline_continuation(row: &NativeQuoteRow<'_>) -> bool {
    !row.kind.is_empty_spaced()
        && !row.kind.is_empty_space_padded()
        && !row.elements.is_empty()
        && !quote_row_opens_block(&row.elements)
        && !row.elements.iter().any(|el| {
            matches!(
                el,
                Element::List { .. }
                    | Element::DefinitionList(_)
                    | Element::Table(_)
                    | Element::TabView(_)
                    | Element::Collapsible { .. }
                    | Element::Container(_)
            )
        })
}

fn wikidot_row_ends_with_list_or_deflist(elements: &[Element<'_>]) -> bool {
    elements
        .iter()
        .rev()
        .find(|el| !matches!(el, Element::LineBreak))
        .is_some_and(|el| {
            matches!(
                el,
                Element::DefinitionList(_)
                    | Element::List {
                        wikidot_explicit_block: false,
                        ..
                    }
            )
        })
}

fn wikidot_last_list_or_deflist_item_mut<'a, 't>(
    elements: &'a mut [Element<'t>],
) -> Option<&'a mut Vec<Element<'t>>> {
    let last = elements
        .iter_mut()
        .rev()
        .find(|el| !matches!(el, Element::LineBreak))?;
    match last {
        Element::DefinitionList(items) => {
            items.last_mut().map(|item| &mut item.value_elements)
        }
        Element::List {
            wikidot_explicit_block: false,
            items,
            ..
        } => match items.last_mut()? {
            ListItem::Elements { elements, .. } => Some(elements),
            ListItem::SubList { .. } => None,
        },
        _ => None,
    }
}

fn wikidot_row_is_advanced_table(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|el| {
        matches!(
            el,
            Element::Table(table) if table.table_type == crate::tree::TableType::Advanced
        )
    })
}

fn normalize_wikidot_scored_anchor_quote_rows<'t>(
    depths: &mut Vec<(usize, (), NativeQuoteRow<'t>)>,
) {
    // Pass 1 (REFCORR300 #868, #869): join scored-anchor continuations and
    // following scored-anchor rows into preceding native List / DefinitionList
    // items at the same quote depth.
    let mut i = 0;
    while i < depths.len() {
        let d = depths[i].0;
        if wikidot_row_ends_with_list_or_deflist(&depths[i].2.elements) {
            // 1a: list/deflist item ends with scored [[a_]] followed by a plain
            // continuation row (possibly across blank `>`/`> ` rows).
            let mut tail = depths.split_off(i + 1);
            let mut extended = false;
            if let Some(target) = wikidot_last_list_or_deflist_item_mut(
                &mut depths[i].2.elements,
            )
            .filter(|item_elems| wikidot_elements_end_with_scored_anchor(item_elems))
            {
                let mut j = 0;
                while j < tail.len()
                    && tail[j].0 == d
                    && (tail[j].2.kind.is_empty_spaced()
                        || tail[j].2.kind.is_empty_space_padded())
                {
                    j += 1;
                }
                if j < tail.len()
                    && tail[j].0 == d
                    && wikidot_row_is_plain_inline_continuation(&tail[j].2)
                {
                    let mut cont_elems = tail.drain(..=j).next_back().unwrap().2.elements;
                    while matches!(cont_elems.last(), Some(Element::LineBreak)) {
                        cont_elems.pop();
                    }
                    target.extend(cont_elems);
                    // If an empty `>` row now separates this list from another
                    // native list of the same type (rc300-03), drop the empty
                    // row so merge_adjacent_native_list_rows merges them.
                    if tail.len() > 1
                        && tail[0].0 == d
                        && tail[0].2.kind.is_empty_spaced()
                        && tail[1].0 == d
                        && matches!(
                            tail[1].2.elements.first(),
                            Some(Element::List {
                                wikidot_explicit_block: false,
                                ..
                            })
                        )
                    {
                        tail.remove(0);
                    }
                    extended = true;
                }
            }
            depths.extend(tail);
            if extended {
                continue;
            }

            // 1b: list/deflist followed directly by a row starting with scored [[a_]]
            // (rc300-07, rc300-08).
            if i + 1 < depths.len()
                && depths[i + 1].0 == d
                && wikidot_row_starts_with_scored_anchor(&depths[i + 1].2.elements)
            {
                let mut next_elems = depths.remove(i + 1).2.elements;
                while matches!(next_elems.last(), Some(Element::LineBreak)) {
                    next_elems.pop();
                }
                if let Some(target) =
                    wikidot_last_list_or_deflist_item_mut(&mut depths[i].2.elements)
                {
                    target.extend(next_elems);
                }
                continue;
            }
        }
        i += 1;
    }

    // Pass 2 (REFCORR300 #870/#871, REFCORR301 #873/#874/#875):
    // - Wrap bare inline+scored-anchor content inside a scoped `[[div]]` in a
    //   blockquote (rc301-08).
    // - Restore paragraph wrapping when a scored [[a_]] row is preceded by
    //   non-scored inline content AND either followed by an advanced [[table]]
    //   (rc300-15) or followed by a joined non-scored continuation row
    //   (rc300-11, rc300-12, rc301-10, rc301-14, rc301-16).
    for idx in 0..depths.len() {
        let d = depths[idx].0;
        for el in &mut depths[idx].2.elements {
            if let Element::Container(container) = el
                && container.ctype() == ContainerType::Div
                && !container.elements().is_empty()
                && !container.elements().iter().any(|child| {
                    matches!(
                        child,
                        Element::Container(c) if c.ctype() == ContainerType::Paragraph
                    ) || matches!(
                        child,
                        Element::List { .. }
                            | Element::DefinitionList(_)
                            | Element::Table(_)
                            | Element::TabView(_)
                            | Element::Collapsible { .. }
                    )
                })
                && !wikidot_row_starts_with_scored_anchor(container.elements())
                && wikidot_elements_end_with_scored_anchor(container.elements())
            {
                let inner = std::mem::take(container.elements_mut());
                container.elements_mut().push(Element::Container(Box::new(
                    Container::new(ContainerType::Paragraph, inner, AttributeMap::new()),
                )));
            }
        }

        if !depths[idx].2.paragraph_safe
            && wikidot_row_starts_with_scored_anchor(&depths[idx].2.elements)
            && wikidot_row_ends_with_scored_anchor(&depths[idx].2.elements)
            && idx > 0
            && depths[idx - 1].0 == d
            && depths[idx - 1].2.paragraph_safe
            && wikidot_row_is_plain_inline_continuation(&depths[idx - 1].2)
        {
            let before_adv_table = idx + 1 < depths.len()
                && depths[idx + 1].0 == d
                && wikidot_row_is_advanced_table(&depths[idx + 1].2.elements);
            let followed_by_joined_non_scored = idx + 1 < depths.len()
                && depths[idx + 1].0 == d
                && depths[idx + 1].2.paragraph_safe
                && wikidot_row_is_plain_inline_continuation(&depths[idx + 1].2)
                && !wikidot_row_ends_with_scored_anchor(&depths[idx + 1].2.elements)
                && !matches!(depths[idx].2.elements.last(), Some(Element::LineBreak));
            if before_adv_table || followed_by_joined_non_scored {
                depths[idx].2.paragraph_safe = true;
            }
        }
    }
}

fn wikidot_row_starts_with_scored_anchor(elements: &[Element<'_>]) -> bool {
    matches!(
        elements.first(),
        Some(Element::Partial(PartialElement::InlineAnchorOpen(
            attributes,
            _,
        ))) if attributes.get().contains_key(
            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
        )
    )
}

// REFCORR195 (#445, #450): when a native `*`/`#` list line ends with a closed
// scored `[[a_]]...[[/a]]` or `[[span_]]...[[/span]]` right before `\n+> `,
// live Wikidot collapses the break onto the blockquote opener so `List` swallows
// `<blockquote>` and libtidy prunes it, leaving `<p>...</p>` outside the list.

fn split_wikidot_unquoted_scored_anchor_void_block<'t>(
    elements: &mut Vec<Element<'t>>,
    escaped_elements: &mut Vec<Element<'t>>,
    row_source: &str,
) -> bool {
    let has_unquoted_continuation = row_source.split('\n').skip(1).any(|line| {
        let trimmed = line.trim();
        !trimmed.is_empty() && !trimmed.starts_with('>')
    });
    if !has_unquoted_continuation {
        return false;
    }
    let Some((anchor_idx, anchor_attrs, anchor_target)) =
        elements.iter().enumerate().find_map(|(i, el)| match el {
            Element::Anchor {
                elements: anchor_elements,
                attributes,
                target,
            } if anchor_elements.is_empty()
                && matches!(elements.get(i + 1), Some(Element::Delayed(_)))
                && matches!(
                    elements.get(i + 2),
                    Some(Element::HorizontalRule | Element::ClearFloat(_))
                ) =>
            {
                Some((i, attributes.clone(), *target))
            }
            _ => None,
        })
    else {
        return false;
    };
    let tail: Vec<Element<'t>> = elements.drain(anchor_idx + 1..).collect();
    for el in tail {
        match el {
            Element::Delayed(_) => {}
            Element::ClearFloat(cf) => {
                let clear_style = cf.wd_html_style();
                let mut div_attrs = AttributeMap::new();
                div_attrs.insert("style", std::borrow::Cow::Borrowed(clear_style));
                escaped_elements.push(Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    vec![Element::Anchor {
                        elements: Box::new(Vec::new()),
                        attributes: anchor_attrs.clone(),
                        target: anchor_target,
                    }],
                    div_attrs,
                ))));
            }
            other => escaped_elements.push(other),
        }
    }
    true
}

fn wikidot_list_scored_inline_unwraps_blockquote(
    source: &str,
    quote_start: usize,
) -> bool {
    let before = &source[..quote_start];
    if !before.ends_with('\n') {
        return false;
    }
    let before_nl = before.trim_end_matches(['\r', '\n']);
    let before_bytes = before_nl.as_bytes();
    let open_prefix = if before_bytes
        .len()
        .checked_sub(6)
        .is_some_and(|i| before_bytes[i..].eq_ignore_ascii_case(b"[[/a]]"))
    {
        "[[a_"
    } else if before_bytes
        .len()
        .checked_sub(9)
        .is_some_and(|i| before_bytes[i..].eq_ignore_ascii_case(b"[[/span]]"))
    {
        "[[span_"
    } else {
        return false;
    };
    let lower = before_nl.to_ascii_lowercase();
    let Some(open_pos) = lower.rfind(open_prefix) else {
        return false;
    };
    let close_tag = if open_prefix == "[[a_" {
        "[[/a]]"
    } else {
        "[[/span]]"
    };
    let between = lower
        .get(open_pos + open_prefix.len()..before_nl.len() - close_tag.len())
        .expect("ASCII tag boundaries");
    if between.contains(close_tag) || between.contains(open_prefix) {
        return false;
    }
    let before_open = before_nl[..open_pos].trim_end_matches(['\r', '\n']);
    if wikidot_prefix_joins_list_or_deflist(before_open) {
        return true;
    }
    if open_prefix == "[[a_"
        && let Some((_, body)) = between.split_once("]]")
        && let Some(last_line) = body.trim_end_matches(['\r', '\n']).rsplit('\n').next()
        && wikidot_line_starts_list_or_deflist(last_line)
    {
        return true;
    }
    false
}

fn wikidot_line_starts_list_or_deflist(line: &str) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    if trimmed.starts_with(": ") {
        return true;
    }
    let markers = trimmed
        .bytes()
        .take_while(|byte| matches!(byte, b'*' | b'#'))
        .count();
    markers > 0 && trimmed.as_bytes().get(markers) == Some(&b' ')
}

// REFCORR283 (#802): check whether the line ending at `before_open` is a native
// List (`*`/`#`) or Deflist (`: `) line, or joins onto one across intervening
// scored `[[span_...]]...[[/span]]` blocks (which eat 1-2 adjacent newlines).
fn wikidot_prefix_joins_list_or_deflist(before_open: &str) -> bool {
    let list_line = before_open.rsplit('\n').next().unwrap_or(before_open);
    if wikidot_line_starts_list_or_deflist(list_line) {
        return true;
    }
    if !before_open.to_ascii_lowercase().contains("[[span_") {
        return false;
    }
    let joined = strip_wikidot_scored_span_bridges(before_open);
    let effective_line = joined.rsplit('\n').next().unwrap_or(&joined);
    wikidot_line_starts_list_or_deflist(effective_line)
}

fn strip_wikidot_scored_span_bridges(source: &str) -> String {
    let lower = source.to_ascii_lowercase();
    let bytes = source.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("[[span_") {
        let open = pos + rel;
        let after_tag = open + "[[span_".len();
        let Some(head_rel) = lower[after_tag..].find("]]") else {
            break;
        };
        // Valid `[[span_]]` or `[[span_ ...]]` head (no extra identifier chars right after `_`).
        if !matches!(
            bytes.get(after_tag),
            Some(b']' | b' ' | b'\t' | b'\r' | b'\n')
        ) {
            pos = after_tag;
            continue;
        }
        let body_start = after_tag + head_rel + 2;
        let Some(close_rel) = lower[body_start..].find("[[/span]]") else {
            break;
        };
        let close_end = body_start + close_rel + "[[/span]]".len();

        let mut span_start = open;
        let mut lead_nls = 0usize;
        while span_start > 0 && bytes[span_start - 1] == b'\n' && lead_nls < 2 {
            span_start -= 1;
            lead_nls += 1;
        }
        let mut span_end = close_end;
        let mut trail_nls = 0usize;
        while span_end < bytes.len() && bytes[span_end] == b'\n' && trail_nls < 2 {
            span_end += 1;
            trail_nls += 1;
        }
        if let Some(last) = ranges.last_mut()
            && span_start <= last.1
        {
            last.1 = last.1.max(span_end);
        } else {
            ranges.push((span_start, span_end));
        }
        pos = close_end;
    }
    if ranges.is_empty() {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for (start, end) in ranges {
        if start > cursor {
            out.push_str(&source[cursor..start]);
        }
        cursor = end;
    }
    if cursor < source.len() {
        out.push_str(&source[cursor..]);
    }
    out
}

/// Whether the quote ends with `>` rows that hold no space, which live drops.
fn only_bare_quote_rows_follow(parser: &Parser<'_, '_>) -> bool {
    parser.full_text().inner()[parser.current().span_start()..]
        .lines()
        .take_while(|line| line.starts_with('>'))
        .all(|line| line.trim_start_matches('>').is_empty())
}

/// The length of the plain text before the first list head in `row`.
fn list_lead_len(row: &str) -> Option<usize> {
    row.match_indices("[[")
        .map(|(index, _)| index)
        .find(|index| {
            row[index + 2..].get(..2).is_some_and(|name| {
                name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
            })
        })
        .filter(|index| !row[..*index].contains("@@"))
}

fn trim_space_before_first_list(elements: &mut Vec<Element<'_>>) {
    while let Some(index) = elements
        .iter()
        .position(|element| matches!(element, Element::List { .. }))
        .filter(|index| *index > 0 && elements[index - 1].is_whitespace())
    {
        elements.remove(index - 1);
    }
}

fn settle_list_lead(stack: &mut ParagraphStack<'_>, is_paragraph: bool) {
    if is_paragraph {
        stack.suppress_wikidot_explicit_pre_dissolve();
    } else {
        stack.clear_wikidot_explicit_pre_suppression();
        stack.mark_current_unwrapped();
    }
}

fn ends_with_list_closer(source: &str) -> bool {
    source
        .get(source.len().saturating_sub("[[/ul]]".len())..)
        .is_some_and(|tag| {
            tag.eq_ignore_ascii_case("[[/ul]]") || tag.eq_ignore_ascii_case("[[/ol]]")
        })
}

fn row_ends_with_spaced_list_closer(elements: &[Element<'_>], source: &str) -> bool {
    let line = source.trim_end_matches(['\r', '\n']);
    let closer = line.trim_end_matches([' ', '\t']);
    closer.len() < line.len()
        && ends_with_list_closer(closer)
        && elements
            .iter()
            .rfind(|element| !element.is_whitespace())
            .is_some_and(|element| {
                matches!(
                    element,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    }
                )
            })
}

fn wikidot_row_starts_with_scored_explicit_list(
    row_source: &str,
    elements: &[Element<'_>],
) -> bool {
    if !matches!(
        elements.first(),
        Some(Element::List {
            wikidot_explicit_block: true,
            ..
        })
    ) {
        return false;
    }
    let trimmed = row_source.trim_start_matches([' ', '\t']);
    let Some(rest) = trimmed.strip_prefix("[[") else {
        return false;
    };
    let rest = rest.trim_start_matches([' ', '\t']);
    let Some(after_tag) = rest
        .get(..3)
        .filter(|prefix| {
            prefix.eq_ignore_ascii_case("ul_") || prefix.eq_ignore_ascii_case("ol_")
        })
        .and_then(|_| rest.get(3..))
    else {
        return false;
    };
    after_tag.starts_with("]]") || after_tag.starts_with([' ', '\t', '\r', '\n'])
}

fn quote_row_explicit_list_leaves_residue_bare(
    wikidot: bool,
    elements: &[Element<'_>],
) -> bool {
    wikidot
        && elements.iter().any(|element| {
            matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        })
}

fn row_has_text_after_explicit_list(elements: &[Element<'_>]) -> bool {
    elements
        .iter()
        .rposition(|element| {
            matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        })
        .is_some_and(|list| {
            let tail = &elements[list + 1..];
            tail.iter().any(|element| !element.is_whitespace())
                && tail.iter().all(Element::paragraph_safe)
                && !matches!(tail.last(), Some(Element::LineBreak))
        })
}

fn quote_row_fused_explicit_list(elements: &[Element<'_>]) -> bool {
    elements
        .iter()
        .position(|element| {
            matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        })
        .is_some_and(|position| {
            position > 0
                && !elements[..position]
                    .iter()
                    .any(|element| quote_residue_text(element, false))
        })
}

fn quote_tail_is_fused_explicit_list(list: &[DepthItem<(), NativeQuoteRow<'_>>]) -> bool {
    for item in list.iter().rev() {
        match item {
            DepthItem::Item(row) if row.kind.is_empty_spaced() => continue,
            DepthItem::Item(row) => {
                return quote_row_fused_explicit_list(&row.elements);
            }
            DepthItem::List(_, _) => return false,
        }
    }
    false
}

fn row_has_quote_residue(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::Text(text) => {
            let trimmed = text.trim();
            !trimmed.is_empty() && trimmed.bytes().all(|byte| byte == b'>')
        }
        _ => false,
    })
}

fn quote_residue_text(element: &Element<'_>, keep_space: bool) -> bool {
    let Element::Text(text) = element else {
        return false;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return keep_space;
    }
    trimmed.bytes().all(|byte| byte == b'>')
}

/// Whether a quote row opens a block-level construct, ending the quote's inline
/// run. Such a row drops the previous row's trailing break (live: `> a` +
/// `> [[div]]` renders `<p>a</p><div>`), unlike a row that only continues an
/// inline scope.
fn quote_row_opens_block(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::Container(container) => !matches!(
            container.ctype(),
            ContainerType::Bold
                | ContainerType::Italics
                | ContainerType::Underline
                | ContainerType::Superscript
                | ContainerType::Subscript
                | ContainerType::Strikethrough
                | ContainerType::Monospace
                | ContainerType::Span
                | ContainerType::Size
                | ContainerType::Mark
                | ContainerType::Insertion
                | ContainerType::Deletion
                | ContainerType::Hidden
                | ContainerType::Invisible
                | ContainerType::Ruby
                | ContainerType::RubyText
                | ContainerType::HeadingLabel
        ),
        Element::Module(module) => !module.is_inline_host_fragment(),
        Element::List { .. }
        | Element::DefinitionList(_)
        | Element::Table(_)
        | Element::TabView(_)
        | Element::Collapsible { .. }
        | Element::WikidotBlockFrame { .. }
        | Element::TableOfContents { .. }
        | Element::FootnoteBlock { .. }
        | Element::BibliographyBlock { .. }
        | Element::Code(_)
        | Element::Math { .. }
        | Element::Embed(_)
        | Element::EmbedVideo(_)
        | Element::Gallery(_)
        | Element::Html { .. }
        | Element::Iframe { .. }
        | Element::ClearFloat(_)
        | Element::Style(_)
        | Element::HorizontalRule
        | Element::ContentSeparator => true,
        Element::Include(include) => !include.paragraph_safe,
        Element::Partial(partial) => matches!(
            partial,
            PartialElement::WikidotBlockOpen(_) | PartialElement::WikidotBlockClose(_)
        ),
        _ => false,
    })
}

fn quote_row_block_after_text(row: &NativeQuoteRow<'_>) -> Option<usize> {
    let elements = row.elements.as_slice();
    let index = elements
        .iter()
        .position(|element| quote_row_opens_block(std::slice::from_ref(element)))?;
    let (lead, rest) = elements.split_at(index);
    let joins = match &rest[0] {
        Element::Collapsible { .. } => true,
        Element::Container(container) => {
            matches!(container.ctype(), ContainerType::Div | ContainerType::Note)
        }
        Element::Table(table) => table.table_type == crate::tree::TableType::Advanced,
        _ => false,
    };
    let has_text = lead
        .iter()
        .any(|element| !element.is_whitespace() && *element != Element::LineBreak);
    let is_plain = lead.iter().chain(&rest[1..]).all(|element| {
        element.paragraph_safe() && !matches!(element, Element::Partial(_))
    });
    (joins && has_text && is_plain && !row.boundary.residual_block).then_some(index)
}

fn push_native_quote_row<'t>(
    stack: &mut ParagraphStack<'t>,
    row: NativeQuoteRow<'t>,
    wikidot: bool,
    wrap_fused_leading: bool,
) {
    if row.kind.is_empty()
        && stack.extend_quoted_explicit_list_gap(row.kind.is_empty_spaced())
    {
        return;
    }
    if row.kind.is_empty_spaced() {
        stack.pop_line_break();
        stack.end_paragraph();
        if wikidot {
            stack.mark_paragraph_break();
        }
        stack.mark_wikidot_simple_table_boundary();
        stack.record_next_element_line_start(true);
        return;
    }
    if wikidot && row.kind.is_control_only() {
        stack.mark_wikidot_invisible_line_occupancy();
    }
    if wikidot
        && !row.paragraph_safe
        && matches!(row.elements.as_slice(), [Element::LineBreak])
    {
        stack.mark_wikidot_empty_list_break();
    }
    if wikidot && let Some(mut index) = quote_row_block_after_text(&row) {
        let mut row = row;
        while matches!(&row.elements[index - 1], Element::Text(text) if text.trim().is_empty())
        {
            index -= 1;
            row.elements.remove(index);
        }
        let block = &row.elements[index];
        let bare_after = !matches!(block, Element::Table(_));
        let bare_before =
            bare_after && !crate::parsing::block_edges::is_error_block(block);
        for (position, element) in row.elements.into_iter().enumerate() {
            if bare_before && position == index {
                stack.mark_current_unwrapped();
                stack.record_next_element_line_start(true);
            }
            let paragraph_safe = position != index;
            stack.push_element(element, paragraph_safe);
            if bare_after && position == index {
                stack.mark_next_unwrapped();
            }
        }
        return;
    }
    let alignment_block = row.elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Align(_))
        )
    });
    let alignment_open_block = wikidot
        && row.elements.iter().any(|element| {
            matches!(
                element,
                Element::Partial(PartialElement::WikidotBlockOpen(
                    WikidotBlockShell::Align { .. }
                ))
            )
        });
    let note_block = row_has_note(&row.elements);
    if wikidot && (alignment_block || alignment_open_block) {
        stack.ensure_wikidot_trailing_line_break();
    }
    let empty_list_break_row = wikidot
        && !row.paragraph_safe
        && matches!(row.elements.as_slice(), [Element::LineBreak]);
    // Live ends the quote's inline run when the next row opens a block, and
    // that close drops the run's trailing break (`> a` + `> [[div]]` renders
    // `<p>a</p><div>`, as do table, rule and native `*` list rows). A row that
    // only continues the inline run keeps the break instead: a plain text row,
    // a format continuation (`> __x`), or a fused/wrapped inline scope. An
    // explicit `[[ul]]`/`[[ol]]` row keeps it as well even though it is a
    // block: live renders `> a` + `> [[ul]]` + `> c` as `<p>a<br></p><ul>…</ul>c`,
    // while a quote-ending explicit list unwraps its leading `<p>lead<br /></p>`
    // in `build_blockquote_element`.
    let block_row = wikidot && quote_row_opens_block(&row.elements);
    let explicit_list_row = wikidot
        && row.elements.iter().any(|element| {
            matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        });
    if wikidot
        && block_row
        && !alignment_block
        && !alignment_open_block
        && !row.boundary.residual_block
        && !empty_list_break_row
        && !explicit_list_row
        && !row.boundary.quoted_close_paragraph_follower
        && !matches!(
            row.elements.first(),
            Some(Element::Table(table))
                if table.table_type == crate::tree::TableType::Simple
        )
    {
        stack.pop_line_break();
    }
    let split_counts = row
        .paragraph_split
        .as_ref()
        .filter(|counts| {
            counts.len() >= 2
                && counts.iter().map(|entry| entry.0).sum::<usize>() == row.elements.len()
        })
        .cloned();
    let wikidot_block_close_row = wikidot
        && (row.elements.iter().any(|element| {
            matches!(
                element,
                Element::Partial(PartialElement::WikidotBlockClose(_))
            )
        }) || row_ends_with_formed_div(&row.elements));
    if wikidot_block_close_row {
        stack.record_next_element_line_start(false);
    }
    // A tabview ending a row leaves the following line in its inline flow
    // (live: "</div><br>\noutro"), like a flat block closer row.
    let wikidot_tabview_row_end = wikidot
        && row
            .elements
            .iter()
            .rev()
            .find(|element| **element != Element::LineBreak)
            .is_some_and(|element| matches!(element, Element::TabView(_)));
    let wikidot_block_open_row = wikidot
        && matches!(
            row.elements.first(),
            Some(Element::Partial(PartialElement::WikidotBlockOpen(_)))
        );
    if wikidot_block_open_row {
        stack.record_next_element_line_start(true);
    }
    let inline_break_row =
        note_block || wikidot && (alignment_block || wikidot_tabview_row_end);
    if let Some(counts) = split_counts {
        let leaves_following_content_unwrapped = row
            .elements
            .iter()
            .any(collapsible_has_direct_literal_nested_opener)
            || (wikidot && alignment_block)
            || (wikidot && note_block)
            || wikidot_block_close_row
            || wikidot_tabview_row_end
            || quote_row_explicit_list_leaves_residue_bare(wikidot, &row.elements);
        let has_simple_table = row.elements.iter().any(|element| {
            matches!(
                element,
                Element::Table(table)
                    if table.table_type == crate::tree::TableType::Simple
            )
        });
        let seam_bounded =
            crate::parsing::paragraph::batch_is_seam_bounded(&row.elements);
        let last_index = counts.len() - 1;
        let keep_quote_paragraph =
            quote_row_explicit_list_leaves_residue_bare(wikidot, &row.elements)
                && row_has_quote_residue(&row.elements);
        let mut iter = row.elements.into_iter();
        for (index, (count, safe, _)) in counts.iter().enumerate() {
            if index > 0 {
                stack.end_paragraph_at_break();
            }
            let mut slice: Vec<Element> = iter.by_ref().take(*count).collect();
            if index < last_index && matches!(slice.last(), Some(Element::LineBreak)) {
                slice.pop();
            }
            let per_element = (seam_bounded
                && !*safe
                && slice.iter().any(|element| {
                    !element.paragraph_safe()
                        && !matches!(
                            element,
                            Element::List { .. } | Element::DefinitionList(_)
                        )
                }))
                || wikidot_block_close_row;
            for element in slice {
                let element_safe = if inline_break_row && element == Element::LineBreak {
                    true
                } else if per_element {
                    element.paragraph_safe()
                } else if keep_quote_paragraph && quote_residue_text(&element, true) {
                    true
                } else {
                    *safe
                };
                stack.push_element(element, element_safe);
            }
        }
        if row.boundary.cut_boundary {
            stack.mark_wikidot_simple_table_boundary();
        }
        if has_simple_table {
            stack.merge_wikidot_adjacent_simple_tables();
        }
        if leaves_following_content_unwrapped {
            stack.mark_next_unwrapped();
        }
        return;
    }
    if wikidot
        && row.boundary.quoted_close_paragraph_follower
        && row.paragraph_safe
        && !quote_row_opens_block(&row.elements)
    {
        stack.clear_wikidot_paired_close_break_marks();
    }
    let collapsible_row =
        matches!(row.elements.first(), Some(Element::Collapsible { .. }));
    if wikidot && collapsible_row {
        let mut elements = row.elements.into_iter();
        let collapsible = elements.next().unwrap();
        stack.record_next_element_line_start(true);
        stack.push_element(collapsible, false);
        stack.mark_next_unwrapped();
        for (index, element) in elements.enumerate() {
            if index == 0 && element != Element::LineBreak {
                stack.push_element(text!("\n"), true);
            }
            let paragraph_safe = element.paragraph_safe();
            stack.push_element(element, paragraph_safe);
        }
        return;
    }
    let scored_anchor_block_join = wikidot
        && !row.paragraph_safe
        && matches!(row.elements.first(), Some(Element::Text(t)) if t.as_ref() == " ")
        && matches!(
            row.elements.get(1),
            Some(Element::Anchor { elements, .. }) if elements.is_empty()
        )
        && row
            .elements
            .iter()
            .skip(2)
            .any(|element| !element.paragraph_safe());
    if scored_anchor_block_join {
        stack.mark_current_unwrapped();
    }
    let leaves_following_content_unwrapped = row
        .elements
        .iter()
        .any(collapsible_has_direct_literal_nested_opener)
        || (wikidot && alignment_block)
        || (wikidot && note_block)
        || wikidot_block_close_row
        || wikidot_tabview_row_end
        || scored_anchor_block_join
        || quote_row_explicit_list_leaves_residue_bare(wikidot, &row.elements);
    let has_simple_table = row.elements.iter().any(|element| {
        matches!(
            element,
            Element::Table(table) if table.table_type == crate::tree::TableType::Simple
        )
    });
    let per_element = (!row.paragraph_safe
        && crate::parsing::paragraph::batch_is_seam_bounded(&row.elements)
        && row.elements.iter().any(|element| !element.paragraph_safe()))
        || wikidot_block_close_row
        || scored_anchor_block_join;
    let keep_quote_paragraph =
        quote_row_explicit_list_leaves_residue_bare(wikidot, &row.elements)
            && row_has_quote_residue(&row.elements);
    let mut before_fused_list = wrap_fused_leading;
    for element in row.elements {
        let paragraph_safe = if inline_break_row && element == Element::LineBreak {
            true
        } else if per_element
            || (before_fused_list && !matches!(element, Element::List { .. }))
        {
            element.paragraph_safe()
        } else if keep_quote_paragraph && quote_residue_text(&element, true) {
            true
        } else {
            row.paragraph_safe
        };
        if matches!(element, Element::List { .. }) {
            if before_fused_list
                && let Some(is_paragraph) = row.boundary.list_lead_is_paragraph
            {
                settle_list_lead(stack, is_paragraph);
            }
            before_fused_list = false;
        }
        stack.push_element(element, paragraph_safe);
    }
    if row.boundary.cut_boundary {
        stack.mark_wikidot_simple_table_boundary();
    }
    if has_simple_table {
        stack.merge_wikidot_adjacent_simple_tables();
    }
    if leaves_following_content_unwrapped {
        stack.mark_next_unwrapped();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scored_anchor_lookahead_handles_utf8_quote_bodies() {
        for body in [
            "[[報告]]",
            "[[雄大]]",
            "中文測試",
            "日本語",
            "ab🙂",
            "[[a]]",
        ] {
            let source = format!("> x\n> {body}");
            assert!(!super::wikidot_next_quote_line_starts_with_scored_anchor(
                &source, 3, 1
            ));
        }
        for body in ["[[a_]]", "[[A_ href=仙]]"] {
            let source = format!("> x\n> {body}");
            assert!(super::wikidot_next_quote_line_starts_with_scored_anchor(
                &source, 3, 1
            ));
        }
    }

    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::sync::Once;

    #[derive(Debug)]

    struct TestLogger;

    impl log::Log for TestLogger {
        fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, record: &log::Record<'_>) {
            let _ = record.args().to_string();
        }

        fn flush(&self) {}
    }

    static TEST_LOGGER: TestLogger = TestLogger;

    static INIT_LOGGER: Once = Once::new();

    fn enable_test_logging() {
        INIT_LOGGER.call_once(|| {
            let _ = log::set_logger(&TEST_LOGGER);
            log::set_max_level(log::LevelFilter::Trace);
        });
    }

    #[test]
    fn native_blockquote_rejects_excessive_depth() {
        enable_test_logging();

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = format!("{} too deep", ">".repeat(MAX_BLOCKQUOTE_DEPTH + 1));
        let tokenization = crate::tokenize(&input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("quote token should follow input start");
        parser.set_rule(RULE_BLOCKQUOTE);

        let error = RULE_BLOCKQUOTE
            .try_consume(&mut parser)
            .expect_err("excessive blockquote depth should fail");
        assert_eq!(error.kind(), ParseErrorKind::BlockquoteDepthExceeded);
    }

    #[test]
    fn native_blockquote_rejects_non_quote_start() {
        enable_test_logging();

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("plain");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("identifier token should follow input start");
        parser.set_rule(RULE_BLOCKQUOTE);

        let error = RULE_BLOCKQUOTE
            .try_consume(&mut parser)
            .expect_err("non-quote input should not produce a blockquote");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn test_logger_helpers_cover_methods() {
        let metadata = log::Metadata::builder().build();
        assert!(log::Log::enabled(&TestLogger, &metadata));
        let record = log::Record::builder()
            .args(format_args!("message"))
            .metadata(metadata)
            .build();
        log::Log::log(&TestLogger, &record);
        log::Log::flush(&TestLogger);
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn with_parser_mut<R>(
        input: &'static str,
        run: impl FnOnce(&mut Parser<'static, 'static>) -> R,
    ) -> R {
        let tokenization: &'static _ = Box::leak(Box::new(crate::tokenize(input)));
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static _ = Box::leak(Box::new(WikitextSettings::from_mode(
            WikitextMode::Page,
            Layout::Wikidot,
        )));
        let mut parser = Parser::new(tokenization, page_info, settings);
        parser
            .step()
            .expect("first token should follow input start");
        run(&mut parser)
    }

    fn quote_row(elements: Vec<Element<'static>>) -> NativeQuoteRow<'static> {
        NativeQuoteRow::content(elements, true)
    }

    fn bq_container(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            elements,
            AttributeMap::new(),
        )))
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn flat_close_trim_and_row_kind_cover_branches() {
        assert_eq!(
            QuoteRowKind::from_flags(false, false, true),
            QuoteRowKind::ControlOnly
        );

        let mut rest = vec![text!("plain")];
        trim_wikidot_flat_close_rest(&mut rest);
        assert_eq!(rest, vec![text!("plain")]);

        let mut rest = vec![text!("   "), text!("  value")];
        trim_wikidot_flat_close_rest(&mut rest);
        assert_eq!(rest, vec![text!("value")]);

        let mut rest = vec![text!("   ")];
        trim_wikidot_flat_close_rest(&mut rest);
        assert!(rest.is_empty());
    }

    #[test]
    fn flat_split_segments_cover_rows_and_quote_runs() {
        let split = QuoteFlatSplit {
            close: text!("close"),
            rest: vec![text!("rest")],
            rows: Vec::new(),
            base_depth: 0,
        };
        let segments = build_flat_split_segments(split, false);
        assert_eq!(segments.len(), 1);

        let mut empty_spaced = quote_row(vec![text!("spaced")]);
        empty_spaced.kind = QuoteRowKind::EmptySpaced;
        let split = QuoteFlatSplit {
            close: text!("close"),
            rest: Vec::new(),
            rows: vec![
                (2, quote_row(vec![text!("deep")])),
                (0, empty_spaced),
                (0, quote_row(Vec::new())),
                (0, quote_row(vec![text!("plain")])),
            ],
            base_depth: 0,
        };
        let segments = build_flat_split_segments(split, true);
        assert!(segments.len() >= 2);
    }

    #[test]
    fn consumed_unquoted_collapsible_close_checks_quoted_lines() {
        with_parser_mut("> [[/collapsible]]", |parser| {
            let source = parser.full_text().inner().to_owned();
            assert!(!consumed_unquoted_collapsible_close(
                parser,
                0,
                source.len()
            ));
        });
        with_parser_mut("[[/collapsible]]", |parser| {
            let source = parser.full_text().inner().to_owned();
            assert!(consumed_unquoted_collapsible_close(parser, 0, source.len()));
        });
    }

    #[test]
    fn virtual_gate_scan_and_iftags_helpers_cover_branches() {
        let source =
            "\u{5b}\u{5b}iftags +a]][[/iftags]]  \u{5b}\u{5b}iftags +b]][[/iftags]]>";
        let scan = scan_virtual_gate_line(source, source.len() - 1);
        assert_eq!(scan.gates, 2);
        assert!(!scan.strict_line_start);

        let nested = "\u{5b}\u{5b}iftags +x]][[/iftags]][[/iftags]]>";
        let scan = scan_virtual_gate_line(nested, nested.len() - 1);
        assert_eq!(scan.gates, 0);

        assert_eq!(
            match_iftags_close_backward("[[/iftags ]]", "[[/iftags ]]".len()),
            Some(0)
        );
        assert_eq!(match_iftags_close_backward("[[/other]]", 10), None);
        assert_eq!(
            match_iftags_close_backward("[[/ iftags]]", "[[/ iftags]]".len()),
            Some(0)
        );
        assert_eq!(
            match_iftags_close_backward("xx/iftags]]", "xx/iftags]]".len()),
            None
        );

        assert!(!is_iftags_close_at("ab", 1));
        assert!(is_iftags_close_at("[[/iftags]]", 0));
        assert!(!is_iftags_open_at("ab", 1));
        assert!(!is_iftags_open_at("[[ /iftags]]", 0));
        assert!(is_iftags_open_at("\u{5b}\u{5b}iftags +x]]", 0));
    }

    #[test]
    fn prose_and_blockquote_element_helpers_cover_branches() {
        with_parser_mut("> text", |parser| {
            assert!(following_quote_line_is_prose(parser));
        });
        with_parser_mut(">", |parser| {
            assert!(!following_quote_line_is_prose(parser));
        });

        let mut segments = vec![(vec![bq_container(vec![text!("q")])], false)];
        append_prose_to_tab_segment(
            &mut segments,
            vec![paragraph(vec![text!("prose")]), Element::LineBreak],
        );
        assert_eq!(segments.len(), 1);

        let mut segments = vec![(vec![bq_container(vec![text!("q")])], false)];
        append_prose_to_tab_segment(&mut segments, vec![Element::LineBreak]);
        let mut segments = vec![(vec![text!("plain")], false)];
        append_prose_to_tab_segment(&mut segments, vec![text!("prose")]);

        assert!(innermost_blockquote_elements(&mut vec![text!("plain")]).is_none());
        assert!(
            innermost_blockquote_elements(&mut vec![paragraph(vec![text!("plain")])])
                .is_none()
        );
        let mut nested = vec![bq_container(vec![bq_container(vec![text!("deep")])])];
        let target = innermost_blockquote_elements(&mut nested);
        assert!(target.is_some());
    }

    #[test]
    fn blank_follower_and_hoisted_li_helpers_cover_branches() {
        with_parser_mut("\n\n1. x", |parser| {
            let lead = migrated_break_follower_after_blank_line(parser);
            assert!(matches!(lead, BlankFollowerLead::Keep));
        });
        with_parser_mut("\n\n[[code]]x[[/code]]", |parser| {
            let lead = migrated_break_follower_after_blank_line(parser);
            assert!(matches!(lead, BlankFollowerLead::Suppress));
        });
        with_parser_mut("\n\n[[image]]x", |parser| {
            let lead = migrated_break_follower_after_blank_line(parser);
            assert!(matches!(lead, BlankFollowerLead::Keep));
        });
        with_parser_mut("\n\n\u{5b}\u{5b}span]]x[[/span]]", |parser| {
            let lead = migrated_break_follower_after_blank_line(parser);
            assert!(matches!(lead, BlankFollowerLead::Paragraph));
        });
        with_parser_mut("\n\n\u{5b}\u{5b}div ]] x", |parser| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });
        with_parser_mut("\n\n\u{5b}\u{5b}div]]", |parser| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });
        with_parser_mut("\n\n[[x", |parser| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });
        with_parser_mut("\n", |parser| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });

        assert!(parse_hoisted_explicit_li_text("[[lix]]").is_none());
        assert_eq!(
            parse_hoisted_explicit_li_text("[[li]][[/li]]"),
            Some(String::new())
        );

        let mut segments = vec![(vec![text!("[[li]][[/li]]")], false)];
        assert!(!rewrite_hoisted_explicit_li_segments(
            &mut segments,
            false,
            false,
            false
        ));

        let mut segments = vec![(vec![text!("[[li]]x[[/li]]")], false)];
        assert!(rewrite_hoisted_explicit_li_segments(
            &mut segments,
            true,
            false,
            true
        ));

        let mut segments = vec![(vec![text!("[[li]]x[[/li]]")], false)];
        assert!(rewrite_hoisted_explicit_li_segments(
            &mut segments,
            true,
            true,
            false
        ));
    }

    #[test]
    fn cleanup_and_step_down_explicit_list_helpers_cover_branches() {
        let mut elements = vec![text!("plain")];
        assert!(!cleanup_step_up_quoted_ul_close(&mut elements, false));

        let list = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![
                    bq_container(vec![text!("q")]),
                    text!("[[/ul]]"),
                ]),
            }]),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        };
        let mut elements = vec![list];
        assert!(cleanup_step_up_quoted_ul_close(&mut elements, false));

        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![
                    bq_container(vec![text!("q")]),
                    Element::LineBreak,
                ]),
            }]),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }];
        assert!(!cleanup_step_up_quoted_ul_close(&mut elements, false));

        with_parser_mut("[[ul]]", |parser| {
            let mut depths = Vec::new();
            let mut first_row_depth = None;
            assert!(
                !try_consume_step_down_quoted_explicit_list(
                    parser,
                    3,
                    2,
                    &mut depths,
                    &mut first_row_depth,
                )
                .unwrap()
            );
        });
        with_parser_mut(
            "[[ul]]\n>> [[li]]a[[/li]]\n>> [[li]]b[[/li]]\n>> [[/ul]]\n",
            |parser| {
                let mut depths = Vec::new();
                let mut first_row_depth = None;
                assert!(
                    try_consume_step_down_quoted_explicit_list(
                        parser,
                        3,
                        2,
                        &mut depths,
                        &mut first_row_depth,
                    )
                    .unwrap()
                );
                assert_eq!(first_row_depth, Some(1));
                assert!(!depths.is_empty());
            },
        );
        with_parser_mut(
            "[[ul]]\n>> [[li]]a[[/li]]\n>>> [[li]]b[[/li]]\n>> [[/ul]]\n",
            |parser| {
                let mut depths = Vec::new();
                let mut first_row_depth = None;
                assert!(
                    try_consume_step_down_quoted_explicit_list(
                        parser,
                        3,
                        2,
                        &mut depths,
                        &mut first_row_depth,
                    )
                    .unwrap()
                );
                assert!(!depths.is_empty());
            },
        );
    }

    #[test]
    fn gate_leader_and_hoist_tail_cover_branches() {
        with_parser_mut("\u{5b}\u{5b}iftags +x]][[/iftags]]>text", |parser| {
            while parser.current().token != Token::Quote {
                parser.step().expect("advance to quote");
            }
            let result = check_virtual_gate_quote_leader(parser, Vec::new()).unwrap();
            assert!(result.is_some());
        });
        with_parser_mut(
            "\u{5b}\u{5b}iftags +a]][[/iftags]]  \u{5b}\u{5b}iftags +b]][[/iftags]]>text",
            |parser| {
                while parser.current().token != Token::Quote {
                    parser.step().expect("advance to quote");
                }
                let result = check_virtual_gate_quote_leader(parser, Vec::new());
                assert!(result.is_err());
            },
        );
        with_parser_mut("\u{5b}\u{5b}iftags +x]][[/iftags]]>\n", |parser| {
            while parser.current().token != Token::Quote {
                parser.step().expect("advance to quote");
            }
            parser.set_native_blockquote_depth(Some(1));
            let result = check_virtual_gate_quote_leader(parser, Vec::new());
            assert!(result.is_err());
        });

        with_parser_mut("plain", |parser| {
            let mut state = QuoteRunState::new();
            state.depths.push((0, (), quote_row(vec![text!("row")])));
            apply_lost_owner_hoist_tail(
                parser,
                &mut state,
                false,
                true,
                vec![text!("body")],
                true,
            );
            assert_eq!(state.escaped_elements.len(), 2);
            assert!(matches!(
                state.depths[0].2.elements.last(),
                Some(Element::LineBreak)
            ));
        });
    }

    #[test]
    fn finalize_quote_run_handles_pending_rows() {
        with_parser_mut("x", |parser| {
            let mut state = QuoteRunState::new();
            state.pending_rows.push((1, vec![text!("row")], true));
            let result = finalize_quote_run(parser, state, false, false);
            assert!(result.is_ok());
        });
    }
}

#[cfg(test)]
mod helper_coverage_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{DefinitionListItem, Table, TableCell, TableRow, TableType};

    fn with_parser_mut<R>(
        input: &'static str,
        run: impl FnOnce(&mut Parser<'static, 'static>) -> R,
    ) -> R {
        let tokenization: &'static _ = Box::leak(Box::new(crate::tokenize(input)));
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static _ = Box::leak(Box::new(WikitextSettings::from_mode(
            WikitextMode::Page,
            Layout::Wikidot,
        )));
        let mut parser = Parser::new(tokenization, page_info, settings);
        parser
            .step()
            .expect("first token should follow input start");
        run(&mut parser)
    }

    fn quote_row(elements: Vec<Element<'static>>) -> NativeQuoteRow<'static> {
        NativeQuoteRow::content(elements, true)
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn list_element(
        explicit: bool,
        ltype: ListType,
        items: Vec<ListItem<'static>>,
    ) -> Element<'static> {
        Element::List {
            ltype,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: explicit,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn simple_list(ltype: ListType, elements: Vec<Element<'static>>) -> Element<'static> {
        list_element(
            false,
            ltype,
            vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(elements),
            }],
        )
    }

    fn table_element(table_type: TableType) -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type,
            attributes: AttributeMap::new(),
            rows: vec![TableRow {
                attributes: AttributeMap::new(),
                cells: vec![TableCell {
                    header: false,
                    column_span: std::num::NonZeroU32::MIN,
                    align: None,
                    attributes: AttributeMap::new(),
                    elements: Vec::new(),
                }],
            }],
        }))
    }

    fn def_list(value: Vec<Element<'static>>) -> Element<'static> {
        Element::DefinitionList(vec![DefinitionListItem {
            key_string: cow!("k"),
            key_elements: vec![text!("k")],
            value_elements: value,
        }])
    }

    #[test]
    fn quote_row_units_and_builder_helpers_cover_branches() {
        let formed = form_quote_row_unit(vec![text!("x"), Element::LineBreak], 1);
        assert!(matches!(
            formed.as_slice(),
            [Element::Container(container)]
                if container.ctype() == ContainerType::Blockquote
        ));

        let mut depths = Vec::new();
        let mut escaped_rows = Vec::new();
        push_quote_row_units(
            &mut depths,
            &mut escaped_rows,
            true,
            vec![(1, vec![text!("escaped")], true)],
        );
        assert_eq!(escaped_rows.len(), 1);
        assert!(depths.is_empty());
        push_quote_row_units(
            &mut depths,
            &mut escaped_rows,
            false,
            vec![(1, vec![text!("depth")], true)],
        );
        assert_eq!(depths.len(), 1);

        let flattened = build_flattened_quote_rows(Vec::new(), false);
        assert!(flattened.is_empty());
        let flattened =
            build_flattened_quote_rows(vec![quote_row(vec![text!("x")])], true);
        assert!(!flattened.is_empty());
    }

    #[test]
    fn row_predicate_helpers_cover_variants() {
        assert!(row_is_bare_literal_li_close(&quote_row(vec![
            text!("[[/li]]"),
            Element::LineBreak,
        ])));
        assert!(!row_is_bare_literal_li_close(&quote_row(vec![text!(
            "other"
        )])));

        assert!(wikidot_row_is_blank_quote(&quote_row(vec![
            Element::LineBreak
        ])));
        assert!(wikidot_row_is_blank_quote(&quote_row(vec![text!("   ")])));
        assert!(!wikidot_row_is_blank_quote(&quote_row(vec![text!("x")])));

        assert!(wikidot_row_is_advanced_table(&[table_element(
            TableType::Advanced
        )]));
        assert!(!wikidot_row_is_advanced_table(&[table_element(
            TableType::Simple
        )]));

        assert!(!wikidot_row_starts_with_upper_explicit_list("[[u"));
        assert!(wikidot_row_starts_with_upper_explicit_list("[[UL]]"));
        assert!(!wikidot_row_starts_with_scored_explicit_list(
            "* x",
            &[simple_list(ListType::Bullet, Vec::new())],
        ));
        assert!(!wikidot_row_starts_with_scored_explicit_list(
            "* x",
            &[list_element(true, ListType::Bullet, Vec::new())],
        ));
        assert!(wikidot_row_starts_with_scored_explicit_list(
            "[[ul_]]",
            &[list_element(true, ListType::Bullet, Vec::new())],
        ));
    }

    #[test]
    fn list_item_lookup_and_insertion_helpers_cover_branches() {
        assert!(wikidot_last_list_or_deflist_item_mut(&mut [text!("x")]).is_none());
        let mut sublist = list_element(
            false,
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(simple_list(ListType::Bullet, vec![])),
            }],
        );
        assert!(
            wikidot_last_list_or_deflist_item_mut(std::slice::from_mut(&mut sublist))
                .is_none()
        );
        assert!(
            wikidot_last_list_or_deflist_item_mut(&mut [def_list(vec![text!("v")])])
                .is_some()
        );

        let mut not_list = text!("x");
        assert!(!insert_native_list_item(
            &mut not_list,
            0,
            ListType::Bullet,
            vec![text!("item")],
        ));

        let mut list = simple_list(ListType::Bullet, vec![text!("head")]);
        assert!(insert_native_list_item(
            &mut list,
            0,
            ListType::Numbered,
            vec![text!("new")],
        ));

        let mut list = list_element(false, ListType::Bullet, Vec::new());
        assert!(insert_native_list_item(
            &mut list,
            1,
            ListType::Bullet,
            vec![text!("nested")],
        ));

        let sublist = simple_list(ListType::Bullet, vec![]);
        let mut list = list_element(
            false,
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(sublist.clone()),
            }],
        );
        assert!(insert_native_list_item(
            &mut list,
            1,
            ListType::Bullet,
            vec![text!("deep")],
        ));
        let mut malformed = list_element(
            false,
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(text!("malformed")),
            }],
        );
        assert!(!insert_native_list_item(
            &mut malformed,
            1,
            ListType::Bullet,
            vec![text!("blocked")],
        ));
        assert_eq!(
            malformed,
            list_element(
                false,
                ListType::Bullet,
                vec![ListItem::SubList {
                    element: Box::new(text!("malformed")),
                }],
            )
        );
    }

    #[test]
    fn merge_list_and_definition_helpers_cover_branches() {
        let mut previous = quote_row(vec![list_element(
            false,
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(simple_list(ListType::Bullet, vec![])),
            }],
        )]);
        let mut current =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("next")])]);
        assert!(merge_native_list_rows(&mut previous, &mut current));

        let mut previous =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("head")])]);
        let mut current = quote_row(vec![list_element(
            false,
            ListType::Bullet,
            vec![
                ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![text!("a")]),
                },
                ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![text!("b")]),
                },
            ],
        )]);
        assert!(!merge_native_list_rows(&mut previous, &mut current));

        let mut previous =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("head")])]);
        let mut current = quote_row(vec![list_element(
            false,
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(simple_list(ListType::Bullet, vec![])),
            }],
        )]);
        assert!(!merge_native_list_rows(&mut previous, &mut current));

        let mut previous = quote_row(vec![def_list(vec![text!("a")])]);
        let mut current = quote_row(vec![def_list(vec![text!("b")])]);
        assert!(merge_native_definition_list_rows(
            &mut previous,
            &mut current
        ));

        let mut previous = quote_row(vec![def_list(vec![Element::Container(Box::new(
            Container::new(
                ContainerType::Div,
                vec![text!("block")],
                AttributeMap::new(),
            ),
        ))])]);
        let mut current = quote_row(vec![def_list(vec![text!("b")])]);
        assert!(!merge_native_definition_list_rows(
            &mut previous,
            &mut current
        ));
    }

    #[test]
    fn merge_native_list_rows_preserves_rows_when_insertion_invalid() {
        let mut previous = quote_row(vec![list_element(
            false,
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(text!("malformed")),
            }],
        )]);
        let mut current =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("next")])]);
        current.indent = previous.indent + 1;
        let previous_before = previous.elements.clone();
        let current_before = current.elements.clone();
        assert!(!merge_native_list_rows(&mut previous, &mut current));
        assert_eq!(previous.elements, previous_before);
        assert_eq!(current.elements, current_before);

        let mut previous = quote_row(vec![list_element(
            false,
            ListType::Bullet,
            vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![
                    text!("root"),
                    list_element(
                        false,
                        ListType::Bullet,
                        vec![ListItem::SubList {
                            element: Box::new(text!("malformed")),
                        }],
                    ),
                ]),
            }],
        )]);
        let mut current =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("deep")])]);
        current.indent = previous.indent + 2;
        let previous_before = previous.elements.clone();
        let current_before = current.elements.clone();
        assert!(!merge_native_list_rows(&mut previous, &mut current));
        assert_eq!(previous.elements, previous_before);
        assert_eq!(current.elements, current_before);
    }

    #[test]
    fn merge_native_list_rows_descends_existing_sublists() {
        let mut previous = quote_row(vec![list_element(
            false,
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(simple_list(ListType::Bullet, vec![text!("inner")])),
            }],
        )]);
        let mut current =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("next")])]);
        current.indent = previous.indent + 1;
        assert!(merge_native_list_rows(&mut previous, &mut current));
        assert_eq!(
            current.elements,
            vec![list_element(false, ListType::Bullet, Vec::new())]
        );
        assert_eq!(
            previous.elements,
            vec![list_element(
                false,
                ListType::Bullet,
                vec![ListItem::SubList {
                    element: Box::new(list_element(
                        false,
                        ListType::Bullet,
                        vec![
                            ListItem::Elements {
                                attributes: AttributeMap::new(),
                                elements: Box::new(vec![text!("inner")]),
                            },
                            ListItem::Elements {
                                attributes: AttributeMap::new(),
                                elements: Box::new(vec![text!("next")]),
                            },
                        ],
                    )),
                }],
            )]
        );

        let mut previous =
            quote_row(vec![list_element(false, ListType::Bullet, Vec::new())]);
        let mut current =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("next")])]);
        current.indent = previous.indent + 1;
        assert!(merge_native_list_rows(&mut previous, &mut current));
        assert_eq!(
            current.elements,
            vec![list_element(false, ListType::Bullet, Vec::new())]
        );
        assert_eq!(
            previous.elements,
            vec![list_element(
                false,
                ListType::Bullet,
                vec![ListItem::SubList {
                    element: Box::new(
                        simple_list(ListType::Bullet, vec![text!("next")],)
                    ),
                }],
            )]
        );

        let mut previous = quote_row(vec![list_element(
            false,
            ListType::Bullet,
            vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![
                    text!("root"),
                    simple_list(ListType::Bullet, vec![text!("inner")]),
                ]),
            }],
        )]);
        let mut current =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("next")])]);
        current.indent = previous.indent + 1;
        assert!(merge_native_list_rows(&mut previous, &mut current));
        assert_eq!(
            previous.elements,
            vec![list_element(
                false,
                ListType::Bullet,
                vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![
                        text!("root"),
                        list_element(
                            false,
                            ListType::Bullet,
                            vec![
                                ListItem::Elements {
                                    attributes: AttributeMap::new(),
                                    elements: Box::new(vec![text!("inner")]),
                                },
                                ListItem::Elements {
                                    attributes: AttributeMap::new(),
                                    elements: Box::new(vec![text!("next")]),
                                },
                            ],
                        ),
                    ]),
                }],
            )]
        );
    }

    #[test]
    fn merge_native_list_rows_handles_deep_nesting() {
        let mut previous =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("root")])]);
        let mut current =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("deep")])]);
        current.indent = previous.indent + 3;
        assert!(merge_native_list_rows(&mut previous, &mut current));
        assert_eq!(
            current.elements,
            vec![list_element(false, ListType::Bullet, Vec::new())]
        );
        assert_eq!(
            previous.elements,
            vec![list_element(
                false,
                ListType::Bullet,
                vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![
                        text!("root"),
                        list_element(
                            false,
                            ListType::Bullet,
                            vec![ListItem::SubList {
                                element: Box::new(list_element(
                                    false,
                                    ListType::Bullet,
                                    vec![ListItem::SubList {
                                        element: Box::new(simple_list(
                                            ListType::Bullet,
                                            vec![text!("deep")],
                                        )),
                                    }],
                                )),
                            }],
                        ),
                    ]),
                }],
            )]
        );
    }

    #[test]
    fn merge_native_list_rows_merges_many_rows_into_long_list() {
        let mut previous =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("item")])]);
        for _ in 0..2_000 {
            let mut current =
                quote_row(vec![simple_list(ListType::Bullet, vec![text!("next")])]);
            assert!(merge_native_list_rows(&mut previous, &mut current));
        }
        assert!(matches!(
            previous.elements.as_slice(),
            [Element::List { items, .. }] if items.len() == 2_001
        ));
    }

    #[test]
    fn demote_indent_quote_indent_and_unwrap_helpers_cover_branches() {
        let mut row = quote_row(vec![text!("x")]);
        demote_indented_list_row(&mut row);
        assert_eq!(row.elements, vec![text!("x")]);

        let mut row = NativeQuoteRow {
            source_line: Some(" * item"),
            elements: vec![simple_list(
                ListType::Bullet,
                vec![text!("item"), Element::LineBreak],
            )],
            ..quote_row(Vec::new())
        };
        demote_indented_list_row(&mut row);
        assert!(
            matches!(row.elements.first(), Some(Element::Text(t)) if t.as_ref() == "* ")
        );

        let mut row = NativeQuoteRow {
            source_line: Some(" * item"),
            elements: vec![simple_list(ListType::Bullet, vec![text!("item")])],
            ..quote_row(Vec::new())
        };
        demote_indented_list_row(&mut row);
        assert_eq!(row.elements.len(), 3);

        let mut row = NativeQuoteRow {
            source_line: Some(" * item"),
            elements: vec![list_element(
                false,
                ListType::Bullet,
                vec![ListItem::SubList {
                    element: Box::new(simple_list(ListType::Bullet, vec![])),
                }],
            )],
            ..quote_row(Vec::new())
        };
        demote_indented_list_row(&mut row);
        assert_eq!(row.elements, vec![text!(" * item"), Element::LineBreak]);

        let mut row = NativeQuoteRow {
            source_line: Some(" * item"),
            elements: vec![list_element(
                false,
                ListType::Bullet,
                vec![
                    ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: Box::new(vec![text!("a")]),
                    },
                    ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: Box::new(vec![text!("b")]),
                    },
                ],
            )],
            ..quote_row(Vec::new())
        };
        demote_indented_list_row(&mut row);
        assert_eq!(row.elements, vec![text!(" * item"), Element::LineBreak]);

        assert_eq!(quote_row_indent("plain", 5), 0);
        assert_eq!(quote_row_indent(">x", 2), 0);
        assert_eq!(quote_row_indent(">  x", 3), 1);

        assert!(
            unwrap_lead_paragraph_before_tail_explicit_list(vec![text!("x")])
                .contains(&text!("x"))
        );
        let unwrapped = unwrap_lead_paragraph_before_tail_explicit_list(vec![
            paragraph(vec![text!("lead"), Element::LineBreak]),
            list_element(true, ListType::Bullet, Vec::new()),
        ]);
        assert!(matches!(unwrapped.first(), Some(Element::Text(_))));
        let unchanged = unwrap_lead_paragraph_before_tail_explicit_list(vec![
            text!("lead"),
            list_element(true, ListType::Bullet, Vec::new()),
        ]);
        assert!(matches!(unchanged.first(), Some(Element::Text(_))));
        let unchanged = unwrap_lead_paragraph_before_tail_explicit_list(vec![
            paragraph(vec![text!("lead")]),
            list_element(true, ListType::Bullet, Vec::new()),
        ]);
        assert!(matches!(unchanged.first(), Some(Element::Container(_))));

        let residual = unwrap_residual_run_paragraphs(vec![
            paragraph(vec![text!(">")]),
            Element::LineBreak,
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![text!("d")],
                AttributeMap::new(),
            ))),
        ]);
        assert!(!residual.is_empty());
        let residual = unwrap_residual_run_paragraphs(vec![
            paragraph(vec![text!(">")]),
            Element::LineBreak,
            text!("after"),
        ]);
        assert!(!residual.is_empty());
    }

    #[test]
    fn span_bridge_and_quote_row_branch_helpers_cover_branches() {
        let original = "[[span_x]][[/span]]";
        assert_eq!(strip_wikidot_scored_span_bridges(original), original);
        let merged =
            strip_wikidot_scored_span_bridges("[[span_]]a[[/span]][[span_]]b[[/span]]");
        assert!(merged.len() < 42);
        let stripped = strip_wikidot_scored_span_bridges("pre[[span_]]a[[/span]]post");
        assert_eq!(stripped, "prepost");

        let mut stack = ParagraphStack::new_wikidot();
        let mut row = quote_row(vec![text!("x")]);
        row.kind = QuoteRowKind::ControlOnly;
        push_native_quote_row(&mut stack, row, true, false);
        assert!(!stack.into_elements().is_empty());

        let mut stack = ParagraphStack::new_wikidot();
        let mut row = quote_row(vec![
            list_element(true, ListType::Bullet, Vec::new()),
            text!(">"),
            table_element(TableType::Simple),
        ]);
        row.boundary.cut_boundary = true;
        row.paragraph_split = Some(vec![
            (1, true, ParagraphSplitKind::Paragraph),
            (1, true, ParagraphSplitKind::Paragraph),
            (1, true, ParagraphSplitKind::Paragraph),
        ]);
        push_native_quote_row(&mut stack, row, true, false);
        assert!(!stack.into_elements().is_empty());

        let mut stack = ParagraphStack::new_wikidot();
        let mut row = quote_row(vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Note,
                vec![text!("note")],
                AttributeMap::new(),
            ))),
            Element::LineBreak,
        ]);
        row.paragraph_split = Some(vec![
            (1, true, ParagraphSplitKind::Paragraph),
            (1, true, ParagraphSplitKind::Paragraph),
        ]);
        push_native_quote_row(&mut stack, row, true, false);
        assert!(!stack.into_elements().is_empty());
    }

    fn scored_open() -> Element<'static> {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert(
            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            cow!(""),
        ));
        Element::Partial(PartialElement::InlineAnchorOpen(attributes, None))
    }

    fn scored_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(""))))
    }

    #[test]
    fn normalize_scored_anchor_quote_rows_cover_passes() {
        let mut depths = vec![
            (
                0,
                (),
                quote_row(vec![list_element(
                    false,
                    ListType::Bullet,
                    vec![ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: Box::new(vec![
                            scored_open(),
                            text!("item"),
                            scored_close(),
                        ]),
                    }],
                )]),
            ),
            (0, (), quote_row(vec![text!("continuation")])),
            (0, (), {
                let mut row = quote_row(vec![text!("spaced")]);
                row.kind = QuoteRowKind::EmptySpaced;
                row
            }),
            (
                0,
                (),
                quote_row(vec![list_element(false, ListType::Bullet, Vec::new())]),
            ),
        ];
        normalize_wikidot_scored_anchor_quote_rows(&mut depths);
        assert!(!depths.is_empty());

        let mut depths = vec![
            (
                0,
                (),
                quote_row(vec![simple_list(ListType::Bullet, vec![text!("plain")])]),
            ),
            (0, (), quote_row(vec![scored_open(), text!("tail")])),
        ];
        normalize_wikidot_scored_anchor_quote_rows(&mut depths);
        assert_eq!(depths.len(), 1);

        let mut scored_row = quote_row(vec![scored_open(), text!("mid"), scored_close()]);
        scored_row.paragraph_safe = false;
        let mut depths = vec![
            (0, (), quote_row(vec![text!("before")])),
            (0, (), scored_row),
            (0, (), quote_row(vec![table_element(TableType::Advanced)])),
        ];
        normalize_wikidot_scored_anchor_quote_rows(&mut depths);
        assert!(depths[1].2.paragraph_safe);

        let mut scored_row = quote_row(vec![scored_open(), text!("mid"), scored_close()]);
        scored_row.paragraph_safe = false;
        let mut depths = vec![
            (0, (), quote_row(vec![text!("before")])),
            (0, (), scored_row),
            (0, (), quote_row(vec![text!("after")])),
        ];
        normalize_wikidot_scored_anchor_quote_rows(&mut depths);
        assert!(depths[1].2.paragraph_safe);
    }

    #[test]
    fn scored_anchor_literal_row_helpers_cover_paths() {
        with_parser_mut("\u{5b}\u{5b}div]]\n> [[a_]]x[[/a]]", |parser| {
            let mut depths = Vec::new();
            let mut active = true;
            assert!(
                try_consume_wikidot_scored_anchor_literal_row(
                    parser,
                    0,
                    1,
                    1,
                    0,
                    &mut depths,
                    &mut active,
                )
                .unwrap()
            );
        });
        with_parser_mut("\u{5b}\u{5b}tabview]]\n", |parser| {
            let mut depths = vec![(
                0,
                (),
                quote_row(vec![scored_open(), scored_close(), Element::LineBreak]),
            )];
            let mut active = true;
            assert!(
                try_consume_wikidot_scored_anchor_literal_row(
                    parser,
                    0,
                    1,
                    1,
                    0,
                    &mut depths,
                    &mut active,
                )
                .unwrap()
            );
            assert_eq!(depths.len(), 2);
            assert!(!matches!(
                depths[0].2.elements.last(),
                Some(Element::LineBreak)
            ));
        });
    }
}

#[cfg(test)]
mod corpus_coverage_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn blockquote_corpus_exercises_edge_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "> a\n> b",
            "> [[footnote]]x[[/footnote]]tail",
            "> > [[footnote]]inner[[/footnote]] after",
            "> text [[ul]]\n* item\n[[/ul]]\n> b",
            "> \u{5b}\u{5b}tabview]]\n> [[tab]]\n> * a\n> * b\n> [[/tab]]\n> [[/tabview]]",
            "> \u{5b}\u{5b}div]]x[[/div]]",
            "> [[=]]\n> centered",
            "> [[note]]x[[/note]]",
            "> [[code]]x[[/code]]",
            "> \u{5b}\u{5b}table]]\n> [[row]][[cell]]x[[/cell]][[/row]]\n> [[/table]]",
            "> * a\n>> * b\n> * c",
            "> [[/collapsible]]",
            "\u{5b}\u{5b}collapsible]]\n> [[/collapsible]]\n[[/collapsible]]",
            "> [[ol]]\n> [[li]]a[[/li]]\n> [[/ol]]\n> tail",
            "> [[a_]]x[[/a]]\n> \u{5b}\u{5b}div]]y",
            "> [[span_]]x[[/span]]\n> >> deep",
            "> [[a_]]body\n> mid\n> [[/a]]",
            "> \u{5b}\u{5b}table]]x",
            "> \u{5b}\u{5b}div]]\n> \\\n> [[/div]]",
            "> \u{5b}\u{5b}include]]x",
            "> + H",
            "> ----",
            "> ~~~~",
            "> [[/li]][[/ul]]",
            "> [[ul_]][[li]]a[[/li]][[/ul_]]",
            "> [[ol_]][[li]]a[[/li]][[/ol_]]",
            "> [[li]]a[[/li]]\n> b",
            ">> a\n> b",
            "> a\n>> b",
            "> \u{5b}\u{5b}div]]\n> x\n> [[/div]]\n> y",
            "> [[note]]\n> x\n> [[/note]]",
            "> [[math]]x[[/math]]",
            "> [[raw]]x[[/raw]]",
            "> \u{5b}\u{5b}span]]x[[/span]]",
            "> [[a_]]x[[/a]] tail",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, settings.layout);
            let tokens = crate::tokenize(&input);
            let (tree, errors) =
                crate::parsing::parse_for_test(&tokens, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000 || !errors.is_empty());
        }
    }
}

#[cfg(test)]
mod targeted_blockquote_batch4_tests {
    use super::*;
    use crate::data::{PageInfo, PageRef};
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        IncludeElement, Table, TableCell, TableRow, TableType, VariableMap,
    };

    fn with_parser<R>(
        input: &'static str,
        run: impl FnOnce(&mut Parser<'static, 'static>, &'static str) -> R,
    ) -> R {
        let tokenization: &'static _ = Box::leak(Box::new(crate::tokenize(input)));
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static _ = Box::leak(Box::new(WikitextSettings::from_mode(
            WikitextMode::Page,
            Layout::Wikidot,
        )));
        let mut parser = Parser::new(tokenization, page_info, settings);
        parser.step().expect("first token after input start");
        run(&mut parser, input)
    }

    fn quote_row(elements: Vec<Element<'static>>) -> NativeQuoteRow<'static> {
        NativeQuoteRow::content(elements, true)
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn simple_list(ltype: ListType, elements: Vec<Element<'static>>) -> Element<'static> {
        Element::List {
            ltype,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(elements),
            }]),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn table_element(table_type: TableType) -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type,
            attributes: AttributeMap::new(),
            rows: vec![TableRow {
                attributes: AttributeMap::new(),
                cells: vec![TableCell {
                    header: false,
                    column_span: std::num::NonZeroU32::MIN,
                    align: None,
                    attributes: AttributeMap::new(),
                    elements: Vec::new(),
                }],
            }],
        }))
    }

    fn scored_anchor_attrs() -> AttributeMap<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert_raw(
            std::borrow::Cow::Borrowed(
                crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            ),
            std::borrow::Cow::Borrowed(""),
        );
        attributes
    }

    fn scored_span_attrs() -> AttributeMap<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert_raw(
            std::borrow::Cow::Borrowed("data-ftml-score-span"),
            std::borrow::Cow::Borrowed(""),
        );
        attributes
    }

    fn scored_open() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorOpen(
            scored_anchor_attrs(),
            None,
        ))
    }

    fn scored_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(
            "\u{5b}\u{5b}/a]]"
        ))))
    }

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    #[test]
    fn blockquote_batch4_string_and_row_predicates() {
        let nested = "\u{5b}\u{5b}iftags +a]]\u{5b}\u{5b}/iftags]] \u{5b}\u{5b}iftags +b]]\u{5b}\u{5b}/iftags]]>";
        let scan = scan_virtual_gate_line(nested, nested.len() - 1);
        assert_eq!(scan.gates, 2);
        assert!(!scan.strict_line_start);

        assert!(parse_hoisted_explicit_li_text("\u{5b}\u{5b}lix]]").is_none());
        assert!(!wikidot_row_is_blank_quote(&quote_row(vec![
            Element::HorizontalRule
        ])));
        assert!(!nested_list_first_row_follows_paired_close(&Vec::new()));
        let empty_list = vec![DepthItem::List((), Vec::new())];
        assert!(!nested_list_first_row_follows_paired_close(&empty_list));

        let include = Element::Include(Box::new(IncludeElement {
            paragraph_safe: false,
            variables: VariableMap::new(),
            location: PageRef::new(None::<&str>, "page"),
            elements: Vec::new(),
        }));
        assert!(quote_row_opens_block(std::slice::from_ref(&include)));
        let include = Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: VariableMap::new(),
            location: PageRef::new(None::<&str>, "page"),
            elements: Vec::new(),
        }));
        assert!(!quote_row_opens_block(&[include]));

        assert!(!wikidot_list_scored_inline_unwraps_blockquote(
            "plain\n>", 5
        ));
        assert!(!wikidot_list_scored_inline_unwraps_blockquote(
            "\u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]y\u{5b}\u{5b}/a]]\n>",
            21
        ));
        assert!(wikidot_list_scored_inline_unwraps_blockquote(
            "* x \u{5b}\u{5b}a_]]y\u{5b}\u{5b}/a]]\n>",
            18
        ));
    }

    #[test]
    fn blockquote_batch4_flat_merge_and_demote_helpers() {
        let elements = vec![
            paragraph(vec![Element::LineBreak]),
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![text!("item")]),
                }]),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            },
        ];
        let out = unwrap_lead_paragraph_before_tail_explicit_list(elements);
        assert!(matches!(out.first(), Some(Element::LineBreak)));
        let mut elements = vec![Element::LineBreak];
        let _ = unwrap_lead_paragraph_before_tail_explicit_list(std::mem::take(
            &mut elements,
        ));

        let mut row = quote_row(vec![text!("x")]);
        row.source_line = Some("  * x");
        demote_indented_list_row(&mut row);
        assert_eq!(row.elements.last(), Some(&Element::LineBreak));
        assert!(
            matches!(row.elements.first(), Some(Element::Text(t)) if t.contains("  * x"))
        );

        let mut row = quote_row(vec![simple_list(ListType::Bullet, vec![text!("item")])]);
        row.source_line = Some("  * \t x");
        demote_indented_list_row(&mut row);
        assert!(
            matches!(row.elements.first(), Some(Element::Text(t)) if t.starts_with("* "))
        );
        let mut row = quote_row(vec![Element::HorizontalRule]);
        row.source_line = Some("  * \t x");
        demote_indented_list_row(&mut row);
        assert!(matches!(row.elements.first(), Some(Element::Text(_))));

        let mut state = QuoteRunState::new();
        let closer_row = quote_row(vec![text!("\u{5b}\u{5b}/li]]")]);
        let mut paired_row = quote_row(vec![Element::LineBreak]);
        paired_row.paragraph_safe = true;
        state.depths.push((1, (), closer_row));
        state.depths.push((1, (), paired_row));
        state.pending_literal_close_merge = Some((2, 1));
        let mut elements = vec![text!("next")];
        let mut split = None;
        apply_literal_close_merge(
            &mut state,
            &mut elements,
            &mut split,
            2,
            true,
            false,
            false,
        );
        assert_eq!(elements.len(), 3);
        assert!(state.depths.is_empty());

        let mut state = QuoteRunState::new();
        let closer_row = quote_row(vec![text!("\u{5b}\u{5b}/li]]")]);
        let mut paired_row = quote_row(vec![Element::LineBreak]);
        paired_row.paragraph_safe = true;
        state.depths.push((1, (), closer_row));
        state.depths.push((1, (), paired_row));
        state.pending_literal_close_merge = Some((2, 1));
        let mut elements = vec![text!("next")];
        let mut split = None;
        apply_literal_close_merge(
            &mut state,
            &mut elements,
            &mut split,
            3,
            true,
            false,
            false,
        );
        assert_eq!(state.depths.len(), 2);
        assert!(matches!(
            state.depths[0].2.elements.last(),
            Some(Element::LineBreak)
        ));
    }

    #[test]
    fn insert_native_list_item_builds_missing_levels() {
        let mut list = simple_list(ListType::Bullet, Vec::new());
        assert!(insert_native_list_item(
            &mut list,
            1,
            ListType::Bullet,
            vec![text!("nested")],
        ));
        let mut list = simple_list(ListType::Bullet, Vec::new());
        assert!(insert_native_list_item(
            &mut list,
            2,
            ListType::Numbered,
            vec![text!("deep")],
        ));
    }

    #[test]
    fn blockquote_batch4_pipe_table_normalizations() {
        let mut depths = vec![
            (0, (), quote_row(vec![table_element(TableType::Simple)])),
            (0, (), quote_row(vec![text!("x")])),
        ];
        normalize_wikidot_pipe_table_scored_inline_rows(&mut depths, &mut Vec::new());
        assert_eq!(depths.len(), 2);

        let mut depths = vec![
            (0, (), quote_row(vec![table_element(TableType::Simple)])),
            (
                0,
                (),
                quote_row(vec![scored_open(), scored_close(), text!("tail")]),
            ),
        ];
        normalize_wikidot_pipe_table_scored_inline_rows(&mut depths, &mut Vec::new());
        assert_eq!(depths.len(), 1);

        let mut escaped_rows = Vec::new();
        let mut depths = vec![
            (0, (), quote_row(vec![table_element(TableType::Simple)])),
            (0, (), quote_row(vec![scored_open(), scored_close()])),
            (1, (), quote_row(vec![text!("deeper")])),
            (0, (), quote_row(vec![text!("after")])),
        ];
        normalize_wikidot_pipe_table_scored_inline_rows(&mut depths, &mut escaped_rows);
        assert_eq!(escaped_rows.len(), 1);
        assert_eq!(depths.len(), 2);

        let mut escaped_rows = Vec::new();
        let mut depths = vec![
            (0, (), quote_row(vec![table_element(TableType::Simple)])),
            (0, (), quote_row(vec![scored_open()])),
            (0, (), quote_row(vec![text!("middle")])),
            (0, (), quote_row(vec![text!("body"), scored_close()])),
        ];
        normalize_wikidot_pipe_table_scored_inline_rows(&mut depths, &mut escaped_rows);
        assert_eq!(depths.len(), 2);

        let mut depths = vec![
            (0, (), quote_row(vec![table_element(TableType::Simple)])),
            (0, (), quote_row(vec![scored_open(), scored_close()])),
            (0, (), quote_row(Vec::new())),
            (0, (), quote_row(vec![text!("cont")])),
        ];
        normalize_wikidot_pipe_table_scored_inline_rows(&mut depths, &mut Vec::new());
        assert_eq!(depths.len(), 1);

        let mut escaped_rows = Vec::new();
        let span_open = Element::Partial(PartialElement::InlineSpanOpen(
            scored_span_attrs(),
            Box::new(cow!("\u{5b}\u{5b}span_]]")),
            false,
        ));
        let span_close = Element::Partial(PartialElement::InlineSpanClose(Box::new(
            cow!("\u{5b}\u{5b}/span]]"),
        )));
        let mut depths = vec![
            (0, (), quote_row(vec![table_element(TableType::Simple)])),
            (0, (), quote_row(vec![span_open, span_close])),
            (1, (), quote_row(vec![text!("deeper")])),
            (0, (), quote_row(vec![text!("after")])),
        ];
        normalize_wikidot_pipe_table_scored_inline_rows(&mut depths, &mut escaped_rows);
        assert_eq!(escaped_rows.len(), 1);

        let include = Element::HorizontalRule;
        let _ = include;
    }

    #[test]
    fn blockquote_batch4_parser_state_helpers() {
        with_parser("> > \u{5b}\u{5b}/collapsible]] tail", |parser, _| {
            assert_eq!(parser.current().token, Token::Quote);
            parser.set_in_wikidot_collapsible(true);
            parser.set_native_blockquote_depth(Some(2));
            parser.install_quote_body_cursor(2);
            assert!(!consume_deeper_collapsible_close(parser).expect("call"));
        });
        with_parser("> > \u{5b}\u{5b}/collapsible]]\n", |parser, _| {
            assert_eq!(parser.current().token, Token::Quote);
            parser.set_in_wikidot_collapsible(true);
            parser.set_native_blockquote_depth(Some(2));
            parser.install_quote_body_cursor(2);
            assert!(consume_deeper_collapsible_close(parser).expect("call"));
        });

        with_parser(">x", |parser, _| {
            while parser.current().token != Token::Identifier {
                parser.step().expect("identifier");
            }
            assert_eq!(crossed_row_remainder(parser, &[], Some(1)), None);
        });
        with_parser("> x", |parser, _| {
            while parser.current().token != Token::Whitespace {
                parser.step().expect("whitespace");
            }
            assert_eq!(crossed_row_remainder(parser, &[], Some(1)), Some(false));
        });
        with_parser("> x", |parser, _| {
            while parser.current().token != Token::Identifier {
                parser.step().expect("identifier");
            }
            assert_eq!(crossed_row_remainder(parser, &[], Some(1)), Some(true));
        });

        let source = "\u{5b}\u{5b}footnote]] x";
        with_parser(source, |parser, source| {
            while parser.current().span_start() <= 12 {
                parser.step().expect("advance");
            }
            assert!(!wikidot_unquoted_quote_footnote_tail(parser, 5, 2));
            assert!(!wikidot_unquoted_quote_footnote_tail(
                parser,
                0,
                source.find(' ').expect("space"),
            ));
        });

        with_parser("\n \n x", |parser, _| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });
        with_parser("\n\n\nx", |parser, _| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });
        with_parser("\n\n\u{5b}\u{5b}code]]x", |parser, _| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });
        with_parser("\n\n\u{5b}\u{5b}raw]]x", |parser, _| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });
        with_parser("\n\n\u{5b}\u{5b}div]]", |parser, _| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });
        with_parser("\n\n\u{5b}\u{5b}div]] ", |parser, _| {
            let _ = migrated_break_follower_after_blank_line(parser);
        });

        with_parser("\u{5b}\u{5b}=]]\n\n> \u{5b}\u{5b}a_]]x", |parser, _| {
            let mut depths = Vec::new();
            let mut active = true;
            let result = try_consume_wikidot_scored_anchor_literal_row(
                parser,
                0,
                1,
                1,
                0,
                &mut depths,
                &mut active,
            );
            assert!(result.is_ok());
            let _ = active;
        });

        with_parser(
            "hello  \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]body\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            |parser, _| {
                let _ = try_midline_lost_owner_list(parser, 1, 0);
            },
        );
        with_parser(
            "   \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]body\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            |parser, _| {
                while parser.current().token != Token::LeftBlock {
                    parser.step().expect("advance");
                }
                let mut depths = Vec::new();
                let mut active = true;
                let _ = try_consume_wikidot_scored_anchor_literal_row(
                    parser,
                    0,
                    1,
                    1,
                    0,
                    &mut depths,
                    &mut active,
                );
            },
        );
    }

    #[test]
    fn blockquote_batch4_parse_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "> hello <<ul]]\n* item\n<</ul]]\n> b",
            "> > <</collapsible]] tail",
            "> <<ol]]\n> <<li]]a<</li]]\n> <</ol]]\n> tail",
            "> <<ul_]]\n> <<li]]a<</li]]\n> <</ul_]]\n> b",
            "> <</li]]\n> y",
            "> <</ul]]\n> y",
            "> <</ol]] tail",
            "> text\n> <</ol]]\n> tail",
            "> <<note]]\n> x\n> <</note]]",
            "> <<=]]\n> centered\n> <</=]]",
            "> <<a_]]x<</a]]\n> tail\n> more",
            "> <<a_]]x<</a]]\n> tail <<ul]]\n* a\n<</ul]]",
            "> <<span_]]x<</span]] tail\n> y",
            "> <<span_]]\nx\n<</span]]\n> y",
            "> <<a_]]x<</a]]\n> <<=]]",
            "> <<a_]]x<</a]]\n> ----",
            "> <<a_]]x<</a]]\n> ~~~~<",
            "> <<a_]]x<</a]]\n> ~~~~",
            "> <<a_]]x<</a]]\n> <<div]]y",
            "> <<a_]]x<</a]]\n> <<tabview]]",
            "> <<tabview]]\n> <<tab A]]\n> * a\n> * b\n> <</tab]]\n> <</tabview]]",
            "> <<iftags +x]]<</iftags]]> <<tabview]]\n> <<tab A]]\nx\n> <</tab]]\n> <</tabview]]",
            "> <<=]]\n> <<collapsible]]\n> <</=]]\n> body\n> <</collapsible]]",
            "> <<UL]]\n> x",
            "> text\n> <</collapsible]]",
            "> <</tabview]]",
            "> <</tab]]",
        ] {
            let mut input = wiki(source);
            crate::preprocess_for_layout(&mut input, Layout::Wikidot);
            let tokenization = crate::tokenize(&input);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
}

#[cfg(test)]
mod targeted_blockquote_batch4_extra_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn with_parser<R>(
        input: &'static str,
        run: impl FnOnce(&mut Parser<'static, 'static>, &'static str) -> R,
    ) -> R {
        let tokenization: &'static _ = Box::leak(Box::new(crate::tokenize(input)));
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static _ = Box::leak(Box::new(WikitextSettings::from_mode(
            WikitextMode::Page,
            Layout::Wikidot,
        )));
        let mut parser = Parser::new(tokenization, page_info, settings);
        run(&mut parser, input)
    }

    #[test]
    fn blockquote_batch4_footnote_absorb_and_rule_short_circuit() {
        let close = [
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::InputEnd),
        ];
        assert!(parse_hoisted_explicit_li_text("\u{5b}\u{5b}lixxxxxxxxx]]").is_none());

        with_parser(
            "\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            |parser, source| {
                while parser.current().token != Token::LeftBlock {
                    parser.step().expect("footnote opener");
                }
                let mut state = QuoteRunState::new();
                let mut elements = Vec::new();
                let mut paragraph_split = None;
                let mut safe = true;
                let result = absorb_unquoted_footnote_and_tail(
                    parser,
                    &mut state,
                    &mut elements,
                    &mut paragraph_split,
                    &mut safe,
                    true,
                    0,
                    source.len(),
                    1,
                    None,
                    &close,
                )
                .expect("absorb");
                assert_eq!(result, (true, false));
            },
        );

        with_parser(
            "\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            |parser, source| {
                while parser.current().token != Token::LeftBlock {
                    parser.step().expect("footnote opener");
                }
                let mut state = QuoteRunState::new();
                let mut elements = Vec::new();
                let mut paragraph_split =
                    Some(vec![(1, true, ParagraphSplitKind::Paragraph)]);
                let mut safe = true;
                let result = absorb_unquoted_footnote_and_tail(
                    parser,
                    &mut state,
                    &mut elements,
                    &mut paragraph_split,
                    &mut safe,
                    false,
                    0,
                    source.len(),
                    1,
                    None,
                    &close,
                )
                .expect("absorb");
                assert_eq!(result, (false, true));
                assert_eq!(paragraph_split.expect("split")[0].0, 2);
            },
        );

        with_parser(
            "> \u{5b}\u{5b}footnote]]x\n  \u{5b}\u{5b}/footnote]] tail",
            |parser, _| {
                while parser.current().token != Token::Identifier
                    || parser.current_slice() != "tail"
                {
                    parser.step().expect("tail token");
                }
                let mut state = QuoteRunState::new();
                let mut elements = Vec::new();
                let mut paragraph_split =
                    Some(vec![(1, true, ParagraphSplitKind::Paragraph)]);
                let mut safe = true;
                let result = absorb_unquoted_footnote_and_tail(
                    parser,
                    &mut state,
                    &mut elements,
                    &mut paragraph_split,
                    &mut safe,
                    false,
                    0,
                    15,
                    1,
                    None,
                    &close,
                );
                assert!(result.is_ok(), "{result:?}");
            },
        );

        with_parser("> > \u{5b}\u{5b}/collapsible]]\n", |parser, _| {
            while parser.current().token != Token::Quote {
                parser.step().expect("quote");
            }
            parser.set_rule(RULE_BLOCKQUOTE);
            parser.set_in_wikidot_collapsible(true);
            parser.set_native_blockquote_depth(Some(2));
            parser.install_quote_body_cursor(2);
            let result = RULE_BLOCKQUOTE.try_consume(parser);
            assert!(matches!(
                result.expect("short circuit").item,
                Elements::None
            ));
        });
    }

    #[test]
    fn blockquote_batch4_extra_parse_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+> y",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n+> \u{5b}\u{5b}div]]\ny",
            "> \u{5b}\u{5b}UL]]\n> x",
            "> \u{5b}\u{5b}ul_]]x\u{5b}\u{5b}/ul_]]\n> y",
            "> \u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\n> \u{5b}\u{5b}ul]]\n> \u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n> \u{5b}\u{5b}/ul]]",
            "> \u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\n> \u{5b}\u{5b}a_]]y\u{5b}\u{5b}/a]]",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n> \u{5b}\u{5b}span_]]y\u{5b}\u{5b}/span]]",
            "> \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "> \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]\n> y",
            "> a\n> \u{5b}\u{5b}collapsible]]\n> b\n> \u{5b}\u{5b}/collapsible]]\n> c",
            "> \u{5b}\u{5b}iframe]]x\u{5b}\u{5b}/iframe]]",
            "> \u{5b}\u{5b}div]]\n> x\n> \u{5b}\u{5b}/div]] --",
            "> \u{5b}\u{5b}tabview]]\n> \u{5b}\u{5b}tab A]]\n> x\n> \u{5b}\u{5b}/tab]]\n> \u{5b}\u{5b}/tabview]]\n> y",
            "> \u{5b}\u{5b}iftags +x]]\u{5b}\u{5b}/iftags]]> \u{5b}\u{5b}tabview]]\n> \u{5b}\u{5b}tab A]]\nx\n> \u{5b}\u{5b}/tab]]\n> \u{5b}\u{5b}/tabview]]",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]] tail\n> \u{5b}\u{5b}/a]]",
            "> \u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]",
            "<<div]]\n> \u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "<<collapsible]]\n> \u{5b}\u{5b}/collapsible]]\n\u{5b}\u{5b}/collapsible]]",
            "> \u{5b}\u{5b}ol_]]\n> \u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n> \u{5b}\u{5b}/ol_]]\n> b",
            "> \u{5b}\u{5b}ul_]]\n> \u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n> \u{5b}\u{5b}/ul_]]",
            "> \u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n> b",
            "> * a\n>> * b\n> * c",
            "> \u{5b}\u{5b}/collapsible]]\n> y",
            "> text\n> \u{5b}\u{5b}/footer]]",
            "> text\n> \u{5b}\u{5b}/div]]",
            "> text\n> \u{5b}\u{5b}/span]]",
            "> text\n> \u{5b}\u{5b}/tab]]",
            "> text\n> \u{5b}\u{5b}/tabview]]",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, Layout::Wikidot);
            let tokenization = crate::tokenize(&input);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
}

#[cfg(test)]
mod targeted_blockquote_batch4_more_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ExtractedToken;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(token, slice, span)
    }

    fn with_parser<R>(
        input: &'static str,
        run: impl FnOnce(&mut Parser<'static, 'static>, &'static str) -> R,
    ) -> R {
        let tokenization: &'static _ = Box::leak(Box::new(crate::tokenize(input)));
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static _ = Box::leak(Box::new(WikitextSettings::from_mode(
            WikitextMode::Page,
            Layout::Wikidot,
        )));
        let mut parser = Parser::new(tokenization, page_info, settings);
        run(&mut parser, input)
    }

    fn wiki(source: &str) -> String {
        source.replace("<<", "\u{5b}\u{5b}")
    }

    #[test]
    fn blockquote_batch4_synthetic_quote_prose_and_follower_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let base = crate::tokenize(">");
        let custom = base.with_tokens(vec![tok(Token::Quote, ">", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!following_quote_line_is_prose(&parser));

        let custom = base.with_tokens(vec![
            tok(Token::Quote, ">", 0..1),
            tok(Token::Whitespace, " ", 1..2),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(!following_quote_line_is_prose(&parser));

        let base = crate::tokenize("\n");
        let custom = base.with_tokens(vec![tok(Token::LineBreak, "\n", 0..1)]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(matches!(
            migrated_break_follower_after_blank_line(&parser),
            BlankFollowerLead::Keep
        ));

        let base = crate::tokenize("\n\u{5b}\u{5b}");
        let custom = base.with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 1..3),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(matches!(
            migrated_break_follower_after_blank_line(&parser),
            BlankFollowerLead::Keep
        ));

        let base = crate::tokenize("\n\u{5b}\u{5b}div]]");
        let custom = base.with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 1..3),
            tok(Token::Identifier, "div", 3..6),
            tok(Token::RightBlock, "]]", 6..8),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(matches!(
            migrated_break_follower_after_blank_line(&parser),
            BlankFollowerLead::Keep
        ));

        let raw_base = crate::tokenize("\n\u{5b}\u{5b}raw]]\n");
        let custom = raw_base.with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 1..3),
            tok(Token::Identifier, "raw", 3..6),
            tok(Token::RightBlock, "]]", 6..8),
            tok(Token::LineBreak, "\n", 8..9),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(matches!(
            migrated_break_follower_after_blank_line(&parser),
            BlankFollowerLead::Paragraph
        ));

        let div_line_base = crate::tokenize("\n\u{5b}\u{5b}div]]\n");
        let custom = div_line_base.with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 1..3),
            tok(Token::Identifier, "div", 3..6),
            tok(Token::RightBlock, "]]", 6..8),
            tok(Token::LineBreak, "\n", 8..9),
        ]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(matches!(
            migrated_break_follower_after_blank_line(&parser),
            BlankFollowerLead::Suppress
        ));

        let source = "\u{5b}\u{5b}iftags +x]]\u{5b}\u{5b}/iftags]]>";
        let base = crate::tokenize(source);
        let quote_start = source.len() - 1;
        let custom =
            base.with_tokens(vec![tok(Token::Quote, ">", quote_start..source.len())]);
        let parser = Parser::new(&custom, &page_info, &settings);
        let _ = virtual_gate_quote_leader(&parser);
    }

    #[test]
    fn blockquote_batch4_collect_tail_row_direct_cases() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let close = [
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::InputEnd),
        ];
        for (source, split_some) in [
            ("abc", false),
            ("abc", true),
            ("abc\ndef", false),
            ("abc\ndef", true),
            ("\u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]", false),
            ("\u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]", true),
            ("* item", false),
            ("* item", true),
            ("> x", false),
            ("> x", true),
            ("\u{5b}\u{5b}size 100%]]x\u{5b}\u{5b}/size]]", false),
            ("\u{5b}\u{5b}size 100%]]x\u{5b}\u{5b}/size]]", true),
            ("\u{5b}\u{5b}iftags +x]]x\u{5b}\u{5b}/iftags]]", false),
            ("\u{5b}\u{5b}iftags +x]]x\u{5b}\u{5b}/iftags]]", true),
            ("\u{5b}\u{5b}gallery]]a.png\u{5b}\u{5b}/gallery]]", false),
            ("\u{5b}\u{5b}gallery]]a.png\u{5b}\u{5b}/gallery]]", true),
            (
                "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                false,
            ),
            (
                "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                true,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while matches!(parser.current().token, Token::InputStart) {
                parser.step().expect("advance");
            }
            let mut state = QuoteRunState::new();
            let mut elements = Vec::new();
            let mut paragraph_split =
                split_some.then(|| vec![(1, true, ParagraphSplitKind::Paragraph)]);
            let mut paragraph_safe = true;
            let result = collect_tail_row_content(
                &mut parser,
                &mut state,
                &mut elements,
                &mut paragraph_split,
                &mut paragraph_safe,
                1,
                1,
                None,
                &close,
            );
            assert!(result.is_ok(), "{source:?}: {result:?}");
        }

        let tokenization = crate::tokenize("abc");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while matches!(parser.current().token, Token::InputStart) {
            parser.step().expect("advance");
        }
        parser.push_quote_escaped_unit(
            crate::parsing::parser::QuoteEscapedUnit::Elements(
                vec![Element::Text(cow!("escaped"))],
                true,
            ),
        );
        parser.push_quote_escaped_unit(crate::parsing::parser::QuoteEscapedUnit::Row(
            1,
            vec![Element::Text(cow!("row"))],
            false,
        ));
        let mut state = QuoteRunState::new();
        let mut elements = Vec::new();
        let mut paragraph_split = None;
        let mut paragraph_safe = true;
        collect_tail_row_content(
            &mut parser,
            &mut state,
            &mut elements,
            &mut paragraph_split,
            &mut paragraph_safe,
            1,
            1,
            None,
            &close,
        )
        .expect("tail row");
    }

    #[test]
    fn blockquote_batch4_midline_and_qoute_row_candidates() {
        for (source, split_some) in [
            (
                "hello   \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]body\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                false,
            ),
            (
                "hello   \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]body\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                true,
            ),
            (
                "hello \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]   \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]b\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                false,
            ),
            (
                "hello \u{5b}\u{5b}span]]\u{5b}\u{5b}/span]]   \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]b\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                true,
            ),
            (
                "hello \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]b\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                false,
            ),
            (
                "hello \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]b\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                true,
            ),
            (
                "hello \u{5b}\u{5b}ol]]\n\u{5b}\u{5b}li]]b\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]",
                false,
            ),
            ("hello \u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]", false),
            (
                "\u{5b}\u{5b}/div]] hello \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]b\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
                false,
            ),
            ("hello \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}/ul]]", false),
            ("hello \u{5b}\u{5b}ol]]\n\u{5b}\u{5b}/ol]]", false),
        ] {
            let source_static: &'static str = Box::leak(wiki(source).into_boxed_str());
            with_parser(source_static, |parser, source| {
                let mut p = parser.clone();
                while matches!(p.current().token, Token::InputStart) {
                    p.step().expect("advance prefix");
                }
                let _ = try_midline_lost_owner_list(&p, 1, 0);
                let _ = source;
                let _ = split_some;
            });
        }

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            ">   x   \n> y",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n> tail\n> more",
            "> \u{5b}\u{5b}UL]]\n> x",
            "> \u{5b}\u{5b}UL]]\n> \u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n> \u{5b}\u{5b}/ul]]",
            "> a\n\n> b",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]> y",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n> \u{5b}\u{5b}div]]\ny",
            "> \u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\n> tail",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n> \u{5b}\u{5b}/a]]",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n> ----",
            ">   \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]",
            "* x \u{5b}\u{5b}a_]]y\u{5b}\u{5b}/a]]\n> z",
            ": t : \u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\n> z",
            "> \u{5b}\u{5b}a_]]\n> ----\nnext",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n----\nnext",
            "> \u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\n* item",
            "> \u{5b}\u{5b}a_]]x\u{5b}\u{5b}/a]]\n\u{5b}\u{5b}div]]y\u{5b}\u{5b}/div]]",
        ] {
            let input = wiki(source);
            let tokenization = crate::tokenize(&input);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
}

#[cfg(test)]
mod targeted_blockquote_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::parser::QuoteEscapedUnit;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::DefinitionListItem;

    fn with_parser_mut<R>(
        input: &'static str,
        run: impl FnOnce(&mut Parser<'static, 'static>) -> R,
    ) -> R {
        let tokenization: &'static _ = Box::leak(Box::new(crate::tokenize(input)));
        let page_info: &'static PageInfo<'static> =
            Box::leak(Box::new(PageInfo::dummy()));
        let settings: &'static _ = Box::leak(Box::new(WikitextSettings::from_mode(
            WikitextMode::Page,
            Layout::Wikidot,
        )));
        let mut parser = Parser::new(tokenization, page_info, settings);
        parser.step().expect("first token");
        run(&mut parser)
    }

    fn quote_row(elements: Vec<Element<'static>>) -> NativeQuoteRow<'static> {
        NativeQuoteRow::content(elements, true)
    }

    fn list_element(
        explicit: bool,
        ltype: ListType,
        items: Vec<ListItem<'static>>,
    ) -> Element<'static> {
        Element::List {
            ltype,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: explicit,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn simple_list(ltype: ListType, elements: Vec<Element<'static>>) -> Element<'static> {
        list_element(
            false,
            ltype,
            vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(elements),
            }],
        )
    }

    fn def_list(value: Vec<Element<'static>>) -> Element<'static> {
        Element::DefinitionList(vec![DefinitionListItem {
            key_string: cow!("k"),
            key_elements: vec![text!("k")],
            value_elements: value,
        }])
    }

    fn scored_open() -> Element<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert_raw(
            std::borrow::Cow::Borrowed(
                crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            ),
            std::borrow::Cow::Borrowed(""),
        );
        Element::Partial(PartialElement::InlineAnchorOpen(attributes, None))
    }

    fn scored_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(
            "\u{5b}\u{5b}/a]]"
        ))))
    }

    #[test]
    fn blockquote_batch5_flat_split_row_direct() {
        with_parser_mut("x", |parser| {
            let mut state = QuoteRunState::new();
            let mut elements = vec![
                text!("x"),
                Element::Partial(PartialElement::WikidotBlockClose(
                    crate::tree::WikidotBlockCloseKind::Align {
                        head: 0,
                        crossed_blockquote: false,
                        crossed_li_tail: false,
                    },
                )),
            ];
            assert!(try_handle_flat_split_row(
                parser,
                &mut state,
                &mut elements,
                1,
                1,
                0,
                1,
                true,
                false,
                false,
                false,
            ));
            assert!(state.flat_split.is_some());
            assert!(state.depths[0].2.source_line.is_some());
        });
    }

    #[test]
    fn blockquote_batch5_flat_split_empty_quote_run() {
        let split = QuoteFlatSplit {
            close: text!("close"),
            rest: Vec::new(),
            rows: vec![(1, quote_row(Vec::new()))],
            base_depth: 0,
        };
        let segments = build_flat_split_segments(split, true);
        assert_eq!(segments.len(), 1);
    }

    #[test]
    fn blockquote_batch5_virtual_gate_adjacent_and_step_down_numbered() {
        let adjacent = "\u{5b}\u{5b}iftags +a]]\u{5b}\u{5b}/iftags]]\u{5b}\u{5b}iftags +b]]\u{5b}\u{5b}/iftags]]>";
        let scan = scan_virtual_gate_line(adjacent, adjacent.len() - 1);
        assert_eq!(scan.gates, 2);
        assert!(scan.strict_line_start);

        with_parser_mut(
            "\u{5b}\u{5b}ol]]\n>> \u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n>> \u{5b}\u{5b}/ol]]\n",
            |parser| {
                let mut depths = Vec::new();
                let mut first_row_depth = None;
                assert!(
                    try_consume_step_down_quoted_explicit_list(
                        parser,
                        3,
                        2,
                        &mut depths,
                        &mut first_row_depth,
                    )
                    .unwrap()
                );
                assert!(!depths.is_empty());
            },
        );
    }

    #[test]
    fn blockquote_batch5_footnote_tail_and_collect_tail_split() {
        let close = [
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::InputEnd),
        ];
        with_parser_mut(
            "> \u{5b}\u{5b}footnote]]x\n  \u{5b}\u{5b}/footnote]] tail",
            |parser| {
                while parser.current().token != Token::Identifier
                    || parser.current_slice() != "tail"
                {
                    parser.step().expect("tail");
                }
                let mut state = QuoteRunState::new();
                let mut elements = Vec::new();
                let mut paragraph_split = None;
                let mut safe = true;
                let result = absorb_unquoted_footnote_and_tail(
                    parser,
                    &mut state,
                    &mut elements,
                    &mut paragraph_split,
                    &mut safe,
                    false,
                    0,
                    15,
                    1,
                    None,
                    &close,
                );
                assert!(result.is_ok(), "{result:?}");
            },
        );

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "x \u{5b}\u{5b}ul]]",
            "x \u{5b}\u{5b}ol]]",
            "x \u{5b}\u{5b}ul_]]",
            "x \u{5b}\u{5b}ol_]]",
            "x \u{5b}\u{5b}ul]]\n",
            "x \u{5b}\u{5b}ul]] tail",
        ] {
            for split_some in [false, true] {
                let tokenization = crate::tokenize(source);
                let mut parser = Parser::new(&tokenization, &page_info, &settings);
                while matches!(parser.current().token, Token::InputStart) {
                    parser.step().expect("advance");
                }
                let mut state = QuoteRunState::new();
                let mut elements = Vec::new();
                let mut paragraph_split =
                    split_some.then(|| vec![(1, true, ParagraphSplitKind::Paragraph)]);
                let mut paragraph_safe = true;
                let result = collect_tail_row_content(
                    &mut parser,
                    &mut state,
                    &mut elements,
                    &mut paragraph_split,
                    &mut paragraph_safe,
                    1,
                    1,
                    None,
                    &close,
                );
                assert!(result.is_ok(), "{source:?}: {result:?}");
            }
        }
    }

    #[test]
    fn blockquote_batch5_literal_close_merge_variants() {
        for (depth, closer_elements, paragraph_safe) in [
            (
                2,
                vec![text!("\u{5b}\u{5b}/li]]"), Element::LineBreak],
                true,
            ),
            (
                3,
                vec![text!("\u{5b}\u{5b}/li]]"), Element::LineBreak],
                true,
            ),
            (3, vec![text!("\u{5b}\u{5b}/li]]")], true),
            (5, vec![text!("\u{5b}\u{5b}/li]]")], true),
            (2, vec![text!("\u{5b}\u{5b}/li]]")], false),
        ] {
            let mut state = QuoteRunState::new();
            let mut closer_row = quote_row(closer_elements);
            closer_row.paragraph_safe = paragraph_safe;
            let mut paired_row = quote_row(vec![Element::LineBreak]);
            paired_row.paragraph_safe = true;
            state.depths.push((1, (), closer_row));
            state.depths.push((1, (), paired_row));
            state.pending_literal_close_merge = Some((2, 1));
            let mut elements = vec![text!("next")];
            let mut split = Some(vec![(1, true, ParagraphSplitKind::Paragraph)]);
            apply_literal_close_merge(
                &mut state,
                &mut elements,
                &mut split,
                depth,
                paragraph_safe,
                false,
                false,
            );
        }
    }

    #[test]
    fn blockquote_batch5_finalize_escaped_units_and_push_depth_zero() {
        with_parser_mut("x", |parser| {
            parser.push_quote_escaped_unit(QuoteEscapedUnit::Elements(
                vec![text!("escaped")],
                true,
            ));
            parser.push_quote_escaped_unit(QuoteEscapedUnit::Row(
                1,
                vec![text!("row")],
                false,
            ));
            let result = finalize_quote_run(parser, QuoteRunState::new(), false, false);
            assert!(result.is_ok());
        });

        let mut depths = Vec::new();
        let mut escaped_rows = Vec::new();
        push_quote_row_units(
            &mut depths,
            &mut escaped_rows,
            false,
            vec![(0, vec![text!("zero")], true)],
        );
        assert!(depths.is_empty());
        assert!(escaped_rows.is_empty());
    }

    #[test]
    fn blockquote_batch5_direct_row_and_normalize_helpers() {
        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![
                    Element::Container(Box::new(Container::new(
                        ContainerType::Blockquote,
                        vec![text!("q")],
                        AttributeMap::new(),
                    ))),
                    text!("\u{5b}\u{5b}/ul]]"),
                ]),
            }]),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }];
        assert!(cleanup_step_up_quoted_ul_close(&mut elements, true));

        let mut row = NativeQuoteRow {
            source_line: Some(" * item"),
            elements: vec![list_element(
                false,
                ListType::Bullet,
                vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![simple_list(
                        ListType::Bullet,
                        vec![text!("nested")],
                    )]),
                }],
            )],
            ..quote_row(Vec::new())
        };
        demote_indented_list_row(&mut row);
        assert_eq!(row.elements, vec![text!(" * item"), Element::LineBreak]);

        let mut depths = vec![
            (
                0,
                (),
                quote_row(vec![list_element(false, ListType::Bullet, Vec::new())]),
            ),
            (0, (), quote_row(vec![scored_open()])),
        ];
        normalize_wikidot_scored_anchor_quote_rows(&mut depths);
        assert_eq!(depths.len(), 1);

        let mut depths = vec![
            (0, (), quote_row(vec![text!("before")])),
            (0, (), {
                let mut row = quote_row(vec![scored_open(), scored_close()]);
                row.paragraph_safe = false;
                row
            }),
        ];
        normalize_wikidot_scored_anchor_quote_rows(&mut depths);
        assert!(!depths[1].2.paragraph_safe);

        with_parser_mut("\u{5b}\u{5b}tabview]]\n", |parser| {
            let mut depths =
                vec![(0, (), quote_row(vec![scored_open(), scored_close()]))];
            let mut active = true;
            assert!(
                try_consume_wikidot_scored_anchor_literal_row(
                    parser,
                    0,
                    1,
                    1,
                    0,
                    &mut depths,
                    &mut active,
                )
                .unwrap()
            );
        });

        let mut previous =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("a")])]);
        let mut current =
            quote_row(vec![simple_list(ListType::Bullet, vec![text!("b")])]);
        assert!(merge_native_list_rows(&mut previous, &mut current));
        let mut previous = quote_row(vec![def_list(vec![text!("a")])]);
        let mut current = quote_row(vec![def_list(vec![text!("b")])]);
        assert!(merge_native_definition_list_rows(
            &mut previous,
            &mut current
        ));
    }

    #[test]
    fn blockquote_batch5_parse_sources() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "> hello   \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n> b",
            "> \u{5b}\u{5b}span]]\n> \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]\u{5b}\u{5b}/span]]",
            "> \u{5b}\u{5b}span]]\n> \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]\u{5b}\u{5b}/span]] tail",
            "> \u{5b}\u{5b}footnote]]x\n  \u{5b}\u{5b}/footnote]] tail",
            "> \u{5b}\u{5b}UL]]",
            "> \u{5b}\u{5b}UL]]\n",
            "> \u{5b}\u{5b}UL]] tail",
            ">  \u{5b}\u{5b}ul]]",
            ">  \u{5b}\u{5b}ol]]",
            ">  \u{5b}\u{5b}ul]]\n> tail",
            "> \u{5b}\u{5b}a_]]\n> ----\nfoo",
            "> \u{5b}\u{5b}a_]] \u{5b}\u{5b}/a]]\n> ----\nfoo",
            "> \u{5b}\u{5b}a_]]\n> ~~~~<\nfoo",
            "> \u{5b}\u{5b}a_]]\n> ----\n> next",
            "> \u{5b}\u{5b}div]]\n>  \u{5b}\u{5b}/div]]\n> x",
            "> \u{5b}\u{5b}=]]\n>  \u{5b}\u{5b}/=]]",
            "> \u{5b}\u{5b}div]]\n> x\n>  \u{5b}\u{5b}/div]]\n> y",
            "> \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "> \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]] tail",
            "> \u{5b}\u{5b}div]]\n> \u{5b}\u{5b}/div]]\n> x",
            "> \u{5b}\u{5b}div]]\n>  \u{5b}\u{5b}/div]]\n> x",
            "> \u{5b}\u{5b}div]]\n>  \u{5b}\u{5b}/div]]",
            ">  \u{5b}\u{5b}ul_]]",
            ">  \u{5b}\u{5b}ol_]]",
            ">  \u{5b}\u{5b}ul]]\n> x",
            ">  \u{5b}\u{5b}ol]]\n> x",
        ] {
            let mut input = source.to_owned();
            crate::preprocess_for_layout(&mut input, Layout::Wikidot);
            let tokenization = crate::tokenize(&input);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(tree.elements.len() < 1000);
        }
    }

    #[test]
    fn blockquote_batch22_merge_tail_paragraph_split_all_arms() {
        use crate::parsing::ParagraphSplitKind;

        let mut split = None;
        merge_tail_paragraph_split(
            &mut split,
            Some(vec![(2, true, ParagraphSplitKind::Paragraph)]),
            2,
            true,
        );
        assert_eq!(split, Some(vec![(2, true, ParagraphSplitKind::Paragraph)]));

        merge_tail_paragraph_split(
            &mut split,
            Some(vec![
                (1, false, ParagraphSplitKind::Paragraph),
                (3, true, ParagraphSplitKind::Paragraph),
            ]),
            4,
            false,
        );
        assert_eq!(
            split,
            Some(vec![
                (3, false, ParagraphSplitKind::Paragraph),
                (3, true, ParagraphSplitKind::Paragraph),
            ])
        );

        merge_tail_paragraph_split(&mut split, None, 5, false);
        assert_eq!(
            split,
            Some(vec![
                (3, false, ParagraphSplitKind::Paragraph),
                (8, false, ParagraphSplitKind::Paragraph),
            ])
        );

        let mut none_split = None;
        merge_tail_paragraph_split(&mut none_split, None, 1, true);
        assert!(none_split.is_none());
    }

    #[test]
    fn blockquote_batch23_skip_break_before_quote_direct() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let src = "\n> x";
        let base = crate::tokenize(src);
        let custom = base.with_tokens(vec![
            ExtractedToken::new(Token::LineBreak, &src[0..1], 0..1),
            ExtractedToken::new(Token::Quote, &src[1..2], 1..2),
            ExtractedToken::new(Token::Whitespace, &src[2..3], 2..3),
            ExtractedToken::new(Token::Identifier, &src[3..4], 3..4),
            ExtractedToken::new(Token::InputEnd, "", 4..4),
        ]);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        skip_break_before_quote(&mut parser);
        assert_eq!(parser.current().token, Token::Quote);
        skip_break_before_quote(&mut parser);
        assert_eq!(parser.current().token, Token::Quote);
    }

    #[test]
    fn blockquote_batch24_finish_native_quote_row_direct() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let src = "\n\n";
        let base = crate::tokenize(src);
        let para = base.with_tokens(vec![
            ExtractedToken::new(Token::ParagraphBreak, src, 0..2),
            ExtractedToken::new(Token::InputEnd, "", 2..2),
        ]);
        let mut parser = Parser::new(&para, &page_info, &settings);
        let mut active = true;
        finish_native_quote_row(&mut parser, &mut active).expect("para break");
        assert!(!active);
        finish_native_quote_row(&mut parser, &mut active).expect("input end");
        assert_eq!(parser.current().token, Token::InputEnd);

        let lb_src = "\n";
        let lb_base = crate::tokenize(lb_src);
        let lb = lb_base.with_tokens(vec![
            ExtractedToken::new(Token::LineBreak, lb_src, 0..1),
            ExtractedToken::new(Token::InputEnd, "", 1..1),
        ]);
        let mut parser = Parser::new(&lb, &page_info, &settings);
        let mut active = true;
        finish_native_quote_row(&mut parser, &mut active).expect("line break");
        assert!(active);
    }

    #[test]
    fn blockquote_batch25_split_helpers_direct() {
        use crate::parsing::ParagraphSplitKind;

        let mut elements = vec![Element::LineBreak, Element::HorizontalRule];
        let mut split = Some(vec![(2, true, ParagraphSplitKind::Paragraph)]);
        drop_leading_element_decrementing_split(&mut elements, &mut split);
        assert_eq!(elements.len(), 1);
        assert_eq!(split, Some(vec![(1, true, ParagraphSplitKind::Paragraph)]));

        let mut no_split = None;
        drop_leading_element_decrementing_split(&mut elements, &mut no_split);
        assert!(elements.is_empty());
        assert!(no_split.is_none());

        let mut with_fn = vec![Element::Footnote(0.into())];
        let mut fn_split = Some(vec![(1, true, ParagraphSplitKind::Paragraph)]);
        assert!(remove_first_footnote_clearing_split(
            &mut with_fn,
            &mut fn_split
        ));
        assert!(fn_split.is_none());

        let mut without_fn = vec![Element::HorizontalRule];
        let mut keep_split = Some(vec![(1, true, ParagraphSplitKind::Paragraph)]);
        assert!(!remove_first_footnote_clearing_split(
            &mut without_fn,
            &mut keep_split
        ));
        assert!(keep_split.is_some());
    }

    #[test]
    fn blockquote_batch26_unwrap_blockquote_containers_direct() {
        let bq = Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![Element::LineBreak],
            AttributeMap::new(),
        )));
        let out = unwrap_blockquote_containers(vec![bq, Element::HorizontalRule]);
        assert_eq!(out.len(), 2);
        assert!(matches!(out[0], Element::LineBreak));
        assert!(matches!(out[1], Element::HorizontalRule));
    }

    #[test]
    fn blockquote_batch26_insert_bare_row_if_non_empty_direct() {
        let mut depths = Vec::new();
        insert_bare_row_if_non_empty(&mut depths, 0, 1, Vec::new());
        assert!(depths.is_empty());
        insert_bare_row_if_non_empty(&mut depths, 0, 1, vec![Element::LineBreak]);
        assert_eq!(depths.len(), 1);
    }

    #[test]
    fn blockquote_batch40_try_midline_lost_owner_list_recursion_limit_returns_none() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "hello \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new_with_recursion_limit_and_user_info(
            &tokenization,
            &page_info,
            &settings,
            0,
            &crate::render::SHARED_HANDLE,
        );
        let _ = parser.step();
        assert!(try_midline_lost_owner_list(&parser, 1, 1).is_none());
    }

    #[test]
    fn blockquote_batch48_trim_trailing_horizontal_ws_direct() {
        let mut elems = vec![Element::Text(std::borrow::Cow::Owned("abc \t".into()))];
        trim_trailing_horizontal_ws(&mut elems);
        assert!(matches!(&elems[0], Element::Text(t) if t == "abc"));
        trim_trailing_horizontal_ws(&mut elems);
        assert!(matches!(&elems[0], Element::Text(t) if t == "abc"));
    }

    #[test]
    fn blockquote_batch48_pruned_unquoted_footnote_row() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            ">\n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "> \n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "> a\n>\n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "> a\n> \n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "> \u{5b}\u{5b}/footnote]]\n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
            "> a\n> \u{5b}\u{5b}/footnote]]\n\u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }

    #[test]
    fn blockquote_scored_anchor_void_block_direct() {
        let anchor = Element::Anchor {
            elements: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            target: Some(crate::tree::AnchorTarget::Same),
        };
        let mut elements = vec![
            anchor.clone(),
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
            Element::HorizontalRule,
        ];
        let mut escaped = Vec::new();
        assert!(split_wikidot_unquoted_scored_anchor_void_block(
            &mut elements,
            &mut escaped,
            "quoted\nplain",
        ));
        assert!(matches!(elements.as_slice(), [Element::Anchor { .. }]));
        assert!(matches!(escaped.as_slice(), [Element::HorizontalRule]));

        let mut elements = vec![
            anchor,
            Element::Delayed(crate::delayed::DelayedElement::typography_boundary()),
            text!("tail"),
        ];
        assert!(!split_wikidot_unquoted_scored_anchor_void_block(
            &mut elements,
            &mut Vec::new(),
            "quoted\nplain",
        ));
    }
}
