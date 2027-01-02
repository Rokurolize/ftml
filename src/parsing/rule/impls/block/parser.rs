/*
 * parsing/rule/impls/block/parser.rs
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

use super::arguments::{Arguments, wikidot_attribute_control_only_is_preserved};
use super::blocks::wikidot_module_body_blank;
use super::{BlockKind, BlockRule};
use crate::layout::Layout;
use crate::parsing::collect::{
    CommentElidedText, ResolvedText, TokenWindow, collect_comment_elided_keep,
    collect_text_keep, collect_text_resolved_fused, collect_text_resolved_fused_tracked,
    collect_text_resolved_fused_tracked_asserted,
    collect_text_resolved_fused_tracked_quoted, comment_bridge_end,
    consume_iftags_segment, consume_iftags_segment_fused, consume_valid_comment,
    iftags_segment_fused,
};
use crate::parsing::condition::ParseCondition;
use crate::parsing::consume::consume;
use crate::parsing::parser::{
    FastMemoMap, QuoteBodyLineStatus, QuoteEscapedUnit, QuoteScanOutcome,
    UnquotedCloseAftermath, UnquotedListKind, WikidotAttributeTables, WikidotLiClose,
    WikidotLiHead,
};
use crate::parsing::rule::impls::wikidot_code_token_at;
use crate::parsing::{
    ExtractedToken, ParagraphSplitEntry, ParagraphSplitKind, ParseError, ParseErrorKind,
    ParseResult, Parser, Token, gather_paragraphs, trim_wikidot_ascii,
};
use crate::tree::{AttributeMap, Container, ContainerType, Element, Elements};
use crate::wikidot_raw_escape::{PLACEHOLDER_CLOSE, PLACEHOLDER_OPEN, numbered_escapes};
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

static ARGUMENT_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9_\-]+").unwrap());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockBodyStart {
    Inline,
    NextPhysicalLine,
}

#[derive(Debug)]
pub struct BlockHeadName<'t> {
    pub name: Cow<'t, str>,
    pub in_head: bool,
    pub had_segment: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WikidotStashFollowerChrome {
    EndOfInput,
    KeepClosed,
    Drop,
}

#[derive(Debug)]
pub(crate) enum WikidotHeadSpaceRegion {
    SingleSeparator,
    WhitespaceOnly,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GateHeadClose {
    Block,
    Fused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscardedBodyOutcome {
    Discarded,
    FailedClosedThroughInputEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WikidotLiCloseDisposition {
    End,
    Silent,
    Literal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WikidotLiNonEndingCloseDisposition {
    Silent,
    Literal,
}

type BodyElementSegments<'t> =
    (Vec<Vec<Element<'t>>>, Vec<bool>, Vec<ParagraphSplitKind>);

type UnquotedCloseScan = (
    Vec<Vec<(usize, usize)>>,
    bool,
    bool,
    UnquotedCloseTerminator,
    bool,
    bool,
);

/// How the unquoted-close hoist region terminated (BRIEF-UQ67).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnquotedCloseTerminator {
    Li,
    UlList,
    OlList,
    /// A bare `[[/li]]` line quoted at the required depth
    /// (BRIEF-QC89 quoted-closer pairing family).
    QuotedLi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeadlessCloseFollower {
    Eof,
    Text,
    Quoted,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeadBreakPolicy {
    Reject,
    AllowLine,
    AllowAll,
}

/// How a no-blank quoted `[[/li]]` pairing consumed its quote prefix
/// (BRIEF-NB69). `None` also covers the with-blank and non-item paths,
/// where the NB69 accounting never runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoblankLic {
    None,
    SameLevel,
    Deeper,
}

const IFTAGS_PAIRING_WINDOW: usize = 8192;

#[cfg(test)]
thread_local! {
    static IFTAGS_PAIRING_SCAN_STEPS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn reset_iftags_pairing_scan_steps() {
    IFTAGS_PAIRING_SCAN_STEPS.with(|steps| steps.set(0));
}

#[cfg(test)]
fn iftags_pairing_scan_steps() -> usize {
    IFTAGS_PAIRING_SCAN_STEPS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn count_iftags_pairing_scan_step() {
    IFTAGS_PAIRING_SCAN_STEPS.with(|steps| steps.set(steps.get() + 1));
}

struct IftagsPairingWindow<'r, 't> {
    tokens: Vec<&'r ExtractedToken>,
    scan: Parser<'r, 't>,
    done: bool,
    capped: bool,
    unbounded: bool,
}

impl<'r, 't> IftagsPairingWindow<'r, 't> {
    fn new(parser: &Parser<'r, 't>) -> Self {
        Self {
            tokens: Vec::new(),
            scan: parser.clone(),
            done: false,
            capped: false,
            unbounded: false,
        }
    }

    fn extend_to(&mut self, index: usize) {
        while self.tokens.len() <= index && !self.done {
            let token = self.scan.current();
            let at_end = token.token == Token::InputEnd;
            self.tokens.push(token);
            #[cfg(test)]
            count_iftags_pairing_scan_step();
            if at_end || self.scan.step().is_err() {
                self.done = true;
            } else if !self.unbounded && self.tokens.len() >= IFTAGS_PAIRING_WINDOW {
                self.capped = true;
                self.done = true;
            }
        }
    }

    fn fill(&mut self) {
        if self.capped {
            self.unbounded = true;
            self.capped = false;
            self.done = false;
        }
        self.extend_to(usize::MAX);
    }

    fn ensure(&mut self, index: usize) -> bool {
        self.extend_to(index);
        if self.tokens.get(index).is_some() {
            return true;
        }
        if self.capped {
            self.unbounded = true;
            self.capped = false;
            self.done = false;
            self.extend_to(index);
        }
        self.tokens.get(index).is_some()
    }

    fn token(&self, index: usize) -> &'r ExtractedToken {
        self.tokens[index]
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum IftagsPairingStepKind {
    Other,
    Head,
    End,
}

/// One visited position of a `wikidot_iftags_pairing_end` walk, recorded so
/// the walk can fill the pairing memo for every position it passed: a scan
/// starting on the trace follows the same steps, so its outcome is
/// determined by the recorded depths once the walk itself finishes.
#[derive(Copy, Clone)]
struct IftagsPairingStep {
    start: usize,
    kind: IftagsPairingStepKind,
    depth_before: usize,
    heads_before: usize,
}

/// [`named_block_head_end`] over a lazily materialized window.
///
/// The head probe walks until the head closes (or until a token that cannot
/// appear in a head), so its lookahead is not bounded by a fixed constant;
/// the window grows with it instead of being copied up front.
fn lazy_named_block_head_end<'r, 't>(
    window: &mut IftagsPairingWindow<'r, 't>,
    start: usize,
    name: &str,
) -> Option<usize> {
    if !window.ensure(start) || window.token(start).token != Token::LeftBlock {
        return None;
    }
    let mut i = start + 1;
    if !window.ensure(i) {
        return None;
    }
    if window.token(i).token == Token::Whitespace {
        i += 1;
    }
    if !window.ensure(i) {
        return None;
    }
    let ident = window.token(i);
    if ident.token != Token::Identifier
        || !window.scan.token_slice(ident).eq_ignore_ascii_case(name)
    {
        return None;
    }
    i += 1;
    loop {
        if !window.ensure(i) {
            return None;
        }
        match window.token(i).token {
            Token::RightBlock => return Some(i + 1),
            Token::LeftBlock
            | Token::LeftBlockEnd
            | Token::InputEnd
            | Token::ParagraphBreak => return None,
            _ => i += 1,
        }
    }
}

fn lazy_iftags_end_head_end<'r, 't>(
    window: &mut IftagsPairingWindow<'r, 't>,
    start: usize,
) -> Option<usize> {
    if !window.ensure(start) || window.token(start).token != Token::LeftBlockEnd {
        return None;
    }
    let ident_index = start + 1;
    if !window.ensure(ident_index) {
        return None;
    }
    let ident = window.token(ident_index);
    if ident.token != Token::Identifier
        || !window
            .scan
            .token_slice(ident)
            .eq_ignore_ascii_case("iftags")
    {
        return None;
    }
    let close_index = ident_index + 1;
    if !window.ensure(close_index) {
        return None;
    }
    let close = window.token(close_index);
    if close.token == Token::RightBlock
        || (close.token == Token::RightLink && window.scan.token_slice(close) == "]]]")
    {
        Some(close_index + 1)
    } else {
        None
    }
}

fn lazy_protected_span_end<'r, 't>(
    source: &str,
    window: &mut IftagsPairingWindow<'r, 't>,
    start: usize,
) -> Option<usize> {
    if !window.ensure(start) {
        return None;
    }
    match window.token(start).token {
        Token::Raw | Token::LeftRaw => {
            window.fill();
            protected_span_end(source, &window.tokens, start)
        }
        Token::LeftBlock => {
            if !raw_block_span_name(window, start) {
                return None;
            }
            window.fill();
            protected_span_end(source, &window.tokens, start)
        }
        _ => None,
    }
}

fn raw_block_span_name<'r, 't>(
    window: &mut IftagsPairingWindow<'r, 't>,
    start: usize,
) -> bool {
    let mut i = start + 1;
    if !window.ensure(i) {
        return false;
    }
    if window.token(i).token == Token::Whitespace {
        i += 1;
    }
    if !window.ensure(i) {
        return false;
    }
    let ident = window.token(i);
    if ident.token != Token::Identifier {
        return false;
    }
    let name = window.scan.token_slice(ident);
    name.eq_ignore_ascii_case("code")
        || name.eq_ignore_ascii_case("form")
        || name.eq_ignore_ascii_case("html")
        || name.eq_ignore_ascii_case("module")
}

fn named_block_head_end(
    source: &str,
    tokens: &[&ExtractedToken],
    start: usize,
    name: &str,
) -> Option<usize> {
    if tokens.get(start)?.token != Token::LeftBlock {
        return None;
    }
    let mut i = start + 1;
    if tokens.get(i)?.token == Token::Whitespace {
        i += 1;
    }
    let ident = tokens.get(i)?;
    if ident.token != Token::Identifier
        || !ident.slice_in(source).eq_ignore_ascii_case(name)
    {
        return None;
    }
    i += 1;
    loop {
        match tokens.get(i)?.token {
            Token::RightBlock => return Some(i + 1),
            Token::LeftBlock
            | Token::LeftBlockEnd
            | Token::InputEnd
            | Token::ParagraphBreak => return None,
            _ => i += 1,
        }
    }
}

fn named_block_end_head_end(
    source: &str,
    tokens: &[&ExtractedToken],
    start: usize,
    name: &str,
) -> Option<usize> {
    if tokens.get(start)?.token != Token::LeftBlockEnd {
        return None;
    }
    let mut i = start + 1;
    if tokens.get(i)?.token == Token::Whitespace {
        i += 1;
    }
    let ident = tokens.get(i)?;
    if ident.token != Token::Identifier
        || !ident.slice_in(source).eq_ignore_ascii_case(name)
    {
        return None;
    }
    i += 1;
    if tokens.get(i)?.token == Token::Whitespace {
        i += 1;
    }
    if tokens.get(i)?.token == Token::RightBlock {
        Some(i + 1)
    } else {
        None
    }
}

fn iftags_block_head_end(
    source: &str,
    tokens: &[&ExtractedToken],
    start: usize,
) -> Option<usize> {
    named_block_head_end(source, tokens, start, "iftags")
}

fn iftags_end_head_end(
    source: &str,
    tokens: &[&ExtractedToken],
    start: usize,
) -> Option<usize> {
    if tokens.get(start)?.token != Token::LeftBlockEnd {
        return None;
    }
    let ident = tokens.get(start + 1)?;
    if ident.token != Token::Identifier
        || !ident.slice_in(source).eq_ignore_ascii_case("iftags")
    {
        return None;
    }
    let close = tokens.get(start + 2)?;
    if close.token == Token::RightBlock
        || (close.token == Token::RightLink && close.slice_in(source) == "]]]")
    {
        Some(start + 3)
    } else {
        None
    }
}

fn span_token_at_line_start(
    source: &str,
    tokens: &[&ExtractedToken],
    index: usize,
) -> bool {
    let start = tokens[index].span_start();
    start == 0 || matches!(source.as_bytes()[start - 1], b'\n' | b'\r')
}

fn span_closer_ends_construct(tokens: &[&ExtractedToken], index: usize) -> bool {
    match tokens.get(index) {
        None => true,
        Some(token) => matches!(
            token.token,
            Token::Whitespace
                | Token::LineBreak
                | Token::ParagraphBreak
                | Token::InputEnd
        ),
    }
}

fn span_token_ends_line(tokens: &[&ExtractedToken], index: usize) -> bool {
    match tokens.get(index) {
        None => true,
        Some(token) => match token.token {
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => true,
            Token::Whitespace => span_token_ends_line(tokens, index + 1),
            _ => false,
        },
    }
}

fn protected_span_end(
    source: &str,
    tokens: &[&ExtractedToken],
    start: usize,
) -> Option<usize> {
    match tokens.get(start)?.token {
        Token::Raw => {
            if tokens.get(start + 1).is_some_and(|next| {
                next.token == Token::Raw
                    && tokens[start].span_end() == next.span_start()
                    && source.as_bytes().get(next.span_end()) == Some(&b'<')
            }) {
                let angle_start = tokens[start + 1].span_end() - 1;
                let bytes = source.as_bytes();
                let body_start = angle_start + 2;
                let line_end = bytes[body_start..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(bytes.len(), |rel| body_start + rel);
                if let Some(rel_close) = bytes[body_start..line_end]
                    .windows(2)
                    .position(|window| window == b">@")
                {
                    let angle_end = body_start + rel_close + 2;
                    let mut next = start + 2;
                    while next < tokens.len() && tokens[next].span_start() < angle_end {
                        next += 1;
                    }
                    return Some(next);
                }
            }
            let mut i = start + 1;
            while i < tokens.len() {
                match tokens[i].token {
                    Token::Raw => return Some(i + 1),
                    Token::LineBreak
                        if tokens
                            .get(i + 1)
                            .is_some_and(|next| next.token == Token::Raw) =>
                    {
                        return Some(i + 2);
                    }
                    Token::LineBreak | Token::ParagraphBreak => return None,
                    _ => i += 1,
                }
            }
            None
        }
        Token::LeftRaw => {
            let mut i = start + 1;
            while i < tokens.len() {
                match tokens[i].token {
                    Token::RightRaw => return Some(i + 1),
                    Token::Quote
                        if tokens[i].slice_in(source) == ">"
                            && tokens.get(i + 1).is_some_and(|next| {
                                next.token == Token::Raw
                                    && tokens[i].span_end() == next.span_start()
                            }) =>
                    {
                        return Some(i + 2);
                    }
                    Token::LineBreak | Token::ParagraphBreak => return None,
                    _ => i += 1,
                }
            }
            None
        }
        Token::LeftBlock => raw_block_span_end(source, tokens, start),
        _ => None,
    }
}

pub(crate) fn head_word_never_resolves(block: &BlockRule, layout: Layout) -> bool {
    matches!(
        block.kind,
        BlockKind::Code
            | BlockKind::Raw
            | BlockKind::Html
            | BlockKind::Module
            | BlockKind::IfTags
            | BlockKind::IfCategory
    ) || (block.kind == BlockKind::Math && !layout.legacy())
}

pub(crate) fn head_seam_forms_block(block: &BlockRule, layout: Layout) -> bool {
    if block.kind == BlockKind::Math {
        return layout.legacy();
    }
    if head_word_never_resolves(block, layout) {
        return false;
    }
    !layout.legacy()
        || matches!(
            block.kind,
            BlockKind::Footnote
                | BlockKind::FootnoteBlock
                | BlockKind::Div
                | BlockKind::Table
                | BlockKind::TableRow
                | BlockKind::TableCellRegular
                | BlockKind::TableCellHeader
                | BlockKind::Span
                | BlockKind::Size
                | BlockKind::Collapsible
                | BlockKind::TabView
                | BlockKind::Tab
                | BlockKind::Iframe
                | BlockKind::Image
                | BlockKind::Bibliography
                | BlockKind::Gallery
                | BlockKind::Embed
                | BlockKind::EmbedVideo
                | BlockKind::ListUnordered
                | BlockKind::ListOrdered
                | BlockKind::ListItem
                | BlockKind::User
                | BlockKind::Date
                | BlockKind::TableOfContents
        )
}

fn raw_block_span_end(
    source: &str,
    tokens: &[&ExtractedToken],
    start: usize,
) -> Option<usize> {
    if tokens.get(start)?.token != Token::LeftBlock {
        return None;
    }
    let mut i = start + 1;
    if tokens.get(i)?.token == Token::Whitespace {
        i += 1;
    }
    let ident = tokens.get(i)?;
    if ident.token != Token::Identifier {
        return None;
    }
    let name = ident.slice_in(source);
    if name.eq_ignore_ascii_case("form") {
        let owner_end =
            crate::preproc::wikidot_form_block_end(source, tokens[start].span_start())?;
        let mut next = start + 1;
        while next < tokens.len() && tokens[next].span_start() < owner_end {
            next += 1;
        }
        return Some(next);
    }
    let line_owned =
        name.eq_ignore_ascii_case("code") || name.eq_ignore_ascii_case("html");
    let whole_line = name.eq_ignore_ascii_case("module");
    if !line_owned && !whole_line {
        return None;
    }
    i += 1;
    loop {
        match tokens.get(i)?.token {
            Token::RightBlock => {
                i += 1;
                break;
            }
            Token::LineBreak
            | Token::LeftBlock
            | Token::LeftBlockEnd
            | Token::InputEnd
            | Token::ParagraphBreak => {
                return None;
            }
            _ => i += 1,
        }
    }
    if !span_token_at_line_start(source, tokens, start) {
        return None;
    }
    if whole_line && !span_token_ends_line(tokens, i) {
        return None;
    }
    while i < tokens.len() {
        if whole_line
            && span_token_at_line_start(source, tokens, i)
            && is_line_module_opener_at(source, tokens, i)
        {
            return None;
        }
        if let Some(end) = named_block_end_head_end(source, tokens, i, name) {
            let qualifies = if whole_line {
                span_token_at_line_start(source, tokens, i)
            } else {
                span_closer_ends_construct(tokens, end)
            };
            if qualifies {
                return Some(end);
            }
        }
        i += 1;
    }
    None
}

fn is_line_module_opener_at(
    source: &str,
    tokens: &[&ExtractedToken],
    index: usize,
) -> bool {
    if tokens
        .get(index)
        .is_none_or(|token| token.token != Token::LeftBlock)
    {
        return false;
    }
    let start = tokens[index].span_start();
    let Some(rest) = source.get(start..) else {
        return false;
    };
    rest.len() > "[[module".len()
        && rest.as_bytes()[.."[[module".len()].eq_ignore_ascii_case(b"[[module")
        && matches!(rest.as_bytes().get("[[module".len()), Some(b' ' | b'\t'))
}

fn offset_inside_comment(source: &str, offset: usize) -> bool {
    let before = &source[..offset.min(source.len())];
    match (before.rfind("[!--"), before.rfind("--]")) {
        (Some(open), Some(close)) => open > close,
        (Some(_), None) => true,
        _ => false,
    }
}

fn token_ends_argument_key(token: Token) -> bool {
    matches!(
        token,
        Token::Whitespace | Token::LineBreak | Token::ParagraphBreak | Token::Equals,
    )
}

fn token_is_argument_spacing(token: Token) -> bool {
    [Token::Whitespace, Token::LineBreak, Token::ParagraphBreak].contains(&token)
}

fn token_is_body_boundary(token: Token) -> bool {
    matches!(
        token,
        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    )
}

fn block_rule_end_names(
    block_rule: &BlockRule,
    wikidot: bool,
) -> &'static [&'static str] {
    if wikidot
        && matches!(
            block_rule.kind,
            BlockKind::Embed | BlockKind::EmbedAudio | BlockKind::EmbedVideo
        )
    {
        &["embed", "embedaudio", "embedvideo"]
    } else if wikidot && matches!(block_rule.kind, BlockKind::Anchor | BlockKind::Module)
    {
        &block_rule.accepts_names[..1]
    } else {
        block_rule.accepts_names
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WikidotNestedModuleKind {
    None,
    EmptyInnerZeroBytes,
    EmptyInnerWhitespace,
    NonEmptyInner,
}

fn is_wikidot_nested_module_opener_line(line: &str) -> bool {
    let Some(head) = line.get(.."[[module".len()) else {
        return false;
    };
    head.eq_ignore_ascii_case("[[module")
        && line["[[module".len()..].starts_with([' ', '\t', '\u{a0}'])
}

pub(crate) fn classify_wikidot_nested_module(body: &str) -> WikidotNestedModuleKind {
    let mut last_opener: Option<(&str, bool, usize)> = None;
    let mut offset = 0;
    for segment in body.split_inclusive('\n') {
        let has_newline = segment.ends_with('\n');
        let line = segment.strip_suffix('\n').unwrap_or(segment);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if is_wikidot_nested_module_opener_line(line) {
            last_opener = Some((line, has_newline, offset + segment.len()));
        }
        offset += segment.len();
    }

    let Some((opener_line, has_newline_after_opener, after_offset)) = last_opener else {
        return WikidotNestedModuleKind::None;
    };

    let Some(close_idx) = opener_line.find("]]") else {
        return WikidotNestedModuleKind::NonEmptyInner;
    };
    if !opener_line[close_idx + 2..].trim().is_empty() {
        return WikidotNestedModuleKind::NonEmptyInner;
    }

    let after_opener = &body[after_offset..];
    if !has_newline_after_opener && after_opener.is_empty() {
        WikidotNestedModuleKind::EmptyInnerZeroBytes
    } else if after_opener
        .trim_matches(|ch: char| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\0' | '\u{b}'))
        .is_empty()
    {
        WikidotNestedModuleKind::EmptyInnerWhitespace
    } else {
        WikidotNestedModuleKind::NonEmptyInner
    }
}

pub(crate) fn wikidot_has_later_line_start_module_closer(
    parser: &Parser<'_, '_>,
) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    if (start == 0 || source.as_bytes()[start - 1] == b'\n')
        && source
            .get(start..start + "[[/module]]".len())
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/module]]"))
    {
        return true;
    }
    let mut cursor = start;
    while let Some(rel) = source[cursor..].find('\n') {
        let line_start = cursor + rel + 1;
        if source
            .get(line_start..line_start + "[[/module]]".len())
            .is_some_and(|head| head.eq_ignore_ascii_case("[[/module]]"))
        {
            return true;
        }
        cursor = line_start;
    }
    false
}

pub(crate) fn wikidot_nested_module_disqualifies_body(
    body: &str,
    after_closer: &Parser<'_, '_>,
) -> bool {
    match classify_wikidot_nested_module(body) {
        WikidotNestedModuleKind::None | WikidotNestedModuleKind::EmptyInnerWhitespace => {
            false
        }
        WikidotNestedModuleKind::EmptyInnerZeroBytes => {
            wikidot_has_later_line_start_module_closer(after_closer)
        }
        WikidotNestedModuleKind::NonEmptyInner => true,
    }
}

fn block_rule_accepts_end_name(
    block_rule: &BlockRule,
    name: &str,
    wikidot: bool,
) -> bool {
    if wikidot && block_rule.kind == BlockKind::Footnote {
        return block_rule_end_names(block_rule, wikidot).contains(&name);
    }
    block_rule_end_names(block_rule, wikidot)
        .iter()
        .any(|accepted| name.eq_ignore_ascii_case(accepted))
}

/// Wikidot block bodies that must close with an explicit `[[/name]]` end
/// head. Without one the rule cannot succeed: the body scan runs to the end
/// of input and fails with `EndOfInput`, and the head renders literally.
///
/// Repeated unclosed openers of these blocks used to rescan the rest of the
/// page once per opener (quadratic). When no end head exists after the head,
/// the same failure is known in advance, so the body scan is skipped. Blocks
/// that may legally end at a boundary instead of an end head (`[[tab]]`,
/// `[[li]]`), and the bibliography block whose speculative unclosed path
/// reports a different diagnostic, are deliberately absent.
fn wikidot_body_requires_end_head(block_rule: &BlockRule) -> bool {
    matches!(
        block_rule.kind,
        BlockKind::Div
            | BlockKind::Collapsible
            | BlockKind::Note
            | BlockKind::AlignLeft
            | BlockKind::AlignRight
            | BlockKind::AlignCenter
            | BlockKind::AlignJustify
            | BlockKind::Html
            | BlockKind::Math
            | BlockKind::Code
            | BlockKind::Raw
            | BlockKind::Embed
            | BlockKind::EmbedAudio
            | BlockKind::EmbedVideo
            | BlockKind::Footnote
            | BlockKind::Ruby
            | BlockKind::Paragraph
            | BlockKind::Blockquote
            | BlockKind::IfCategory
            | BlockKind::TabView
    )
}

fn find_line_break_marker(
    source: &str,
    slot: &mut Option<(usize, Option<usize>)>,
    start: usize,
) -> Option<usize> {
    if let Some((scanned_from, found)) = *slot
        && scanned_from <= start
        && found.is_none_or(|found| found >= start)
    {
        return found;
    }

    let found = source.as_bytes()[start..]
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .map(|offset| start + offset);
    *slot = Some((start, found));
    found
}

fn wikidot_alias_close_is_exact(source: &str, name: &str) -> bool {
    source
        .strip_prefix("[[/")
        .and_then(|inner| inner.strip_suffix("]]"))
        .is_some_and(|inner| inner.eq_ignore_ascii_case(name))
}

fn wikidot_requires_next_physical_line(block_rule: &BlockRule) -> bool {
    matches!(
        block_rule.kind,
        BlockKind::Div
            | BlockKind::Note
            | BlockKind::AlignLeft
            | BlockKind::AlignRight
            | BlockKind::AlignCenter
            | BlockKind::AlignJustify
    )
}

pub(crate) fn wikidot_physical_line_has_textual_div_closer(
    source: &str,
    marker_byte: usize,
) -> bool {
    let line_start = source[..marker_byte.min(source.len())]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let rest = source.get(line_start..).unwrap_or("");
    let line_end_rel = rest.find('\n').unwrap_or(rest.len());
    let line = &rest[..line_end_rel];
    line.as_bytes()
        .windows(9)
        .any(|w| w.eq_ignore_ascii_case(b"[[/div]]"))
}

pub(crate) fn wikidot_trim_argument_fragment(value: &str) -> &str {
    value.trim_matches([' ', '\t', '\n', '\r', '\0', '\u{000B}'])
}

pub(crate) fn wikidot_stripslashes(value: Cow<'_, str>) -> Cow<'_, str> {
    if !value.contains('\\') {
        return value;
    }

    let mut output = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            output.push(ch);
            continue;
        }

        match chars.next() {
            Some('0') => output.push('\0'),
            Some(escaped) => output.push(escaped),
            None => {}
        }
    }

    Cow::Owned(output)
}

type WikidotHeadArgumentsFn = for<'t> fn(
    &CommentElidedText<'t>,
    &dyn Fn() -> Option<WikidotAttributeTables>,
) -> Arguments<'t>;

/// How a Wikidot block head ends, derived from live Wikidot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WikidotHeadScan {
    LineEndGreedy,
    QuotedValuesAreLiteral,
    EndsAtSingleBracket,
    Plain,
    QuotedLinksPass,
}

fn wikidot_purify_head_footnote_attributes<'t>(
    head: &CommentElidedText<'t>,
    footnote_elisions: &[std::ops::Range<usize>],
    arguments: &mut Arguments<'t>,
) {
    if footnote_elisions.is_empty() {
        return;
    }
    let source = head.full_source();
    let span = head.span();
    let text = source[span.clone()].as_bytes();
    let mut masked = vec![false; text.len()];
    for range in head
        .comment_ranges()
        .iter()
        .chain(head.segment_ranges().iter())
    {
        let start = range.start.saturating_sub(span.start).min(text.len());
        let end = range.end.saturating_sub(span.start).min(text.len());
        if start < end {
            masked[start..end].fill(true);
        }
    }
    let footnotes: Vec<(usize, usize)> = footnote_elisions
        .iter()
        .map(|range| {
            (
                range.start.saturating_sub(span.start),
                range.end.saturating_sub(span.start),
            )
        })
        .filter(|(start, end)| *end <= text.len() && start < end)
        .collect();
    if footnotes.is_empty() {
        return;
    }
    let mut candidates: Vec<(usize, usize, usize, &str)> = Vec::new();
    let mut i = 0usize;
    while i + 1 < text.len() {
        if text[i] == b'=' && text[i + 1] == b'"' && !masked[i] && !masked[i + 1] {
            let mut key_end = i;
            while key_end > 0 && matches!(text[key_end - 1], b' ' | b'\t' | b'\n' | b'\r')
            {
                key_end -= 1;
            }
            let mut key_start = key_end;
            while key_start > 0 {
                let byte = text[key_start - 1];
                if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
                    key_start -= 1;
                } else {
                    break;
                }
            }
            let value_start = i + 2;
            let mut value_end = value_start;
            while value_end < text.len() {
                if text[value_end] == b'"' && !masked[value_end] {
                    break;
                }
                value_end += 1;
            }
            if key_end > key_start
                && value_end < text.len()
                && let Ok(key) = std::str::from_utf8(&text[key_start..key_end])
            {
                candidates.push((key_start, value_start, value_end, key));
            }
            i = value_end;
        }
        i += 1;
    }
    let mut dropped = Vec::new();
    for (footnote_start, footnote_end) in &footnotes {
        let mut contained = false;
        for (index, (_, value_start, value_end, key)) in candidates.iter().enumerate() {
            if footnote_start >= value_start && footnote_start < value_end {
                contained = true;
                if !dropped.contains(&index) {
                    arguments.insert_explicit_empty(key);
                    dropped.push(index);
                }
            }
        }
        if !contained
            && let Some((index, _)) =
                candidates
                    .iter()
                    .enumerate()
                    .find(|(index, (key_start, _, _, _))| {
                        key_start >= footnote_end && !dropped.contains(index)
                    })
        {
            arguments.remove(candidates[index].3);
            dropped.push(index);
        }
    }
}

fn wikidot_head_at_footnote(parser: &Parser<'_, '_>) -> bool {
    parser.current().token == Token::LeftBlock
        && parser.look_ahead(0).is_some_and(|token| {
            token.token == Token::Identifier
                && parser.token_slice(token).eq_ignore_ascii_case("footnote")
        })
        && parser
            .look_ahead(1)
            .is_some_and(|token| token.token == Token::RightBlock)
}

/// Returns true when `parser` is positioned at a complete Wikidot
/// `[[user ...]]` or `[[*user ...]]` block.
///
/// In Wikidot's `Text_Wiki`, `User` runs before `Image` and replaces matched
/// user blocks with a delimited token, so an unclosed `[[image ...` head
/// cannot cross into or swallow a following `[[user ...]]` / `[[*user ...]]`
/// (pinned in live N10 `n10_06_unclosed_img_user`,
/// `https://sandbox-for-codex.wikidot.com/n10-en-triage-20261208-120156-5cf1a104`,
/// rev 0 / `1548880178`).
pub(crate) fn wikidot_head_at_user(parser: &Parser<'_, '_>) -> bool {
    let current = parser.current();
    let prefix_len = match current.token {
        Token::LeftBlock => 2,
        Token::LeftBlockStar => 3,
        _ => return false,
    };
    let rest = &parser.full_text().inner()[current.span_start()..];
    let Some(after_open) = rest.get(prefix_len..) else {
        return false;
    };
    let Some(name) = after_open.get(..4) else {
        return false;
    };
    if !name.eq_ignore_ascii_case("user") {
        return false;
    }
    let after_name = &after_open[4..];
    let Some(after_space) = after_name
        .strip_prefix(' ')
        .or_else(|| after_name.strip_prefix('\t'))
    else {
        return false;
    };
    let Some(close_bracket) = after_space.find(']') else {
        return false;
    };
    close_bracket > 0 && after_space[close_bracket..].starts_with("]]")
}

fn wikidot_earlier_block_name(
    rest_after_open: &str,
    star: bool,
    include_button: bool,
) -> bool {
    let trimmed = if star {
        rest_after_open
    } else {
        rest_after_open.trim_start_matches([' ', '\t'])
    };
    let name_end = trimmed
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        .count();
    if name_end == 0 {
        return false;
    }
    let name = &trimmed[..name_end];
    if star {
        return name.eq_ignore_ascii_case("user");
    }
    name.eq_ignore_ascii_case("date")
        || name.eq_ignore_ascii_case("iframe")
        || name.eq_ignore_ascii_case("user")
        || name.eq_ignore_ascii_case("eref")
        || name.eq_ignore_ascii_case("footnote")
        || name.eq_ignore_ascii_case("span")
        || name.eq_ignore_ascii_case("span_")
        || name.eq_ignore_ascii_case("size")
        || name.eq_ignore_ascii_case("size_")
        || name.eq_ignore_ascii_case("a")
        || name.eq_ignore_ascii_case("a_")
        || name.eq_ignore_ascii_case("collapsible")
        || (include_button && name.eq_ignore_ascii_case("button"))
}

/// Attempts to consume a complete Wikidot construct whose `Text_Wiki` rule
/// runs before `Button` (or before `Image` when `include_button` is true).
///
/// When `keep_mutable_state` is false, shared parser registries are restored
/// even on a match so the caller can reject its outer construct cleanly.
pub(crate) fn try_consume_wikidot_earlier_construct<'r, 't>(
    parser: &mut Parser<'r, 't>,
    include_button: bool,
    keep_mutable_state: bool,
) -> Result<bool, ParseError> {
    if !parser.settings().layout.legacy() {
        return Ok(false);
    }
    let current = parser.current();
    let start = current.span_start();
    let source = parser.full_text().inner();
    let rule = match current.token {
        Token::LeftBlock => {
            let after_open = source.get(current.span_end()..).unwrap_or("");
            if !wikidot_earlier_block_name(after_open, false, include_button) {
                return Ok(false);
            }
            super::RULE_BLOCK
        }
        Token::LeftBlockStar => {
            let after_open = source.get(current.span_end()..).unwrap_or("");
            if !wikidot_earlier_block_name(after_open, true, include_button) {
                return Ok(false);
            }
            super::RULE_BLOCK_STAR
        }
        Token::LeftBlockEnd => {
            let mut probe = parser.clone();
            let Ok(name) = probe.get_end_block() else {
                return Ok(false);
            };
            if probe.current().span_start() <= start {
                return Ok(false);
            }
            let scored = name.ends_with('_');
            let bare = name.strip_suffix('_').unwrap_or(&name);
            let matched = if bare.eq_ignore_ascii_case("span")
                && parser.in_wikidot_span_body()
            {
                if keep_mutable_state {
                    probe.leave_wikidot_span_body(scored);
                }
                true
            } else if bare.eq_ignore_ascii_case("size") && parser.in_wikidot_size_body() {
                if keep_mutable_state {
                    probe.leave_wikidot_size_body();
                }
                true
            } else if bare.eq_ignore_ascii_case("a") && parser.in_wikidot_anchor_body() {
                if keep_mutable_state {
                    probe.leave_wikidot_anchor_body();
                }
                true
            } else {
                parser.wikidot_block_pair_at_closer_byte(start).is_some()
            };
            if matched {
                if keep_mutable_state {
                    parser.update(&probe);
                }
                return Ok(true);
            }
            return Ok(false);
        }
        Token::LeftBlockAnchor => crate::parsing::rule::impls::RULE_ANCHOR,
        Token::LeftLink => crate::parsing::rule::impls::RULE_LINK_TRIPLE,
        Token::LeftLinkStar => crate::parsing::rule::impls::RULE_LINK_TRIPLE_NEW_TAB,
        Token::LeftParentheses => {
            let is_bibcite = parser.look_ahead(1).is_some_and(|token| {
                token.token == Token::Identifier
                    && parser.token_slice(token).eq_ignore_ascii_case("bibcite")
            });
            if !is_bibcite {
                return Ok(false);
            }
            crate::parsing::rule::impls::RULE_BIBCITE
        }
        Token::Raw | Token::LeftRaw if !include_button => {
            crate::parsing::rule::impls::RULE_RAW
        }
        _ => return Ok(false),
    };

    let state = parser.get_mutable_state();
    let mut probe = parser.clone();
    if rule.try_consume(&mut probe).is_ok() && probe.current().span_start() > start {
        if keep_mutable_state {
            parser.update(&probe);
        } else {
            parser.reset_mutable_state(state);
        }
        Ok(true)
    } else {
        parser.reset_mutable_state(state);
        Ok(false)
    }
}

pub(crate) fn wikidot_head_at_earlier_construct_for_image<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    let mut probe = parser.clone();
    matches!(
        try_consume_wikidot_earlier_construct(&mut probe, true, false),
        Ok(true)
    )
}

pub(crate) fn wikidot_image_head_at_enclosing_inline_close<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    if parser.current().token != Token::LeftBlockEnd {
        return false;
    }
    if !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && !parser.in_wikidot_anchor_body()
    {
        return false;
    }
    let mut probe = parser.clone();
    let Ok(name) = probe.get_end_block() else {
        return false;
    };
    let bare = name.strip_suffix('_').unwrap_or(&name);
    (parser.in_wikidot_span_body() && bare.eq_ignore_ascii_case("span"))
        || (parser.in_wikidot_size_body() && bare.eq_ignore_ascii_case("size"))
        || (parser.in_wikidot_anchor_body() && bare.eq_ignore_ascii_case("a"))
}

fn consume_wikidot_head_raw(parser: &mut Parser<'_, '_>) -> Result<bool, ParseError> {
    let close = match parser.current().token {
        Token::Raw => Token::Raw,
        Token::LeftRaw => Token::RightRaw,
        _ => return Ok(false),
    };
    let mut scan = parser.clone();
    scan.step()?;
    loop {
        match scan.current().token {
            token if token == close => {
                scan.step()?;
                parser.update(&scan);
                return Ok(true);
            }
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                return Ok(false);
            }
            _ => {
                scan.step()?;
            }
        }
    }
}

fn wikidot_head_scan(block_rule: &BlockRule) -> WikidotHeadScan {
    match block_rule.kind {
        BlockKind::Div => WikidotHeadScan::LineEndGreedy,
        BlockKind::Table | BlockKind::TableOfContents | BlockKind::Module => {
            WikidotHeadScan::QuotedValuesAreLiteral
        }
        BlockKind::Collapsible => WikidotHeadScan::QuotedLinksPass,
        BlockKind::Anchor
        | BlockKind::Bibliography
        | BlockKind::Span
        | BlockKind::Code
        | BlockKind::Gallery
        | BlockKind::FootnoteBlock
        | BlockKind::ListUnordered
        | BlockKind::ListOrdered
        | BlockKind::ListItem
        | BlockKind::TableRow
        | BlockKind::TableCellRegular
        | BlockKind::TableCellHeader
        | BlockKind::TableCellBody => WikidotHeadScan::EndsAtSingleBracket,
        _ => WikidotHeadScan::Plain,
    }
}

fn wikidot_head_terminator_ends_line(parser: &Parser<'_, '_>) -> bool {
    let mut offset = 0;
    let mut saw_whitespace = false;
    loop {
        match parser.look_ahead(offset) {
            None => return true,
            Some(token) => match token.token {
                Token::RightBracket | Token::RightBlock | Token::RightLink
                    if !saw_whitespace =>
                {
                    offset += 1;
                }
                Token::Whitespace => {
                    saw_whitespace = true;
                    offset += 1;
                }
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return true;
                }
                _ => return false,
            },
        }
    }
}

fn wikidot_module_head_terminator_ends_line(parser: &Parser<'_, '_>) -> bool {
    let mut offset = 0;
    loop {
        match parser.look_ahead(offset) {
            None => return true,
            Some(token) => match token.token {
                Token::Whitespace => offset += 1,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return true;
                }
                _ => return false,
            },
        }
    }
}

fn wikidot_head_rejects_triple_close(parser: &Parser<'_, '_>, head_start: usize) -> bool {
    if parser.current_slice() != "]]]" {
        return false;
    }
    let source = parser.full_text().inner();
    let Some(head) = source.get(head_start..parser.current().span_start()) else {
        return false;
    };
    head.rfind("[[[")
        .is_some_and(|open| head.as_bytes().get(open + 3) == Some(&b']'))
}

/// Whether live's line-end-greedy div opener can close on this line before any
/// `[[/` closer: live pairs the block first, so a head that would swallow its
/// own closer instead falls back to the plain first-`]]` scan.
fn wikidot_line_greedy_head_is_usable(parser: &Parser<'_, '_>) -> bool {
    let mut probe = parser.clone();
    let mut in_quote = false;
    let mut saw_right_block = false;
    loop {
        match probe.current().token {
            Token::InputEnd => return true,
            Token::DoubleQuote => {
                in_quote = !in_quote;
                if probe.step().is_err() {
                    return true;
                }
            }
            Token::LeftBlock if saw_right_block && !in_quote => return false,
            Token::LeftBlockEnd
                if !in_quote
                    || !probe
                        .remaining()
                        .iter()
                        .take_while(|token| {
                            !matches!(
                                token.token,
                                Token::LineBreak
                                    | Token::ParagraphBreak
                                    | Token::InputEnd
                            )
                        })
                        .any(|token| token.token == Token::DoubleQuote) =>
            {
                return false;
            }
            Token::LeftLink => return false,
            Token::RightBlock | Token::RightLink => {
                if wikidot_head_terminator_ends_line(&probe) {
                    return true;
                }
                saw_right_block = true;
                if probe.step().is_err() {
                    unreachable!();
                }
            }
            _ => {
                if probe.step().is_err() {
                    return true;
                }
            }
        }
    }
}

/// Whether a quoted Wikidot attribute value contains a complete raw inline
/// construct (`@@...@@`, `@<...>@`, or `` ``...`` ``).
fn wikidot_attribute_value_raw_elides(value: &str) -> bool {
    let bytes = value.as_bytes();
    if (0..bytes.len())
        .any(|index| bytes[index] == b'`' && wikidot_code_token_at(value, index))
    {
        return true;
    }
    let mut rest = value;
    while let Some(offset) = rest.find('@') {
        rest = &rest[offset..];
        if rest.starts_with("@@") {
            if let Some(end) = rest[2..].find("@@") {
                let inner = &rest[2..2 + end];
                if !inner.contains('\n') && !inner.contains('\r') {
                    return true;
                }
            }
            rest = &rest[2..];
            continue;
        }
        if rest.starts_with("@<") {
            if let Some(end) = rest[2..].find(">@") {
                let inner = &rest[2..2 + end];
                if !inner.contains('\n') && !inner.contains('\r') {
                    return true;
                }
            }
            rest = &rest[2..];
            continue;
        }
        rest = &rest[1..];
    }
    false
}

pub(crate) fn parse_wikidot_attributes(value: &str) -> Arguments<'_> {
    let field = CommentElidedText::new(value, 0..value.len(), Vec::new());
    parse_wikidot_attribute_field(&field, &|| None)
}

fn parse_wikidot_date_attribute_field<'t>(
    field: &CommentElidedText<'t>,
    numbered: &dyn Fn() -> Option<WikidotAttributeTables>,
) -> Arguments<'t> {
    let source = field.source();
    let trimmed_len = source
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C))
        .count();
    if trimmed_len == 0 {
        return parse_wikidot_attribute_field(field, numbered);
    }
    let span = field.span();
    let start = span.start + trimmed_len;
    let clamp = |ranges: &[std::ops::Range<usize>]| {
        ranges
            .iter()
            .filter_map(|range| {
                let s = range.start.max(start);
                let e = range.end.min(span.end);
                (s < e).then_some(s..e)
            })
            .collect::<Vec<_>>()
    };
    let trimmed = CommentElidedText::new(
        field.full_source(),
        start..span.end,
        clamp(field.comment_ranges()),
    )
    .with_segments(clamp(field.segment_ranges()));
    parse_wikidot_attribute_field(&trimmed, numbered)
}

fn parse_wikidot_attribute_field<'t>(
    field: &CommentElidedText<'t>,
    numbered: &dyn Fn() -> Option<WikidotAttributeTables>,
) -> Arguments<'t> {
    let source = field.source();
    let span = field.span();
    let mut comment_mask = vec![false; source.len()];
    for comment in field.comment_ranges() {
        let start = comment.start.saturating_sub(span.start).min(source.len());
        let end = comment.end.saturating_sub(span.start).min(source.len());
        comment_mask[start..end].fill(true);
    }
    let mut elision_mask = comment_mask.clone();
    for segment in field.segment_ranges() {
        let start = segment.start.saturating_sub(span.start).min(source.len());
        let end = segment.end.saturating_sub(span.start).min(source.len());
        elision_mask[start..end].fill(true);
    }
    for range in wikidot_head_formfeed_garble_ranges(source) {
        comment_mask[range.clone()].fill(true);
        elision_mask[range].fill(true);
    }

    let bytes = source.as_bytes();
    let mut delimiters = Vec::new();
    for index in 0..bytes.len().saturating_sub(1) {
        if bytes[index] == b'='
            && bytes[index + 1] == b'"'
            && elision_mask
                .get(index..)
                .is_some_and(|mask| mask.starts_with(&[false, false]))
        {
            delimiters.push(index);
        }
    }

    let mut arguments = Arguments::new_case_sensitive();
    let trimmed_source = wikidot_trim_argument_fragment(source);
    if trimmed_source.starts_with('=') {
        arguments.mark_empty_key_present();
    }

    let first_delimiter = delimiters.first().copied().unwrap_or(source.len());
    let mut key = wikidot_attribute_key(field, &comment_mask, 0..first_delimiter);
    for (delimiter_index, delimiter) in delimiters.iter().copied().enumerate() {
        let segment_start = delimiter + 2;
        let segment_end = delimiters
            .get(delimiter_index + 1)
            .copied()
            .unwrap_or(source.len());
        let quote = (segment_start..segment_end)
            .rev()
            .find(|index| bytes[*index] == b'"' && !elision_mask[*index]);
        let (value_range, next_key_range) = match quote {
            Some(quote) => (segment_start..quote, quote + 1..segment_end),
            None => {
                let next_key_start = source
                    .get(segment_start..segment_end)
                    .and_then(|segment| segment.chars().next())
                    .map_or(segment_end, |character| {
                        segment_start + character.len_utf8()
                    });
                (segment_start..segment_start, next_key_start..segment_end)
            }
        };
        let absolute_range = span.start + value_range.start..span.start + value_range.end;
        let value = field.elide_range(absolute_range.clone());
        let raw_elided = wikidot_attribute_value_raw_elides(&value);
        let href_encoded = if key.eq_ignore_ascii_case("href") {
            wikidot_encoded_href_atrun_value(field, absolute_range.clone(), numbered)
        } else {
            None
        };
        if key.is_empty() {
            arguments.mark_empty_key_present();
        } else {
            let value = if let Some(value) = href_encoded {
                Cow::Owned(value)
            } else if raw_elided {
                wikidot_encoded_attribute_value(field, absolute_range, numbered)
                    .map_or(Cow::Borrowed(""), Cow::Owned)
            } else {
                wikidot_stripslashes(value)
            };
            let whitespace_only = !value.is_empty()
                && value.chars().all(|character| {
                    matches!(character, ' ' | '\t' | '\n' | '\r')
                        || matches!(character, '\u{0000}'..='\u{001F}' | '\u{007F}')
                })
                && !wikidot_attribute_control_only_is_preserved(&key, &value);
            arguments.insert_cow(key.clone(), value);
            if raw_elided {
                arguments.mark_explicit_empty(key);
            } else if whitespace_only {
                arguments.mark_whitespace_empty(key);
            }
        }
        key = wikidot_attribute_key(field, &comment_mask, next_key_range);
    }
    if key.starts_with('=') {
        arguments.mark_empty_key_present();
    }

    arguments
}

/// The runs a formfeed garbles in a Wikidot head. A formfeed outside a quoted
/// value drops the following two quoted runs, which is why
/// `[[span class="a"\x0cstyle="b"]]` keeps `class` and drops `style` while
/// `[[span\x0cclass="a"]]` has no attributes.
fn wikidot_head_formfeed_garble_ranges(head: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = head.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0;
    let mut in_quote = false;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                in_quote = !in_quote;
                index += 1;
            }
            0x0C if !in_quote => {
                let mut cursor = index + 1;
                let mut quotes = 0;
                while cursor < bytes.len() && quotes < 2 {
                    if bytes[cursor] == b'"' {
                        quotes += 1;
                    }
                    cursor += 1;
                }
                ranges.push(index..cursor);
                index = cursor;
                in_quote = false;
            }
            _ => index += 1,
        }
    }
    ranges
}

/// Encode the complete raw constructs inside an absolute source range as
/// placeholder sentinels, eliding comment and iftags-segment text, so the value
/// keeps live's placeholder bytes (used by the date format class).
fn wikidot_encoded_attribute_value(
    field: &CommentElidedText<'_>,
    range: std::ops::Range<usize>,
    numbered: &dyn Fn() -> Option<WikidotAttributeTables>,
) -> Option<String> {
    let full = field.full_source();
    let provided = numbered();
    let computed;
    let numbered: &[crate::wikidot_raw_escape::NumberedEscape] = match &provided {
        Some(tables) => tables.0.as_slice(),
        None => {
            computed = numbered_escapes(full);
            &computed
        }
    };
    let mut contained: Vec<&crate::wikidot_raw_escape::NumberedEscape> = numbered
        .iter()
        .filter(|escape| escape.start >= range.start && escape.end <= range.end)
        .collect();
    if contained.is_empty() {
        return None;
    }
    contained.sort_by_key(|escape| escape.start);

    let mut elisions: Vec<std::ops::Range<usize>> = Vec::new();
    elisions.extend(field.comment_ranges().iter().cloned());
    elisions.extend(field.segment_ranges().iter().cloned());
    elisions.sort_by_key(|elision| elision.start);

    let mut output = String::with_capacity(range.len());
    let mut cursor = range.start;
    for escape in contained {
        push_wikidot_attribute_plain(&mut output, full, cursor..escape.start, &elisions);
        push_wikidot_attribute_placeholder(&mut output, escape.ordinal);
        cursor = escape.end;
    }
    push_wikidot_attribute_plain(&mut output, full, cursor..range.end, &elisions);
    Some(output)
}

enum WikidotHrefAtrunPlacement {
    BodyFirst,
    PlaceholderFirst,
    PlaceholderOnly,
}

struct WikidotHrefAtrunEvent<'t> {
    start: usize,
    end: usize,
    ordinal: usize,
    body: Option<&'t str>,
    placement: WikidotHrefAtrunPlacement,
}

fn wikidot_encoded_href_atrun_value(
    field: &CommentElidedText<'_>,
    range: std::ops::Range<usize>,
    numbered: &dyn Fn() -> Option<WikidotAttributeTables>,
) -> Option<String> {
    let full = field.full_source();
    let provided = numbered();
    let computed;
    let computed_ranges;
    let numbered: &[crate::wikidot_raw_escape::NumberedEscape] = match &provided {
        Some(tables) => tables.0.as_slice(),
        None => {
            computed = numbered_escapes(full);
            &computed
        }
    };
    let code_ranges: &[std::ops::Range<usize>] = match &provided {
        Some(tables) => tables.1.as_slice(),
        None => {
            computed_ranges = crate::wikidot_code::active_ranges(full);
            &computed_ranges
        }
    };
    let contained: Vec<&crate::wikidot_raw_escape::NumberedEscape> = numbered
        .iter()
        .filter(|escape| escape.start >= range.start && escape.end <= range.end)
        .collect();
    let bytes = full.as_bytes();
    let mut events: Vec<WikidotHrefAtrunEvent<'_>> = Vec::new();

    for escape in contained {
        let body = (full.get(escape.start..escape.start + 2) == Some("@@")
            && full.get(escape.end - 2..escape.end) == Some("@@"))
        .then(|| full.get(escape.start + 2..escape.end - 2))
        .flatten()
        .filter(|body| !body.is_empty());
        let after_run = escape.end < range.end
            && matches!(bytes[escape.end], b'@' | b'<' | b'>')
            && !numbered.iter().any(|other| other.start == escape.end);
        let before_run = escape.start > range.start
            && bytes[escape.start - 1] == b'@'
            && !numbered.iter().any(|other| other.end == escape.start);
        let placement = if body.is_some() && after_run {
            WikidotHrefAtrunPlacement::BodyFirst
        } else if body.is_some() && before_run {
            unreachable!();
        } else {
            WikidotHrefAtrunPlacement::PlaceholderOnly
        };
        events.push(WikidotHrefAtrunEvent {
            start: escape.start,
            end: escape.end,
            ordinal: escape.ordinal,
            body,
            placement,
        });
    }

    let mut index = range.start;
    while index + 3 < range.end {
        if bytes[index] != b'@' {
            index += 1;
            continue;
        }
        let run_end = (index..range.end)
            .find(|&position| bytes[position] != b'@')
            .unwrap_or(range.end);
        if run_end - index >= 4
            && !numbered.iter().any(|escape| {
                escape.start < run_end && run_end < escape.end
                    || escape.start < index && index < escape.end
            })
            && let Some(body_len) = full
                .get(run_end..range.end)
                .and_then(|tail| tail.find("@@"))
                .filter(|&len| len > 0)
            && !full
                .get(run_end..run_end + body_len)
                .is_some_and(|body| body.contains('\n') || body.contains('\r'))
        {
            let body_start = run_end;
            let body_end = run_end + body_len;
            let ordinal = 1
                + numbered
                    .iter()
                    .filter(|escape| escape.start < index)
                    .count()
                + code_ranges.iter().filter(|code| code.start < index).count();
            events.push(WikidotHrefAtrunEvent {
                start: index,
                end: body_end + 2,
                ordinal,
                body: full.get(body_start..body_end),
                placement: WikidotHrefAtrunPlacement::PlaceholderFirst,
            });
            index = body_end + 2;
            continue;
        }
        index = run_end;
    }

    if !events.iter().any(|event| {
        !matches!(event.placement, WikidotHrefAtrunPlacement::PlaceholderOnly)
    }) {
        return None;
    }
    events.sort_by_key(|event| event.start);

    let mut elisions: Vec<std::ops::Range<usize>> = Vec::new();
    elisions.extend(field.comment_ranges().iter().cloned());
    elisions.extend(field.segment_ranges().iter().cloned());
    elisions.sort_by_key(|elision| elision.start);

    let mut output = String::with_capacity(range.len());
    let mut cursor = range.start;
    for event in events {
        push_wikidot_attribute_plain(&mut output, full, cursor..event.start, &elisions);
        match event.placement {
            WikidotHrefAtrunPlacement::BodyFirst => {
                output.push_str(event.body.unwrap_or(""));
                push_wikidot_attribute_placeholder(&mut output, event.ordinal);
            }
            WikidotHrefAtrunPlacement::PlaceholderFirst => {
                push_wikidot_attribute_placeholder(&mut output, event.ordinal);
                output.push_str(event.body.unwrap_or(""));
            }
            WikidotHrefAtrunPlacement::PlaceholderOnly => {
                push_wikidot_attribute_placeholder(&mut output, event.ordinal);
            }
        }
        cursor = event.end;
    }
    push_wikidot_attribute_plain(&mut output, full, cursor..range.end, &elisions);
    Some(output)
}

fn push_wikidot_attribute_placeholder(output: &mut String, ordinal: usize) {
    output.push(PLACEHOLDER_OPEN);
    output.push_str(&ordinal.to_string());
    output.push(PLACEHOLDER_CLOSE);
}

fn push_wikidot_attribute_plain(
    output: &mut String,
    source: &str,
    range: std::ops::Range<usize>,
    elisions: &[std::ops::Range<usize>],
) {
    let mut cursor = range.start;
    for elision in elisions {
        if elision.end <= cursor || elision.start >= range.end {
            continue;
        }
        let start = elision.start.max(cursor);
        if start > cursor {
            output.push_str(&source[cursor..start]);
        }
        cursor = elision.end.min(range.end);
    }
    if cursor < range.end {
        output.push_str(&source[cursor..range.end]);
    }
}

fn parse_wikidot_module_argument_field<'t>(
    field: &CommentElidedText<'t>,
    _numbered: &dyn Fn() -> Option<WikidotAttributeTables>,
) -> Arguments<'t> {
    let source = field.source();
    let span = field.span();
    let mut mask = vec![false; source.len()];
    for comment in field.comment_ranges() {
        let start = comment.start.saturating_sub(span.start).min(source.len());
        let end = comment.end.saturating_sub(span.start).min(source.len());
        mask[start..end].fill(true);
    }
    for segment in field.segment_ranges() {
        let start = segment.start.saturating_sub(span.start).min(source.len());
        let end = segment.end.saturating_sub(span.start).min(source.len());
        mask[start..end].fill(true);
    }

    let bytes = source.as_bytes();
    let mut arguments = Arguments::new();
    let trimmed_source = wikidot_trim_argument_fragment(source);
    if trimmed_source.starts_with('=') {
        arguments.mark_empty_key_present();
    }

    let mut index = 0;
    while index + 1 < bytes.len() {
        let quote_open = bytes[index] == b'='
            && bytes[index + 1] == b'"'
            && !mask[index]
            && !mask[index + 1];
        if !quote_open {
            index += 1;
            continue;
        }

        let mut key_start = index;
        while key_start > 0 {
            let byte = bytes[key_start - 1];
            let key_byte = byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
            if !key_byte || mask[key_start - 1] {
                break;
            }
            key_start -= 1;
        }
        if key_start == index {
            index += 1;
            continue;
        }

        let mut cursor = index + 2;
        let mut closing = None;
        while cursor < bytes.len() {
            if mask[cursor] {
                cursor += 1;
                continue;
            }
            if bytes[cursor] == b'\\' && cursor + 1 < bytes.len() {
                cursor += 2;
                continue;
            }
            if bytes[cursor] == b'"' {
                closing = Some(cursor);
                break;
            }
            cursor += 1;
        }

        let Some(closing) = closing else {
            index += 1;
            continue;
        };

        let key: &'t str = &source[key_start..index];
        let value_range = span.start + index + 2..span.start + closing;
        let value = field.elide_range(value_range);
        arguments.insert_cow(Cow::Borrowed(key), wikidot_stripslashes(value));
        index = closing + 1;
    }

    arguments
}

fn wikidot_attribute_key<'t>(
    field: &CommentElidedText<'t>,
    comment_mask: &[bool],
    range: std::ops::Range<usize>,
) -> Cow<'t, str> {
    let fragment_start = comment_mask[range.clone()]
        .iter()
        .rposition(|masked| *masked)
        .map_or(range.start, |position| range.start + position + 1);
    let span = field.span();
    let fragment_end = range.end.min(span.len());
    let elided = field
        .elide_segments_range(span.start + fragment_start..span.start + fragment_end);
    match elided {
        Cow::Borrowed(fragment) => {
            Cow::Borrowed(wikidot_trim_argument_fragment(fragment))
        }
        Cow::Owned(text) => {
            let trimmed = wikidot_trim_argument_fragment(&text);
            if trimmed.len() == text.len() {
                Cow::Owned(text)
            } else {
                Cow::Owned(trimmed.to_owned())
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum QuoteGateSegmentKind {
    InRun,
    EscapedPlain,
    EscapedQuote { depth: usize, stripped: bool },
    QuoteRow(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum QuoteGateBoundary {
    Start,
    SameRun,
    NewRun,
}

#[derive(Debug)]
pub(crate) struct QuoteGateSegment<'t> {
    pub(crate) elements: Vec<Element<'t>>,
    pub(crate) paragraph_safe: bool,
    pub(crate) kind: QuoteGateSegmentKind,
    pub(crate) boundary: QuoteGateBoundary,
    pub(crate) split_kind: ParagraphSplitKind,
}

fn quote_line_depth(text: &str, position: usize) -> usize {
    let line_start = text[..position]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let bytes = &text.as_bytes()[line_start..];
    let mut depth = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'>' => {
                depth += 1;
                index += 1;
            }
            b' ' | b'\t' if depth > 0 => {
                let mut next = index;
                while next < bytes.len() && matches!(bytes[next], b' ' | b'\t') {
                    next += 1;
                }
                if next < bytes.len() && bytes[next] == b'>' {
                    index = next;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }
    depth
}

fn distribute_quote_gate_split<'t>(
    segments: &mut Vec<QuoteGateSegment<'t>>,
    elements: Vec<Element<'t>>,
    counts: &[ParagraphSplitEntry],
) {
    if counts.iter().map(|entry| entry.0).sum::<usize>() != elements.len() {
        let current = segments
            .last_mut()
            .expect("segments always has a current segment");
        current.elements.extend(elements);
        for (_, safe, _) in counts {
            current.paragraph_safe &= safe;
        }
        return;
    }

    let kind = segments
        .last()
        .expect("segments always has a current segment")
        .kind;
    let mut elements = elements.into_iter();
    for (index, (count, safe, split_kind)) in counts.iter().enumerate() {
        if index > 0 {
            segments.push(QuoteGateSegment {
                elements: Vec::new(),
                paragraph_safe: true,
                kind,
                boundary: QuoteGateBoundary::SameRun,
                split_kind: *split_kind,
            });
        }
        let current = segments
            .last_mut()
            .expect("segments always has a current segment");
        current.elements.extend(elements.by_ref().take(*count));
        current.paragraph_safe &= safe;
    }
}

fn segment_edge_blank(element: &Element) -> bool {
    match element {
        Element::LineBreak => true,
        Element::Text(text) => text.chars().all(|ch| matches!(ch, ' ' | '\t')),
        _ => false,
    }
}

fn trim_segment_leading_blanks(segment: &mut Vec<Element>) {
    let count = segment
        .iter()
        .take_while(|element| segment_edge_blank(element))
        .count();
    segment.drain(..count);
}

fn trim_segment_trailing_blanks(segment: &mut Vec<Element>) {
    while segment.last().is_some_and(segment_edge_blank) {
        segment.pop();
    }
}

fn distribute_paragraph_split<'t>(
    segments: &mut Vec<Vec<Element<'t>>>,
    mut segment_safe: Option<&mut Vec<bool>>,
    mut segment_kinds: Option<&mut Vec<ParagraphSplitKind>>,
    elements: Vec<Element<'t>>,
    counts: &[ParagraphSplitEntry],
) {
    if counts.iter().map(|(count, _, _)| count).sum::<usize>() != elements.len() {
        segments
            .last_mut()
            .expect("segments always has a current segment")
            .extend(elements);
        if let Some(segment_safe) = segment_safe.as_deref_mut()
            && let Some(current) = segment_safe.last_mut()
        {
            for (_, safe, _) in counts {
                *current &= safe;
            }
        }
        return;
    }

    let mut elements = elements.into_iter();
    for (index, (count, safe, _)) in counts.iter().enumerate() {
        if index > 0 {
            segments.push(Vec::new());
            if let Some(segment_safe) = segment_safe.as_deref_mut() {
                segment_safe.push(true);
            }
            if let Some(segment_kinds) = segment_kinds.as_deref_mut() {
                segment_kinds.push(ParagraphSplitKind::Paragraph);
            }
        }
        segments
            .last_mut()
            .expect("segments always has a current segment")
            .extend(elements.by_ref().take(*count));
        if let Some(segment_safe) = segment_safe.as_deref_mut()
            && let Some(current) = segment_safe.last_mut()
        {
            *current &= safe;
        }
    }
}

impl<'r, 't> Parser<'r, 't> {
    pub(crate) fn wikidot_lf_line_bounds(&self, position: usize) -> (usize, usize) {
        let source = self.full_text().inner();
        let mut cache = self.shared.store.memos.borrow_mut();
        if let Some((line_start, line_end)) = cache.wikidot_lf_line_bounds
            && line_start <= position
            && position <= line_end
        {
            return (line_start, line_end);
        }
        let line_start = source[..position]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let line_end = source[position..]
            .find('\n')
            .map_or(source.len(), |offset| position + offset);
        cache.wikidot_lf_line_bounds = Some((line_start, line_end));
        (line_start, line_end)
    }

    pub(crate) fn wikidot_block_close_marker_ahead(&self) -> bool {
        let start = self.current().span_start();
        self.shared
            .store
            .memos
            .borrow_mut()
            .wikidot_first_block_close_after(start)
            .is_some()
    }

    fn block_end_head_ahead(&self, block_rule: &BlockRule) -> bool {
        let start = self.current().span_start();
        let source = self.full_text().inner();
        let mut names: Vec<&'static str> =
            block_rule_end_names(block_rule, self.settings().layout.legacy()).to_vec();
        names.extend(self.body_end_boundary_names());
        let mut cache = self.shared.store.memos.borrow_mut();
        names.iter().any(|name| {
            cache
                .first_block_close_named_after(source, name, start)
                .is_some()
        })
    }

    /// The error an unclosed Wikidot body would produce after scanning to the
    /// end of input, or `None` when the body can still close or the rule may
    /// legitimately end at a boundary. Skipping the doomed scan keeps
    /// repeated unclosed openers linear instead of quadratic.
    fn wikidot_unclosed_body_error(&self, block_rule: &BlockRule) -> Option<ParseError> {
        if self.discarding_hidden_body() {
            return None;
        }
        let native_tab =
            !self.settings().layout.legacy() && block_rule.kind == BlockKind::Tab;
        let requires_end_head = if self.settings().layout.legacy() {
            wikidot_body_requires_end_head(block_rule)
        } else {
            block_rule.kind == BlockKind::Div || native_tab
        };
        if !requires_end_head {
            return None;
        }
        if native_tab {
            if self.accepts_partial() == crate::tree::AcceptsPartial::Tab
                || self.block_end_head_ahead(block_rule)
            {
                return None;
            }
        } else if self.wikidot_block_close_marker_ahead() {
            return None;
        }
        Some(self.make_end_of_input_err())
    }

    pub(crate) fn take_wikidot_crossed_list_break_sentinel(
        &mut self,
    ) -> Result<bool, ParseError> {
        self.take_wikidot_crossed_tail_sentinel(
            crate::preproc::WIKIDOT_CROSSED_LIST_BREAK_SENTINEL,
        )
    }

    pub(crate) fn take_wikidot_crossed_ol_tail_sentinel(
        &mut self,
    ) -> Result<bool, ParseError> {
        self.take_wikidot_crossed_tail_sentinel(
            crate::preproc::WIKIDOT_CROSSED_OL_TAIL_SENTINEL,
        )
    }

    /// Consume a crossed-tail sentinel that follows a FLAT block close (the
    /// closer of a flat-pair shell, consumed by consume rather than by the
    /// block rule). The preprocessor keeps a sentinel only where live keeps
    /// the crossed frame's post-close accounting: a break for list frames
    /// (BRIEF-RM83 shapes 2/3), the closed ol anchor before a block follower,
    /// or the unclosed ol anchor tail (BRIEF-RMRES u2r-ol). Returns which
    /// sentinel was consumed.
    pub(crate) fn take_wikidot_crossed_close_sentinel(
        &mut self,
    ) -> Result<Option<crate::preproc::WikidotCrossedCloseSentinel<'t>>, ParseError> {
        if !self.settings().layout.legacy() || self.current().token != Token::LeftComment
        {
            return Ok(None);
        }
        let mut candidate = self.clone();
        let range = match consume_valid_comment(&mut candidate) {
            Ok(range) => range,
            Err(_) => return Ok(None),
        };
        let kind = match &self.full_text().inner()[range] {
            crate::preproc::WIKIDOT_CROSSED_BARE_TAIL_SENTINEL => {
                crate::preproc::WikidotCrossedCloseSentinel::Bare
            }
            crate::preproc::WIKIDOT_CROSSED_LIST_BREAK_SENTINEL => {
                crate::preproc::WikidotCrossedCloseSentinel::Break
            }
            crate::preproc::WIKIDOT_CROSSED_OL_TAIL_SENTINEL => {
                crate::preproc::WikidotCrossedCloseSentinel::OlTail
            }
            crate::preproc::WIKIDOT_CROSSED_OL_OPEN_SENTINEL => {
                crate::preproc::WikidotCrossedCloseSentinel::OlOpen
            }
            marker => {
                let Some(name) = marker
                    .strip_prefix(crate::preproc::WIKIDOT_CROSSED_BARE_CELL_PREFIX)
                    .and_then(|name| name.strip_suffix("--]"))
                    .filter(|name| {
                        ["cell", "hcell"]
                            .iter()
                            .any(|cell| name.eq_ignore_ascii_case(cell))
                    })
                else {
                    return Ok(None);
                };
                crate::preproc::WikidotCrossedCloseSentinel::BareCell(name)
            }
        };
        if candidate.current().token == Token::LineBreak {
            candidate.step()?;
        }
        self.update(&candidate);
        Ok(Some(kind))
    }

    fn take_wikidot_crossed_tail_sentinel(
        &mut self,
        expected: &str,
    ) -> Result<bool, ParseError> {
        if !self.settings().layout.legacy() || self.current().token != Token::LeftComment
        {
            return Ok(false);
        }
        let mut candidate = self.clone();
        let range = match consume_valid_comment(&mut candidate) {
            Ok(range) => range,
            Err(_) => return Ok(false),
        };
        if &self.full_text().inner()[range] != expected {
            return Ok(false);
        }
        if candidate.current().token == Token::LineBreak {
            candidate.step()?;
        }
        self.update(&candidate);
        Ok(true)
    }

    /// The raw offset where a Wikidot block head starts, including discarded
    /// control bytes the name collector consumed before the current token.
    pub(crate) fn wikidot_head_control_start(&self) -> usize {
        fn is_control(byte: u8) -> bool {
            matches!(
                byte,
                0x00..=0x08 | 0x0B..=0x0C | 0x0E..=0x1A | 0x1C..=0x1F
            )
        }

        let bytes = self.full_text().inner().as_bytes();
        let mut position = self.current().span_start();
        if self.current().token == Token::DiscardedControl {
            while position > 0 && matches!(bytes[position - 1], b' ' | b'\t') {
                position -= 1;
            }
            return position;
        }
        while position > 0 && matches!(bytes[position - 1], b' ' | b'\t') {
            position -= 1;
        }
        let mut saw_control = false;
        while position > 0 && is_control(bytes[position - 1]) {
            position -= 1;
            saw_control = true;
        }
        if !saw_control {
            return self.current().span_start();
        }
        while position > 0 && matches!(bytes[position - 1], b' ' | b'\t') {
            position -= 1;
        }
        position
    }

    fn head_starts_with_discarded_control(&self) -> bool {
        if self.current().token != Token::DiscardedControl {
            return false;
        }
        let bytes = self.full_text().inner().as_bytes();
        let start = self.current().span_start();
        (start >= 2 && bytes[start - 2] == b'[' && bytes[start - 1] == b'[')
            || (start >= 3
                && bytes[start - 3] == b'['
                && bytes[start - 2] == b'['
                && bytes[start - 1] == b'/')
    }

    /// Consume discarded control tokens (and the spaces around them) before a
    /// Wikidot head word. Live treats formfeed-like controls as separators when
    /// reading block names and head fields.
    fn skip_head_discarded_controls(&mut self) -> Result<(), ParseError> {
        let mut seen = false;
        loop {
            match self.current().token {
                Token::DiscardedControl => {
                    self.step()?;
                    seen = true;
                }
                Token::Whitespace if seen => {
                    self.step()?;
                }
                _ => break,
            }
        }
        Ok(())
    }

    pub fn get_block_name(
        &mut self,
        flag_star: bool,
    ) -> Result<BlockHeadName<'t>, ParseError> {
        self.get_block_name_bracketed(flag_star, true)
    }

    pub(crate) fn get_block_name_after_end_marker(
        &mut self,
    ) -> Result<BlockHeadName<'t>, ParseError> {
        self.get_block_name_bracketed(false, false)
    }

    fn get_block_name_bracketed(
        &mut self,
        flag_star: bool,
        consume_bracket: bool,
    ) -> Result<BlockHeadName<'t>, ParseError> {
        if consume_bracket {
            if flag_star {
                self.get_optional_token(Token::LeftBlockStar)?;
            } else {
                self.get_optional_token(Token::LeftBlock)?;
            }
        }

        // Live Wikidot requires the block name immediately after the opener
        // (`[[ span]]` stays literal); only the native layout tolerates
        // whitespace between the brackets and the name.
        if !consume_bracket || !self.settings().layout.legacy() {
            self.get_optional_space()?;
        }

        if !self.settings().layout.legacy() {
            return self.get_head_word_tracked(ParseErrorKind::BlockMissingName);
        }

        // Live's opener regexes accept a vertical tab or formfeed as the
        // separator after the name (`[[span\x0cclass="a"]]`); the scanner
        // keeps those in the collected word, so split the name there and
        // rewind the parser to the control token.
        let checkpoint = self.clone();
        let start_offset = self.current().span_start();
        let BlockHeadName {
            name,
            in_head,
            had_segment,
        } = self.get_head_word_tracked(ParseErrorKind::BlockMissingName)?;
        if let Some((split, _)) = name
            .char_indices()
            .find(|(_, character)| matches!(*character, '\u{000B}' | '\u{000C}'))
        {
            let split = start_offset + split;
            let source = self.full_text().inner();
            let prefix = source
                .get(start_offset..split)
                .filter(|prefix| !prefix.is_empty());
            if let Some(prefix) = prefix {
                self.update(&checkpoint);
                while self.current().span_start() < split {
                    self.step()?;
                }
                return Ok(BlockHeadName {
                    name: Cow::Borrowed(prefix),
                    in_head: true,
                    had_segment,
                });
            }
        }
        Ok(BlockHeadName {
            name,
            in_head,
            had_segment,
        })
    }

    pub(crate) fn head_word_is_actionable(
        &self,
        name: &str,
        borrowed: bool,
        segment: bool,
    ) -> bool {
        self.head_word_view_is_actionable(borrowed, segment, name)
    }

    pub(crate) fn head_word_view_is_actionable(
        &self,
        borrowed: bool,
        segment: bool,
        view: &str,
    ) -> bool {
        if borrowed {
            return true;
        }
        let block = if self.discarding_hidden_body() {
            super::mapping::get_block_rule_with_name(view)
        } else {
            super::mapping::get_block_rule_with_name_for_layout(
                view,
                self.settings().layout,
            )
        };
        let Some(block) = block else {
            return false;
        };
        if segment {
            head_seam_forms_block(block, self.settings().layout)
        } else {
            !head_word_never_resolves(block, self.settings().layout)
        }
    }

    fn get_head_word_raw(
        &mut self,
        kind: ParseErrorKind,
    ) -> Result<(&'t str, bool), ParseError> {
        let legacy = self.settings().layout.legacy();
        if legacy {
            self.skip_head_discarded_controls()?;
        }
        let end_conditions = [
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::RightBlock),
        ];
        let stops = &end_conditions[..];
        let rule = self.rule();
        collect_text_keep(self, rule, stops, &[], Some(kind)).map(|(name, last)| {
            let name = if self.settings().layout.legacy() {
                trim_wikidot_ascii(name)
            } else {
                name.trim()
            };
            let in_head = !matches!(last.token, Token::RightBlock);

            (name, in_head)
        })
    }

    pub fn get_head_word(
        &mut self,
        kind: ParseErrorKind,
    ) -> Result<(Cow<'t, str>, bool), ParseError> {
        let BlockHeadName { name, in_head, .. } = self.get_head_word_impl(kind, true)?;
        Ok((name, in_head))
    }

    fn get_head_word_tracked(
        &mut self,
        kind: ParseErrorKind,
    ) -> Result<BlockHeadName<'t>, ParseError> {
        self.get_head_word_impl(kind, false)
    }

    fn get_head_word_impl(
        &mut self,
        kind: ParseErrorKind,
        skip_leading_comments: bool,
    ) -> Result<BlockHeadName<'t>, ParseError> {
        if skip_leading_comments && !self.settings().layout.legacy() {
            while self.current().token == Token::LeftComment {
                let mut probe = self.clone();
                if consume_valid_comment(&mut probe).is_err() {
                    break;
                }
                self.update(&probe);
                if self.current().token == Token::Whitespace {
                    self.step()?;
                }
            }
        }
        let legacy = self.settings().layout.legacy();
        if legacy && !self.head_starts_with_discarded_control() {
            self.skip_head_discarded_controls()?;
        }
        let end_conditions = [
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::RightBlock),
        ];
        let rule = self.rule();
        let bare_anchor_fused = {
            let source = self.full_text().inner();
            let start = self.current().span_start();
            legacy
                && source[..start].ends_with("[[")
                && source[start..].starts_with('a')
                && source.as_bytes().get(start + 1) == Some(&b']')
        };
        let ResolvedText {
            text: name,
            last,
            had_segment,
        } = if bare_anchor_fused {
            collect_text_resolved_fused_tracked_asserted(
                self,
                rule,
                &end_conditions,
                &[],
                Some(kind),
            )?
        } else {
            collect_text_resolved_fused_tracked(
                self,
                rule,
                &end_conditions,
                &[],
                Some(kind),
            )?
        };
        let legacy = self.settings().layout.legacy();
        fn trim_head_word(name: &str, legacy: bool) -> &str {
            if legacy {
                trim_wikidot_ascii(name)
            } else {
                name.trim()
            }
        }
        let mut name = match name {
            Cow::Borrowed(name) => Cow::Borrowed(trim_head_word(name, legacy)),
            Cow::Owned(name) => Cow::Owned(trim_head_word(&name, legacy).to_owned()),
        };
        if matches!(name, Cow::Owned(_))
            && (name.contains(char::is_whitespace) || name.contains("]]"))
        {
            // A head word assembled across a gate seam can carry the
            // whitespace that separated it from the rest of the head. Live
            // reads such a head as its first token plus trailing tokens, so
            // keep the first token instead of failing the whole block.
            match name.find(char::is_whitespace) {
                Some(index)
                    if self.settings().layout.legacy()
                        && !name.contains("]]")
                        && self.rule().name() == "block-date" =>
                {
                    name = Cow::Owned(name[..index].to_owned());
                }
                _ => return Err(self.make_err(ParseErrorKind::RuleFailed)),
            }
        }
        let in_head = !matches!(
            last.token,
            Token::RightBlock | Token::RightBracket | Token::RightLink
        );

        Ok(BlockHeadName {
            name,
            in_head,
            had_segment,
        })
    }

    pub(crate) fn get_wikidot_block_name_with_residual_opener(
        &mut self,
    ) -> Result<(&'t str, bool), ParseError> {
        debug_assert!(self.settings().layout.legacy());
        self.get_optional_token(Token::LeftBlock)?;
        self.get_optional_space()?;

        let end_conditions = [
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::RightBlock),
            ParseCondition::current(Token::RightLink),
        ];
        let rule = self.rule();
        collect_text_keep(
            self,
            rule,
            &end_conditions,
            &[],
            Some(ParseErrorKind::BlockMissingName),
        )
        .and_then(|(name, last)| {
            if last.token != Token::RightLink || self.token_slice(last) != "]]]" {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }
            Ok((trim_wikidot_ascii(name), false))
        })
    }

    pub(crate) fn get_wikidot_end_block_with_residual(
        &mut self,
    ) -> Result<(&'t str, bool), ParseError> {
        debug_assert!(self.settings().layout.legacy());
        self.get_token(Token::LeftBlockEnd, ParseErrorKind::BlockExpectedEnd)?;
        self.get_optional_space()?;

        let end_conditions = [
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::RightBlock),
            ParseCondition::current(Token::RightLink),
        ];
        let rule = self.rule();
        let (name, last) = collect_text_keep(
            self,
            rule,
            &end_conditions,
            &[],
            Some(ParseErrorKind::BlockMissingName),
        )?;
        let residual_close_bracket = match last.token {
            Token::RightLink if self.token_slice(last) == "]]]" => true,
            Token::RightBlock => false,
            Token::Whitespace => {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }
            _ => return Err(self.make_err(ParseErrorKind::BlockExpectedEnd)),
        };
        Ok((trim_wikidot_ascii(name), residual_close_bracket))
    }

    pub fn get_end_block(&mut self) -> Result<Cow<'t, str>, ParseError> {
        self.get_token(Token::LeftBlockEnd, ParseErrorKind::BlockExpectedEnd)?;
        if self.settings().layout.legacy() {
            if self.current().token == Token::Whitespace {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }
            if let Some(name) = self.take_wikidot_fused_table_end()? {
                return Ok(Cow::Borrowed(name));
            }
        } else {
            self.get_optional_space()?;
        }

        let BlockHeadName {
            name,
            in_head,
            had_segment: segment,
        } = self.get_block_name_after_end_marker()?;
        if matches!(name, Cow::Owned(_))
            && !self.head_word_is_actionable(
                &name,
                matches!(name, Cow::Borrowed(_)),
                segment,
            )
        {
            return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
        }
        if in_head {
            if self.settings().layout.legacy()
                && self.current().token == Token::Whitespace
            {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }
            self.get_optional_space()?;
            self.get_token(Token::RightBlock, ParseErrorKind::BlockExpectedEnd)?;
        }

        Ok(name)
    }

    fn take_wikidot_fused_table_end(&mut self) -> Result<Option<&'t str>, ParseError> {
        let name = self.current_slice();
        if !name.eq_ignore_ascii_case("table")
            || self
                .look_ahead(0)
                .is_none_or(|next| next.token != Token::RightLink)
        {
            return Ok(None);
        }
        self.step_n(2)?;
        Ok(Some(name))
    }

    /// Whether the byte directly after the just-parsed close marker is ASCII
    /// whitespace or the end of input, which is what makes a Wikidot
    /// `[[/html]]` marker a real block close rather than body text.
    pub(crate) fn wikidot_html_closer_boundary_ahead(&self) -> bool {
        let text = self.full_text().inner();
        match text.as_bytes().get(self.current().span_start()) {
            None => true,
            Some(byte) => byte.is_ascii_whitespace(),
        }
    }

    pub(crate) fn wikidot_fused_end_block_ahead(&self, block_rule: &BlockRule) -> bool {
        let source = &self.full_text().inner()[self.current().span_start()..];
        let Some(rest) = source.strip_prefix("[[/") else {
            return false;
        };
        block_rule_end_names(block_rule, true).iter().any(|name| {
            let Some(after) = rest
                .get(..name.len())
                .filter(|part| part.eq_ignore_ascii_case(name))
                .map(|_| &rest[name.len()..])
            else {
                return false;
            };
            after.starts_with("]]]")
                || after
                    .strip_prefix('_')
                    .is_some_and(|stripped| stripped.starts_with("]]]"))
        })
    }

    pub(crate) fn wikidot_body_closed_with_fused_close(
        &self,
        block_rule: &BlockRule,
    ) -> bool {
        let source = &self.full_text().inner()[..self.current().span_start()];
        block_rule_end_names(block_rule, true).iter().any(|name| {
            [&format!("[[/{name}]]]"), &format!("[[/{name}_]]]")]
                .iter()
                .any(|close| {
                    source
                        .get(source.len().saturating_sub(close.len())..)
                        .is_some_and(|tail| tail.eq_ignore_ascii_case(close))
                })
        })
    }

    pub(crate) fn get_wikidot_fused_end_block(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<&'t str, ParseError> {
        self.get_token(Token::LeftBlockEnd, ParseErrorKind::BlockExpectedEnd)?;
        self.get_optional_space()?;

        let end_conditions = [
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::RightBlock),
            ParseCondition::current(Token::RightLink),
        ];
        let rule = self.rule();
        let (name, last) = collect_text_keep(
            self,
            rule,
            &end_conditions,
            &[],
            Some(ParseErrorKind::BlockMissingName),
        )?;
        let name = trim_wikidot_ascii(name);

        let base_name = name.strip_suffix('_').unwrap_or(name);
        if last.token == Token::RightLink
            && block_rule_accepts_end_name(block_rule, base_name, true)
        {
            Ok(name)
        } else {
            Err(self.make_err(ParseErrorKind::BlockExpectedEnd))
        }
    }

    fn at_wikidot_vertical_control_remainder(&self) -> bool {
        self.current().token == Token::DiscardedControl
            && matches!(self.current_slice(), "\u{000b}" | "\u{000c}")
    }

    fn at_wikidot_code_close_terminator(&self) -> bool {
        // The parser sits on the token after a `[[/code]]` end block. Live
        // Wikidot ends the code body there when the byte after the marker
        // is whitespace (the text after it is outer content) or the input
        // ends; a byte like a letter or `[` leaves the marker as body text.
        let source = self.full_text().inner();
        match source[self.current().span_start()..].bytes().next() {
            None => true,
            Some(byte) => matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c),
        }
    }

    /// Whether the parser sits at a math closer that starts its own line.
    ///
    /// Wikidot closes a math block at the first `[[/math]]` that starts its
    /// line, even when blank lines or trailing text follow. A closer on the
    /// same line as the opener or body text never closes (those shapes merge
    /// forward instead). The byte check covers every line-break token
    /// (including a lone-backslash break), which a token check cannot see
    /// once the break has been stepped over.
    fn math_closer_starts_line(&self) -> bool {
        if self.current().token != Token::LeftBlockEnd {
            return false;
        }
        self.full_text()
            .inner()
            .as_bytes()
            .get(..self.current().span_start())
            .is_some_and(|before| before.ends_with(b"\n"))
    }

    /// Whether the parser sits at a `[[/module]]` closer that begins its
    /// physical line, allowing indentation and blockquote prefixes. A closer
    /// wrapped in inline markup is literal body text on live Wikidot.
    fn wikidot_module_closer_starts_line(&self) -> bool {
        let closer = if self.current().token == Token::LeftBlockEnd {
            self.current()
        } else if self.current().token == Token::LineBreak {
            match self.look_ahead(0) {
                Some(token) if token.token == Token::LeftBlockEnd => token,
                _ => return false,
            }
        } else {
            return false;
        };
        let start = closer.span_start();
        let source = self.full_text().inner();
        let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
        source[line_start..start]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t' | b'>'))
    }

    fn at_blank_line_remainder(&self) -> bool {
        if self.current().token != Token::Whitespace {
            return false;
        }
        let source = &self.full_text().inner()[self.current().span_start()..];
        let line = match source.find(['\r', '\n']) {
            Some(index) => &source[..index],
            None => source,
        };
        line.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
    }

    /// After a line-anchored `[[/math]]`, live sometimes keeps the **next**
    /// wrapped paragraph's first visible line with a leading `<br />` when
    /// the closer line's suffix (bytes after `]]` before the newline) is
    /// whitespace but not exactly one ASCII space. Measured on
    /// sandbox-for-codex PagePreview 2026-11-06.
    fn wikidot_note_math_closer_line_suffix_for_br(&mut self) {
        if !self.settings().layout.legacy()
            || self.discarding_hidden_body()
            || self.in_footnote()
        {
            return;
        }
        let text = self.full_text().inner();
        let tail = text.get(self.current().span_start()..).unwrap_or("");
        let rest_line = tail.split(['\n', '\r']).next().unwrap_or("");
        let wants_br = !rest_line.is_empty()
            && rest_line.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r'))
            && rest_line != " ";
        self.set_wikidot_math_closer_line_br_prefix(wants_br);
    }

    pub(crate) fn wikidot_at_joined_bibliography_closer(&self) -> bool {
        if self.discarding_hidden_body() || self.current().token != Token::LeftBlockEnd {
            return false;
        }
        let in_bibliography_body = if self.settings().layout.legacy() {
            self.in_wikidot_bibliography_body()
        } else {
            self.in_bibliography_parse_body()
        };
        if !in_bibliography_body {
            return false;
        }
        const CLOSER: &str = "[[/bibliography]]";
        let source = self.full_text().inner();
        let start = self.current().span_start();
        source
            .get(start..start + CLOSER.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(CLOSER))
    }

    pub(crate) fn wikidot_bibliography_split_at_enclosing_closer(&mut self) -> bool {
        if !self.settings().layout.legacy()
            || self.discarding_hidden_body()
            || self.current().token != Token::LeftBlockEnd
        {
            return false;
        }
        let mut probe = self.clone();
        let Ok(raw_name) = probe.get_end_block() else {
            return false;
        };
        let name = raw_name.strip_suffix('_').unwrap_or(&raw_name);
        if ![
            "cell", "hcell", "row", "table", "li", "ul", "ol", "tab", "tabview", "tabs",
        ]
        .iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
        {
            return false;
        }
        if !self.wikidot_ancestor_boundary_accepts(name) {
            return false;
        }
        self.wikidot_note_bibliography_split_closer()
    }

    fn wikidot_note_bibliography_split_closer(&mut self) -> bool {
        if !self.later_line_bibliography_closer() {
            return false;
        }
        self.set_bibliography_split_tail(true);
        true
    }

    fn later_line_bibliography_closer(&self) -> bool {
        const CLOSER: &str = "[[/bibliography]]";
        let source = self.full_text().inner();
        let mut rest = &source[self.current().span_start()..];
        loop {
            let Some(index) = rest
                .as_bytes()
                .windows(CLOSER.len())
                .position(|window| window.eq_ignore_ascii_case(CLOSER.as_bytes()))
            else {
                return false;
            };
            let after = &rest[index + CLOSER.len()..];
            let line = after.split(['\n', '\r']).next().unwrap_or("");
            if line.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
                return true;
            }
            rest = &rest[index + CLOSER.len()..];
        }
    }

    fn wikidot_footnote_marked_close_byte(&self) -> Option<usize> {
        if !self.start_of_line() {
            return None;
        }
        let source = self.full_text().inner();
        let start = self.current().span_start();
        let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
        if line_start != start {
            return None;
        }
        let line_end = source[start..]
            .find(['\n', '\r'])
            .map_or(source.len(), |index| start + index);
        let line = &source[start..line_end];
        let close_offset = line.find("[[/footnote]]")?;
        if !line[close_offset + "[[/footnote]]".len()..]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
        {
            return None;
        }
        let raw_prefix = &line[..close_offset];
        let prefix = raw_prefix.trim_end_matches([' ', '\t']);
        let marker_count = |prefix: &str, marker: char| {
            !prefix.is_empty() && prefix.chars().all(|ch| ch == marker)
        };
        let heading = prefix.len() <= 6 && marker_count(prefix, '+');
        let center = prefix == "=";
        let horizontal_rule = prefix.len() >= 4 && marker_count(prefix, '-');
        let content_separator = prefix.len() >= 4 && marker_count(prefix, '=');
        let clear_float = {
            let marker = prefix.trim_end_matches(['<', '>']);
            marker.len() >= 4 && marker_count(marker, '~')
        };
        let definition_term = (prefix.starts_with(": ") || prefix.starts_with(":\t"))
            && !prefix[2..].contains(':');
        let tight_quote = prefix.starts_with('>') && {
            let quote_len = prefix.bytes().take_while(|byte| *byte == b'>').count();
            let spaced_marker_only =
                raw_prefix.len() != prefix.len() && prefix.chars().all(|ch| ch == '>');
            !prefix[quote_len..].starts_with([' ', '\t']) && !spaced_marker_only
        };
        let quoted_div_close = prefix.starts_with('>')
            && prefix[1..].starts_with([' ', '\t', '>'])
            && prefix.contains("[[/div]]");
        if heading
            || center
            || horizontal_rule
            || content_separator
            || clear_float
            || definition_term
            || tight_quote
            || quoted_div_close
        {
            Some(start + close_offset)
        } else {
            None
        }
    }

    fn consume_wikidot_footnote_marked_close(
        &mut self,
        close_byte: usize,
    ) -> Result<bool, ParseError> {
        while self.current().span_start() < close_byte {
            self.step()?;
        }
        if self.current().span_start() != close_byte {
            return Ok(false);
        }
        let name = self.get_end_block()?;
        Ok(name == "footnote")
    }

    fn verify_end_block(
        &mut self,
        first_iteration: bool,
        block_rule: &BlockRule,
        restrict_quote_close: bool,
        allow_inline_quote_close: bool,
    ) -> Option<&'r ExtractedToken> {
        if block_rule.kind == BlockKind::IfTags
            && let Some(designated) = self.wikidot_iftags_body_end()
            && !self.at_designated_iftags_end(designated)
        {
            return None;
        }

        if !restrict_quote_close && block_rule.kind != BlockKind::Footnote {
            let token = self.current().token;
            let can_start_close = token == Token::LeftBlockEnd
                || (token == Token::LineBreak
                    && block_rule.accepts_newlines_outside_body
                    && !first_iteration
                    && self.look_ahead(0).is_some_and(|next| {
                        next.token == Token::LeftBlockEnd
                            || (next.token == Token::Equals
                                && matches!(
                                    block_rule.kind,
                                    BlockKind::Div | BlockKind::Collapsible
                                ))
                    }))
                || (token == Token::Equals
                    && matches!(
                        block_rule.kind,
                        BlockKind::Div | BlockKind::Collapsible
                    ));
            if !can_start_close {
                return None;
            }
        }

        self.save_evaluate_fn(|parser| {
            // Live treats an inline-wrapped `[[/module]]` as literal text,
            // not as the body closer.
            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && block_rule.kind == BlockKind::Module
                && parser.module_line_start_closer
                && !parser.wikidot_module_closer_starts_line()
            {
                return Ok(false);
            }

            if restrict_quote_close
                && allow_inline_quote_close
                && parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && block_rule.kind == BlockKind::Collapsible
                && parser.wikidot_collapsible_closed_at_deeper_quote()
            {
                parser.set_wikidot_collapsible_closed_at_deeper_quote(false);
                return Ok(true);
            }

            if block_rule.accepts_newlines_outside_body {
                if parser.settings().layout.legacy()
                    && !parser.discarding_hidden_body()
                    && block_rule.kind == BlockKind::Math
                    && !parser.math_closer_starts_line()
                {
                    return Ok(false);
                } else if !first_iteration {
                    parser.get_optional_line_break()?;
                }
            }

            if restrict_quote_close
                && parser.prepare_quote_body_line()? == QuoteBodyLineStatus::Boundary
            {
                return Ok(false);
            }
            if restrict_quote_close && !parser.quote_body_close_allowed_here() {
                let follows_only_literal_quotes =
                    parser.quote_body_close_follows_only_literal_quotes();
                let follows_tab_close = block_rule.kind == BlockKind::TabView
                    && parser.settings().layout.legacy()
                    && !parser.discarding_hidden_body()
                    && parser.quote_body_close_follows_tab_close();
                if !follows_only_literal_quotes
                    && !follows_tab_close
                    && (!allow_inline_quote_close
                        || !matches!(
                            parser.current().token,
                            Token::Quote | Token::LeftBlockEnd
                        ))
                {
                    return Ok(false);
                }
                if follows_tab_close {
                    parser.get_optional_space()?;
                }
                while parser.current().token == Token::Quote {
                    parser.step()?;
                    parser.get_optional_space()?;
                }
            }

            if restrict_quote_close
                && parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && matches!(
                    block_rule.kind,
                    BlockKind::AlignCenter
                        | BlockKind::AlignLeft
                        | BlockKind::AlignRight
                        | BlockKind::AlignJustify
                )
                && parser.quote_body_close_allowed_here()
                && matches!(
                    parser.current().token,
                    Token::BulletItem | Token::NumberedItem
                )
            {
                let mut probe = parser.clone();
                if probe.step().is_ok()
                    && probe.get_optional_space().is_ok()
                    && probe.current().token == Token::LeftBlockEnd
                {
                    parser.step()?;
                    parser.get_optional_space()?;
                }
            }

            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && block_rule.kind == BlockKind::Footnote
                && let Some(close_byte) = parser.wikidot_footnote_marked_close_byte()
                && parser.consume_wikidot_footnote_marked_close(close_byte)?
            {
                return Ok(true);
            }

            let centered_div_close = parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && matches!(block_rule.kind, BlockKind::Div | BlockKind::Collapsible)
                && parser.start_of_line()
                && parser.current().token == Token::Equals
                && parser
                    .look_ahead(0)
                    .is_some_and(|token| token.token == Token::Whitespace)
                && parser
                    .look_ahead(1)
                    .is_some_and(|token| token.token == Token::LeftBlockEnd);
            if centered_div_close {
                parser.step()?;
                parser.get_optional_space()?;
            }

            if parser.current().token != Token::LeftBlockEnd {
                return Ok(false);
            }

            let end_start = parser.current().span_start();
            if block_rule.is_list_container()
                && parser.is_wikidot_literal_list_close_at(end_start)
            {
                return Ok(false);
            }
            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && let Some(close_offset) =
                    parser.full_text().inner()[end_start..].find("]]")
            {
                let raw_close =
                    &parser.full_text().inner()[end_start..end_start + close_offset];
                if raw_close.chars().last().is_some_and(char::is_whitespace) {
                    return Ok(false);
                }
            }
            let fused_close = (parser.settings().layout.legacy()
                || block_rule.kind == BlockKind::IfTags
                || (block_rule.kind == BlockKind::Footnote
                    && parser.title_footnote_fused_end()))
                && matches!(
                    block_rule.kind,
                    BlockKind::Span
                        | BlockKind::Size
                        | BlockKind::Anchor
                        | BlockKind::Footnote
                        | BlockKind::Div
                        | BlockKind::Collapsible
                        | BlockKind::Table
                        | BlockKind::TabView
                        | BlockKind::ListUnordered
                        | BlockKind::ListOrdered
                        | BlockKind::ListItem
                        | BlockKind::IfTags
                )
                && parser.wikidot_fused_end_block_ahead(block_rule);
            let name = if fused_close {
                parser
                    .get_wikidot_fused_end_block(block_rule)
                    .map(Cow::Borrowed)?
            } else {
                parser.get_end_block()?
            };

            if centered_div_close {
                let mut remainder = parser.clone();
                if remainder.current().token == Token::Whitespace {
                    remainder.step()?;
                }
                if !matches!(
                    remainder.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                ) {
                    return Ok(false);
                }
            }

            // Live pairs a tabview closer only when it attaches directly after
            // the body's last tab closer. A closer after prose stays literal
            // content and the body keeps scanning for a later attached closer
            // (tabview/tab-stray-fails). Quoted bodies apply the same rule
            // through quote_body_close_follows_tab_close below.
            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && block_rule.kind == BlockKind::TabView
                && !restrict_quote_close
                && !parser.wikidot_tabview_close_follows_tab_close(end_start)
            {
                return Ok(false);
            }

            // A Wikidot [[html]] closer only ends the block when the next byte
            // is ASCII whitespace or the end of input; otherwise the closer text
            // is part of the raw captured body. Pinned by the saved-page
            // end-of-block matrix ([[html]]x[[/html]][[/html]] captures
            // "x[[/html]]").
            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && block_rule.kind == BlockKind::Html
                && !parser.wikidot_html_closer_boundary_ahead()
            {
                return Ok(false);
            }

            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && name.ends_with('_')
            {
                return Ok(false);
            }

            if parser.settings().layout.legacy()
                && !fused_close
                && !parser.discarding_hidden_body()
                && block_rule.is_list_rule()
                && matches!(name, Cow::Borrowed(_))
            {
                let end = parser.current().span_start();
                let source = &parser.full_text().inner()[end_start..end];
                let expected = format!("[[/{name}]]");
                if !source.eq_ignore_ascii_case(&expected) {
                    return Ok(false);
                }
                // Item 88: live treats any list close as closing any list
                // formation. An unowned-dissolve candidate probe opts into
                // cross-type list close acceptance; the exact `[[name]]`
                // spelling above already passed.
                if parser.wikidot_li_cross_list_close()
                    && (name.eq_ignore_ascii_case("ul")
                        || name.eq_ignore_ascii_case("ol"))
                    && matches!(
                        block_rule.kind,
                        BlockKind::ListUnordered | BlockKind::ListOrdered
                    )
                {
                    return Ok(true);
                }
                let is_cross_list_close = (block_rule.kind == BlockKind::ListUnordered
                    && name.eq_ignore_ascii_case("ol"))
                    || (block_rule.kind == BlockKind::ListOrdered
                        && name.eq_ignore_ascii_case("ul"));
                if !name.ends_with('_') && is_cross_list_close {
                    return Ok(true);
                }
            }

            if parser.settings().layout.legacy()
                && !fused_close
                && !parser.discarding_hidden_body()
                && block_rule.kind == BlockKind::Bibliography
                && matches!(name, Cow::Borrowed(_))
                && &parser.full_text().inner()[end_start..parser.current().span_start()]
                    != "[[/bibliography]]"
            {
                return Ok(false);
            }

            let score_close = name.ends_with('_');
            let name = name.strip_suffix('_').unwrap_or(&name);
            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && block_rule.kind != BlockKind::Bibliography
            {
                let flat_closer = parser
                    .wikidot_block_pair_at_closer_byte(end_start)
                    .is_some_and(|pair| {
                        parser.wikidot_pair_goes_flat(&pair)
                            && (pair.flat
                                || (pair.kind == crate::parsing::parser::block_pairs::WikidotBlockKind::Div
                                    && parser.wikidot_byte_on_list_item_line(pair.head_byte)))
                    });
                if flat_closer {
                    return Ok(false);
                }
            }
            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && matches!(block_rule.kind, BlockKind::Table | BlockKind::TableRow)
                && parser.wikidot_list_line_table_closer_is_item_text(end_start)
            {
                return Ok(false);
            }
            if parser.settings().layout.legacy()
                && score_close
                && block_rule.kind == BlockKind::IfTags
            {
                return Ok(false);
            }

            if parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && block_rule.kind == BlockKind::Collapsible
                && parser.in_wikidot_center_body()
                && name == "="
            {
                if restrict_quote_close {
                    parser.get_optional_space()?;
                    if !allow_inline_quote_close
                        && !token_is_body_boundary(parser.current().token)
                    {
                        return Ok(false);
                    }
                }
                parser.mark_wikidot_collapsible_content_closed();
                return Ok(true);
            }

            for end_block_name in
                block_rule_end_names(block_rule, parser.settings().layout.legacy())
            {
                let name_matches = if parser.settings().layout.legacy()
                    && block_rule.kind == BlockKind::Footnote
                {
                    name == *end_block_name
                } else {
                    name.eq_ignore_ascii_case(end_block_name)
                };
                if name_matches {
                    // Live Wikidot gives code, math, bibliography and the
                    // alignment blocks line-owned closers: trailing text
                    // after the closer voids the block. The alignment
                    // closers are strict (not even trailing blanks), while
                    // the other blocks tolerate a blank remainder.
                    let strict_line_end = matches!(
                        block_rule.kind,
                        BlockKind::AlignCenter
                            | BlockKind::AlignLeft
                            | BlockKind::AlignRight
                            | BlockKind::AlignJustify
                    );
                    let fused_footnote_close = (strict_line_end
                        || block_rule.kind == BlockKind::Bibliography)
                        && parser.in_footnote()
                        && !parser.wikidot_footnote_zone_blocks(end_start)
                        && parser.full_text().inner()[parser.current().span_start()..]
                            .starts_with("[[/footnote]]");
                    if parser.settings().layout.legacy()
                        && !parser.discarding_hidden_body()
                        && !fused_footnote_close
                        && (matches!(
                            block_rule.kind,
                            BlockKind::Code | BlockKind::Math | BlockKind::Bibliography
                        ) || strict_line_end)
                        && !(block_rule.kind == BlockKind::Math && parser.in_footnote())
                        && !((matches!(
                            parser.current().token,
                            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                        ) && !(block_rule.kind == BlockKind::Code
                            && parser.current_slice().starts_with('\\')))
                            || (!strict_line_end
                                && (parser.at_blank_line_remainder()
                                    || (block_rule.kind == BlockKind::Code
                                        && parser.at_wikidot_code_close_terminator())
                                    || (matches!(
                                        block_rule.kind,
                                        BlockKind::Code | BlockKind::Math
                                    ) && parser
                                        .at_wikidot_vertical_control_remainder())
                                    || (block_rule.kind == BlockKind::Math
                                        && parser.current().token == Token::Whitespace))))
                    {
                        return Ok(false);
                    }
                    if restrict_quote_close {
                        parser.get_optional_space()?;
                        if !allow_inline_quote_close
                            && !block_rule.is_list_container()
                            && !token_is_body_boundary(parser.current().token)
                        {
                            return Ok(false);
                        }
                    }
                    if parser.settings().layout.legacy()
                        && !parser.discarding_hidden_body()
                        && block_rule.kind == BlockKind::Div
                        && Self::wikidot_math_swallows_closer(
                            parser.full_text().inner(),
                            end_start,
                        )
                    {
                        return Ok(false);
                    }
                    if parser.settings().layout.legacy()
                        && block_rule.kind == BlockKind::Footnote
                        && parser
                            .full_text()
                            .inner()
                            .as_bytes()
                            .get(end_start + 3)
                            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
                    {
                        return Ok(false);
                    }
                    return Ok(true);
                }
            }

            Ok(false)
        })
    }

    pub(crate) fn record_wikidot_yield_orphan_closes(
        &self,
        li_depth: usize,
        list_depth: usize,
    ) {
        let mut scan = self.clone();
        let mut li_depth = li_depth;
        let mut list_depth = list_depth;
        let mut found: Vec<usize> = Vec::new();
        for _ in 0..1024 {
            match scan.current().token {
                Token::InputEnd => break,
                Token::LeftBlock | Token::LeftBlockStar => {
                    let mut probe = scan.clone();
                    if !scan.wikidot_byte_on_list_item_line(scan.current().span_start())
                        && let Ok(BlockHeadName { name, .. }) =
                            probe.get_block_name(false)
                    {
                        let name = name.strip_suffix('_').unwrap_or(&name);
                        if name.eq_ignore_ascii_case("li") {
                            li_depth += 1;
                        } else if name.eq_ignore_ascii_case("ul")
                            || name.eq_ignore_ascii_case("ol")
                        {
                            list_depth += 1;
                        }
                    }
                    if scan.step().is_err() {
                        break;
                    }
                }
                Token::LeftBlockEnd => {
                    let start = scan.current().span_start();
                    let mut probe = scan.clone();
                    let Ok(raw_name) = probe.get_end_block() else {
                        break;
                    };
                    let scored_close = raw_name.ends_with('_');
                    let name = raw_name.strip_suffix('_').unwrap_or(&raw_name);
                    let on_list_line = scan.wikidot_byte_on_list_item_line(start);
                    if !scored_close && name.eq_ignore_ascii_case("li") {
                        if !on_list_line {
                            if li_depth == 1 {
                                found.push(start);
                            }
                            li_depth = li_depth.saturating_sub(1);
                        }
                        scan.update(&probe);
                    } else if !scored_close
                        && (name.eq_ignore_ascii_case("ul")
                            || name.eq_ignore_ascii_case("ol"))
                    {
                        if !on_list_line && list_depth == 1 {
                            found.push(start);
                            scan.update(&probe);
                            break;
                        }
                        if !on_list_line {
                            list_depth = list_depth.saturating_sub(1);
                        }
                        scan.update(&probe);
                    } else if !on_list_line
                        && (name.eq_ignore_ascii_case("row")
                            || name.eq_ignore_ascii_case("hrow")
                            || name.eq_ignore_ascii_case("table"))
                    {
                        break;
                    } else {
                        scan.update(&probe);
                    }
                }
                _ => {
                    if scan.step().is_err() {
                        break;
                    }
                }
            }
            if li_depth == 0 && list_depth == 0 {
                break;
            }
        }
        if !found.is_empty() {
            self.shared
                .store
                .cursor
                .borrow_mut()
                .wikidot_yield_orphan_closes
                .extend(found);
        }
    }

    pub(crate) fn wikidot_yield_orphan_close_here(&self) -> bool {
        self.current().token == Token::LeftBlockEnd
            && self
                .shared
                .store
                .cursor
                .borrow()
                .wikidot_yield_orphan_closes
                .contains(&self.current().span_start())
    }

    pub(crate) fn at_wikidot_crossed_table_div_end(&self) -> bool {
        if self.current().token != Token::LineBreak
            || !self.in_wikidot_div_body()
            || !self
                .look_ahead(0)
                .is_some_and(|next| next.token == Token::LeftBlockEnd)
        {
            return false;
        }
        let (before, after) = self
            .full_text()
            .inner()
            .split_at(self.current().span_start());
        let mut lines = before.rsplit('\n');
        after.trim_start().starts_with("[[/div]]")
            && ["[[/table]]", "[[/row]]", "[[/cell]]", "[[/ul]]"]
                .iter()
                .all(|tag| {
                    lines
                        .next()
                        .is_some_and(|line| line.eq_ignore_ascii_case(tag))
                })
            && lines.next().is_some_and(|line| line.ends_with("[[/li]]"))
    }

    pub(crate) fn terminate_at_wikidot_list_close(
        &mut self,
        block_rule: &BlockRule,
        first_iteration: bool,
    ) -> bool {
        if self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && matches!(
                block_rule.kind,
                BlockKind::ListItem | BlockKind::ListUnordered
            )
            && self.at_wikidot_crossed_table_div_end()
        {
            return true;
        }
        if !self.settings().layout.legacy()
            || self.discarding_hidden_body()
            || block_rule.is_list_container()
            || self.accepts_partial() != crate::tree::AcceptsPartial::ListItem
        {
            return false;
        }

        let mut probe = self.clone();
        let mut stepped_line_break = false;
        if !first_iteration
            && block_rule.accepts_newlines_outside_body
            && probe.current().token == Token::LineBreak
        {
            if probe.step().is_err() {
                return false;
            }
            stepped_line_break = true;
        }
        if probe.current().token != Token::LeftBlockEnd {
            return false;
        }
        let start = probe.current().span_start();
        let Ok(raw_name) = probe.get_end_block() else {
            return false;
        };
        let end = probe.current().span_start();
        let source = &self.full_text().inner()[start..end];
        if !source.eq_ignore_ascii_case(&format!("[[/{raw_name}]]")) {
            return false;
        }
        if raw_name.ends_with('_') {
            return false;
        }
        let name = &raw_name;
        let terminates = if block_rule.is_list_item() {
            name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
        } else {
            name.eq_ignore_ascii_case("li")
                || name.eq_ignore_ascii_case("ul")
                || name.eq_ignore_ascii_case("ol")
        };
        if !terminates {
            return false;
        }

        if block_rule.kind == BlockKind::Bibliography {
            self.wikidot_note_bibliography_split_closer();
        }

        if stepped_line_break && self.step().is_err() {
            unreachable!("stepped line break already proved next token exists");
        }
        self.record_wikidot_crossed_close(block_rule.name);
        // u10: a body terminated by the item's own `[[/li]]` close with
        // the break pending keeps its final paragraph's trailing break;
        // any list-close termination suppresses the item/list
        // trailing-break pushes. Div/collapsible share the note family;
        // analog probe g7 (code swallowed) excluded.
        if matches!(
            block_rule.kind,
            BlockKind::Note | BlockKind::Div | BlockKind::Collapsible
        ) {
            self.record_wikidot_cross_list_terminated_body();
            if stepped_line_break && name.eq_ignore_ascii_case("li") {
                let closer_byte = self.current().span_start();
                self.record_wikidot_cross_li_terminated_at(closer_byte);
            }
        }
        if block_rule.kind == BlockKind::Note {
            self.set_pending_note_list_closer(true);
        }
        true
    }

    fn take_wikidot_li_pair(
        queue: &mut std::collections::VecDeque<usize>,
        heads: &[crate::parsing::parser::WikidotLiHead],
        after_close: &Self,
        depth: usize,
    ) -> Option<usize> {
        let floor = queue.front().and_then(|pos| {
            heads
                .iter()
                .find(|head| head.pos == *pos)
                .map(|head| head.depth)
        });
        let innermost = floor
            .is_some_and(|floor| after_close.wikidot_li_close_before_floor(depth, floor));
        if innermost {
            queue.pop_back()
        } else {
            queue.pop_front()
        }
    }

    fn wikidot_li_close_before_floor(&self, mut depth: usize, floor: usize) -> bool {
        let mut scan = self.clone();
        loop {
            if scan.current().token == Token::InputEnd || scan.at_hard_body_end_boundary()
            {
                return false;
            }
            match scan.current().token {
                Token::LeftBlock => {
                    let mut probe = scan.clone();
                    if let Ok(BlockHeadName { name, .. }) = probe.get_block_name(false) {
                        let name = name.strip_suffix('_').unwrap_or(&name);
                        if name.eq_ignore_ascii_case("ul")
                            || name.eq_ignore_ascii_case("ol")
                        {
                            depth += 1;
                        }
                    }
                    if scan.step().is_err() {
                        return false;
                    }
                }
                Token::LeftBlockEnd => {
                    let mut probe = scan.clone();
                    if let Ok(name) = probe.get_end_block() {
                        if !name.ends_with('_')
                            && (name.eq_ignore_ascii_case("ul")
                                || name.eq_ignore_ascii_case("ol"))
                        {
                            if depth == 0 || depth - 1 < floor {
                                return false;
                            }
                            depth -= 1;
                            scan.update(&probe);
                        } else if !name.ends_with('_') && name.eq_ignore_ascii_case("li")
                        {
                            return true;
                        } else if scan.step().is_err() {
                            unreachable!();
                        }
                    } else if scan.step().is_err() {
                        return false;
                    }
                }
                _ => {
                    if scan.step().is_err() {
                        return false;
                    }
                }
            }
        }
    }

    pub(crate) fn compute_wikidot_li_pairing(&self) {
        use std::collections::{BTreeSet, VecDeque};

        let mut scan = self.clone();
        let mut depth = 0usize;
        let mut container_depth = 0usize;
        let mut queue: VecDeque<usize> = VecDeque::new();
        let mut paired: BTreeSet<usize> = BTreeSet::new();
        let mut heads: Vec<WikidotLiHead> = Vec::new();
        let mut closes: Vec<WikidotLiClose> = Vec::new();
        loop {
            if scan.current().token == Token::InputEnd || scan.at_hard_body_end_boundary()
            {
                break;
            }
            if scan.skip_discarded_iftags_segment(false) {
                continue;
            }
            match scan.current().token {
                Token::LeftBlock => {
                    let start = scan.current().span_start();
                    let mut probe = scan.clone();
                    if let Ok(BlockHeadName { name, .. }) = probe.get_block_name(false) {
                        let scored = name.ends_with('_');
                        let name = name.strip_suffix('_').unwrap_or(&name);
                        if name.eq_ignore_ascii_case("ul")
                            || name.eq_ignore_ascii_case("ol")
                        {
                            depth += 1;
                        } else if (!scored && name.eq_ignore_ascii_case("collapsible"))
                            || name.eq_ignore_ascii_case("div")
                            || name.eq_ignore_ascii_case("note")
                        {
                            container_depth += 1;
                        } else if name.eq_ignore_ascii_case("li")
                            && !(scored && container_depth > 0)
                        {
                            queue.push_back(start);
                            heads.push(WikidotLiHead { pos: start, depth });
                        }
                    }
                    if scan.step().is_err() {
                        break;
                    }
                }
                Token::LeftBlockEnd => {
                    let mut probe = scan.clone();
                    let end_name = if let Ok((name, _)) =
                        probe.get_wikidot_end_block_with_residual()
                    {
                        Ok(Cow::Borrowed(name))
                    } else {
                        probe = scan.clone();
                        probe.get_end_block()
                    };
                    match end_name {
                        Ok(name) => {
                            if !name.ends_with('_')
                                && (name.eq_ignore_ascii_case("ul")
                                    || name.eq_ignore_ascii_case("ol"))
                            {
                                if depth == 0 {
                                    break;
                                }
                                depth -= 1;
                                scan.update(&probe);
                            } else if !name.ends_with('_')
                                && name.eq_ignore_ascii_case("li")
                            {
                                let close_pos = scan.current().span_start();
                                let paired_head = Self::take_wikidot_li_pair(
                                    &mut queue, &heads, &probe, depth,
                                );
                                if let Some(head) = paired_head {
                                    paired.insert(head);
                                }
                                closes.push(WikidotLiClose {
                                    pos: close_pos,
                                    depth,
                                    paired: paired_head,
                                    prev_paired: None,
                                });
                                scan.update(&probe);
                            } else if !name.ends_with('_')
                                && (name.eq_ignore_ascii_case("collapsible")
                                    || name.eq_ignore_ascii_case("div")
                                    || name.eq_ignore_ascii_case("note"))
                            {
                                container_depth = container_depth.saturating_sub(1);
                                scan.update(&probe);
                            } else if scan.step().is_err() {
                                unreachable!();
                            }
                        }
                        Err(_) => {
                            let mut name_probe = scan.clone();
                            let recovered = if name_probe.step().is_ok() {
                                let token = name_probe.current();
                                Some(
                                    scan.full_text().inner()
                                        [token.span_start()..token.span_end()]
                                        .to_owned(),
                                )
                            } else {
                                None
                            };
                            match recovered.as_deref() {
                                Some(raw) => {
                                    if !raw.ends_with('_')
                                        && (raw.eq_ignore_ascii_case("ul")
                                            || raw.eq_ignore_ascii_case("ol"))
                                    {
                                        if depth == 0 {
                                            break;
                                        }
                                        depth -= 1;
                                    } else if !raw.ends_with('_')
                                        && raw.eq_ignore_ascii_case("li")
                                        && let Some(head) = Self::take_wikidot_li_pair(
                                            &mut queue,
                                            &heads,
                                            &name_probe,
                                            depth,
                                        )
                                    {
                                        paired.insert(head);
                                    }
                                    if scan.step().is_err() {
                                        unreachable!();
                                    }
                                }
                                None => break,
                            }
                        }
                    }
                }
                _ => {
                    if scan.step().is_err() {
                        break;
                    }
                }
            }
        }
        let mut prev_paired = None;
        for close in &mut closes {
            close.prev_paired = prev_paired;
            if close.paired.is_some() {
                prev_paired = Some(close.pos);
            }
        }
        self.set_wikidot_li_paired_heads(paired);
        self.set_wikidot_li_stream(heads, closes);
    }

    /// L85: region scan for one outer explicit list. Runs a force-close stack
    /// over div/collapsible/ul/ol/li events from after the `[[ul]]`/`[[ol]]`
    /// head to its closer. Live evidence: l-ul-li-cross, l-ul-li-closeout,
    /// l-ul-li-closein, l-ul-li-closein-c.
    fn wikidot_li_cross_head_scored(&self, byte: usize) -> bool {
        let text = self.full_text().inner();
        text.get(byte..)
            .and_then(|rest| rest.strip_prefix("[["))
            .is_some_and(|rest| {
                let name_end = rest
                    .find(|c: char| c == ']' || c.is_whitespace())
                    .unwrap_or(rest.len());
                rest[..name_end].ends_with('_')
            })
    }

    pub(crate) fn compute_wikidot_li_cross_scan(&self) {
        use crate::parsing::parser::block_pairs::{
            WikidotLiCrossKind, WikidotLiCrossScan,
        };
        use std::collections::{BTreeMap, BTreeSet, VecDeque};

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum CrossFrame {
            List,
            Li,
            Div,
            Coll,
            Note,
            Align,
        }

        let mut scan = self.clone();
        let scan_start = scan.current().span_start();
        let mut stack: Vec<(CrossFrame, usize, bool)> =
            vec![(CrossFrame::List, scan_start, false)];
        let mut li_events: BTreeSet<usize> = BTreeSet::new();
        let mut depth = 0usize;
        let mut sat: VecDeque<CrossFrame> = VecDeque::new();
        let mut pairs: BTreeMap<usize, (WikidotLiCrossKind, bool)> = BTreeMap::new();
        let mut redundant: BTreeSet<usize> = BTreeSet::new();
        let mut implicit: BTreeSet<usize> = BTreeSet::new();
        // g10: a frame closer that crosses the open list item literalises the
        // rest of the list body (see the tail branch in the loop below).
        // `tail_breach` is that closer's byte; the pending flags record which
        // force-closed frames still owe a closer, and the `*_close` locals
        // keep the tail closer live consumes for each kind (LAST `[[/li]]`,
        // FIRST `[[/ul]]`/`[[/ol]]`).
        let mut tail_breach: Option<usize> = None;
        let mut borrowed_lists_owed = 0usize;
        let mut tail_pending_li = false;
        let mut tail_pending_list = false;
        let mut tail_li_close: Option<usize> = None;
        let mut tail_list_close: Option<usize> = None;
        let mut tail_ol_close: Option<usize> = None;
        let mut tail_br_blanks: Vec<usize> = Vec::new();
        let mut tail_terminator: Option<usize> = None;
        let mut tail_region_end: Option<usize> = None;
        let mut tail_has_content = false;
        let mut align_literal_closer: Option<usize> = None;
        let mut tail_blank_before_list_close = false;
        let mut structural_region_end: Option<usize> = None;

        macro_rules! pop_through {
            ($index:expr) => {{
                while stack.len() > $index + 1 {
                    let (kind, _, seen) = stack.pop().expect("len checked");
                    if !seen {
                        sat.push_back(kind);
                    }
                }
                stack.pop();
            }};
        }

        loop {
            if scan.current().token == Token::InputEnd || scan.at_hard_body_end_boundary()
            {
                break;
            }
            if scan.skip_discarded_iftags_segment(false) {
                continue;
            }
            if scan.current().token == Token::LeftComment {
                let mut comment = scan.clone();
                if consume_valid_comment(&mut comment).is_ok() {
                    scan.update(&comment);
                } else {
                    scan.step_to_remaining(0);
                }
                continue;
            }
            // g10: after the crossed frame closer, live literalises the rest
            // of the list body. The literal tail still consumes the LAST
            // `[[/li]]` and the FIRST `[[/ul]]`/`[[/ol]]` of that tail (the
            // other closers stay literal); the tail ends at the next block
            // construct. Collect those closers here instead of running the
            // structural scan, which would pair them with the literal tail
            // heads.
            if tail_breach.is_some() {
                let pos = scan.current().span_start();
                match scan.current().token {
                    Token::LeftBlock | Token::LeftBlockStar => {
                        let mut probe = scan.clone();
                        let head_name = match probe.get_block_name(false) {
                            Ok(BlockHeadName { name, .. }) => {
                                Some(name.strip_suffix('_').unwrap_or(&name).to_string())
                            }
                            Err(_) => None,
                        };
                        let is_li = head_name
                            .as_deref()
                            .is_some_and(|name| name.eq_ignore_ascii_case("li"));
                        if !is_li {
                            let is_align = head_name.as_deref().is_some_and(|name| {
                                matches!(name, "=" | ">" | "<" | "==")
                            });
                            let mut align_literal = false;
                            let skipped_align = is_align
                                && self.wikidot_block_pair_at_head_byte(pos).is_some_and(
                                    |pair| {
                                        let mut walk = scan.clone();
                                        loop {
                                            if walk.current().token == Token::InputEnd {
                                                return false;
                                            }
                                            if walk.current().span_start()
                                                == pair.closer_byte
                                            {
                                                let mut end = walk.clone();
                                                if end.get_end_block().is_err() {
                                                    align_literal = true;
                                                    align_literal_closer =
                                                        Some(pair.closer_byte);
                                                    return false;
                                                }
                                                walk.update(&end);
                                                scan.update(&walk);
                                                return true;
                                            }
                                            let end_probe = (walk.current().token
                                                == Token::LeftBlockEnd)
                                                .then(|| walk.clone());
                                            if let Some(mut end_probe) = end_probe
                                                && let Ok(end_name) =
                                                    end_probe.get_end_block()
                                            {
                                                let end_name = end_name
                                                    .strip_suffix('_')
                                                    .unwrap_or(&end_name);
                                                if end_name.eq_ignore_ascii_case("li")
                                                    || end_name.eq_ignore_ascii_case("ul")
                                                    || end_name.eq_ignore_ascii_case("ol")
                                                {
                                                    return false;
                                                }
                                                walk.update(&end_probe);
                                            } else {
                                                walk.step_to_remaining(0);
                                            }
                                        }
                                    },
                                );
                            if !skipped_align {
                                if align_literal {
                                    tail_has_content = true;
                                    scan.update(&probe);
                                    continue;
                                }
                                break;
                            }
                        } else {
                            tail_has_content = true;
                            scan.step_to_remaining(0);
                        }
                    }
                    Token::LeftBlockEnd => {
                        let mut probe = scan.clone();
                        let Ok(raw_name) = probe.get_end_block() else {
                            if align_literal_closer != Some(pos) {
                                break;
                            }
                            for _ in 0..8 {
                                let tok = scan.current().token;
                                let _ = scan.step();
                                if matches!(tok, Token::RightBlock | Token::RightLink) {
                                    break;
                                }
                            }
                            continue;
                        };
                        let scored_close = raw_name.ends_with('_');
                        let name = raw_name.strip_suffix('_').unwrap_or(&raw_name);
                        if !scored_close && name.eq_ignore_ascii_case("li") {
                            if !self.wikidot_li_cross_byte_opaque(pos) {
                                // g10res: the vanished `[[/li]]` is the
                                // nearest one BEFORE the vanished list
                                // close (ol-li-after probe: a post-ol
                                // `[[/li]]` stays literal, so stop once
                                // the list close is set).
                                if tail_list_close.is_none() {
                                    tail_li_close = Some(pos);
                                }
                            }
                            scan.update(&probe);
                        } else if !scored_close
                            && (name.eq_ignore_ascii_case("ul")
                                || name.eq_ignore_ascii_case("ol"))
                        {
                            let is_ol = name.eq_ignore_ascii_case("ol");
                            if !self.wikidot_li_cross_byte_opaque(pos) {
                                // The vanished list closer is the FIRST of
                                // its kind in the tail (aa probe: the
                                // structural list-closer, not a later twin).
                                if tail_list_close.is_none() {
                                    tail_list_close = Some(pos);
                                    if is_ol {
                                        tail_ol_close = Some(pos);
                                    }
                                }
                                depth = depth.saturating_sub(1);
                                if depth == 0 && tail_region_end.is_none() {
                                    tail_region_end = Some(pos);
                                }
                            }
                            scan.update(&probe);
                        } else if (name.eq_ignore_ascii_case("footnote")
                            && !self.wikidot_li_cross_byte_opaque(pos))
                            || align_literal_closer == Some(pos)
                        {
                            scan.update(&probe);
                        } else {
                            tail_terminator.get_or_insert(pos);
                            break;
                        }
                    }
                    Token::Heading
                    | Token::TripleDash
                    | Token::TableColumn
                    | Token::TableColumnRight
                    | Token::TableColumnCenter
                    | Token::TableColumnTitle
                    | Token::BulletItem
                    | Token::NumberedItem
                    | Token::Quote
                    | Token::Equals => break,
                    // A blank line does not end the literal tail (t probe:
                    // the closer search continues and the blank renders as
                    // its own break).
                    Token::ParagraphBreak => {
                        if tail_pending_list && tail_list_close.is_some() {
                            tail_br_blanks.push(pos);
                        }
                        if tail_list_close.is_none() && !tail_has_content {
                            tail_blank_before_list_close = true;
                        }
                        if scan.step().is_err() {
                            break;
                        }
                    }
                    Token::LineBreak | Token::Whitespace => {
                        if scan.step().is_err() {
                            break;
                        }
                    }
                    _ => {
                        if tail_list_close.is_none() {
                            tail_has_content = true;
                        }
                        if scan.step().is_err() {
                            break;
                        }
                    }
                }
                continue;
            }
            match scan.current().token {
                Token::LeftBlock => {
                    let start = scan.current().span_start();
                    let mut probe = scan.clone();
                    if let Ok(BlockHeadName { name, .. }) = probe.get_block_name(false) {
                        let scored_open = name.ends_with('_');
                        let name = name.strip_suffix('_').unwrap_or(&name);
                        let opaque = self.wikidot_li_cross_byte_opaque(start);
                        if name.eq_ignore_ascii_case("footnote") {
                            let mut walk = scan.clone();
                            let mut in_comment = false;
                            loop {
                                if walk.step().is_err() {
                                    break;
                                }
                                let tok = walk.current().token;
                                if tok == Token::InputEnd {
                                    break;
                                }
                                if in_comment {
                                    if super::super::comment::comment_closer_token_count(
                                        &walk,
                                    )
                                    .is_some()
                                    {
                                        in_comment = false;
                                    }
                                    continue;
                                }
                                match tok {
                                    Token::LeftComment => in_comment = true,
                                    Token::LeftBlockEnd => {
                                        let mut end_probe = walk.clone();
                                        if let Ok(end_name) = end_probe.get_end_block() {
                                            let end_name = end_name
                                                .strip_suffix('_')
                                                .unwrap_or(&end_name);
                                            if end_name.eq_ignore_ascii_case("footnote") {
                                                walk.update(&end_probe);
                                                break;
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            scan.update(&walk);
                            continue;
                        }
                        if name.eq_ignore_ascii_case("ul")
                            || name.eq_ignore_ascii_case("ol")
                        {
                            depth += 1;
                            if !opaque {
                                li_events.insert(start);
                                stack.push((CrossFrame::List, start, false));
                            }
                        } else if name.eq_ignore_ascii_case("li")
                            && !(scored_open
                                && stack.iter().any(|(k, _, _)| {
                                    matches!(
                                        *k,
                                        CrossFrame::Coll
                                            | CrossFrame::Div
                                            | CrossFrame::Note
                                    )
                                }))
                        {
                            if !opaque {
                                li_events.insert(start);
                                match stack.last().map(|(kind, _, _)| *kind) {
                                    Some(CrossFrame::Li) => {
                                        stack.pop();
                                        stack.push((CrossFrame::Li, start, false));
                                    }
                                    Some(CrossFrame::Div) | Some(CrossFrame::Coll) => {
                                        stack.push((CrossFrame::List, start, false));
                                        stack.push((CrossFrame::Li, start, false));
                                        implicit.insert(start);
                                    }
                                    _ => stack.push((CrossFrame::Li, start, false)),
                                }
                            }
                        } else if name.eq_ignore_ascii_case("div") {
                            if !opaque {
                                stack.push((CrossFrame::Div, start, false));
                            }
                        } else if name.eq_ignore_ascii_case("collapsible") {
                            if !opaque {
                                stack.push((CrossFrame::Coll, start, false));
                            }
                        } else if name.eq_ignore_ascii_case("note") {
                            // d4-46 (b): notes pair first-fit, so a head whose
                            // scan closer went to an outer opener (unpaired
                            // here) stays literal and must not steal the first
                            // closer from the outer head.
                            if !opaque
                                && self.wikidot_block_pair_at_head_byte(start).is_some()
                            {
                                stack.push((CrossFrame::Note, start, false));
                            }
                        } else if (name == "="
                            || name == ">"
                            || name == "<"
                            || name == "==")
                            && !opaque
                            && self.wikidot_block_pair_at_head_byte(start).is_some()
                        {
                            stack.push((CrossFrame::Align, start, false));
                        }
                    }
                    if scan.step().is_err() {
                        break;
                    }
                }
                Token::LeftBlockEnd => {
                    let close_pos = scan.current().span_start();
                    let mut probe = scan.clone();
                    let recovered: Option<(std::borrow::Cow<'_, str>, bool)> =
                        match probe.get_end_block() {
                            Ok(name) => Some((name, true)),
                            Err(_) => {
                                let mut name_probe = scan.clone();
                                if name_probe.step().is_err() {
                                    None
                                } else {
                                    let token = name_probe.current();
                                    Some((
                                        std::borrow::Cow::Owned(
                                            scan.full_text().inner()
                                                [token.span_start()..token.span_end()]
                                                .to_owned(),
                                        ),
                                        false,
                                    ))
                                }
                            }
                        };
                    let Some((raw_name, clean)) = recovered else {
                        break;
                    };
                    let scored_close = raw_name.ends_with('_');
                    let name = raw_name.strip_suffix('_').unwrap_or(&raw_name);
                    let opaque = self.wikidot_li_cross_byte_opaque(close_pos);
                    if !scored_close
                        && (name.eq_ignore_ascii_case("ul")
                            || name.eq_ignore_ascii_case("ol"))
                    {
                        if depth == 0 {
                            if !opaque && sat.front() == Some(&CrossFrame::List) {
                                sat.pop_front();
                                redundant.insert(close_pos);
                            }
                            break;
                        }
                        depth -= 1;
                        let mut borrowed_allocated = false;
                        if borrowed_lists_owed > 0
                            && !opaque
                            && stack
                                .iter()
                                .rposition(|(kind, _, _)| *kind == CrossFrame::List)
                                == Some(0)
                        {
                            borrowed_lists_owed -= 1;
                            borrowed_allocated = true;
                            li_events.insert(close_pos);
                            for (pos, kind) in sat.iter().enumerate() {
                                if *kind == CrossFrame::List {
                                    sat.remove(pos);
                                    break;
                                }
                            }
                            redundant.insert(close_pos);
                        } else if !opaque {
                            li_events.insert(close_pos);
                            if let Some(index) = stack
                                .iter()
                                .rposition(|(kind, _, _)| *kind == CrossFrame::List)
                            {
                                pop_through!(index);
                            } else if sat.front() == Some(&CrossFrame::List) {
                                sat.pop_front();
                                redundant.insert(close_pos);
                            }
                        }
                        // L85: the region ends at its own list's closer;
                        // later blocks belong to later scans (a following
                        // `[[div]]` is not this region's breach).
                        if depth == 0 && !borrowed_allocated {
                            if stack.iter().any(|(kind, _, _)| *kind == CrossFrame::List)
                            {
                                if structural_region_end.is_none() {
                                    structural_region_end = Some(close_pos);
                                }
                            } else {
                                break;
                            }
                        }
                        if clean {
                            scan.update(&probe);
                        } else if scan.step().is_err() {
                            unreachable!();
                        }
                    } else if !scored_close && name.eq_ignore_ascii_case("li") {
                        if !opaque {
                            li_events.insert(close_pos);
                            if stack.last().map(|(kind, _, _)| *kind)
                                == Some(CrossFrame::Li)
                            {
                                stack.pop();
                            } else if sat.front() == Some(&CrossFrame::Li) {
                                sat.pop_front();
                                redundant.insert(close_pos);
                            } else if let Some(index) = stack
                                .iter()
                                .rposition(|(kind, _, _)| *kind == CrossFrame::Li)
                            {
                                stack[index].2 = true;
                                redundant.insert(close_pos);
                            }
                        }
                        if clean {
                            scan.update(&probe);
                        } else if scan.step().is_err() {
                            unreachable!();
                        }
                    } else if name.eq_ignore_ascii_case("div")
                        || name.eq_ignore_ascii_case("collapsible")
                        || name.eq_ignore_ascii_case("note")
                        || name == "="
                        || name == ">"
                        || name == "<"
                        || name == "=="
                    {
                        let is_align =
                            name == "=" || name == ">" || name == "<" || name == "==";
                        // d4-46 (b): only scan-paired note/align closers breach;
                        // orphans stay literal and must not stop the item.
                        if !opaque
                            && (name.eq_ignore_ascii_case("div")
                                || name.eq_ignore_ascii_case("collapsible")
                                || self
                                    .wikidot_block_pair_at_closer_byte(close_pos)
                                    .is_some())
                        {
                            let (frame, kind) = if name.eq_ignore_ascii_case("div") {
                                (CrossFrame::Div, WikidotLiCrossKind::Div)
                            } else if name.eq_ignore_ascii_case("collapsible") {
                                (CrossFrame::Coll, WikidotLiCrossKind::Collapsible)
                            } else if is_align {
                                (CrossFrame::Align, WikidotLiCrossKind::Align)
                            } else {
                                (CrossFrame::Note, WikidotLiCrossKind::Note)
                            };
                            let frame_matches = |stack_kind: CrossFrame| -> bool {
                                if matches!(frame, CrossFrame::Div | CrossFrame::Align) {
                                    matches!(
                                        stack_kind,
                                        CrossFrame::Div | CrossFrame::Align
                                    )
                                } else {
                                    stack_kind == frame
                                }
                            };
                            let pair_head_before_region =
                                matches!(frame, CrossFrame::Coll)
                                    && self
                                        .wikidot_block_pair_at_closer_byte(close_pos)
                                        .is_some_and(|pair| pair.head_byte < scan_start);
                            if !pair_head_before_region
                                && let Some(index) =
                                    stack.iter().rposition(|(stack_kind, _, _)| {
                                        frame_matches(*stack_kind)
                                    })
                            {
                                let open_byte = stack[index].1;
                                let balanced_note = frame == CrossFrame::Note
                                    && index + 1 == stack.len()
                                    && redundant
                                        .range(open_byte + 1..close_pos)
                                        .next()
                                        .is_none();
                                let crossed = !balanced_note
                                    && li_events
                                        .range(open_byte + 1..close_pos)
                                        .next()
                                        .is_some();
                                let crossed_borrow_only =
                                    matches!(frame, CrossFrame::Div | CrossFrame::Note)
                                        && stack[index + 1..]
                                            .iter()
                                            .any(|(k, _, _)| *k == CrossFrame::List)
                                        && stack[index + 1..].iter().all(
                                            |(k, byte, _)| {
                                                *k == CrossFrame::List
                                                    || (*k == CrossFrame::Li
                                                        && self
                                                            .wikidot_li_cross_head_scored(
                                                                *byte,
                                                            ))
                                            },
                                        );
                                pop_through!(index);
                                pairs.insert(close_pos, (kind, crossed));
                                if crossed && tail_breach.is_none() {
                                    if crossed_borrow_only {
                                        borrowed_lists_owed += 1;
                                    } else {
                                        tail_pending_li = sat
                                            .iter()
                                            .any(|kind| *kind == CrossFrame::Li);
                                        tail_pending_list = sat
                                            .iter()
                                            .any(|kind| *kind == CrossFrame::List);
                                        tail_breach = (tail_pending_li
                                            || tail_pending_list)
                                            .then_some(close_pos);
                                    }
                                }
                            } else if sat.front().is_some_and(|k| frame_matches(*k)) {
                                sat.pop_front();
                            }
                            // The frame is nowhere in stack or sat-front:
                            // this closer either still pairs with a scannable
                            // head outside the region (a genuine crossing) or
                            // is an orphan (no head anywhere). Only the former
                            // breaches and force-pops; orphans stay literal
                            // and must not stop the item or eat the break
                            // before them (note/align precedent; l1/divpair/
                            // dint orphan probes, BRIEF-F7R83 (d)).
                            else if sat.iter().any(|k| frame_matches(*k))
                                || self
                                    .wikidot_block_pair_at_closer_byte(close_pos)
                                    .is_some()
                            {
                                while let Some((stack_kind, _, seen)) = stack.pop() {
                                    if !seen {
                                        sat.push_back(stack_kind);
                                    }
                                }
                                pairs.insert(close_pos, (kind, true));
                                tail_breach = tail_breach.or_else(|| {
                                    tail_pending_li =
                                        sat.iter().any(|kind| *kind == CrossFrame::Li);
                                    tail_pending_list =
                                        sat.iter().any(|kind| *kind == CrossFrame::List);
                                    (tail_pending_li || tail_pending_list)
                                        .then_some(close_pos)
                                });
                            }
                        }
                        if clean {
                            scan.update(&probe);
                        } else if scan.step().is_err() {
                            unreachable!();
                        }
                    } else if scan.step().is_err() {
                        unreachable!();
                    }
                }
                _ => {
                    if scan.step().is_err() {
                        break;
                    }
                }
            }
        }
        let mut region_end = scan.current().span_start();
        if tail_breach.is_some() {
            // g10: mark the tail closers live consumes; the redundant-close
            // path drops them (and their following break) exactly like the
            // older front-of-queue satisfaction did.
            if tail_pending_li && let Some(close) = tail_li_close {
                redundant.insert(close);
            }
            let mut tail_join_line = None;
            if tail_pending_list && let Some(close) = tail_list_close {
                redundant.insert(close);
                tail_join_line = self.wikidot_tail_join_line(close);
            }
            let mut tail_li_pre_join = None;
            if tail_pending_li && let Some(close) = tail_li_close {
                tail_li_pre_join = self.wikidot_tail_li_pre_join(close);
            }
            let tail_ol_close = tail_pending_list.then_some(tail_ol_close).flatten();
            if let Some(end) = tail_region_end {
                region_end = end;
            }
            self.shared.store.memos.borrow_mut().wikidot_li_cross_scan =
                Some(WikidotLiCrossScan {
                    divcoll_pairs: pairs,
                    redundant,
                    implicit_li: implicit,
                    region_start: scan_start,
                    region_end,
                    tail_list_close,
                    tail_li_close,
                    tail_join_line,
                    tail_ol_close,
                    tail_li_pre_join,
                    tail_br_blanks,
                    tail_terminator,
                    tail_has_content,
                    tail_blank_before_list_close,
                });
            return;
        }
        if let Some(end) = structural_region_end {
            region_end = end;
        }
        self.shared.store.memos.borrow_mut().wikidot_li_cross_scan =
            Some(WikidotLiCrossScan {
                divcoll_pairs: pairs,
                redundant,
                implicit_li: implicit,
                region_start: scan_start,
                region_end,
                tail_list_close: None,
                tail_li_close: None,
                tail_join_line: None,
                tail_ol_close: None,
                tail_li_pre_join: None,
                tail_br_blanks: Vec::new(),
                tail_terminator: None,
                tail_has_content: false,
                tail_blank_before_list_close: false,
            });
    }

    /// g10: when the swallowed tail `[[/ul]]`/`[[/ol]]` is preceded by a
    /// literal text line, live joins the following line onto it (the vanished
    /// closer eats the break before it): g10b `z[[/div]]`, g10x1
    /// `w[[/div]]`, closein `EG`. A marker line (another closer) and a blank
    /// line do not join.
    fn wikidot_tail_join_line(&self, close: usize) -> Option<usize> {
        let source = self.full_text().inner();
        let line_start = source[..close.min(source.len())]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        if line_start == 0 {
            return None;
        }
        let prev_end = line_start - 1;
        let prev_start = source[..prev_end].rfind('\n').map_or(0, |index| index + 1);
        // A closer in the middle of a line eats only its following break
        // (z probe: `q [[/ul]]` keeps `q `); the join is for an own-line
        // closer whose preceding physical line is literal text.
        let mut own_line =
            source[line_start..close.min(source.len())].trim_start_matches([' ', '\t']);
        while let Some(rest) = own_line.strip_prefix('>') {
            own_line = rest.trim_start_matches([' ', '\t']);
        }
        if !own_line.is_empty() {
            return None;
        }
        let prev = source[prev_start..prev_end].trim_matches([' ', '\t', '\r']);
        if prev.is_empty() {
            return None;
        }
        let mut marker = prev;
        while let Some(rest) = marker.strip_prefix('>') {
            marker = rest.trim_start_matches([' ', '\t']);
        }
        if let Some(inner) = marker.strip_prefix("[[")
            && let Some(inner) = inner.strip_suffix("]]")
            && !inner.contains("[[")
            && !inner.contains("]]")
        {
            return None;
        }
        Some(line_start)
    }

    fn wikidot_tail_line_of(&self, byte: usize) -> Option<(usize, usize)> {
        let source = self.full_text().inner();
        let byte = byte.min(source.len());
        let line_start = source[..byte].rfind('\n').map_or(0, |index| index + 1);
        let line_end = source[byte..]
            .find('\n')
            .map_or(source.len(), |offset| byte + offset);
        Some((line_start, line_end))
    }

    fn wikidot_tail_own_line_is(
        &self,
        line_start: usize,
        line_end: usize,
        name: &str,
    ) -> bool {
        let source = self.full_text().inner();
        let Some(line) = source.get(line_start..line_end.min(source.len())) else {
            return false;
        };
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        trimmed
            .strip_prefix("[[/")
            .and_then(|inner| inner.strip_suffix("]]"))
            .is_some_and(|inner| inner.eq_ignore_ascii_case(name))
    }

    /// g10res: when the vanished tail `[[/li]]` ends a run of 3+
    /// consecutive own-line `[[/li]]`s, live also eats the break before it
    /// (after the last literal `[[/li]]`): q-three-li and four-li probes.
    /// Shorter runs, spread closers and mid-line closers keep that break
    /// (g10i, three-li-spread and w-ul-sameline probes). Returns the
    /// vanished closer's line start, like `wikidot_tail_join_line`.
    fn wikidot_tail_li_pre_join(&self, close: usize) -> Option<usize> {
        let (line_start, line_end) = self.wikidot_tail_line_of(close)?;
        if line_start == 0 {
            return None;
        }
        if !self.wikidot_tail_own_line_is(line_start, line_end, "li") {
            return None;
        }
        let (prev_start, prev_end) =
            self.wikidot_tail_line_of(line_start.checked_sub(1)?)?;
        if !self.wikidot_tail_own_line_is(prev_start, prev_end, "li") {
            return None;
        }
        let (prev2_start, prev2_end) =
            self.wikidot_tail_line_of(prev_start.checked_sub(1)?)?;
        if !self.wikidot_tail_own_line_is(prev2_start, prev2_end, "li") {
            return None;
        }
        Some(line_start)
    }

    fn wikidot_li_cross_byte_opaque(&self, byte: usize) -> bool {
        if self.lost_owner_literal_range_end(byte).is_some() {
            return true;
        }
        if self.wikidot_byte_on_list_item_line(byte) {
            return true;
        }
        if self.wikidot_head_on_table_row_line(byte) {
            return true;
        }
        if self.wikidot_byte_in_quote_run(byte) {
            return true;
        }
        false
    }

    pub(crate) fn wikidot_li_cross_pair_at(
        &self,
        closer_byte: usize,
    ) -> Option<(
        crate::parsing::parser::block_pairs::WikidotLiCrossKind,
        bool,
    )> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()?
            .divcoll_pairs
            .get(&closer_byte)
            .copied()
    }

    pub(crate) fn wikidot_li_cross_region_start(&self) -> Option<usize> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .map(|scan| scan.region_start)
    }

    pub(crate) fn wikidot_li_cross_redundant_at(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.redundant.contains(&byte))
    }

    pub(crate) fn wikidot_li_cross_implicit_li_at(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.implicit_li.contains(&byte))
    }

    /// g10: whether `byte` is the swallowed `[[/ul]]`/`[[/ol]]` of a crossed
    /// list tail (consumed by the redundant-close path).
    pub(crate) fn wikidot_li_cross_tail_list_at(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.tail_list_close == Some(byte))
    }

    /// g10: whether the line break ending at `end` is the one the swallowed
    /// tail list closer eats, joining its follower onto the literal text line
    /// before it (g10b `z[[/div]]`).
    pub(crate) fn wikidot_li_cross_tail_join_break_at(&self, end: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.tail_join_line == Some(end))
    }

    pub(crate) fn wikidot_li_cross_tail_li_at(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.tail_li_close == Some(byte))
    }

    pub(crate) fn wikidot_li_cross_tail_ol_at(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.tail_ol_close == Some(byte))
    }

    pub(crate) fn wikidot_li_cross_tail_li_pre_join_break_at(&self, end: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.tail_li_pre_join == Some(end))
    }

    /// g10res: whether the blank at `byte` sits after the vanished list
    /// close of a crossed tail (t-blank-in-tail probe: kept in-paragraph as
    /// its own break instead of splitting).
    pub(crate) fn wikidot_li_cross_tail_blank_at(&self, byte: usize) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.tail_br_blanks.contains(&byte))
    }

    /// g10res: the first non-list closer ending the crossed tail, if any
    /// (u probe: the outer frame's real closer).
    pub(crate) fn wikidot_li_cross_tail_terminator(&self) -> Option<usize> {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()?
            .tail_terminator
    }

    pub(crate) fn wikidot_li_cross_tail_has_content(&self) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.tail_has_content)
    }

    pub(crate) fn wikidot_li_cross_tail_blank_before_list_close(&self) -> bool {
        self.shared
            .store
            .memos
            .borrow()
            .wikidot_li_cross_scan
            .as_ref()
            .is_some_and(|scan| scan.tail_blank_before_list_close)
    }

    pub(crate) fn wikidot_li_cross_clear(&self) {
        self.shared.store.memos.borrow_mut().wikidot_li_cross_scan = None;
    }

    /// L85: whether the line starting at the current line break carries
    /// content. Used for post-list break/bareness decisions. A line led by
    /// a block closer is a structural boundary, not same-para content
    /// (live keeps the break before an orphan closer: div/list-item-end).
    /// Whether the break token under the cursor spans a blank line
    /// (two or more newlines) rather than a single line break.
    pub(crate) fn wikidot_current_break_spans_blank(&self) -> bool {
        let token = self.current();
        if !matches!(token.token, Token::LineBreak | Token::ParagraphBreak) {
            return false;
        }
        let text = self.full_text().inner();
        let run = text.get(token.span_start()..token.span_end()).unwrap_or("");
        let bytes = run.as_bytes();
        let mut index = 0;
        let mut breaks = 0;
        while index < bytes.len() {
            match bytes[index] {
                b'\r' => {
                    breaks += 1;
                    index += 1;
                    if bytes.get(index) == Some(&b'\n') {
                        index += 1;
                    }
                }
                b'\n' => {
                    breaks += 1;
                    index += 1;
                }
                _ => index += 1,
            }
        }
        breaks >= 2
    }

    /// Whether the line after the current line break opens one of the
    /// formed blocks live precedes with a break after a nested list in
    /// an item body: a div, note, or collapsible block head, a heading,
    /// a leaf quote, or a horizontal rule (probes muse-probe-colmod-*).
    /// Code, align, tabview, and list heads do not qualify.
    pub(crate) fn wikidot_next_line_opens_list_break_block(&self) -> bool {
        if !matches!(
            self.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            return false;
        }
        let mut probe = self.clone();
        if probe.step().is_err() {
            return false;
        }
        if probe.current().token == Token::Whitespace {
            let _ = probe.get_optional_space();
        }
        match probe.current().token {
            Token::Heading | Token::TripleDash => true,
            Token::Quote => {
                Self::wikidot_post_list_quote_head_is_leaf(probe.remaining().iter())
            }
            Token::LeftBlock => probe.block_head_name_here().is_some_and(|name| {
                matches!(
                    name.trim_end_matches('_').to_ascii_lowercase().as_str(),
                    "div" | "note" | "collapsible"
                )
            }),
            _ => false,
        }
    }

    pub(crate) fn wikidot_next_line_has_content(&self) -> bool {
        if self.current().token != Token::LineBreak {
            return false;
        }
        let legacy = self.settings().layout.legacy();
        let remaining = self.remaining();
        let mut index = 0;
        while let Some(extracted) = remaining.get(index) {
            index += 1;
            match extracted.token {
                Token::Whitespace => {}
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return false;
                }
                // A line led by a block head is a structural boundary, not
                // same-paragraph content (live keeps the post-list break
                // before a following div: explicit-pre-dissolves-before-div).
                Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd => {
                    return false;
                }
                // G3: the reference deletes a comment before classification,
                // so a comment glued to the follower line classifies by what
                // follows it, not as content itself. A comment with no
                // terminator stays opaque and counts as content, as before.
                Token::LeftComment if legacy => {
                    let Some(window) = TokenWindow::from_slice(
                        &remaining[index - 1..],
                        self.full_text().inner(),
                    ) else {
                        unreachable!();
                    };
                    match comment_bridge_end(window) {
                        Some(end) => index += end - 1,
                        None => return true,
                    }
                }
                _ => return true,
            }
        }
        false
    }

    /// L85/pw65a: whether any content follows the current line break,
    /// skipping blank lines. Block-led lines (incl. heading/quote heads)
    /// remain structural boundaries; input end is not content. Used only
    /// for marker-closer or stash-formed lists: live renders their prose
    /// follower as a paragraph (and drops the anchor chrome) regardless of
    /// how many blank lines precede it.
    pub(crate) fn wikidot_next_line_has_content_skipping_blanks(&self) -> bool {
        if !matches!(
            self.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            return false;
        }
        for extracted in self.remaining() {
            match extracted.token {
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => {}
                Token::InputEnd => return false,
                // A line led by a block head is a structural boundary, not
                // prose content (live keeps the anchor before a following
                // div: muse-probe-pw65a6/o5-ml-div).
                Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd => {
                    return false;
                }
                // Live keeps the anchor before a following heading
                // (muse-probe-pw65a7/o5-blank-heading); headings force this
                // conservative split, code blocks would want a drop
                // (muse-probe-pw65a7/o5-blank-codeblock) and stay divergent
                // (recorded in the lane record).
                Token::Heading | Token::Equals | Token::Quote => return false,
                _ => return true,
            }
        }
        false
    }

    /// HMFOL: whether the line starting at the current line break is led by
    /// a keep-class block head (heading, leaf quote, `----`). Live keeps the
    /// post-list break before these (saved-page probes `muse-probe-hmfol-*`:
    /// `ul/ol-adj-h1/h2/h6/hr/quote`). The taxonomy mirrors the stash-chrome
    /// keep class (`wikidot_stash_follower_chrome`); `=`-led lines stay on
    /// the drop path (an `= x` line is a centered paragraph, not a
    /// keep-class block, and is unprobed). A `>` line that opens another
    /// block (list, table, `[[`-block, …) is not a leaf quote: live drops
    /// the break there (e.g. the hoisted quote-list pin keeps one break).
    pub(crate) fn wikidot_next_line_is_post_list_keep_head(&self) -> bool {
        if self.current().token != Token::LineBreak {
            return false;
        }
        let legacy = self.settings().layout.legacy();
        let remaining = self.remaining();
        let mut index = 0;
        loop {
            let Some(extracted) = remaining.get(index) else {
                return false;
            };
            index += 1;
            match extracted.token {
                Token::Whitespace => {}
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return false;
                }
                Token::Heading | Token::TripleDash => return true,
                Token::Quote => {
                    return Self::wikidot_post_list_quote_head_is_leaf(
                        remaining[index..].iter(),
                    );
                }
                // G3: the reference deletes a comment before classification,
                // so a comment glued to a keep-class head still keeps the
                // break. A comment with no terminator stays opaque and is
                // not a keep head, as before.
                Token::LeftComment if legacy => {
                    let Some(window) = TokenWindow::from_slice(
                        &remaining[index - 1..],
                        self.full_text().inner(),
                    ) else {
                        unreachable!();
                    };
                    match comment_bridge_end(window) {
                        Some(end) => index += end - 1,
                        None => return false,
                    }
                }
                _ => return false,
            }
        }
    }

    /// Whether the next non-blank line after the current break is a center
    /// line (the `= ` head the center rule claims). Used to drop the
    /// post-list blank-gap break before a centered paragraph; live renders
    /// `[[/ul]]\n\n= c` as `</ul><p style="text-align: center;">c</p>` with
    /// no break between.
    pub(crate) fn wikidot_next_skipping_blanks_is_center_line(&self) -> bool {
        let mut saw_blank = self.current().token == Token::ParagraphBreak;
        let mut remaining = self.remaining().iter();
        while let Some(extracted) = remaining.next() {
            match extracted.token {
                Token::Whitespace | Token::LineBreak => {}
                Token::ParagraphBreak => saw_blank = true,
                Token::Equals => {
                    return saw_blank
                        && remaining
                            .next()
                            .is_some_and(|next| next.token == Token::Whitespace);
                }
                _ => return false,
            }
        }
        false
    }

    /// Whether the quote-led follower line is a leaf quote (no block head
    /// after the `>` run): only then does live keep the post-list break.
    fn wikidot_post_list_quote_head_is_leaf(
        remaining: impl Iterator<Item = &'r crate::parsing::token::ExtractedToken>,
    ) -> bool {
        for extracted in remaining {
            match extracted.token {
                Token::Whitespace => {}
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return false;
                }
                Token::Quote => return true,
                Token::LeftBlock
                | Token::LeftBlockStar
                | Token::LeftBlockEnd
                | Token::BulletItem
                | Token::NumberedItem
                | Token::Heading
                | Token::Equals
                | Token::TripleDash
                | Token::TableColumn
                | Token::TableColumnRight
                | Token::TableColumnCenter
                | Token::TableColumnTitle
                | Token::ClearFloatLeft
                | Token::ClearFloatRight
                | Token::ClearFloatBoth => return false,
                _ => return true,
            }
        }
        false
    }

    /// BF79 (e-residual): classify the first content after a stash-formed
    /// list's close for anchor-chrome emission (saved-page probes
    /// muse-probe-bf79-*). Live keeps the stash chrome CLOSED before an
    /// immediate structural block (heading, hr, quote, multiline
    /// div/note/collapsible), drops it before raw/math code blocks,
    /// single-line containers (which become literal paragraph text),
    /// prose, tables, and across a blank line. End of input keeps the
    /// current unclosed chrome.
    pub(crate) fn wikidot_stash_follower_chrome(&self) -> WikidotStashFollowerChrome {
        use WikidotStashFollowerChrome as Chrome;
        if !matches!(
            self.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            return Chrome::EndOfInput;
        }
        let mut newlines = if self.current().token == Token::ParagraphBreak {
            2
        } else {
            1
        };
        let remaining = self.remaining();
        let mut index = 0_usize;
        loop {
            let Some(extracted) = remaining.get(index) else {
                return Chrome::EndOfInput;
            };
            match extracted.token {
                Token::Whitespace => {}
                Token::LineBreak => newlines += 1,
                Token::ParagraphBreak => newlines += 1,
                Token::InputEnd => return Chrome::EndOfInput,
                Token::Heading | Token::Equals | Token::Quote | Token::TripleDash => {
                    return if newlines >= 2 {
                        Chrome::Drop
                    } else {
                        Chrome::KeepClosed
                    };
                }
                Token::LeftMath => return Chrome::Drop,
                Token::LeftBlock | Token::LeftBlockStar => {
                    let mut scan = index + 1;
                    if remaining
                        .get(scan)
                        .is_some_and(|token| token.token == Token::Whitespace)
                    {
                        scan += 1;
                    }
                    let mut name = String::new();
                    let head_end = loop {
                        let Some(token) = remaining.get(scan) else {
                            return Chrome::Drop;
                        };
                        match token.token {
                            Token::Whitespace | Token::RightBlock => break scan,
                            Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::InputEnd
                            | Token::LeftBlock
                            | Token::LeftBlockStar
                            | Token::LeftBlockEnd => return Chrome::Drop,
                            _ => name.push_str(self.token_slice(token)),
                        }
                        scan += 1;
                    };
                    let name =
                        name.strip_suffix('_').unwrap_or(&name).to_ascii_lowercase();
                    // A container whose close lands on the same line
                    // becomes literal paragraph text on live: chrome drops.
                    let mut single_line = false;
                    let mut probe = head_end + 1;
                    while let Some(token) = remaining.get(probe) {
                        match token.token {
                            Token::LeftBlockEnd => {
                                single_line = true;
                                break;
                            }
                            Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::InputEnd => break,
                            _ => {}
                        }
                        probe += 1;
                    }
                    if single_line {
                        return Chrome::Drop;
                    }
                    match name.as_str() {
                        "code" | "raw" | "math" => return Chrome::Drop,
                        "div" | "note" | "collapsible" => {
                            return if newlines >= 2 {
                                Chrome::Drop
                            } else {
                                Chrome::KeepClosed
                            };
                        }
                        _ => return Chrome::Drop,
                    }
                }
                _ => return Chrome::Drop,
            }
            index += 1;
        }
    }

    /// BL79 (e): whether the next non-blank line after the current break
    /// is led by a block head/closer. Live drops the closer-line anchor
    /// before a following block (code, div, table, …); EOF and headings
    /// keep or take different paths.
    pub(crate) fn wikidot_next_skipping_blanks_is_block(&self) -> bool {
        let at_break = matches!(
            self.current().token,
            Token::LineBreak | Token::ParagraphBreak
        );
        let tokens = self.remaining();
        let mut seen_break = at_break;
        for extracted in tokens {
            match extracted.token {
                Token::Whitespace => {}
                Token::LineBreak | Token::ParagraphBreak => {
                    seen_break = true;
                }
                Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd => {
                    return seen_break;
                }
                _ => return false,
            }
        }
        false
    }

    /// L85: stop a list body at a scan-paired div/collapsible closer whose
    /// opener is genuinely outside (closein shapes). d4-46 (b): note closers
    /// too, including flat outer heads that leave no body boundary.
    /// Scoped to list rules.
    pub(crate) fn wikidot_li_cross_foreign_stop_here(
        &self,
        block_rule: &BlockRule,
    ) -> bool {
        if !self.settings().layout.legacy() || self.discarding_hidden_body() {
            return false;
        }
        if !block_rule.is_list_rule() {
            return false;
        }
        if self.current().token != Token::LeftBlockEnd {
            return false;
        }
        let pos = self.current().span_start();
        let Some((kind, _)) = self.wikidot_li_cross_pair_at(pos) else {
            return false;
        };
        let ancestor_accepts = if matches!(
            kind,
            crate::parsing::parser::block_pairs::WikidotLiCrossKind::Align
        ) {
            ["=", ">", "<", "=="]
                .iter()
                .any(|name| self.wikidot_ancestor_boundary_accepts(name))
        } else {
            self.wikidot_ancestor_boundary_accepts(kind.boundary_name())
        };
        if !ancestor_accepts {
            // d4-46 (b): a flat [[note]] head leaves no body boundary, so an
            // outer first-fit close inside the item still stops it when its
            // scan head lies before the list region. d446-neighbors: a
            // scan-flat div/collapsible/align shell (a heading inside the item
            // makes the outer pair flat) has no body boundary either, so its
            // crossed close stops the item too; non-flat cross pairs keep the
            // recursive path.
            if let Some(pair) = self.wikidot_block_pair_at_closer_byte(pos)
                && (kind.is_note()
                    || (pair.flat && self.wikidot_li_cross_pair_crossed(pos)))
                && (!self.wikidot_li_cross_head_in_region(pair.head_byte)
                    || (matches!(
                        kind,
                        crate::parsing::parser::block_pairs::WikidotLiCrossKind::Div
                            | crate::parsing::parser::block_pairs::WikidotLiCrossKind::Align
                    ) && self
                        .wikidot_li_cross_region_start()
                        .is_some_and(|start| self.wikidot_flat_pair_open_at(start))))
            {
                return true;
            }
            return false;
        }
        true
    }

    /// L85: skip (drop) a scan-redundant `[[/li]]` inside div/collapsible
    /// bodies (cross shapes). d4-46 (b): note bodies too. Consumes the
    /// closer on success.
    pub(crate) fn wikidot_li_cross_skip_redundant_here(
        &mut self,
        rule_name: &str,
    ) -> bool {
        if !self.settings().layout.legacy() || self.discarding_hidden_body() {
            return false;
        }
        if matches!(
            rule_name,
            "block-table-cell-regular"
                | "block-table-cell-header"
                | "block-table-cell-body"
        ) {
            if self.current().token != Token::LeftBlockEnd {
                return false;
            }
            let start = self.current().span_start();
            let mut probe = self.clone();
            let Ok(raw_name) = probe.get_end_block() else {
                return false;
            };
            let end = probe.current().span_start();
            let source = &self.full_text().inner()[start..end];
            if !source.eq_ignore_ascii_case(&format!("[[/{raw_name}]]")) {
                return false;
            }
            if raw_name.ends_with('_') {
                return false;
            }
            let name = &raw_name;
            if !(name.eq_ignore_ascii_case("li")
                || name.eq_ignore_ascii_case("ul")
                || name.eq_ignore_ascii_case("ol"))
            {
                return false;
            }
            if !self.wikidot_ancestor_boundary_accepts(name) {
                return false;
            }
            self.update(&probe);
            if self.current().token == Token::LineBreak {
                let _ = self.step();
            }
            return true;
        }
        if !matches!(rule_name, "block-div" | "block-collapsible" | "block-note") {
            return false;
        }
        let Some((_, probe)) = self.exact_wikidot_li_close() else {
            return false;
        };
        let pos = self.current().span_start();
        if !self.wikidot_li_cross_redundant_at(pos) {
            return false;
        }
        self.update(&probe);
        // L85: the redundant closer absorbs its line break (cross drops
        // `B`'s break before the implicit list).
        if self.current().token == Token::LineBreak {
            let _ = self.step();
        }
        true
    }

    pub(crate) fn wikidot_li_close_disposition_for_item(
        &self,
        head_pos: usize,
        close_pos: usize,
    ) -> WikidotLiCloseDisposition {
        let Some(record) = self.wikidot_li_close_record(close_pos) else {
            return WikidotLiCloseDisposition::End;
        };
        let Some(pair) = record.paired else {
            return WikidotLiCloseDisposition::Literal;
        };
        let Some(head_depth) = self.wikidot_li_head_depth(head_pos) else {
            return WikidotLiCloseDisposition::End;
        };
        if record.depth != head_depth {
            // A closer recorded deeper than the open item is only the
            // item's end when it pairs back to this item's head; a deeper
            // closer paired to a deeper head (a list head that never
            // formed, inside the literal frame) stays literal so both
            // markers render (item 88 G3: probes muse-probe-x88f-g3-*).
            if record.depth > head_depth
                && self
                    .wikidot_li_head_depth(pair)
                    .is_some_and(|pair_depth| pair_depth > head_depth)
            {
                return WikidotLiCloseDisposition::Literal;
            }
            return WikidotLiCloseDisposition::End;
        }
        let Some(pair_depth) = self.wikidot_li_head_depth(pair) else {
            return WikidotLiCloseDisposition::End;
        };
        if pair_depth < record.depth {
            return WikidotLiCloseDisposition::Silent;
        }
        if self.wikidot_li_last_paired_close() == Some(close_pos) {
            return WikidotLiCloseDisposition::End;
        }
        let base = record.prev_paired.unwrap_or(0).max(head_pos);
        let intervening = self.wikidot_li_head_between(base, close_pos, head_depth);
        if pair == head_pos {
            if intervening {
                return WikidotLiCloseDisposition::Literal;
            }
            return WikidotLiCloseDisposition::End;
        }
        if intervening {
            return WikidotLiCloseDisposition::Literal;
        }
        if self.wikidot_li_paired_head_after(close_pos, head_depth) {
            return WikidotLiCloseDisposition::End;
        }
        WikidotLiCloseDisposition::Literal
    }

    pub(crate) fn wikidot_li_listbody_close_silent(&self, close_pos: usize) -> bool {
        let Some(record) = self.wikidot_li_close_record(close_pos) else {
            return false;
        };
        let Some(pair) = record.paired else {
            return false;
        };
        self.wikidot_li_head_depth(pair)
            .is_some_and(|pair_depth| pair_depth < record.depth)
    }

    pub(crate) fn exact_wikidot_li_close_end(&self) -> Option<usize> {
        self.exact_wikidot_li_close().map(|(end, _)| end)
    }

    fn exact_wikidot_li_close(&self) -> Option<(usize, Self)> {
        if self.current().token != Token::LeftBlockEnd {
            return None;
        }
        let start = self.current().span_start();
        let mut probe = self.clone();
        let name = probe.get_end_block().ok()?;
        if !matches!(name, Cow::Borrowed(_)) {
            return None;
        }
        if !name.eq_ignore_ascii_case("li") {
            return None;
        }
        let end = probe.current().span_start();
        if !self.full_text().inner()[start..end].eq_ignore_ascii_case("[[/li]]") {
            return None;
        }
        Some((end, probe))
    }

    pub(crate) fn wikidot_nested_list_opener_ahead(&self) -> bool {
        if self.current().token != Token::LineBreak {
            return false;
        }
        if !matches!(
            self.look_ahead(0).map(|token| token.token),
            Some(Token::LeftBlock)
        ) {
            return false;
        }
        let mut probe = self.clone();
        if probe.step().is_err() {
            unreachable!();
        }
        let Ok(BlockHeadName { name, .. }) = probe.get_block_name(false) else {
            return false;
        };
        let name = name.strip_suffix('_').unwrap_or(&name);
        name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
    }

    fn wikidot_li_non_ending_close_here(
        &self,
    ) -> Option<(WikidotLiNonEndingCloseDisposition, usize, Self)> {
        if self.discarding_hidden_body() {
            return None;
        }
        if self.current().token != Token::LeftBlockEnd {
            return None;
        }
        let close_pos = self.current().span_start();
        let (end, probe) = self.exact_wikidot_li_close()?;
        let Some(Some(head)) = self.wikidot_li_collect_top() else {
            return None;
        };
        match self.wikidot_li_close_disposition_for_item(head, close_pos) {
            WikidotLiCloseDisposition::End => None,
            WikidotLiCloseDisposition::Silent => {
                Some((WikidotLiNonEndingCloseDisposition::Silent, end, probe))
            }
            WikidotLiCloseDisposition::Literal => {
                Some((WikidotLiNonEndingCloseDisposition::Literal, end, probe))
            }
        }
    }

    fn wikidot_li_non_ending_close_past_break(&self) -> bool {
        if self.discarding_hidden_body() {
            return false;
        }
        if self.current().token != Token::LineBreak {
            return false;
        }
        let mut probe = self.clone();
        if probe.step().is_err() {
            return false;
        }
        if probe.current().token != Token::LeftBlockEnd {
            return false;
        }
        let close_pos = probe.current().span_start();
        if probe.exact_wikidot_li_close_end().is_none() {
            return false;
        }
        let Some(Some(head)) = self.wikidot_li_collect_top() else {
            return false;
        };
        !matches!(
            self.wikidot_li_close_disposition_for_item(head, close_pos),
            WikidotLiCloseDisposition::End
        )
    }

    pub(crate) fn get_wikidot_li_body_segments(
        &mut self,
        block_rule: &BlockRule,
        row_tail: Option<super::blocks::WikidotListRowTail>,
    ) -> ParseResult<'r, 't, Vec<Vec<Element<'t>>>> {
        self.push_body_end_boundary(
            block_rule_end_names(block_rule, self.settings().layout.legacy()),
            block_rule.kind == BlockKind::Footnote,
        );
        let result = self.consume_wikidot_li_body_segments(block_rule, row_tail);
        self.pop_body_end_boundary();
        result
    }

    fn take_li_tail_transfer(segment: &mut Vec<Element<'t>>) -> Option<Element<'t>> {
        let last = segment.len().checked_sub(1)?;
        if !matches!(segment[last], Element::List { .. }) {
            return None;
        }
        let mut index = last;
        while index > 0 {
            index -= 1;
            match &segment[index] {
                Element::LineBreak => {}
                Element::Text(text) if text.trim().is_empty() => {}
                Element::Partial(crate::tree::PartialElement::WikidotBlockClose(
                    crate::tree::WikidotBlockCloseKind::Div { .. },
                )) => return Some(segment.remove(last)),
                _ => return None,
            }
        }
        None
    }

    fn take_li_tail_list(segment: &mut Vec<Element<'t>>) -> Option<Element<'t>> {
        let last = segment.len().checked_sub(1)?;
        if matches!(segment[last], Element::List { .. }) {
            return Some(segment.remove(last));
        }
        None
    }

    pub(crate) fn wikidot_li_closed_at_shallower_quote_line(&self) -> bool {
        if !self.settings().layout.legacy() {
            return false;
        }
        let required = match self.quote_body_required_depth() {
            Some(depth) => Some(depth),
            None => self.native_blockquote_depth(),
        };
        let Some(required) = required else {
            return false;
        };
        if required == 0 {
            return false;
        }
        let text = self.full_text().inner();
        let mut pos = self.current().span_start().min(text.len());
        if pos > 0 && text.as_bytes()[pos - 1] == b'\n' {
            pos -= 1;
        }
        let line_start = text[..pos].rfind('\n').map_or(0, |index| index + 1);
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |index| line_start + index);
        let (depth, _) =
            crate::preproc::quote_depth_and_body(&text[line_start..line_end]);
        depth < required
    }

    fn consume_wikidot_li_body_segments(
        &mut self,
        block_rule: &BlockRule,
        row_tail: Option<super::blocks::WikidotListRowTail>,
    ) -> ParseResult<'r, 't, Vec<Vec<Element<'t>>>> {
        let mut segments: Vec<Vec<Element<'t>>> = vec![Vec::new()];
        let mut all_errors = Vec::new();
        let mut paragraph_safe = true;
        let mut first = true;
        let span_depth_at_start = self.wikidot_span_body_depth();
        let scored_span_depth_at_start = self.wikidot_scored_span_body_depth();

        loop {
            if block_rule.is_list_item()
                && self.current().token == Token::LeftBlock
                && self
                    .wikidot_consumed_li_close()
                    .is_some_and(|byte| byte <= self.current().span_start())
            {
                let mut probe = self.clone();
                if let Ok(BlockHeadName { name, .. }) = probe.get_block_name(false)
                    && name.eq_ignore_ascii_case("li")
                {
                    return Ok(crate::parsing::ParseSuccess::new(
                        segments,
                        all_errors,
                        paragraph_safe,
                    ));
                }
            }
            if self.quotes_then_block_end(block_rule) {
                let prefix = self.take_quoted_closer_marks()?;
                // BRIEF-BL69b: when this LI body tolerated a blank before
                // this deeper `[[/li]]` close, live pairs the close but
                // does not absorb the close line's quote prefix into the
                // item — all but the one pairing quote reappears as
                // remnant text in the fresh quote run. Count them (the
                // prefix's `>` chars minus one) and carry the count in
                // the scan cache.
                let blank_in_li_body = self.wikidot_quote_boundary_blank_in_li_body()
                    && block_rule.is_list_item();
                // BRIEF-NB69: without the blank, live still pairs the
                // deeper close, but each close line's `>`-minus-1 surplus
                // stays in the item (the blank only moves where the
                // surplus lands — one rule). `None` keeps the historical
                // prefix bytes (same-depth or non-canonical prefix).
                let mut noblank_lic = NoblankLic::None;
                if blank_in_li_body {
                    let quote_chars: usize =
                        prefix.iter().map(|text| text.matches('>').count()).sum();
                    let remnants = quote_chars.saturating_sub(1).min(u8::MAX as usize);
                    self.set_wikidot_li_close_remnant_quotes(remnants as u8);
                } else if block_rule.is_list_item()
                    && let Some(kept) = Self::noblank_deeper_close_prefix(&prefix)
                {
                    segments
                        .last_mut()
                        .expect("segments always has a current segment")
                        .extend(kept);
                    noblank_lic = NoblankLic::Deeper;
                } else {
                    segments
                        .last_mut()
                        .expect("segments always has a current segment")
                        .extend(prefix.into_iter().map(Element::Text));
                    if block_rule.is_list_item() {
                        noblank_lic = NoblankLic::SameLevel;
                    }
                }
                if self
                    .verify_end_block(first, block_rule, false, false)
                    .is_some()
                {
                    // BRIEF-NB69: the list's own deeper close on the
                    // immediate next line contributes its `>`-minus-1
                    // surplus to this same item.
                    if !matches!(noblank_lic, NoblankLic::None) {
                        self.extend_noblank_ulc_surplus(
                            segments
                                .last_mut()
                                .expect("segments always has a current segment"),
                            matches!(noblank_lic, NoblankLic::Deeper),
                        );
                    }
                    return Ok(crate::parsing::ParseSuccess::new(
                        segments,
                        all_errors,
                        paragraph_safe,
                    ));
                }
            } else if self.prepare_quote_body_line()? == QuoteBodyLineStatus::Boundary {
                // BRIEF-BL57c: a blank physical line does not end an LI
                // body whose pairing close still comes before the
                // enclosing list's close (live renders `<li>u</li>`).
                // The quote cursor reads the blank as a boundary, so
                // fall through to the ordinary blank-line handling below
                // instead of erroring.
                let blank_li_close = if self.current().token == Token::ParagraphBreak
                    && self.quote_body_literal_residuals() == Some(true)
                    && !self.discarding_hidden_body()
                    && !self.in_wikidot_literal_alias_body()
                    && !self.in_wikidot_anchor_body()
                {
                    self.has_li_close_before_list_close(
                        self.quote_body_required_depth().unwrap_or(0),
                    )
                } else {
                    None
                };
                if let Some(quoted_close) = blank_li_close {
                    self.set_wikidot_quote_boundary_blank_in_li_body(quoted_close);
                } else if self.quote_boundary_starts_body_end(block_rule) {
                    if block_rule.is_list_item() && self.boundary_is_li_close() {
                        self.set_wikidot_quote_boundary_li_closed();
                    }
                    self.consume_quote_boundary_body_end(block_rule)?;
                    return Ok(crate::parsing::ParseSuccess::new(
                        segments,
                        all_errors,
                        paragraph_safe,
                    ));
                } else if self.hoist_unquoted_close_shallow_text(block_rule)? {
                    // BRIEF-UQ57d: shallow text was hoisted bare and any
                    // blanks absorbed; the unquoted closer is next.
                    continue;
                } else if block_rule.is_list_item()
                    && self.wikidot_quote_boundary_shallower_text()
                    && self
                        .wikidot_li_collect_head()
                        .is_some_and(|head| self.wikidot_li_head_paired(head))
                {
                    self.set_wikidot_quote_boundary_quoted_li_close();
                    return Ok(crate::parsing::ParseSuccess::new(
                        segments,
                        all_errors,
                        paragraph_safe,
                    ));
                } else if self.quote_body_literal_residuals() == Some(true)
                    && self.current().token == Token::LineBreak
                    && !self.wikidot_quote_boundary_shallower_text()
                {
                    self.step()?;
                    continue;
                } else {
                    return Err(self.make_err(ParseErrorKind::EndOfInput));
                }
            }

            if self.quote_body_line_is_empty_spaced()
                && !self.discarding_hidden_body()
                && !self.in_wikidot_literal_alias_body()
                && !self.in_wikidot_span_body()
                && !self.in_wikidot_anchor_body()
            {
                let segment = segments
                    .last_mut()
                    .expect("segments always has a current segment");
                segment.pop_if(|element| *element == Element::LineBreak);
                let after_marker_list = matches!(
                    segment.last(),
                    Some(Element::List {
                        wikidot_explicit_block: false,
                        ..
                    })
                );
                self.step()?;
                first = false;
                if !after_marker_list {
                    segments.push(Vec::new());
                }
                continue;
            }

            if self.current().token == Token::ParagraphBreak
                && !self.discarding_hidden_body()
                && (!self.in_wikidot_literal_alias_body()
                    || (self.in_wikidot_scored_span_body()
                        && !self.in_wikidot_scored_div_body()
                        && self.wikidot_li_opener_shares_list_line()))
            {
                if self.in_wikidot_span_body() || self.in_wikidot_scored_span_body() {
                    let start = self.current().span_start();
                    let end = self.current().span_end();
                    let text = self.full_text().inner();
                    let run = text.get(start..end).unwrap_or("");
                    let bytes = run.as_bytes();
                    let mut index = 0;
                    let mut breaks = 0;
                    while index < bytes.len() {
                        match bytes[index] {
                            b'\r' => {
                                breaks += 1;
                                index += 1;
                                if bytes.get(index) == Some(&b'\n') {
                                    index += 1;
                                }
                            }
                            b'\n' => {
                                breaks += 1;
                                index += 1;
                            }
                            _ => index += 1,
                        }
                    }
                    let ancestor_span = if self.in_wikidot_scored_span_body() {
                        self.wikidot_scored_span_body_depth()
                            == scored_span_depth_at_start
                    } else {
                        self.wikidot_span_body_depth() == span_depth_at_start
                    };
                    let trailing_blank = self.wikidot_li_blank_is_trailing(block_rule);
                    let segment = segments
                        .last_mut()
                        .expect("segments always has a current segment");
                    // A blank separator right after a nested explicit
                    // list carries no break on live (probes
                    // muse-probe-colmod-*), unlike the single-newline
                    // break the segment consumer preserves separately.
                    let after_explicit_list = matches!(
                        segment.last(),
                        Some(Element::List {
                            wikidot_explicit_block: true,
                            ..
                        })
                    );
                    if !after_explicit_list {
                        for _ in 0..breaks {
                            segment.push(Element::LineBreak);
                        }
                    }
                    self.step()?;
                    first = false;
                    if ancestor_span && !trailing_blank {
                        segments.push(Vec::new());
                    }
                    continue;
                }
                if self.in_wikidot_anchor_body() {
                    let start = self.current().span_start();
                    let end = self.current().span_end();
                    let text = self.full_text().inner();
                    let newlines = text[start..end]
                        .bytes()
                        .filter(|&byte| byte == b'\n' || byte == b'\r')
                        .count();
                    let segment = segments
                        .last_mut()
                        .expect("segments always has a current segment");
                    for _ in 0..newlines {
                        segment.push(Element::LineBreak);
                    }
                }
                self.step()?;
                first = false;
                segments.push(Vec::new());
                continue;
            }

            if !self.discarding_hidden_body() && self.wikidot_nested_list_opener_ahead() {
                self.step()?;
                first = false;
                segments
                    .last_mut()
                    .expect("segments always has a current segment")
                    .push(Element::LineBreak);
                continue;
            }

            // The blank-line counterpart of the case below: a break
            // token spanning a blank line right after a nested explicit
            // list carries no break on live before a following block
            // either (probes muse-probe-colmod-*), so consume it
            // without pushing an element.
            if should_skip_blank_after_explicit_list(self, &segments) {
                self.step()?;
                first = false;
                continue;
            }

            // A break right after a nested explicit list stays when the
            // next line opens one of the formed blocks live renders with
            // a leading break there (probes muse-probe-colmod-*). The
            // line-break rule would skip it as a structural newline
            // before an own-line block, so push it here and let segment
            // assembly adjudicate it against the formed follower.
            if self.settings().layout.legacy()
                && !self.discarding_hidden_body()
                && self.current().token == Token::LineBreak
                && !self.wikidot_current_break_spans_blank()
                && segments.last().is_some_and(|segment| {
                    matches!(
                        segment.last(),
                        Some(Element::List {
                            wikidot_explicit_block: true,
                            ..
                        })
                    )
                })
                && self.wikidot_next_line_opens_list_break_block()
                && !self.body_end_boundary_accepts("iftags")
                && !self.has_pending_iftags_end_ahead()
            {
                self.step()?;
                first = false;
                segments
                    .last_mut()
                    .expect("segments always has a current segment")
                    .push(Element::LineBreak);
                continue;
            }

            // L85 scope-6: drop a break right after a nested explicit list
            // before same-para content (live keeps a raw newline there).
            if self.settings().layout.legacy()
                && !self.discarding_hidden_body()
                && self.current().token == Token::LineBreak
                && segments.last().is_some_and(|segment| {
                    matches!(
                        segment.last(),
                        Some(Element::List {
                            wikidot_explicit_block: true,
                            ..
                        })
                    )
                })
                && self.wikidot_next_line_has_content()
                && !self.body_end_boundary_accepts("iftags")
                && !self.has_pending_iftags_end_ahead()
            {
                self.step()?;
                first = false;
                continue;
            }

            if let Some((disposition, end, probe)) =
                self.wikidot_li_non_ending_close_here()
            {
                match disposition {
                    WikidotLiNonEndingCloseDisposition::Silent => {
                        self.update(&probe);
                        first = false;
                        continue;
                    }
                    WikidotLiNonEndingCloseDisposition::Literal => {
                        let start = self.current().span_start();
                        self.update(&probe);
                        first = false;
                        segments
                            .last_mut()
                            .expect("segments always has a current segment")
                            .push(Element::Text(Cow::Borrowed(
                                &self.full_text().inner()[start..end],
                            )));
                        continue;
                    }
                }
            }

            if !self.wikidot_li_non_ending_close_past_break() {
                let result = self.verify_end_block(first, block_rule, false, false);
                if result.is_some() {
                    // BRIEF-NB69: same accounting as the deeper-close arm
                    // above for a same-depth quoted `[[/li]]` pairing: the
                    // list's own deeper close on the immediate next line
                    // contributes its `>`-minus-1 surplus to this same
                    // item (glued bare — the same-depth prefix renders
                    // nothing).
                    if block_rule.is_list_item()
                        && !self.wikidot_quote_boundary_blank_in_li_body()
                        && self.quote_body_required_depth().is_some()
                    {
                        self.extend_noblank_ulc_surplus(
                            segments
                                .last_mut()
                                .expect("segments always has a current segment"),
                            false,
                        );
                    }
                    return Ok(crate::parsing::ParseSuccess::new(
                        segments,
                        all_errors,
                        paragraph_safe,
                    ));
                }
            }

            if self.terminate_at_wikidot_list_close(block_rule, first) {
                return Ok(crate::parsing::ParseSuccess::new(
                    segments,
                    all_errors,
                    paragraph_safe,
                ));
            }

            if self.wikidot_li_cross_foreign_stop_here(block_rule) {
                return Ok(crate::parsing::ParseSuccess::new(
                    segments,
                    all_errors,
                    paragraph_safe,
                ));
            }

            if self.discarding_hidden_body() && self.at_hidden_body_ancestor_boundary() {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if block_rule.kind == BlockKind::IfTags
                && let Some(designated) = self.wikidot_iftags_body_end()
                && self.current().span_start() > designated
            {
                return Ok(crate::parsing::ParseSuccess::new(
                    segments,
                    all_errors,
                    paragraph_safe,
                ));
            }

            if block_rule.kind != BlockKind::Bibliography
                && !self.discarding_hidden_body()
                && self.wikidot_at_joined_bibliography_closer()
            {
                return Ok(crate::parsing::ParseSuccess::new(
                    segments,
                    all_errors,
                    paragraph_safe,
                ));
            }

            if !self.discarding_hidden_body()
                && self.settings().layout.legacy()
                && self.at_body_end_boundary()
                && self.wikidot_ancestor_boundary_accepts_table_cell_end()
            {
                self.set_wikidot_explicit_list_yield_tail();
                if self.wikidot_table_wrapped_by_flat_block()
                    && let Some(segment) = segments.last_mut()
                    && let Some(element) = Self::take_li_tail_transfer(segment)
                {
                    self.set_wikidot_li_tail_transfer(element);
                } else if self.wikidot_table_wrapped_by_flat_block()
                    && self.wikidot_cell_div_li_opener().is_some()
                    && !self.has_wikidot_li_tail_transfer()
                    && let Some(segment) = segments.last_mut()
                    && let Some(element) = Self::take_li_tail_list(segment)
                {
                    self.set_wikidot_li_tail_transfer(element);
                }
                self.record_wikidot_yield_orphan_closes(1, 1);
                return Ok(crate::parsing::ParseSuccess::new(
                    segments,
                    all_errors,
                    paragraph_safe,
                ));
            }

            if !self.discarding_hidden_body() && self.at_ancestor_body_end_boundary() {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            let wikidot_input_end = self.current().token == Token::InputEnd
                && self.settings().layout.legacy()
                && !self.discarding_hidden_body();
            if wikidot_input_end {
                return Ok(crate::parsing::ParseSuccess::new(
                    segments,
                    all_errors,
                    paragraph_safe,
                ));
            }

            first = false;
            match consume(self) {
                Ok(consumed) => {
                    self.take_wikidot_mixed_paragraph_ownership();
                    let elements = consumed.chain(&mut all_errors, &mut paragraph_safe);
                    if let Some(tail) = row_tail
                        && self.current().span_start() == tail.row_end
                        && matches!(elements.as_ref().last(), Some(Element::Table(table)) if table.table_type == crate::tree::TableType::Simple)
                    {
                        while self.current().span_start() < tail.discard_until {
                            self.step()?;
                        }
                    }
                    segments
                        .last_mut()
                        .expect("segments always has a current segment")
                        .extend(elements);
                }
                Err(_error)
                    if self.discarding_hidden_body()
                        && hidden_body_iftags_end_in_comment(
                            self.full_text().inner(),
                            self.wikidot_iftags_body_end(),
                            |designated| self.at_designated_iftags_end(designated),
                        ) => {}
                Err(_error)
                    if self.discarding_hidden_body()
                        && self.at_hidden_body_boundary() => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn wikidot_li_blank_is_trailing(&self, block_rule: &BlockRule) -> bool {
        let mut probe = self.clone();
        if probe.step().is_err() {
            return false;
        }
        loop {
            match probe.current().token {
                Token::LineBreak | Token::Whitespace => {
                    if probe.step().is_err() {
                        return false;
                    }
                }
                _ => {
                    return probe
                        .verify_end_block(false, block_rule, false, false)
                        .is_some();
                }
            }
        }
    }

    fn get_body_generic<F>(
        &mut self,
        block_rule: &BlockRule,
        mut process: F,
    ) -> Result<(&'r ExtractedToken, &'r ExtractedToken), ParseError>
    where
        F: FnMut(&mut Parser<'r, 't>) -> Result<(), ParseError>,
    {
        if let Some(error) = self.wikidot_unclosed_body_error(block_rule) {
            return Err(error);
        }

        let has_end_names = !block_rule.accepts_names.is_empty();
        debug_assert!(has_end_names, "block body has no valid end names");

        let mut first = true;
        let wikidot_math = self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && block_rule.kind == BlockKind::Math;
        let earlier_literal_ranges = if self.settings().layout.legacy()
            && matches!(block_rule.kind, BlockKind::Html | BlockKind::Math)
        {
            crate::preproc::wikidot_earlier_literal_ranges(
                self.full_text().inner(),
                block_rule.kind == BlockKind::Math,
            )
        } else {
            Vec::new()
        };
        let mut nested_wikidot_math = 0;
        let mut suppress_nested_wikidot_math = false;
        let mut last_nested_close = None;
        let start = self.current();
        let designated_math_end = if wikidot_math {
            Self::wikidot_math_designated_end_with_blocked(
                self.full_text().inner(),
                start.span_start(),
                &earlier_literal_ranges,
            )
        } else {
            None
        };

        loop {
            let before_end = self.clone();
            let crossed_math_close =
                wikidot_math && self.at_wikidot_crossed_math_close(first);
            let at_end_block = self
                .verify_end_block(first, block_rule, false, false)
                .filter(|end| {
                    if crate::preproc::index_in_ranges(
                        &earlier_literal_ranges,
                        end.span_start(),
                    ) {
                        self.update(&before_end);
                        false
                    } else {
                        true
                    }
                });

            if let Some(end) = at_end_block {
                if let Some(designated) = designated_math_end {
                    if end.span_start() == designated {
                        self.wikidot_note_math_closer_line_suffix_for_br();
                        return Ok((start, end));
                    }
                    last_nested_close = Some((end, self.clone()));
                    self.update(&before_end);
                } else if nested_wikidot_math > 0 {
                    if Self::wikidot_math_closer_closes_nested_body(
                        self.full_text().inner(),
                        end.span_start(),
                    ) {
                        self.wikidot_note_math_closer_line_suffix_for_br();
                        return Ok((start, end));
                    }
                    nested_wikidot_math -= 1;
                    last_nested_close = Some((end, self.clone()));
                    self.update(&before_end);
                } else if wikidot_math
                    && Self::math_body_has_unclosed_opener(
                        self.full_text().inner(),
                        start.span_start(),
                        end.span_start(),
                        &earlier_literal_ranges,
                    )
                    && !Self::wikidot_math_closer_closes_nested_body(
                        self.full_text().inner(),
                        end.span_start(),
                    )
                {
                    // With an unclosed opener still in the body (including one
                    // live does not count as a nested opener), a closer that
                    // is not the clean closer ending the last run of clean
                    // closer lines stays body text, so a later closer can
                    // still merge the whole span.
                    last_nested_close = Some((end, self.clone()));
                    self.update(&before_end);
                } else {
                    if wikidot_math {
                        self.wikidot_note_math_closer_line_suffix_for_br();
                    }
                    return Ok((start, end));
                }
            } else if crossed_math_close {
                suppress_nested_wikidot_math = true;
            } else if wikidot_math
                && !suppress_nested_wikidot_math
                && self.at_wikidot_nested_math_opener()
                && !crate::preproc::index_in_ranges(
                    &earlier_literal_ranges,
                    self.current().span_end(),
                )
                && !self.at_wikidot_math_body_head_break(start)
            {
                nested_wikidot_math += 1;
            }

            if let Some(designated) = self.wikidot_iftags_body_end()
                && self.current().token == Token::LeftBlockEnd
                && self.current().span_start() == designated
            {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if self.discarding_hidden_body()
                && self.at_hidden_body_boundary()
                && (!self.has_body_end_block(block_rule)
                    || matches!(block_rule.kind, BlockKind::Math | BlockKind::Raw))
            {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            let step_result = process(self).and_then(|()| self.step());

            match step_result {
                Ok(_) => first = false,
                Err(error) => {
                    if let Some((end, resume)) = last_nested_close.take() {
                        self.update(&resume);
                        return Ok((start, end));
                    }

                    return Err(error);
                }
            }
        }
    }

    fn math_body_has_unclosed_opener(
        text: &str,
        start: usize,
        end: usize,
        blocked: &[std::ops::Range<usize>],
    ) -> bool {
        let Some(body) = text.get(start..end) else {
            return false;
        };
        let mut depth = 0i32;
        let mut first = true;
        let mut offset = start;
        for line in body.split('\n') {
            let line_offset = offset;
            offset += line.len() + 1;
            let line_start = !first
                || start == 0
                || text
                    .get(..start)
                    .is_some_and(|before| before.ends_with('\n'));
            first = false;
            if !line_start || crate::preproc::index_in_ranges(blocked, line_offset) {
                continue;
            }
            if let Some(head) = line.strip_prefix("[[")
                && !head.starts_with('/')
                && let Some(marker) = head.split("]]").next()
            {
                let mut parts = marker.split_whitespace();
                if parts
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case("math"))
                {
                    let name = parts.next();
                    if parts.next().is_none()
                        && name.is_none_or(super::blocks::wikidot_math_name)
                    {
                        depth += 1;
                        continue;
                    }
                }
            }
            if let Some(close) = line.strip_prefix("[[/")
                && close
                    .get(..4)
                    .is_some_and(|name| name.eq_ignore_ascii_case("math"))
                && let Some(after) = close.get(4..)
                && let Some(trailer) = after.strip_prefix("]]")
                && (trailer.is_empty() || trailer.starts_with([' ', '\t']))
            {
                depth -= 1;
            }
        }
        depth > 0
    }

    fn at_wikidot_nested_math_opener(&self) -> bool {
        if !matches!(
            self.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            return false;
        }
        let start = self.current().span_end();
        let source = &self.full_text().inner()[start..];
        let Some(end) = source.find("]]") else {
            return false;
        };
        let mut parts = source[..end].trim_start_matches("[[").split_whitespace();
        if !parts
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("math"))
        {
            return false;
        }
        let name = parts.next();
        parts.next().is_none() && name.is_none_or(super::blocks::wikidot_math_name)
    }

    /// Whether the text at `rest` begins with a clean math closer line.
    ///
    /// Clean means the closer is the whole line: no trailing blanks or
    /// text before the line break. Live Wikidot only ends a body that has
    /// an unclosed nested opener pending at the first closer of the last
    /// contiguous run of clean closer lines; a closer with trailing blanks
    /// stays body text.
    fn wikidot_math_is_ws(byte: u8) -> bool {
        matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
    }

    fn wikidot_math_fossil_args_end(bytes: &[u8], start: usize) -> bool {
        let mut j = start;
        while j < bytes.len() && Self::wikidot_math_is_ws(bytes[j]) {
            j += 1;
        }
        if j == bytes.len() {
            return true;
        }
        let mut k = start;
        if k >= bytes.len() || !Self::wikidot_math_is_ws(bytes[k]) {
            return false;
        }
        while k < bytes.len() && Self::wikidot_math_is_ws(bytes[k]) {
            k += 1;
        }
        let key_start = k;
        while k < bytes.len() && (bytes[k].is_ascii_alphanumeric()) {
            k += 1;
        }
        let mut key_end = k;
        while key_end > key_start {
            if bytes.get(key_end) == Some(&b'=') && bytes.get(key_end + 1) == Some(&b'"')
            {
                let mut v = key_end + 2;
                while v < bytes.len() && bytes[v] != b'"' {
                    v += 1;
                }
                if v < bytes.len() && Self::wikidot_math_fossil_args_end(bytes, v + 1) {
                    return true;
                }
            }
            key_end -= 1;
        }
        false
    }

    fn wikidot_math_fossil_head_parses(head: &str) -> bool {
        let bytes = head.as_bytes();
        if !bytes.is_empty() && Self::wikidot_math_is_ws(bytes[0]) {
            let mut j = 0;
            while j < bytes.len() && Self::wikidot_math_is_ws(bytes[j]) {
                j += 1;
            }
            let mut k = j;
            loop {
                if Self::wikidot_math_fossil_args_end(bytes, k) {
                    return true;
                }
                if k < bytes.len()
                    && (bytes[k].is_ascii_alphanumeric() || bytes[k] == b'_')
                {
                    k += 1;
                } else {
                    break;
                }
            }
        }
        Self::wikidot_math_fossil_args_end(bytes, 0)
    }

    fn wikidot_math_fossil_close_at(text: &str, p: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        if p >= bytes.len() || bytes[p] != b'\n' {
            return None;
        }
        if !text[p + 1..]
            .get(..9)
            .is_some_and(|part| part.eq_ignore_ascii_case("[[/math]]"))
        {
            return None;
        }
        let after = p + 10;
        if after >= bytes.len() {
            return Some(after);
        }
        if Self::wikidot_math_is_ws(bytes[after]) {
            return Some(after + 1);
        }
        None
    }

    fn wikidot_math_fossil_match_at(
        text: &str,
        pos: usize,
        blocked: &[std::ops::Range<usize>],
        memo: &mut std::collections::HashMap<usize, Option<(usize, usize, usize)>>,
        budget: &mut usize,
    ) -> Option<(usize, usize, usize)> {
        if let Some(cached) = memo.get(&pos) {
            return *cached;
        }
        if crate::preproc::index_in_ranges(blocked, pos) {
            memo.insert(pos, None);
            return None;
        }
        let mut result = None;
        if text[pos..]
            .get(..6)
            .is_some_and(|part| part.eq_ignore_ascii_case("[[math"))
        {
            let line_end = text[pos..].find('\n').map_or(text.len(), |idx| pos + idx);
            let mut search = pos + 6;
            while let Some(rel) = text[search..line_end].find("]]") {
                let head_end = search + rel;
                if Self::wikidot_math_fossil_head_parses(&text[pos + 6..head_end])
                    && let Some(found) = Self::wikidot_math_fossil_search_body(
                        text,
                        head_end + 2,
                        blocked,
                        memo,
                        budget,
                    )
                {
                    result = Some((found.0, found.1, head_end + 2));
                    break;
                }
                search = head_end + 1;
            }
        }
        memo.insert(pos, result);
        result
    }

    fn wikidot_math_fossil_search_body(
        text: &str,
        start: usize,
        blocked: &[std::ops::Range<usize>],
        memo: &mut std::collections::HashMap<usize, Option<(usize, usize, usize)>>,
        budget: &mut usize,
    ) -> Option<(usize, usize)> {
        #[derive(Copy, Clone, PartialEq, Eq)]
        enum FossilSearchStage {
            CheckClose,
            TrySubMatch,
            AdvanceByte,
            AwaitAdvance,
        }
        enum FossilStepOutcome {
            Pending,
            Resolved(Option<(usize, usize)>),
        }
        struct Frame {
            q: usize,
            stage: FossilSearchStage,
        }
        let bytes = text.as_bytes();
        let mut dead = std::collections::HashSet::new();
        let mut stack: Vec<Frame> = vec![Frame {
            q: start,
            stage: FossilSearchStage::CheckClose,
        }];
        let mut outcome = FossilStepOutcome::Pending;
        while let Some(frame) = stack.last_mut() {
            if let FossilStepOutcome::Resolved(value) = outcome {
                outcome = FossilStepOutcome::Pending;
                match frame.stage {
                    FossilSearchStage::TrySubMatch => {
                        if value.is_some() {
                            let done = stack.pop().unwrap();
                            if stack.is_empty() {
                                return value;
                            }
                            let _ = done;
                            outcome = FossilStepOutcome::Resolved(value);
                        } else {
                            frame.stage = FossilSearchStage::AdvanceByte;
                        }
                        continue;
                    }
                    _ => {
                        let done = stack.pop().unwrap();
                        if value.is_none() {
                            dead.insert(done.q);
                        }
                        if stack.is_empty() {
                            return value;
                        }
                        outcome = FossilStepOutcome::Resolved(value);
                        continue;
                    }
                }
            }
            let q = frame.q;
            if dead.contains(&q) {
                let done = stack.pop().unwrap();
                let _ = done;
                if stack.is_empty() {
                    unreachable!("fossil search start never marked dead");
                }
                outcome = FossilStepOutcome::Resolved(None);
                continue;
            }
            match frame.stage {
                FossilSearchStage::CheckClose => {
                    if let Some(end) = Self::wikidot_math_fossil_close_at(text, q)
                        && !crate::preproc::index_in_ranges(blocked, q + 1)
                    {
                        let value = Some((q + 1, end));
                        let done = stack.pop().unwrap();
                        let _ = done;
                        if stack.is_empty() {
                            return value;
                        }
                        outcome = FossilStepOutcome::Resolved(value);
                        continue;
                    }
                    frame.stage = FossilSearchStage::TrySubMatch;
                }
                FossilSearchStage::TrySubMatch => {
                    let line_start = q == 0 || bytes.get(q - 1) == Some(&b'\n');
                    let sub = if line_start
                        && !crate::preproc::index_in_ranges(blocked, q)
                    {
                        Self::wikidot_math_fossil_match_at(text, q, blocked, memo, budget)
                    } else {
                        None
                    };
                    match sub {
                        Some((_, sub_end, _)) => {
                            if *budget == 0 {
                                return None;
                            }
                            *budget -= 1;
                            stack.push(Frame {
                                q: sub_end,
                                stage: FossilSearchStage::CheckClose,
                            });
                        }
                        None => {
                            frame.stage = FossilSearchStage::AdvanceByte;
                        }
                    }
                }
                FossilSearchStage::AdvanceByte | FossilSearchStage::AwaitAdvance => {
                    if q < bytes.len() {
                        if *budget == 0 {
                            return None;
                        }
                        *budget -= 1;
                        frame.stage = FossilSearchStage::AwaitAdvance;
                        stack.push(Frame {
                            q: q + 1,
                            stage: FossilSearchStage::CheckClose,
                        });
                    } else {
                        let done = stack.pop().unwrap();
                        dead.insert(done.q);
                        if stack.is_empty() {
                            return None;
                        }
                        outcome = FossilStepOutcome::Resolved(None);
                    }
                }
            }
        }
        unreachable!("fossil search returns inside stack loop");
    }

    fn wikidot_math_prev_valid_closer(
        text: &str,
        before: usize,
        blocked: &[std::ops::Range<usize>],
    ) -> Option<usize> {
        let mut found = None;
        let mut offset = 0;
        for line in text[..before].split('\n') {
            if line
                .get(..9)
                .is_some_and(|part| part.eq_ignore_ascii_case("[[/math]]"))
            {
                let rest = &line[9.min(line.len())..];
                if (rest.is_empty() || rest.starts_with([' ', '\t', '\r']))
                    && !crate::preproc::index_in_ranges(blocked, offset)
                {
                    found = Some(offset);
                }
            }
            offset += line.len() + 1;
        }
        found
    }

    pub(crate) fn wikidot_math_designated_end(
        text: &str,
        body_start: usize,
    ) -> Option<usize> {
        let blocked = crate::preproc::wikidot_earlier_literal_ranges(text, true);
        Self::wikidot_math_designated_end_with_blocked(text, body_start, &blocked)
    }

    fn wikidot_math_designated_end_with_blocked(
        text: &str,
        body_start: usize,
        blocked: &[std::ops::Range<usize>],
    ) -> Option<usize> {
        let mut j = body_start;
        if j > 0 && text.as_bytes().get(j - 1) == Some(&b'\n') {
            j -= 1;
        }
        if j > 0 && text.as_bytes().get(j - 1) == Some(&b'\r') {
            j -= 1;
        }
        let opener = text[..j].rfind('\n').map_or(0, |idx| idx + 1);
        if !text[opener..]
            .get(..6)
            .is_some_and(|part| part.eq_ignore_ascii_case("[[math"))
        {
            return None;
        }
        let mut memo = std::collections::HashMap::new();
        let mut budget: usize = 4_000_000;
        let (close_start, _match_end, fossil_body_start) =
            Self::wikidot_math_fossil_match_at(
                text,
                opener,
                blocked,
                &mut memo,
                &mut budget,
            )?;
        let body = &text[fossil_body_start..close_start - 1];
        let mut trailing_clean = 0usize;
        for line in body.split('\n').rev() {
            let trimmed = line.strip_suffix('\r').unwrap_or(line);
            if trimmed.eq_ignore_ascii_case("[[/math]]") {
                trailing_clean += 1;
            } else {
                break;
            }
        }
        if trailing_clean % 2 == 1 {
            return Self::wikidot_math_prev_valid_closer(text, close_start, blocked);
        }
        Some(close_start)
    }

    fn wikidot_math_swallows_closer(text: &str, closer_start: usize) -> bool {
        const OPENER: &str = "[[math";
        let window_start = text.ceil_char_boundary(closer_start.saturating_sub(16384));
        let Some(offset) = text[window_start..closer_start].rfind(OPENER) else {
            return false;
        };
        let opener = window_start + offset;
        if opener > 0 && text.as_bytes()[opener - 1] != b'\n' {
            return false;
        }
        let Some(line_end) = text[opener..closer_start].find('\n') else {
            return false;
        };
        let line = &text[opener..opener + line_end];
        let Some(head_end) = line.find("]]") else {
            return false;
        };
        let body_start = opener + head_end + 2;
        Self::wikidot_math_designated_end(text, body_start)
            .is_some_and(|end| end > closer_start)
    }

    fn wikidot_math_clean_closer_line(rest: &str) -> bool {
        let line = rest.split('\n').next().unwrap_or(rest);
        let line = line.strip_suffix('\r').unwrap_or(line);
        line.eq_ignore_ascii_case("[[/math]]")
    }

    /// Whether a closer with an unclosed opener still in the body is the
    /// one live Wikidot ends the block at: a clean closer line directly
    /// followed by another clean closer line, with no clean closer after
    /// that run.
    fn wikidot_math_closer_closes_nested_body(text: &str, closer_start: usize) -> bool {
        if !Self::wikidot_math_clean_closer_line(&text[closer_start..]) {
            return false;
        }
        let Some(newline) = text[closer_start..].find('\n') else {
            return false;
        };
        let next = closer_start + newline + 1;
        if next >= text.len() || !Self::wikidot_math_clean_closer_line(&text[next..]) {
            return false;
        }
        !Self::wikidot_math_later_clean_closer(text, closer_start)
    }

    /// Whether the parser sits on the math body's head break: the line break
    /// that ends the head's own line.
    ///
    /// An opener right after it directly continues the head, so live Wikidot
    /// does not count it as a nested opener. An opener on any later line
    /// counts, so a clean closer merges forward instead. The span check
    /// covers both body-start shapes (at the head's newline, or on the token
    /// right after the head).
    fn at_wikidot_math_body_head_break(&self, start: &ExtractedToken) -> bool {
        self.current().span_start() == start.span_start()
            || self.current().span_start() == start.span_end()
    }

    fn wikidot_math_later_clean_closer(text: &str, closer_start: usize) -> bool {
        let mut position = closer_start;
        loop {
            let Some(newline) = text[position..].find('\n') else {
                return false;
            };
            position += newline + 1;
            if !Self::wikidot_math_clean_closer_line(&text[position..]) {
                break;
            }
        }
        while position < text.len() {
            if Self::wikidot_math_clean_closer_line(&text[position..]) {
                return true;
            }
            let Some(newline) = text[position..].find('\n') else {
                return false;
            };
            position += newline + 1;
        }
        false
    }

    fn at_wikidot_crossed_math_close(&self, first_iteration: bool) -> bool {
        let mut close = self.clone();
        if !first_iteration
            && (close.current().token != Token::LineBreak || close.step().is_err())
        {
            return false;
        }
        if close.current().token != Token::LeftBlockEnd {
            return false;
        }
        let Ok(name) = close.get_end_block() else {
            return false;
        };
        name.eq_ignore_ascii_case("math")
            && !matches!(
                close.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
    }

    pub fn get_body_text(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<Cow<'t, str>, ParseError> {
        if self.settings().layout.legacy() && block_rule.kind == BlockKind::Math {
            return self.get_math_body_text(block_rule);
        }

        if let Some(required_depth) = self.native_blockquote_depth()
            && (self.quote_body_needs_prefix()
                || self.current().token == Token::LineBreak)
        {
            return self.get_native_blockquote_body_text(block_rule, required_depth);
        }

        let (start, end) = self.get_body_generic(block_rule, |_| Ok(()))?;
        let slice = if self.settings().layout.legacy()
            && block_rule.kind == BlockKind::Module
            && self.token_slice(end).starts_with('\\')
        {
            let slice = self
                .full_text()
                .slice_range(start.span_start(), end.span_end());
            let slice = slice.strip_suffix('\n').unwrap_or(slice);
            slice.strip_suffix('\r').unwrap_or(slice)
        } else {
            self.full_text().slice_partial(start, end)
        };
        Ok(Cow::Borrowed(slice))
    }

    pub(crate) fn get_body_text_with_runtime_text_ranges(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<(Cow<'t, str>, Vec<std::ops::Range<usize>>), ParseError> {
        let source_start = self.current().span_start();
        if let Some(required_depth) = self.native_blockquote_depth()
            && (self.quote_body_needs_prefix()
                || self.current().token == Token::LineBreak)
        {
            return self.get_native_blockquote_body_text_with_runtime_text_ranges(
                block_rule,
                required_depth,
            );
        }

        let body = self.get_body_text(block_rule)?;
        let ranges = self
            .runtime_text_ranges(source_start..self.current().span_start())
            .into_iter()
            .map(|range| range.start - source_start..range.end - source_start)
            .collect();
        Ok((body, ranges))
    }

    pub(crate) fn get_wikidot_module_optional_body(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<Cow<'t, str>, ParseError> {
        if self.take_wikidot_module_empty_body() {
            return Ok(Cow::Borrowed(""));
        }
        if !self.has_body_end_block(block_rule) {
            return Ok(Cow::Borrowed(""));
        }
        let mut probe = self.clone();
        match probe.get_body_text(block_rule) {
            Ok(body)
                if wikidot_module_body_blank(&body)
                    || wikidot_nested_module_disqualifies_body(&body, &probe) =>
            {
                Ok(Cow::Borrowed(""))
            }
            Ok(body) => {
                self.update(&probe);
                Ok(body)
            }
            Err(error) if error.kind() == ParseErrorKind::EndOfInput => {
                Ok(Cow::Borrowed(""))
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn skip_wikidot_module_body(&mut self, block_rule: &BlockRule) {
        if self.take_wikidot_module_empty_body() {
            return;
        }
        if !self.has_body_end_block(block_rule) {
            return;
        }
        let mut probe = self.clone();
        probe.module_line_start_closer = true;
        if let Ok(body) = probe.get_body_text(block_rule)
            && !wikidot_module_body_blank(&body)
            && !wikidot_nested_module_disqualifies_body(&body, &probe)
        {
            self.update(&probe);
        }
    }

    pub(crate) fn wikidot_module_head_has_separator(
        &self,
        opener_start: usize,
        name: &str,
        subname: &str,
    ) -> bool {
        let source = self.full_text().inner();
        let head_end = self.current().span_start();
        let Some(inner) = source
            .get(opener_start..head_end)
            .and_then(|head| head.strip_prefix("[["))
            .and_then(|head| head.strip_suffix("]]"))
        else {
            return false;
        };
        let Some(keyword) = inner.get(..name.len()) else {
            return false;
        };
        if !keyword.eq_ignore_ascii_case(name) {
            return false;
        }
        let rest = inner[name.len()..].trim_start_matches([' ', '\t']);
        let Some(rest) = rest.strip_prefix(subname) else {
            return false;
        };
        !rest.is_empty()
    }

    pub(crate) fn wikidot_module_head_rest_is_line_end(
        &self,
    ) -> Result<bool, ParseError> {
        let mut probe = self.clone();
        while probe.current().token == Token::Whitespace {
            probe.step()?;
        }
        Ok(matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ))
    }

    pub(crate) fn consume_wikidot_module_same_line_close(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<bool, ParseError> {
        let mut probe = self.clone();
        while !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            if probe.current().token == Token::LeftBlockEnd {
                let mut close_probe = probe.clone();
                if let Ok(close_name) = close_probe.get_end_block() {
                    let close_name = close_name.strip_suffix('_').unwrap_or(&close_name);
                    if block_rule_accepts_end_name(block_rule, close_name, true) {
                        while close_probe.current().token == Token::Whitespace {
                            close_probe.step()?;
                        }
                        if matches!(
                            close_probe.current().token,
                            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                        ) {
                            if close_probe.current().token == Token::LineBreak {
                                close_probe.step()?;
                            }
                            self.update(&close_probe);
                            return Ok(true);
                        }
                    }
                }
            }
            probe.step()?;
        }
        Ok(false)
    }

    /// Extracts a block body that must keep a trailing escaped line break.
    ///
    /// The tokenizer fuses a continuation backslash into the following line
    /// break token (its slice is `"\\\n"`), so that token's span starts
    /// *before* the backslash. Verbatim block bodies keep the backslash, so
    /// the body has to extend through the token slice; the caller's trim
    /// removes the resulting trailing newline.
    pub fn get_body_text_keeping_continued_break(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<Cow<'t, str>, ParseError> {
        let (start, end) = self.get_body_generic(block_rule, |_| Ok(()))?;
        let end = if self.token_slice(end).starts_with('\\') {
            end.span_end()
        } else {
            end.span_start()
        };
        Ok(Cow::Borrowed(
            self.full_text().slice_range(start.span_start(), end),
        ))
    }

    fn get_math_body_text(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<Cow<'t, str>, ParseError> {
        let _ = self.take_wikidot_math_closer_line_br_prefix();
        let walk_start = self.clone();
        let (start, end) = self.get_body_generic(block_rule, |_| Ok(()))?;
        let closer_line_br_prefix = self.take_wikidot_math_closer_line_br_prefix();
        if self.wikidot_iftags_resolved() {
            self.set_wikidot_math_closer_line_br_prefix(closer_line_br_prefix);
            let slice = self.full_text().slice_partial(start, end);
            return Ok(Cow::Borrowed(slice));
        }
        let body_start = start.span_start();
        let body_end = end.span_start();
        let mut removals: Vec<(usize, usize)> = Vec::new();
        let mut gated: Vec<(usize, usize)> = Vec::new();
        let mut walk = walk_start;
        loop {
            let token = walk.current();
            if token.token == Token::InputEnd || token.span_start() >= body_end {
                break;
            }
            if token.token == Token::LeftBlock {
                let head_start = token.span_start();
                if self.in_wikidot_iftags_span_at(head_start)
                    || gated
                        .iter()
                        .any(|&(lo, hi)| head_start >= lo && head_start < hi)
                {
                    if walk.step().is_err() {
                        unreachable!();
                    }
                    continue;
                }
                let mut probe = walk.clone();
                if probe.skip_discarded_iftags_segment(false) {
                    let segment_end = probe.current().span_start();
                    if body_end >= head_start && body_end < segment_end {
                        return Err(self.make_err(ParseErrorKind::RuleFailed));
                    }
                    removals.push((head_start, segment_end));
                    walk.update(&probe);
                    continue;
                }
                let mut head_probe = walk.clone();
                let is_iftags = match head_probe.get_block_name(false) {
                    Ok(BlockHeadName { name, .. }) => name.eq_ignore_ascii_case("iftags"),
                    Err(_) => false,
                };
                if is_iftags {
                    let mut past_head = walk.clone();
                    let head_end = loop {
                        let current = past_head.current();
                        past_head
                            .step()
                            .expect("math closer RightBlock precedes InputEnd");
                        if current.token == Token::RightBlock {
                            break past_head.current().span_start();
                        }
                    };
                    let (pairing, _) = past_head.wikidot_iftags_pairing_end();
                    if let Some(designated) = pairing {
                        removals.push((head_start, head_end));
                        let end_span_end = if designated < body_end {
                            let mut end_probe = past_head.clone();
                            while end_probe.current().span_start() < designated {
                                if end_probe.step().is_err() {
                                    unreachable!();
                                }
                            }
                            (end_probe.current().span_start() == designated)
                                .then(|| {
                                    let mut close = end_probe.clone();
                                    close
                                        .get_end_block()
                                        .ok()
                                        .map(|_| close.current().span_start())
                                })
                                .flatten()
                        } else {
                            None
                        };
                        if record_math_iftags_gate(
                            head_start,
                            designated,
                            body_end,
                            end_span_end,
                            &mut removals,
                            &mut gated,
                        ) {
                            self.push_pending_iftags_end_swallow(designated);
                        }
                    }
                }
            }
            if walk.step().is_err() {
                unreachable!("math body walk not at InputEnd");
            }
        }
        self.set_wikidot_math_closer_line_br_prefix(closer_line_br_prefix);
        if removals.is_empty() {
            let slice = self.full_text().slice_partial(start, end);
            return Ok(Cow::Borrowed(slice));
        }
        removals.sort();
        let source = self.full_text().inner();
        let mut out = String::new();
        let mut cursor = body_start;
        for (span_start, span_end) in removals {
            if span_start > cursor {
                out.push_str(&source[cursor..span_start]);
            }
            cursor = cursor.max(span_end);
        }
        if cursor < body_end {
            out.push_str(&source[cursor..body_end]);
        }
        Ok(Cow::Owned(out))
    }

    pub(crate) fn get_body_text_after_skipping_end_blocks(
        &mut self,
        block_rule: &BlockRule,
        mut end_blocks_to_skip: usize,
    ) -> Result<Cow<'t, str>, ParseError> {
        let start = self.current();
        let mut first = true;

        loop {
            if let Some(end) = self.verify_end_block(first, block_rule, false, false) {
                if end_blocks_to_skip == 0 {
                    let end = if self.token_slice(end).starts_with('\\') {
                        end.span_end()
                    } else {
                        end.span_start()
                    };
                    let slice = self.full_text().slice_range(start.span_start(), end);
                    return Ok(Cow::Borrowed(slice));
                }
                end_blocks_to_skip -= 1;
                first = false;
                continue;
            }

            self.step()?;
            first = false;
        }
    }

    pub(crate) fn body_has_delayed_input(&self, block_rule: &BlockRule) -> bool {
        let mut probe = self.clone();
        let Ok((start, end)) = probe.get_body_generic(block_rule, |_| Ok(())) else {
            return false;
        };
        let range = start.span_start()..end.span_end();
        probe.has_generated_in_range(range.clone())
            || probe.has_runtime_literal_in_range(range)
    }

    fn scan_absolute_quote_prefix(
        &self,
        required_depth: usize,
    ) -> Option<(usize, usize, Self)> {
        let mut parser = self.clone();
        let mut absolute_depth = 0;
        let mut content_start = None;

        while parser.current().token == Token::Quote {
            let quote = parser.current();
            let depth_before = absolute_depth;
            absolute_depth += quote.len();
            parser.step().ok()?;
            parser.get_optional_space().ok()?;

            if content_start.is_none() && absolute_depth >= required_depth {
                content_start = Some(if absolute_depth == required_depth {
                    parser.current().span_start()
                } else {
                    quote.span_start() + (required_depth - depth_before)
                });
            }
        }

        Some((content_start?, absolute_depth, parser))
    }

    fn get_native_blockquote_body_text(
        &mut self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> Result<Cow<'t, str>, ParseError> {
        let mut close_scan = self.clone();
        if close_scan.current().token == Token::LineBreak {
            close_scan.step()?;
        }
        let has_close = close_scan.has_native_blockquote_body_end_with_mode(
            block_rule,
            required_depth,
            true,
        );
        if !has_close {
            return Err(self.make_err(ParseErrorKind::RuleFailed));
        }

        let mut body = String::new();
        let mut trailing_line_break_len = 0;

        if self.current().token == Token::LineBreak {
            self.step()?;
        }

        loop {
            let mut outer_prepared = self.clone();
            if outer_prepared.prepare_quote_body_line()? != QuoteBodyLineStatus::Prepared
            {
                return Err(self.make_err(ParseErrorKind::EndOfInput));
            }

            let (content_start, absolute_depth, mut scan) = self
                .scan_absolute_quote_prefix(required_depth)
                .ok_or_else(|| self.make_err(ParseErrorKind::EndOfInput))?;
            scan.set_quote_body_cursor(outer_prepared.quote_body_cursor());

            while !token_is_body_boundary(scan.current().token) {
                let marker_start = scan.current().span_start();
                let mut end = scan.clone();
                if absolute_depth == required_depth
                    && let Ok(name) = end.get_end_block()
                {
                    let name = name.strip_suffix('_').unwrap_or(&name);
                    if block_rule_accepts_end_name(
                        block_rule,
                        name,
                        self.settings().layout.legacy(),
                    ) {
                        if marker_start == content_start {
                            body.truncate(body.len() - trailing_line_break_len);
                        } else {
                            body.push_str(
                                &self.full_text().inner()[content_start..marker_start],
                            );
                        }
                        self.update(&end);
                        return Ok(Cow::Owned(body));
                    }
                }

                scan.step()?;
            }

            if scan.current().token != Token::LineBreak {
                unreachable!("body end scan verified LineBreak");
            }

            let content_end = scan.current().span_start();
            body.push_str(&self.full_text().inner()[content_start..content_end]);
            let line_break = scan.current_slice();
            body.push_str(line_break);
            trailing_line_break_len = line_break.len();
            self.update(&scan);
            self.step()?;
        }
    }

    fn get_native_blockquote_body_text_with_runtime_text_ranges(
        &mut self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> Result<(Cow<'t, str>, Vec<std::ops::Range<usize>>), ParseError> {
        let mut close_scan = self.clone();
        if close_scan.current().token == Token::LineBreak {
            close_scan.step()?;
        }
        let has_close = close_scan.has_native_blockquote_body_end_with_mode(
            block_rule,
            required_depth,
            true,
        );
        if !has_close {
            return Err(self.make_err(ParseErrorKind::RuleFailed));
        }

        let mut body = String::new();
        let mut runtime_text_ranges: Vec<std::ops::Range<usize>> = Vec::new();
        let mut trailing_line_break_len = 0;

        if self.current().token == Token::LineBreak {
            self.step()?;
        }

        loop {
            let mut outer_prepared = self.clone();
            if outer_prepared.prepare_quote_body_line()? != QuoteBodyLineStatus::Prepared
            {
                return Err(self.make_err(ParseErrorKind::EndOfInput));
            }

            let (content_start, absolute_depth, mut scan) = self
                .scan_absolute_quote_prefix(required_depth)
                .ok_or_else(|| self.make_err(ParseErrorKind::EndOfInput))?;
            scan.set_quote_body_cursor(outer_prepared.quote_body_cursor());

            while !token_is_body_boundary(scan.current().token) {
                let marker_start = scan.current().span_start();
                let mut end = scan.clone();
                if absolute_depth == required_depth
                    && let Ok(name) = end.get_end_block()
                {
                    let name = name.strip_suffix('_').unwrap_or(&name);
                    if block_rule_accepts_end_name(
                        block_rule,
                        name,
                        self.settings().layout.legacy(),
                    ) {
                        if marker_start == content_start {
                            body.truncate(body.len() - trailing_line_break_len);
                            let body_end = body.len();
                            runtime_text_ranges.retain(|range| range.start < body_end);
                            for range in &mut runtime_text_ranges {
                                range.end = range.end.min(body_end);
                            }
                        } else {
                            self.append_native_blockquote_body_source(
                                &mut body,
                                &mut runtime_text_ranges,
                                content_start..marker_start,
                            );
                        }
                        self.update(&end);
                        return Ok((Cow::Owned(body), runtime_text_ranges));
                    }
                }

                scan.step()?;
            }

            if scan.current().token != Token::LineBreak {
                return Err(self.make_err(ParseErrorKind::EndOfInput));
            }

            let content_end = scan.current().span_start();
            let line_break_end = scan.current().span_end();
            self.append_native_blockquote_body_source(
                &mut body,
                &mut runtime_text_ranges,
                content_start..content_end,
            );
            self.append_native_blockquote_body_source(
                &mut body,
                &mut runtime_text_ranges,
                content_end..line_break_end,
            );
            trailing_line_break_len = line_break_end - content_end;
            self.update(&scan);
            self.step()?;
        }
    }

    fn append_native_blockquote_body_source(
        &self,
        body: &mut String,
        runtime_text_ranges: &mut Vec<std::ops::Range<usize>>,
        source_range: std::ops::Range<usize>,
    ) {
        let output_start = body.len();
        body.push_str(&self.full_text().inner()[source_range.clone()]);
        runtime_text_ranges.extend(
            self.runtime_text_ranges(source_range.clone())
                .into_iter()
                .map(|range| {
                    output_start + range.start - source_range.start
                        ..output_start + range.end - source_range.start
                }),
        );
    }

    #[inline]
    pub fn get_body_elements(
        &mut self,
        block_rule: &BlockRule,
        as_paragraphs: bool,
    ) -> ParseResult<'r, 't, Vec<Element<'t>>> {
        self.get_body_elements_internal(block_rule, as_paragraphs, false, false)
    }

    fn get_body_elements_internal(
        &mut self,
        block_rule: &BlockRule,
        as_paragraphs: bool,
        restrict_quote_close: bool,
        allow_inline_quote_close: bool,
    ) -> ParseResult<'r, 't, Vec<Element<'t>>> {
        if let Some(error) = self.wikidot_unclosed_body_error(block_rule) {
            return Err(error);
        }

        let previous_format_body = self.set_wikidot_format_collection_body(false);
        let previous_center_line = self.in_wikidot_center_line();
        self.set_in_wikidot_center_line(
            previous_center_line
                && matches!(
                    block_rule.kind,
                    BlockKind::Span | BlockKind::Size | BlockKind::Anchor
                ),
        );

        let track_boundary = self.discarding_hidden_body();
        if track_boundary {
            self.push_hidden_body_boundary(
                block_rule_end_names(block_rule, self.settings().layout.legacy()),
                block_rule.accepts_newlines_outside_body,
            );
        }

        self.push_body_end_boundary(
            block_rule_end_names(block_rule, self.settings().layout.legacy()),
            block_rule.kind == BlockKind::Footnote,
        );

        let result = if as_paragraphs {
            self.get_body_elements_paragraphs(
                block_rule,
                restrict_quote_close,
                allow_inline_quote_close,
            )
        } else {
            self.get_body_elements_no_paragraphs(
                block_rule,
                restrict_quote_close,
                allow_inline_quote_close,
            )
        };

        self.pop_body_end_boundary();

        if track_boundary {
            self.pop_hidden_body_boundary();
        }

        self.set_wikidot_format_collection_body(previous_format_body);
        self.set_in_wikidot_center_line(previous_center_line);

        result
    }

    pub(crate) fn get_body_elements_with_context(
        &mut self,
        block_rule: &BlockRule,
        as_paragraphs: bool,
        body_start: BlockBodyStart,
        wikidot_body_opener_byte: Option<usize>,
    ) -> ParseResult<'r, 't, Vec<Element<'t>>> {
        self.get_body_elements_with_context_policy(
            block_rule,
            as_paragraphs,
            body_start,
            false,
            wikidot_body_opener_byte,
        )
    }

    pub(crate) fn get_body_elements_with_literal_quote_context(
        &mut self,
        block_rule: &BlockRule,
        as_paragraphs: bool,
        body_start: BlockBodyStart,
        wikidot_body_opener_byte: Option<usize>,
    ) -> ParseResult<'r, 't, Vec<Element<'t>>> {
        self.get_body_elements_with_context_policy(
            block_rule,
            as_paragraphs,
            body_start,
            true,
            wikidot_body_opener_byte,
        )
    }

    fn get_body_elements_with_context_policy(
        &mut self,
        block_rule: &BlockRule,
        as_paragraphs: bool,
        body_start: BlockBodyStart,
        literal_residual_quotes: bool,
        wikidot_body_opener_byte: Option<usize>,
    ) -> ParseResult<'r, 't, Vec<Element<'t>>> {
        let opener_for_line =
            wikidot_body_opener_byte.unwrap_or_else(|| self.current().span_start());
        if self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && body_start == BlockBodyStart::Inline
            && wikidot_requires_next_physical_line(block_rule)
            && !(block_rule.kind == BlockKind::Div
                && (wikidot_physical_line_has_textual_div_closer(
                    self.full_text().inner(),
                    opener_for_line,
                ) || self.wikidot_ws_body_pair_covers(opener_for_line)))
        {
            return Err(self.make_err(ParseErrorKind::RuleFailed));
        }

        let Some(required_depth) = self.native_blockquote_depth() else {
            return self.get_body_elements(block_rule, as_paragraphs);
        };
        let same_line_collapsible_close = self
            .full_text()
            .inner()
            .get(self.current().span_start()..)
            .and_then(|rest| rest.split('\n').next())
            .is_some_and(|line| line.to_ascii_lowercase().contains("[[/collapsible]]"));
        let inline_quoted_collapsible = body_start == BlockBodyStart::Inline
            && self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && block_rule.kind == BlockKind::Collapsible;
        let multiline_inline_quoted_collapsible =
            inline_quoted_collapsible && !same_line_collapsible_close;
        let inline_quoted_unquoted_list = body_start == BlockBodyStart::Inline
            && self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && literal_residual_quotes
            && block_rule.is_list_container()
            && self.has_inline_quoted_unquoted_list_close();
        if body_start != BlockBodyStart::NextPhysicalLine
            && !inline_quoted_collapsible
            && !inline_quoted_unquoted_list
        {
            return self.get_body_elements(block_rule, as_paragraphs);
        }
        let allow_inline_quote_close = self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && matches!(
                block_rule.kind,
                BlockKind::Collapsible
                    | BlockKind::Div
                    | BlockKind::Table
                    | BlockKind::TableRow
                    | BlockKind::TableCellRegular
                    | BlockKind::TableCellHeader
                    | BlockKind::TableCellBody
            );
        let tabview_quote_ejection = self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && block_rule.kind == BlockKind::TabView;
        let has_close = if tabview_quote_ejection {
            self.has_native_blockquote_body_end_tolerant(block_rule)
        } else if multiline_inline_quoted_collapsible {
            let mut next_line = self.clone();
            while !matches!(
                next_line.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                if next_line.step().is_err() {
                    break;
                }
            }
            if next_line.current().token == Token::LineBreak && next_line.step().is_ok() {
                next_line.has_native_blockquote_body_end_with_mode(
                    block_rule,
                    required_depth,
                    allow_inline_quote_close,
                )
            } else {
                false
            }
        } else {
            self.has_native_blockquote_body_end_with_mode(
                block_rule,
                required_depth,
                allow_inline_quote_close,
            )
        };
        let has_later_close =
            allow_inline_quote_close && !has_close && self.has_body_end_block(block_rule);
        let has_surplus_list_close = !has_close
            && !has_later_close
            && literal_residual_quotes
            && self.has_surplus_quote_list_close(block_rule, required_depth);
        let has_shallower_close = inline_quoted_unquoted_list
            || (!has_close
                && !has_later_close
                && literal_residual_quotes
                && block_rule.is_list_rule()
                && self.has_shallower_quote_list_close(block_rule, required_depth));
        // BRIEF-SA89: a depth-0 (unquoted) list close after a quoted
        // `[[li]]` head is itself a shallower close, so
        // `!has_shallower_close` must not veto the shallower-text flag
        // for that split shape; the gate's own region scan (head seen
        // before the depth-0 close) is the arbiter. A shallower quoted
        // close still cannot qualify: the region scan returns its
        // depth, not the required depth, so the gate stays false there.
        let has_shallower_text_line = !has_close
            && !has_later_close
            && !has_surplus_list_close
            && literal_residual_quotes
            && block_rule.is_list_container()
            && self.has_shallower_quote_text_line(block_rule, required_depth);
        // BRIEF-UQ91A: the depth-0 close that makes an unquoted-close
        // evaporation eligible is itself a shallower close, so
        // `!has_shallower_close` must not veto the evaporation flag;
        // the gate's own region scan (first close, head requirement)
        // is the arbiter. A shallower quoted close still cannot
        // evaporate: the region scan returns its depth, not the
        // required depth, so the gate stays false there.
        let has_shallower_evaporation = !has_close
            && !has_later_close
            && !has_surplus_list_close
            && literal_residual_quotes
            && block_rule.is_list_container()
            && self.has_shallower_quote_evaporation(block_rule, required_depth);
        let has_shallower_li_close = !has_close
            && !has_later_close
            && !has_surplus_list_close
            && !has_shallower_close
            && !has_shallower_text_line
            && !has_shallower_evaporation
            && literal_residual_quotes
            && block_rule.is_list_container()
            && self.has_shallower_quote_li_close(required_depth);
        // BRIEF-BL57c: a UL/OL whose items' `[[/li]]` closes all come after
        // a blank line still has to run the literal quote body (the blank
        // otherwise routes it to the plain body, where the `>`-prefixed row
        // re-parses as a nested blockquote). The paired close is what live
        // rewards; an `[[li]]` head plus a bare `[[/li]]` close before the
        // list close is the signal.
        let has_blank_in_li_close = !has_close
            && !has_later_close
            && !has_surplus_list_close
            && !has_shallower_li_close
            && !has_shallower_text_line
            && literal_residual_quotes
            && block_rule.is_list_container()
            && self
                .has_li_close_before_list_close(required_depth)
                .is_some();
        if !has_close
            && !has_later_close
            && !has_surplus_list_close
            && !has_shallower_close
            && !has_shallower_li_close
            && !has_shallower_text_line
            && !has_blank_in_li_close
            && !has_shallower_evaporation
        {
            if block_rule.kind == BlockKind::Note {
                return self.get_body_elements(block_rule, as_paragraphs);
            }
            return Err(self.make_err(ParseErrorKind::RuleFailed));
        }

        let previous_cursor = self.quote_body_cursor();
        let previous_body_mode = self.replace_wikidot_quote_boundary_body_mode(
            crate::parsing::parser::QuoteBoundaryBodyMode {
                shallower_li: has_shallower_li_close,
                shallower_text: has_shallower_text_line,
                evaporation: has_shallower_evaporation,
                ..Default::default()
            },
        );
        if multiline_inline_quoted_collapsible || inline_quoted_unquoted_list {
            if literal_residual_quotes {
                self.install_quote_body_cursor_at_current_line_with_literal_residuals(
                    required_depth,
                );
            } else {
                self.install_quote_body_cursor_at_current_line(required_depth);
            }
        } else if literal_residual_quotes {
            self.install_quote_body_cursor_with_literal_residuals(required_depth);
        } else {
            self.install_quote_body_cursor(required_depth);
        }
        let previous_boundary_policy = self.quote_boundary_closes_body();
        self.set_quote_boundary_closes_body(has_later_close || tabview_quote_ejection);
        let result = self.get_body_elements_internal(
            block_rule,
            as_paragraphs,
            true,
            allow_inline_quote_close,
        );
        let ended_at_boundary = if has_later_close && result.is_ok() {
            let mut boundary = self.clone();
            boundary.prepare_quote_body_line()? == QuoteBodyLineStatus::Boundary
        } else {
            false
        };
        if ended_at_boundary {
            if block_rule.kind == BlockKind::Div {
                self.set_pending_wikidot_div_closer(true);
            } else {
                self.set_pending_wikidot_collapsible_closer(true);
            }
        }
        self.set_quote_boundary_closes_body(previous_boundary_policy);
        if result.is_ok()
            && !ended_at_boundary
            && !matches!(
                self.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        {
            self.restore_quote_body_cursor_preserving_prepared_line(previous_cursor);
        } else {
            self.set_quote_body_cursor(previous_cursor);
        }
        self.restore_wikidot_quote_boundary_body_mode(previous_body_mode);

        match result {
            Ok(success) => {
                let parent_owns_break = match block_rule.kind {
                    BlockKind::Note => true,
                    BlockKind::Div
                    | BlockKind::Collapsible
                    | BlockKind::TabView
                    | BlockKind::AlignCenter
                    | BlockKind::AlignLeft
                    | BlockKind::AlignRight
                    | BlockKind::AlignJustify => {
                        self.settings().layout.legacy() && previous_cursor.is_some()
                    }
                    BlockKind::ListUnordered | BlockKind::ListOrdered => {
                        self.settings().layout.legacy()
                            && previous_cursor
                                .is_some_and(|cursor| !cursor.literal_residual_quotes)
                            && !crate::parsing::rule::impls::table::wikidot_current_explicit_list_is_scored(self)
                    }
                    _ => false,
                };
                if parent_owns_break && self.current().token == Token::LineBreak {
                    self.hold_quote_body_through_parent_break();
                } else if self.current().token == Token::LineBreak {
                    self.step()?;
                }
                Ok(success)
            }
            Err(error) => Err(error),
        }
    }

    pub fn discard_body_elements(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<DiscardedBodyOutcome, ParseError> {
        let mutable_state = self.get_mutable_state();
        let mut fork = self.clone();
        let was_discarding = fork.discarding_hidden_body();
        fork.set_discarding_hidden_body(true);
        fork.push_hidden_body_boundary(
            block_rule_end_names(block_rule, fork.settings().layout.legacy()),
            block_rule.accepts_newlines_outside_body,
        );
        fork.push_body_end_boundary(
            block_rule_end_names(block_rule, fork.settings().layout.legacy()),
            block_rule.kind == BlockKind::Footnote,
        );

        let discard_result =
            fork.consume_body_no_paragraphs(block_rule, false, false, |_| {});
        fork.pop_body_end_boundary();
        fork.pop_hidden_body_boundary();

        let outcome = if discard_result.is_err() {
            fork.skip_to_input_end()?;
            DiscardedBodyOutcome::FailedClosedThroughInputEnd
        } else {
            DiscardedBodyOutcome::Discarded
        };

        fork.set_discarding_hidden_body(was_discarding);
        self.update(&fork);
        self.reset_mutable_state(mutable_state);
        Ok(outcome)
    }

    pub(crate) fn discard_body_elements_with_literal_quote_context(
        &mut self,
        block_rule: &BlockRule,
        body_start: BlockBodyStart,
    ) -> Result<DiscardedBodyOutcome, ParseError> {
        self.discard_body_elements_with_context_policy(block_rule, body_start, true)
    }

    fn discard_body_elements_with_context_policy(
        &mut self,
        block_rule: &BlockRule,
        body_start: BlockBodyStart,
        literal_residual_quotes: bool,
    ) -> Result<DiscardedBodyOutcome, ParseError> {
        let Some(required_depth) = self.native_blockquote_depth() else {
            return self.discard_body_elements(block_rule);
        };
        if body_start != BlockBodyStart::NextPhysicalLine {
            return self.discard_body_elements(block_rule);
        }
        if !self.has_native_blockquote_body_end(block_rule, required_depth) {
            return Err(self.make_err(ParseErrorKind::RuleFailed));
        }

        let previous_cursor = self.quote_body_cursor();
        if literal_residual_quotes {
            self.install_quote_body_cursor_with_literal_residuals(required_depth);
        } else {
            self.install_quote_body_cursor(required_depth);
        }
        let result = self.discard_body_elements(block_rule);
        self.set_quote_body_cursor(previous_cursor);

        if result.is_ok() && self.current().token == Token::LineBreak {
            self.step()?;
        }
        result
    }

    fn get_body_elements_paragraphs(
        &mut self,
        block_rule: &BlockRule,
        restrict_quote_close: bool,
        allow_inline_quote_close: bool,
    ) -> ParseResult<'r, 't, Vec<Element<'t>>> {
        let mut first = true;
        let rule = self.rule();

        let is_end = move |parser: &mut Parser<'r, 't>| {
            let first_iteration = first;
            let result = parser.verify_end_block(
                first,
                block_rule,
                restrict_quote_close,
                allow_inline_quote_close,
            );
            first = false;

            // A tab ends at its first closer. An orphan `[[tab]]…[[/tab]]` pair
            // inside a tab body does not reserve that closer: live ends the
            // outer tab at the first closer and treats the tail as recovery
            // content (saved-page probes muse-probe-tvp-o1/o12, BRIEF-TVP (17);
            // the former nested-tab veto encoded behavior live does not have).

            if result.is_none()
                && parser.discarding_hidden_body()
                && parser.at_hidden_body_ancestor_boundary()
            {
                return Err(parser.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if result.is_none()
                && block_rule.kind != BlockKind::Bibliography
                && !parser.discarding_hidden_body()
                && parser.wikidot_at_joined_bibliography_closer()
            {
                return Ok(true);
            }

            if result.is_none()
                && block_rule.kind == BlockKind::Div
                && parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && parser.current().token == Token::LeftBlockEnd
            {
                let mut probe = parser.clone();
                if let Ok(name) = probe.get_end_block() {
                    let bare = name.strip_suffix('_').unwrap_or(name.as_ref());
                    if matches!(
                        bare.to_ascii_lowercase().as_str(),
                        "tab" | "tabview" | "tabs"
                    ) && parser.wikidot_ancestor_boundary_accepts(bare)
                    {
                        parser.set_wikidot_div_yielded_to_tab();
                        return Ok(true);
                    }
                }
            }

            if result.is_none()
                && parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && matches!(
                    block_rule.kind,
                    BlockKind::Div
                        | BlockKind::Collapsible
                        | BlockKind::Note
                        | BlockKind::AlignLeft
                        | BlockKind::AlignRight
                        | BlockKind::AlignCenter
                        | BlockKind::AlignJustify
                )
                && parser.wikidot_ancestor_boundary_accepts_table_cell_end()
                && parser.wikidot_flat_pair_open_at(parser.current().span_start())
            {
                if block_rule.kind == BlockKind::Div {
                    parser.set_wikidot_div_yielded_to_tab();
                }
                return Ok(true);
            }

            if result.is_none()
                && !parser.discarding_hidden_body()
                && parser.at_ancestor_body_end_boundary()
            {
                return Err(parser.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if result.is_none()
                && parser.terminate_at_wikidot_list_close(block_rule, first_iteration)
            {
                return Ok(true);
            }

            if block_rule.kind == BlockKind::Footnote
                && parser.settings().layout.legacy()
                && !parser.discarding_hidden_body()
                && parser.wikidot_footnote_at_enclosing_closer().is_some()
            {
                return Ok(true);
            }

            Ok(result.is_some())
        };
        gather_paragraphs(self, rule, Some(is_end))
    }

    fn get_body_elements_no_paragraphs(
        &mut self,
        block_rule: &BlockRule,
        restrict_quote_close: bool,
        allow_inline_quote_close: bool,
    ) -> ParseResult<'r, 't, Vec<Element<'t>>> {
        let mut all_elements = Vec::new();
        let mut all_errors = Vec::new();
        let mut paragraph_safe = true;

        let process = |consumed: crate::parsing::ParseSuccess<'r, 't, Elements<'t>>| {
            let elements = consumed.chain(&mut all_errors, &mut paragraph_safe);
            all_elements.extend(elements);
        };
        self.consume_body_no_paragraphs(
            block_rule,
            restrict_quote_close,
            allow_inline_quote_close,
            process,
        )?;

        ok!(paragraph_safe; all_elements, all_errors)
    }

    pub(crate) fn get_body_element_segments(
        &mut self,
        block_rule: &BlockRule,
    ) -> ParseResult<'r, 't, Vec<Vec<Element<'t>>>> {
        let track_boundary = self.discarding_hidden_body();
        if track_boundary {
            self.push_hidden_body_boundary(
                block_rule_end_names(block_rule, self.settings().layout.legacy()),
                block_rule.accepts_newlines_outside_body,
            );
        }

        let body_names_len = self.push_inline_container_body(block_rule.name);

        self.push_body_end_boundary(
            block_rule_end_names(block_rule, self.settings().layout.legacy()),
            block_rule.kind == BlockKind::Footnote,
        );

        let result = self.get_body_element_segments_internal(block_rule);
        self.restore_inline_container_body(body_names_len);

        self.pop_body_end_boundary();

        if track_boundary {
            self.pop_hidden_body_boundary();
        }

        result
    }

    fn literal_block_head_in_inline_body(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<Option<Element<'t>>, ParseError> {
        if self.settings().layout.legacy() {
            return Ok(None);
        }
        let Some(name) = self.block_head_name_here() else {
            return Ok(None);
        };
        let literal = match block_rule.kind {
            BlockKind::Hidden | BlockKind::Invisible => false,
            _ => {
                matches!(name.as_str(), "div" | "blockquote" | "code")
                    || (matches!(block_rule.kind, BlockKind::Span | BlockKind::Size)
                        && block_rule
                            .accepts_names
                            .iter()
                            .any(|accepted| accepted.eq_ignore_ascii_case(&name))
                        && !self.inline_body_same_name_may_form(block_rule, &name))
            }
        };
        if !literal {
            return Ok(None);
        }
        self.take_block_head_text()
    }

    fn inline_body_same_name_may_form(&self, block_rule: &BlockRule, name: &str) -> bool {
        let needed = self.inline_container_body_depth(block_rule.name) + 1;
        let remaining = self.remaining();
        let mut closers = 0_usize;
        let mut index = 0;
        while let Some(token) = remaining.get(index) {
            if token.token == Token::LeftBlockEnd {
                let mut probe = index + 1;
                if remaining
                    .get(probe)
                    .is_some_and(|token| token.token == Token::Whitespace)
                {
                    probe += 1;
                }
                if let Some(name_token) = remaining.get(probe) {
                    let candidate = name_token
                        .slice_in(self.full_text().inner())
                        .strip_suffix('_')
                        .unwrap_or(name_token.slice_in(self.full_text().inner()));
                    if candidate.eq_ignore_ascii_case(name) {
                        closers += 1;
                    }
                }
            }
            index += 1;
        }
        closers >= needed
    }

    fn get_body_element_segments_internal(
        &mut self,
        block_rule: &BlockRule,
    ) -> ParseResult<'r, 't, Vec<Vec<Element<'t>>>> {
        debug_assert!(
            !self.settings().layout.legacy(),
            "paragraph-split body segments are a wikijump-layout mechanism",
        );

        let mut segments: Vec<Vec<Element<'t>>> = vec![Vec::new()];
        let mut all_errors = Vec::new();
        let mut paragraph_safe = true;
        let mut first = true;

        loop {
            if self.prepare_quote_body_line()? == QuoteBodyLineStatus::Boundary {
                return Err(self.make_err(ParseErrorKind::EndOfInput));
            }

            if self
                .verify_end_block(first, block_rule, false, false)
                .is_some()
                || self.terminate_at_wikidot_list_close(block_rule, first)
            {
                break;
            }

            if self.discarding_hidden_body() && self.at_hidden_body_ancestor_boundary() {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if block_rule.kind != BlockKind::Bibliography
                && !self.discarding_hidden_body()
                && self.wikidot_at_joined_bibliography_closer()
            {
                return Ok(crate::parsing::ParseSuccess::new(
                    segments,
                    all_errors,
                    paragraph_safe,
                ));
            }

            if !self.discarding_hidden_body() && self.at_ancestor_body_end_boundary() {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if self.current().token == Token::ParagraphBreak {
                self.step()?;
                first = false;
                segments.push(Vec::new());
                continue;
            }

            first = false;
            if let Some(element) = self.literal_block_head_in_inline_body(block_rule)? {
                segments
                    .last_mut()
                    .expect("segments always has a current segment")
                    .push(element);
                continue;
            }

            self.set_wikidot_line_follows_block(false);
            match consume(self) {
                Ok(consumed) => {
                    let crate::parsing::ParseSuccess {
                        item,
                        errors,
                        paragraph_safe: safe,
                        paragraph_split,
                        ..
                    } = consumed;
                    all_errors.extend(errors);
                    paragraph_safe &= safe;
                    let elements = match item {
                        Elements::Multiple(elements) => elements,
                        Elements::Single(element) => vec![element],
                        Elements::None => Vec::new(),
                    };
                    match paragraph_split {
                        Some(counts) => {
                            distribute_paragraph_split(
                                &mut segments,
                                None,
                                None,
                                elements,
                                &counts,
                            );
                        }
                        None => {
                            segments
                                .last_mut()
                                .expect("segments always has a current segment")
                                .extend(elements);
                        }
                    }
                }
                Err(_error)
                    if self.discarding_hidden_body()
                        && !self.settings().layout.legacy()
                        && self.at_hidden_body_boundary() => {}
                Err(error) => return Err(error),
            }
        }

        Ok(crate::parsing::ParseSuccess::new(
            segments,
            all_errors,
            paragraph_safe,
        ))
    }

    pub(crate) fn get_body_element_segments_iftags(
        &mut self,
        block_rule: &BlockRule,
    ) -> ParseResult<'r, 't, (BodyElementSegments<'t>, bool)> {
        let mut segments: Vec<Vec<Element<'t>>> = vec![Vec::new()];
        let mut segment_safe: Vec<bool> = vec![true];
        let mut segment_kinds: Vec<ParagraphSplitKind> =
            vec![ParagraphSplitKind::Paragraph];
        let mut all_errors = Vec::new();
        let mut paragraph_safe = true;
        let mut first = true;
        let mut trailing = false;
        let gate_items_allowed = self.gate_items_allowed();
        self.set_gate_items_allowed(false);
        let items_context = self.settings().layout.legacy()
            && !self.discarding_hidden_body()
            && (self.in_wikidot_single_line_content()
                || self.in_wikidot_definition_list_line())
            && gate_items_allowed;
        let mut items_open = items_context;
        let mut after_item = false;
        let mut escape_split: Option<usize> = None;
        let mut line_began = self.start_of_line();

        loop {
            if self.prepare_quote_body_line()? == QuoteBodyLineStatus::Boundary {
                return Err(self.make_err(ParseErrorKind::EndOfInput));
            }

            let before_end_token = self.current().token;
            if self
                .verify_end_block(first, block_rule, false, false)
                .is_some()
            {
                trailing = before_end_token == Token::LineBreak;
                break;
            }

            if self.terminate_at_wikidot_list_close(block_rule, first) {
                break;
            }

            if self.discarding_hidden_body() && self.at_hidden_body_ancestor_boundary() {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if !self.discarding_hidden_body() && self.at_body_end_boundary() {
                let last = segments
                    .last_mut()
                    .expect("segments always has a current segment");
                while matches!(last.last(), Some(Element::LineBreak)) {
                    last.pop();
                }
                break;
            }

            if let Some(designated) = self.wikidot_iftags_body_end()
                && self.current().span_start() > designated
            {
                break;
            }

            if self.current().token == Token::InputEnd
                && self.settings().layout.legacy()
                && !self.discarding_hidden_body()
            {
                break;
            }

            if self.current().token == Token::ParagraphBreak {
                self.step()?;
                first = false;
                segments.push(Vec::new());
                segment_safe.push(true);
                segment_kinds.push(ParagraphSplitKind::Paragraph);
                after_item = false;
                items_open = false;
                line_began = true;
                continue;
            }

            first = false;
            let marker_here = if line_began {
                crate::parsing::rule::impls::list_item_marker_here(self)
            } else {
                None
            };
            if let Some(list_type) = marker_here {
                if items_open {
                    segments.push(Vec::new());
                    segment_safe.push(true);
                    segment_kinds.push(ParagraphSplitKind::Item(list_type));
                    let line_consumed =
                        crate::parsing::rule::impls::collect_gate_body_list_line(self)?;
                    let crate::parsing::ParseSuccess {
                        item: (line_elements, line_ends_run, line_escape),
                        errors: line_errors,
                        paragraph_safe: line_safe,
                        ..
                    } = line_consumed;
                    all_errors.extend(line_errors);
                    paragraph_safe &= line_safe;
                    segments
                        .last_mut()
                        .expect("segments always has a current segment")
                        .extend(line_elements);
                    match line_escape {
                        Some(escape) => {
                            let layout = escape.into_layout();
                            let flat = layout.elements;
                            let entries = layout.entries;
                            let escape_safe = layout.paragraph_safe;
                            paragraph_safe &= escape_safe;
                            segments.push(Vec::new());
                            segment_safe.push(true);
                            segment_kinds.push(ParagraphSplitKind::Paragraph);
                            distribute_paragraph_split(
                                &mut segments,
                                Some(&mut segment_safe),
                                Some(&mut segment_kinds),
                                flat,
                                &entries,
                            );
                            items_open = false;
                            after_item = false;
                        }
                        None => {
                            after_item = true;
                            if line_ends_run {
                                items_open = false;
                            }
                        }
                    }
                    continue;
                }
                if after_item {
                    segments.push(Vec::new());
                    segment_safe.push(true);
                    segment_kinds.push(ParagraphSplitKind::Paragraph);
                    after_item = false;
                } else if segments.len() == 1 {
                    match escape_split {
                        Some(position) if position < segments[0].len() => {
                            let tail = segments[0].split_off(position);
                            segments.push(tail);
                            segment_safe.push(true);
                            segment_kinds.push(ParagraphSplitKind::Paragraph);
                            segments.push(Vec::new());
                            segment_safe.push(true);
                            segment_kinds.push(ParagraphSplitKind::Paragraph);
                        }
                        Some(_) => {
                            segments.push(Vec::new());
                            segment_safe.push(true);
                            segment_kinds.push(ParagraphSplitKind::Paragraph);
                        }
                        None => {}
                    }
                } else if !segments
                    .last()
                    .expect("segments always has a current segment")
                    .is_empty()
                {
                    segments.push(Vec::new());
                    segment_safe.push(true);
                    segment_kinds.push(ParagraphSplitKind::Paragraph);
                }
            } else if line_began {
                if items_open {
                    items_open = false;
                    if segments.len() == 1 && !after_item {
                        escape_split = Some(segments[0].len());
                    }
                }
                if after_item {
                    segments.push(Vec::new());
                    segment_safe.push(true);
                    segment_kinds.push(ParagraphSplitKind::Paragraph);
                    after_item = false;
                }
            }
            let before = self.remaining();
            let before_token = self.current().token;
            self.set_wikidot_line_follows_block(false);
            {
                let consumed = consume(self)?;
                self.take_wikidot_mixed_paragraph_ownership();
                let crate::parsing::ParseSuccess {
                    item,
                    errors,
                    paragraph_safe: safe,
                    paragraph_split,
                    ..
                } = consumed;
                all_errors.extend(errors);
                paragraph_safe &= safe;
                let elements = match item {
                    Elements::Multiple(elements) => elements,
                    Elements::Single(element) => vec![element],
                    Elements::None => Vec::new(),
                };
                let steps = before.len() - self.remaining().len();
                let absorbed_trailing_break = paragraph_split.is_none()
                    && match steps {
                        0 => false,
                        1 => before_token == Token::ParagraphBreak,
                        _ => before[steps - 2].token == Token::ParagraphBreak,
                    };
                match paragraph_split {
                    Some(counts) => {
                        distribute_paragraph_split(
                            &mut segments,
                            Some(&mut segment_safe),
                            Some(&mut segment_kinds),
                            elements,
                            &counts,
                        );
                    }
                    None => {
                        let current = segment_safe
                            .last_mut()
                            .expect("segment_safe always has a current segment");
                        *current &= safe;
                        segments
                            .last_mut()
                            .expect("segments always has a current segment")
                            .extend(elements);
                        if segments.len() > 1
                            && self.take_wikidot_div_literal_recovered()
                            && !segment_safe.last().copied().unwrap_or(true)
                        {
                            let segment = segments
                                .last_mut()
                                .expect("segments always has a current segment");
                            if segment.len() == 1
                                && let Some(Element::Text(text)) = segment.first_mut()
                            {
                                strip_leading_newline(text);
                                let current = segment_safe
                                    .last_mut()
                                    .expect("segment_safe always has a current segment");
                                *current = true;
                            }
                        }
                    }
                }
                if absorbed_trailing_break {
                    segments.push(Vec::new());
                    segment_safe.push(true);
                    segment_kinds.push(ParagraphSplitKind::Paragraph);
                }
                if steps >= 1 {
                    let last_token = if steps == 1 {
                        before_token
                    } else {
                        before[steps - 1].token
                    };
                    line_began = last_token == Token::LineBreak
                        || last_token == Token::ParagraphBreak;
                }
            }
        }

        if segments.len() > 1 {
            let last_index = segments.len() - 1;
            for (index, segment) in segments.iter_mut().enumerate() {
                if index > 0 {
                    trim_segment_leading_blanks(segment);
                }
                if index < last_index {
                    trim_segment_trailing_blanks(segment);
                }
            }
        }

        Ok(crate::parsing::ParseSuccess::new(
            ((segments, segment_safe, segment_kinds), trailing),
            all_errors,
            paragraph_safe,
        ))
    }

    pub(crate) fn get_body_element_segments_iftags_in_quote(
        &mut self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> ParseResult<'r, 't, (Vec<QuoteGateSegment<'t>>, bool)> {
        let original_cursor = self.quote_body_cursor();
        let mut segments: Vec<QuoteGateSegment<'t>> = vec![QuoteGateSegment {
            elements: Vec::new(),
            paragraph_safe: true,
            kind: QuoteGateSegmentKind::InRun,
            boundary: QuoteGateBoundary::Start,
            split_kind: ParagraphSplitKind::Paragraph,
        }];
        let mut all_errors = Vec::new();
        let mut paragraph_safe = true;
        let mut first = true;
        let trailing = false;
        let mut escaped = false;
        let mut consumed_any = false;
        let mut resolve_kind = false;
        let mut resolve_from_blank = false;
        let mut row_depth: Option<usize> = None;

        loop {
            if self.current().token == Token::ParagraphBreak {
                let current_kind = segments
                    .last()
                    .expect("segments always has a current segment")
                    .kind;
                let same_run = consumed_any
                    && matches!(
                        current_kind,
                        QuoteGateSegmentKind::InRun
                            | QuoteGateSegmentKind::QuoteRow(_)
                            | QuoteGateSegmentKind::EscapedQuote { .. }
                    )
                    && self.quote_body_close_allowed_here();
                self.step()?;
                first = false;
                if same_run {
                    segments.push(QuoteGateSegment {
                        elements: Vec::new(),
                        paragraph_safe: true,
                        kind: current_kind,
                        boundary: QuoteGateBoundary::SameRun,
                        split_kind: ParagraphSplitKind::Paragraph,
                    });
                } else {
                    if row_depth.is_some() {
                        self.set_quote_body_cursor(original_cursor);
                        row_depth = None;
                    }
                    escaped = true;
                    resolve_kind = true;
                    resolve_from_blank = true;
                    segments.push(QuoteGateSegment {
                        elements: Vec::new(),
                        paragraph_safe: true,
                        kind: QuoteGateSegmentKind::EscapedPlain,
                        boundary: QuoteGateBoundary::NewRun,
                        split_kind: ParagraphSplitKind::Paragraph,
                    });
                }
                continue;
            }

            let position_before = self.current().span_start();
            let status = self.prepare_quote_body_line()?;
            let moved = self.current().span_start() != position_before;
            let scan_depth =
                quote_line_depth(self.full_text().inner(), self.current().span_start());
            let line_kind = match status {
                QuoteBodyLineStatus::Boundary => {
                    if scan_depth == 0 {
                        Some(QuoteGateSegmentKind::EscapedPlain)
                    } else if resolve_from_blank {
                        Some(QuoteGateSegmentKind::EscapedQuote {
                            depth: scan_depth,
                            stripped: false,
                        })
                    } else if let Some(depth) = row_depth {
                        if scan_depth < depth {
                            Some(QuoteGateSegmentKind::QuoteRow(scan_depth))
                        } else {
                            Some(QuoteGateSegmentKind::EscapedQuote {
                                depth: scan_depth,
                                stripped: false,
                            })
                        }
                    } else if scan_depth < required_depth {
                        Some(QuoteGateSegmentKind::QuoteRow(scan_depth))
                    } else {
                        Some(QuoteGateSegmentKind::EscapedQuote {
                            depth: scan_depth,
                            stripped: false,
                        })
                    }
                }
                QuoteBodyLineStatus::Prepared if moved => {
                    if let Some(depth) = row_depth {
                        Some(QuoteGateSegmentKind::QuoteRow(depth))
                    } else if escaped {
                        Some(QuoteGateSegmentKind::EscapedQuote {
                            depth: scan_depth,
                            stripped: true,
                        })
                    } else {
                        Some(QuoteGateSegmentKind::InRun)
                    }
                }
                _ => None,
            };

            let mut restart_line = false;
            if resolve_kind {
                if let Some(kind) = line_kind {
                    segments
                        .last_mut()
                        .expect("segments always has a current segment")
                        .kind = kind;
                    match kind {
                        QuoteGateSegmentKind::QuoteRow(depth) => {
                            self.install_quote_body_cursor_with_literal_residuals(depth);
                            row_depth = Some(depth);
                            restart_line = true;
                        }
                        _ => {
                            row_depth = None;
                        }
                    }
                    if !matches!(
                        kind,
                        QuoteGateSegmentKind::InRun | QuoteGateSegmentKind::QuoteRow(_)
                    ) {
                        escaped = true;
                    }
                    resolve_kind = false;
                    resolve_from_blank = false;
                }
            } else if let Some(kind) = line_kind {
                let current_kind = segments
                    .last()
                    .expect("segments always has a current segment")
                    .kind;
                if kind != current_kind {
                    let segment = segments
                        .last_mut()
                        .expect("segments always has a current segment");
                    if matches!(segment.elements.last(), Some(Element::LineBreak)) {
                        segment.elements.pop();
                    }
                    if row_depth.is_some() {
                        self.set_quote_body_cursor(original_cursor);
                        row_depth = None;
                    }
                    if let QuoteGateSegmentKind::QuoteRow(depth) = kind {
                        self.install_quote_body_cursor_with_literal_residuals(depth);
                        row_depth = Some(depth);
                        restart_line = true;
                    }
                    if !matches!(
                        kind,
                        QuoteGateSegmentKind::InRun | QuoteGateSegmentKind::QuoteRow(_)
                    ) {
                        escaped = true;
                    }
                    segments.push(QuoteGateSegment {
                        elements: Vec::new(),
                        paragraph_safe: true,
                        kind,
                        boundary: QuoteGateBoundary::NewRun,
                        split_kind: ParagraphSplitKind::Paragraph,
                    });
                }
            }
            if restart_line {
                continue;
            }

            if self.current().token == Token::ParagraphBreak {
                continue;
            }

            if self.current().token == Token::LineBreak
                && matches!(
                    segments
                        .last()
                        .expect("segments always has a current segment")
                        .kind,
                    QuoteGateSegmentKind::InRun
                        | QuoteGateSegmentKind::QuoteRow(_)
                        | QuoteGateSegmentKind::EscapedQuote { .. }
                )
                && self.quote_body_close_allowed_here()
            {
                let kind = segments
                    .last()
                    .expect("segments always has a current segment")
                    .kind;
                self.step()?;
                first = false;
                segments.push(QuoteGateSegment {
                    elements: Vec::new(),
                    paragraph_safe: true,
                    kind,
                    boundary: QuoteGateBoundary::SameRun,
                    split_kind: ParagraphSplitKind::Paragraph,
                });
                continue;
            }

            if self
                .verify_end_block(first, block_rule, false, false)
                .is_some()
            {
                break;
            }

            if self.terminate_at_wikidot_list_close(block_rule, first) {
                break;
            }

            if self.discarding_hidden_body() && self.at_hidden_body_ancestor_boundary() {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if let Some(designated) = self.wikidot_iftags_body_end()
                && self.current().span_start() > designated
            {
                break;
            }

            if self.current().token == Token::InputEnd
                && self.settings().layout.legacy()
                && !self.discarding_hidden_body()
            {
                break;
            }

            first = false;
            let before = self.remaining();
            let before_token = self.current().token;
            let clear_cursor = matches!(
                segments
                    .last()
                    .expect("segments always has a current segment")
                    .kind,
                QuoteGateSegmentKind::EscapedPlain
                    | QuoteGateSegmentKind::EscapedQuote {
                        stripped: false,
                        ..
                    }
            );
            let saved_cursor = self.quote_body_cursor();
            if clear_cursor {
                self.set_quote_body_cursor(None);
            }
            self.set_wikidot_line_follows_block(false);
            let consume_result = consume(self);
            if clear_cursor {
                self.set_quote_body_cursor(saved_cursor);
            }
            {
                let consumed = consume_result?;
                self.take_wikidot_mixed_paragraph_ownership();
                let crate::parsing::ParseSuccess {
                    item,
                    errors,
                    paragraph_safe: safe,
                    paragraph_split,
                    ..
                } = consumed;
                all_errors.extend(errors);
                paragraph_safe &= safe;
                let elements = match item {
                    Elements::Multiple(elements) => elements,
                    Elements::Single(element) => vec![element],
                    Elements::None => Vec::new(),
                };
                let steps = before.len() - self.remaining().len();
                consumed_any |= steps > 0 || !elements.is_empty();
                let absorbed_trailing_break = paragraph_split.is_none()
                    && match steps {
                        0 => false,
                        1 => before_token == Token::ParagraphBreak,
                        _ => before[steps - 2].token == Token::ParagraphBreak,
                    };
                match paragraph_split {
                    Some(counts) => {
                        distribute_quote_gate_split(&mut segments, elements, &counts);
                    }
                    None => {
                        let current = segments
                            .last_mut()
                            .expect("segments always has a current segment");
                        current.paragraph_safe &= safe;
                        current.elements.extend(elements);
                        if segments.len() > 1
                            && self.take_wikidot_div_literal_recovered()
                            && !segments
                                .last()
                                .expect("segments always has a current segment")
                                .paragraph_safe
                        {
                            let segment = segments
                                .last_mut()
                                .expect("segments always has a current segment");
                            if segment.elements.len() == 1
                                && let Some(Element::Text(text)) =
                                    segment.elements.first_mut()
                            {
                                strip_leading_newline(text);
                                segment.paragraph_safe = true;
                            }
                        }
                    }
                }
                if absorbed_trailing_break {
                    if row_depth.is_some() {
                        self.set_quote_body_cursor(original_cursor);
                        row_depth = None;
                    }
                    resolve_kind = true;
                    segments.push(QuoteGateSegment {
                        elements: Vec::new(),
                        paragraph_safe: true,
                        kind: QuoteGateSegmentKind::EscapedPlain,
                        boundary: QuoteGateBoundary::NewRun,
                        split_kind: ParagraphSplitKind::Paragraph,
                    });
                }
            }
        }

        if segments.len() > 1 {
            let last_index = segments.len() - 1;
            for (index, segment) in segments.iter_mut().enumerate() {
                if index > 0 {
                    trim_segment_leading_blanks(&mut segment.elements);
                }
                if index < last_index {
                    trim_segment_trailing_blanks(&mut segment.elements);
                }
            }
        }

        Ok(crate::parsing::ParseSuccess::new(
            (segments, trailing),
            all_errors,
            paragraph_safe,
        ))
    }

    pub(crate) fn wrap_body_segments(
        &mut self,
        segments: Vec<Vec<Element<'t>>>,
        ctype: ContainerType,
        attributes: AttributeMap<'t>,
        paragraph_safe: bool,
    ) -> (Elements<'t>, Option<Vec<ParagraphSplitEntry>>) {
        if segments.len() == 1 {
            let elements = segments.into_iter().next().expect("single segment present");
            let container = Container::new(ctype, elements, attributes);
            return (
                Elements::Single(Element::Container(Box::new(container))),
                None,
            );
        }

        let last_index = segments.len() - 1;
        let mut counts = Vec::with_capacity(segments.len());
        let mut containers = Vec::new();
        for (index, mut segment) in segments.into_iter().enumerate() {
            if index > 0 {
                trim_segment_leading_blanks(&mut segment);
            }
            if index < last_index {
                trim_segment_trailing_blanks(&mut segment);
            }

            if segment.is_empty() {
                counts.push((0, paragraph_safe, ParagraphSplitKind::Paragraph));
            } else {
                counts.push((1, paragraph_safe, ParagraphSplitKind::Paragraph));
                containers.push(Element::Container(Box::new(Container::new(
                    ctype,
                    segment,
                    attributes.clone(),
                ))));
            }
        }

        let elements = match containers.len() {
            0 => Elements::None,
            1 => Elements::Single(
                containers
                    .into_iter()
                    .next()
                    .expect("single container present"),
            ),
            _ => Elements::Multiple(containers),
        };
        (elements, Some(counts))
    }

    pub fn get_body_elements_inline_container(
        &mut self,
        block_rule: &BlockRule,
        ctype: ContainerType,
        attributes: AttributeMap<'t>,
    ) -> ParseResult<'r, 't, Elements<'t>> {
        if self.settings().layout.legacy() {
            let body = self.get_body_elements(block_rule, false)?;
            let (elements, errors, paragraph_safe) = body.into();
            let element =
                Element::Container(Box::new(Container::new(ctype, elements, attributes)));
            return ok!(paragraph_safe; element, errors);
        }

        let body = self.get_body_element_segments(block_rule)?;
        let (segments, errors, paragraph_safe) = body.into();
        let (elements, paragraph_split) =
            self.wrap_body_segments(segments, ctype, attributes, paragraph_safe);
        let mut success =
            crate::parsing::ParseSuccess::new(elements, errors, paragraph_safe);
        success.paragraph_split = paragraph_split;
        Ok(success)
    }

    fn tab_structure_follows_blank(&self) -> bool {
        if self.current().token != Token::ParagraphBreak {
            return false;
        }
        let required = self.native_blockquote_depth().unwrap_or(0);
        if required == 0 {
            return false;
        }
        let mut probe = self.clone();
        if probe.step().is_err() {
            return false;
        }
        while matches!(probe.current().token, Token::LineBreak) {
            if probe.step().is_err() {
                return false;
            }
        }
        let mut depth = 0usize;
        while probe.current().token == Token::Quote {
            depth += probe.current_slice().len();
            if probe.step().is_err() {
                return false;
            }
            if probe.get_optional_space().is_err() {
                return false;
            }
        }
        if depth != required {
            return false;
        }
        if matches!(
            probe.current().token,
            Token::LeftBlock | Token::LeftBlockStar
        ) {
            return probe.get_block_name(false).is_ok_and(
                |BlockHeadName { name, .. }| name.eq_ignore_ascii_case("tab"),
            );
        }
        if probe.current().token == Token::LeftBlockEnd {
            return probe.get_end_block().is_ok_and(|name| {
                let name = name.as_ref();
                name.eq_ignore_ascii_case("tab")
                    || name.eq_ignore_ascii_case("tabview")
                    || name.eq_ignore_ascii_case("tabs")
            });
        }
        false
    }

    fn consume_body_no_paragraphs<F>(
        &mut self,
        block_rule: &BlockRule,
        restrict_quote_close: bool,
        allow_inline_quote_close: bool,
        mut process: F,
    ) -> Result<(), ParseError>
    where
        F: FnMut(crate::parsing::ParseSuccess<'r, 't, Elements<'t>>),
    {
        let mut first = true;
        let body_start_byte = self.current().span_start();

        loop {
            // BRIEF-NI91 arm: at the first body line, a headless region
            // ending at an exact-type depth-0 list close arms the
            // headless aftermath (`3`/`4` with shallow text, `5`/`6`
            // empty) and records the close span. Any head, content
            // (including mid-depth quoted rows, which the hoist skips as
            // body rows), block marker, or other first close leaves the
            // existing paths untouched; never overwrites a pending flag.
            // Runs at loop top (not only at Boundary lines) so a leading
            // blank row does not hide the region from the scan.
            if first
                && self.wikidot_pending_unquoted_evaporation_close().is_none()
                && !self.discarding_hidden_body()
                && self.settings().layout.legacy()
                && let Some(list) = block_rule.unquoted_list_kind()
                && let Some((has_text, close_span)) =
                    self.headless_unquoted_close_region(block_rule)
            {
                self.set_wikidot_pending_unquoted_evaporation_close(Some(if has_text {
                    UnquotedCloseAftermath::HeadlessHoisted { list, close_span }
                } else {
                    UnquotedCloseAftermath::HeadlessEmpty { list, close_span }
                }));
            }
            // BRIEF-QR45 part (a): a UL/OL whose body contains a shallower
            // bare `[[/li]]` auto-closes before its quoted `[[ /ul]]`/`[[ /ol]]`
            // row. Soft-end here without consuming that row; blockquote ends
            // its run and the fresh run renders the paired close as break/bare.
            // Only a quoted close at the required depth matches (shallower
            // quoted closes, e.g. v6, are Boundary lines handled below), so
            // v6 keeps its single-quote close. Once an LI just closed at the
            // shallower line (v2m), the UL also ends at the next line
            // boundary so `> [[li]]b` starts a fresh run instead of merging.
            // BRIEF-BL57c: the same split applies when an LI just closed at
            // the required depth and its body tolerated a blank line (blc-y:
            // the follower renders in a fresh blockquote).
            if restrict_quote_close
                && !first
                && !self.discarding_hidden_body()
                && self.settings().layout.legacy()
                && block_rule.is_list_container()
                && ((self.wikidot_quote_boundary_shallower_li()
                    && (self.shallower_li_quoted_list_close_ahead(block_rule)
                        || (matches!(
                            self.current().token,
                            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                        ) && self.wikidot_li_closed_at_shallower_quote_line())))
                    // BRIEF-QC89: shallow text was hoisted out of an
                    // item body before its QUOTED `[[/li]]` close; live
                    // soft-ends the UL here too, leaving the quoted
                    // list close to the fresh run's paired-close row.
                    || (self.peek_wikidot_quote_boundary_quoted_li_close()
                        && self.shallower_text_list_close_ahead(block_rule))
                    // BRIEF-BL57c: an LI just closed at the required depth
                    // after its body tolerated a blank line; live splits
                    // the quote run at the boundary right after the close.
                    || (self.wikidot_quote_boundary_blank_in_li_body()
                        && matches!(
                            self.current().token,
                            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                        )))
            {
                self.set_wikidot_quote_boundary_li_auto_close();
                if self.shallower_text_list_close_depth_ahead(block_rule) == Some(0) {
                    self.set_wikidot_pending_unquoted_evaporation_close(Some(
                        UnquotedCloseAftermath::Closed {
                            list: block_rule
                                .unquoted_list_kind()
                                .unwrap_or(UnquotedListKind::Ul),
                        },
                    ));
                } else if self.wikidot_quote_boundary_blank_in_li_body()
                    && matches!(
                        self.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    )
                    && self.wikidot_quote_boundary_blank_in_li_body_quoted_close()
                    || self.peek_wikidot_quote_boundary_quoted_li_close()
                        && self.shallower_text_list_close_ahead(block_rule)
                        && self
                            .shallower_text_list_close_depth_ahead(block_rule)
                            .is_some_and(|depth| depth != 0)
                {
                    self.set_wikidot_pending_paired_list_close_quoted_follower();
                } else {
                    self.set_wikidot_pending_paired_list_close();
                }
                return Ok(());
            }
            // BRIEF-QC89: after a quoted-`[[/li]]` hoist, a depth-0
            // list close is left for the gather's aftermath consumer
            // (bare break / degraded shell) rather than consumed as
            // the list's own close.
            if !first
                && !self.discarding_hidden_body()
                && self.settings().layout.legacy()
                && block_rule.is_list_container()
                && self.peek_wikidot_quote_boundary_quoted_li_close()
                && self.unquoted_list_close_ahead(block_rule)
            {
                self.set_wikidot_quote_boundary_li_auto_close();
                self.set_wikidot_pending_unquoted_evaporation_close(Some(
                    UnquotedCloseAftermath::Closed {
                        list: if block_rule.kind == BlockKind::ListOrdered {
                            UnquotedListKind::Ol
                        } else {
                            UnquotedListKind::Ul
                        },
                    },
                ));
                return Ok(());
            }
            if block_rule.is_list_rule() && self.quotes_then_block_end(block_rule) {
                let mut probe = self.clone();
                if probe.take_quoted_closer_marks().is_ok()
                    && probe
                        .verify_end_block(first, block_rule, false, false)
                        .is_some()
                {
                    self.update(&probe);
                    return Ok(());
                }
            }
            if self.prepare_quote_body_line()? == QuoteBodyLineStatus::Boundary {
                // BRIEF-NI91 divert: a headless list at its armed exact
                // depth-0 close (span-matched, so a stale arm can never
                // dissolve the wrong list) dissolves on live: the empty
                // list leaves no shell, and the close is handled silently
                // (the hoisted run already provides the break, or the
                // close merges/vanishes) or by the top-level gather
                // aftermath (bare break / shell). No `first` gate: the
                // scan verified every line up to the recorded close, so
                // only blanks (legitimately consumed) can intervene.
                if !self.discarding_hidden_body()
                    && self.settings().layout.legacy()
                    && let Some(aftermath) =
                        self.wikidot_pending_unquoted_evaporation_close()
                    && aftermath.is_headless()
                    && block_rule.unquoted_list_kind() == Some(aftermath.list())
                    && let Some((follower, close_span)) =
                        self.headless_depth0_close_follower(block_rule)
                {
                    if Some(close_span) != aftermath.close_span() {
                        self.take_wikidot_pending_unquoted_evaporation_close();
                    } else if let Some(follower) = follower {
                        let consume = match (aftermath, follower) {
                            (
                                UnquotedCloseAftermath::HeadlessHoisted {
                                    list: UnquotedListKind::Ul,
                                    ..
                                },
                                _,
                            ) => true,
                            (
                                UnquotedCloseAftermath::HeadlessHoisted {
                                    list: UnquotedListKind::Ol,
                                    ..
                                },
                                HeadlessCloseFollower::Text,
                            ) => self.wikidot_merge_follow(),
                            (
                                UnquotedCloseAftermath::HeadlessHoisted {
                                    list: UnquotedListKind::Ol,
                                    ..
                                },
                                HeadlessCloseFollower::List,
                            ) => true,
                            (
                                UnquotedCloseAftermath::HeadlessHoisted {
                                    list: UnquotedListKind::Ol,
                                    ..
                                },
                                _,
                            ) => false,
                            (_, HeadlessCloseFollower::List) => true,
                            _ => false,
                        };
                        self.set_wikidot_quote_boundary_li_auto_close();
                        self.set_wikidot_evaporated_list(true);
                        if consume {
                            if self.current().token == Token::LineBreak {
                                self.step()?;
                            }
                            debug_assert!(self.current().token == Token::LeftBlockEnd);
                            self.get_end_block()?;
                            self.get_optional_space()?;
                            self.take_wikidot_pending_unquoted_evaporation_close();
                        }
                        return Ok(());
                    } else {
                        self.take_wikidot_pending_unquoted_evaporation_close();
                    }
                }
                if self.quote_boundary_starts_body_end(block_rule) {
                    return self.consume_quote_boundary_body_end(block_rule);
                }
                // BRIEF-UE57b: a UL/OL whose body soft-ended before
                // any `[[li]]` head or same-depth content (the first
                // body line was shallower than the required depth)
                // dissolves in live when a bare list close quoted at
                // the required depth is still ahead: the list vanishes
                // without forming any element and the head line
                // produces no output. The attempted lines stay
                // unconsumed; the fresh quote run renders the paired
                // close as break (BRIEF-QR45/QT52 machinery).
                // BRIEF-UQ91A: evaporation is checked BEFORE the
                // unquoted-close hoist. Without this ordering the hoist
                // absorbs the shallower x bare and the list degrades;
                // with it, the evaporation body (x as paragraph, the
                // quoted head as a literal blockquote paragraph) is
                // byte-right. A depth-0 close also arms the aftermath
                // consumer (top-level gather) instead of the quote-run
                // paired-close path, which can never see a depth-0 row.
                if self.wikidot_quote_boundary_evaporation()
                    && let Some(close_depth) =
                        self.evaporation_list_close_ahead_depth(block_rule)
                {
                    self.set_wikidot_quote_boundary_li_auto_close();
                    self.set_wikidot_pending_paired_list_close();
                    self.set_wikidot_evaporated_list(true);
                    if close_depth == 0 {
                        self.set_wikidot_pending_unquoted_evaporation_close(Some(
                            UnquotedCloseAftermath::Closed {
                                list: block_rule
                                    .unquoted_list_kind()
                                    .unwrap_or(UnquotedListKind::Ul),
                            },
                        ));
                    }
                    return Ok(());
                }
                if self.hoist_unquoted_close_shallow_text(block_rule)? {
                    // BRIEF-UQ57d: shallow text was hoisted bare and any
                    // blanks absorbed; the closer line is next.
                    continue;
                }
                // BRIEF-QT52: a UL/OL in shallower-text mode soft-ends at
                // the first shallower line (text, blank, or block markup)
                // when a bare list close quoted at the required depth is
                // still ahead. The LI outcome between here and that close
                // stays the ordinary LI pairing (no `[[/li]]` by the gate),
                // so the soft-end yields the degraded none-item shape.
                // The attempted lines stay unconsumed: blockquote ends its
                // run and the fresh run renders the paired close as break.
                if self.wikidot_quote_boundary_shallower_text()
                    && self.shallower_text_list_close_ahead(block_rule)
                {
                    self.set_wikidot_quote_boundary_li_auto_close();
                    self.set_wikidot_pending_paired_list_close();
                    // BRIEF-SA89: a depth-0 (unquoted) close after the
                    // quoted head sits outside every quote run; arm the
                    // top-level gather aftermath for it (post-head shallow
                    // rows hoist bare, then the close emits its break/shell),
                    // like the evaporation aftermath (BRIEF-UQ91A).
                    if self.shallower_text_list_close_depth_ahead(block_rule) == Some(0) {
                        self.set_wikidot_pending_unquoted_evaporation_close(Some(
                            UnquotedCloseAftermath::Closed {
                                list: block_rule
                                    .unquoted_list_kind()
                                    .unwrap_or(UnquotedListKind::Ul),
                            },
                        ));
                    }
                    return Ok(());
                }
                if self.quote_body_literal_residuals() == Some(true)
                    && self.current().token == Token::LineBreak
                    && block_rule.is_list_rule()
                {
                    self.step()?;
                    continue;
                }
                if self.wikidot_tab_quote_ejection() && !self.discarding_hidden_body() {
                    if block_rule.kind == BlockKind::TabView
                        && self.wikidot_tabview_ejected()
                        && self.tab_structure_follows_blank()
                    {
                        self.step()?;
                        continue;
                    }
                    self.set_wikidot_body_soft_ended(true);
                    return Ok(());
                }
                return Err(self.make_err(ParseErrorKind::EndOfInput));
            }

            let result = self.verify_end_block(
                first,
                block_rule,
                restrict_quote_close,
                allow_inline_quote_close,
            );
            if result.is_some() {
                return Ok(());
            }

            if block_rule.is_list_rule()
                && !self.discarding_hidden_body()
                && self.at_enclosing_flat_pair_closer(body_start_byte)
            {
                return Ok(());
            }

            if self.wikidot_li_cross_skip_redundant_here(block_rule.name) {
                first = false;
                continue;
            }

            if self.terminate_at_wikidot_list_close(block_rule, first) {
                return Ok(());
            }

            if block_rule.kind == BlockKind::Bibliography
                && self.wikidot_bibliography_split_at_enclosing_closer()
            {
                return Ok(());
            }

            if self.wikidot_li_cross_foreign_stop_here(block_rule) {
                return Ok(());
            }

            if self.discarding_hidden_body() && self.at_hidden_body_ancestor_boundary() {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            if block_rule.kind == BlockKind::IfTags
                && let Some(designated) = self.wikidot_iftags_body_end()
                && self.current().span_start() > designated
            {
                return Ok(());
            }

            if block_rule.kind != BlockKind::Bibliography
                && !self.discarding_hidden_body()
                && self.wikidot_at_joined_bibliography_closer()
            {
                return Ok(());
            }

            if !block_rule.is_list_rule() && self.wikidot_yield_orphan_close_here() {
                let mut probe = self.clone();
                if probe.get_end_block().is_ok() {
                    self.update(&probe);
                    continue;
                }
            }

            if block_rule.is_list_rule()
                && !self.discarding_hidden_body()
                && self.settings().layout.legacy()
                && self.at_body_end_boundary()
                && self.wikidot_ancestor_boundary_accepts_table_cell_end()
            {
                self.set_wikidot_explicit_list_yield_tail();
                if block_rule.is_list_item() {
                    self.record_wikidot_yield_orphan_closes(1, 0);
                } else {
                    self.record_wikidot_yield_orphan_closes(0, 1);
                }
                return Ok(());
            }

            if matches!(
                block_rule.kind,
                BlockKind::Div
                    | BlockKind::Collapsible
                    | BlockKind::Note
                    | BlockKind::AlignLeft
                    | BlockKind::AlignRight
                    | BlockKind::AlignCenter
                    | BlockKind::AlignJustify
            ) && !self.discarding_hidden_body()
                && self.settings().layout.legacy()
                && self.at_body_end_boundary()
                && self.wikidot_ancestor_boundary_accepts_table_cell_end()
                && self.wikidot_flat_pair_open_at(self.current().span_start())
            {
                return Ok(());
            }

            if !self.discarding_hidden_body() && self.at_ancestor_body_end_boundary() {
                return Err(self.make_err(ParseErrorKind::BlockExpectedEnd));
            }

            let wikidot_input_end = self.current().token == Token::InputEnd
                && self.settings().layout.legacy()
                && !self.discarding_hidden_body();
            if wikidot_input_end {
                return Ok(());
            }

            first = false;
            self.set_wikidot_line_follows_block(false);
            match consume(self) {
                Ok(consumed) => {
                    self.take_wikidot_mixed_paragraph_ownership();
                    process(consumed);
                }
                Err(_error)
                    if self.discarding_hidden_body()
                        && hidden_body_iftags_end_in_comment(
                            self.full_text().inner(),
                            self.wikidot_iftags_body_end(),
                            |designated| self.at_designated_iftags_end(designated),
                        ) => {}
                Err(_error)
                    if self.discarding_hidden_body()
                        && self.at_hidden_body_boundary() => {}
                Err(error) => return Err(error),
            }
        }
    }

    pub(crate) fn at_designated_iftags_end(&self, designated: usize) -> bool {
        let mut probe = self.clone();
        if probe.current().token == Token::LineBreak && probe.step().is_err() {
            return false;
        }
        probe.current().token == Token::LeftBlockEnd
            && probe.current().span_start() == designated
    }

    pub(crate) fn wikidot_iftags_pairing_end(&self) -> (Option<usize>, bool) {
        let start = self.current().span_start();
        if let Some(outcome) = self.wikidot_iftags_pairing_end_memo(start) {
            return outcome;
        }
        let source = self.full_text().inner();
        let mut window = IftagsPairingWindow::new(self);
        let mut depth = 0_usize;
        let mut last_end_head = None;
        let mut nested = false;
        let mut nested_at_last_end_head = false;
        let mut open_head_end = None;
        let mut index = 0_usize;
        let mut trace: Vec<IftagsPairingStep> = Vec::new();
        let mut heads_seen = 0_usize;
        let mut bailed = false;
        let mut terminated = false;

        let result = loop {
            if !window.ensure(index) {
                break match last_end_head {
                    Some(end_head) => (Some(end_head), nested_at_last_end_head),
                    None => (None, false),
                };
            }
            #[cfg(test)]
            count_iftags_pairing_scan_step();
            let token = window.token(index);
            if open_head_end.is_some_and(|head_end| index >= head_end) {
                open_head_end = None;
            }

            if lazy_iftags_end_head_end(&mut window, index).is_some() {
                trace.push(IftagsPairingStep {
                    start: token.span_start(),
                    kind: IftagsPairingStepKind::End,
                    depth_before: depth,
                    heads_before: heads_seen,
                });
                if depth == 0 {
                    terminated = true;
                    break (Some(token.span_start()), nested);
                }
                depth -= 1;
                last_end_head = Some(token.span_start());
                nested_at_last_end_head = nested;
            } else if let Some(head_end) =
                lazy_named_block_head_end(&mut window, index, "iftags")
            {
                trace.push(IftagsPairingStep {
                    start: token.span_start(),
                    kind: IftagsPairingStepKind::Head,
                    depth_before: depth,
                    heads_before: heads_seen,
                });
                depth += 1;
                nested = true;
                heads_seen += 1;
                open_head_end = Some(head_end);
            } else {
                trace.push(IftagsPairingStep {
                    start: token.span_start(),
                    kind: IftagsPairingStepKind::Other,
                    depth_before: depth,
                    heads_before: heads_seen,
                });
            }

            let step_to =
                lazy_protected_span_end(source, &mut window, index).unwrap_or(index + 1);
            if open_head_end.is_some_and(|head_end| step_to > head_end) {
                bailed = true;
                break self.wikidot_iftags_pairing_end_reference();
            }
            index = step_to;
        };

        if bailed {
            // The reference fallback answers for this start only; the
            // abandoned walk proves nothing about later positions.
            self.record_wikidot_iftags_pairing_ends([(start, result)]);
            return result;
        }

        // Fill the pairing memo from the trace, walking it backwards. A
        // scan starting at a recorded step pairs with the nearest recorded
        // end head whose own depth_before equals the step's, since that is
        // where its depth first returns to zero; if there is none and the
        // walk ran out of input, it pairs with the last end head on the
        // trace (or not at all), exactly like the walk itself.
        let exhausted = !terminated;
        let mut nearest_end_at_depth: FastMemoMap<usize, (usize, usize)> =
            FastMemoMap::default();
        let mut last_end: Option<(usize, usize)> = None;
        let mut entries: Vec<(usize, (Option<usize>, bool))> =
            Vec::with_capacity(trace.len() + 1);
        for step in trace.iter().rev() {
            let outcome = match step.kind {
                IftagsPairingStepKind::End => Some((Some(step.start), false)),
                _ => nearest_end_at_depth
                    .get(&step.depth_before)
                    .map(|&(end, end_heads)| (Some(end), end_heads > step.heads_before))
                    .or_else(|| {
                        exhausted.then_some(match last_end {
                            Some((end, end_heads)) => {
                                (Some(end), end_heads > step.heads_before)
                            }
                            None => (None, false),
                        })
                    }),
            };
            entries.extend(outcome.map(|outcome| (step.start, outcome)));
            if step.kind == IftagsPairingStepKind::End {
                nearest_end_at_depth
                    .insert(step.depth_before, (step.start, step.heads_before));
                // The fallback for a step is the trace's last end head,
                // which is the first end met on this backward walk; it
                // must not move as the walk continues.
                if last_end.is_none() {
                    last_end = Some((step.start, step.heads_before));
                }
            }
        }
        entries.push((start, result));
        self.record_wikidot_iftags_pairing_ends(entries);
        result
    }

    fn wikidot_iftags_pairing_end_reference(&self) -> (Option<usize>, bool) {
        const WINDOW: usize = IFTAGS_PAIRING_WINDOW;

        let mut tokens: Vec<&ExtractedToken> = Vec::new();
        let mut scan = self.clone();
        loop {
            let token = scan.current();
            let at_end = token.token == Token::InputEnd;
            tokens.push(token);
            if at_end || tokens.len() >= WINDOW {
                break;
            }
            if scan.step().is_err() {
                break;
            }
        }

        let source = self.full_text().inner();
        let n = tokens.len();
        let mut ends: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
        let mut seen: Vec<usize> = vec![0; n + 1];
        for i in (0..n).rev() {
            let stamp = i + 1;
            let mut out: Vec<usize> = Vec::new();
            let mut push = |out: &mut Vec<usize>, end: usize| {
                if seen[end] != stamp {
                    seen[end] = stamp;
                    out.push(end);
                }
            };
            if iftags_end_head_end(source, &tokens, i).is_some() {
                push(&mut out, i);
            }
            if let Some(head_end) = iftags_block_head_end(source, &tokens, i) {
                for inner in ends[head_end].clone() {
                    let after = iftags_end_head_end(source, &tokens, inner)
                        .expect("ends entries are iftags end heads");
                    for end in ends[after].clone() {
                        push(&mut out, end);
                    }
                }
            }
            let step_to = protected_span_end(source, &tokens, i).unwrap_or(i + 1);
            for end in ends[step_to].clone() {
                push(&mut out, end);
            }
            ends[i] = out;
        }

        let Some(&closer) = ends[0].first() else {
            return (None, false);
        };
        let mut nested = false;
        let mut i = 0;
        while i < closer {
            if iftags_block_head_end(source, &tokens, i).is_some() {
                nested = true;
                break;
            }
            i = protected_span_end(source, &tokens, i).unwrap_or(i + 1);
        }
        (Some(tokens[closer].span_start()), nested)
    }

    pub(crate) fn skip_raw_segment(&mut self) -> bool {
        if self.current().token != Token::Raw {
            return false;
        }
        let mut probe = self.clone();
        if probe.step().is_err() {
            return false;
        }
        loop {
            match probe.current().token {
                Token::Raw => {
                    if probe.step().is_err() {
                        return false;
                    }
                    self.update(&probe);
                    return true;
                }
                Token::LineBreak => {
                    if probe
                        .look_ahead(0)
                        .is_some_and(|next| next.token == Token::Raw)
                    {
                        if probe.step().is_err() {
                            unreachable!();
                        }
                        continue;
                    }
                    return false;
                }
                Token::ParagraphBreak | Token::InputEnd => return false,
                _ => {
                    if probe.step().is_err() {
                        return false;
                    }
                }
            }
        }
    }

    pub(crate) fn skip_line_raw_segment(&mut self) -> bool {
        if self.current().token != Token::Raw {
            return false;
        }
        let mut probe = self.clone();
        if probe.step().is_err() {
            return false;
        }
        loop {
            match probe.current().token {
                Token::Raw => {
                    if probe.step().is_err() {
                        return false;
                    }
                    self.update(&probe);
                    return true;
                }
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                    return false;
                }
                _ => {
                    if probe.step().is_err() {
                        return false;
                    }
                }
            }
        }
    }

    fn skip_wikidot_bibliography_opaque_segment(&mut self) -> bool {
        let start = self.current().span_start();
        let end = match self.current().token {
            Token::Raw => {
                let mut raw = self.clone();
                if raw.skip_raw_segment()
                    && !self.full_text().inner()[start..raw.current().span_start()]
                        .contains('\n')
                {
                    self.update(&raw);
                    return true;
                }
                return false;
            }
            Token::LeftComment => {
                let mut comment = self.clone();
                if crate::parsing::collect::consume_valid_comment(&mut comment).is_ok() {
                    self.update(&comment);
                    return true;
                }
                return false;
            }
            Token::LeftBlock => {
                let source = self.full_text().inner();
                let rest = &source[start..];
                let name = rest
                    .strip_prefix("[[")
                    .unwrap_or(rest)
                    .split(|c: char| c.is_whitespace() || c == ']')
                    .next()
                    .unwrap_or("");
                if name.eq_ignore_ascii_case("code") {
                    self.wikidot_code_candidate(start)
                        .map(|candidate| candidate.owner_end)
                } else if name.eq_ignore_ascii_case("math") {
                    rest.match_indices("[[/")
                        .map(|(index, _)| index)
                        .find(|&index| {
                            rest[index..].get(..9).is_some_and(|slice| {
                                slice.eq_ignore_ascii_case("[[/math]]")
                            })
                        })
                        .map(|close| start + close + 9)
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some(end) = end else {
            return false;
        };
        while self.current().span_start() < end
            && self.current().token != Token::InputEnd
            && self.step().is_ok()
        {}
        true
    }

    pub fn has_body_end_block(&self, block_rule: &BlockRule) -> bool {
        {
            let start = self.current().span_start();
            let mut cache = self.shared.store.memos.borrow_mut();
            let found = cache.wikidot_first_block_close_after(start);
            if found.is_none() {
                drop(cache);
                self.cache_block_end_scan_outcomes(
                    block_rule.name,
                    &[(start, true), (start, false)],
                    false,
                );
                return false;
            }
        }

        let bucket_idx = self.body_end_outcome_bucket_index(block_rule.name);
        let mut parser = self.clone();
        let mut first = true;
        let mut traversed_token_states = Vec::new();

        loop {
            let token_start = parser.current().span_start();
            let cached = bucket_idx.and_then(|bucket| {
                self.block_end_scan_outcome_in_bucket(
                    bucket,
                    token_start,
                    first,
                    parser.current().token != Token::LineBreak,
                )
            });
            // Item 88: a cached `false` may predate cross-type close
            // acceptance (the scan kept looking for same-name close only);
            // rescan when the flag is on.
            let cached = if self.wikidot_li_cross_list_close() && cached == Some(false) {
                None
            } else {
                cached
            };
            if let Some(outcome) = cached {
                let states = &traversed_token_states;
                self.cache_block_end_scan_outcomes(block_rule.name, states, outcome);
                return outcome;
            }
            traversed_token_states.push((token_start, first));
            #[cfg(test)]
            self.increment_block_end_scan_token_visits();

            if block_rule.kind != BlockKind::IfTags
                && parser.skip_discarded_iftags_segment(false)
            {
                first = false;
                continue;
            }

            if block_rule.kind == BlockKind::Bibliography
                && parser.settings().layout.legacy()
            {
                if parser.skip_wikidot_bibliography_opaque_segment() {
                    first = false;
                    continue;
                }
            } else if parser.skip_raw_segment() {
                first = false;
                continue;
            }

            if parser
                .verify_end_block(first, block_rule, false, false)
                .is_some()
            {
                self.cache_block_end_scan_outcomes(
                    block_rule.name,
                    &traversed_token_states,
                    true,
                );
                return true;
            }

            if parser.current().token == Token::InputEnd {
                self.cache_block_end_scan_outcomes(
                    block_rule.name,
                    &traversed_token_states,
                    false,
                );
                return false;
            }

            if parser.at_hard_body_end_boundary() {
                self.cache_block_end_scan_outcomes(
                    block_rule.name,
                    &traversed_token_states,
                    false,
                );
                return false;
            }

            parser.step().expect("missing input end");
            first = false;
        }
    }

    pub(crate) fn wikidot_div_has_compatible_close(&self, owner_start: usize) -> bool {
        self.wikidot_alias_has_compatible_close(
            &super::blocks::BLOCK_DIV,
            "block-div-alias-pair",
            owner_start,
        )
    }

    pub(crate) fn wikidot_span_has_compatible_close(&self, owner_start: usize) -> bool {
        self.wikidot_alias_has_compatible_close(
            &super::blocks::BLOCK_SPAN,
            "block-span-alias-pair",
            owner_start,
        )
    }

    fn wikidot_alias_has_compatible_close(
        &self,
        block_rule: &BlockRule,
        cache_name: &'static str,
        owner_start: usize,
    ) -> bool {
        debug_assert!(self.settings().layout.legacy());
        let root_key = (cache_name, owner_start, false);
        if let Some(outcome) = self.block_end_scan_outcome(root_key) {
            return outcome;
        }

        let mut scan = self.clone();
        let mut owners = vec![(owner_start, true)];

        loop {
            if block_rule.kind == BlockKind::Div {
                if scan.skip_line_raw_segment() {
                    continue;
                }
            } else if scan.skip_raw_segment() {
                continue;
            }

            if scan.current().token == Token::LeftComment {
                if scan.comment_literal_region_contains(scan.current().span_start()) {
                    // A comment inside a literal region (for example a
                    // ListPages body) ends at its own closer; the opaque
                    // closer rule in consume_valid_comment would swallow
                    // everything up to the next comment outside the region.
                    let mut comment = scan.clone();
                    let mut closed = false;
                    while comment.step().is_ok()
                        && comment.current().token != Token::InputEnd
                    {
                        if let Some(token_count) =
                            super::super::comment::comment_closer_token_count(&comment)
                        {
                            closed = comment.step_n(token_count).is_ok();
                            break;
                        }
                    }
                    if closed {
                        scan.update(&comment);
                        continue;
                    }
                } else {
                    let mut comment = scan.clone();
                    if crate::parsing::collect::consume_valid_comment(&mut comment)
                        .is_ok()
                    {
                        scan.update(&comment);
                        continue;
                    }
                }
            }

            if matches!(scan.current().token, Token::LeftBlock | Token::LeftBlockEnd)
                && scan.module_body_literal_region_contains(scan.current().span_start())
            {
                scan.step().expect("missing input end");
                continue;
            }

            if scan.current().token == Token::LeftBlockEnd
                && !scan.comment_literal_region_contains(scan.current().span_start())
            {
                let close_start = scan.current().span_start();
                let mut close = scan.clone();
                if let Ok(name) = close.get_end_block() {
                    let close_end = close.current().span_start();
                    if !matches!(name, Cow::Owned(_))
                        && !wikidot_alias_close_is_exact(
                            &scan.full_text().inner()[close_start..close_end],
                            &name,
                        )
                    {
                        scan.update(&close);
                        continue;
                    }
                    let scored_close = name.ends_with('_');
                    let base_name = name.strip_suffix('_').unwrap_or(&name);
                    if block_rule_accepts_end_name(block_rule, base_name, true) {
                        if scored_close {
                            if owners.last().is_some_and(|(_, scored)| *scored) {
                                let (resolved_start, _) = owners
                                    .pop()
                                    .expect("scored closer requires an open owner");
                                self.cache_block_end_scan_outcomes(
                                    cache_name,
                                    &[(resolved_start, false)],
                                    false,
                                );
                                if owners.is_empty() {
                                    return false;
                                }
                            }
                        } else {
                            let (resolved_start, scored) = owners
                                .pop()
                                .expect("owners non-empty during block end scan");
                            if block_rule.kind == BlockKind::Span {
                                self.cache_wikidot_span_alias_close_score(
                                    close_start,
                                    scored,
                                );
                            }
                            if scored {
                                self.cache_block_end_scan_outcomes(
                                    cache_name,
                                    &[(resolved_start, false)],
                                    true,
                                );
                            }
                            if owners.is_empty() {
                                return true;
                            }
                        }
                        scan.update(&close);
                        continue;
                    }
                }
            }

            if scan.current().token == Token::LeftBlock
                && !scan.comment_literal_region_contains(scan.current().span_start())
            {
                let opener_start = scan.current().span_start();
                let mut opener = scan.clone();
                let scored_span_residual_opener = block_rule.kind == BlockKind::Span
                    && scan
                        .full_text()
                        .inner()
                        .get(opener_start..)
                        .and_then(|source| source.get(.."[[span_]]]".len()))
                        .is_some_and(|source| source.eq_ignore_ascii_case("[[span_]]]"));
                let parsed_name = if scored_span_residual_opener {
                    opener.get_wikidot_block_name_with_residual_opener().map(
                        |(name, in_head)| BlockHeadName {
                            name: Cow::Borrowed(name),
                            in_head,
                            had_segment: false,
                        },
                    )
                } else {
                    opener.get_block_name(false)
                };
                if let Ok(BlockHeadName {
                    name,
                    in_head,
                    had_segment: segment,
                }) = parsed_name
                {
                    let scored = name.ends_with('_');
                    let base_name = name.strip_suffix('_').unwrap_or(&name);
                    let scored_span_empty_spaced_head =
                        block_rule.kind == BlockKind::Span && scored && in_head && {
                            let mut head = opener.clone();
                            head.get_optional_space().is_ok()
                                && head.current().token == Token::RightBlock
                        };
                    if block_rule
                        .accepts_names
                        .iter()
                        .any(|accepted| base_name.eq_ignore_ascii_case(accepted))
                        && opener.head_word_view_is_actionable(
                            matches!(name, Cow::Borrowed(_)),
                            segment,
                            base_name,
                        )
                        && !scored_span_empty_spaced_head
                        && (scored_span_residual_opener
                            || opener.get_optional_space().is_ok()
                                && opener
                                    .get_head_map_with_body_start_wikidot(
                                        block_rule, in_head,
                                    )
                                    .is_ok_and(|(arguments, _)| {
                                        !arguments.has_empty_key()
                                    }))
                    {
                        owners.push((opener_start, scored));
                        scan.update(&opener);
                        continue;
                    }
                }
            }

            if scan.current().token == Token::InputEnd {
                for (unclosed_start, scored) in owners {
                    if scored {
                        self.cache_block_end_scan_outcomes(
                            cache_name,
                            &[(unclosed_start, false)],
                            false,
                        );
                    }
                }
                return false;
            }

            scan.step().expect("missing input end");
        }
    }

    pub(crate) fn has_two_body_end_blocks(&self, block_rule: &BlockRule) -> bool {
        let mut parser = self.clone();
        let mut first = true;
        let mut matches = 0_u8;
        let mut traversed_token_states = Vec::new();

        loop {
            let token_start = parser.current().span_start();
            let cached = self.two_block_end_scan_outcome_for_step(
                block_rule.name,
                token_start,
                first,
            );
            if let Some(suffix_matches) = cached {
                let total_matches = (matches + suffix_matches).min(2);
                self.cache_two_block_end_scan_outcomes(
                    block_rule.name,
                    &traversed_token_states,
                    total_matches,
                );
                return total_matches == 2;
            }
            traversed_token_states.push((token_start, first, matches));
            #[cfg(test)]
            self.increment_block_end_scan_token_visits();

            if parser
                .verify_end_block(first, block_rule, false, false)
                .is_some()
            {
                matches += 1;
                if matches == 2 {
                    self.cache_two_block_end_scan_outcomes(
                        block_rule.name,
                        &traversed_token_states,
                        matches,
                    );
                    return true;
                }
            } else if parser.current().token == Token::InputEnd {
                self.cache_two_block_end_scan_outcomes(
                    block_rule.name,
                    &traversed_token_states,
                    matches,
                );
                return false;
            } else {
                parser.step().expect("missing input end");
            }
            first = false;
        }
    }

    pub(crate) fn consume_body_end_block(
        &mut self,
        first: bool,
        block_rule: &BlockRule,
    ) -> bool {
        self.verify_end_block(first, block_rule, false, false)
            .is_some()
    }

    pub fn has_body_end_block_on_line(&self, block_rule: &BlockRule) -> bool {
        {
            let source = self.full_text().inner();
            let start = self.current().span_start();
            let mut cache = self.shared.store.memos.borrow_mut();
            let Some(close) = cache.wikidot_first_block_close_after(start) else {
                return false;
            };
            let line_break =
                find_line_break_marker(source, &mut cache.wikidot_line_break_scan, start);
            if line_break.is_some_and(|line_break| line_break < close) {
                return false;
            }
        }

        let mut parser = self.clone();

        loop {
            if block_rule.kind != BlockKind::IfTags
                && parser.skip_discarded_iftags_segment(true)
            {
                continue;
            }
            if parser.skip_raw_segment() {
                continue;
            }
            match parser.current().token {
                Token::InputEnd | Token::LineBreak | Token::ParagraphBreak => {
                    return false;
                }
                Token::LeftBlockEnd => {
                    let mut end = parser.clone();
                    if let Ok(name) = end.get_end_block() {
                        let name = name.strip_suffix('_').unwrap_or(&name);
                        if block_rule_accepts_end_name(
                            block_rule,
                            name,
                            self.settings().layout.legacy(),
                        ) {
                            return true;
                        }
                    }
                    if parser.at_hard_body_end_boundary() {
                        return false;
                    }
                }
                _ => {}
            }
            parser.step().expect("missing input end");
        }
    }

    pub(crate) fn has_native_blockquote_body_end(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> bool {
        self.has_native_blockquote_body_end_with_mode(block_rule, required_depth, false)
    }

    fn quotes_then_block_end(&self, block_rule: &BlockRule) -> bool {
        if self.quote_body_literal_residuals() != Some(true)
            || self.current().token != Token::Quote
        {
            return false;
        }
        let required = self.native_blockquote_depth().unwrap_or(0);
        let mut probe = self.clone();
        let mut depth = 0usize;
        while probe.current().token == Token::Quote {
            depth += probe.current_slice().len();
            if probe.step().is_err() || probe.get_optional_space().is_err() {
                return false;
            }
        }
        if depth <= required {
            return false;
        }
        let matching_close = probe.get_end_block().is_ok_and(|name| {
            block_rule_accepts_end_name(
                block_rule,
                name.strip_suffix('_').unwrap_or(&name),
                self.settings().layout.legacy(),
            )
        });
        let _ = probe.get_optional_space();
        matching_close && token_is_body_boundary(probe.current().token)
    }

    fn take_quoted_closer_marks(&mut self) -> Result<Vec<Cow<'t, str>>, ParseError> {
        let elements = self.take_literal_quote_prefix()?;
        if self.current().token == Token::Whitespace {
            let mut probe = self.clone();
            if probe.step().is_ok() && probe.current().token == Token::LeftBlockEnd {
                self.step()?;
            }
        }
        Ok(elements)
    }

    fn take_literal_quote_prefix(&mut self) -> Result<Vec<Cow<'t, str>>, ParseError> {
        let mut elements = Vec::new();
        while matches!(self.current().token, Token::Quote | Token::Whitespace) {
            if self.current().token == Token::Whitespace {
                let mut probe = self.clone();
                if probe.step().is_err() || probe.current().token != Token::Quote {
                    break;
                }
            }
            elements.push(Cow::Borrowed(self.current_slice()));
            self.step()?;
        }
        Ok(elements)
    }

    /// BRIEF-NB69: how a no-blank quoted `[[/li]]` pairing consumed its
    /// quote prefix (decides the list-close surplus spacing below).
    /// `None` also covers the with-blank and non-item paths, where the
    /// NB69 accounting never runs.
    fn noblank_deeper_close_prefix(prefix: &[Cow<'t, str>]) -> Option<Vec<Element<'t>>> {
        let mut quotes = 0usize;
        for text in prefix {
            if text.bytes().all(|byte| byte == b'>') {
                quotes += text.matches('>').count();
            } else if text.as_ref() != " " {
                return None;
            }
        }
        if quotes < 2 {
            return None;
        }
        Some(super::super::remnant_text_elements(quotes - 1))
    }

    /// BRIEF-NB69: when the list's own `[[/ul]]`/`[[/ol]]` close sits on
    /// the immediate next line at depth 2+, it was consumed as the
    /// list's own close (its prefix dropped), but live keeps its
    /// `>`-minus-1 surplus in this same item. `spaced` is true when the
    /// item side already kept visible `>`s (space-join); otherwise the
    /// surplus glues bare (the same-depth prefix renders nothing).
    fn extend_noblank_ulc_surplus(&self, segment: &mut Vec<Element<'t>>, spaced: bool) {
        let required = self.native_blockquote_depth().unwrap_or(0);
        let mut probe = self.clone();
        if probe.get_optional_space().is_err() {
            return;
        }
        if probe.current().token != Token::LineBreak {
            return;
        }
        if probe.step().is_err() {
            return;
        }
        let mut depth = 0usize;
        while probe.current().token == Token::Quote {
            depth += probe.current_slice().len();
            if probe.step().is_err() || probe.get_optional_space().is_err() {
                return;
            }
        }
        // BRIEF-NB69 Round 2: the surplus counts only when the close is
        // strictly deeper than this run. A close AT the run depth (e.g.
        // the rbqrow nested-quote `>> [[/ul]]` at required depth 2)
        // contributes nothing — its prefix is the run's own marker.
        if depth < 2 || depth <= required {
            return;
        }
        let is_list_close = probe.get_end_block().is_ok_and(|name| {
            name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
        });
        if !is_list_close {
            return;
        }
        let _ = probe.get_optional_space();
        if !token_is_body_boundary(probe.current().token) {
            return;
        }
        if spaced {
            segment.push(Element::Text(Cow::Borrowed(" ")));
        }
        segment.extend(super::super::remnant_text_elements(depth - 1));
    }

    pub(crate) fn has_surplus_quote_list_close(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> bool {
        let mut parser = self.clone();
        loop {
            let Some((_, _, after_prefix)) =
                parser.scan_absolute_quote_prefix(required_depth)
            else {
                return false;
            };
            parser.update(&after_prefix);
            let mut end = parser.clone();
            let matching_close = end.get_end_block().is_ok_and(|name| {
                block_rule_accepts_end_name(
                    block_rule,
                    name.strip_suffix('_').unwrap_or(&name),
                    self.settings().layout.legacy(),
                )
            });
            if matching_close {
                let _ = end.get_optional_space();
                if token_is_body_boundary(end.current().token) {
                    return true;
                }
            }
            while !token_is_body_boundary(parser.current().token) {
                if parser.step().is_err() {
                    return false;
                }
            }
            if parser.current().token != Token::LineBreak {
                return false;
            }
            if parser.step().is_err() {
                return false;
            }
        }
    }

    pub(crate) fn has_shallower_quote_list_close(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> bool {
        let mut parser = self.clone();
        loop {
            let mut depth = 0usize;
            let mut probe = parser.clone();
            while probe.current().token == Token::Quote {
                depth += probe.current_slice().len();
                if probe.step().is_err() || probe.get_optional_space().is_err() {
                    return false;
                }
            }
            if depth < required_depth {
                let mut end = probe.clone();
                let matching_close = end.get_end_block().is_ok_and(|name| {
                    block_rule_accepts_end_name(
                        block_rule,
                        name.strip_suffix('_').unwrap_or(&name),
                        self.settings().layout.legacy(),
                    )
                });
                if matching_close {
                    let _ = end.get_optional_space();
                    if token_is_body_boundary(end.current().token) {
                        return true;
                    }
                }
            }
            while !token_is_body_boundary(parser.current().token) {
                if parser.step().is_err() {
                    return false;
                }
            }
            // BRIEF-QC89: a blank physical line between the shallow row
            // and the unquoted list close keeps the shape (the open
            // blank-row segment family — the blank is absorbed by the
            // hoist scan, not a body-end).
            if parser.current().token != Token::LineBreak
                && parser.current().token != Token::ParagraphBreak
            {
                return false;
            }
            if parser.step().is_err() {
                return false;
            }
        }
    }

    /// Whether the UL/OL body contains a shallower bare `[[ /li]]` close line
    /// (BRIEF-QR45 part (a)) — the UL auto-closes there and the following
    /// quoted run is parsed fresh. Specific to the shallower `[[/li]]` CLOSE
    /// line only: a shallower text line (v2txt) must keep not pairing.
    pub(crate) fn has_shallower_quote_li_close(&self, required_depth: usize) -> bool {
        let mut parser = self.clone();
        loop {
            let mut depth = 0usize;
            let mut probe = parser.clone();
            while probe.current().token == Token::Quote {
                depth += probe.current_slice().len();
                if probe.step().is_err() || probe.get_optional_space().is_err() {
                    return false;
                }
            }
            if depth < required_depth {
                let mut end = probe.clone();
                let is_li_close = end.get_end_block().is_ok_and(|name| {
                    name.strip_suffix('_')
                        .unwrap_or(&name)
                        .eq_ignore_ascii_case("li")
                });
                if is_li_close {
                    let _ = end.get_optional_space();
                    if token_is_body_boundary(end.current().token) {
                        return true;
                    }
                }
            }
            while !token_is_body_boundary(parser.current().token) {
                if parser.step().is_err() {
                    return false;
                }
            }
            if parser.current().token != Token::LineBreak {
                return false;
            }
            if parser.step().is_err() {
                return false;
            }
        }
    }

    fn bare_line_is_li_close_after_quotes(probe: &Parser<'r, 't>) -> bool {
        let mut end = probe.clone();
        let is_li_close = end.get_end_block().is_ok_and(|name| {
            name.strip_suffix('_')
                .unwrap_or(&name)
                .eq_ignore_ascii_case("li")
        });
        if !is_li_close {
            return false;
        }
        let _ = end.get_optional_space();
        token_is_body_boundary(end.current().token)
    }

    fn bare_line_is_list_close(probe: &Parser<'r, 't>, block_rule: &BlockRule) -> bool {
        let mut end = probe.clone();
        let matching_close = end.get_end_block().is_ok_and(|name| {
            block_rule_accepts_end_name(
                block_rule,
                name.strip_suffix('_').unwrap_or(&name),
                probe.settings().layout.legacy(),
            )
        });
        if !matching_close {
            return false;
        }
        let _ = end.get_optional_space();
        token_is_body_boundary(end.current().token)
    }

    fn line_contains_li_head(probe: &Parser<'r, 't>) -> bool {
        let mut scan = probe.clone();
        while !token_is_body_boundary(scan.current().token) {
            if scan.current().token == Token::LeftBlock {
                let mut head = scan.clone();
                if let Ok(BlockHeadName { name, .. }) = head.get_block_name(false)
                    && name
                        .strip_suffix('_')
                        .unwrap_or(&name)
                        .eq_ignore_ascii_case("li")
                {
                    return true;
                }
            }
            if scan.step().is_err() {
                return false;
            }
        }
        false
    }

    /// Region scan from a line-content position (BRIEF-QT52 guards G3/G4):
    /// whether a bare list close quoted at the required depth comes next,
    /// before any bare `[[/li]]` close line, any shallower list close, or
    /// input end. Shallower lines, blanks, and deeper or non-close lines
    /// are skipped.
    fn shallower_text_region_has_quoted_list_close(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
        start: &Parser<'r, 't>,
        initial_saw_li_head: bool,
    ) -> bool {
        let mut probe = start.clone();
        let mut saw_li_head = initial_saw_li_head;
        loop {
            if probe.current().token == Token::InputEnd {
                return false;
            }
            if matches!(
                probe.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                if probe.step().is_err() {
                    return false;
                }
                continue;
            }
            let mut depth = 0usize;
            let mut content = probe.clone();
            while content.current().token == Token::Quote {
                depth += content.current_slice().len();
                if content.step().is_err() || content.get_optional_space().is_err() {
                    return false;
                }
            }
            if Self::bare_line_is_li_close_after_quotes(&content) {
                // BRIEF-QC89: a bare `[[/li]]` close at depth 0 or at the
                // required depth before the quoted list close does not
                // disqualify the region (the quoted-[[/li]] pairing family:
                // live pairs the item cleanly and hoists the shallow text
                // as a paragraph). A deeper bare `[[/li]]` still aborts.
                if depth != 0 && depth != required_depth {
                    return false;
                }
                while !token_is_body_boundary(probe.current().token) {
                    if probe.step().is_err() {
                        unreachable!();
                    }
                }
                continue;
            }
            if Self::bare_line_is_list_close(&content, block_rule) {
                return depth == required_depth || (depth == 0 && saw_li_head);
            }
            if depth >= required_depth && Self::line_contains_li_head(&content) {
                saw_li_head = true;
            }
            while !token_is_body_boundary(probe.current().token) {
                if probe.step().is_err() {
                    return false;
                }
            }
        }
    }

    /// Region scan from a line-content position (BRIEF-UQ91A): like
    /// `shallower_text_region_has_quoted_list_close`, but returns the
    /// quote depth of the first bare list close ahead (before any bare
    /// `[[/li]]` close line or input end), plus whether a quoted
    /// `[[li]]` head at the required depth was seen on an earlier line.
    /// `None` when no such close comes first. Used by the evaporation
    /// gate and soft-end, where a depth-0 close is also eligible —
    /// but only when a quoted `[[li]]` head precedes it (without a
    /// head the shape is the unquoted-close hoist family, not
    /// evaporation: live renders it bare-hoisted, not dissolved).
    fn shallower_text_region_list_close_depth(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
        start: &Parser<'r, 't>,
        initial_saw_li_head: bool,
    ) -> Option<(usize, bool)> {
        let mut probe = start.clone();
        let mut saw_li_head = initial_saw_li_head;
        loop {
            if probe.current().token == Token::InputEnd {
                return None;
            }
            if matches!(
                probe.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                if probe.step().is_err() {
                    return None;
                }
                continue;
            }
            let mut depth = 0usize;
            let mut content = probe.clone();
            while content.current().token == Token::Quote {
                depth += content.current_slice().len();
                if content.step().is_err() || content.get_optional_space().is_err() {
                    return None;
                }
            }
            if Self::bare_line_is_li_close_after_quotes(&content) {
                // BRIEF-QC89: a bare `[[/li]]` close at depth 0 or at the
                // required depth before the quoted list close does not
                // disqualify the region. A deeper bare `[[/li]]` still aborts.
                if depth != 0 && depth != required_depth {
                    return None;
                }
                while !token_is_body_boundary(probe.current().token) {
                    if probe.step().is_err() {
                        unreachable!();
                    }
                }
                continue;
            }
            if Self::bare_line_is_list_close(&content, block_rule) {
                return Some((depth, saw_li_head));
            }
            if depth >= required_depth && Self::line_contains_li_head(&content) {
                saw_li_head = true;
            }
            while !token_is_body_boundary(probe.current().token) {
                if probe.step().is_err() {
                    return None;
                }
            }
        }
    }

    /// BRIEF-NI91: whether the list body from the cursor is headless and
    /// ends at an exact-type depth-0 list close. Every line before that
    /// close must be blank (physical or quote-only) or depth-0 text with
    /// no block markers (mid-depth quoted rows become body content — the
    /// hoist skips them — so they disqualify); any `[[li]]` or `[[/li]]`
    /// line at any depth, any same-depth-or-deeper content line, any
    /// block-marker row, and any first close that is quoted, an li-close,
    /// or cross-type disqualifies (`None`). Returns whether the region
    /// held shallow text (the hoisted variant) or was empty, plus the
    /// close token's byte offset for the divert's span match.
    fn headless_unquoted_close_region(
        &self,
        block_rule: &BlockRule,
    ) -> Option<(bool, usize)> {
        let mut probe = self.clone();
        let mut has_text = false;
        loop {
            if probe.current().token == Token::InputEnd {
                return None;
            }
            if matches!(
                probe.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                if probe.step().is_err() {
                    return None;
                }
                continue;
            }
            let mut depth = 0usize;
            let mut content = probe.clone();
            while content.current().token == Token::Quote {
                depth += content.current_slice().len();
                if content.step().is_err() || content.get_optional_space().is_err() {
                    return None;
                }
            }
            if token_is_body_boundary(content.current().token) {
            } else if Self::bare_line_is_li_close_after_quotes(&content) {
                return None;
            } else if Self::bare_line_is_list_close(&content, block_rule) {
                if depth != 0 {
                    return None;
                }
                return Some((has_text, content.current().span_start()));
            } else if depth > 0 || Self::row_has_block_marker(&content) {
                // No separate `[[li]]` head check: an li head starts with
                // a LeftBlock token, which `row_has_block_marker` already
                // matches, and the marker scan stops at the first marker
                // instead of name-parsing every head on the line.
                return None;
            } else {
                has_text = true;
            }
            while !token_is_body_boundary(probe.current().token) {
                if probe.step().is_err() {
                    return None;
                }
            }
        }
    }

    fn row_has_block_marker(content: &Parser<'r, 't>) -> bool {
        let mut scan = content.clone();
        while !token_is_body_boundary(scan.current().token) {
            if matches!(
                scan.current().token,
                Token::LeftBlock
                    | Token::LeftBlockStar
                    | Token::LeftBlockEnd
                    | Token::BulletItem
                    | Token::NumberedItem
            ) {
                return true;
            }
            if scan.step().is_err() {
                return false;
            }
        }
        false
    }

    /// The follower after a depth-0 list close at the cursor (probe only):
    /// verifies the exact-type close, then classifies the next row. The
    /// outer `None` means no exact close here; the inner `None` means an
    /// unclassified follower (the shell path keeps its rendering). The
    /// `usize` is the close token's byte offset for the divert's span
    /// match.
    fn headless_depth0_close_follower(
        &self,
        block_rule: &BlockRule,
    ) -> Option<(Option<HeadlessCloseFollower>, usize)> {
        let list_kind = block_rule
            .unquoted_list_kind()
            .unwrap_or(UnquotedListKind::Ol);
        let mut probe = self.clone();
        if probe.current().token == Token::LineBreak && probe.step().is_err() {
            return None;
        }
        if probe.current().token == Token::Quote {
            return None;
        }
        let close_span = probe.current().span_start();
        let matching_close = probe.get_end_block().is_ok_and(|name| {
            let name = name.strip_suffix('_').unwrap_or(&name);
            list_kind.matches_tag(name)
        });
        if !matching_close {
            return None;
        }
        let _ = probe.get_optional_space();
        if !token_is_body_boundary(probe.current().token) {
            return None;
        }
        let mut crossed_blank = false;
        loop {
            match probe.current().token {
                Token::LineBreak => {
                    if probe.step().is_err() {
                        return None;
                    }
                }
                Token::ParagraphBreak => {
                    crossed_blank = true;
                    if probe.step().is_err() {
                        return None;
                    }
                }
                _ => break,
            }
        }
        if probe.current().token == Token::InputEnd {
            return Some((Some(HeadlessCloseFollower::Eof), close_span));
        }
        if probe.current().token == Token::Quote {
            return Some((
                if crossed_blank {
                    None
                } else {
                    Some(HeadlessCloseFollower::Quoted)
                },
                close_span,
            ));
        }
        if matches!(
            probe.current().token,
            Token::BulletItem | Token::NumberedItem
        ) {
            return Some((
                if crossed_blank {
                    None
                } else {
                    Some(HeadlessCloseFollower::List)
                },
                close_span,
            ));
        }
        // A directly following plain-text row diverts; after a blank
        // line only text still diverts (live merges the run, or the
        // shell/break stays for EOF). Block rows keep the shell path.
        // (`InputEnd` is already handled above; blank-then-EOF reaches
        // it after the blank-skipping loop.)
        if crossed_blank {
            let mut text_probe = probe.clone();
            let mut has_text = false;
            while !token_is_body_boundary(text_probe.current().token) {
                if matches!(
                    text_probe.current().token,
                    Token::LeftBlock
                        | Token::LeftBlockStar
                        | Token::LeftBlockEnd
                        | Token::BulletItem
                        | Token::NumberedItem
                ) {
                    return Some((None, close_span));
                }
                if !matches!(text_probe.current().token, Token::Whitespace) {
                    has_text = true;
                }
                if text_probe.step().is_err() {
                    return Some((None, close_span));
                }
            }
            return Some((has_text.then_some(HeadlessCloseFollower::Text), close_span));
        }
        let mut text_probe = probe.clone();
        let mut has_text = false;
        while !token_is_body_boundary(text_probe.current().token) {
            if matches!(
                text_probe.current().token,
                Token::LeftBlock
                    | Token::LeftBlockStar
                    | Token::LeftBlockEnd
                    | Token::BulletItem
                    | Token::NumberedItem
            ) {
                return Some((None, close_span));
            }
            if !matches!(text_probe.current().token, Token::Whitespace) {
                has_text = true;
            }
            if text_probe.step().is_err() {
                return Some((None, close_span));
            }
        }
        Some((has_text.then_some(HeadlessCloseFollower::Text), close_span))
    }

    /// Whether the UL/OL body belongs to the shallower-text family
    /// (BRIEF-QT52): some `[[li]]` head line — or, since BRIEF-MB91(91b),
    /// any same-depth line with visible content (quoted text, a bare
    /// `[[/li]]`, block markup; a quoted blank is not content) — is
    /// followed by a shallower line that is not a bare `[[/li]]` close
    /// — text, blank, or block markup — and from that line a bare list
    /// close quoted at the required depth comes before any bare
    /// `[[/li]]` close line (the `[[/li]]` close is the PR #1227
    /// boundary path's own territory). A shallower line before any
    /// same-depth content dissolves the UL in live (the x-first shape,
    /// evaporation territory), so it never qualifies. The content arm
    /// is bounded to the quoted close by the region scan's
    /// `depth == required_depth` requirement, so the unquoted-close twin
    /// (same body, depth-0 close) keeps its hoist-family rendering.
    pub(crate) fn has_shallower_quote_text_line(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> bool {
        if required_depth == 0 {
            return false;
        }
        let mut parser = self.clone();
        let mut saw_li_head = false;
        let mut saw_content = false;
        loop {
            if parser.current().token == Token::InputEnd {
                return false;
            }
            if parser.current().token == Token::ParagraphBreak {
                if !saw_li_head && !saw_content {
                    return false;
                }
                return self.shallower_text_region_has_quoted_list_close(
                    block_rule,
                    required_depth,
                    &parser.clone(),
                    saw_li_head,
                );
            }
            let mut depth = 0usize;
            let mut probe = parser.clone();
            while probe.current().token == Token::Quote {
                depth += probe.current_slice().len();
                if probe.step().is_err() || probe.get_optional_space().is_err() {
                    return false;
                }
            }
            if depth >= required_depth && Self::line_contains_li_head(&probe) {
                saw_li_head = true;
            }
            // BRIEF-MB91(91b): a same-depth line with visible content is
            // consumed into the degraded item before the shallow break,
            // so the soft-end applies to it exactly as it does to a
            // `[[li]]` head. A quoted blank line (only the quote marker
            // before the line break) is not content: the lead-blank and
            // quoted-blank-only shapes keep the evaporation-side
            // rendering (verified against saved pages).
            if depth >= required_depth
                && !matches!(
                    probe.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            {
                saw_content = true;
            }
            if depth < required_depth {
                if !saw_li_head && !saw_content {
                    return false;
                }
                if !Self::bare_line_is_li_close_after_quotes(&probe) {
                    return self.shallower_text_region_has_quoted_list_close(
                        block_rule,
                        required_depth,
                        &probe,
                        saw_li_head,
                    );
                }
            }
            while !token_is_body_boundary(parser.current().token) {
                if parser.step().is_err() {
                    return false;
                }
            }
            if parser.current().token == Token::LineBreak {
                if parser.step().is_err() {
                    return false;
                }
            } else if parser.current().token != Token::ParagraphBreak {
                return false;
            }
        }
    }

    /// Whether a quote row deeper than the list's own level that carries no
    /// content precedes the degraded head (BRIEF-CB91, item 91(c) residual):
    /// a blank deeper row (`>>> ` with trailing whitespace) leaves no element
    /// in the tree, so the first-element predicate cannot see it, but live
    /// still renders the degraded none-item with `display: inline`.
    ///
    /// First-event-wins over the rows strictly between the list-head row and
    /// the degraded head (saved-page probes `muse-probe-cb91-*`): TRUE iff a
    /// deeper blank-spaced row precedes the first content row. A same-depth
    /// content row (text, `[[li]]` head, list close) terminates with the
    /// sighted value; a deeper content or close row (the element predicate or
    /// the surplus-close family owns those), a shallower row, a blank
    /// physical line, or input end terminate FALSE. Same-depth blank rows and
    /// nospace deeper rows are invisible and skipped, as on live. Only a
    /// `LineBreak`-terminated blank counts (every probed trigger shape uses
    /// one); `ParagraphBreak` after the space, comments, and other odd
    /// content are conservative FALSE.
    /// Peeks only; call with the parser sitting past the list head (the same
    /// position the shallower-text gate scans from).
    pub(crate) fn has_deeper_blank_row_before_content(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> bool {
        if !self.settings().layout.legacy() || !block_rule.is_list_container() {
            return false;
        }
        let mut parser = self.clone();
        if matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && parser.step().is_err()
        {
            return false;
        }
        let mut sighted = false;
        loop {
            if parser.current().token == Token::InputEnd {
                return false;
            }
            // A blank physical line is shallower than any quoted level and
            // ends the walk conservatively (unprobed live family).
            if parser.current().token == Token::ParagraphBreak {
                return false;
            }
            let mut depth = 0usize;
            let mut probe = parser.clone();
            if probe.current().token == Token::Quote {
                depth = probe.current_slice().len();
                if probe.step().is_err() {
                    return false;
                }
            }
            let spaced_after_marker = probe.current().token == Token::Whitespace;
            if spaced_after_marker && probe.get_optional_space().is_err() {
                return false;
            }
            if probe.current().token == Token::LineBreak {
                if depth < required_depth {
                    return false;
                }
                if depth > required_depth && spaced_after_marker {
                    sighted = true;
                }
                // Same-depth blanks and nospace rows of any depth are
                // invisible on live: skip without deciding.
            } else if depth != required_depth {
                return false;
            } else {
                return sighted;
            }
            while !token_is_body_boundary(parser.current().token) {
                if parser.step().is_err() {
                    unreachable!();
                }
            }
            if parser.current().token == Token::LineBreak {
                if parser.step().is_err() {
                    return false;
                }
            } else {
                unreachable!("probe already stopped on same LineBreak");
            }
        }
    }

    /// Whether a UL/OL body dissolves entirely in live (BRIEF-UE57b):
    /// the body's FIRST line is shallower than the required native
    /// blockquote depth — no `[[li]]` head and no same-depth content was
    /// seen — and from that line a bare list close quoted at the
    /// required depth comes before any bare `[[/li]]` close line. Live
    /// then absorbs the head line into the close: no `<ul>`/`<ol>`/`<li>`
    /// element and no head text are emitted.
    ///
    /// A first line at the required depth or deeper (quoted text, block
    /// markup) consumes normally and the list forms degraded, so it
    /// never qualifies; same-depth content followed by a shallow line is
    /// likewise out of scope (y-then-x live evidence: the list forms
    /// with the consumed content). Blank lines arrive as the
    /// `ParagraphBreak` line terminator and are always depth 0, so
    /// `> [[ul]]` / blank / … evaporates too.
    ///
    /// A `>`-only first line (BRIEF-EV91) is blank, not same-depth
    /// content: it enters the same search from the next row, where
    /// further blank-only lines (any depth) stay transparent, the first
    /// same-or-deeper line with visible content — a `[[li]]` head no
    /// less than plain text (h1 splits with the head consumed: live
    /// does not strand a pre-shallow head) — blocks (live forms or
    /// splits instead: b1/b2/b3/h1), and the first shallow line with
    /// visible text arms (qblank/c1/d3/e1). A bare close reached with
    /// no shallow text seen keeps today's break rendering (a1/d1).
    pub(crate) fn has_shallower_quote_evaporation(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> bool {
        if required_depth == 0 || !self.settings().layout.legacy() {
            return false;
        }
        if self.current().token == Token::ParagraphBreak {
            return self
                .shallower_text_region_list_close_depth(
                    block_rule,
                    required_depth,
                    &self.clone(),
                    false,
                )
                .is_some_and(|(depth, saw_li_head)| {
                    depth == required_depth || (depth == 0 && saw_li_head)
                });
        }
        let mut probe = self.clone();
        let mut depth = 0usize;
        while probe.current().token == Token::Quote {
            depth += probe.current_slice().len();
            if probe.step().is_err() || probe.get_optional_space().is_err() {
                return false;
            }
        }
        if depth >= required_depth
            && !matches!(
                probe.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
        {
            return false;
        }
        if depth >= required_depth {
            return self.evaporation_blank_prefix_armed(block_rule, required_depth);
        }
        self.shallower_text_region_list_close_depth(
            block_rule,
            required_depth,
            &probe,
            false,
        )
        .is_some_and(|(depth, saw_li_head)| {
            depth == required_depth || (depth == 0 && saw_li_head)
        })
    }

    /// Armed search for a `>`-only blank prefix (BRIEF-EV91): from the
    /// body start, blank-only lines (quoted-blank at any depth,
    /// physical blanks) are transparent; the first same-or-deeper line
    /// with visible content — head or text — blocks; the first shallow
    /// line with visible text arms, and the region scan then decides
    /// close eligibility. A bare close reached unarmed is the no-item
    /// break shape. Peeks only.
    fn evaporation_blank_prefix_armed(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
    ) -> bool {
        let mut scan = self.clone();
        loop {
            if scan.current().token == Token::InputEnd {
                return false;
            }
            if matches!(
                scan.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                if scan.step().is_err() {
                    return false;
                }
                continue;
            }
            let mut depth = 0usize;
            let mut content = scan.clone();
            while content.current().token == Token::Quote {
                depth += content.current_slice().len();
                if content.step().is_err() || content.get_optional_space().is_err() {
                    return false;
                }
            }
            if matches!(
                content.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                while !token_is_body_boundary(scan.current().token) {
                    if scan.step().is_err() {
                        unreachable!();
                    }
                }
                continue;
            }
            if Self::bare_line_is_li_close_after_quotes(&content) {
                return false;
            }
            if Self::bare_line_is_list_close(&content, block_rule) {
                return false;
            }
            if depth >= required_depth {
                // Same-or-deeper visible content — head or text — is
                // consumed into the list; live forms or splits instead.
                return false;
            }
            return true;
        }
    }

    /// Whether the fresh quote run's quoted `[[ /ul]]`/`[[ /ol]]` close is
    /// still ahead from a boundary cursor (BRIEF-QT52 soft-end probe).
    /// Skips shallow lines and blanks like the gate's region scan. Peeks
    /// only; the soft-end leaves the attempted lines unconsumed.
    pub(crate) fn shallower_text_list_close_ahead(&self, block_rule: &BlockRule) -> bool {
        if self.quote_body_literal_residuals() != Some(true)
            || !block_rule.is_list_container()
        {
            return false;
        }
        let required = match self.quote_body_required_depth() {
            Some(depth) if depth > 0 => depth,
            _ => return false,
        };
        let mut probe = self.clone();
        // `probe` may sit on the break before a line, the break before the
        // shallow line, or on shallow-line content. Advance to the next
        // line's content position, then run the gate's region scan.
        if matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && probe.step().is_err()
        {
            return false;
        }
        self.shallower_text_region_has_quoted_list_close(
            block_rule, required, &probe, true,
        )
    }

    /// Depth-aware soft-end probe (BRIEF-SA89): like
    /// `shallower_text_list_close_ahead`, but returns the quote depth of
    /// the first bare list close ahead when it qualifies — quoted at the
    /// required depth, or at depth 0 with a quoted `[[li]]` head seen
    /// before it (the split shape). Peeks only.
    pub(crate) fn shallower_text_list_close_depth_ahead(
        &self,
        block_rule: &BlockRule,
    ) -> Option<usize> {
        if self.quote_body_literal_residuals() != Some(true)
            || !block_rule.is_list_container()
        {
            return None;
        }
        let required = match self.quote_body_required_depth() {
            Some(depth) if depth > 0 => depth,
            _ => return None,
        };
        let mut probe = self.clone();
        if matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && probe.step().is_err()
        {
            return None;
        }
        self.shallower_text_region_list_close_depth(block_rule, required, &probe, true)
            .and_then(|(depth, saw_li_head)| {
                (depth == required || (depth == 0 && saw_li_head)).then_some(depth)
            })
    }

    /// Evaporation soft-end probe (BRIEF-UQ91A): like
    /// `shallower_text_list_close_ahead`, but returns the quote depth
    /// of the first bare list close ahead when it is eligible for
    /// evaporation — quoted at the required depth, or at depth 0 with
    /// a quoted `[[li]]` head seen before it. Peeks only; the
    /// soft-end leaves the attempted lines unconsumed.
    pub(crate) fn evaporation_list_close_ahead_depth(
        &self,
        block_rule: &BlockRule,
    ) -> Option<usize> {
        if self.quote_body_literal_residuals() != Some(true)
            || !block_rule.is_list_container()
        {
            return None;
        }
        let required = match self.quote_body_required_depth() {
            Some(depth) if depth > 0 => depth,
            _ => return None,
        };
        let mut probe = self.clone();
        if matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) && probe.step().is_err()
        {
            return None;
        }
        self.shallower_text_region_list_close_depth(block_rule, required, &probe, false)
            .and_then(|(depth, saw_li_head)| {
                (depth == required || (depth == 0 && saw_li_head)).then_some(depth)
            })
    }

    /// Whether the next non-blank row after the unquoted list close or
    /// item close line is reachable unquoted text (BRIEF-BH57a): the
    /// hoisted shallow run then renders as one paragraph with that row
    /// instead of bare. `scan` is expected positioned at the terminal
    /// closer line's content start. When the terminal closer is an
    /// item close immediately followed by an unquoted list close
    /// (BRIEF-UQ89 (c)), that list close vanishes on live, so the
    /// decision looks past it at the row after the list close.
    fn unquoted_merge_follow_decision(
        scan: &Parser<'r, 't>,
        skip_vanishing_list_close: bool,
    ) -> (bool, bool, bool) {
        let mut saw_vanishing = false;
        let mut probe = scan.clone();
        if !skip_vanishing_list_close && probe.current().token == Token::LeftBlockEnd {
            let mut same_line = probe.clone();
            if same_line.get_end_block().is_ok() {
                let _ = same_line.get_optional_space();
                if !matches!(
                    same_line.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                ) {
                    let mut line = same_line;
                    loop {
                        match line.current().token {
                            Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::InputEnd => {
                                return (true, false, false);
                            }
                            Token::LeftBlock
                            | Token::LeftBlockStar
                            | Token::LeftBlockEnd
                            | Token::BulletItem
                            | Token::NumberedItem => {
                                return (false, false, false);
                            }
                            _ => {
                                if line.step().is_err() {
                                    return (false, false, false);
                                }
                            }
                        }
                    }
                }
            }
        }
        while !matches!(
            probe.current().token,
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
        ) {
            if probe.step().is_err() {
                return (false, false, false);
            }
        }
        if probe.current().token == Token::InputEnd {
            return (false, false, false);
        }
        let mut crossed_blank = probe.current().token == Token::ParagraphBreak;
        if probe.step().is_err() {
            return (false, crossed_blank, saw_vanishing);
        }
        loop {
            match probe.current().token {
                Token::LineBreak | Token::ParagraphBreak => {
                    crossed_blank = true;
                    if probe.step().is_err() {
                        return (false, crossed_blank, saw_vanishing);
                    }
                    continue;
                }
                Token::InputEnd => return (false, crossed_blank, saw_vanishing),
                _ => {}
            }
            let mut depth = 0usize;
            let mut row = probe.clone();
            while row.current().token == Token::Quote {
                depth += row.current_slice().len();
                if row.step().is_err() || row.get_optional_space().is_err() {
                    return (false, crossed_blank, saw_vanishing);
                }
            }
            if depth > 0 {
                return (false, crossed_blank, saw_vanishing);
            }
            if skip_vanishing_list_close {
                let mut closer = row.clone();
                let is_vanishing = closer.get_end_block().is_ok_and(|name| {
                    let name = name.strip_suffix('_').unwrap_or(&name);
                    name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
                });
                if is_vanishing {
                    let _ = closer.get_optional_space();
                    if matches!(
                        closer.current().token,
                        Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                    ) {
                        saw_vanishing = true;
                        // Vanishing unquoted list close: skip the row and
                        // decide on the row after it. A ParagraphBreak
                        // terminator on the vanished row is the blank
                        // line after it (BRIEF-QC89 89 follow-up i).
                        while !matches!(
                            probe.current().token,
                            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                        ) {
                            if probe.step().is_err() {
                                unreachable!();
                            }
                        }
                        if probe.current().token == Token::ParagraphBreak {
                            crossed_blank = true;
                        }
                        if probe.step().is_err() {
                            return (false, crossed_blank, saw_vanishing);
                        }
                        if probe.current().token == Token::InputEnd {
                            return (false, crossed_blank, saw_vanishing);
                        }
                        continue;
                    }
                }
            }
            let mut line = row.clone();
            loop {
                match line.current().token {
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                        return (true, crossed_blank, saw_vanishing);
                    }
                    Token::LeftBlock
                    | Token::LeftBlockStar
                    | Token::LeftBlockEnd
                    | Token::BulletItem
                    | Token::NumberedItem => {
                        return (false, crossed_blank, saw_vanishing);
                    }
                    _ => {
                        if line.step().is_err() {
                            return (false, crossed_blank, saw_vanishing);
                        }
                    }
                }
            }
        }
    }

    /// Lookahead from a deeper-quoted `[[li]]` head row (BRIEF-SA89):
    /// whether the first closer ahead is an unquoted (depth-0) bare list
    /// close, before any `[[/li]]` close, quoted closer, or input end.
    /// Peeks only.
    fn unquoted_list_close_ahead_after_head(parser: &Parser<'r, 't>) -> bool {
        let mut probe = parser.clone();
        loop {
            if matches!(
                probe.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                if probe.step().is_err() {
                    return false;
                }
                continue;
            }
            if probe.current().token == Token::InputEnd {
                return false;
            }
            let mut depth = 0usize;
            let mut content = probe.clone();
            while content.current().token == Token::Quote {
                depth += content.current_slice().len();
                if content.step().is_err() || content.get_optional_space().is_err() {
                    return false;
                }
            }
            if Self::bare_line_is_li_close_after_quotes(&content) {
                if depth != 0 {
                    return false;
                }
                while !token_is_body_boundary(probe.current().token) {
                    if probe.step().is_err() {
                        unreachable!();
                    }
                }
                continue;
            }
            let mut end = content.clone();
            if let Ok(name) = end.get_end_block() {
                let _ = end.get_optional_space();
                if token_is_body_boundary(end.current().token) {
                    let name = name.strip_suffix('_').unwrap_or(&name);
                    let is_list_close = name.eq_ignore_ascii_case("ul")
                        || name.eq_ignore_ascii_case("ol");
                    return depth == 0 && is_list_close;
                }
            }
            while !token_is_body_boundary(probe.current().token) {
                if probe.step().is_err() {
                    return false;
                }
            }
        }
    }

    /// Scan from the boundary without mutating: the first depth-0 closer line
    /// in the region decides. Blank lines and shallow plain-text lines are
    /// absorbed by the hoist; anything else (deeper-quoted content, block
    /// markup, tokens other than plain text) stops the hoist, so the shape
    /// keeps the previous behavior.
    ///
    /// Returns the absorbed lines `(content_start, content_end)` when the
    /// region ends at an unquoted closer line (bare `[[/ul]]`/`[[/ol]]`, or a
    /// bare `[[/li]]` for an item body), or `None` otherwise with the parser
    /// untouched. The booleans are `(merge, crossed_blank)` for the follower
    /// (BRIEF-BH57a, BRIEF-UQ67). The terminator records which closer ended
    /// the region (BRIEF-UQ67).
    fn scan_unquoted_close_shallow_lines(
        parser: &Parser<'r, 't>,
        list_body: bool,
    ) -> Option<UnquotedCloseScan> {
        let item_body = !list_body;
        let mut scan = parser.clone();
        let mut segments: Vec<Vec<(usize, usize)>> = vec![Vec::new()];
        // A blank physical line after collected text, before the
        // terminator (BRIEF-QC89 blank-row segment semantics).
        let mut blank_after_text = false;
        loop {
            if matches!(
                scan.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                if scan.current().token == Token::ParagraphBreak
                    && segments.last().is_some_and(|segment| !segment.is_empty())
                {
                    segments.push(Vec::new());
                    blank_after_text = true;
                }
                if scan.step().is_err() {
                    return None;
                }
                continue;
            }
            if scan.current().token == Token::InputEnd {
                return None;
            }
            let line_start = scan.current().span_start();
            let mut depth = 0usize;
            let mut probe = scan.clone();
            while probe.current().token == Token::Quote {
                depth += probe.current_slice().len();
                if probe.step().is_err() || probe.get_optional_space().is_err() {
                    return None;
                }
            }
            if depth == 0 {
                let is_item_close = probe.clone().get_end_block().is_ok_and(|name| {
                    name.strip_suffix('_')
                        .unwrap_or(&name)
                        .eq_ignore_ascii_case("li")
                });
                if is_item_close {
                    let (merge, crossed_blank, saw_vanishing) =
                        Self::unquoted_merge_follow_decision(&scan, true);
                    return item_body.then_some((
                        segments,
                        blank_after_text,
                        merge,
                        UnquotedCloseTerminator::Li,
                        crossed_blank,
                        saw_vanishing,
                    ));
                }
                let list_close_kind =
                    probe.clone().get_end_block().ok().and_then(|name| {
                        let name = name.strip_suffix('_').unwrap_or(&name);
                        UnquotedListKind::from_tag(name).map(|kind| match kind {
                            UnquotedListKind::Ol => UnquotedCloseTerminator::OlList,
                            UnquotedListKind::Ul => UnquotedCloseTerminator::UlList,
                        })
                    });
                if let Some(kind) = list_close_kind {
                    let (merge, crossed_blank, saw_vanishing) =
                        Self::unquoted_merge_follow_decision(&scan, false);
                    return Some((
                        segments,
                        blank_after_text,
                        merge,
                        kind,
                        crossed_blank,
                        saw_vanishing,
                    ));
                }
                if probe.get_end_block().is_ok() {
                    return None;
                }
            } else {
                // Any deeper-quoted closer line (bare end-block) is the
                // paired/crossed-close family, not this lane's: bail so the
                // quoted-close paths keep their shape — except a bare
                // `[[/li]]` line quoted at exactly the required depth
                // (BRIEF-QC89 quoted-closer pairing): the item pairs
                // across the shallow text and the hoisted run renders as
                // a paragraph.
                let mut end = probe.clone();
                if end.get_end_block().is_ok() {
                    let is_quoted_li_close =
                        Self::bare_line_is_li_close_after_quotes(&probe);
                    let required_depth = parser.quote_body_required_depth();
                    if item_body && is_quoted_li_close && Some(depth) == required_depth {
                        return Some((
                            segments,
                            blank_after_text,
                            false,
                            UnquotedCloseTerminator::QuotedLi,
                            false,
                            false,
                        ));
                    }
                    return None;
                }
                // A deeper-quoted line without a closer (`>> x`,
                // `> [[li]]v`) stays region content: skip it, it parses as
                // the body's own rows. (`> [[li]]` heads are also skipped;
                // the unquoted-close two-items family where this causes
                // mis-attribution is a known residual — BRIEF-UQ67 item (a).)
                // BRIEF-SA89: a deeper-quoted `[[li]]` HEAD with an
                // unquoted list close ahead is a split shape instead:
                // bail the hoist so the shallower-text soft-end can strand
                // the head to the quote-run split (pre segment paragraph,
                // head blockquote, post segment bare).
                if Self::line_contains_li_head(&probe)
                    && Self::unquoted_list_close_ahead_after_head(&scan)
                {
                    return None;
                }
                while !matches!(
                    scan.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                ) {
                    if scan.step().is_err() {
                        return None;
                    }
                }
                if scan.step().is_err() {
                    return None;
                }
                continue;
            }
            // A depth-0 shallow line candidate: decide whether it is plain
            // text (no block markers). Blank lines are absorbed silently.
            // BRIEF-SA89 (a2): a depth-0 `[[li]]` head row is hoist text
            // (live: degraded list + bare `x<br />` + bare `[[li]]v<br />`),
            // not a scan bail that sends the whole UL literal.
            let mut plain_text = true;
            let mut line_end = None;
            let mut scan_line = scan.clone();
            loop {
                match scan_line.current().token {
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => {
                        line_end = Some(scan_line.current().span_start());
                        break;
                    }
                    Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd => {
                        if list_body
                            && scan_line.current().token == Token::LeftBlockEnd
                            && scan_line.current().span_start() > line_start
                        {
                            let list_close_kind = scan_line
                                .clone()
                                .get_end_block()
                                .ok()
                                .filter(|name| !name.ends_with('_'))
                                .and_then(|name| {
                                    UnquotedListKind::from_tag(&name).map(|kind| {
                                        match kind {
                                            UnquotedListKind::Ol => {
                                                UnquotedCloseTerminator::OlList
                                            }
                                            UnquotedListKind::Ul => {
                                                UnquotedCloseTerminator::UlList
                                            }
                                        }
                                    })
                                });
                            if let Some(kind) = list_close_kind {
                                let text_end = scan_line.current().span_start();
                                let content =
                                    &scan.full_text().inner()[line_start..text_end];
                                if !content.trim().is_empty()
                                    && let Some(segment) = segments.last_mut()
                                {
                                    segment.push((line_start, text_end));
                                }
                                let (merge, crossed_blank, saw_vanishing) =
                                    Self::unquoted_merge_follow_decision(
                                        &scan_line, false,
                                    );
                                return Some((
                                    segments,
                                    blank_after_text,
                                    merge,
                                    kind,
                                    crossed_blank,
                                    saw_vanishing,
                                ));
                            }
                        }
                        if scan_line.current().span_start() == line_start
                            && scan_line.current().token == Token::LeftBlock
                        {
                            let mut head = scan_line.clone();
                            if head.get_block_name(false).is_ok_and(
                                |BlockHeadName { name, .. }| {
                                    name.strip_suffix('_')
                                        .unwrap_or(&name)
                                        .eq_ignore_ascii_case("li")
                                },
                            ) {
                                let mut end_scan = scan_line.clone();
                                loop {
                                    match end_scan.current().token {
                                        Token::LineBreak
                                        | Token::ParagraphBreak
                                        | Token::InputEnd => {
                                            line_end =
                                                Some(end_scan.current().span_start());
                                            break;
                                        }
                                        _ => {
                                            if end_scan.step().is_err() {
                                                return None;
                                            }
                                        }
                                    }
                                }
                                break;
                            }
                        }
                        plain_text = false;
                        break;
                    }
                    _ => {
                        if scan_line.step().is_err() {
                            return None;
                        }
                    }
                }
            }
            if !plain_text {
                return None;
            }
            let line_end = line_end?;
            let content = &scan.full_text().inner()[line_start..line_end];
            if content.trim().is_empty() {
                if segments.last().is_some_and(|segment| !segment.is_empty()) {
                    segments.push(Vec::new());
                    blank_after_text = true;
                }
                while !matches!(
                    scan.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                ) {
                    if scan.step().is_err() {
                        unreachable!();
                    }
                }
                if scan.step().is_err() {
                    return None;
                }
                continue;
            }
            let segment = segments
                .last_mut()
                .expect("segments always has a current segment");
            segment.push((line_start, line_end));
            // Advance to the next line. A ParagraphBreak terminator is
            // the blank physical line after this one: it splits the
            // segment here (BRIEF-QC89 blank-row semantics).
            while !matches!(
                scan.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) {
                if scan.step().is_err() {
                    unreachable!();
                }
            }
            let crossed_blank_line = scan.current().token == Token::ParagraphBreak;
            if scan.step().is_err() {
                return None;
            }
            if crossed_blank_line
                && segments.last().is_some_and(|segment| !segment.is_empty())
            {
                segments.push(Vec::new());
                blank_after_text = true;
            }
        }
    }

    /// BRIEF-UQ57d: hoist shallow plain-text lines out of an explicit list
    /// body (or an item body in it) when the next bare closer is the body's
    /// UNQUOTED list close (depth 0). Live renders every shallow line bare
    /// at the top level and consumes the unquoted closer as the list's
    /// paired close; blank lines vanish.
    ///
    /// Returns `true` when the region was absorbed (nothing else for the
    /// caller to do but fall through to the closing logic); `false` when
    /// the region does not end at an unquoted closer, with the parser
    /// untouched.
    pub(crate) fn hoist_unquoted_close_shallow_text(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<bool, ParseError> {
        if !self.settings().layout.legacy() || self.discarding_hidden_body() {
            return Ok(false);
        }
        if !block_rule.is_list_rule() {
            return Ok(false);
        }
        let list_body = !block_rule.is_list_item();
        let Some((
            raw_segments,
            blank_after_text,
            merge,
            terminator,
            crossed_blank,
            saw_vanishing,
        )) = Self::scan_unquoted_close_shallow_lines(self, list_body)
        else {
            return Ok(false);
        };
        // BRIEF-QC89 blank-row segment semantics: the scanned region is
        // split into blank-separated segments. A blank after collected
        // text with a li-close terminator converts the first segment to
        // a paragraph (later segments stay bare); with a list-close
        // terminator a first segment converts only when a later segment
        // exists; a quoted `[[/li]]` terminator always paragraph-owns.
        let segments: Vec<Vec<(usize, usize)>> = raw_segments
            .into_iter()
            .filter(|segment| !segment.is_empty())
            .collect();
        let is_li_term = matches!(
            terminator,
            UnquotedCloseTerminator::Li | UnquotedCloseTerminator::QuotedLi
        );
        let first_para = terminator == UnquotedCloseTerminator::QuotedLi
            || (blank_after_text && (is_li_term || segments.len() >= 2));
        let segment_emission = !merge && first_para;
        // Absorption phase: consume exactly the scanned lines. Blank lines
        // between them are absorbed silently; the scanned lines emit one
        // escaped unit carrying the whole run (paragraph-safe when the run
        // merges into the paragraph of the next reachable unquoted text
        // row, BRIEF-BH57a, so the split boundary machinery does not break
        // the run up) — or one unit per blank-separated segment when
        // segment emission applies.
        let mut pending = segments.clone().into_iter().flatten().peekable();
        let mut hoisted = false;
        let mut combined: Vec<Element<'t>> = Vec::new();
        while matches!(
            self.current().token,
            Token::LineBreak | Token::ParagraphBreak
        ) {
            self.step()?;
        }
        loop {
            if matches!(self.current().token, Token::InputEnd) {
                break;
            }
            let Some(&(content_start, content_end)) = pending.peek() else {
                break;
            };
            // BRIEF-UQ67 (a): the scan may skip a deeper-quoted list head
            // between collected shallow lines (non-contiguous). The simple
            // hoist cannot absorb that shape; bail out to keep the partial
            // hoist consistent rather than panicking on the gap.
            if self.current().span_start() != content_start {
                break;
            }
            pending.next();
            let content = &self.full_text().inner()[content_start..content_end];
            combined.push(text!(content));
            combined.push(Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap()));
            hoisted = true;
            while !matches!(
                self.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            ) && self.current().span_start() < content_end
            {
                self.step()?;
            }
            if self.current().token == Token::LeftBlockEnd
                && self.current().span_start() >= content_end
            {
                break;
            }
            if matches!(
                self.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) {
                self.step()?;
            }
            while matches!(
                self.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) && matches!(self.current().token, Token::ParagraphBreak)
            {
                self.step()?;
            }
        }
        if hoisted && segment_emission {
            let mut boundary = 0usize;
            for (index, segment) in segments.iter().enumerate() {
                let take = 2 * segment.len();
                let mut unit: Vec<Element<'t>> =
                    combined.drain(..take.min(combined.len())).collect();
                boundary += take;
                if index == 0
                    && first_para
                    && matches!(
                        unit.last(),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    )
                {
                    unit.pop();
                }
                if unit.is_empty() {
                    continue;
                }
                self.push_quote_escaped_unit(QuoteEscapedUnit::Elements(
                    unit,
                    index == 0 && first_para,
                ));
            }
            let _ = boundary;
        } else if hoisted {
            // BRIEF-UQ67 (b)/(c): trailing break of the hoisted run depends on
            // the terminator and whether the run merges with an unquoted text
            // follower. A li-close merge (BH57) keeps the break. An ordered
            // UNPAIRED run (Ol list close, no li close) drops the final break
            // when there is no merge follower, and space-joins when merging
            // directly across the vanished list close (live: `<p>x y</p>`,
            // `<p>x<br />y z</p>`). An unordered unpaired merge directly
            // across the vanished list close also space-joins (live:
            // `<p>x y</p>`). A merge that crosses a blank keeps the break
            // (the blank renders as the break, live: `<p>x<br />y</p>`).
            let is_list_close_term = matches!(
                terminator,
                UnquotedCloseTerminator::UlList | UnquotedCloseTerminator::OlList
            );
            // BRIEF-NI91: a headless hoisted run followed directly by a
            // native list renders paragraph-wrapped on live (`<p>x</p>`
            // before the list), not bare. Only the plain single-unit
            // emission wraps; blank-segment runs keep their semantics
            // (unprobed with list followers).
            let headless_list_follow = !merge
                && !segment_emission
                && is_list_close_term
                && block_rule.is_list_container()
                && self
                    .wikidot_pending_unquoted_evaporation_close()
                    .is_some_and(UnquotedCloseAftermath::is_headless_hoisted)
                && matches!(
                    self.headless_depth0_close_follower(block_rule),
                    Some((Some(HeadlessCloseFollower::List), _))
                );
            if headless_list_follow {
                pop_trailing_line_break(&mut combined);
                self.push_quote_escaped_unit(QuoteEscapedUnit::Elements(combined, true));
            } else if (terminator == UnquotedCloseTerminator::OlList
                || (terminator == UnquotedCloseTerminator::UlList
                    && block_rule.kind == BlockKind::ListOrdered))
                && !merge
            {
                // Ordered unpaired, no merge: drop the extra `<br>` but keep
                // the line separation before the unclosed shell (live: `x\n<ul>`).
                pop_trailing_line_break(&mut combined);
                combined.push(text!("\n"));
                self.push_quote_escaped_unit(QuoteEscapedUnit::Elements(combined, merge));
            } else if is_list_close_term && merge && !crossed_blank {
                pop_trailing_line_break(&mut combined);
                combined.push(text!(" "));
                self.push_quote_escaped_unit(QuoteEscapedUnit::Elements(combined, merge));
            } else if merge
                && crossed_blank
                && saw_vanishing
                && terminator == UnquotedCloseTerminator::Li
            {
                // BRIEF-QC89 (89 follow-up i): a li-close merge across a
                // vanished list close AND a blank carries two breaks on
                // live (the run's own break plus the blank's).
                combined.push(Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap()));
                self.push_quote_escaped_unit(QuoteEscapedUnit::Elements(combined, merge));
            } else if !merge
                && crossed_blank
                && saw_vanishing
                && terminator == UnquotedCloseTerminator::Li
            {
                // BRIEF-QC89 (89 follow-up ii): a blank between the
                // vanished close and a QUOTED follower wraps the run
                // in a paragraph (live: `<p>x<br /></p>`). The run's
                // own trailing break stands in for the boundary break
                // the blank produces, so neither is doubled.
                pop_trailing_line_break(&mut combined);
                self.push_quote_escaped_unit(QuoteEscapedUnit::Elements(combined, true));
            } else {
                self.push_quote_escaped_unit(QuoteEscapedUnit::Elements(combined, merge));
            }
        }
        if hoisted {
            if let Some(required_depth) = self.quote_body_required_depth() {
                if self.quote_body_literal_residuals() == Some(true) {
                    self.install_quote_body_cursor_with_literal_residuals(required_depth);
                } else {
                    self.install_quote_body_cursor(required_depth);
                }
            }
            self.set_wikidot_quote_boundary_unquoted_close_text();
            if terminator == UnquotedCloseTerminator::QuotedLi {
                self.set_wikidot_quote_boundary_quoted_li_close();
            }
            let blank_qy_wrap = !merge
                && crossed_blank
                && saw_vanishing
                && terminator == UnquotedCloseTerminator::Li;
            if merge || blank_qy_wrap {
                self.set_wikidot_merge_follow();
            }
        }
        Ok(hoisted)
    }

    /// Whether the line at the boundary position is an UNQUOTED
    /// `[[/ul]]`/`[[/ol]]` (left-block-end at line start). A quoted close
    /// line starts with `Token::Quote` and fails the `get_end_block` probe.
    #[cfg(test)]
    pub(crate) fn boundary_is_unquoted_list_close(&self) -> bool {
        let mut probe = self.clone();
        if probe.current().token == Token::LineBreak && probe.step().is_err() {
            return false;
        }
        probe.get_end_block().is_ok_and(|name| {
            let name = name.strip_suffix('_').unwrap_or(&name);
            name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
        })
    }

    /// Whether the line at the boundary position is a `[[/li]]` close.
    /// Depth-agnostic on purpose: any consumed item close ends the item,
    /// which is the paired outcome the unquoted-close family keeps its
    /// trailing break for (BRIEF-UQ57d).
    pub(crate) fn boundary_is_li_close(&self) -> bool {
        let mut probe = self.clone();
        if probe.current().token == Token::LineBreak && probe.step().is_err() {
            return false;
        }
        probe.get_end_block().is_ok_and(|name| {
            name.strip_suffix('_')
                .unwrap_or(&name)
                .eq_ignore_ascii_case("li")
        })
    }

    fn bare_line_is_plain_list_close(probe: &Parser<'r, 't>) -> bool {
        let mut end = probe.clone();
        let is_list_close = end.get_end_block().is_ok_and(|name| {
            let name = name.strip_suffix('_').unwrap_or(&name);
            name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")
        });
        if !is_list_close {
            return false;
        }
        let _ = end.get_optional_space();
        token_is_body_boundary(end.current().token)
    }

    /// Whether a bare `[[ /li]]` close line comes before the next bare
    /// `[[ /ul]]`/`[[ /ol]]` close at depth `<= required_depth`
    /// (BRIEF-BL57c). Returns `Some(quoted)` when found: `quoted` is true
    /// when the `[[/li]]` line is at `depth >= required_depth` (a quoted
    /// close, ulclose-y paragraph follower), false when shallower
    /// (unquoted close, bare follower). `None` when no such close exists.
    /// Lines with depth `>= required_depth` are skipped; a shallower line
    /// carrying content disqualifies the shape (the shallower-text family
    /// of BRIEF-QT52, e.g. `v2txt`, pairs neither in live nor here — those
    /// shapes keep baseline rendering); a shallower blank line is skipped;
    /// a list close at depth `<= required_depth` ends the pairing region;
    /// a deeper one closes an inner list and is skipped.
    pub(crate) fn has_li_close_before_list_close(
        &self,
        required_depth: usize,
    ) -> Option<bool> {
        if required_depth == 0 {
            return None;
        }
        let mut parser = self.clone();
        loop {
            match parser.current().token {
                Token::InputEnd => return None,
                Token::LineBreak | Token::ParagraphBreak => {
                    if parser.step().is_err() {
                        return None;
                    }
                    continue;
                }
                _ => {}
            }
            let mut depth = 0usize;
            let mut content = parser.clone();
            while content.current().token == Token::Quote {
                depth += content.current_slice().len();
                if content.step().is_err() || content.get_optional_space().is_err() {
                    return None;
                }
            }
            if Self::bare_line_is_li_close_after_quotes(&content) {
                return Some(depth >= required_depth);
            }
            if depth <= required_depth && Self::bare_line_is_plain_list_close(&content) {
                return None;
            }
            if depth < required_depth
                && !matches!(
                    content.current().token,
                    Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
                )
            {
                return None;
            }
            while !token_is_body_boundary(parser.current().token) {
                if parser.step().is_err() {
                    return None;
                }
            }
            if matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak
            ) && parser.step().is_err()
            {
                return None;
            }
        }
    }

    pub(crate) fn consume_quote_boundary_body_end(
        &mut self,
        block_rule: &BlockRule,
    ) -> Result<(), ParseError> {
        if self.current().token == Token::LineBreak {
            self.step()?;
        }
        debug_assert!(self.current().token == Token::LeftBlockEnd);
        if block_rule.is_list_container() {
            self.set_wikidot_quote_boundary_list_close();
        }
        self.get_end_block()?;
        self.get_optional_space()?;
        Ok(())
    }

    /// Whether the next physical line is a quoted `[[ /ul]]`/`[[ /ol]]` close
    /// at the cursor's required depth (BRIEF-QR45 part (a) soft-end probe).
    /// Peeks without consuming the `>` prefix, so the fresh quote run can
    /// start at that line.
    pub(crate) fn shallower_li_quoted_list_close_ahead(
        &self,
        block_rule: &BlockRule,
    ) -> bool {
        if self.quote_body_literal_residuals() != Some(true)
            || !block_rule.is_list_container()
        {
            return false;
        }
        let required = match self.quote_body_required_depth() {
            Some(depth) if depth > 0 => depth,
            _ => return false,
        };
        let mut probe = self.clone();
        if probe.current().token == Token::LineBreak && probe.step().is_err() {
            return false;
        }
        if probe.current().token == Token::LeftBlockEnd {
            if probe.quote_body_close_allowed_here() {
                let mut end = probe.clone();
                let matching_close = end.get_end_block().is_ok_and(|name| {
                    block_rule_accepts_end_name(
                        block_rule,
                        name.strip_suffix('_').unwrap_or(&name),
                        self.settings().layout.legacy(),
                    )
                });
                if !matching_close {
                    return false;
                }
                let _ = end.get_optional_space();
                return token_is_body_boundary(end.current().token);
            }
            return false;
        }
        let mut depth = 0usize;
        while probe.current().token == Token::Quote {
            depth += probe.current_slice().len();
            if probe.step().is_err() || probe.get_optional_space().is_err() {
                return false;
            }
        }
        if depth != required {
            return false;
        }
        let matching_close = probe.get_end_block().is_ok_and(|name| {
            block_rule_accepts_end_name(
                block_rule,
                name.strip_suffix('_').unwrap_or(&name),
                self.settings().layout.legacy(),
            )
        });
        if !matching_close {
            return false;
        }
        let _ = probe.get_optional_space();
        token_is_body_boundary(probe.current().token)
    }

    pub(crate) fn has_inline_quoted_unquoted_list_close(&self) -> bool {
        let mut scan = self.clone();
        loop {
            match scan.current().token {
                Token::LineBreak | Token::ParagraphBreak => {
                    if scan.step().is_err() {
                        return false;
                    }
                    break;
                }
                Token::InputEnd
                | Token::LeftBlock
                | Token::LeftBlockStar
                | Token::LeftBlockEnd => return false,
                _ => {
                    if scan.step().is_err() {
                        return false;
                    }
                }
            }
        }
        matches!(
            Self::scan_unquoted_close_shallow_lines(&scan, true),
            Some((
                _,
                _,
                _,
                UnquotedCloseTerminator::UlList | UnquotedCloseTerminator::OlList,
                _,
                _,
            ))
        )
    }

    /// Whether the next physical line at the cursor is a bare UNQUOTED
    /// (depth-0) `[[ /ul]]`/`[[ /ol]]` close for `block_rule`
    /// (BRIEF-QC89 depth-0 soft-end probe): after a quoted-`[[/li]]`
    /// hoist, live leaves the depth-0 close for the top-level gather's
    /// aftermath consumer instead of consuming it as the list's own.
    pub(crate) fn unquoted_list_close_ahead(&self, block_rule: &BlockRule) -> bool {
        let mut probe = self.clone();
        if probe.current().token == Token::LineBreak && probe.step().is_err() {
            return false;
        }
        if probe.current().token == Token::Quote {
            return false;
        }
        let matching_close = probe.get_end_block().is_ok_and(|name| {
            block_rule_accepts_end_name(
                block_rule,
                name.strip_suffix('_').unwrap_or(&name),
                probe.settings().layout.legacy(),
            )
        });
        if !matching_close {
            return false;
        }
        let _ = probe.get_optional_space();
        token_is_body_boundary(probe.current().token)
    }

    pub(crate) fn quote_boundary_starts_body_end(&self, block_rule: &BlockRule) -> bool {
        if self.quote_body_literal_residuals() != Some(true) || !block_rule.is_list_rule()
        {
            return false;
        }
        let mut probe = self.clone();
        if probe.current().token == Token::LineBreak && probe.step().is_err() {
            return false;
        }
        let matching_close = probe.get_end_block().ok().filter(|name| {
            !name.ends_with('_')
                && (block_rule_accepts_end_name(
                    block_rule,
                    name,
                    self.settings().layout.legacy(),
                ) || (self.settings().layout.legacy()
                    && block_rule.is_list_container()
                    && (name.eq_ignore_ascii_case("ul")
                        || name.eq_ignore_ascii_case("ol"))))
        });
        if matching_close.is_none() {
            return false;
        }
        let _ = probe.get_optional_space();
        token_is_body_boundary(probe.current().token)
            || (block_rule.is_list_container() && self.settings().layout.legacy())
    }

    fn cache_native_quote_scan(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
        allow_inline_close: bool,
        line_starts: &[usize],
        outcome: QuoteScanOutcome,
    ) {
        self.cache_quote_scan_outcomes(
            block_rule.name,
            required_depth,
            allow_inline_close,
            line_starts,
            outcome,
        );
    }

    fn has_native_blockquote_body_end_with_mode(
        &self,
        block_rule: &BlockRule,
        required_depth: usize,
        allow_inline_close: bool,
    ) -> bool {
        let mut parser = self.clone();
        let mut traversed_line_starts = Vec::new();

        loop {
            let line_start = parser.current().span_start();
            let key = (
                block_rule.name,
                required_depth,
                allow_inline_close,
                line_start,
            );
            if let Some(outcome) = self.quote_scan_outcome(key) {
                self.cache_native_quote_scan(
                    block_rule,
                    required_depth,
                    allow_inline_close,
                    &traversed_line_starts,
                    outcome,
                );
                return outcome == QuoteScanOutcome::HasCandidateClose;
            }
            traversed_line_starts.push(line_start);

            #[cfg(test)]
            self.increment_quote_scan_token_visits();

            let Some((_, absolute_depth, parser_after_prefix)) =
                parser.scan_absolute_quote_prefix(required_depth)
            else {
                let mut shallow_prefix = parser.clone();
                let mut shallow_depth = 0_usize;
                while shallow_prefix.current().token == Token::Quote {
                    shallow_depth += shallow_prefix.current_slice().len();
                    if shallow_prefix.step().is_err() {
                        break;
                    }
                    if shallow_prefix.get_optional_space().is_err() {
                        break;
                    }
                }
                let shallow_matching_close =
                    shallow_depth > 0 && shallow_depth < required_depth && {
                        let mut end = shallow_prefix.clone();
                        if self.settings().layout.legacy()
                            && matches!(
                                block_rule.kind,
                                BlockKind::AlignCenter
                                    | BlockKind::AlignLeft
                                    | BlockKind::AlignRight
                                    | BlockKind::AlignJustify
                            )
                            && matches!(
                                end.current().token,
                                Token::BulletItem | Token::NumberedItem
                            )
                        {
                            let _ = end.step();
                            let _ = end.get_optional_space();
                        }
                        end.get_end_block().is_ok_and(|name| {
                            let matching = block_rule_accepts_end_name(
                                block_rule,
                                name.strip_suffix('_').unwrap_or(&name),
                                self.settings().layout.legacy(),
                            );
                            matching
                                && (allow_inline_close || {
                                    let _ = end.get_optional_space();
                                    token_is_body_boundary(end.current().token)
                                })
                        })
                    };
                self.cache_native_quote_scan(
                    block_rule,
                    required_depth,
                    allow_inline_close,
                    &traversed_line_starts,
                    if shallow_matching_close {
                        QuoteScanOutcome::HasCandidateClose
                    } else {
                        QuoteScanOutcome::Missing
                    },
                );
                return shallow_matching_close;
            };
            parser.update(&parser_after_prefix);

            let mut first_candidate = true;
            while first_candidate
                || (allow_inline_close && !token_is_body_boundary(parser.current().token))
            {
                first_candidate = false;
                let mut end = parser.clone();
                if self.settings().layout.legacy()
                    && matches!(
                        block_rule.kind,
                        BlockKind::AlignCenter
                            | BlockKind::AlignLeft
                            | BlockKind::AlignRight
                            | BlockKind::AlignJustify
                    )
                    && matches!(
                        end.current().token,
                        Token::BulletItem | Token::NumberedItem
                    )
                {
                    let _ = end.step();
                    let _ = end.get_optional_space();
                }
                let matching_close = end.get_end_block().is_ok_and(|name| {
                    block_rule_accepts_end_name(
                        block_rule,
                        name.strip_suffix('_').unwrap_or(&name),
                        self.settings().layout.legacy(),
                    )
                });
                let valid_close = if matching_close
                    && absolute_depth == required_depth
                    && allow_inline_close
                {
                    true
                } else if matching_close && absolute_depth == required_depth {
                    let _ = end.get_optional_space();
                    block_rule.is_list_container()
                        || token_is_body_boundary(end.current().token)
                } else {
                    false
                };
                if valid_close {
                    self.cache_native_quote_scan(
                        block_rule,
                        required_depth,
                        allow_inline_close,
                        &traversed_line_starts,
                        QuoteScanOutcome::HasCandidateClose,
                    );
                    return true;
                }

                if allow_inline_close && !token_is_body_boundary(parser.current().token) {
                    #[cfg(test)]
                    self.increment_quote_scan_token_visits();
                    parser
                        .step()
                        .expect("tokenization always ends with input-end");
                }
            }

            while !token_is_body_boundary(parser.current().token) {
                #[cfg(test)]
                self.increment_quote_scan_token_visits();
                parser
                    .step()
                    .expect("tokenization always ends with input-end");
            }

            if parser.current().token != Token::LineBreak {
                self.cache_native_quote_scan(
                    block_rule,
                    required_depth,
                    allow_inline_close,
                    &traversed_line_starts,
                    QuoteScanOutcome::Missing,
                );
                return false;
            }

            #[cfg(test)]
            self.increment_quote_scan_token_visits();
            parser.step().expect("line break must precede input-end");
        }
    }

    fn has_native_blockquote_body_end_tolerant(&self, block_rule: &BlockRule) -> bool {
        let depth_key = usize::MAX;
        let mut parser = self.clone();
        let mut traversed_line_starts = Vec::new();
        loop {
            let line_start = parser.current().span_start();
            if let Some(outcome) =
                self.quote_scan_outcome((block_rule.name, depth_key, false, line_start))
            {
                self.cache_native_quote_scan(
                    block_rule,
                    depth_key,
                    false,
                    &traversed_line_starts,
                    outcome,
                );
                return outcome == QuoteScanOutcome::HasCandidateClose;
            }
            traversed_line_starts.push(line_start);
            match parser.current().token {
                Token::InputEnd => {
                    self.cache_native_quote_scan(
                        block_rule,
                        depth_key,
                        false,
                        &traversed_line_starts,
                        QuoteScanOutcome::Missing,
                    );
                    return false;
                }
                Token::ParagraphBreak => {
                    parser
                        .step()
                        .expect("tokenization always ends with input-end");
                    continue;
                }
                _ => {}
            }
            if let Some((_, _, after_prefix)) = parser.scan_absolute_quote_prefix(1) {
                parser.update(&after_prefix);
            }
            loop {
                let mut end = parser.clone();
                let matching_close = end.get_end_block().is_ok_and(|name| {
                    block_rule_accepts_end_name(
                        block_rule,
                        name.strip_suffix('_').unwrap_or(&name),
                        self.settings().layout.legacy(),
                    )
                });
                if matching_close {
                    let _ = end.get_optional_space();
                    if token_is_body_boundary(end.current().token) {
                        self.cache_native_quote_scan(
                            block_rule,
                            depth_key,
                            false,
                            &traversed_line_starts,
                            QuoteScanOutcome::HasCandidateClose,
                        );
                        return true;
                    }
                }
                if token_is_body_boundary(parser.current().token) {
                    break;
                }
                parser
                    .step()
                    .expect("tokenization always ends with input-end");
            }
            match parser.current().token {
                Token::LineBreak | Token::ParagraphBreak => {
                    parser.step().expect("line break must precede input-end");
                }
                _ => {
                    self.cache_native_quote_scan(
                        block_rule,
                        depth_key,
                        false,
                        &traversed_line_starts,
                        QuoteScanOutcome::Missing,
                    );
                    return false;
                }
            }
        }
    }

    pub fn get_head_map(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<Arguments<'t>, ParseError> {
        self.get_head_map_with_body_start(block_rule, in_head)
            .map(|(arguments, _)| arguments)
    }

    pub(crate) fn get_head_map_with_body_start(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(Arguments<'t>, BlockBodyStart), ParseError> {
        let mut map = Arguments::new();
        if in_head {
            loop {
                while token_is_argument_spacing(self.current().token) {
                    self.step()?;
                }

                if self.current().token == Token::LeftComment {
                    let mut candidate = self.clone();
                    if consume_valid_comment(&mut candidate).is_ok() {
                        self.update(&candidate);
                        continue;
                    }
                }

                let start = self.current();
                let mut args_finished = false;
                let mut key_elisions: Vec<std::ops::Range<usize>> = Vec::new();
                loop {
                    let current = self.current();
                    if current.token == Token::LeftBlock
                        && let Some(segment) = consume_iftags_segment(self)?
                    {
                        key_elisions.extend(segment.elisions());
                        continue;
                    }
                    if current.token == Token::LeftComment {
                        let mut candidate = self.clone();
                        if let Ok(range) = consume_valid_comment(&mut candidate) {
                            key_elisions.push(range);
                            self.update(&candidate);
                            continue;
                        }
                    }
                    match current.token {
                        Token::RightBlock => {
                            args_finished = true;
                            break;
                        }

                        token if token_ends_argument_key(token) => break,

                        _ if ARGUMENT_KEY.is_match(self.token_slice(current)) => {
                            self.step()?;
                        }

                        _ => {
                            return Err(
                                self.make_err(ParseErrorKind::BlockMalformedArguments)
                            );
                        }
                    }
                }

                if args_finished {
                    break std::convert::identity(());
                }

                let end = self.current();
                let key: Cow<'t, str> = if key_elisions.is_empty() {
                    Cow::Borrowed(self.full_text().slice_partial(start, end))
                } else {
                    let source = self.full_text().inner();
                    let mut resolved = String::new();
                    let mut cursor = start.span_start();
                    for elision in &key_elisions {
                        if cursor < elision.start {
                            resolved.push_str(&source[cursor..elision.start]);
                        }
                        cursor = cursor.max(elision.end);
                    }
                    if cursor < end.span_start() {
                        resolved.push_str(&source[cursor..end.span_start()]);
                    }
                    Cow::Owned(resolved)
                };
                if key.is_empty()
                    || !key.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
                    })
                {
                    return Err(self.make_err(ParseErrorKind::BlockMalformedArguments));
                }

                let space_before_equals = self.current().token == Token::Whitespace;
                self.get_optional_space()?;
                self.get_token(Token::Equals, ParseErrorKind::BlockMalformedArguments)?;

                let space_after_equals = self.current().token == Token::Whitespace;
                self.get_optional_space()?;
                let bare = self.current().token != Token::DoubleQuote;
                let value = self.get_block_argument_value(block_rule, &key)?;

                if bare {
                    map.insert_bare_cow(key, value);
                } else {
                    map.insert_cow(key, value);
                }
                if space_before_equals || space_after_equals {
                    map.mark_spaced_equals();
                }
            }
        }

        let body_start = self.get_head_block_with_body_start(block_rule, in_head)?;
        Ok((map, body_start))
    }

    pub fn get_head_map_wikidot(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<Arguments<'t>, ParseError> {
        self.get_head_map_with_body_start_wikidot(block_rule, in_head)
            .map(|(arguments, _)| arguments)
    }

    pub(crate) fn get_head_map_with_body_start_wikidot(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(Arguments<'t>, BlockBodyStart), ParseError> {
        self.get_head_map_with_body_start_wikidot_custom(
            block_rule,
            in_head,
            parse_wikidot_attribute_field,
            false,
        )
    }

    pub(in crate::parsing::rule::impls::block) fn authored_module_arguments(
        &self,
        span: std::ops::Range<usize>,
    ) -> Arguments<'t> {
        let head = CommentElidedText::new(self.full_text().inner(), span, Vec::new());
        parse_wikidot_module_argument_field(&head, &|| None)
    }

    pub(crate) fn get_module_head_name_map_with_body_start_wikidot(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(&'t str, Arguments<'t>, BlockBodyStart), ParseError> {
        if !self.settings().layout.legacy() {
            return self.get_head_name_map_with_body_start(block_rule, in_head);
        }
        if !in_head {
            return Err(self.make_err(ParseErrorKind::BlockMissingName));
        }
        let missing_name = ParseErrorKind::ModuleMissingName;
        let (subname, in_head) = self.get_head_word_raw(missing_name)?;
        let (arguments, body_start) = self.get_head_map_with_body_start_wikidot_custom(
            block_rule,
            in_head,
            parse_wikidot_module_argument_field,
            false,
        )?;
        Ok((subname, arguments, body_start))
    }

    // Dead-tail head shortcut: an earlier head walk for the same key (see
    // `Parser::wikidot_head_dead_key`) started at or before this position,
    // walked to the end of input over a plain token stretch (no comments,
    // elisions, or raw segments), and never found a head terminator. A walk
    // from here traverses a suffix of that same stretch, so it reaches the
    // end of input with the raw tail as its head text; reproduce that
    // outcome directly instead of re-walking the tail per head.
    fn try_wikidot_dead_tail_head(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
        parse_arguments: WikidotHeadArgumentsFn,
    ) -> Result<Option<(Arguments<'t>, BlockBodyStart)>, ParseError> {
        let key = self.wikidot_head_dead_key(block_rule.kind, in_head);
        let Some(dead_from) = self.wikidot_head_dead_tail(key) else {
            return Ok(None);
        };
        if self.current().span_start() < dead_from
            || self.current().token == Token::InputEnd
        {
            return Ok(None);
        }
        let start = self.current();
        let control_start = self.wikidot_head_control_start();
        let start = if control_start < start.span_start() {
            let source = self.full_text().inner();
            crate::parsing::ExtractedToken::new(
                start.token,
                &source[control_start..start.span_end()],
                control_start..start.span_end(),
            )
        } else {
            start.clone()
        };
        let last = self.remaining().len() - 1;
        self.step_to_remaining(last);
        let span = start.span_start()..self.current().span_start();
        if block_rule.kind != BlockKind::Div
            && block_rule.kind != BlockKind::Code
            && block_rule.kind != BlockKind::Date
            && block_rule.kind != BlockKind::Image
            && block_rule.kind != BlockKind::Tab
            && block_rule.kind != BlockKind::TabView
            && span.end > span.start
            && span.end - span.start == 1
            && self
                .full_text()
                .inner()
                .as_bytes()
                .get(span.start)
                .is_some_and(|byte| {
                    matches!(
                        byte,
                        0x00..=0x08 | 0x0B..=0x0C | 0x0E..=0x1A | 0x1C..=0x1F
                    )
                })
        {
            return Err(self.make_err(ParseErrorKind::RuleFailed));
        }
        let head = CommentElidedText::new(self.full_text().inner(), span, Vec::new());
        let mut arguments =
            parse_arguments(&head, &|| Some(self.wikidot_attribute_tables()));
        wikidot_purify_head_footnote_attributes(&head, &[], &mut arguments);
        let body_start = self.get_head_block_with_body_start(block_rule, in_head)?;
        Ok(Some((arguments, body_start)))
    }

    fn get_head_map_with_body_start_wikidot_custom(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
        parse_arguments: WikidotHeadArgumentsFn,
        same_line: bool,
    ) -> Result<(Arguments<'t>, BlockBodyStart), ParseError> {
        if !self.settings().layout.legacy() {
            return self.get_head_map_with_body_start(block_rule, in_head);
        }

        let (arguments, right_block_consumed) = if in_head {
            if !same_line
                && block_rule.kind != BlockKind::Code
                && wikidot_head_scan(block_rule) == WikidotHeadScan::EndsAtSingleBracket
                && let Some(outcome) =
                    self.try_wikidot_dead_tail_head(block_rule, in_head, parse_arguments)?
            {
                return Ok(outcome);
            }
            let mut head_tokens = std::iter::once(self.current())
                .chain(self.remaining())
                .take_while(|token| {
                    !matches!(token.token, Token::RightBlock | Token::InputEnd)
                });
            let head_has_comment = head_tokens
                .clone()
                .any(|token| token.token == Token::LeftComment);
            let head_has_non_authored_input = head_tokens.any(|token| {
                matches!(
                    token.token,
                    Token::GeneratedPageLink
                        | Token::GeneratedTagLinks
                        | Token::RuntimeText
                )
            });
            let raw_head = block_rule.kind == BlockKind::Code;
            let scan = wikidot_head_scan(block_rule);
            if !raw_head
                && head_has_comment
                && !head_has_non_authored_input
                && scan == WikidotHeadScan::Plain
            {
                let closes = [
                    ParseCondition::current(Token::RightBlock),
                    ParseCondition::current(Token::RightLink),
                    ParseCondition::current(Token::LineBreak),
                    ParseCondition::current(Token::ParagraphBreak),
                ];
                let closes: &[ParseCondition] =
                    if same_line { &closes } else { &closes[..2] };
                let (head, last) =
                    collect_comment_elided_keep(self, closes, &[], None, None)?;
                if last.token == Token::RightLink {
                    self.note_fused_name_residual(last.span_end());
                }
                if same_line
                    && matches!(last.token, Token::LineBreak | Token::ParagraphBreak)
                {
                    return Err(self.make_err(ParseErrorKind::BlockMalformedArguments));
                }
                (
                    parse_arguments(&head, &|| Some(self.wikidot_attribute_tables())),
                    true,
                )
            } else {
                let start = self.current();
                let walk_entry_pos = start.span_start();
                let walk_dead_key = self.wikidot_head_dead_key(block_rule.kind, in_head);
                let control_start = self.wikidot_head_control_start();
                let start = if control_start < start.span_start() {
                    let source = self.full_text().inner();
                    crate::parsing::ExtractedToken::new(
                        start.token,
                        &source[control_start..start.span_end()],
                        control_start..start.span_end(),
                    )
                } else {
                    start.clone()
                };
                let mut comments = Vec::new();
                let mut elisions = Vec::new();
                let mut footnote_elisions = Vec::new();
                let raw_head = block_rule.kind == BlockKind::Code;
                let scan = wikidot_head_scan(block_rule);
                let scan = if !same_line
                    && scan == WikidotHeadScan::LineEndGreedy
                    && !wikidot_line_greedy_head_is_usable(self)
                {
                    WikidotHeadScan::Plain
                } else {
                    scan
                };
                let mut in_quote = false;
                let mut head_terminated = false;
                let mut raw_consumed = false;
                loop {
                    let current = self.current();
                    if current.token == Token::InputEnd {
                        break;
                    }

                    if !raw_head && consume_wikidot_head_raw(self)? {
                        raw_consumed = true;
                        continue;
                    }

                    if !same_line {
                        match scan {
                            WikidotHeadScan::LineEndGreedy => match current.token {
                                Token::LeftComment => {
                                    let mut candidate = self.clone();
                                    if let Ok(range) =
                                        consume_valid_comment(&mut candidate)
                                    {
                                        comments.push(range);
                                        self.update(&candidate);
                                        continue;
                                    }
                                }
                                Token::RightBlock | Token::RightLink => {
                                    if !wikidot_head_terminator_ends_line(self) {
                                        self.step()?;
                                        continue;
                                    }
                                    while matches!(
                                        self.look_ahead(0).map(|token| token.token),
                                        Some(
                                            Token::RightBracket
                                                | Token::RightBlock
                                                | Token::RightLink
                                        )
                                    ) {
                                        self.step()?;
                                    }
                                    break;
                                }
                                _ => {}
                            },
                            WikidotHeadScan::QuotedValuesAreLiteral => {
                                match current.token {
                                    Token::LineBreak
                                        if block_rule.kind
                                            == BlockKind::TableOfContents =>
                                    {
                                        return Err(
                                            self.make_err(ParseErrorKind::RuleFailed)
                                        );
                                    }
                                    Token::LeftComment => {
                                        let mut candidate = self.clone();
                                        if let Ok(range) =
                                            consume_valid_comment(&mut candidate)
                                        {
                                            comments.push(range);
                                            self.update(&candidate);
                                            continue;
                                        }
                                    }
                                    Token::DoubleQuote
                                        if block_rule.kind == BlockKind::Table =>
                                    {
                                        if in_quote {
                                            self.step()?;
                                            if self.current().token == Token::DoubleQuote
                                            {
                                                self.step()?;
                                            }
                                            in_quote = false;
                                        } else {
                                            in_quote = (0..)
                                                .map_while(|offset| {
                                                    self.look_ahead(offset)
                                                })
                                                .any(|t| t.token == Token::DoubleQuote);
                                            self.step()?;
                                        }
                                        continue;
                                    }
                                    Token::DoubleQuote => {
                                        in_quote = !in_quote;
                                        self.step()?;
                                        continue;
                                    }
                                    Token::RightBlock | Token::RightLink
                                        if (block_rule.kind == BlockKind::Module
                                            && !wikidot_module_head_terminator_ends_line(
                                                self,
                                            ))
                                            || (block_rule.kind != BlockKind::Module
                                                && in_quote
                                                && !(block_rule.kind
                                                    == BlockKind::Table
                                                    && crate::parsing::wikidot_block_shapes::wikidot_row_head_follows(
                                                        self.full_text().inner(),
                                                        self.current().span_end(),
                                                    ))) =>
                                    {
                                        self.step()?;
                                        continue;
                                    }
                                    Token::LineBreak | Token::ParagraphBreak
                                        if in_quote =>
                                    {
                                        self.step()?;
                                        continue;
                                    }
                                    Token::RightBlock | Token::RightLink
                                        if block_rule.kind == BlockKind::Module
                                            && wikidot_head_terminator_ends_line(
                                                self,
                                            ) =>
                                    {
                                        break;
                                    }
                                    Token::RightBlock | Token::RightLink => break,
                                    _ => {}
                                }
                            }
                            WikidotHeadScan::EndsAtSingleBracket => match current.token {
                                Token::LeftComment => {
                                    let mut candidate = self.clone();
                                    if let Ok(range) =
                                        consume_valid_comment(&mut candidate)
                                    {
                                        comments.push(range);
                                        self.update(&candidate);
                                        continue;
                                    }
                                }
                                Token::RightBlock
                                | Token::RightLink
                                | Token::RightBracket => break,
                                _ => {}
                            },
                            WikidotHeadScan::Plain => match current.token {
                                Token::RightBlock | Token::RightLink => break,
                                _ => {}
                            },
                            WikidotHeadScan::QuotedLinksPass => match current.token {
                                Token::LeftComment => {
                                    let mut candidate = self.clone();
                                    if let Ok(range) =
                                        consume_valid_comment(&mut candidate)
                                    {
                                        comments.push(range);
                                        self.update(&candidate);
                                        continue;
                                    }
                                }
                                Token::DoubleQuote => in_quote = !in_quote,
                                Token::RightBlock => break,
                                Token::RightLink
                                    if !in_quote
                                        || wikidot_head_rejects_triple_close(
                                            self,
                                            start.span_start(),
                                        ) =>
                                {
                                    break;
                                }
                                _ => {}
                            },
                        }
                        if block_rule.kind == BlockKind::Image
                            && (wikidot_head_at_footnote(self)
                                || wikidot_head_at_user(self)
                                || wikidot_head_at_earlier_construct_for_image(self)
                                || self.at_body_end_boundary()
                                || wikidot_image_head_at_enclosing_inline_close(self))
                        {
                            return Err(self.make_err(ParseErrorKind::RuleFailed));
                        }
                        if current.token == Token::LeftBlock
                            && let Some((range, head_closed)) =
                                if block_rule.kind == BlockKind::Collapsible {
                                    self.try_consume_collapsible_head_size()?
                                } else {
                                    None
                                }
                        {
                            elisions.push(range.clone());
                            footnote_elisions.push(range);
                            if head_closed {
                                head_terminated = true;
                                break;
                            }
                            continue;
                        }
                        if current.token == Token::LeftBlock
                            && let Some((range, head_closed)) =
                                self.try_consume_collapsible_head_footnote()?
                        {
                            elisions.push(range.clone());
                            footnote_elisions.push(range);
                            if head_closed {
                                head_terminated = true;
                                break;
                            }
                            continue;
                        }
                        if !raw_head
                            && current.token == Token::LeftBlock
                            && let Some(segment) = consume_iftags_segment(self)?
                        {
                            elisions.extend(segment.elisions());
                            continue;
                        }
                        if !raw_head
                            && current.token == Token::LeftBlock
                            && let Some(fused_elisions) =
                                self.try_consume_fused_iftags_head_segment()?
                        {
                            elisions.extend(fused_elisions);
                            head_terminated = true;
                            break;
                        }
                        self.step()?;
                        continue;
                    }

                    if current.token == Token::RightLink {
                        break;
                    }
                    if current.token == Token::RightBlock {
                        break;
                    }
                    if matches!(current.token, Token::LineBreak | Token::ParagraphBreak) {
                        break;
                    }
                    if block_rule.kind == BlockKind::Image
                        && (wikidot_head_at_footnote(self)
                            || wikidot_head_at_user(self)
                            || wikidot_head_at_earlier_construct_for_image(self)
                            || self.at_body_end_boundary()
                            || wikidot_image_head_at_enclosing_inline_close(self))
                    {
                        return Err(self.make_err(ParseErrorKind::RuleFailed));
                    }
                    if current.token == Token::LeftBlock
                        && let Some((range, head_closed)) =
                            self.try_consume_collapsible_head_footnote()?
                    {
                        elisions.push(range.clone());
                        footnote_elisions.push(range);
                        if head_closed {
                            head_terminated = true;
                            break;
                        }
                        continue;
                    }
                    if !raw_head
                        && current.token == Token::LeftBlock
                        && let Some(segment) = consume_iftags_segment(self)?
                    {
                        elisions.extend(segment.elisions());
                        continue;
                    }
                    if !raw_head
                        && current.token == Token::LeftBlock
                        && let Some(fused_elisions) =
                            self.try_consume_fused_iftags_head_segment()?
                    {
                        elisions.extend(fused_elisions);
                        head_terminated = true;
                        break;
                    }
                    self.step()?;
                }
                if !same_line
                    && !raw_head
                    && scan == WikidotHeadScan::EndsAtSingleBracket
                    && !head_terminated
                    && self.current().token == Token::InputEnd
                    && comments.is_empty()
                    && elisions.is_empty()
                    && footnote_elisions.is_empty()
                    && !raw_consumed
                {
                    self.record_wikidot_head_dead_tail(walk_dead_key, walk_entry_pos);
                }
                let span = start.span_start()..self.current().span_start();
                let begins_with_control = start.span_start()
                    < self.current().span_start()
                    && self
                        .full_text()
                        .inner()
                        .as_bytes()
                        .get(start.span_start())
                        .is_some_and(|byte| {
                            matches!(
                                byte,
                                0x00..=0x08 | 0x0B..=0x0C | 0x0E..=0x1A | 0x1C..=0x1F
                            )
                        });
                let head_begins_with_close =
                    matches!(start.token, Token::RightBlock | Token::RightLink);
                if !same_line
                    && scan == WikidotHeadScan::LineEndGreedy
                    && head_begins_with_close
                    && !begins_with_control
                    && !span.is_empty()
                {
                    return Err(self.make_err(ParseErrorKind::BlockMalformedArguments));
                }
                // Live's per-kind opener regexes need something after the
                // whitespace separator: a head that is exactly one discarded
                // control fails the opener for most kinds (a doubled control
                // still forms it).
                if !same_line
                    && block_rule.kind != BlockKind::Div
                    && block_rule.kind != BlockKind::Code
                    && block_rule.kind != BlockKind::Date
                    && block_rule.kind != BlockKind::Image
                    && block_rule.kind != BlockKind::Tab
                    && block_rule.kind != BlockKind::TabView
                    && span.end > span.start
                    && span.end - span.start == 1
                    && self
                        .full_text()
                        .inner()
                        .as_bytes()
                        .get(span.start)
                        .is_some_and(|byte| {
                            matches!(
                                byte,
                                0x00..=0x08 | 0x0B..=0x0C | 0x0E..=0x1A | 0x1C..=0x1F
                            )
                        })
                {
                    return Err(self.make_err(ParseErrorKind::RuleFailed));
                }
                let head =
                    CommentElidedText::new(self.full_text().inner(), span, comments)
                        .with_segments(elisions);
                let line_end_greedy_extra_close = !same_line
                    && (scan == WikidotHeadScan::LineEndGreedy
                        || (block_rule.kind == BlockKind::Module
                            && wikidot_head_terminator_ends_line(self)))
                    && matches!(
                        self.current().token,
                        Token::RightBracket | Token::RightLink
                    );
                let raw_code_split_close = raw_head
                    && !head_terminated
                    && self.current().token == Token::RightBracket
                    && self.full_text().inner()[self.current().span_start()..]
                        .starts_with("]]");
                let fused_close = head_terminated
                    || self.current().token == Token::RightLink
                    || line_end_greedy_extra_close
                    || raw_code_split_close;
                if fused_close && !head_terminated {
                    if raw_code_split_close {
                        self.step()?;
                        self.step()?;
                    } else {
                        if !line_end_greedy_extra_close {
                            self.note_fused_name_residual(self.current().span_end());
                        }
                        self.step()?;
                    }
                }
                let mut arguments =
                    parse_arguments(&head, &|| Some(self.wikidot_attribute_tables()));
                wikidot_purify_head_footnote_attributes(
                    &head,
                    &footnote_elisions,
                    &mut arguments,
                );
                (arguments, fused_close)
            }
        } else {
            (Arguments::new_case_sensitive(), false)
        };
        let body_start = self.get_head_block_with_body_start(
            block_rule,
            in_head && !right_block_consumed,
        )?;
        Ok((arguments, body_start))
    }

    fn try_consume_fused_iftags_head_segment(
        &mut self,
    ) -> Result<Option<Vec<std::ops::Range<usize>>>, ParseError> {
        if self.current().token != Token::LeftBlock {
            return Ok(None);
        }
        let Some(segment) = iftags_segment_fused(self) else {
            return Ok(None);
        };
        if !segment.fused_closer {
            return Ok(None);
        }
        let mut probe = self.clone();
        while probe.current().span_start() < segment.range.end
            && probe.current().token != Token::InputEnd
        {
            probe.step()?;
        }
        if probe.current().token != Token::RightBracket
            || probe.current().span_start() != segment.range.end + 1
        {
            return Ok(None);
        }
        let close_end = probe.current().span_end();
        let consumed = consume_iftags_segment_fused(self)?;
        debug_assert!(consumed.is_some());
        self.step()?;
        let mut elisions = segment.elisions();
        elisions.push(segment.range.end..close_end);
        Ok(Some(elisions))
    }

    fn try_consume_collapsible_head_footnote(
        &mut self,
    ) -> Result<Option<(std::ops::Range<usize>, bool)>, ParseError> {
        if self.current().token != Token::LeftBlock {
            return Ok(None);
        }
        let start = self.current().span_start();
        let mut probe = self.clone();
        probe.get_optional_space()?;
        let Ok(BlockHeadName { name, in_head, .. }) = probe.get_block_name(false) else {
            return Ok(None);
        };
        if !name.eq_ignore_ascii_case("footnote") {
            return Ok(None);
        }
        let before = self.footnote_count();
        probe.set_block(&super::blocks::BLOCK_FOOTNOTE);
        let parsed = super::blocks::parse_footnote_ref(
            &mut probe, "footnote", start, false, false, in_head,
        );
        let parsed = match parsed {
            Ok(parsed) if self.footnote_count() != before => parsed,
            _ => {
                self.truncate_footnotes(before);
                return Ok(None);
            }
        };
        let fused = matches!(
            &parsed.item,
            Elements::Multiple(elements)
                if matches!(elements.last(), Some(Element::Text(text)) if text.as_ref() == "]")
        );
        self.update(&probe);
        let head_closed = fused && self.current().token == Token::RightBracket;
        if head_closed {
            self.step()?;
        }
        Ok(Some((start..self.current().span_start(), head_closed)))
    }

    fn try_consume_collapsible_head_size(
        &mut self,
    ) -> Result<Option<(std::ops::Range<usize>, bool)>, ParseError> {
        if self.current().token != Token::LeftBlock {
            return Ok(None);
        }
        let start = self.current().span_start();
        let scan = self.wikidot_size_opener_scan(start);
        if !scan.valid() || scan.demoted() {
            return Ok(None);
        }
        let Some(end) = scan.block_end() else {
            return Ok(None);
        };
        let source = self.full_text().inner();
        if end <= start || end > source.len() || source[start..end].contains("\"]]") {
            return Ok(None);
        }
        let mut probe = self.clone();
        while probe.current().span_start() < end
            && probe.current().token != Token::InputEnd
        {
            if probe.current().span_end() > end {
                break;
            }
            probe.step()?;
        }
        if probe.current().token == Token::InputEnd {
            return Ok(None);
        }
        let mut head_closed = false;
        if probe.current().span_start() < end && probe.current().span_end() > end {
            let remaining = probe.current().span_end() - end;
            if remaining == 1 && probe.current().token == Token::RightLink {
                probe.step()?;
                if probe.current().token == Token::RightBracket {
                    probe.step()?;
                    head_closed = true;
                }
            } else {
                return Ok(None);
            }
        }
        self.update(&probe);
        Ok(Some((start..end, head_closed)))
    }

    pub fn get_head_name_map(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(Cow<'t, str>, Arguments<'t>), ParseError> {
        if !in_head {
            return Err(self.make_err(ParseErrorKind::BlockMissingName));
        }

        let missing_name = ParseErrorKind::ModuleMissingName;
        let (subname, in_head) = self.get_head_word(missing_name)?;

        let (arguments, _) = self.get_head_map_with_body_start(block_rule, in_head)?;

        Ok((subname, arguments))
    }

    pub(crate) fn get_head_name_map_with_body_start(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(&'t str, Arguments<'t>, BlockBodyStart), ParseError> {
        if !in_head {
            return Err(self.make_err(ParseErrorKind::BlockMissingName));
        }

        let missing_name = ParseErrorKind::ModuleMissingName;
        let (subname, in_head) = self.get_head_word_raw(missing_name)?;

        let (arguments, body_start) =
            self.get_head_map_with_body_start(block_rule, in_head)?;

        Ok((subname, arguments, body_start))
    }

    pub fn get_head_name_map_wikidot_same_line_attrs(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(Cow<'t, str>, Arguments<'t>), ParseError> {
        if !self.settings().layout.legacy() {
            return self.get_head_name_map(block_rule, in_head);
        }
        if !in_head {
            return Err(self.make_err(ParseErrorKind::BlockMissingName));
        }

        let missing_name = ParseErrorKind::ModuleMissingName;
        if !self.head_starts_with_discarded_control() {
            self.skip_head_discarded_controls()?;
        }
        let checkpoint = self.clone();
        let start_offset = self.current().span_start();
        let (mut subname, mut in_head) = self.get_head_word(missing_name)?;
        let mut formfeed_separator = false;
        if let Some((split, separator)) = subname
            .char_indices()
            .find(|(_, character)| matches!(*character, '\u{000B}' | '\u{000C}'))
        {
            let split_offset = start_offset + split;
            let source = self.full_text().inner();
            if let Some(prefix) = source
                .get(start_offset..split_offset)
                .filter(|prefix| !prefix.is_empty() && *prefix == &subname[..split])
            {
                self.update(&checkpoint);
                while self.current().span_start() < split_offset {
                    self.step()?;
                }
                subname = Cow::Borrowed(prefix);
                in_head = true;
                formfeed_separator = separator == '\u{000C}';
            }
        }
        if !in_head {
            return Ok((subname, Arguments::default()));
        }
        while matches!(
            self.current().token,
            Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
        ) || (!formfeed_separator
            && self.current().token == Token::DiscardedControl
            && matches!(self.current_slice(), "\u{000b}" | "\u{000c}"))
        {
            self.step()?;
        }
        if self.current().token == Token::RightBlock {
            self.step()?;
            return Ok((subname, Arguments::default()));
        }
        let (arguments, _) = self.get_head_map_with_body_start_wikidot_custom(
            block_rule,
            true,
            parse_wikidot_date_attribute_field,
            true,
        )?;
        let arguments = if formfeed_separator {
            Arguments::default()
        } else {
            arguments
        };
        Ok((subname, arguments))
    }

    pub(crate) fn get_head_field_map_wikidot(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(CommentElidedText<'t>, Arguments<'t>), ParseError> {
        debug_assert!(self.settings().layout.legacy());
        if !in_head {
            return Err(self.make_err(ParseErrorKind::BlockMissingName));
        }

        let mut seen_vertical_control = false;
        loop {
            if self.at_wikidot_vertical_control_remainder() {
                self.step()?;
                seen_vertical_control = true;
            } else if seen_vertical_control && self.current().token == Token::Whitespace {
                self.step()?;
            } else {
                break;
            }
        }

        let closes = [
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::RightBlock),
        ];
        let invalids = [
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
        ];
        let mut field_scan = self.clone();
        let (field, last) = collect_comment_elided_keep(
            self,
            &closes,
            &invalids,
            Some(ParseErrorKind::recoverable_local_failure()),
            None,
        )?;
        let field_start = field_scan.current().span_start();
        let field_end = self.current().span_start();
        if block_rule.kind == BlockKind::Image
            && (self.full_text().inner()[field_start..field_end].contains("[[")
                || self.full_text().inner()[field_start..field_end].contains("(("))
        {
            while field_scan.current().span_start() < field_end {
                if field_scan.current().token == Token::LeftComment {
                    let mut candidate = field_scan.clone();
                    if consume_valid_comment(&mut candidate).is_ok() {
                        field_scan.update(&candidate);
                        continue;
                    }
                }
                if wikidot_head_at_user(&field_scan) {
                    return Err(self.make_err(ParseErrorKind::RuleFailed));
                }
                if wikidot_head_at_earlier_construct_for_image(&field_scan) {
                    return Err(self.make_err(ParseErrorKind::RuleFailed));
                }
                field_scan.step()?;
            }
        }
        let head_ended = matches!(last.token, Token::RightBlock | Token::RightBracket);
        let arguments = self.get_head_map_wikidot(block_rule, !head_ended)?;
        Ok((field, arguments))
    }

    pub(crate) fn get_head_field_map(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(Cow<'t, str>, Arguments<'t>), ParseError> {
        if !in_head {
            return Err(self.make_err(ParseErrorKind::BlockMissingName));
        }

        while self.current().token == Token::LeftComment {
            let mut probe = self.clone();
            if consume_valid_comment(&mut probe).is_err() {
                break;
            }
            self.update(&probe);
            if self.current().token == Token::Whitespace {
                self.step()?;
            }
        }

        let end_conditions = [
            ParseCondition::current(Token::Whitespace),
            ParseCondition::current(Token::LineBreak),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::RightBlock),
        ];
        let rule = self.rule();
        let fused_name_close = self.head_had_segment();
        let (field, last) = collect_text_resolved_fused(
            self,
            rule,
            &end_conditions,
            &[],
            Some(ParseErrorKind::BlockMissingName),
            fused_name_close,
        )?;
        let (arguments, _) = self.get_head_map_with_body_start(
            block_rule,
            !matches!(last.token, Token::RightBlock | Token::RightLink),
        )?;
        Ok((field, arguments))
    }

    pub fn get_head_value_resolved<F, T>(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
        convert: F,
    ) -> Result<T, ParseError>
    where
        F: FnOnce(&Self, Option<Cow<'t, str>>) -> Result<T, ParseError>,
    {
        self.get_head_value_resolved_with_body_start(block_rule, in_head, convert)
            .map(|(value, _)| value)
    }

    pub fn get_head_value_resolved_multiline<F, T>(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
        convert: F,
    ) -> Result<T, ParseError>
    where
        F: FnOnce(&Self, Option<Cow<'t, str>>) -> Result<T, ParseError>,
    {
        self.get_head_value_resolved_impl(
            block_rule,
            in_head,
            convert,
            HeadBreakPolicy::AllowLine,
        )
        .map(|(value, _)| value)
    }

    pub(crate) fn get_head_value_resolved_spanning_breaks<F, T>(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
        convert: F,
    ) -> Result<T, ParseError>
    where
        F: FnOnce(&Self, Option<Cow<'t, str>>) -> Result<T, ParseError>,
    {
        self.get_head_value_resolved_impl(
            block_rule,
            in_head,
            convert,
            HeadBreakPolicy::AllowAll,
        )
        .map(|(value, _)| value)
    }

    pub(crate) fn get_head_value_resolved_with_body_start<F, T>(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
        convert: F,
    ) -> Result<(T, BlockBodyStart), ParseError>
    where
        F: FnOnce(&Self, Option<Cow<'t, str>>) -> Result<T, ParseError>,
    {
        self.get_head_value_resolved_impl(
            block_rule,
            in_head,
            convert,
            HeadBreakPolicy::Reject,
        )
    }

    fn get_head_value_resolved_impl<F, T>(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
        convert: F,
        break_policy: HeadBreakPolicy,
    ) -> Result<(T, BlockBodyStart), ParseError>
    where
        F: FnOnce(&Self, Option<Cow<'t, str>>) -> Result<T, ParseError>,
    {
        let argument = if in_head {
            let end_conditions = [
                ParseCondition::current(Token::RightBlock),
                ParseCondition::current(Token::RightLink),
            ];
            let mut reject_conditions = Vec::new();
            if break_policy != HeadBreakPolicy::AllowAll {
                reject_conditions.push(ParseCondition::current(Token::ParagraphBreak));
            }
            if break_policy == HeadBreakPolicy::Reject {
                reject_conditions.push(ParseCondition::current(Token::LineBreak));
            }
            let rule = self.rule();
            let fused_name_close = self.head_had_segment();
            let quoted_head =
                self.settings().layout.legacy() && block_rule.kind == BlockKind::Math;
            let ResolvedText {
                text: slice,
                last,
                had_segment: segment_consumed,
            } = if quoted_head {
                collect_text_resolved_fused_tracked_quoted(
                    self,
                    rule,
                    &end_conditions,
                    &reject_conditions,
                    Some(ParseErrorKind::BlockMalformedArguments),
                )?
            } else {
                collect_text_resolved_fused_tracked(
                    self,
                    rule,
                    &end_conditions,
                    &reject_conditions,
                    Some(ParseErrorKind::BlockMalformedArguments),
                )?
            };
            if last.token == Token::RightLink {
                if !(self.settings().layout.legacy()
                    && (fused_name_close
                        || segment_consumed
                        || block_rule.kind == BlockKind::User))
                {
                    return Err(self.make_err(ParseErrorKind::BlockMalformedArguments));
                }
                self.note_fused_name_residual(last.span_end());
            }

            Some(slice)
        } else {
            None
        };

        let value = convert(self, argument)?;
        let body_start = self.get_head_block_with_body_start(block_rule, false)?;
        Ok((value, body_start))
    }

    pub(crate) fn get_gate_head_with_body_start<F, T>(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
        reject_linebreaks: bool,
        convert: F,
    ) -> Result<(T, BlockBodyStart, GateHeadClose), ParseError>
    where
        F: FnOnce(&Self, Option<&'t str>) -> Result<T, ParseError>,
    {
        let (argument, close) = if in_head {
            let end_conditions = [
                ParseCondition::current(Token::RightBlock),
                ParseCondition::current(Token::RightLink),
            ];
            let reject_conditions = if reject_linebreaks {
                vec![
                    ParseCondition::current(Token::ParagraphBreak),
                    ParseCondition::current(Token::LineBreak),
                ]
            } else {
                Vec::new()
            };
            let rule = self.rule();
            let (slice, last) = collect_text_keep(
                self,
                rule,
                &end_conditions,
                &reject_conditions,
                Some(ParseErrorKind::BlockMalformedArguments),
            )?;
            match last.token {
                Token::RightLink => (Some(slice), GateHeadClose::Fused),
                _ => match slice.strip_suffix(']') {
                    Some(trimmed) => (Some(trimmed), GateHeadClose::Fused),
                    None => (Some(slice), GateHeadClose::Block),
                },
            }
        } else {
            (None, GateHeadClose::Block)
        };

        let value = convert(self, argument)?;

        let body_start = match close {
            GateHeadClose::Fused => BlockBodyStart::Inline,
            GateHeadClose::Block => {
                self.get_head_block_with_body_start(block_rule, false)?
            }
        };
        Ok((value, body_start, close))
    }

    pub(crate) fn wikidot_head_space_region(
        &self,
        opener_start: usize,
        flag_star: bool,
    ) -> WikidotHeadSpaceRegion {
        if flag_star {
            return WikidotHeadSpaceRegion::Other;
        }
        let source = self.full_text().inner();
        let bytes = source.as_bytes();
        let mut word_end = opener_start + 2;
        while let Some(&byte) = bytes.get(word_end) {
            if matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b']' | b'[') {
                break;
            }
            word_end += 1;
        }
        let mut probe = self.clone();
        let head_end = loop {
            match probe.current().token {
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => {
                    if probe.step().is_err() {
                        return WikidotHeadSpaceRegion::Other;
                    }
                }
                Token::LeftComment => {
                    let mut candidate = probe.clone();
                    if consume_valid_comment(&mut candidate).is_err() {
                        return WikidotHeadSpaceRegion::Other;
                    }
                    probe.update(&candidate);
                }
                Token::RightBlock => break probe.current().span_start(),
                _ => return WikidotHeadSpaceRegion::Other,
            }
        };
        if head_end < word_end {
            return WikidotHeadSpaceRegion::Other;
        }
        let mut region = String::new();
        let mut rest = &source[word_end..head_end];
        loop {
            match rest.find("[!--") {
                None => {
                    region.push_str(rest);
                    break;
                }
                Some(open) => {
                    region.push_str(&rest[..open]);
                    let after = &rest[open + 4..];
                    match after.find("--]") {
                        Some(close) => {
                            rest = &after[close + 3..];
                        }
                        None => return WikidotHeadSpaceRegion::Other,
                    }
                }
            }
        }
        if region == " " || region == "\n" {
            WikidotHeadSpaceRegion::SingleSeparator
        } else if !region.is_empty()
            && region
                .chars()
                .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
        {
            WikidotHeadSpaceRegion::WhitespaceOnly
        } else {
            WikidotHeadSpaceRegion::Other
        }
    }

    pub(crate) fn wikidot_head_region_is_empty(
        &self,
        opener_start: usize,
    ) -> Option<bool> {
        let source = self.full_text().inner();
        let bytes = source.as_bytes();
        let mut word_end = opener_start + 2;
        while matches!(bytes.get(word_end), Some(b' ' | b'\t')) {
            word_end += 1;
        }
        while let Some(&byte) = bytes.get(word_end) {
            if matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b']' | b'[') {
                break;
            }
            word_end += 1;
        }
        let mut probe = self.clone();
        let head_end = loop {
            match probe.current().token {
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak => {
                    if probe.step().is_err() {
                        return None;
                    }
                }
                Token::LeftComment => {
                    let mut candidate = probe.clone();
                    if consume_valid_comment(&mut candidate).is_err() {
                        return None;
                    }
                    probe.update(&candidate);
                }
                Token::RightBlock => break probe.current().span_start(),
                Token::RightLink
                | Token::LeftBlock
                | Token::LeftBlockStar
                | Token::LeftBlockEnd
                | Token::InputEnd => return None,
                _ => {
                    if probe.step().is_err() {
                        return None;
                    }
                }
            }
        };
        if head_end < word_end {
            return None;
        }
        let mut region = String::new();
        let mut rest = &source[word_end..head_end];
        loop {
            match rest.find("[!--") {
                None => {
                    region.push_str(rest);
                    break;
                }
                Some(open) => {
                    region.push_str(&rest[..open]);
                    let after = &rest[open + 4..];
                    let close = after.find("--]")?;
                    rest = &after[close + 3..];
                }
            }
        }
        Some(region.is_empty())
    }

    pub fn get_head_none(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<(), ParseError> {
        self.get_head_none_with_body_start(block_rule, in_head)
            .map(drop)
    }

    pub(crate) fn get_head_none_with_body_start(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<BlockBodyStart, ParseError> {
        self.get_optional_space()?;
        self.get_head_block_with_body_start(block_rule, in_head)
    }

    fn get_head_block_with_body_start(
        &mut self,
        block_rule: &BlockRule,
        in_head: bool,
    ) -> Result<BlockBodyStart, ParseError> {
        if in_head {
            self.get_token(Token::RightBlock, ParseErrorKind::BlockMissingCloseBrackets)?;
        }

        if block_rule.accepts_newlines_outside_body {
            if self.settings().layout.legacy() && block_rule.kind == BlockKind::Module {
                let mut probe = self.clone();
                while probe.current().token == Token::Whitespace {
                    probe.step()?;
                }
                if matches!(
                    probe.current().token,
                    Token::LineBreak | Token::ParagraphBreak
                ) {
                    self.update(&probe);
                    if self.current().token == Token::LineBreak {
                        self.step()?;
                    }
                    return Ok(BlockBodyStart::NextPhysicalLine);
                }
            }
            if self.current().token == Token::LineBreak {
                self.step()?;
                return Ok(BlockBodyStart::NextPhysicalLine);
            }
            if self.current().token == Token::ParagraphBreak {
                return Ok(BlockBodyStart::NextPhysicalLine);
            }
        }

        Ok(BlockBodyStart::Inline)
    }

    #[inline]
    pub fn set_block(&mut self, block_rule: &BlockRule) {
        self.set_rule(block_rule.rule());
    }
}

fn pop_trailing_line_break(elements: &mut Vec<Element<'_>>) {
    if matches!(
        elements.last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        elements.pop();
    }
}

fn hidden_body_iftags_end_in_comment(
    source: &str,
    designated: Option<usize>,
    at_designated: impl FnOnce(usize) -> bool,
) -> bool {
    designated.is_some_and(|offset| {
        at_designated(offset) && offset_inside_comment(source, offset)
    })
}

fn record_math_iftags_gate(
    head_start: usize,
    designated: usize,
    body_end: usize,
    end_span_end: Option<usize>,
    removals: &mut Vec<(usize, usize)>,
    gated: &mut Vec<(usize, usize)>,
) -> bool {
    if designated < body_end {
        if let Some(end_span_end) = end_span_end {
            removals.push((designated, end_span_end));
            gated.push((head_start, end_span_end));
        } else {
            gated.push((head_start, designated));
        }
        false
    } else {
        gated.push((head_start, designated));
        designated > body_end
    }
}

fn should_skip_blank_after_explicit_list<'r, 't>(
    parser: &Parser<'r, 't>,
    segments: &[Vec<Element<'_>>],
) -> bool {
    parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        )
        && parser.wikidot_current_break_spans_blank()
        && segments.last().is_some_and(|segment| {
            matches!(
                segment.last(),
                Some(Element::List {
                    wikidot_explicit_block: true,
                    ..
                })
            )
        })
        && parser.wikidot_next_line_opens_list_break_block()
        && !parser.body_end_boundary_accepts("iftags")
        && !parser.has_pending_iftags_end_ahead()
}

fn strip_leading_newline(text: &mut Cow<'_, str>) {
    if let Some(stripped) = text.strip_prefix('\n') {
        *text = Cow::Owned(stripped.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::ParseErrorKind;
    use crate::parsing::parser::wikidot_first_block_close_after_from_heads;
    use crate::parsing::rule::impls::block::blocks::{
        BLOCK_COLLAPSIBLE, BLOCK_DIV, BLOCK_IFTAGS,
    };
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn close_marker_search_matches_uncached_textual_scan() {
        let sources = [
            "[[note]]body[[/note]]",
            "[[note]]body[[/ NOTE]]",
            "[[note]]body[[/notex]]",
            "[[note]]body[!--[[/note]]--]",
            "[[note]]body[[/div]]",
            "[[div]][[/div]][[note]]",
            "[[note]]body [[/ note ]]",
            "[[note]]body",
            "[[/[[footnote]]",
            "[[/foot[[iftags -z]][[/iftags]]note]]",
            "\u{5b}\u{5b}/\u{65e5}]]",
        ];
        fn end_heads(source: &str) -> Vec<(usize, usize)> {
            let mut heads = Vec::new();
            let mut search = 0usize;
            while let Some(rel) = source.get(search..).and_then(|s| s.find("[[/")) {
                let close_start = search + rel;
                let name_start = close_start + 3;
                let name_end = source
                    .get(name_start..)
                    .map(|after_slash| {
                        name_start
                            + after_slash
                                .find(|c: char| c.is_whitespace() || c == ']')
                                .unwrap_or(after_slash.len())
                    })
                    .unwrap_or(name_start);
                heads.push((close_start, name_end));
                search = close_start + 3;
            }
            heads
        }

        for source in sources {
            let heads = end_heads(source);
            for start in 0..=source.len() {
                if !source.is_char_boundary(start) {
                    continue;
                }
                let mut slot = None;
                let found =
                    wikidot_first_block_close_after_from_heads(&heads, &mut slot, start);
                assert_eq!(
                    found,
                    source[start..].find("[[/").map(|offset| start + offset),
                    "{source:?} @{start}",
                );
            }
        }
    }

    #[test]
    fn end_head_requirement_whitelist_excludes_boundary_closed_blocks() {
        use crate::parsing::rule::impls::block::blocks::{BLOCK_LI, BLOCK_TAB};

        assert!(super::wikidot_body_requires_end_head(&BLOCK_DIV));
        assert!(super::wikidot_body_requires_end_head(&BLOCK_COLLAPSIBLE));
        assert!(!super::wikidot_body_requires_end_head(&BLOCK_TAB));
        assert!(!super::wikidot_body_requires_end_head(&BLOCK_LI));
    }

    #[test]
    fn repeated_unclosed_embedvideo_scan_stays_bounded() {
        use crate::parsing::rule::impls::block::RULE_BLOCK;

        let source = "[[embedvideo]]\nX\n".repeat(128);
        let tokenization = crate::tokenize(&source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);

        while parser.current().token != Token::InputEnd {
            if parser.current().token == Token::LeftBlock {
                let _ = RULE_BLOCK.try_consume(&mut parser);
            }
            parser.step().expect("input end remains available");
        }

        assert!(
            parser.block_end_scan_token_visits() <= tokenization.tokens().len() * 2,
            "visited {} tokens for {} input tokens",
            parser.block_end_scan_token_visits(),
            tokenization.tokens().len(),
        );
    }

    #[test]
    fn wikidot_attribute_offsets_preserve_multibyte_malformed_recovery() {
        let mut arguments = parse_wikidot_attributes("a=\"éb=\"value\"");
        assert_eq!(arguments.get("a").as_deref(), Some(""));
        assert_eq!(arguments.get("b").as_deref(), Some("value"));
        assert!(
            arguments.is_empty(),
            "unexpected recovered keys: {arguments:?}"
        );
    }

    #[test]
    fn wikidot_attribute_key_starts_after_the_last_comment_byte() {
        let source = "prefix [!--drop--] class=\"日本語\"";
        let comment_start = source.find("[!--").unwrap();
        let comment_end = source.find("--]").unwrap() + 3;
        let comment_ranges: Vec<_> =
            std::iter::once(comment_start..comment_end).collect();
        let field = CommentElidedText::new(source, 0..source.len(), comment_ranges);
        let mut arguments = parse_wikidot_attribute_field(&field, &|| None);

        assert_eq!(arguments.get("class").as_deref(), Some("日本語"));
        assert!(
            arguments.is_empty(),
            "comment bytes leaked into a key: {arguments:?}"
        );
    }

    #[test]
    fn wikidot_attribute_key_trims_owned_elided_fragment() {
        let source = "xx  class =\"value\"";
        let field = CommentElidedText::new(source, 0..source.len(), Vec::new())
            .with_segments(std::iter::once(0..2).collect());
        let mut arguments = parse_wikidot_attribute_field(&field, &|| None);

        assert_eq!(arguments.get("class").as_deref(), Some("value"));
        assert!(
            arguments.is_empty(),
            "untrimmed owned bytes leaked into a key: {arguments:?}"
        );
    }

    #[test]
    fn wikijump_block_head_rejects_invalid_argument_key_token() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for input in [
            "[[collapsible @=\"value\"]]body[[/collapsible]]",
            "[[collapsible =\"value\"]]body[[/collapsible]]",
        ] {
            let tokenization = crate::tokenize(input);
            let (_, errors) = crate::parse(&tokenization, &page_info, &settings).into();

            assert!(
                errors
                    .iter()
                    .any(|error| error.kind() == ParseErrorKind::BlockMalformedArguments),
                "{input} should report BlockMalformedArguments: {errors:?}",
            );
        }
    }

    #[test]
    fn block_head_allows_line_break_before_argument() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[div\nclass=\"value\"]]\nbody\n[[/div]]");
        let (_, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn wikidot_math_window_start_splits_multibyte_character() {
        let mut source = String::from("[[div]]\n");
        source.push_str(&"\u{2014}".repeat(20));
        source.push_str(&"b".repeat(16340));
        source.push_str("\n[[/div]]");
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let closer_char = source.rfind("[[/div]]").expect("div closer");
        let closer_start = source[..closer_char].len();
        assert!(
            !source.is_char_boundary(closer_start - 16384),
            "fixture must split a multibyte character at the window edge"
        );
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(tree.content_segments().count() > 0);
    }

    #[test]
    fn native_quote_close_scan_caches_every_traversed_line_start() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input = (0..256)
            .map(|index| {
                if index == 255 {
                    format!("> body-{index}")
                } else {
                    format!("> body-{index}\n")
                }
            })
            .collect::<String>();
        let tokenization = crate::tokenize(&input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("first quote should follow input start");

        assert!(!parser.has_native_blockquote_body_end(&BLOCK_COLLAPSIBLE, 1));
        let first_scan_visits = parser.quote_scan_token_visits();
        assert!(first_scan_visits > 0);
        assert!(first_scan_visits <= tokenization.tokens().len() * 2);

        loop {
            if parser.current().token == Token::InputEnd {
                break;
            }
            assert_eq!(parser.current().token, Token::Quote);
            assert!(!parser.has_native_blockquote_body_end(&BLOCK_COLLAPSIBLE, 1));
            assert_eq!(parser.quote_scan_token_visits(), first_scan_visits);

            while !matches!(parser.current().token, Token::LineBreak | Token::InputEnd) {
                parser.step().expect("input end must remain available");
            }
            if parser.current().token == Token::LineBreak {
                parser.step().expect("next line or input end must exist");
            }
        }
    }

    #[test]
    fn quote_scan_operation_count_scales_with_input_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for line_count in [32, 64, 128, 256, 512] {
            let input = (0..line_count)
                .map(|index| format!("> body-{index}\n"))
                .collect::<String>();
            let tokenization = crate::tokenize(&input);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser
                .step()
                .expect("first quote should follow input start");

            assert!(!parser.has_native_blockquote_body_end(&BLOCK_COLLAPSIBLE, 1));
            assert!(
                parser.quote_scan_token_visits() <= tokenization.tokens().len() * 2,
                "{line_count} lines visited {} tokens for {} input tokens",
                parser.quote_scan_token_visits(),
                tokenization.tokens().len(),
            );
        }
    }

    #[test]
    fn two_block_end_scan_operation_count_scales_with_input_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for depth in [32, 64, 128, 256, 512] {
            let input = format!(
                "{}hidden\n[[/iftags]]",
                "[[iftags +missing]]\n".repeat(depth),
            );
            let tokenization = crate::tokenize(&input);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().expect("the first nested opener should exist");
            assert!(!parser.has_two_body_end_blocks(&BLOCK_IFTAGS));
            assert!(
                parser.block_end_scan_token_visits() <= tokenization.tokens().len(),
                "{depth} nested openers visited {} tokens for {} input tokens",
                parser.block_end_scan_token_visits(),
                tokenization.tokens().len(),
            );
        }
    }

    #[test]
    fn body_end_scan_operation_count_reuses_unmatched_suffixes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let input = "[[div]]\n".repeat(512);
        let tokenization = crate::tokenize(&input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);

        while parser.current().token != Token::InputEnd {
            if parser.current().token == Token::LeftBlock {
                assert!(!parser.has_body_end_block(&BLOCK_DIV));
            }
            parser.step().expect("input end must remain available");
        }

        assert!(
            parser.block_end_scan_token_visits() <= tokenization.tokens().len() * 2,
            "visited {} tokens for {} input tokens",
            parser.block_end_scan_token_visits(),
            tokenization.tokens().len(),
        );
    }

    #[test]
    fn segment_scan_operation_count_scales_with_input_tokens() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for repeat in [32, 64, 128, 256, 512] {
            for input in [
                "[[iftags -zzz]]body[[/iftags]] ".repeat(repeat),
                "[[x]] ".repeat(repeat),
            ] {
                let tokenization = crate::tokenize(&input);
                let mut parser = Parser::new(&tokenization, &page_info, &settings);
                crate::parsing::collect::reset_segment_scan_token_visits();

                while parser.current().token != Token::InputEnd {
                    if parser.current().token == Token::LeftBlock {
                        let _ = crate::parsing::collect::iftags_segment(&parser);
                    }
                    parser.step().expect("input end must remain available");
                }

                assert!(
                    crate::parsing::collect::segment_scan_token_visits()
                        <= tokenization.tokens().len() * 4,
                    "{repeat} repeats visited {} tokens for {} input tokens",
                    crate::parsing::collect::segment_scan_token_visits(),
                    tokenization.tokens().len(),
                );
            }
        }
    }

    #[test]
    fn block_end_scan_propagates_cached_suffix_outcomes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("prefix suffix");

        let mut suffix = Parser::new(&tokenization, &page_info, &settings);
        suffix.step_n(3).expect("suffix token should exist");
        assert_eq!(suffix.current_slice(), "suffix");
        assert!(!suffix.has_body_end_block(&BLOCK_DIV));

        let mut prefix = Parser::new(&tokenization, &page_info, &settings);
        prefix.step().expect("prefix token should exist");
        assert_eq!(prefix.current_slice(), "prefix");
        assert!(!prefix.has_body_end_block(&BLOCK_DIV));
        assert_eq!(
            prefix.block_end_scan_outcome((
                BLOCK_DIV.name,
                prefix.current().span_start(),
                true
            )),
            Some(false),
        );
    }

    #[test]
    fn block_end_scan_cache_keeps_hidden_body_context_separate() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[/div_]]");

        let normal_first = Parser::new(&tokenization, &page_info, &settings);
        assert!(!normal_first.has_body_end_block(&BLOCK_DIV));

        let mut hidden_after_normal = normal_first.clone();
        hidden_after_normal.set_discarding_hidden_body(true);
        assert!(
            hidden_after_normal.has_body_end_block(&BLOCK_DIV),
            "normal-body result poisoned hidden-body close recognition"
        );

        let mut hidden_first = Parser::new(&tokenization, &page_info, &settings);
        hidden_first.set_discarding_hidden_body(true);
        assert!(hidden_first.has_body_end_block(&BLOCK_DIV));

        let mut normal_after_hidden = hidden_first.clone();
        normal_after_hidden.set_discarding_hidden_body(false);
        assert!(
            !normal_after_hidden.has_body_end_block(&BLOCK_DIV),
            "hidden-body result poisoned normal-body close recognition"
        );
    }

    #[test]
    fn block_end_scan_cache_keeps_center_body_context_separate() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[/=]]");

        let normal_first = Parser::new(&tokenization, &page_info, &settings);
        assert!(!normal_first.has_body_end_block(&BLOCK_COLLAPSIBLE));

        let mut centered_after_normal = normal_first.clone();
        centered_after_normal.enter_wikidot_center_body();
        assert!(
            centered_after_normal.has_body_end_block(&BLOCK_COLLAPSIBLE),
            "normal-body result poisoned centered collapsible close recognition"
        );

        let mut centered_first = Parser::new(&tokenization, &page_info, &settings);
        centered_first.enter_wikidot_center_body();
        assert!(centered_first.has_body_end_block(&BLOCK_COLLAPSIBLE));

        let mut normal_after_centered = centered_first.clone();
        normal_after_centered.leave_wikidot_center_body();
        assert!(
            !normal_after_centered.has_body_end_block(&BLOCK_COLLAPSIBLE),
            "center-body result poisoned normal collapsible close recognition"
        );
    }

    #[test]
    fn two_block_end_scan_reuses_cached_suffix_outcomes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let input =
            format!("{}hidden\n[[/iftags]]", "[[iftags +missing]]\n".repeat(256),);
        let tokenization = crate::tokenize(&input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("the first nested opener should exist");

        assert!(!parser.has_two_body_end_blocks(&BLOCK_IFTAGS));
        let first_scan_visits = parser.block_end_scan_token_visits();
        assert!(first_scan_visits > 0);
        assert!(first_scan_visits <= tokenization.tokens().len());

        while parser.current().token != Token::InputEnd {
            assert!(!parser.has_two_body_end_blocks(&BLOCK_IFTAGS));
            parser.step().expect("input end must remain available");
        }
        assert!(parser.block_end_scan_token_visits() <= tokenization.tokens().len() * 2);
    }

    #[test]
    fn native_quote_prefix_and_close_scan_cover_modes_boundaries_and_depths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for input in [">> body", "> > body"] {
            let tokenization = crate::tokenize(input);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            let (content_start, depth, after_prefix) =
                parser.scan_absolute_quote_prefix(2).unwrap();
            assert_eq!(depth, 2);
            assert_eq!(&input[content_start..], "body");
            assert_eq!(after_prefix.current_slice(), "body");
        }

        let tokenization = crate::tokenize("> body");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(parser.scan_absolute_quote_prefix(2).is_none());

        for (input, inline, expected) in [
            ("> before [[/collapsible]] trailing\n", true, true),
            ("> before [[/collapsible]] trailing\n", false, false),
            ("> [[/collapsible]]\n", false, true),
            ("> body", false, false),
            ("> body\n\n", false, false),
            (">> [[/collapsible]]\n> [[/collapsible]]\n", false, true),
            ("plain", false, false),
        ] {
            let tokenization = crate::tokenize(input);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            assert_eq!(
                parser.has_native_blockquote_body_end_with_mode(
                    &BLOCK_COLLAPSIBLE,
                    1,
                    inline,
                ),
                expected,
                "{input:?}, inline={inline}",
            );
            assert_eq!(
                parser.has_native_blockquote_body_end_with_mode(
                    &BLOCK_COLLAPSIBLE,
                    1,
                    inline,
                ),
                expected,
                "cached {input:?}, inline={inline}",
            );
        }
    }

    #[test]
    fn restricted_quote_close_rejects_trailing_content_and_no_paragraph_boundary() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("> [[/collapsible]] trailing");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.install_quote_body_cursor(1);
        assert_eq!(
            parser.prepare_quote_body_line().unwrap(),
            QuoteBodyLineStatus::Prepared
        );
        assert!(
            parser
                .verify_end_block(true, &BLOCK_COLLAPSIBLE, true, false)
                .is_none()
        );

        let tokenization = crate::tokenize("plain");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.install_quote_body_cursor(1);
        let error = parser
            .get_body_elements_no_paragraphs(&BLOCK_DIV, true, false)
            .expect_err("unquoted content must end an adapted body");
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);
    }

    #[test]
    fn block_body_generic_accepts_matching_end_block() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("end block should follow input start");

        let (start, end) = parser
            .get_body_generic(&BLOCK_DIV, |_| Ok(()))
            .expect("matching end block should terminate the body");

        assert_eq!(start.slice_in("[[/div]]"), "[[/");
        assert_eq!(end.slice_in("[[/div]]"), "[[/");
    }

    fn head_word(
        input: &str,
        layout: Layout,
    ) -> Result<(String, bool, bool), ParseErrorKind> {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let tokenization = crate::tokenize(input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().map_err(|error| error.kind())?;
        parser
            .get_optional_token(Token::LeftBlock)
            .expect("optional left block token");
        parser.get_optional_space().map_err(|error| error.kind())?;
        parser
            .get_head_word(ParseErrorKind::BlockMissingName)
            .map(|(name, in_head)| {
                let owned = matches!(name, Cow::Owned(_));
                (name.into_owned(), owned, in_head)
            })
            .map_err(|error| error.kind())
    }

    fn head_word_raw(
        input: &str,
        layout: Layout,
    ) -> Result<(String, bool), ParseErrorKind> {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let tokenization = crate::tokenize(input);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().map_err(|error| error.kind())?;
        parser
            .get_optional_token(Token::LeftBlock)
            .expect("optional left block token");
        parser.get_optional_space().map_err(|error| error.kind())?;
        parser
            .get_head_word_raw(ParseErrorKind::BlockMissingName)
            .map(|(name, in_head)| (name.to_owned(), in_head))
            .map_err(|error| error.kind())
    }

    #[test]
    fn head_word_without_segment_stays_borrowed() {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            assert_eq!(
                head_word("[[footnote]]", layout),
                Ok(("footnote".to_owned(), false, false)),
            );
            assert_eq!(
                head_word("[[span class=\"c\"]]", layout),
                Ok(("span".to_owned(), false, true)),
            );
            assert_eq!(
                head_word_raw("[[footnote]]", layout),
                Ok(("footnote".to_owned(), false)),
            );
            assert_eq!(
                head_word_raw("[[span class=\"c\"]]", layout),
                Ok(("span".to_owned(), true)),
            );
        }
        assert!(head_word_raw("\u{5b}\u{5b}", Layout::Wikidot).is_err());
    }

    #[test]
    fn head_word_resolves_iftags_segments() {
        assert_eq!(
            head_word("[[foot[[iftags -zzz]]x[[/iftags]]note]]", Layout::Wikidot),
            Ok(("footxnote".to_owned(), true, false)),
        );
        assert_eq!(
            head_word("[[foot[[iftags +zzz]]x[[/iftags]]note]]", Layout::Wikidot),
            Ok(("footnote".to_owned(), true, false)),
        );
    }

    #[test]
    fn head_word_rejects_kept_body_with_whitespace() {
        assert_eq!(
            head_word("[[foot[[iftags -zzz]]a b[[/iftags]]note]]", Layout::Wikidot),
            Err(ParseErrorKind::RuleFailed),
        );
    }

    #[test]
    fn head_word_fused_segment_close_ends_the_head() {
        assert_eq!(
            head_word("[[foot[[iftags -zzz]]note[[/iftags]]]]", Layout::Wikidot),
            Ok(("footnote".to_owned(), true, false)),
        );
    }

    fn pairing_sources() -> Vec<String> {
        let mut sources: Vec<String> = [
            "",
            "plain",
            "[[iftags -x]]shown[[/iftags]]",
            "[[iftags +x]]hidden[[/iftags]]",
            "[[iftags -x]]a[[iftags -y]]b[[/iftags]]c[[/iftags]]",
            "[[iftags -x]]a[[iftags -y]]b[[/iftags]]c",
            "[[iftags -x]]a[[iftags -y]]b",
            "a[[iftags +x]]b[[/iftags]]c [[iftags +y]][[/iftags]] ",
            "[[iftags +x]]\n[[ifcategory y]]\n[[/iftags]]\n[[/ifcategory]]\n",
            "[[iftags -x]][[/iftags]][[/iftags]]",
            "[[iftags -x]][[code]]x[[/code]][[/iftags]]",
            "[[iftags -x]][[code]]x[[/code]]",
            "[[iftags -x]][[code]]x\n[[/iftags]]",
            "[[iftags -x]][[html]]x[[/html]][[/iftags]]",
            "[[iftags -x]][[module]]x[[/module]][[/iftags]]",
            "[[iftags -x]]@@raw@@[[/iftags]]",
            "[[iftags -x]]@<raw@>[[/iftags]]",
            "[[iftags -x]][!-- [[/iftags]] --][[/iftags]]",
            "[[/iftags]][[iftags -x]][[/iftags]]",
            "[[iftags -x]][[/ iftags ]][[iftags -y]]",
            "[[iftags -x]][[/iftags]]]",
            "[[iftags -x]][[iftags -y]][[/iftags]][[/iftags]][[/iftags]]",
            "[[iftags -x]]\n[[module]]x[[/module]]\n[[/iftags]]",
            "[[iftags -x]]\n[[html]]x\n[[/html]]\n[[/iftags]]",
            "[[iftags -x]][[div]]x[[/div]][[/iftags]]",
            "[[iftags -x]][[iftags]]x[[/iftags]][[/iftags]]",
            "[[iftags -x]][[iftagsx]]x[[/iftagsx]][[/iftags]]",
            "[[iftags -x]][[ iftags -y]]x[[/iftags]][[/iftags]]",
            "[[iftags -x]][[iftags -y]][[iftags -z]][[/iftags]][[/iftags]][[/iftags]]",
            "\n[[iftags -x]]\nshown\n[[/iftags]]\n",
            "[[iftags -zz-no-such-tag]][[iftags @@]][[/iftags]]",
            "[[iftags -zz-no-such-tag]][[iftags @@]][[/iftags]]@@",
            "[[iftags @@]][[/iftags]]@@",
            "[[iftags -x]][[iftags @<a]][[/iftags]]@>",
            "[[iftags -x]][[iftags @<a]][[/iftags]]",
            "[[iftags @@]]x[[/iftags]]@@y[[/iftags]]",
            "[[iftags -zzz]]A[[iftags -zzz]]B[[/iftags]]C[[/iftags]]",
            "[[iftags -zzz]]\nouter-visible[[iftags +zzz]]\nhidden\n[[/iftags]]\n[[/iftags]]\n",
            "[[iftags -zzz]]A[[iftags +zzz]]B\n\nC[[/iftags]]D[[/iftags]]",
            "[[math]]\na[[iftags -zzz]]b[[iftags -zzz]]c\n[[/math]]\nd[[/iftags]]e[[/iftags]]f",
            "[[math]]\na[[iftags -zzz]]b[[iftags +zzz]]c[[/iftags]]d[[/iftags]]e\n[[/math]]\nf",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();

        let vocabulary = [
            "[[iftags -x]]",
            "[[iftags +y]]",
            "[[iftags]]",
            "[[/iftags]]",
            "[[/ iftags ]]",
            "[[/iftags]]]",
            "text",
            "\n",
            " ",
            "[[code]]",
            "[[/code]]",
            "[[html]]",
            "[[/html]]",
            "[[module]]",
            "[[/module]]",
            "[[div]]",
            "[[/div]]",
            "@@raw@@",
            "@<x@>",
            "[!--c--]",
            "]]",
            "[[",
        ];
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        for _ in 0..600 {
            let mut next = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            };
            let length = 1 + (next() % 9) as usize;
            let mut source = String::new();
            for _ in 0..length {
                let pick = (next() % vocabulary.len() as u64) as usize;
                source.push_str(vocabulary[pick]);
            }
            sources.push(source);
        }
        sources
    }

    #[test]
    fn pairing_scan_matches_reference_dynamic_program() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in pairing_sources() {
            let tokenization = crate::tokenize(&source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let scan = parser.wikidot_iftags_pairing_end();
                let reference = parser.wikidot_iftags_pairing_end_reference();
                assert_eq!(
                    scan,
                    reference,
                    "{source:?} at {:?}",
                    parser.current().span_start(),
                );
                if parser.current().token == Token::InputEnd || parser.step().is_err() {
                    break;
                }
            }
        }
    }

    #[test]
    fn pairing_scan_matches_reference_for_crossing_protected_spans() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut sources = Vec::new();
        for opener in ["@@", "@<a"] {
            let closer = if opener == "@@" { "@@" } else { "@>" };
            for head in [
                format!("[[iftags -x]]{opener}[[iftags -y]]"),
                format!("[[iftags {opener}]]"),
                format!("[[iftags -x{opener}]]"),
                format!("[[iftags -x]]a{opener}[[iftags -y]]b"),
            ] {
                for middle in ["[[/iftags]]", "[[/iftags]]x", "x[[/iftags]]", ""] {
                    for tail in [closer.to_owned(), format!("{closer}[[/iftags]]")] {
                        sources.push(format!("{head}{middle}{tail}"));
                    }
                }
            }
        }
        assert!(sources.len() >= 32);
        for source in sources {
            let tokenization = crate::tokenize(&source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                assert_eq!(
                    parser.wikidot_iftags_pairing_end(),
                    parser.wikidot_iftags_pairing_end_reference(),
                    "{source:?} at {:?}",
                    parser.current().span_start(),
                );
                if parser.current().token == Token::InputEnd || parser.step().is_err() {
                    break;
                }
            }
        }
    }

    #[test]
    fn pairing_scan_work_is_linear_in_gate_count() {
        // Closed `[[iftags]]` gates: the pairing scan runs once per gate
        // head during the legacy block parse. The parser is driven
        // directly because `crate::parse` runs on a scoped worker thread
        // and the scan-step counter is thread-local, so counting through
        // the public pipeline always reads zero and proves nothing.
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut previous = None;
        for count in [64_usize, 256, 1024] {
            let input = "[[iftags -x]]\nshown\n[[/iftags]]\n".repeat(count);
            let tokenization = crate::tokenize(&input);
            reset_iftags_pairing_scan_steps();
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let _ = parser.wikidot_iftags_pairing_end();
                if parser.current().token == Token::InputEnd || parser.step().is_err() {
                    break;
                }
            }
            let steps = iftags_pairing_scan_steps();
            assert!(
                steps > 0,
                "{count} gates recorded no scan steps; the counter is not observing the scan",
            );
            assert!(
                steps <= input.len() * 2,
                "{count} gates took {steps} scan steps for {} bytes",
                input.len(),
            );
            if let Some(previous) = previous {
                assert!(
                    steps <= previous * 6,
                    "{count} gates took {steps} scan steps after {previous}",
                );
            }
            previous = Some(steps);
        }
    }

    #[test]
    fn pairing_scan_work_is_linear_in_unclosed_gate_count() {
        // Unclosed `[[iftags]]` heads: the pairing scan used to walk the
        // rest of the token stream for every head, so its counted steps
        // grew quadratically in the head count. One walk now fills the
        // pairing memo for every position it visited, so repeating the
        // scan at each successive head stays linear. The parser is driven
        // directly so the thread-local scan-step counter is observable.
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for count in [64_usize, 256, 1024] {
            let input = "[[iftags +x]]\n".repeat(count);
            let tokenization = crate::tokenize(&input);
            reset_iftags_pairing_scan_steps();
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            loop {
                let _ = parser.wikidot_iftags_pairing_end();
                if parser.current().token == Token::InputEnd || parser.step().is_err() {
                    break;
                }
            }
            let steps = iftags_pairing_scan_steps();
            assert!(
                steps <= input.len() * 2,
                "{count} unclosed gates took {steps} scan steps for {} bytes",
                input.len(),
            );
        }
    }

    fn pairing_at(source: &str, offset: usize) -> (Option<usize>, bool) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < offset {
            parser.step().expect("body start must be inside the source");
        }
        assert_eq!(parser.current().span_start(), offset, "{source:?}");
        let result = parser.wikidot_iftags_pairing_end();
        assert_eq!(
            result,
            parser.wikidot_iftags_pairing_end_reference(),
            "{source:?}",
        );
        result
    }

    #[test]
    fn iftags_pairing_designates_the_balanced_end_head() {
        let source = "[[iftags -x]]a[[iftags -y]]b[[/iftags]]c[[/iftags]]";
        let body = source.find("a[[iftags -y]]").unwrap();
        assert_eq!(
            pairing_at(source, body),
            (Some(source.rfind("[[/iftags]]").unwrap()), true),
        );

        let source =
            "[[iftags -x]]a[[iftags -y]]b[[iftags -z]]c[[/iftags]][[/iftags]][[/iftags]]";
        let body = source.find("a[[iftags -y]]").unwrap();
        assert_eq!(
            pairing_at(source, body),
            (Some(source.rfind("[[/iftags]]").unwrap()), true),
        );

        let source = "[[iftags -x]]a[[iftags -y]]b[[/iftags]]c";
        let body = source.find("a[[iftags -y]]").unwrap();
        assert_eq!(
            pairing_at(source, body),
            (Some(source.rfind("[[/iftags]]").unwrap()), true),
        );

        let source = "[[iftags -x]]a[[iftags -y]]b";
        let body = source.find("a[[iftags -y]]").unwrap();
        assert_eq!(pairing_at(source, body), (None, false));

        let source = "[[iftags -x]]a[[/iftags]]";
        let body = source.find("a[[/iftags]]").unwrap();
        assert_eq!(
            pairing_at(source, body),
            (Some(source.find("[[/iftags]]").unwrap()), false),
        );
    }
}

#[cfg(test)]
mod targeted_parser_helpers_tests {
    use super::*;

    #[test]
    fn math_closer_helper_scans_cover_clean_blocked_and_unterminated() {
        assert_eq!(
            Parser::wikidot_math_prev_valid_closer("[[/math]]\nbody", 13, &[]),
            Some(0)
        );
        assert_eq!(
            Parser::wikidot_math_prev_valid_closer("[[/math]]\r\nbody", 14, &[]),
            Some(0)
        );
        assert_eq!(
            Parser::wikidot_math_prev_valid_closer("[[/math]]x\nbody", 14, &[]),
            None
        );
        assert_eq!(
            Parser::wikidot_math_prev_valid_closer(
                "[[/math]]\nbody",
                13,
                std::slice::from_ref(&(0..1)),
            ),
            None
        );
        assert!(!Parser::wikidot_math_later_clean_closer("[[/math]]", 0));
        assert!(!Parser::wikidot_math_later_clean_closer(
            "[[/math]]\n[[/math]]",
            0
        ));
        assert!(Parser::wikidot_math_later_clean_closer(
            "[[/math]]\nnot clean\n[[/math]]",
            0
        ));
        assert!(!Parser::wikidot_math_later_clean_closer(
            "[[/math]]\n[[/math]]x\nlast",
            0
        ));
    }
    #[test]
    fn targeted_parser_probe_methods_sweep_token_positions() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::{
            BLOCK_BIBLIOGRAPHY, BLOCK_COLLAPSIBLE, BLOCK_DIV, BLOCK_IFTAGS, BLOCK_LI,
            BLOCK_MATH, BLOCK_MODULE, BLOCK_RAW,
        };
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "x",
            "> a",
            "> * item",
            "> [[/li]]",
            "> [[/ul]]",
            "> > [[/div]]",
            "* a\n* [[/li]]\n",
            "*> a",
            "> [[/li]]\n",
            "\u{5b}\u{5b}iftags -x]]body[[/iftags]]",
            "\u{5b}\u{5b}iftags +x]]\n[[/iftags]]",
            "[[math]]x[[/math]]",
            "[[math]]\nx\n[[/math]]",
            "[[math]] [[/math]]",
            "[[math]]\n[[math]]x[[/math]]\n[[/math]]",
            "\u{5b}\u{5b}module]]body[[/module]]",
            "x \u{5b}\u{5b}module foo bar]]x[[/module]]",
            "[[bibliography]]x[[/bibliography]]",
            "[[footnote]]x[[/footnote]]",
            "[[raw]]x[[/raw]]",
            "\u{5b}\u{5b}div]]\nx\n[[/div]]",
            "[[note]]x[[/note]]",
            "\u{5b}\u{5b}collapsible]]x[[/collapsible]]",
            "> a\n\n> b\n",
            "[[li]]x[[/li]]",
            "[[ul]]* a[[/ul]]",
            "\u{5b}\u{5b}html]]x[[/html]]",
            "[[code]]x[[/code]]",
            "\u{5b}\u{5b}span]]x[[/span]]",
            "[[=]]x[[/=]]",
            "[[/div]] [[/span]]",
            "|| a || b ||\n|| c || d ||",
            "\u{5b}\u{5b}table]]\n[[row]]\n[[cell]]x[[/cell]]\n[[/row]]\n[[/table]]",
            "> [[=]]x[[/=]]",
            "> \u{5b}\u{5b}table]]\n> [[row]]\n> [[cell]]x[[/cell]]\n> [[/row]]\n> [[/table]]",
            "[[footnote]]\n> x\n[[/footnote]]",
            "> [[footnote]]x[[/footnote]]",
            "a \u{5b}\u{5b}module css]] b [[/module]] c",
            "[[bibliography]]\n[[/bibliography]] text",
            "[[code]]\n[[/code]]",
            "\u{00e9}\u{5b}\u{5b}div]]\n\u{65e5}\n[[/div]]",
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            let mut parser = base.clone();
            while parser.current().token != Token::InputEnd {
                let pos = parser.current().span_start();
                let end = parser.current().span_end();
                let line_start = parser.source_line_start_at(pos);
                let block_rules = [
                    &BLOCK_DIV,
                    &BLOCK_COLLAPSIBLE,
                    &BLOCK_IFTAGS,
                    &BLOCK_LI,
                    &BLOCK_MATH,
                    &BLOCK_MODULE,
                    &BLOCK_BIBLIOGRAPHY,
                    &BLOCK_RAW,
                ];
                let _ = parser.wikidot_tail_join_line(pos);
                let _ = parser.wikidot_tail_own_line_is(line_start, end, "div");
                let _ = parser.wikidot_tail_li_pre_join(pos);
                let _ = parser.wikidot_current_break_spans_blank();
                let _ = parser.wikidot_next_line_opens_list_break_block();
                let _ = parser.wikidot_next_line_has_content();
                let _ = parser.wikidot_next_line_has_content_skipping_blanks();
                let _ = parser.wikidot_next_line_is_post_list_keep_head();
                let _ = parser.wikidot_stash_follower_chrome();
                let _ = parser.wikidot_next_skipping_blanks_is_block();
                let _ = parser.exact_wikidot_li_close_end();
                let _ = parser.wikidot_nested_list_opener_ahead();
                let _ = parser.wikidot_li_non_ending_close_here();
                let _ = parser.wikidot_li_non_ending_close_past_break();
                let _ = parser.wikidot_li_closed_at_shallower_quote_line();
                let _ = parser.wikidot_li_close_disposition_for_item(pos, end);
                let _ = parser.wikidot_li_blank_is_trailing(&BLOCK_LI);
                let _ = parser.literal_block_head_in_inline_body(&BLOCK_DIV);
                let _ = parser.inline_body_same_name_may_form(&BLOCK_DIV, "div");
                let _ = parser.tab_structure_follows_blank();
                let _ = parser.has_body_end_block_on_line(&BLOCK_DIV);
                let _ = parser.quotes_then_block_end(&BLOCK_DIV);
                let _ = parser.has_surplus_quote_list_close(&BLOCK_DIV, 1);
                let _ = parser.has_shallower_quote_list_close(&BLOCK_DIV, 1);
                let _ = parser.has_shallower_quote_li_close(1);
                let _ = parser.has_shallower_quote_text_line(&BLOCK_DIV, 1);
                let _ = parser.has_deeper_blank_row_before_content(&BLOCK_DIV, 1);
                let _ = parser.has_shallower_quote_evaporation(&BLOCK_DIV, 1);
                let _ = parser.shallower_text_list_close_ahead(&BLOCK_LI);
                let _ = parser.shallower_text_list_close_depth_ahead(&BLOCK_LI);
                let _ = parser.evaporation_list_close_ahead_depth(&BLOCK_LI);
                let _ = parser.boundary_is_unquoted_list_close();
                let _ = parser.boundary_is_li_close();
                let _ = parser.has_li_close_before_list_close(1);
                let _ = parser.shallower_li_quoted_list_close_ahead(&BLOCK_LI);
                let _ = parser.has_inline_quoted_unquoted_list_close();
                let _ = parser.unquoted_list_close_ahead(&BLOCK_LI);
                let _ = parser.quote_boundary_starts_body_end(&BLOCK_DIV);
                let _ = parser.has_native_blockquote_body_end_tolerant(&BLOCK_DIV);
                let _ = parser.get_head_map_with_body_start(&BLOCK_DIV, true);
                let _ = parser.get_module_head_name_map_with_body_start_wikidot(
                    &BLOCK_MODULE,
                    true,
                );
                let _ = parser.wikidot_head_space_region(pos, false);
                let _ = parser.wikidot_head_space_region(pos, true);
                let _ = parser.wikidot_head_region_is_empty(pos);
                let _ = parser.wikidot_module_closer_starts_line();
                let _ = parser.later_line_bibliography_closer();
                let _ = parser.wikidot_module_head_has_separator(pos, "module", "foo");
                let _ = parser.get_math_body_text(&BLOCK_MATH);
                let _ = parser.get_native_blockquote_body_text(&BLOCK_DIV, 1);
                let mut probe = parser.clone();
                let _ = probe.take_quoted_closer_marks();
                let mut probe = parser.clone();
                let _ = probe.skip_raw_segment();
                let mut probe = parser.clone();
                let _ = probe.skip_line_raw_segment();
                let mut probe = parser.clone();
                let _ = probe.consume_wikidot_footnote_marked_close(pos);
                let mut probe = parser.clone();
                let _ = probe.wikidot_li_cross_skip_redundant_here("li");
                let mut probe = parser.clone();
                let _ = probe.wikidot_note_bibliography_split_closer();
                let probe = parser.clone();
                let mut segment = vec![crate::tree::Element::LineBreak];
                probe.extend_noblank_ulc_surplus(&mut segment, false);
                probe.extend_noblank_ulc_surplus(&mut segment, true);
                let prefix = vec![Cow::Borrowed(">>")];
                let _ = Parser::noblank_deeper_close_prefix(&prefix);
                for rule in block_rules {
                    let _ = parser.has_two_body_end_blocks(rule);
                    let _ = parser.has_body_end_block_on_line(rule);
                }
                let _ = parser.step();
            }
        }
    }

    #[test]
    fn targeted_parser_math_and_tail_helpers_cover_edges() {
        let blocked = vec![0..1, 2..4];
        for text in [
            "[[math]]x[[/math]]",
            "[[math]]\n[[/math]]",
            "[[math]] [[math]]",
            "[[/math]]\nbody",
            "[[/math]]\r\nbody",
            "[[/math]]x\nbody",
            "[[/math]] [[/math]]\n[[/math]]",
            "x[[/math]]\n[[/math]]\nbody",
        ] {
            let len = text.len();
            for start in [0, len.min(3)] {
                for end in [start, len] {
                    let _ = Parser::math_body_has_unclosed_opener(text, start, end, &[]);
                    let _ =
                        Parser::math_body_has_unclosed_opener(text, start, end, &blocked);
                }
            }
            for before in [0, len.min(2), len] {
                let _ = Parser::wikidot_math_prev_valid_closer(text, before, &[]);
                let _ = Parser::wikidot_math_prev_valid_closer(text, before, &blocked);
            }
            for start in [0, len.min(1)] {
                let _ =
                    Parser::wikidot_math_designated_end_with_blocked(text, start, &[]);
                let _ = Parser::wikidot_math_designated_end_with_blocked(
                    text, start, &blocked,
                );
            }
            for closer_start in [0, len.min(1), len.min(8)] {
                let _ =
                    Parser::wikidot_math_closer_closes_nested_body(text, closer_start);
                let _ = Parser::wikidot_math_later_clean_closer(text, closer_start);
            }
            let mut memo = std::collections::HashMap::new();
            let mut budget = 64usize;
            let _ = Parser::wikidot_math_fossil_search_body(
                text,
                0,
                &[],
                &mut memo,
                &mut budget,
            );
            let mut memo = std::collections::HashMap::new();
            let mut budget = 0usize;
            let _ = Parser::wikidot_math_fossil_search_body(
                text,
                0,
                &blocked,
                &mut memo,
                &mut budget,
            );
        }
        let mut transfer = vec![crate::tree::Element::LineBreak];
        let _ = Parser::take_li_tail_transfer(&mut transfer);
        let mut transfer =
            vec![crate::tree::Element::Text(std::borrow::Cow::Borrowed("x"))];
        let _ = Parser::take_li_tail_transfer(&mut transfer);
        let mut transfer = Vec::new();
        let _ = Parser::take_li_tail_transfer(&mut transfer);
        let mut list = vec![crate::tree::Element::LineBreak];
        let _ = Parser::take_li_tail_list(&mut list);
        let mut list = vec![crate::tree::Element::Text(std::borrow::Cow::Borrowed("x"))];
        let _ = Parser::take_li_tail_list(&mut list);
        let mut list = Vec::new();
        let _ = Parser::take_li_tail_list(&mut list);
    }
    #[test]
    fn targeted_parser_pure_helper_edge_branches() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::collect::CommentElidedText;
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let long = "x ".repeat(4500);
        let long_tokens = crate::tokenize(&long);
        let long_parser = Parser::new(&long_tokens, &page_info, &settings);
        let mut window = IftagsPairingWindow::new(&long_parser);
        window.extend_to(IFTAGS_PAIRING_WINDOW);
        assert!(window.capped);
        assert!(window.ensure(IFTAGS_PAIRING_WINDOW + 2));
        assert!(!window.capped);
        assert!(window.unbounded);
        let mut window = IftagsPairingWindow::new(&long_parser);
        window.extend_to(IFTAGS_PAIRING_WINDOW);
        window.fill();
        assert!(!window.capped);
        assert!(window.done);

        let source = "\u{5b}\u{5b}iftags";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let tokens: Vec<&ExtractedToken> = tokenization.tokens()[1..].iter().collect();
        let mut window = IftagsPairingWindow {
            tokens: tokens[..1].to_vec(),
            scan: parser.clone(),
            done: true,
            capped: false,
            unbounded: false,
        };
        assert_eq!(lazy_named_block_head_end(&mut window, 0, "iftags"), None);
        let source = "[[ iftags";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let tokens: Vec<&ExtractedToken> = tokenization.tokens()[1..].iter().collect();
        let mut window = IftagsPairingWindow {
            tokens: tokens[..2].to_vec(),
            scan: parser.clone(),
            done: true,
            capped: false,
            unbounded: false,
        };
        assert_eq!(lazy_named_block_head_end(&mut window, 0, "iftags"), None);
        let source = "\u{5b}\u{5b}iftags";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let tokens: Vec<&ExtractedToken> = tokenization.tokens()[1..].iter().collect();
        let mut window = IftagsPairingWindow {
            tokens: tokens[..2].to_vec(),
            scan: parser.clone(),
            done: true,
            capped: false,
            unbounded: false,
        };
        assert_eq!(lazy_named_block_head_end(&mut window, 0, "iftags"), None);
        let source = "[[/iftags";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let tokens: Vec<&ExtractedToken> = tokenization.tokens()[1..].iter().collect();
        let mut window = IftagsPairingWindow {
            tokens: tokens[..1].to_vec(),
            scan: parser.clone(),
            done: true,
            capped: false,
            unbounded: false,
        };
        assert_eq!(lazy_iftags_end_head_end(&mut window, 0), None);
        let mut window = IftagsPairingWindow {
            tokens: tokens[..2].to_vec(),
            scan: parser.clone(),
            done: true,
            capped: false,
            unbounded: false,
        };
        assert_eq!(lazy_iftags_end_head_end(&mut window, 0), None);
        let mut window = IftagsPairingWindow {
            tokens: Vec::new(),
            scan: parser.clone(),
            done: true,
            capped: false,
            unbounded: false,
        };
        assert_eq!(lazy_protected_span_end("x", &mut window, 0), None);
        let source = "[[code";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let tokens: Vec<&ExtractedToken> = tokenization.tokens()[1..].iter().collect();
        let mut window = IftagsPairingWindow {
            tokens: tokens[..1].to_vec(),
            scan: parser.clone(),
            done: true,
            capped: false,
            unbounded: false,
        };
        assert!(!raw_block_span_name(&mut window, 0));
        let source = "[[ code";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let tokens: Vec<&ExtractedToken> = tokenization.tokens()[1..].iter().collect();
        let mut window = IftagsPairingWindow {
            tokens: tokens[..2].to_vec(),
            scan: parser.clone(),
            done: true,
            capped: false,
            unbounded: false,
        };
        assert!(!raw_block_span_name(&mut window, 0));

        let source = "[[/iftags x]]";
        let tokenization = crate::tokenize(source);
        let tokens: Vec<&ExtractedToken> = tokenization.tokens()[1..].iter().collect();
        assert_eq!(named_block_head_end(source, &tokens, 0, "iftags"), None);
        assert_eq!(iftags_block_head_end(source, &tokens, 0), None);
        assert_eq!(iftags_end_head_end(source, &tokens, 0), None);
        assert_eq!(named_block_end_head_end(source, &tokens, 0, "iftags"), None);
        assert!(span_closer_ends_construct(&tokens, tokens.len()));
        assert!(span_token_ends_line(&tokens, tokens.len()));
        let source = "x";
        let tokenization = crate::tokenize(source);
        let tokens: Vec<&ExtractedToken> = tokenization.tokens()[1..].iter().collect();
        assert_eq!(raw_block_span_end(source, &tokens, 0), None);
        let synthetic = ExtractedToken::new(Token::LeftBlock, "[[", 10..12);
        assert!(!is_line_module_opener_at("x", &[&synthetic], 0));

        assert_eq!(
            classify_wikidot_nested_module("\u{5b}\u{5b}module x]]\n  \n"),
            WikidotNestedModuleKind::EmptyInnerWhitespace
        );
        let source = "[[/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(wikidot_has_later_line_start_module_closer(&parser));
        parser.step().unwrap();
        assert!(wikidot_has_later_line_start_module_closer(&parser));
        let source = "x\n[[/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        assert!(wikidot_has_later_line_start_module_closer(&parser));

        let source = "k  =\"/v\" k2=\"v2\"";
        let field = CommentElidedText::new(
            source,
            0..source.len(),
            std::slice::from_ref(&(0..0)).to_vec(),
        );
        let mut arguments = parse_wikidot_attributes(source);
        wikidot_purify_head_footnote_attributes(
            &field,
            &[5..6, 5..6, 0..1],
            &mut arguments,
        );
        assert_eq!(arguments.get("k").as_deref(), Some(""));
        assert_eq!(arguments.get("k2"), None);
        let field = CommentElidedText::new(source, 0..source.len(), Vec::new());
        let mut arguments = Arguments::default();
        wikidot_purify_head_footnote_attributes(
            &field,
            std::slice::from_ref(&(100..200)),
            &mut arguments,
        );
        assert!(arguments.is_empty());

        let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &wikijump);
        parser.step().unwrap();
        assert_eq!(
            try_consume_wikidot_earlier_construct(&mut parser, false, false).ok(),
            Some(false)
        );
        let tokenization = crate::tokenize("[[/a]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.enter_wikidot_anchor_body();
        assert_eq!(
            try_consume_wikidot_earlier_construct(&mut parser, false, true).ok(),
            Some(true)
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().unwrap();
        parser.enter_wikidot_anchor_body();
        assert_eq!(
            try_consume_wikidot_earlier_construct(&mut parser, false, false).ok(),
            Some(true)
        );
        let tokenization = crate::tokenize("(( bibcite alpha))");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(try_consume_wikidot_earlier_construct(&mut parser, false, false).is_ok());
    }

    #[test]
    fn targeted_parser_iftags_segments_and_quote_sweep() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::BLOCK_IFTAGS;
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "* a\n* b\n[[/iftags]]",
            "* a\n\n* b\n[[/iftags]]",
            "* a\n** b\n[[/iftags]]",
            "* a\nplain\n* b\n[[/iftags]]",
            "* a\\\nb\n[[/iftags]]",
            "* a\n\u{5b}\u{5b}div]]\n[[/div]]\n[[/iftags]]",
            "* a\n\u{5b}\u{5b}iftags -x]]b[[/iftags]]\n[[/iftags]]",
            ": a\n* b\n[[/iftags]]",
            "> \u{5b}\u{5b}iftags -x]]body[[/iftags]]",
            "> a\n\n> b\n",
            ">> a\n\n> b\n",
            "> a\n>> b\n> c\n[[/iftags]]",
            "> \u{5b}\u{5b}iftags -x]]\n> a\n\n> b\n> [[/iftags]]",
            "> \u{5b}\u{5b}iftags -x]]\n> \u{5b}\u{5b}div]]\n> x\n> [[/div]]\n> [[/iftags]]",
            "> \u{5b}\u{5b}iftags -x]]\n>> [[/iftags]]",
            "\u{5b}\u{5b}iftags -x]]\n> a\n[[/iftags]]",
            "> body\n[[/iftags]]",
            "> \u{5b}\u{5b}iftags -x]]\n> [!--x--]\n> [[/iftags]]",
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.set_gate_items_allowed(true);
                parser.set_in_wikidot_single_line_content(true);
                parser.set_in_wikidot_definition_list_line(true);
                let before = parser.current().span_start();
                let _ = parser.get_body_element_segments_iftags(&BLOCK_IFTAGS);
                assert!(parser.current().span_start() <= source.len());
                assert!(parser.current().span_start() >= before.min(source.len()));
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.install_quote_body_cursor(1);
                let _ = parser.get_body_element_segments_iftags(&BLOCK_IFTAGS);
                assert!(parser.current().span_start() <= source.len());
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.set_discarding_hidden_body(true);
                parser.push_hidden_body_boundary(&["iftags"], true);
                parser.push_hidden_body_boundary(&["div"], true);
                let _ = parser.get_body_element_segments_iftags(&BLOCK_IFTAGS);
                assert!(parser.current().span_start() <= source.len());
                for depth in [1_usize, 2] {
                    let mut parser = base.clone();
                    parser.step_n(index).unwrap();
                    parser.install_quote_body_cursor_with_literal_residuals(depth);
                    let _ = parser
                        .get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, depth);
                    assert!(parser.current().span_start() <= source.len());
                    let mut parser = base.clone();
                    parser.step_n(index).unwrap();
                    parser
                        .install_quote_body_cursor_at_current_line_with_literal_residuals(
                            depth,
                        );
                    let _ = parser
                        .get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, depth);
                    assert!(parser.current().span_start() <= source.len());
                    let mut parser = base.clone();
                    parser.step_n(index).unwrap();
                    parser.mark_wikidot_div_literal_recovered();
                    let _ = parser
                        .get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, depth);
                    assert!(parser.current().span_start() <= source.len());
                }
            }
        }
        let tokenization = crate::tokenize("[[/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(1).unwrap();
        parser.set_discarding_hidden_body(true);
        parser.push_hidden_body_boundary(&["div"], true);
        parser.push_hidden_body_boundary(&["iftags"], true);
        let error = parser
            .get_body_element_segments_iftags(&BLOCK_IFTAGS)
            .expect_err("ancestor hidden boundary should fail closed");
        assert_eq!(error.kind(), ParseErrorKind::BlockExpectedEnd);
    }

    #[test]
    fn targeted_parser_li_and_cross_scan_sweep() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::BLOCK_LI;
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "* a\n* b\n* c",
            "[[li]]\na\n[[/li]]",
            "\u{5b}\u{5b}div]]\n[[li]]\nx\n[[/div]]\n[[/li]]\n[[/li]]\n[[/ul]]",
            "\u{5b}\u{5b}div]]\n[[li]]\nx\n[[/div]]\n[[/li]]\n[[/li]]\n[[/ul]]\n[[/li]]",
            "[[li]]\n\u{5b}\u{5b}div]]\nx\n[[/li]]\n[[/div]]",
            "[[li]]\n[[/div]]\nx\n[[/ul]]",
            "\u{5b}\u{5b}div]]\n[[li]]\nx\n[[/div]]\n[[/ul]]\n[[/ul]]",
            "* \u{5b}\u{5b}div]]\n* x\n[[/div]]\n[[/li]]",
            "[[li]]\n> a\n\n> [[/ul]]",
            "> [[li]]\n> a\n\n> [[/li]]\n[[/li]]",
            "* a\r\n\r\n* b\r\n",
            "* [[ul]]\n* [[li]]x[[/li]]\n[[/li]]",
            "* a\n\u{5b}\u{5b}iftags +missing]]x[[/iftags]]\n[[/li]]",
            "[[li]]\n[!-- open\n[[/li]]",
            "[[li]]\n[!-- closed --]\n[[/div]]\n[[/li]]",
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                let mut scan = base.clone();
                scan.step_n(index).unwrap();
                let before = scan.current().span_start();
                scan.compute_wikidot_li_pairing();
                scan.compute_wikidot_li_cross_scan();
                let _ = scan.wikidot_li_cross_tail_terminator();
                let _ = scan.wikidot_li_cross_tail_has_content();
                let _ = scan.wikidot_li_cross_tail_blank_before_list_close();
                let _ = scan.wikidot_li_cross_skip_redundant_here("li");
                let _ = scan.wikidot_li_cross_skip_redundant_here("block-div");
                let _ = scan.wikidot_li_cross_head_in_region(before);
                let _ = scan.wikidot_li_cross_pair_crossed(before);
                for skip in [false, true] {
                    let before_merge = scan.current().span_start();
                    let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&scan, skip);
                    assert_eq!(scan.current().span_start(), before_merge);
                }
                let mut parser = scan.clone();
                parser.install_quote_body_cursor(1);
                parser.set_gate_items_allowed(true);
                let _ = parser.get_wikidot_li_body_segments(&BLOCK_LI, None);
                assert!(parser.current().span_start() <= source.len());
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.enter_wikidot_span_body(false);
                parser.enter_wikidot_span_body(true);
                let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
                assert!(parser.current().span_start() <= source.len());
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.enter_wikidot_anchor_body();
                parser.set_wikidot_consumed_li_close(before);
                let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
                assert!(parser.current().span_start() <= source.len());
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.set_discarding_hidden_body(true);
                parser.push_hidden_body_boundary(&["iftags"], true);
                parser.push_hidden_body_boundary(&["li"], true);
                parser.set_wikidot_iftags_body_end(Some(before));
                let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
                assert!(parser.current().span_start() <= source.len());
            }
        }
    }

    #[test]
    fn targeted_parser_module_same_line_math_and_head_custom_sweep() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::{
            BLOCK_CODE, BLOCK_COLLAPSIBLE, BLOCK_DIV, BLOCK_IMAGE, BLOCK_MATH,
            BLOCK_MODULE, BLOCK_TABLE, BLOCK_TABLE_OF_CONTENTS,
        };
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for (source, expected) in [
            ("\u{5b}\u{5b}module foo]]x[[/module]]\nnext", true),
            ("\u{5b}\u{5b}module foo]]x[[/module]]", true),
            ("\u{5b}\u{5b}module foo]]x[[/module]]  \n", true),
            ("\u{5b}\u{5b}module foo]]x[[/div]][[/module]]\n", true),
            ("\u{5b}\u{5b}module foo]]x[[/module]] tail\n", false),
            ("\u{5b}\u{5b}module foo]]x[[/module]]\n\nnext", true),
            ("\u{5b}\u{5b}module foo]]x[[/]]", false),
            ("plain", false),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            parser.step().unwrap();
            assert_eq!(
                parser
                    .consume_wikidot_module_same_line_close(&BLOCK_MODULE)
                    .unwrap(),
                expected,
                "{source:?}",
            );
        }
        for source in [
            "[[math]]x[[/math]]",
            "[[math]]x\n[[/math]]",
            "[[math]]a\u{5b}\u{5b}iftags +missing]]hidden[[/iftags]]b\n[[/math]]",
            "[[math]]a\u{5b}\u{5b}iftags +missing]]h1[[/iftags]]b\u{5b}\u{5b}iftags +missing]]h2[[/iftags]]c\n[[/math]]",
            "[[math]]\u{5b}\u{5b}iftags -missing]]visible[[/iftags]]\n[[/math]]",
            "[[math]]\u{5b}\u{5b}div]]x[[/div]]\n[[/math]]",
        ] {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                let _ = parser.get_math_body_text(&BLOCK_MATH);
                assert!(parser.current().span_start() <= source.len());
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.set_wikidot_iftags_resolved(true);
                let _ = parser.get_math_body_text(&BLOCK_MATH);
                assert!(parser.current().span_start() <= source.len());
            }
        }
        let tokenization = crate::tokenize("[[math]]x\n[[/math]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(4).unwrap();
        assert_eq!(parser.get_math_body_text(&BLOCK_MATH).unwrap().trim(), "x");
        let tokenization = crate::tokenize(
            "[[math]]a\u{5b}\u{5b}iftags +missing]]hidden[[/iftags]]b\n[[/math]]",
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(4).unwrap();
        assert_eq!(parser.get_math_body_text(&BLOCK_MATH).unwrap().trim(), "ab");
        let tokenization = crate::tokenize(
            "[[math]]a\u{5b}\u{5b}iftags +missing]]h1[[/iftags]]b\u{5b}\u{5b}iftags +missing]]h2[[/iftags]]c\n[[/math]]",
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(4).unwrap();
        assert_eq!(
            parser.get_math_body_text(&BLOCK_MATH).unwrap().trim(),
            "abc"
        );
        for source in [
            "\u{5b}\u{5b}module foo]]\nbody\n[[/module]]",
            "\u{5b}\u{5b}module foo]]\n\u{5b}\u{5b}module inner]]\nx\n[[/module]]\n[[/module]]",
            "\u{5b}\u{5b}module foo]]\nbody",
        ] {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                let _ = parser.get_wikidot_module_optional_body(&BLOCK_MODULE);
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.skip_wikidot_module_body(&BLOCK_MODULE);
                assert!(parser.current().span_start() <= source.len());
            }
        }
        let head_sources = [
            " foo bar]]",
            " [!--c--] ]]",
            " a=\"1\" ]]",
            " [[code]]]]",
            " \u{5b}\u{5b}collapsible [!--c--] ]]",
            " [[image [[user x]]]]",
            " [[image [[footnote x]]]]",
            " \u{5b}\u{5b}iftags -x]]x[[/iftags]]",
            " \u{5b}\u{5b}div [!--c--] ]]",
            " \"quoted\"]]",
            " x",
            " [[size 50%]]x[[/size]] ]]",
        ];
        let rules = [
            &BLOCK_DIV,
            &BLOCK_COLLAPSIBLE,
            &BLOCK_MODULE,
            &BLOCK_TABLE,
            &BLOCK_TABLE_OF_CONTENTS,
            &BLOCK_CODE,
            &BLOCK_IMAGE,
        ];
        for source in head_sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for rule in rules {
                for index in 1..tokenization.tokens().len() {
                    for same_line in [false, true] {
                        let mut parser = base.clone();
                        parser.step_n(index).unwrap();
                        let _ = parser.get_head_map_with_body_start_wikidot_custom(
                            rule,
                            true,
                            parse_wikidot_attribute_field,
                            same_line,
                        );
                        assert!(parser.current().span_start() <= source.len());
                        let mut parser = base.clone();
                        parser.step_n(index).unwrap();
                        let _ = parser.get_head_map_with_body_start_wikidot_custom(
                            rule,
                            false,
                            parse_wikidot_attribute_field,
                            same_line,
                        );
                        assert!(parser.current().span_start() <= source.len());
                    }
                }
            }
            let wikijump =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &wikijump);
            parser.step().unwrap();
            let _ = parser.get_head_map_with_body_start_wikidot_custom(
                &BLOCK_DIV,
                true,
                parse_wikidot_attribute_field,
                false,
            );
        }
    }
    #[test]
    fn targeted_parser_unquoted_and_boundary_helper_sweep() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::{
            BLOCK_ALIGN_CENTER, BLOCK_DIV, BLOCK_LI, BLOCK_OL, BLOCK_UL,
        };
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "x\n[[/li]]",
            "x\n[[/ul]]",
            "x\n[[/ol]]",
            "x\n\n[[/li]]\ny",
            "x\n\n[[/ul]]\ny",
            "x\n[[/li]]\n[[/ul]]\ny",
            "x\n[[/li]]\n\n[[/ul]]\ny",
            "x\n[[/li]]\n\n> y",
            "> x\n> [[/li]]",
            "> x\n> [[/ul]]",
            ">> x\n> [[/li]]",
            "[[li]]\n[[/ul]]",
            "x\n[[li]]\ny\n[[/ul]]",
            "x\n[[/div]]",
            "x\n[[ul]]\n[[/ul]]",
            "x\n[[/LI]]",
            "x\n[[/ul_]]",
            "x\n[[/ul]] tail",
            "> [[/li]]\n[[/ul]]",
            "> [[li]]x\n[[/ul]]",
            "x\n[[/li]]\ntail",
            "x\n[[/ul]]\ntail",
            "> * [[/center]]\n",
            "[[/li\u{5b}\u{5b}iftags -x]]x[[/iftags]]]]",
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                let base_parser = base.clone();
                let mut parser = base_parser;
                parser.step_n(index).unwrap();
                let before = parser.current().span_start();
                for list_body in [false, true] {
                    let _ = Parser::<'_, '_>::scan_unquoted_close_shallow_lines(
                        &parser, list_body,
                    );
                    assert_eq!(parser.current().span_start(), before);
                }
                let _ = Parser::<'_, '_>::unquoted_list_close_ahead_after_head(&parser);
                let _ = parser.boundary_is_unquoted_list_close();
                let _ = parser.boundary_is_li_close();
                let _ = parser.has_inline_quoted_unquoted_list_close();
                let _ = parser.has_li_close_before_list_close(1);
                let _ = parser.has_li_close_before_list_close(0);
                let _ = parser.exact_wikidot_li_close_end();
                let _ = parser.wikidot_nested_list_opener_ahead();
                let _ = parser.wikidot_li_non_ending_close_here();
                let _ = parser.wikidot_li_non_ending_close_past_break();
                let _ = parser.wikidot_li_closed_at_shallower_quote_line();
                let _ = parser.wikidot_li_listbody_close_silent(before);
                let _ = parser.wikidot_li_close_disposition_for_item(before, before);
                let _ = parser.wikidot_li_close_disposition_for_item(0, before);
                let _ = parser.has_surplus_quote_list_close(&BLOCK_DIV, 1);
                let _ = parser.has_shallower_quote_list_close(&BLOCK_DIV, 1);
                let _ = parser.has_shallower_quote_li_close(1);
                let _ = parser.has_shallower_quote_text_line(&BLOCK_DIV, 1);
                let _ = parser.has_deeper_blank_row_before_content(&BLOCK_DIV, 1);
                let _ = parser.has_shallower_quote_evaporation(&BLOCK_DIV, 1);
                for rule in [&BLOCK_LI, &BLOCK_UL, &BLOCK_OL, &BLOCK_DIV] {
                    let mut hoist = parser.clone();
                    let _ = hoist.hoist_unquoted_close_shallow_text(rule);
                    assert!(hoist.current().span_start() <= source.len());
                    for literal in [false, true] {
                        let mut quoted = parser.clone();
                        if literal {
                            quoted.install_quote_body_cursor_with_literal_residuals(1);
                        } else {
                            quoted.install_quote_body_cursor(1);
                        }
                        quoted.set_native_blockquote_depth(Some(1));
                        let _ = quoted.shallower_li_quoted_list_close_ahead(rule);
                        let _ = quoted.unquoted_list_close_ahead(rule);
                        let _ = quoted.quote_boundary_starts_body_end(rule);
                        let _ = quoted.has_shallower_quote_list_close(rule, 1);
                        let _ = quoted.has_shallower_quote_text_line(rule, 1);
                        let _ = quoted.has_shallower_quote_evaporation(rule, 1);
                        let _ = quoted.has_shallower_quote_li_close(1);
                        let _ = quoted.has_li_close_before_list_close(1);
                        assert_eq!(quoted.current().span_start(), before);
                    }
                }
                let mut quote_scan = parser.clone();
                quote_scan.set_native_blockquote_depth(Some(2));
                let _ = quote_scan.has_native_blockquote_body_end_with_mode(
                    &BLOCK_ALIGN_CENTER,
                    2,
                    false,
                );
                let _ = quote_scan.has_native_blockquote_body_end_with_mode(
                    &BLOCK_ALIGN_CENTER,
                    2,
                    true,
                );
                let _ = quote_scan.has_native_blockquote_body_end_tolerant(&BLOCK_DIV);
                let _ = quote_scan.has_native_blockquote_body_end(&BLOCK_DIV, 1);
                let mut discarded = parser.clone();
                discarded.set_discarding_hidden_body(true);
                let _ = discarded.wikidot_li_non_ending_close_here();
                let _ = discarded.wikidot_li_non_ending_close_past_break();
            }
        }
        let tokenization = crate::tokenize("[[/li]]");
        let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let mut nonlegacy = Parser::new(&tokenization, &page_info, &wikijump);
        nonlegacy.step().unwrap();
        assert!(!nonlegacy.wikidot_li_closed_at_shallower_quote_line());
        let mut zero_depth = Parser::new(&tokenization, &page_info, &settings);
        zero_depth.step().unwrap();
        zero_depth.set_native_blockquote_depth(Some(0));
        assert!(!zero_depth.wikidot_li_closed_at_shallower_quote_line());
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert_eq!(parser.exact_wikidot_li_close_end(), Some(7));
    }

    #[test]
    fn targeted_parser_truncated_token_boundary_predicates() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::BLOCK_UL;
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let original = crate::tokenize("a\n");
        let mut token_vec = original.tokens().to_vec();
        token_vec.pop();
        let truncated = original.with_tokens(token_vec);
        let base = Parser::new(&truncated, &page_info, &settings);
        let mut parser = base.clone();
        parser.step_n(2).unwrap();
        assert!(!parser.wikidot_next_line_opens_list_break_block());
        assert!(!parser.wikidot_next_line_has_content());
        assert!(!parser.wikidot_next_line_has_content_skipping_blanks());
        assert!(!parser.wikidot_next_line_is_post_list_keep_head());
        assert_eq!(
            parser.wikidot_stash_follower_chrome(),
            WikidotStashFollowerChrome::EndOfInput
        );
        assert!(!parser.boundary_is_unquoted_list_close());
        assert!(!parser.boundary_is_li_close());
        assert!(!parser.at_designated_iftags_end(0));
        assert!(!parser.wikidot_li_non_ending_close_past_break());
        parser.compute_wikidot_li_pairing();
        parser.compute_wikidot_li_cross_scan();
        let mut quoted = parser.clone();
        quoted.install_quote_body_cursor_with_literal_residuals(1);
        assert!(!quoted.shallower_li_quoted_list_close_ahead(&BLOCK_UL));
        assert!(!quoted.unquoted_list_close_ahead(&BLOCK_UL));
        assert!(!quoted.quote_boundary_starts_body_end(&BLOCK_UL));
        let mut parser = base.clone();
        parser.step_n(2).unwrap();
        parser.set_native_blockquote_depth(Some(1));
        assert!(!parser.tab_structure_follows_blank());
        let mut parser = base.clone();
        parser.step_n(2).unwrap();
        assert!(!parser.tab_structure_follows_blank());

        let original = crate::tokenize("\n\u{5b}\u{5b}div");
        let mut token_vec = original.tokens().to_vec();
        token_vec.pop();
        let truncated = original.with_tokens(token_vec);
        let parser = Parser::new(&truncated, &page_info, &settings);
        let mut parser = parser;
        parser.step_n(1).unwrap();
        assert_eq!(
            parser.wikidot_stash_follower_chrome(),
            WikidotStashFollowerChrome::Drop
        );

        let original = crate::tokenize("x\n\n\n");
        let mut token_vec = original.tokens().to_vec();
        token_vec.truncate(3);
        token_vec.push(ExtractedToken::new(Token::LineBreak, "\n", 3..4));
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(2).unwrap();
        parser.set_native_blockquote_depth(Some(1));
        assert!(!parser.tab_structure_follows_blank());

        let original = crate::tokenize(">\n");
        let mut token_vec = original.tokens().to_vec();
        let quote = token_vec[1].clone();
        let input_start = token_vec[0].clone();
        token_vec = vec![
            input_start,
            ExtractedToken::new(Token::ParagraphBreak, "\n", 1..2),
            quote,
        ];
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        parser.set_native_blockquote_depth(Some(1));
        assert!(!parser.tab_structure_follows_blank());

        let original = crate::tokenize("> \n");
        let mut token_vec = original.tokens().to_vec();
        let quote = token_vec[1].clone();
        let whitespace = token_vec[2].clone();
        let input_start = token_vec[0].clone();
        token_vec = vec![
            input_start,
            ExtractedToken::new(Token::ParagraphBreak, "\n", 1..2),
            quote,
            whitespace,
        ];
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        parser.set_native_blockquote_depth(Some(1));
        assert!(!parser.tab_structure_follows_blank());

        let original = crate::tokenize("@@");
        let mut token_vec = original.tokens().to_vec();
        token_vec.pop();
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(!parser.skip_raw_segment());
        assert!(!parser.skip_line_raw_segment());
        let original = crate::tokenize("@@x@@");
        let mut token_vec = original.tokens().to_vec();
        token_vec.pop();
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(!parser.skip_raw_segment());
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(!parser.skip_line_raw_segment());
        let original = crate::tokenize("@@x");
        let mut token_vec = original.tokens().to_vec();
        token_vec.pop();
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(!parser.skip_raw_segment());
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(!parser.skip_line_raw_segment());
    }

    #[test]
    fn wikidot_g3_3458_next_line_predicates_opaque_comment_arms() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::settings::{WikitextMode, WikitextSettings};

        // G3 follow-up (#3458): the post-list scans classify a comment
        // follower by what follows the comment (comment_bridge_end
        // returns Some), but a comment whose closer never appears in the
        // token stream stays opaque (None): it counts as content and is
        // not a keep-class head. The scanner only emits a comment token
        // when a closer exists in the source bytes, so the opaque case
        // is the boundary where the closer is not token-visible; model
        // it with a truncated token stream, the same technique as the
        // truncated boundary predicates test above.
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let original = crate::tokenize("x\n[!-- c --]y");
        let mut token_vec = original.tokens().to_vec();
        let comment_index = token_vec
            .iter()
            .position(|token| token.token == Token::LeftComment)
            .expect("comment token should exist");
        let input_end = token_vec
            .last()
            .cloned()
            .expect("input end token should exist");
        token_vec.truncate(comment_index + 2);
        token_vec.push(input_end);
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(2).unwrap();
        assert_eq!(parser.current().token, Token::LineBreak);
        assert!(parser.wikidot_next_line_has_content());
        assert!(!parser.wikidot_next_line_is_post_list_keep_head());

        // A terminated comment glued to a block head classifies by the
        // head: a div head is a structural boundary, not content.
        let tokenization = crate::tokenize("x\n[!-- c --][[div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(2).unwrap();
        assert_eq!(parser.current().token, Token::LineBreak);
        assert!(!parser.wikidot_next_line_has_content());
        assert!(!parser.wikidot_next_line_is_post_list_keep_head());

        // A terminated comment glued to a heading stays a keep head.
        let tokenization = crate::tokenize("x\n[!-- c --]+ Heading");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(2).unwrap();
        assert_eq!(parser.current().token, Token::LineBreak);
        assert!(parser.wikidot_next_line_is_post_list_keep_head());
    }

    #[test]
    fn targeted_parser_math_and_module_helper_edges() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::{BLOCK_MATH, BLOCK_MODULE};
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        assert!(!Parser::math_body_has_unclosed_opener("x", 5, 1, &[]));
        assert!(!Parser::math_body_has_unclosed_opener(
            "[[math a b]]",
            0,
            12,
            &[],
        ));
        assert!(Parser::math_body_has_unclosed_opener("[[math]]", 0, 8, &[],));
        for text in [
            "[[math]]\n[[/math]]",
            "[[math]]\n[[math]]\n[[/math]]",
            "[[math]] [[math]]\n[[/math]]",
            "a\n[[math]]\n[[/math]]",
            "[[math \"a\"=\"b\"]]\n[[/math]]",
            "[[math]]\n[[/math]]\n[[/math]]\n[[/math]]",
            "x[[math]]x",
        ] {
            for budget in [0usize, 1, 3, 64] {
                let mut memo = std::collections::HashMap::new();
                let mut budget = budget;
                let _ = Parser::wikidot_math_fossil_search_body(
                    text,
                    0,
                    &[],
                    &mut memo,
                    &mut budget,
                );
            }
            let _ = Parser::wikidot_math_later_clean_closer(text, 0);
        }
        assert!(!Parser::wikidot_math_later_clean_closer("[[/math]]\n", 0));
        assert!(!Parser::wikidot_math_later_clean_closer("[[/math]]", 0));
        let crlf = "[[math]]\r\nx\r\n[[/math]]";
        let crlf_body = crlf.find("x").unwrap();
        assert!(
            Parser::wikidot_math_designated_end_with_blocked(crlf, crlf_body, &[],)
                .is_some()
        );
        let odd = "[[math]]\n[[/math]]\n[[/math]]";
        let odd_before = odd.rfind("[[/math]]").unwrap();
        assert!(Parser::wikidot_math_prev_valid_closer(odd, odd_before, &[]).is_some());
        assert!(
            Parser::wikidot_math_designated_end_with_blocked(
                odd,
                odd.find('\n').unwrap() + 1,
                &[],
            )
            .is_some()
        );
        let source = "\u{5b}\u{5b}module foo]]body[[/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(6).unwrap();
        parser.mark_wikidot_module_empty_body();
        assert_eq!(
            parser
                .get_wikidot_module_optional_body(&BLOCK_MODULE)
                .unwrap()
                .as_ref(),
            ""
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(6).unwrap();
        parser.mark_wikidot_module_empty_body();
        parser.skip_wikidot_module_body(&BLOCK_MODULE);
        assert_eq!(parser.current().token, Token::Identifier);
        let source = "\u{5b}\u{5b}module foo]]\nbody\n[[/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(6).unwrap();
        assert!(
            parser
                .get_wikidot_module_optional_body(&BLOCK_MODULE)
                .unwrap()
                .contains("body")
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(6).unwrap();
        parser.skip_wikidot_module_body(&BLOCK_MODULE);
        assert!(parser.current().span_start() > 0);
        let source = "\u{5b}\u{5b}module foo]]\n\u{5b}\u{5b}module inner]]\nx\n[[/module]]\n[[/module]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(6).unwrap();
        assert_eq!(
            parser
                .get_wikidot_module_optional_body(&BLOCK_MODULE)
                .unwrap()
                .as_ref(),
            ""
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(6).unwrap();
        let before = parser.current().span_start();
        parser.skip_wikidot_module_body(&BLOCK_MODULE);
        assert_eq!(parser.current().span_start(), before);
        let source = "[[math]]x\n[[/math]]";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(4).unwrap();
        assert_eq!(parser.get_math_body_text(&BLOCK_MATH).unwrap().trim(), "x");
    }

    #[test]
    fn targeted_parser_body_context_quote_and_wikijump_sweeps() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::{
            BLOCK_COLLAPSIBLE, BLOCK_DIV, BLOCK_IFTAGS, BLOCK_LI, BLOCK_NOTE,
            BLOCK_TABVIEW, BLOCK_UL,
        };
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "> a\n> b\n",
            "> a\n\n> b\n",
            "> [[/div]]\n",
            "> x [[/div]] y\n",
            "> \u{5b}\u{5b}div]]\n> x\n> [[/div]]\n",
            ">> a\n> b\n",
            "> a\n>> b\n",
            "> [[/ul]]\n",
            "> * [[/ul]]\n",
            "> [[/li]]\n",
            "> [[/note]]\n",
            "> [[/tabview]]\n",
            "> [[/collapsible]]\n",
            "> [!--c--]\n> [[/div]]\n",
            "> x\n\nplain\n",
            "> \u{5b}\u{5b}iftags -x]]a[[/iftags]]\n",
            "> [[=]]x[[/=]]\n",
            "[[/div]] trailing",
            "[[/div]]\n\n",
            "> a\\\n> b\n",
        ];
        let rules = [
            &BLOCK_DIV,
            &BLOCK_COLLAPSIBLE,
            &BLOCK_NOTE,
            &BLOCK_LI,
            &BLOCK_UL,
            &BLOCK_TABVIEW,
            &BLOCK_IFTAGS,
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                for rule in rules {
                    for depth in [1_usize, 2] {
                        for as_paragraphs in [false, true] {
                            for body_start in
                                [BlockBodyStart::Inline, BlockBodyStart::NextPhysicalLine]
                            {
                                let mut parser = base.clone();
                                parser.step_n(index).unwrap();
                                parser.set_native_blockquote_depth(Some(depth));
                                let _ = parser.get_body_elements_with_context(
                                    rule,
                                    as_paragraphs,
                                    body_start,
                                    Some(0),
                                );
                                assert!(parser.current().span_start() <= source.len());
                                let mut parser = base.clone();
                                parser.step_n(index).unwrap();
                                parser.set_native_blockquote_depth(Some(depth));
                                parser.install_quote_body_cursor(depth);
                                let _ = parser
                                    .get_body_elements_with_literal_quote_context(
                                        rule,
                                        as_paragraphs,
                                        body_start,
                                        Some(0),
                                    );
                                assert!(parser.current().span_start() <= source.len());
                                let mut parser = base.clone();
                                parser.step_n(index).unwrap();
                                parser.set_native_blockquote_depth(Some(depth));
                                let _ = parser
                                    .discard_body_elements_with_literal_quote_context(
                                        rule, body_start,
                                    );
                                assert!(parser.current().span_start() <= source.len());
                            }
                        }
                    }
                }
            }
        }
        let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "\u{5b}\u{5b}div]]\nx\n[[/div]]",
            "\u{5b}\u{5b}div]]\nx\n\n y\n[[/div]]",
            "\u{5b}\u{5b}div]]\n[[/div]]",
            "[[/div]]",
            "[[/li]]",
            "\u{5b}\u{5b}div]]\n[[li]]x[[/li]]\n[[/div]]",
        ] {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &wikijump);
            for index in 1..tokenization.tokens().len() {
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                let _ = parser.get_body_element_segments(&BLOCK_DIV);
                assert!(parser.current().span_start() <= source.len());
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                parser.install_quote_body_cursor(1);
                let _ = parser.get_body_element_segments_internal(&BLOCK_DIV);
                assert!(parser.current().span_start() <= source.len());
            }
        }
    }
    #[test]
    fn targeted_parser_split_head_region_and_quote_helper_sweeps() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::collect::CommentElidedText;
        use crate::parsing::rule::impls::block::blocks::{
            BLOCK_DIV, BLOCK_LI, BLOCK_OL, BLOCK_SPAN, BLOCK_UL,
        };
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let count = [(5usize, false, ParagraphSplitKind::Paragraph)];
        let mut segments = vec![vec![crate::tree::Element::LineBreak]];
        let mut segment_safe = vec![true];
        let mut segment_kinds = vec![ParagraphSplitKind::Paragraph];
        distribute_paragraph_split(
            &mut segments,
            Some(&mut segment_safe),
            Some(&mut segment_kinds),
            vec![crate::tree::Element::LineBreak],
            &count[..],
        );
        assert!(!segment_safe[0]);
        assert_eq!(segments.len(), 1);
        let count = [(1usize, false, ParagraphSplitKind::Paragraph)];
        let mut segments = vec![Vec::new()];
        let mut segment_safe = vec![true];
        let mut segment_kinds = vec![ParagraphSplitKind::Paragraph];
        distribute_paragraph_split(
            &mut segments,
            Some(&mut segment_safe),
            Some(&mut segment_kinds),
            vec![crate::tree::Element::LineBreak],
            &count[..],
        );
        assert!(!segment_safe[0]);
        let mut gate_segments = vec![QuoteGateSegment {
            elements: Vec::new(),
            paragraph_safe: true,
            kind: QuoteGateSegmentKind::InRun,
            boundary: QuoteGateBoundary::Start,
            split_kind: ParagraphSplitKind::Paragraph,
        }];
        distribute_quote_gate_split(
            &mut gate_segments,
            vec![crate::tree::Element::LineBreak],
            &count[..],
        );
        assert!(!gate_segments[0].paragraph_safe);
        let count = [(5usize, false, ParagraphSplitKind::Paragraph)];
        distribute_quote_gate_split(
            &mut gate_segments,
            vec![crate::tree::Element::LineBreak],
            &count[..],
        );
        assert_eq!(gate_segments.len(), 1);
        let count = [
            (1usize, true, ParagraphSplitKind::Paragraph),
            (1usize, false, ParagraphSplitKind::Paragraph),
        ];
        distribute_paragraph_split(
            &mut segments,
            Some(&mut segment_safe),
            Some(&mut segment_kinds),
            vec![
                crate::tree::Element::LineBreak,
                crate::tree::Element::LineBreak,
            ],
            &count[..],
        );
        distribute_quote_gate_split(
            &mut gate_segments,
            vec![
                crate::tree::Element::LineBreak,
                crate::tree::Element::LineBreak,
            ],
            &count[..],
        );
        assert_eq!(gate_segments.len(), 2);

        assert!(!wikidot_attribute_value_raw_elides("@<a\nb>@"));
        assert!(wikidot_attribute_value_raw_elides("@@x@@"));
        assert!(wikidot_attribute_value_raw_elides("``x``"));
        assert!(!wikidot_attribute_value_raw_elides("plain @ text"));
        let source = "  a [!--c--] b=\"1\"";
        let field = CommentElidedText::new(
            source,
            0..source.len(),
            std::slice::from_ref(&(4..12)).to_vec(),
        )
        .with_segments(vec![0..1, 5..7]);
        let arguments = parse_wikidot_date_attribute_field(&field, &|| None);
        assert!(!arguments.is_empty());
        let source = "a=\"1\"";
        let field = CommentElidedText::new(source, 0..source.len(), Vec::new());
        assert_eq!(
            parse_wikidot_date_attribute_field(&field, &|| None)
                .get("a")
                .as_deref(),
            Some("1")
        );
        let tokenization = crate::tokenize("]]]");
        let base = Parser::new(&tokenization, &page_info, &settings);
        let mut parser = base.clone();
        parser.step_n(1).unwrap();
        assert!(!wikidot_head_rejects_triple_close(&parser, 100));
        assert!(!wikidot_head_rejects_triple_close(&parser, 0));
        let mut parser = base.clone();
        parser.step_n(tokenization.tokens().len() - 1).unwrap();
        assert!(wikidot_module_head_terminator_ends_line(&parser));
        let original = crate::tokenize("\"");
        let mut token_vec = original.tokens().to_vec();
        token_vec.pop();
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(wikidot_line_greedy_head_is_usable(&parser));
        let original = crate::tokenize("]]x");
        let mut token_vec = original.tokens().to_vec();
        token_vec.pop();
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(wikidot_line_greedy_head_is_usable(&parser));
        let original = crate::tokenize("x");
        let mut token_vec = original.tokens().to_vec();
        token_vec.pop();
        let truncated = original.with_tokens(token_vec);
        let mut parser = Parser::new(&truncated, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(wikidot_line_greedy_head_is_usable(&parser));

        let region_sources = [
            "!! a\n",
            "\u{5b}\u{5b}div]]!!",
            "\u{5b}\u{5b}div spacing]]!!",
            "\u{5b}\u{5b}div [!--c--]]]",
            "\u{5b}\u{5b}div [!--open",
            "\u{5b}\u{5b}div x]]",
            " \u{5b}\u{5b}div]]",
            "\u{5b}\u{5b}div]] \u{5b}\u{5b}div]]",
            "\u{5b}\u{5b}iftags -x]]x[[/iftags]]!!",
            "[[ /div ]]",
            "\u{00e9}\u{5b}\u{5b}div]]",
        ];
        for source in region_sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                let mut parser = base.clone();
                parser.step_n(index).unwrap();
                for flag_star in [false, true] {
                    let _ = parser.wikidot_head_space_region(0, flag_star);
                    let _ = parser.wikidot_head_space_region(1, flag_star);
                    let _ = parser.wikidot_head_space_region(3, flag_star);
                }
                let _ = parser.wikidot_head_region_is_empty(0);
                let _ = parser.wikidot_head_region_is_empty(1);
                let _ = parser.wikidot_head_region_is_empty(3);
                let _ = wikidot_module_head_terminator_ends_line(&parser);
                let _ = wikidot_head_rejects_triple_close(&parser, 0);
                let _ = wikidot_line_greedy_head_is_usable(&parser);
                let _ = wikidot_attribute_value_raw_elides(source);
            }
        }
        let tokenization = crate::tokenize("\u{5b}\u{5b}div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(3).unwrap();
        assert!(matches!(
            parser.wikidot_head_space_region(4, false),
            WikidotHeadSpaceRegion::Other
        ));
        assert_eq!(parser.wikidot_head_region_is_empty(4), None);

        let quote_sources = [
            "> x\n> [[/ul]]\n",
            "> x\n>> [[/ul]]\n",
            ">> x\n> [[/ul]]\n",
            "> [[li]]\n> x\n> [[/ul]]\n",
            "> [[li]]\n> [[/ul]]\n",
            "> x\n\n> [[/ul]]\n",
            ">> [[li]]\n>>> \n>> x\n> [[/ul]]\n",
            ">> [[li]]\n>>>>>  \n>> x\n> [[/li]]\n",
            "> [[/li]]\n> [[/ul]]\n",
            "> x\n[[/ul]]\n",
            "[[li]]\nx\n[[/ul]]",
            "x\n[[/li]]\n[[/ul]]",
            "> x\n> [[li]]\n>> y\n> [[/ul]]\n",
            ">> x\n> y\n> [[/ul]]\n",
            "> [[ul]]\n> \n> [[/ul]]\n",
            "> [[li]]\n> [[/li]]\n> [[/ul]]\n",
            ">> [[/li]]\n> [[/ul]]\n",
            "> [[/ul]] tail\n",
            "x\n\n[[/li]]\n",
            "[[/div]]\n",
        ];
        let rules = [&BLOCK_LI, &BLOCK_UL, &BLOCK_OL, &BLOCK_DIV, &BLOCK_SPAN];
        for source in quote_sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                for rule in rules {
                    let mut parser = base.clone();
                    parser.step_n(index).unwrap();
                    let before = parser.current().span_start();
                    for depth in [0usize, 1, 2] {
                        let _ = parser.has_surplus_quote_list_close(rule, depth);
                        let _ = parser.has_shallower_quote_list_close(rule, depth);
                        let _ = parser.has_shallower_quote_li_close(depth);
                        let _ = parser.has_shallower_quote_text_line(rule, depth);
                        let _ = parser.has_deeper_blank_row_before_content(rule, depth);
                        let _ = parser.has_shallower_quote_evaporation(rule, depth);
                        let start = parser.clone();
                        let _ = parser.shallower_text_region_has_quoted_list_close(
                            rule, depth, &start, false,
                        );
                        let _ = parser.shallower_text_region_list_close_depth(
                            rule, depth, &start, false,
                        );
                    }
                    let _ = Parser::<'_, '_>::line_contains_li_head(&parser);
                    let _ = parser.headless_unquoted_close_region(rule);
                    let _ = Parser::<'_, '_>::row_has_block_marker(&parser);
                    let _ = parser.headless_depth0_close_follower(rule);
                    let _ = parser.evaporation_blank_prefix_armed(rule, 1);
                    let _ = parser.quotes_then_block_end(rule);
                    let _ = parser.wikidot_div_has_compatible_close(before);
                    let _ = parser.wikidot_span_has_compatible_close(before);
                    let _ = parser.has_two_body_end_blocks(rule);
                    let _ = parser.has_two_body_end_blocks(rule);
                    let _ = parser.has_body_end_block_on_line(rule);
                    let _ = parser.has_body_end_block_on_line(rule);
                    let mut literal = parser.clone();
                    literal.install_quote_body_cursor_with_literal_residuals(1);
                    literal.set_native_blockquote_depth(Some(1));
                    let _ = literal.shallower_text_list_close_ahead(rule);
                    let _ = literal.shallower_text_list_close_depth_ahead(rule);
                    let _ = literal.evaporation_list_close_ahead_depth(rule);
                    let mut marks = parser.clone();
                    let _ = marks.take_quoted_closer_marks();
                    assert!(marks.current().span_start() <= source.len());
                    let surplus = parser.clone();
                    let mut segment = Vec::new();
                    surplus.extend_noblank_ulc_surplus(&mut segment, false);
                    surplus.extend_noblank_ulc_surplus(&mut segment, true);
                    assert!(surplus.current().span_start() <= source.len());
                }
            }
        }
        let elements = vec![Cow::Borrowed(">>")];
        assert!(Parser::noblank_deeper_close_prefix(&elements).is_some());
        let elements = vec![Cow::Borrowed(" ")];
        assert!(Parser::noblank_deeper_close_prefix(&elements).is_none());
    }
    #[test]
    fn targeted_parser_head_block_termination_and_sentinel_sweeps() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::rule::impls::block::blocks::{
            BLOCK_BIBLIOGRAPHY, BLOCK_CODE, BLOCK_DIV, BLOCK_FOOTNOTE, BLOCK_IFTAGS,
            BLOCK_LI, BLOCK_MATH, BLOCK_OL, BLOCK_SPAN, BLOCK_UL,
        };
        use crate::settings::{WikitextMode, WikitextSettings};
        use crate::tree::AcceptsPartial;

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let sources = [
            "\u{5b}\u{5b}div]]x[[/div]]",
            "\u{5b}\u{5b}div spacing]]body[[/div]]",
            "\u{5b}\u{5b}div]]x[[/div]]y[[/div]]",
            "[[div_]]x[[/div]]",
            "[[span_]]]x[[/span]]",
            "[[span_]]]x[[/span_]]]",
            "[[/div]]",
            "[[/div]] tail",
            "[[/div]]\nnext",
            "[[/span]]",
            "[[/li]]",
            "[[/ul]]",
            "[[/ol]]",
            "[[/table]]\n[[/row]]\n[[/cell]]\n[[/ul]]\n[[li]]",
            "\u{5b}\u{5b}div]][!--x--]",
            "\u{5b}\u{5b}div]][!--open",
            "[!--x--]",
            "[!--open",
            "[[date a b]]",
            "[[math]]x[[/math]][[/math]]",
            "[[code]]x[[/code]]x",
            "[[code]]x[[/code]] ",
            "[[bibliography]]x[[/bibliography]]",
            "[[footnote]]x[[/footnote]]",
            "\u{5b}\u{5b}div]]x[[/div]]",
            "x[[/div]]y",
            "\u{000b}\u{5b}\u{5b}div]]x[[/div]]",
            "\u{5b}\u{5b}div\n]]x[[/div]]",
            "\u{5b}\u{5b}div [!--c--] ]]x[[/div]]",
            "[[bogus]]x[[/bogus]]",
        ];
        let rules = [
            &BLOCK_DIV,
            &BLOCK_SPAN,
            &BLOCK_LI,
            &BLOCK_UL,
            &BLOCK_OL,
            &BLOCK_MATH,
            &BLOCK_CODE,
            &BLOCK_BIBLIOGRAPHY,
            &BLOCK_FOOTNOTE,
            &BLOCK_IFTAGS,
        ];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            let base_jump = Parser::new(&tokenization, &page_info, &wikijump);
            for index in 1..tokenization.tokens().len() {
                for rule in rules {
                    let mut parser = base.clone();
                    parser.step_n(index).unwrap();
                    let _ = parser.get_head_word(ParseErrorKind::BlockMissingName);
                    let _ = parser.get_head_word_raw(ParseErrorKind::BlockMissingName);
                    let _ = parser.get_block_name(false);
                    let _ = parser.get_block_name(true);
                    let _ = parser.get_block_name_after_end_marker();
                    let _ = parser.get_end_block();
                    let _ = parser.get_wikidot_block_name_with_residual_opener();
                    let _ = parser.get_wikidot_end_block_with_residual();
                    let _ = parser.get_wikidot_fused_end_block(rule);
                    let _ = parser.wikidot_fused_end_block_ahead(rule);
                    let _ = parser.wikidot_body_closed_with_fused_close(rule);
                    let _ = parser.skip_head_discarded_controls();
                    let _ = parser.at_wikidot_code_close_terminator();
                    let _ = parser.wikidot_module_closer_starts_line();
                    let _ = parser.at_blank_line_remainder();
                    let _ = parser.at_wikidot_vertical_control_remainder();
                    let _ = parser.math_closer_starts_line();
                    let _ = parser.wikidot_html_closer_boundary_ahead();
                    let mut first = true;
                    for _ in 0..2 {
                        for restrict in [false, true] {
                            for inline in [false, true] {
                                let _ = parser
                                    .verify_end_block(first, rule, restrict, inline);
                            }
                        }
                        first = false;
                    }
                    let _ = parser.take_wikidot_crossed_tail_sentinel("x");
                    let _ = parser.take_wikidot_crossed_tail_sentinel(
                        crate::preproc::WIKIDOT_CROSSED_BARE_TAIL_SENTINEL,
                    );
                    let _ = parser.wikidot_yield_orphan_close_here();
                    parser.record_wikidot_yield_orphan_closes(1, 1);
                    parser.record_wikidot_yield_orphan_closes(0, 1);
                    parser.record_wikidot_yield_orphan_closes(1, 0);
                    let before = parser.current().span_start();
                    let _ = parser.wikidot_div_has_compatible_close(before);
                    let _ = parser.wikidot_span_has_compatible_close(before);
                    let mut partial = base.clone();
                    partial.step_n(index).unwrap();
                    partial.set_accepts_partial(AcceptsPartial::ListItem);
                    partial.set_accepts_partial_depth(1);
                    let _ = partial.terminate_at_wikidot_list_close(rule, true);
                    let _ = partial.terminate_at_wikidot_list_close(rule, false);
                    let mut partial_none = base.clone();
                    partial_none.step_n(index).unwrap();
                    let _ = partial_none.terminate_at_wikidot_list_close(rule, false);
                }
                for rule in rules {
                    let mut parser = base_jump.clone();
                    parser.step_n(index).unwrap();
                    let _ = parser.get_head_word(ParseErrorKind::BlockMissingName);
                    let _ = parser.get_head_word_raw(ParseErrorKind::BlockMissingName);
                    let _ = parser.get_block_name(false);
                    let _ = parser.get_end_block();
                    let _ = parser.verify_end_block(true, rule, false, false);
                    let _ = parser.wikidot_fused_end_block_ahead(rule);
                    let _ = parser.get_wikidot_fused_end_block(rule);
                }
            }
        }
        let tokenization = crate::tokenize("[[span_]]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert_eq!(
            parser
                .get_wikidot_block_name_with_residual_opener()
                .map(|(name, in_head)| (name.to_owned(), in_head)),
            Ok(("span_".to_owned(), false))
        );
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(!parser.wikidot_fused_end_block_ahead(&BLOCK_DIV));
        let tokenization = crate::tokenize("[[/div");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(parser.wikidot_module_closer_starts_line());
        assert!(parser.get_wikidot_fused_end_block(&BLOCK_DIV).is_err());
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(1).unwrap();
        assert!(!parser.wikidot_module_closer_starts_line());
        let tokenization = crate::tokenize("\u{5b}\u{5b}div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step_n(tokenization.tokens().len() - 1).unwrap();
        assert!(parser.at_wikidot_code_close_terminator());
    }
    #[test]
    fn targeted_parser_consume_body_no_paragraphs_states() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::parsing::parser::{
            QuoteBoundaryBodyMode, UnquotedCloseAftermath, UnquotedListKind,
        };
        use crate::parsing::rule::impls::block::blocks::{
            BLOCK_DIV, BLOCK_LI, BLOCK_OL, BLOCK_TABVIEW, BLOCK_UL,
        };
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let sources = [
            "> [[li]]\n> x\n> [[/ul]]\n",
            "> x\n\n> [[/ul]]\n",
            "> [[li]]\n> [[/li]]\n> [[/ul]]\n",
            "> [[li]]\n>> y\n> x\n> [[/ul]]\n",
            "> [[ul]]\n> \n> [[/ul]]\n",
            ">> [[li]]\n> x\n> [[/ul]]\n",
            "> x\n> [[/li]]\n> [[/ul]]\n",
            "[[/ul]]\n",
            "x\n[[/ul]]\n",
            "* x\n[[/li]]\n[[/ul]]",
            "> [[li]]\n> [[/ul]]\n",
            "> \u{5b}\u{5b}div]]x[[/div]]\n",
            "> \u{5b}\u{5b}tabview]]\n> \n> [[/tabview]]\n",
            "x\n\n[[/li]]\n",
            "> * [[/ul]]\n",
            "* \u{5b}\u{5b}div]]x[[/div]]\n[[/ul]]",
            "> [[li]]\n> x\n> [[/ul]] tail\n",
        ];
        let rules = [&BLOCK_LI, &BLOCK_UL, &BLOCK_OL, &BLOCK_DIV, &BLOCK_TABVIEW];
        for source in sources {
            let tokenization = crate::tokenize(source);
            let base = Parser::new(&tokenization, &page_info, &settings);
            for index in 1..tokenization.tokens().len() {
                for rule in rules {
                    for (restrict, inline) in
                        [(false, false), (true, false), (false, true), (true, true)]
                    {
                        let mut parser = base.clone();
                        parser.step_n(index).unwrap();
                        parser.install_quote_body_cursor_with_literal_residuals(1);
                        parser.set_native_blockquote_depth(Some(1));
                        let _ = parser.consume_body_no_paragraphs(
                            rule,
                            restrict,
                            inline,
                            |_| {},
                        );
                        assert!(parser.current().span_start() <= source.len());
                        let mut parser = base.clone();
                        parser.step_n(index).unwrap();
                        parser.install_quote_body_cursor(1);
                        parser.set_native_blockquote_depth(Some(1));
                        parser.replace_wikidot_quote_boundary_body_mode(
                            QuoteBoundaryBodyMode {
                                shallower_li: true,
                                shallower_text: true,
                                blank_in_li_body: true,
                                blank_in_li_body_quoted_close: true,
                                evaporation: true,
                            },
                        );
                        parser.set_wikidot_quote_boundary_li_auto_close();
                        parser.set_wikidot_quote_boundary_quoted_li_close();
                        parser.set_wikidot_merge_follow();
                        let _ = parser.consume_body_no_paragraphs(
                            rule,
                            restrict,
                            inline,
                            |_| {},
                        );
                        assert!(parser.current().span_start() <= source.len());
                        let mut parser = base.clone();
                        parser.step_n(index).unwrap();
                        parser.install_quote_body_cursor_with_literal_residuals(1);
                        parser.set_native_blockquote_depth(Some(1));
                        parser.set_wikidot_pending_unquoted_evaporation_close(Some(
                            UnquotedCloseAftermath::HeadlessHoisted {
                                list: UnquotedListKind::Ul,
                                close_span: 0,
                            },
                        ));
                        parser.set_wikidot_quote_boundary_li_auto_close();
                        let _ = parser.consume_body_no_paragraphs(
                            rule,
                            restrict,
                            inline,
                            |_| {},
                        );
                        assert!(parser.current().span_start() <= source.len());
                        let mut parser = base.clone();
                        parser.step_n(index).unwrap();
                        parser.install_quote_body_cursor_with_literal_residuals(1);
                        parser.set_native_blockquote_depth(Some(1));
                        parser.set_wikidot_pending_unquoted_evaporation_close(Some(
                            UnquotedCloseAftermath::HeadlessEmpty {
                                list: UnquotedListKind::Ol,
                                close_span: parser.current().span_start(),
                            },
                        ));
                        parser.set_wikidot_quote_boundary_li_auto_close();
                        parser.set_wikidot_tab_quote_ejection(true);
                        parser.set_wikidot_tabview_ejected(true);
                        let _ = parser.consume_body_no_paragraphs(
                            rule,
                            restrict,
                            inline,
                            |_| {},
                        );
                        assert!(parser.current().span_start() <= source.len());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod residual_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::parser::{UnquotedListKind, WikidotLiHead};
    use crate::parsing::rule::impls::block::blocks::{
        BLOCK_CODE, BLOCK_COLLAPSIBLE, BLOCK_DATE, BLOCK_DIV, BLOCK_FOOTNOTE, BLOCK_HTML,
        BLOCK_IFTAGS, BLOCK_IMAGE, BLOCK_LI, BLOCK_MATH, BLOCK_MODULE, BLOCK_OL,
        BLOCK_UL,
    };
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::AcceptsPartial;

    fn page_settings(layout: Layout) -> (PageInfo<'static>, WikitextSettings) {
        (
            PageInfo::dummy(),
            WikitextSettings::from_mode(WikitextMode::Page, layout),
        )
    }

    fn tok(
        token: Token,
        slice: &'static str,
        span: std::ops::Range<usize>,
    ) -> ExtractedToken {
        let end = if span.end == span.start + slice.len() {
            span.end
        } else {
            span.start + slice.len()
        };
        ExtractedToken::new(token, slice, span.start..end)
    }

    #[test]
    fn residual_direct_guards_and_attribute_helpers() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let base = crate::tokenize("x");
        let synthetic =
            base.with_tokens(vec![tok(Token::LeftBlock, "\u{5b}\u{5b}", 1..2)]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!wikidot_head_at_user(&parser));

        let base = crate::tokenize("\u{5b}\u{5b}/a]]");
        let mut tokens = base.tokens().to_vec();
        let last = tokens.last_mut().expect("input end");
        last.set_span(0..0);
        let synthetic = base.with_tokens(tokens);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.step().expect("left block end");
        assert_eq!(
            try_consume_wikidot_earlier_construct(&mut parser, false, false).ok(),
            Some(false),
        );

        let mut output = String::new();
        push_wikidot_attribute_plain(&mut output, "abcdef", 0..6, &[2..3, 4..5, 8..9]);
        assert_eq!(output, "abdf");
        let mut output = String::new();
        push_wikidot_attribute_plain(&mut output, "abcdef", 0..6, &[0..2, 1..4]);
        assert_eq!(output, "ef");

        let counts = [(1usize, true, ParagraphSplitKind::Paragraph)];
        let mut segments = vec![Vec::new()];
        let mut empty_safe: Vec<bool> = Vec::new();
        distribute_paragraph_split(
            &mut segments,
            Some(&mut empty_safe),
            None,
            Vec::new(),
            &counts,
        );
        assert_eq!(segments.len(), 1);

        let base = crate::tokenize("[!--");
        let synthetic = base.with_tokens(vec![tok(Token::LeftComment, "[!--", 0..4)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        assert_eq!(
            parser.take_wikidot_crossed_tail_sentinel("x").ok(),
            Some(false),
        );

        let base = crate::tokenize("\u{000b} x");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::DiscardedControl {
            parser.step().expect("control token");
        }
        assert_eq!(parser.skip_head_discarded_controls().ok(), Some(()));
        assert_eq!(parser.current().token, Token::Identifier);

        let (_, wikijump) = page_settings(Layout::Wikijump);
        let base = crate::tokenize("\u{5b}\u{5b}\u{5b}!--");
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 0..2),
            tok(Token::LeftComment, "[!--", 2..6),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &wikijump);
        parser.step().expect("left block");
        parser
            .get_optional_token(Token::LeftBlock)
            .expect("second block");
        assert!(
            parser
                .get_head_word(ParseErrorKind::BlockMissingName)
                .is_err()
        );

        let source =
            "\u{5b}\u{5b}foot\u{5b}\u{5b}iftags -zzz]]a b\u{5b}\u{5b}/iftags]]note]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.set_block(&BLOCK_DATE);
        parser.step().expect("left block");
        parser
            .get_optional_token(Token::LeftBlock)
            .expect("block marker");
        parser.get_optional_space().expect("space");
        assert_eq!(
            parser
                .get_head_word(ParseErrorKind::BlockMissingName)
                .map(|(name, _)| name.into_owned())
                .ok(),
            Some("foota".to_owned()),
        );

        let base = crate::tokenize("\u{5b}\u{5b}/div]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        assert!(parser.get_wikidot_fused_end_block(&BLOCK_DIV).is_err());
    }

    #[test]
    fn residual_verify_end_block_edges() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let base = crate::tokenize("= \u{5b}\u{5b}/div]] \n");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Equals {
            parser.step().expect("equals");
        }
        assert!(
            parser
                .verify_end_block(true, &BLOCK_DIV, false, false)
                .is_some()
        );

        let base = crate::tokenize("\u{5b}\u{5b}/iftags_]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        parser.set_discarding_hidden_body(true);
        assert!(
            parser
                .verify_end_block(true, &BLOCK_IFTAGS, false, false)
                .is_none()
        );

        let base = crate::tokenize("\u{5b}\u{5b}/=]]x");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        parser.enter_wikidot_center_body();
        parser.install_quote_body_cursor_at_current_line(1);
        assert!(
            parser
                .verify_end_block(true, &BLOCK_COLLAPSIBLE, true, false)
                .is_none()
        );

        let base = crate::tokenize("\u{5b}\u{5b}/ footnote]]");
        let tokens: Vec<ExtractedToken> = base
            .tokens()
            .iter()
            .filter(|token| token.token != Token::Whitespace)
            .cloned()
            .collect();
        let synthetic = base.with_tokens(tokens);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        assert!(
            parser
                .verify_end_block(true, &BLOCK_FOOTNOTE, false, false)
                .is_none()
        );
    }

    #[test]
    fn residual_truncated_scan_errors() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let sources = [
            "> a\n> \u{5b}\u{5b}/ul]]\n",
            "> \u{5b}\u{5b}li]]\n> x\n> \u{5b}\u{5b}/li]]\n> \u{5b}\u{5b}/ul]]\n",
            "x\n\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n",
            "> \u{5b}\u{5b}/li]]\n> \u{5b}\u{5b}/ul]]\n",
            "\u{5b}\u{5b}li]]\n> * a\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n",
            "> * \u{5b}\u{5b}/center]]\n> \u{5b}\u{5b}/li]]\n",
            "> \u{5b}\u{5b}iftags -x]]\n> x\n> \u{5b}\u{5b}/iftags]]\n",
            "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]x\n\u{5b}\u{5b}/ul]]\n",
        ];
        let rules = [
            &BLOCK_DIV,
            &BLOCK_LI,
            &BLOCK_UL,
            &BLOCK_IFTAGS,
            &BLOCK_COLLAPSIBLE,
        ];
        for source in sources {
            let original = crate::tokenize(source);
            for cut in 1..original.tokens().len() {
                let tokens = original.tokens()[..cut].to_vec();
                let truncated = original.with_tokens(tokens);
                let base = Parser::new(&truncated, &page_info, &settings);
                for index in 1..truncated.tokens().len() {
                    let mut parser = base.clone();
                    parser.step_n(index).expect("index exists");
                    let before = parser.current().span_start();
                    let scan = parser.clone();
                    scan.record_wikidot_yield_orphan_closes(1, 1);
                    scan.compute_wikidot_li_pairing();
                    scan.compute_wikidot_li_cross_scan();
                    let _ = scan.wikidot_li_close_before_floor(1, 0);
                    let _ = scan.wikidot_li_blank_is_trailing(&BLOCK_LI);
                    let mut quote = parser.clone();
                    quote.set_native_blockquote_depth(Some(1));
                    quote.install_quote_body_cursor(1);
                    for rule in rules {
                        let _ = quote.has_surplus_quote_list_close(rule, 1);
                        let _ = quote.has_shallower_quote_list_close(rule, 1);
                        let _ = quote.has_shallower_quote_li_close(1);
                        let _ = quote.has_shallower_quote_text_line(rule, 1);
                        let _ = quote.has_deeper_blank_row_before_content(rule, 1);
                        let _ = quote.has_shallower_quote_evaporation(rule, 1);
                        let _ = quote.evaporation_blank_prefix_armed(rule, 1);
                        let _ = quote.shallower_text_list_close_ahead(rule);
                        let _ = quote.shallower_text_list_close_depth_ahead(rule);
                        let _ = quote.evaporation_list_close_ahead_depth(rule);
                        let _ = quote.has_li_close_before_list_close(1);
                        let _ = quote.shallower_li_quoted_list_close_ahead(rule);
                        let _ = quote.has_inline_quoted_unquoted_list_close();
                        let _ = quote.quotes_then_block_end(rule);
                        let _ = quote.headless_unquoted_close_region(rule);
                        let _ = quote.headless_depth0_close_follower(rule);
                        let _ = quote.shallower_text_region_has_quoted_list_close(
                            rule, 1, &parser, false,
                        );
                        let _ = quote.shallower_text_region_list_close_depth(
                            rule, 1, &parser, false,
                        );
                        let _ = Parser::<'_, '_>::scan_unquoted_close_shallow_lines(
                            &parser, false,
                        );
                        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(
                            &parser, false,
                        );
                        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(
                            &parser, true,
                        );
                        let _ = Parser::<'_, '_>::unquoted_list_close_ahead_after_head(
                            &parser,
                        );
                        let mut hoist = parser.clone();
                        let _ = hoist.hoist_unquoted_close_shallow_text(rule);
                    }
                    let _ = Parser::<'_, '_>::line_contains_li_head(&parser);
                    let _ = Parser::<'_, '_>::row_has_block_marker(&parser);
                    let mut surplus = parser.clone();
                    surplus.set_native_blockquote_depth(Some(1));
                    let mut segment = Vec::new();
                    surplus.extend_noblank_ulc_surplus(&mut segment, false);
                    surplus.extend_noblank_ulc_surplus(&mut segment, true);
                    let _ = parser.tab_structure_follows_blank();
                    assert_eq!(parser.current().span_start(), before);
                }
            }
        }
    }

    #[test]
    fn residual_truncated_synthetic_predicates() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        for (token, source) in [
            (tok(Token::LeftBlock, "\u{5b}\u{5b}", 0..2), "\u{5b}\u{5b}"),
            (
                tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 0..3),
                "\u{5b}\u{5b}/",
            ),
            (tok(Token::Identifier, "x", 0..1), "x"),
            (tok(Token::LineBreak, "\n", 0..1), "\n"),
            (tok(Token::Whitespace, " ", 0..1), " "),
            (tok(Token::Quote, ">", 0..1), ">"),
        ] {
            let synthetic = crate::tokenize(source).with_tokens(vec![token]);
            let parser = Parser::new(&synthetic, &page_info, &settings);
            parser.record_wikidot_yield_orphan_closes(1, 1);
            parser.compute_wikidot_li_pairing();
            parser.compute_wikidot_li_cross_scan();
            let _ = parser.wikidot_li_close_before_floor(1, 0);
            let _ = parser.wikidot_li_blank_is_trailing(&BLOCK_LI);
            let mut partial = parser.clone();
            partial.set_accepts_partial(AcceptsPartial::ListItem);
            let _ = partial.terminate_at_wikidot_list_close(&BLOCK_DIV, false);
            let _ = parser.has_native_blockquote_body_end_with_mode(&BLOCK_DIV, 1, true);
            let _ = parser.wikidot_head_space_region(0, false);
            let _ = parser.wikidot_head_region_is_empty(0);
            let mut quote = parser.clone();
            quote.install_quote_body_cursor_with_literal_residuals(1);
            let _ = quote.quotes_then_block_end(&BLOCK_LI);
        }

        let base = crate::tokenize("> ");
        let synthetic = base.with_tokens(vec![
            tok(Token::Quote, ">", 0..1),
            tok(Token::Whitespace, " ", 1..2),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let mut segments = Vec::new();
        parser.set_native_blockquote_depth(Some(1));
        parser.extend_noblank_ulc_surplus(&mut segments, false);
        let original = crate::tokenize("\n\u{5b}\u{5b}/");
        let synthetic = original.with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 1..4),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_nested_list_opener_ahead());

        let synthetic =
            crate::tokenize(">").with_tokens(vec![tok(Token::Quote, ">", 0..1)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.set_native_blockquote_depth(Some(1));
        for inline in [false, true] {
            assert!(
                !parser.has_native_blockquote_body_end_with_mode(&BLOCK_DIV, 2, inline,)
            );
        }
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_nested_list_opener_ahead());
    }

    #[test]
    fn residual_li_disposition_and_tail_helpers() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let base = crate::tokenize("x");
        let parser = Parser::new(&base, &page_info, &settings);

        parser.set_wikidot_li_stream(
            vec![
                WikidotLiHead { pos: 10, depth: 1 },
                WikidotLiHead { pos: 40, depth: 2 },
            ],
            vec![
                crate::parsing::parser::WikidotLiClose {
                    pos: 20,
                    depth: 1,
                    paired: Some(99),
                    prev_paired: None,
                },
                crate::parsing::parser::WikidotLiClose {
                    pos: 30,
                    depth: 2,
                    paired: Some(40),
                    prev_paired: None,
                },
            ],
        );
        assert_eq!(
            parser.wikidot_li_close_disposition_for_item(10, 20),
            WikidotLiCloseDisposition::End,
        );
        parser.push_wikidot_li_collect(Some(10));
        assert_eq!(
            parser.wikidot_li_close_disposition_for_item(10, 30),
            WikidotLiCloseDisposition::Literal,
        );
        parser.pop_wikidot_li_collect();

        let source = "   \u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("li close");
        }
        parser.set_wikidot_li_stream(
            vec![
                WikidotLiHead { pos: 5, depth: 1 },
                WikidotLiHead { pos: 10, depth: 2 },
            ],
            vec![crate::parsing::parser::WikidotLiClose {
                pos: parser.current().span_start(),
                depth: 2,
                paired: Some(5),
                prev_paired: None,
            }],
        );
        parser.push_wikidot_li_collect(Some(10));
        assert_eq!(
            parser
                .wikidot_li_close_disposition_for_item(10, parser.current().span_start()),
            WikidotLiCloseDisposition::Silent,
        );

        let source = "   \u{5b}\u{5b}/li]]x";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("li close");
        }
        parser.set_wikidot_li_stream(
            vec![
                WikidotLiHead { pos: 10, depth: 1 },
                WikidotLiHead { pos: 31, depth: 2 },
            ],
            vec![crate::parsing::parser::WikidotLiClose {
                pos: parser.current().span_start(),
                depth: 2,
                paired: Some(31),
                prev_paired: None,
            }],
        );
        parser.push_wikidot_li_collect(Some(10));
        assert_eq!(
            parser
                .wikidot_li_close_disposition_for_item(10, parser.current().span_start()),
            WikidotLiCloseDisposition::Literal,
        );
        parser.pop_wikidot_li_collect();

        let base = crate::tokenize("prev\n> \u{5b}\u{5b}/ul]]");
        let parser = Parser::new(&base, &page_info, &settings);
        let close = "prev\n> \u{5b}\u{5b}/ul]]"
            .find("\u{5b}\u{5b}/ul]]")
            .expect("closer");
        assert!(parser.wikidot_tail_join_line(close).is_some());
        assert!(!parser.wikidot_tail_own_line_is(5, 1, "div"));
        let base = crate::tokenize("> previous\n\u{5b}\u{5b}/ul]]");
        let parser = Parser::new(&base, &page_info, &settings);
        let close = "> previous\n\u{5b}\u{5b}/ul]]"
            .find("\u{5b}\u{5b}/ul]]")
            .expect("closer");
        assert!(parser.wikidot_tail_join_line(close).is_some());

        let base = crate::tokenize("x\r\n");
        let synthetic = base.with_tokens(vec![tok(Token::LineBreak, "\r\n", 1..3)]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_current_break_spans_blank());
        let base = crate::tokenize("x\rx");
        let synthetic = base.with_tokens(vec![tok(Token::LineBreak, "\r", 1..2)]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_current_break_spans_blank());
        let synthetic = base.with_tokens(vec![tok(Token::LineBreak, "rx", 1..3)]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_current_break_spans_blank());

        let (_, wikijump) = page_settings(Layout::Wikijump);
        let base = crate::tokenize("x");
        let mut parser = Parser::new(&base, &page_info, &wikijump);
        parser.step().expect("x");
        parser.set_wikidot_li_stream(Vec::new(), Vec::new());
        assert_eq!(
            parser
                .get_module_head_name_map_with_body_start_wikidot(&BLOCK_MODULE, false,)
                .err()
                .map(|error| error.kind()),
            Some(ParseErrorKind::BlockMissingName),
        );
    }

    #[test]
    fn residual_stash_chrome_and_break_helpers() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let synthetic = crate::tokenize("\n \n\n\n\u{5b}\u{5b}$").with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::Whitespace, " ", 1..2),
            tok(Token::LineBreak, "\n", 2..3),
            tok(Token::ParagraphBreak, "\n\n", 3..5),
            tok(Token::LeftMath, "\u{5b}\u{5b}$", 5..8),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert_eq!(
            parser.wikidot_stash_follower_chrome(),
            WikidotStashFollowerChrome::Drop,
        );

        let synthetic = crate::tokenize("\n\u{5b}\u{5b} div]]\n").with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 1..3),
            tok(Token::Whitespace, " ", 3..4),
            tok(Token::Identifier, "div", 4..7),
            tok(Token::RightBlock, "]]", 7..9),
            tok(Token::LineBreak, "\n", 9..10),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert_eq!(
            parser.wikidot_stash_follower_chrome(),
            WikidotStashFollowerChrome::KeepClosed,
        );

        let synthetic = crate::tokenize("\n\n \n\n\u{5b}\u{5b}").with_tokens(vec![
            tok(Token::ParagraphBreak, "\n\n", 0..2),
            tok(Token::Whitespace, " ", 2..3),
            tok(Token::ParagraphBreak, "\n\n", 3..5),
            tok(Token::LeftBlock, "\u{5b}\u{5b}", 5..7),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(parser.wikidot_next_skipping_blanks_is_block());

        let synthetic = crate::tokenize("\n \n").with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::Whitespace, " ", 1..2),
            tok(Token::LineBreak, "\n", 2..3),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_next_line_has_content_skipping_blanks());
        assert!(!Parser::wikidot_post_list_quote_head_is_leaf(
            std::iter::empty()
        ));

        let synthetic = crate::tokenize("\n\n\ny").with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::ParagraphBreak, "\n\n", 1..3),
            tok(Token::Identifier, "y", 3..4),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_next_line_opens_list_break_block());
        assert_eq!(
            parser.wikidot_stash_follower_chrome(),
            WikidotStashFollowerChrome::Drop
        );
    }

    #[test]
    fn residual_math_module_and_quote_body_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let source = "x\u{5b}\u{5b}math]]\na\n\u{5b}\u{5b}math]]\nb\n\u{5b}\u{5b}/math]]\n\u{5b}\u{5b}/math]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.set_block(&BLOCK_MATH);
        while parser.current().token != Token::Identifier || parser.current_slice() != "a"
        {
            parser.step().expect("math body");
        }
        assert!(parser.get_body_generic(&BLOCK_MATH, |_| Ok(())).is_ok());

        let source = "\u{5b}\u{5b}module foo]]\n> \u{5b}\u{5b}/module]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("module body break");
        }
        parser.set_native_blockquote_depth(Some(1));
        assert!(
            parser
                .get_wikidot_module_optional_body(&BLOCK_MODULE)
                .is_ok()
        );

        let source = "\u{5b}\u{5b}module foo]]\nbody\u{5b}\u{5b}/module]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("module body break");
        }
        parser.set_native_blockquote_depth(Some(1));
        let _ = parser.get_wikidot_module_optional_body(&BLOCK_MODULE);

        let source = "\u{5b}\u{5b}module foo]]\nbody\u{5b}\u{5b}/module]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Identifier
            || parser.current_slice() != "body"
        {
            parser.step().expect("module body");
        }
        parser.set_native_blockquote_depth(Some(1));
        let _ = parser.get_wikidot_module_optional_body(&BLOCK_MODULE);

        let source = "> body \u{5b}\u{5b}/module]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor(1);
        assert!(parser.get_body_text(&BLOCK_MODULE).is_ok());

        let source = "\u{5b}\u{5b}code]]x\\\n\u{5b}\u{5b}/code]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Identifier || parser.current_slice() != "x"
        {
            parser.step().expect("code body");
        }
        assert!(
            parser
                .get_body_text_after_skipping_end_blocks(&BLOCK_CODE, 0)
                .is_ok()
        );
    }

    #[test]
    fn residual_iftags_segment_paths_and_quote_gates() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let sources = [
            "plain\n* a",
            "\n* a",
            "* \u{5b}\u{5b}iftags -x]]a\u{5b}\u{5b}/iftags]]\n",
            "* a\\\nb",
            "* \u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n* b\n",
            "> \u{5b}\u{5b}iftags -x]]\n> a\n> b\n> \u{5b}\u{5b}/iftags]]\n",
            "\u{5b}\u{5b}div]]\n\n\u{5b}\u{5b}/div]]",
            "\n\u{5b}\u{5b}/div]]",
        ];
        let rules = [&BLOCK_IFTAGS, &BLOCK_LI, &BLOCK_UL, &BLOCK_DIV];
        for source in sources {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                for rule in rules {
                    let mut parser = Parser::new(&base, &page_info, &settings);
                    parser.step_n(index).expect("index exists");
                    parser.set_gate_items_allowed(true);
                    parser.set_in_wikidot_single_line_content(true);
                    parser.set_in_wikidot_definition_list_line(true);
                    let _ = parser.get_body_element_segments_iftags(rule);
                    let mut parser = Parser::new(&base, &page_info, &settings);
                    parser.step_n(index).expect("index exists");
                    parser.install_quote_body_cursor(1);
                    let _ = parser.get_body_element_segments_iftags(rule);
                    let mut parser = Parser::new(&base, &page_info, &settings);
                    parser.step_n(index).expect("index exists");
                    parser.set_discarding_hidden_body(true);
                    parser.push_hidden_body_boundary(&["iftags"], true);
                    parser.push_hidden_body_boundary(&["div"], true);
                    let _ = parser.get_body_element_segments_iftags(rule);
                    let mut parser = Parser::new(&base, &page_info, &settings);
                    parser.step_n(index).expect("index exists");
                    parser.set_native_blockquote_depth(Some(1));
                    parser.install_quote_body_cursor_with_literal_residuals(1);
                    let _ = parser.get_body_element_segments_iftags_in_quote(rule, 1);
                }
            }
        }
    }

    #[test]
    fn residual_head_and_field_map_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let head_sources = [
            " div]]]]",
            " div]] ]]\n",
            " collapsible \u{5b}\u{5b}size 50%\u{5b}\u{5b}/size]]\n",
            " collapsible \u{5b}\u{5b}size 50%]]]x\u{5b}\u{5b}/collapsible]]",
            " \u{5b}\u{5b}collapsible \u{5b}\u{5b}footnote x\u{5b}\u{5b}/footnote]]\n",
            " \u{5b}\u{5b}iftags -x]]x\u{5b}\u{5b}/iftags]]",
            " \u{5b}\u{5b}footnote x\u{5b}\u{5b}/footnote]]",
            " \u{5b}\u{5b}user x]]",
            " \u{5b}\u{5b}image x]]",
        ];
        let rules = [
            &BLOCK_DIV,
            &BLOCK_COLLAPSIBLE,
            &BLOCK_CODE,
            &BLOCK_MODULE,
            &BLOCK_IFTAGS,
        ];
        for source in head_sources {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                for rule in rules {
                    for same_line in [false, true] {
                        let mut parser = Parser::new(&base, &page_info, &settings);
                        parser.step_n(index).expect("index exists");
                        let _ = parser.get_head_map_with_body_start_wikidot_custom(
                            rule,
                            true,
                            parse_wikidot_attribute_field,
                            same_line,
                        );
                    }
                }
            }
        }

        let base = crate::tokenize("\u{5b}\u{5b}code]]");
        let tokens: Vec<ExtractedToken> = base
            .tokens()
            .iter()
            .map(|token| {
                if token.token == Token::RightBlock {
                    tok(
                        Token::RightBracket,
                        "]",
                        token.span_start()..token.span_start() + 1,
                    )
                } else {
                    token.clone()
                }
            })
            .collect();
        let synthetic = base.with_tokens(tokens);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        while parser.current().token != Token::Identifier {
            parser.step().expect("code head");
        }
        let _ = parser.get_head_map_with_body_start_wikidot_custom(
            &BLOCK_CODE,
            true,
            parse_wikidot_attribute_field,
            false,
        );

        let base = crate::tokenize("\u{5b}\u{5b}div [!--");
        let synthetic = base.with_tokens(vec![tok(Token::LeftComment, "[!--", 6..10)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.get_head_map_with_body_start(&BLOCK_DIV, true);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.get_head_field_map(&BLOCK_DIV, true);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.get_head_field_map_wikidot(&BLOCK_IMAGE, true);

        let base = crate::tokenize("\u{5b}\u{5b}div [!--c--] x]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("comment");
        }
        let _ = parser.get_head_field_map(&BLOCK_DIV, true);

        let base = crate::tokenize("\u{5b}\u{5b}module\u{000b}foo]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::DiscardedControl {
            parser.step().expect("control");
        }
        let _ =
            parser.get_module_head_name_map_with_body_start_wikidot(&BLOCK_MODULE, true);

        let base = crate::tokenize("\u{5b}\u{5b}image\u{000b} x]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::DiscardedControl {
            parser.step().expect("control");
        }
        let _ = parser.get_head_field_map_wikidot(&BLOCK_IMAGE, true);

        let base = crate::tokenize("\u{5b}\u{5b}image [!--x\u{5b}\u{5b} ]]");
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftComment, "[!--", 8..12),
            tok(Token::Identifier, "x", 12..13),
            tok(Token::Identifier, "\u{5b}\u{5b}", 13..15),
            tok(Token::Whitespace, " ", 15..16),
            tok(Token::RightBlock, "]]", 16..18),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.get_head_field_map_wikidot(&BLOCK_IMAGE, true);

        let base = crate::tokenize("x]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.step().expect("x");
        let _ = parser.get_gate_head_with_body_start(
            &BLOCK_IFTAGS,
            true,
            true,
            |_, _| Ok(()),
        );

        let base = crate::tokenize("   ");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Whitespace {
            parser.step().expect("whitespace");
        }
        let _ = parser.wikidot_head_space_region(0, false);
        let _ = parser.wikidot_head_region_is_empty(0);
        let source = "\u{5b}\u{5b}div [!--x]]";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![tok(Token::RightBlock, "]]", 11..13)]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(matches!(
            parser.wikidot_head_space_region(0, false),
            WikidotHeadSpaceRegion::Other
        ));
        assert_eq!(parser.wikidot_head_region_is_empty(0), None);

        let base = crate::tokenize("\u{5b}\u{5b}div [!--");
        let synthetic = base.with_tokens(vec![tok(Token::LeftComment, "[!--", 6..10)]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.wikidot_head_space_region(0, false);
        let _ = parser.wikidot_head_region_is_empty(0);
    }

    #[test]
    fn residual_consume_body_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let source = "\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("line break");
        }
        let close_span = source.find("\u{5b}\u{5b}/ul]]").expect("close span");
        parser.set_wikidot_pending_unquoted_evaporation_close(Some(
            crate::parsing::parser::UnquotedCloseAftermath::HeadlessHoisted {
                list: UnquotedListKind::Ul,
                close_span,
            },
        ));
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let _ = parser.consume_body_no_paragraphs(&BLOCK_UL, false, false, |_| {});
        assert!(parser.current().span_start() <= source.len());

        let source = ">> \u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let _ = parser.consume_body_no_paragraphs(&BLOCK_LI, false, false, |_| {});

        let source = "\u{5b}\u{5b}div]]\u{5b}\u{5b}/bibliography]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("closer");
        }
        parser.enter_wikidot_bibliography_body();
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);

        let source = "x\u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Identifier {
            parser.step().expect("x");
        }
        parser.set_wikidot_iftags_body_end(Some(0));
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_IFTAGS, None);

        let source = "\u{5b}\u{5b}li]]\n\u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::ParagraphBreak
            && parser.current().token != Token::LineBreak
        {
            parser.step().expect("break");
        }
        parser.enter_wikidot_span_body(false);
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);

        let source = "\u{5b}\u{5b}li]]\ntext\n\u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("line break");
        }
        parser.enter_wikidot_span_body(false);
        let tokens = base.tokens().to_vec();
        let synthetic = base.with_tokens(tokens);
        let mut span_parser = Parser::new(&synthetic, &page_info, &settings);
        while span_parser.current().token != Token::LineBreak {
            span_parser.step().expect("line break");
        }
        let move_span = span_parser.current().span();
        let synthetic = base.with_tokens(vec![ExtractedToken::new(
            Token::ParagraphBreak,
            "\r\nx",
            move_span.start..move_span.start + 3,
        )]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.enter_wikidot_span_body(false);
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);

        let source = "x";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::Whitespace, " ", 1..2),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_li_blank_is_trailing(&BLOCK_LI));
        let synthetic = base.with_tokens(vec![tok(Token::LineBreak, "\n", 0..1)]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.wikidot_li_blank_is_trailing(&BLOCK_LI));

        let base = crate::tokenize("x");
        let mut parser = Parser::new(&base, &page_info, &settings);
        assert!(
            parser
                .discard_body_elements_with_context_policy(
                    &BLOCK_DIV,
                    BlockBodyStart::NextPhysicalLine,
                    false,
                )
                .is_ok()
        );
    }

    #[test]
    fn residual_discard_and_inline_body_helpers() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let source = "\u{5b}\u{5b}div]]x";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 1..4),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.inline_body_same_name_may_form(&BLOCK_DIV, "div"));

        let source = "> x\n> \u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.set_native_blockquote_depth(Some(1));
        let _ = parser.discard_body_elements_with_literal_quote_context(
            &BLOCK_DIV,
            BlockBodyStart::NextPhysicalLine,
        );
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.set_native_blockquote_depth(Some(1));
        let _ = parser.discard_body_elements_with_context_policy(
            &BLOCK_DIV,
            BlockBodyStart::NextPhysicalLine,
            false,
        );

        let (_, wikijump) = page_settings(Layout::Wikijump);
        let source = "\u{5b}\u{5b}div]]\nx\n\u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &wikijump);
        let _ = parser.get_body_element_segments(&BLOCK_DIV);
        let source = "plain";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Identifier
            || parser.current_slice() != "plain"
        {
            parser.step().expect("plain");
        }
        parser.install_quote_body_cursor(1);
        assert_eq!(
            parser.prepare_quote_body_line().ok(),
            Some(QuoteBodyLineStatus::Boundary),
        );
        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&parser, false);
    }

    #[test]
    fn residual_second_wave_li_cross_and_math() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let cross_sources = [
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]] \u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}footnote]]\nx\n\u{5b}\u{5b}/footnote]]",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ol]]\n",
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]\u{5b}\u{5b}div]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]\u{5b}\u{5b}div]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/div]]",
        ];
        for source in cross_sources {
            let original = crate::tokenize(source);
            for cut in 1..=original.tokens().len() {
                let tokens = original.tokens()[..cut].to_vec();
                let truncated = original.with_tokens(tokens);
                let base = Parser::new(&truncated, &page_info, &settings);
                for index in 1..truncated.tokens().len() {
                    let mut parser = base.clone();
                    parser.step_n(index).expect("index exists");
                    parser.compute_wikidot_li_cross_scan();
                    parser.compute_wikidot_li_pairing();
                    let _ = parser.wikidot_nested_list_opener_ahead();
                }
            }
        }
        let base = crate::tokenize("[!--");
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftComment, "[!--", 0..4),
            tok(Token::InputEnd, "", 4..4),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        parser.compute_wikidot_li_cross_scan();
        let source = "\u{5b}\u{5b}li]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\u{5b}\u{5b}div]]y\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let body_pos = source.find("\u{5b}\u{5b}ul]]").expect("nested list");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().span_start() < body_pos {
            parser.step().expect("body start");
        }
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
        let source = "> \u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let result = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
        assert!(result.is_ok());
        let source = "\u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("li close");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let result = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
        assert!(result.is_ok());
        let source = "x\r\nx";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::ParagraphBreak, "x\r\n", 0..3),
            tok(Token::InputEnd, "", 4..4),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.enter_wikidot_span_body(false);
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
        let source = "[!-- \u{5b}\u{5b}/x";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 5..8),
            tok(Token::Identifier, "x", 8..9),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.set_discarding_hidden_body(true);
        parser.set_wikidot_iftags_body_end(Some(5));
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_DIV, None);
        let source = "x\u{5b}\u{5b}math]]\na\n\u{5b}\u{5b}math]]\nb\n\u{5b}\u{5b}/math]]\n\u{5b}\u{5b}/math]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.set_block(&BLOCK_MATH);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("math head break");
        }
        assert!(parser.get_body_generic(&BLOCK_MATH, |_| Ok(())).is_ok());
        for source in [
            "\u{5b}\u{5b}math]]\u{5b}\u{5b} ]]x\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}iftags -x]]visible\u{5b}\u{5b}/iftags]]\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}iftags]]x\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}iftags +x]]h\u{5b}\u{5b}/iftags]]x\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/math]]",
        ] {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                let mut parser = Parser::new(&base, &page_info, &settings);
                parser.step_n(index).expect("math token");
                let _ = parser.get_math_body_text(&BLOCK_MATH);
            }
        }
        let source = "\u{5b}\u{5b}math]]\u{5b}\u{5b}div]]x\n\u{5b}\u{5b}/math]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.set_in_wikidot_iftags_span(true);
        parser.set_wikidot_iftags_body_end(Some(usize::MAX));
        let _ = parser.get_math_body_text(&BLOCK_MATH);

        let source = "\u{5b}\u{5b}module foo]]\nx\u{5b}\u{5b}/]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Identifier || parser.current_slice() != "x"
        {
            parser.step().expect("module body");
        }
        assert_eq!(
            parser
                .consume_wikidot_module_same_line_close(&BLOCK_MODULE)
                .ok(),
            Some(false),
        );
        let source = "> body \u{5b}\u{5b}/div]] \u{5b}\u{5b}/module]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor(1);
        assert!(parser.get_body_text(&BLOCK_MODULE).is_ok());
        let source = "> body\n\n> \u{5b}\u{5b}/module]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor(1);
        let _ = parser.get_body_text(&BLOCK_MODULE);
        let source = "x";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![tok(Token::Identifier, "x", 0..1)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.set_native_blockquote_depth(Some(1));
        let _ = parser.get_body_elements_with_context(
            &BLOCK_COLLAPSIBLE,
            false,
            BlockBodyStart::Inline,
            None,
        );
        let source = "body\n> \u{5b}\u{5b}/collapsible]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Identifier {
            parser.step().expect("body");
        }
        parser.set_native_blockquote_depth(Some(1));
        let _ = parser.get_body_elements_with_context(
            &BLOCK_COLLAPSIBLE,
            false,
            BlockBodyStart::Inline,
            None,
        );
    }

    #[test]
    fn residual_second_wave_body_and_head_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let source = "> \u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let result = parser.consume_body_no_paragraphs(&BLOCK_LI, false, false, |_| {});
        assert!(result.is_ok());

        let source = "x";
        let base = crate::tokenize(source);
        for tokens in [
            vec![tok(Token::ParagraphBreak, "\n\n", 0..1)],
            vec![
                tok(Token::ParagraphBreak, "\n\n", 0..1),
                tok(Token::LineBreak, "\n", 0..1),
            ],
        ] {
            let synthetic = base.with_tokens(tokens);
            let mut parser = Parser::new(&synthetic, &page_info, &settings);
            parser.set_native_blockquote_depth(Some(1));
            let _ = parser.tab_structure_follows_blank();
        }

        let source = "\u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("li close");
        }
        let close_pos = parser.current().span_start();
        let cross = crate::parsing::parser::block_pairs::WikidotLiCrossScan {
            divcoll_pairs: std::collections::BTreeMap::new(),
            redundant: std::iter::once(close_pos).collect(),
            implicit_li: std::collections::BTreeSet::new(),
            region_start: 0,
            region_end: source.len(),
            tail_list_close: None,
            tail_li_close: None,
            tail_join_line: None,
            tail_ol_close: None,
            tail_li_pre_join: None,
            tail_br_blanks: Vec::new(),
            tail_terminator: None,
            tail_has_content: false,
            tail_blank_before_list_close: false,
        };
        parser.shared.store.memos.borrow_mut().wikidot_li_cross_scan = Some(cross);
        let result = parser.consume_body_no_paragraphs(&BLOCK_DIV, false, false, |_| {});
        assert!(result.is_ok());

        let source = "\u{5b}\u{5b}/ x]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        let pos = parser.current().span_start();
        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_yield_orphan_closes
            .insert(pos);
        let _ = parser.consume_body_no_paragraphs(&BLOCK_DIV, false, false, |_| {});

        let source = "\u{5b}\u{5b}div_]]x\u{5b}\u{5b}/cell]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("cell close");
        }
        parser.push_body_end_boundary(&["cell"], false);
        parser.push_body_end_boundary(&["div"], false);
        let result = parser.consume_body_no_paragraphs(&BLOCK_DIV, false, false, |_| {});
        assert!(result.is_ok());

        let base = crate::tokenize("[!--");
        let synthetic = base.with_tokens(vec![tok(Token::LeftComment, "[!--", 0..4)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(!parser.skip_wikidot_bibliography_opaque_segment());

        for source in [
            "\u{5b}\u{5b}span_]]]x\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}span_]]\u{5b}\u{5b}span_]]x\u{5b}\u{5b}/span]]\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}span]]x\u{5b}\u{5b}/span]]",
        ] {
            let base = crate::tokenize(source);
            let mut parser = Parser::new(&base, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("span opener");
            }
            let _ = parser.wikidot_alias_has_compatible_close(
                &crate::parsing::rule::impls::block::blocks::BLOCK_SPAN,
                "block-span-alias-pair",
                parser.current().span_start(),
            );
        }

        let source = "\u{5b}\u{5b}iftags +x]]h\u{5b}\u{5b}/iftags]] \u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let parser = Parser::new(&base, &page_info, &settings);
        let _ = parser.has_body_end_block_on_line(&BLOCK_DIV);

        let source = "\n>>\u{5b}\u{5b}/ul]]x";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("line break");
        }
        let mut segment = Vec::new();
        parser.extend_noblank_ulc_surplus(&mut segment, false);

        let base = crate::tokenize("x");
        let synthetic =
            base.with_tokens(vec![tok(Token::LeftBlock, "\u{5b}\u{5b}", 0..2)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        assert_eq!(
            parser.try_consume_fused_iftags_head_segment().ok(),
            Some(None)
        );
        assert_eq!(
            parser.try_consume_collapsible_head_footnote().ok(),
            Some(None)
        );
        assert_eq!(parser.try_consume_collapsible_head_size().ok(), Some(None));

        let base = crate::tokenize("x");
        let synthetic = base.with_tokens(vec![tok(Token::Identifier, "x", 0..1)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        assert_eq!(
            parser.try_consume_fused_iftags_head_segment().ok(),
            Some(None)
        );
        assert_eq!(
            parser.try_consume_collapsible_head_footnote().ok(),
            Some(None)
        );
        assert_eq!(parser.try_consume_collapsible_head_size().ok(), Some(None));

        let base = crate::tokenize("x");
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.step().expect("x");
        assert_eq!(
            parser
                .get_module_head_name_map_with_body_start_wikidot(&BLOCK_MODULE, false)
                .err()
                .map(|error| error.kind()),
            Some(ParseErrorKind::BlockMissingName),
        );
    }

    #[test]
    fn residual_second_wave_head_custom_and_field_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        for source in [
            " div]]]]",
            " code]]]]",
            " collapsible \u{5b}\u{5b}size 50%]]]x\u{5b}\u{5b}/collapsible]]",
            " collapsible \u{5b}\u{5b}size 50%]]]]x\u{5b}\u{5b}/collapsible]]",
            " collapsible \u{5b}\u{5b}footnote x\u{5b}\u{5b}/footnote]]x\u{5b}\u{5b}/collapsible]]",
            " \u{5b}\u{5b}iftags -x]]x\u{5b}\u{5b}/iftags]] \u{5b}\u{5b}/div]]",
        ] {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                for rule in [
                    &BLOCK_DIV,
                    &BLOCK_CODE,
                    &BLOCK_COLLAPSIBLE,
                    &BLOCK_MODULE,
                    &BLOCK_IFTAGS,
                ] {
                    for same_line in [false, true] {
                        let mut parser = Parser::new(&base, &page_info, &settings);
                        parser.step_n(index).expect("head token");
                        let _ = parser.get_head_map_with_body_start_wikidot_custom(
                            rule,
                            true,
                            parse_wikidot_attribute_field,
                            same_line,
                        );
                    }
                }
            }
        }

        let base = crate::tokenize("\u{5b}\u{5b}code]]");
        let tokens: Vec<ExtractedToken> = base
            .tokens()
            .iter()
            .map(|token| {
                if token.token == Token::RightBlock {
                    tok(
                        Token::RightBracket,
                        "]",
                        token.span_start()..token.span_start() + 1,
                    )
                } else {
                    token.clone()
                }
            })
            .collect();
        let synthetic = base.with_tokens(tokens);
        for index in 1..synthetic.tokens().len() {
            let mut parser = Parser::new(&synthetic, &page_info, &settings);
            parser.step_n(index).expect("code head");
            let _ = parser.get_head_map_with_body_start_wikidot_custom(
                &BLOCK_CODE,
                true,
                parse_wikidot_attribute_field,
                false,
            );
        }

        let base = crate::tokenize("\u{5b}\u{5b}\u{000b}module foo]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::DiscardedControl {
            parser.step().expect("control");
        }
        let _ =
            parser.get_module_head_name_map_with_body_start_wikidot(&BLOCK_MODULE, true);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::DiscardedControl {
            parser.step().expect("control");
        }
        let _ = parser.get_head_name_map_wikidot_same_line_attrs(&BLOCK_MODULE, true);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::DiscardedControl {
            parser.step().expect("control");
        }
        let _ = parser.get_head_field_map_wikidot(&BLOCK_IMAGE, true);

        let base = crate::tokenize("\u{5b}\u{5b}div [!--c--] x]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("comment");
        }
        let _ = parser.get_head_field_map(&BLOCK_DIV, true);

        let base =
            crate::tokenize("\u{5b}\u{5b}div \u{5b}\u{5b}span]]x\u{5b}\u{5b}/span]]");
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftComment, "[!--c--]", 6..15),
            tok(Token::Whitespace, " ", 15..16),
            tok(Token::RightBlock, "]]", 16..18),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.get_head_field_map(&BLOCK_DIV, true);
    }

    #[test]
    fn residual_third_wave_direct_edges() {
        let (page_info, settings) = page_settings(Layout::Wikidot);

        let source = "\u{5b}\u{5b}/li\u{5b}\u{5b}iftags -zzz]]x\u{5b}\u{5b}/iftags]]]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        let _ = parser.exact_wikidot_li_close_end();

        let source = "\u{5b}\u{5b}module foo]]\nx\u{5b}\u{5b}/ ]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Identifier || parser.current_slice() != "x"
        {
            parser.step().expect("module body");
        }
        assert_eq!(
            parser
                .consume_wikidot_module_same_line_close(&BLOCK_MODULE)
                .ok(),
            Some(false),
        );

        let source = "x";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::ParagraphBreak, "\n\n", 0..1),
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::Quote, ">", 0..1),
            tok(Token::InputEnd, "", 1..1),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.set_native_blockquote_depth(Some(1));
        let _ = parser.tab_structure_follows_blank();

        let source = "> \u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_DIV, None);

        let source = "\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("ul close");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_UL, None);

        let source = "x\rx";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::ParagraphBreak, "x\rx", 0..3),
            tok(Token::InputEnd, "", 3..3),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.enter_wikidot_span_body(false);
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);

        for source in [
            "\u{5b}\u{5b}li]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\n\u{5b}\u{5b}div]]y\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]",
            "\u{5b}\u{5b}li]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n \n\u{5b}\u{5b}div]]y\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]",
        ] {
            let base = crate::tokenize(source);
            let body_pos = source.find("\u{5b}\u{5b}ul]]").expect("nested list");
            let mut parser = Parser::new(&base, &page_info, &settings);
            while parser.current().span_start() < body_pos {
                parser.step().expect("body start");
            }
            let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
        }

        let source = "[!-- \u{5b}\u{5b}/ x";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 5..8),
            tok(Token::Whitespace, " ", 8..9),
            tok(Token::Identifier, "x", 9..10),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.set_discarding_hidden_body(true);
        parser.set_wikidot_iftags_body_end(Some(5));
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_DIV, None);

        let source = "\u{5b}\u{5b}/ul]]\n\n";
        let base = crate::tokenize(source);
        let tokens: Vec<ExtractedToken> = base
            .tokens()
            .iter()
            .filter(|token| token.token != Token::InputEnd)
            .cloned()
            .collect();
        let synthetic = base.with_tokens(tokens);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("ul close");
        }
        let _ = parser.headless_depth0_close_follower(&BLOCK_UL);

        for source in ["\u{5b}\u{5b}/ul]]\n\nx", "\u{5b}\u{5b}/ul]]\nx"] {
            let base = crate::tokenize(source);
            let tokens: Vec<ExtractedToken> = base
                .tokens()
                .iter()
                .filter(|token| token.token != Token::InputEnd)
                .cloned()
                .collect();
            let synthetic = base.with_tokens(tokens);
            let mut parser = Parser::new(&synthetic, &page_info, &settings);
            while parser.current().token != Token::LeftBlockEnd {
                parser.step().expect("ul close");
            }
            let _ = parser.headless_depth0_close_follower(&BLOCK_UL);
        }

        let xbase = crate::tokenize("x");
        let synthetic = xbase.with_tokens(vec![
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::ParagraphBreak, "\n\n", 1..3),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.has_deeper_blank_row_before_content(&BLOCK_UL, 1);
        for rest in [
            vec![tok(Token::Identifier, "x", 0..1)],
            vec![
                tok(Token::Identifier, "x", 0..1),
                tok(Token::LineBreak, "\n", 1..2),
            ],
            vec![
                tok(Token::Quote, ">", 0..1),
                tok(Token::Identifier, "x", 1..2),
                tok(Token::ParagraphBreak, "\n\n", 2..4),
                tok(Token::InputEnd, "", 4..4),
            ],
        ] {
            let synthetic = xbase.with_tokens(rest);
            let parser = Parser::new(&synthetic, &page_info, &settings);
            let _ = parser.has_deeper_blank_row_before_content(&BLOCK_UL, 1);
        }

        let synthetic = xbase.with_tokens(vec![tok(Token::LineBreak, "\n", 0..1)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.install_quote_body_cursor_with_literal_residuals(0);
        assert!(!parser.shallower_text_list_close_ahead(&BLOCK_UL));
        assert_eq!(
            parser.shallower_text_list_close_depth_ahead(&BLOCK_UL),
            None
        );
        assert_eq!(parser.evaporation_list_close_ahead_depth(&BLOCK_UL), None);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.install_quote_body_cursor_with_literal_residuals(1);
        assert!(!parser.shallower_text_list_close_ahead(&BLOCK_UL));
        assert_eq!(
            parser.shallower_text_list_close_depth_ahead(&BLOCK_UL),
            None
        );
        assert_eq!(parser.evaporation_list_close_ahead_depth(&BLOCK_UL), None);

        let source = "\u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("div close");
        }
        parser.install_quote_body_cursor_at_current_line_with_literal_residuals(1);
        assert!(!parser.shallower_li_quoted_list_close_ahead(&BLOCK_UL));
        let synthetic = xbase.with_tokens(vec![tok(Token::Quote, ">", 0..1)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.install_quote_body_cursor_with_literal_residuals(1);
        assert!(!parser.shallower_li_quoted_list_close_ahead(&BLOCK_UL));

        let synthetic = xbase.with_tokens(vec![
            tok(Token::Quote, ">", 0..1),
            tok(Token::Whitespace, " ", 1..2),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.has_native_blockquote_body_end_with_mode(&BLOCK_DIV, 2, false);

        let source = "\u{5b}\u{5b}/x]]y";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&parser, false);
        let source = "x\n\ny";
        let base = crate::tokenize(source);
        let tokens: Vec<ExtractedToken> = base
            .tokens()
            .iter()
            .filter(|token| token.token != Token::InputEnd)
            .cloned()
            .collect();
        let synthetic = base.with_tokens(tokens);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        while parser.current().token != Token::Identifier {
            parser.step().expect("x");
        }
        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&parser, false);
        let synthetic = xbase.with_tokens(vec![
            tok(Token::Identifier, "x", 0..1),
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LineBreak, "\n", 0..1),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&parser, false);

        let source =
            "\u{5b}\u{5b}iftags +missing]]h\u{5b}\u{5b}/iftags]] \u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let parser = Parser::new(&base, &page_info, &settings);
        let _ = parser.has_body_end_block_on_line(&BLOCK_DIV);

        let base = crate::tokenize("a");
        let tokens: Vec<ExtractedToken> = base
            .tokens()
            .iter()
            .filter(|token| token.token != Token::InputEnd)
            .cloned()
            .collect();
        let synthetic = base.with_tokens(tokens);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.wikidot_iftags_pairing_end_reference();
    }

    #[test]
    fn residual_third_wave_head_math_and_iftags_shapes() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let base = crate::tokenize("x");
        let synthetic = base.with_tokens(vec![
            tok(Token::RightBlock, "]]", 0..2),
            tok(Token::RightBracket, "]", 2..3),
            tok(Token::InputEnd, "", 3..3),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.get_head_map_with_body_start_wikidot_custom(
            &BLOCK_DIV,
            true,
            parse_wikidot_attribute_field,
            false,
        );

        for source in [
            "\u{5b}\u{5b}size 50%]]]x",
            "\u{5b}\u{5b}size 50%]]x\u{5b}\u{5b}/size]]]",
            "\u{5b}\u{5b}size 50%]]x\u{5b}\u{5b}/size]]]]",
        ] {
            let base = crate::tokenize(source);
            let mut parser = Parser::new(&base, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("size opener");
            }
            let _ = parser.try_consume_collapsible_head_size();
        }
        for source in [
            " \u{5b}\u{5b}collapsible \u{5b}\u{5b}size 50%]]x\u{5b}\u{5b}/size]]]]",
            " \u{5b}\u{5b}collapsible \u{5b}\u{5b}size 50%]]]x\u{5b}\u{5b}/size]]]]",
        ] {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                let mut parser = Parser::new(&base, &page_info, &settings);
                parser.step_n(index).expect("head token");
                let _ = parser.get_head_map_with_body_start_wikidot_custom(
                    &BLOCK_COLLAPSIBLE,
                    true,
                    parse_wikidot_attribute_field,
                    false,
                );
            }
        }
        for source in [
            "\u{5b}\u{5b}iftags -x]]body\u{5b}\u{5b}/iftags]]",
            "\u{5b}\u{5b}iftags -x]]body\u{5b}\u{5b}/iftags]]]",
            "\u{5b}\u{5b}iftags -x]]body\u{5b}\u{5b}/iftags]]]]",
            "\u{5b}\u{5b}iftags]]body\u{5b}\u{5b}/iftags]]",
        ] {
            let base = crate::tokenize(source);
            let mut parser = Parser::new(&base, &page_info, &settings);
            while parser.current().token != Token::LeftBlock {
                parser.step().expect("iftags opener");
            }
            let _ = parser.try_consume_fused_iftags_head_segment();
        }

        for source in [
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}]]\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]] \u{5b}\u{5b}\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}iftags -x]]\u{5b}\u{5b}div]]a\u{5b}\u{5b}/div]]\u{5b}\u{5b}/iftags]]\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}iftags -x]]a\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\u{5b}\u{5b}iftags -x]]a\u{5b}\u{5b}/iftags]]\n\u{5b}\u{5b}/math]]",
        ] {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                let mut parser = Parser::new(&base, &page_info, &settings);
                parser.step_n(index).expect("math token");
                let _ = parser.get_math_body_text(&BLOCK_MATH);
            }
        }

        let base = crate::tokenize("\u{5b}\u{5b}div [!--c--]x]]");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftComment {
            parser.step().expect("comment");
        }
        let _ = parser.get_head_field_map(&BLOCK_DIV, true);
        let base = crate::tokenize("\u{5b}\u{5b}div [!--c--]x]]");
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftComment, "[!--c--]", 6..14),
            tok(Token::Identifier, "x", 14..15),
            tok(Token::RightBlock, "]]", 15..17),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.get_head_field_map(&BLOCK_DIV, true);

        for source in ["x\n\n\u{5b}\u{5b}/ul]]\n", "   \n"] {
            let base = crate::tokenize(source);
            let tokens: Vec<ExtractedToken> = base
                .tokens()
                .iter()
                .filter(|token| token.token != Token::InputEnd)
                .cloned()
                .collect();
            let synthetic = base.with_tokens(tokens);
            for index in 1..synthetic.tokens().len() {
                let mut parser = Parser::new(&synthetic, &page_info, &settings);
                parser.step_n(index).expect("scan token");
                let _ =
                    Parser::<'_, '_>::scan_unquoted_close_shallow_lines(&parser, true);
                let _ =
                    Parser::<'_, '_>::scan_unquoted_close_shallow_lines(&parser, false);
            }
        }
    }

    #[test]
    fn residual_third_wave_iftags_and_quote_candidates() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let list_sources = [
            "* \u{5b}\u{5b}size 50%]]a\u{5b}\u{5b}/size]]\n",
            "* \u{5b}\u{5b}size 50%]]a\nb\u{5b}\u{5b}/size]]\n",
            "* \u{5b}\u{5b}span]]a\nb\u{5b}\u{5b}/span]]\n",
            "* a\u{5b}\u{5b}span]]b\nc\u{5b}\u{5b}/span]]\n",
            "* \u{5b}\u{5b}iftags -x]]a\u{5b}\u{5b}/iftags]]\n",
            "* \u{5b}\u{5b}iftags -x]]a\nb\u{5b}\u{5b}/iftags]]\n",
            "* \u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]\n* b\n",
            "* \u{5b}\u{5b}ul]]\n* \u{5b}\u{5b}li]]x\n* a\n",
        ];
        for source in list_sources {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                let mut parser = Parser::new(&base, &page_info, &settings);
                parser.step_n(index).expect("list token");
                parser.set_gate_items_allowed(true);
                parser.set_in_wikidot_single_line_content(true);
                parser.set_in_wikidot_definition_list_line(true);
                let _ = parser.get_body_element_segments_iftags(&BLOCK_IFTAGS);
            }
        }

        let quote_sources = [
            "> \u{5b}\u{5b}iftags -x]]\n> a\n\n> \u{5b}\u{5b}/iftags]]\n",
            ">> \n> x\n> \u{5b}\u{5b}/iftags]]\n",
            "> \n> x\n> \u{5b}\u{5b}/iftags]]\n",
            ">> x\n> y\n> \u{5b}\u{5b}/iftags]]\n",
            "> a\n> b\n\n> c\n> \u{5b}\u{5b}/iftags]]\n",
            "> \u{5b}\u{5b}li]]\n> x\n> \u{5b}\u{5b}/ul]]\n",
            "> \u{5b}\u{5b}iftags -x]]\n> x\n> \u{5b}\u{5b}/iftags]]\n",
            "> \u{5b}\u{5b}/div]]\n",
            "> \u{5b}\u{5b}iftags -x]]\n>\u{5b}\u{5b}/iftags]]\n",
            "> a\n\n> \u{5b}\u{5b}/iftags]]\n",
        ];
        for source in quote_sources {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                for rule in [&BLOCK_IFTAGS, &BLOCK_DIV, &BLOCK_UL, &BLOCK_LI] {
                    let mut parser = Parser::new(&base, &page_info, &settings);
                    parser.step_n(index).expect("quote token");
                    parser.set_native_blockquote_depth(Some(1));
                    parser.install_quote_body_cursor_with_literal_residuals(1);
                    let _ = parser.get_body_element_segments_iftags_in_quote(rule, 1);
                    parser.set_native_blockquote_depth(Some(2));
                    let _ = parser.get_body_element_segments_iftags_in_quote(rule, 2);
                    parser.set_discarding_hidden_body(true);
                    parser.push_hidden_body_boundary(&["iftags"], true);
                    parser.push_hidden_body_boundary(&["div"], true);
                    let _ = parser.get_body_element_segments_iftags_in_quote(rule, 1);
                }
            }
        }
    }

    #[test]
    fn residual_fourth_wave_variants() {
        let (page_info, settings) = page_settings(Layout::Wikidot);

        let source =
            "\u{5b}\u{5b}/foot\u{5b}\u{5b}iftags +zzz]]x\u{5b}\u{5b}/iftags]]note]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        assert!(parser.exact_wikidot_li_close_end().is_none());

        for source in [
            "* \u{5b}\u{5b}li]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\u{5b}\u{5b}div]]y\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]",
            "\u{5b}\u{5b}li]]text\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\u{5b}\u{5b}div]]y\u{5b}\u{5b}/div]]\u{5b}\u{5b}/li]]",
            "\u{5b}\u{5b}li]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\u{5b}\u{5b}note]]y\u{5b}\u{5b}/note]]\u{5b}\u{5b}/li]]",
        ] {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                let mut parser = Parser::new(&base, &page_info, &settings);
                parser.step_n(index).expect("body token");
                let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
            }
        }

        let source = "[!-- \u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 5..8),
            tok(Token::Identifier, "div", 8..11),
            tok(Token::RightBlock, "]]", 11..13),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.set_discarding_hidden_body(true);
        parser.push_body_end_boundary(&["div"], false);
        parser.set_wikidot_iftags_body_end(Some(5));
        let _ = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);

        let text = "\u{5b}\u{5b}math]]\n\u{5b}\u{5b}/math]]\n\u{5b}\u{5b}/math]]";
        let body_start = text.find('\n').expect("newline") + 1;
        let first_close = text.find("\u{5b}\u{5b}/math]]").expect("closer");
        let blocked_range = first_close..first_close + 9;
        let blocked = std::slice::from_ref(&blocked_range);
        let _ =
            Parser::wikidot_math_designated_end_with_blocked(text, body_start, blocked);

        let source = "\u{5b}\u{5b}span_]]x\u{5b}\u{5b}span_]]y\u{5b}\u{5b}/span_]]z\u{5b}\u{5b}/span_]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("span opener");
        }
        let _ = parser.wikidot_alias_has_compatible_close(
            &crate::parsing::rule::impls::block::blocks::BLOCK_SPAN,
            "block-span-alias-pair",
            parser.current().span_start(),
        );

        let source = "\u{5b}\u{5b}div]]\n# h\n\u{5b}\u{5b}/cell]]\n\u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        let cell_close = source.find("\u{5b}\u{5b}/cell]]").expect("cell close");
        while parser.current().span_start() < cell_close {
            parser.step().expect("cell close token");
        }
        parser.push_body_end_boundary(&["cell"], false);
        parser.push_body_end_boundary(&["div"], false);
        let _ = parser.consume_body_no_paragraphs(&BLOCK_DIV, false, false, |_| {});

        let source = "x";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::RightBlock, "]]", 0..1),
            tok(Token::RightBracket, "]", 0..1),
            tok(Token::InputEnd, "", 0..0),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.get_head_map_with_body_start_wikidot_custom(
            &BLOCK_MODULE,
            true,
            parse_wikidot_attribute_field,
            false,
        );

        for source in [
            " collapsible \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]y",
            " collapsible \u{5b}\u{5b}footnote]]x\u{5b}\u{5b}/footnote]]]y",
        ] {
            let base = crate::tokenize(source);
            let opener = source.find('\u{5b}').expect("footnote opener");
            let mut parser = Parser::new(&base, &page_info, &settings);
            while parser.current().span_start() < opener {
                parser.step().expect("head token");
            }
            let _ = parser.get_head_map_with_body_start_wikidot_custom(
                &BLOCK_COLLAPSIBLE,
                true,
                parse_wikidot_attribute_field,
                true,
            );
        }
        for source in [
            " collapsible \u{5b}\u{5b}iftags -x]]a\u{5b}\u{5b}/iftags]]",
            " collapsible \u{5b}\u{5b}iftags -x]]a\u{5b}\u{5b}/iftags]]]",
            " collapsible \u{5b}\u{5b}iftags -x]]a\u{5b}\u{5b}/iftags]]]]",
        ] {
            let base = crate::tokenize(source);
            let opener = source.find('\u{5b}').expect("iftags opener");
            let mut parser = Parser::new(&base, &page_info, &settings);
            while parser.current().span_start() < opener {
                parser.step().expect("head token");
            }
            let _ = parser.get_head_map_with_body_start_wikidot_custom(
                &BLOCK_COLLAPSIBLE,
                true,
                parse_wikidot_attribute_field,
                true,
            );
        }

        let source = "\u{5b}\u{5b}size 50%]]x\u{5b}\u{5b}/size]]]";
        let base = crate::tokenize(source);
        let tokens: Vec<ExtractedToken> = base
            .tokens()
            .iter()
            .map(|token| {
                if token.slice_in(source).contains("]]]") {
                    tok(Token::RightBlock, "]]", token.span())
                } else {
                    token.clone()
                }
            })
            .collect();
        let synthetic = base.with_tokens(tokens);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("size opener");
        }
        let _ = parser.try_consume_collapsible_head_size();

        let source = "\u{5b}\u{5b}/x]]y";
        let base = crate::tokenize(source);
        let tokens: Vec<ExtractedToken> = base
            .tokens()
            .iter()
            .filter(|token| token.token != Token::InputEnd)
            .cloned()
            .collect();
        let synthetic = base.with_tokens(tokens);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("end token");
        }
        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&parser, false);

        let synthetic = base.with_tokens(vec![
            tok(Token::Identifier, "x", 0..1),
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::Identifier, "y", 0..1),
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::InputEnd, "", 0..0),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&parser, false);

        let source = "x\n\u{5b}\u{5b}/ul]]\n";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Identifier || parser.current_slice() != "x"
        {
            parser.step().expect("x");
        }
        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&parser, true);

        let base = crate::tokenize("x");
        let synthetic = base.with_tokens(vec![
            tok(Token::Quote, ">", 0..1),
            tok(Token::LineBreak, "\n", 0..1),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = parser.has_deeper_blank_row_before_content(&BLOCK_UL, 1);

        for (rule, source) in [
            (&BLOCK_OL, "x\n\u{5b}\u{5b}/ul]]"),
            (&BLOCK_UL, "x\n\u{5b}\u{5b}/ul]]"),
            (&BLOCK_OL, "x\n\u{5b}\u{5b}/ul]]\ny"),
            (&BLOCK_UL, "x\n\u{5b}\u{5b}/ul]]\ny"),
            (&BLOCK_UL, "x\n\n\u{5b}\u{5b}/ul]]"),
            (&BLOCK_LI, "x\n\n\u{5b}\u{5b}/li]]"),
        ] {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                let mut parser = Parser::new(&base, &page_info, &settings);
                parser.step_n(index).expect("hoist token");
                let _ = parser.hoist_unquoted_close_shallow_text(rule);
            }
        }
    }

    #[test]
    fn residual_fifth_wave_small_gaps() {
        let (page_info, settings) = page_settings(Layout::Wikidot);

        let source = "> \u{5b}\u{5b}/ul_]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::Quote {
            parser.step().expect("quote");
        }
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let _ = parser.consume_body_no_paragraphs(&BLOCK_UL, false, false, |_| {});

        let base = crate::tokenize("x");
        let synthetic = base.with_tokens(vec![tok(Token::LineBreak, "\n", 0..1)]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        parser.install_quote_body_cursor_with_literal_residuals(0);
        assert!(!parser.shallower_li_quoted_list_close_ahead(&BLOCK_UL));

        let base = crate::tokenize("x");
        let synthetic = base.with_tokens(vec![
            tok(Token::Identifier, "x", 0..1),
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::LineBreak, "\n", 0..1),
            tok(Token::Identifier, "y", 0..1),
            tok(Token::InputEnd, "", 0..0),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        let _ = Parser::<'_, '_>::unquoted_merge_follow_decision(&parser, false);

        for source in [
            "x\n* a",
            "x\n\n* a",
            "x\n\n\n* a",
            "x\n* \u{5b}\u{5b}size 50%]]a\nb\u{5b}\u{5b}/size]]\n",
            "\n* a",
        ] {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                let mut parser = Parser::new(&base, &page_info, &settings);
                parser.step_n(index).expect("list token");
                parser.mark_virtual_start_of_line();
                parser.set_gate_items_allowed(true);
                parser.set_in_wikidot_single_line_content(true);
                parser.set_in_wikidot_definition_list_line(true);
                let _ = parser.get_body_element_segments_iftags(&BLOCK_IFTAGS);
            }
        }
    }

    #[test]
    fn residual_sixth_wave_cross_and_hidden_quote() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let sources = [
            "\u{5b}\u{5b}div]]\n\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]]\n\n",
            "\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li_]]x\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/ul]]",
            "\u{5b}\u{5b}ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/div]]",
            "\u{5b}\u{5b}div]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]]\n\u{5b}\u{5b}/li]]\n",
        ];
        for source in sources {
            let original = crate::tokenize(source);
            for cut in 1..=original.tokens().len() {
                let tokens = original.tokens()[..cut].to_vec();
                let truncated = original.with_tokens(tokens);
                let base = Parser::new(&truncated, &page_info, &settings);
                for index in 1..truncated.tokens().len() {
                    let mut parser = base.clone();
                    parser.step_n(index).expect("index exists");
                    parser.compute_wikidot_li_cross_scan();
                    parser.compute_wikidot_li_pairing();
                }
            }
        }

        let source = "> \u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().token != Token::LeftBlockEnd {
            parser.step().expect("div close");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor_at_current_line_with_literal_residuals(1);
        parser.set_discarding_hidden_body(true);
        parser.push_hidden_body_boundary(&["iftags"], true);
        parser.push_hidden_body_boundary(&["div"], true);
        parser.push_hidden_body_boundary(&["extra"], true);
        let _ = parser.get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, 1);
    }

    #[test]
    fn residual_batch5_cross_scan_opaque_and_redundant_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let opaque_li_source = "\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]]@@\u{5b}\u{5b}/li]]@@";
        let base = crate::tokenize(opaque_li_source);
        let close = opaque_li_source
            .rfind("\u{5b}\u{5b}/li]]")
            .expect("li closer");
        let parser = Parser::new(&base, &page_info, &settings);
        assert!(parser.wikidot_li_cross_byte_opaque(close));
        parser.compute_wikidot_li_cross_scan();
        assert!(parser.wikidot_li_cross_tail_has_content());
        assert!(!parser.wikidot_li_cross_tail_li_at(close));

        let opaque_list_source = "\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/div]]@@\u{5b}\u{5b}/ul]]@@";
        let base = crate::tokenize(opaque_list_source);
        let close = opaque_list_source
            .rfind("\u{5b}\u{5b}/ul]]")
            .expect("ul closer");
        let parser = Parser::new(&base, &page_info, &settings);
        assert!(parser.wikidot_li_cross_byte_opaque(close));
        parser.compute_wikidot_li_cross_scan();
        assert!(parser.wikidot_li_cross_tail_has_content());
        assert!(!parser.wikidot_li_cross_tail_list_at(close));

        let redundant_source = "\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(redundant_source);
        let parser = Parser::new(&base, &page_info, &settings);
        parser.compute_wikidot_li_cross_scan();
        let mut search = 0usize;
        let mut closes = Vec::new();
        while let Some(at) = redundant_source[search..].find("\u{5b}\u{5b}/ul]]") {
            let pos = search + at;
            closes.push(pos);
            search = pos + 1;
        }
        assert!(parser.wikidot_li_cross_redundant_at(closes[0]));

        let sat_list_source = "\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]x\u{5b}\u{5b}/ul]]\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(sat_list_source);
        let parser = Parser::new(&base, &page_info, &settings);
        parser.compute_wikidot_li_cross_scan();
        let close = sat_list_source
            .rfind("\u{5b}\u{5b}/ul]]")
            .expect("final ul closer");
        assert!(parser.wikidot_li_cross_redundant_at(close));

        let sat_front_source = "\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}/div]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/ul]]\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(sat_front_source);
        let parser = Parser::new(&base, &page_info, &settings);
        parser.compute_wikidot_li_cross_scan();
        let close = sat_front_source
            .rfind("\u{5b}\u{5b}/ul]]")
            .expect("final ul closer");
        assert!(parser.wikidot_li_cross_redundant_at(close));

        let opaque_close_source = "\u{5b}\u{5b}div]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}/div]]@@\u{5b}\u{5b}/ul]]@@\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(opaque_close_source);
        let parser = Parser::new(&base, &page_info, &settings);
        parser.compute_wikidot_li_cross_scan();
        let close = opaque_close_source
            .rfind("\u{5b}\u{5b}/ul]]")
            .expect("depth zero ul closer");
        assert!(parser.wikidot_li_cross_redundant_at(close));
    }

    #[test]
    fn residual_batch5_segment_and_hoist_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        for source in ["x\n* a", "x\n* a\n", "* a\nx", "[!--x--]\n* a"] {
            let base = crate::tokenize(source);
            let mut parser = Parser::new(&base, &page_info, &settings);
            parser.step().expect("first content token");
            parser.mark_virtual_start_of_line();
            parser.set_gate_items_allowed(true);
            parser.set_in_wikidot_single_line_content(true);
            parser.set_in_wikidot_definition_list_line(true);
            parser.set_wikidot_iftags_body_end(Some(usize::MAX));
            let result = parser.get_body_element_segments_iftags(&BLOCK_IFTAGS);
            let success = result.expect("segments");
            let (segments, _, _) = success.item.0;
            if source.starts_with("[!--") {
                assert_eq!(segments.len(), 2, "{source:?}: {segments:?}");
            }
        }

        let source = "x\n";
        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.step().expect("x token");
        parser.note_fused_name_residual(0);
        assert!(
            parser
                .get_body_element_segments_iftags(&BLOCK_IFTAGS)
                .is_ok()
        );

        let base = crate::tokenize(source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.step().expect("x token");
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor_with_literal_residuals(1);
        parser.note_fused_name_residual(0);
        assert!(
            parser
                .get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, 1)
                .is_ok()
        );

        let source = "x\n\n\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::Identifier, "x", 0..1),
            tok(Token::LineBreak, "\n", 1..2),
            tok(Token::ParagraphBreak, "\n", 2..3),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 3..6),
            tok(Token::Identifier, "ul", 6..8),
            tok(Token::RightBlock, "]]", 8..10),
            tok(Token::InputEnd, "", 10..10),
        ]);
        let parser = Parser::new(&synthetic, &page_info, &settings);
        assert!(Parser::scan_unquoted_close_shallow_lines(&parser, true).is_some());

        let source = "x\n\n\n\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(source);
        let synthetic = base.with_tokens(vec![
            tok(Token::Identifier, "x", 0..1),
            tok(Token::LineBreak, "\n", 1..2),
            tok(Token::ParagraphBreak, "\n", 2..3),
            tok(Token::ParagraphBreak, "\n", 3..4),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 4..7),
            tok(Token::Identifier, "ul", 7..9),
            tok(Token::RightBlock, "]]", 9..11),
            tok(Token::InputEnd, "", 11..11),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        assert_eq!(
            parser.hoist_unquoted_close_shallow_text(&BLOCK_UL).ok(),
            Some(true)
        );
    }

    #[test]
    fn residual_batch5_math_and_quote_edge_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}math]]\n\u{5b}\u{5b}\n\u{5b}\u{5b}/math]]",
            "\u{5b}\u{5b}math]]\n\u{5b}\u{5b}iftags\n\u{5b}\u{5b}/math]]",
        ] {
            let base = crate::tokenize(source);
            let mut parser = Parser::new(&base, &page_info, &settings);
            parser.set_block(&BLOCK_MATH);
            while parser.current().token != Token::LineBreak {
                parser.step().expect("math head break");
            }
            parser.step().expect("math body start");
            let _ = parser.get_math_body_text(&BLOCK_MATH);
        }

        let source = "> x\n\n> \u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        for index in 1..base.tokens().len() {
            let mut parser = Parser::new(&base, &page_info, &settings);
            parser.step_n(index).expect("quote token");
            parser.set_native_blockquote_depth(Some(1));
            parser.install_quote_body_cursor(1);
            let _ = parser.get_native_blockquote_body_text(&BLOCK_DIV, 1);
        }

        let no_prefix_source = "x\n> \u{5b}\u{5b}/div]]";
        let no_prefix_base = crate::tokenize(no_prefix_source);
        let mut no_prefix = Parser::new(&no_prefix_base, &page_info, &settings);
        no_prefix.step().expect("body text token");
        no_prefix.set_native_blockquote_depth(Some(1));
        no_prefix.install_quote_body_cursor_at_current_line(1);
        no_prefix.cache_quote_scan_outcomes(
            BLOCK_DIV.name,
            1,
            true,
            &[no_prefix.current().span_start()],
            QuoteScanOutcome::HasCandidateClose,
        );
        assert!(matches!(
            no_prefix.get_native_blockquote_body_text(&BLOCK_DIV, 1),
            Err(err) if err.kind() == ParseErrorKind::EndOfInput
        ));

        let source = "\u{5b}\u{5b}li]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]y\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\u{5b}\u{5b}div]]z\u{5b}\u{5b}/div]]";
        let base = crate::tokenize(source);
        let nested = source.find("\u{5b}\u{5b}ul]]").expect("nested list");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().span_start() < nested {
            parser.step().expect("item body token");
        }
        assert!(
            parser
                .consume_wikidot_li_body_segments(&BLOCK_LI, None)
                .is_ok()
        );
    }

    #[test]
    fn native_blockquote_body_text_maps_runtime_ranges_after_dequoting() {
        use crate::delayed::{InputSegment, TextOrigin};

        let value = "漢字<img src=x onerror=alert(1)>";
        let (page_info, settings) = page_settings(Layout::Wikijump);
        for (closer, expected_suffix) in [
            ("\n> [[/html]]", "second line"),
            (" trailing[[/html]]", "second line trailing"),
        ] {
            let source = format!("[[html]]\n> {value}\n> second line{closer}");
            let value_start = source.find(value).expect("runtime value");
            let value_end = value_start + value.len();
            let tokenization = crate::tokenizer::tokenize_delayed_segments(
                &source,
                &[
                    InputSegment::text(0..value_start, TextOrigin::Authored),
                    InputSegment::text(value_start..value_end, TextOrigin::RuntimeScalar),
                    InputSegment::text(value_end..source.len(), TextOrigin::Authored),
                ],
            );
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LineBreak {
                parser.step().expect("html head");
            }
            parser.set_native_blockquote_depth(Some(1));
            parser.install_quote_body_cursor(1);

            let (body, ranges) = parser
                .get_body_text_with_runtime_text_ranges(&BLOCK_HTML)
                .expect("dequoted html body");

            assert_eq!(body, format!("{value}\n{expected_suffix}"));
            assert_eq!(ranges, vec![0..value.len()]);
        }

        let source = format!("[[html]]\n> {value}");
        let value_start = source.find(value).expect("runtime value");
        let tokenization = crate::tokenizer::tokenize_delayed_segments(
            &source,
            &[
                InputSegment::text(0..value_start, TextOrigin::Authored),
                InputSegment::text(value_start..source.len(), TextOrigin::RuntimeScalar),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("html head");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor(1);
        assert!(
            parser
                .get_body_text_with_runtime_text_ranges(&BLOCK_HTML)
                .is_err()
        );
    }

    #[test]
    fn native_blockquote_runtime_range_reader_rejects_unprepared_rows() {
        let (page_info, settings) = page_settings(Layout::Wikijump);
        for source in ["[[html]]\nbody", "[[html]]\n> body"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::LineBreak {
                parser.step().expect("html head");
            }
            parser.set_native_blockquote_depth(Some(1));
            parser.install_quote_body_cursor(1);
            let body_line_start = parser.current().span_end();
            parser.cache_native_quote_scan(
                &BLOCK_HTML,
                1,
                true,
                &[body_line_start],
                QuoteScanOutcome::HasCandidateClose,
            );

            assert!(
                parser
                    .get_body_text_with_runtime_text_ranges(&BLOCK_HTML)
                    .is_err(),
                "{source:?}"
            );
        }
    }

    #[test]
    fn native_blockquote_body_text_covers_non_linebreak_entry_and_runtime_trim() {
        use crate::delayed::{InputSegment, TextOrigin};

        let (page_info, settings) = page_settings(Layout::Wikijump);

        // Start directly on the quoted body line (not on the head's LineBreak).
        let value = "漢字<img src=x onerror=alert(1)>";
        let source = format!("[[html]]\n> {value}\n> second line\n> [[/html]]");
        let value_start = source.find(value).expect("runtime value");
        let value_end = value_start + value.len();
        let tokenization = crate::tokenizer::tokenize_delayed_segments(
            &source,
            &[
                InputSegment::text(0..value_start, TextOrigin::Authored),
                InputSegment::text(value_start..value_end, TextOrigin::RuntimeScalar),
                InputSegment::text(value_end..source.len(), TextOrigin::Authored),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("html head");
        }
        parser.step().expect("enter quoted line");
        assert_ne!(parser.current().token, Token::LineBreak);
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor(1);
        let (body, ranges) = parser
            .get_body_text_with_runtime_text_ranges(&BLOCK_HTML)
            .expect("dequoted html body from quote line");
        assert_eq!(body, format!("{value}\nsecond line"));
        assert_eq!(ranges, vec![0..value.len()]);

        // Authored-only body closing on a standalone quote line skips range clamping.
        let authored_source = "[[html]]\n> plain line\n> [[/html]]";
        let authored_tokens = crate::tokenize(authored_source);
        let mut parser = Parser::new(&authored_tokens, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("html head");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor(1);
        let (body, ranges) = parser
            .get_body_text_with_runtime_text_ranges(&BLOCK_HTML)
            .expect("authored dequoted html body");
        assert_eq!(body, "plain line");
        assert!(ranges.is_empty());

        // Non-matching closer inside the quoted body leaves the scan running.
        let foreign_closer_source = "[[html]]\n> [[/div]]\n> [[/html]]";
        let foreign_tokens = crate::tokenize(foreign_closer_source);
        let mut parser = Parser::new(&foreign_tokens, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("html head");
        }
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor(1);
        let (body, ranges) = parser
            .get_body_text_with_runtime_text_ranges(&BLOCK_HTML)
            .expect("foreign closer ignored inside html body");
        assert_eq!(body, "[[/div]]");
        assert!(ranges.is_empty());

        // Pre-prepared cursor on an unquoted line with a cached close candidate
        // fails absolute quote-prefix extraction with EndOfInput.
        let unquoted_source = "[[html]]\nplain\n> [[/html]]";
        let unquoted_tokens = crate::tokenize(unquoted_source);
        let mut parser = Parser::new(&unquoted_tokens, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("html head");
        }
        parser.step().expect("enter unquoted line");
        parser.set_native_blockquote_depth(Some(1));
        parser.install_quote_body_cursor_at_current_line(1);
        let body_line_start = parser.current().span_start();
        parser.cache_native_quote_scan(
            &BLOCK_HTML,
            1,
            true,
            &[body_line_start],
            QuoteScanOutcome::HasCandidateClose,
        );
        let err = parser
            .get_native_blockquote_body_text_with_runtime_text_ranges(&BLOCK_HTML, 1)
            .expect_err("unquoted line cannot yield quote prefix");
        assert_eq!(err.kind(), ParseErrorKind::EndOfInput);
    }

    #[test]
    fn residual_batch5_quote_gate_paths() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let sources = [
            "> > a\n> b\n> \u{5b}\u{5b}/iftags]]",
            "> > a\n\n> \u{5b}\u{5b}/iftags]]",
            "> a\n> > b\n> \u{5b}\u{5b}/iftags]]",
            "> > \u{5b}\u{5b}li]]x\n> y\n> \u{5b}\u{5b}/ul]]",
            "> \u{5b}\u{5b}iftags -x]]\n>> \n> x\n> \u{5b}\u{5b}/iftags]]",
            "> b\n\u{5b}\u{5b}/iftags]]",
            "> b\n\n> \u{5b}\u{5b}/iftags]]",
            "> b\n\n\u{5b}\u{5b}/iftags]]",
            ">> b\n> c\n\u{5b}\u{5b}/iftags]]",
            "> b\n> c\n\u{5b}\u{5b}/iftags]]",
            "> > a\n\n> b",
        ];
        let mut saw_quote_row = false;
        for source in sources {
            let base = crate::tokenize(source);
            for index in 1..base.tokens().len() {
                for rule in [&BLOCK_IFTAGS, &BLOCK_DIV, &BLOCK_UL, &BLOCK_LI] {
                    for depth in [1_usize, 2, 3] {
                        let mut parser = Parser::new(&base, &page_info, &settings);
                        parser.step_n(index).expect("quote token");
                        parser.set_native_blockquote_depth(Some(depth));
                        parser.install_quote_body_cursor_with_literal_residuals(depth);
                        let success = parser
                            .get_body_element_segments_iftags_in_quote(rule, depth)
                            .expect("quote gate segments");
                        let (segments, _) = success.item;
                        for segment in segments {
                            if matches!(segment.kind, QuoteGateSegmentKind::QuoteRow(_)) {
                                saw_quote_row = true;
                            }
                        }
                    }
                }
            }
        }
        assert!(saw_quote_row);
    }
    #[test]
    fn residual_batch6_remaining_edges() {
        let (page_info, settings) = page_settings(Layout::Wikidot);
        let div_source = "x\n\n\u{5b}\u{5b}div]]\u{5b}\u{5b}/div]]";
        let base = crate::tokenize(div_source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.step().expect("x token");
        parser.mark_virtual_start_of_line();
        parser.set_gate_items_allowed(true);
        parser.set_in_wikidot_single_line_content(true);
        parser.set_in_wikidot_definition_list_line(true);
        let result = parser.get_body_element_segments_iftags(&BLOCK_IFTAGS);
        assert!(result.is_ok());

        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.step().expect("x token");
        parser.install_quote_body_cursor_at_current_line_with_literal_residuals(1);
        let result = parser.get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, 1);
        assert!(result.is_ok());

        let sentinel_source = "> b\n> [!--ftml-crossed-ol-open--]\n\n> c";
        let base = crate::tokenize(sentinel_source);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.step().expect("quote token");
        parser.set_native_blockquote_depth(Some(2));
        parser.install_quote_body_cursor_with_literal_residuals(2);
        let result = parser.get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, 2);
        assert!(result.is_ok());

        let hoist_source = "alpha\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(hoist_source);
        let synthetic = base.with_tokens(vec![
            tok(Token::Identifier, "alpha", 0..5),
            tok(Token::InputEnd, "", 5..5),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 5..8),
            tok(Token::Identifier, "ul", 8..10),
            tok(Token::RightBlock, "]]", 10..12),
            tok(Token::InputEnd, "", 12..12),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        assert_eq!(
            parser.hoist_unquoted_close_shallow_text(&BLOCK_UL).ok(),
            Some(true)
        );

        let noncontiguous = "alpha\n\n> deeper\nbeta\n\u{5b}\u{5b}/ul]]";
        let base = crate::tokenize(noncontiguous);
        let mut parser = Parser::new(&base, &page_info, &settings);
        parser.step().expect("alpha token");
        assert_eq!(
            parser.hoist_unquoted_close_shallow_text(&BLOCK_UL).ok(),
            Some(true)
        );

        let math_source = "\u{5b}\u{5b}math]]\n\u{5b}\u{5b}xxxx\n\u{5b}\u{5b}/math]]";
        let base = crate::tokenize(math_source);
        let body = math_source.find('\n').expect("body newline") + 1;
        let closer = math_source
            .rfind("\u{5b}\u{5b}/math]]")
            .expect("math closer");
        let synthetic = base.with_tokens(vec![
            tok(Token::LeftBlock, "\u{5b}\u{5b}", body..body + 2),
            tok(Token::GeneratedPageLink, "", body + 2..body + 2),
            tok(Token::LineBreak, "\n", closer - 1..closer),
            tok(Token::LeftBlockEnd, "\u{5b}\u{5b}/", closer..closer + 3),
            tok(Token::Identifier, "math", closer + 3..closer + 7),
            tok(Token::RightBlock, "]]", closer + 7..closer + 9),
            tok(Token::InputEnd, "", closer + 9..closer + 9),
        ]);
        let mut parser = Parser::new(&synthetic, &page_info, &settings);
        let result = parser.get_math_body_text(&BLOCK_MATH);
        assert!(result.is_ok());

        let nested_source = "\u{5b}\u{5b}li]]\u{5b}\u{5b}ul]]\u{5b}\u{5b}li]]y\u{5b}\u{5b}/li]]\u{5b}\u{5b}/ul]]\n\n\n\u{5b}\u{5b}div]]z\u{5b}\u{5b}/div]]";
        let base = crate::tokenize(nested_source);
        let nested = nested_source.find("\u{5b}\u{5b}ul]]").expect("nested list");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().span_start() < nested {
            parser.step().expect("item body token");
        }
        let result = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
        assert!(result.is_ok());
    }

    #[test]
    fn module_head_terminator_consumes_trailing_right_bracket() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}module CSS a=1]]]\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("left block token");
        let head = parser.get_block_name(false).expect("module head");
        let result = parser.get_module_head_name_map_with_body_start_wikidot(
            &BLOCK_MODULE,
            head.in_head,
        );
        assert!(result.is_ok());
    }

    #[test]
    fn pop_trailing_line_break_removes_only_trailing_breaks() {
        let mut with_break = vec![text!("a"), Element::LineBreak];
        pop_trailing_line_break(&mut with_break);
        assert_eq!(with_break, vec![text!("a")]);

        let mut with_breaks = vec![
            text!("a"),
            Element::LineBreaks(std::num::NonZeroU32::new(2).expect("non-zero")),
        ];
        pop_trailing_line_break(&mut with_breaks);
        assert_eq!(with_breaks, vec![text!("a")]);

        let mut with_text = vec![text!("a")];
        pop_trailing_line_break(&mut with_text);
        assert_eq!(with_text, vec![text!("a")]);
    }

    #[test]
    fn hidden_body_iftags_end_in_comment_checks_offset() {
        let source = "a [!-- [[/iftags]] --] b";
        let inside = source.find("[[/iftags]]").expect("comment close");
        assert!(!hidden_body_iftags_end_in_comment(source, None, |_| true));
        assert!(!hidden_body_iftags_end_in_comment(
            source,
            Some(inside),
            |_| false,
        ));
        assert!(!hidden_body_iftags_end_in_comment(source, Some(0), |_| {
            true
        },));
        assert!(hidden_body_iftags_end_in_comment(
            source,
            Some(inside),
            |offset| offset == inside,
        ));
    }

    #[test]
    fn record_math_iftags_gate_handles_all_positions() {
        let mut removals = Vec::new();
        let mut gated = Vec::new();
        assert!(!record_math_iftags_gate(
            2,
            10,
            20,
            Some(18),
            &mut removals,
            &mut gated,
        ));
        assert_eq!(removals, vec![(10, 18)]);
        assert_eq!(gated, vec![(2, 18)]);

        assert!(!record_math_iftags_gate(
            2,
            10,
            20,
            None,
            &mut removals,
            &mut gated,
        ));
        assert_eq!(gated.last(), Some(&(2, 10)));

        assert!(!record_math_iftags_gate(
            2,
            20,
            20,
            None,
            &mut removals,
            &mut gated,
        ));
        assert_eq!(gated.last(), Some(&(2, 20)));

        assert!(record_math_iftags_gate(
            2,
            25,
            20,
            None,
            &mut removals,
            &mut gated,
        ));
        assert_eq!(gated.last(), Some(&(2, 25)));
    }

    #[test]
    fn should_skip_blank_after_explicit_list_checks_preconditions() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\n\n----\n");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("paragraph break");
        let explicit_list = vec![vec![Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: crate::tree::AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }]];
        assert!(should_skip_blank_after_explicit_list(
            &parser,
            &explicit_list
        ));
        assert!(!should_skip_blank_after_explicit_list(&parser, &[]));
    }

    #[test]
    fn strip_leading_newline_handles_present_and_absent() {
        let mut with_nl = Cow::Borrowed("\nhello");
        strip_leading_newline(&mut with_nl);
        assert_eq!(with_nl.as_ref(), "hello");

        let mut without_nl = Cow::Borrowed("hello");
        strip_leading_newline(&mut without_nl);
        assert_eq!(without_nl.as_ref(), "hello");
    }

    #[test]
    fn wikidot_image_head_at_enclosing_inline_close_returns_false_on_malformed_end() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("\u{5b}\u{5b}/");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("left block end");
        parser.enter_wikidot_span_body(false);
        assert!(!wikidot_image_head_at_enclosing_inline_close(&parser));
    }

    #[test]
    fn consume_wikidot_li_body_segments_skips_blank_after_explicit_list() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}li]]\u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]y\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\n----\n\u{5b}\u{5b}/li]]";
        let base = crate::tokenize(source);
        let nested = source.find("\u{5b}\u{5b}ul]]").expect("nested list");
        let mut parser = Parser::new(&base, &page_info, &settings);
        while parser.current().span_start() < nested {
            parser.step().expect("item body token");
        }
        parser.set_rule(crate::parsing::rule::impls::block::RULE_BLOCK);
        parser.enter_wikidot_scored_div_body();
        let result = parser.consume_wikidot_li_body_segments(&BLOCK_LI, None);
        assert!(result.is_ok());
    }

    #[test]
    fn quoted_code_unclosed_and_paragraph_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "> \u{5b}\u{5b}code]]\n> unclosed",
            "> \u{5b}\u{5b}code]]\n> x\n\n",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }

    #[test]
    fn hidden_iftags_body_with_closer_in_comment() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}iftags +missing]]\n\u{5b}\u{5b}div]]\n[!-- \u{5b}\u{5b}/iftags]] --]";
        let tokenization = crate::tokenize(source);
        let _ = crate::parse(&tokenization, &page_info, &settings);
    }

    #[test]
    fn quoted_list_item_closed_by_unquoted_ul_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "> \u{5b}\u{5b}ul]]\n> \u{5b}\u{5b}li]]\n> x\n\u{5b}\u{5b}/ul]]";
        let tokenization = crate::tokenize(source);
        let _ = crate::parse(&tokenization, &page_info, &settings);
    }

    #[test]
    fn final_coverage_parser_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for blank_src in [
            "[[div_]]\n[[ul]]\n[[li]]\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n[[div]]\ny\n[[/div]]\n[[/li]]\n[[/ul]]\n[[/div_]]",
            "[[span_]]\n[[ul]]\n[[li]]\n[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n\n[[div]]\ny\n[[/div]]\n[[/li]]\n[[/ul]]\n[[/span_]]",
            "[[iftags +missing]]\n[[ul]]\n[[li]]\n[!-- [[/iftags]] raw-comment --]\n[[/li]]\n[[/ul]]\n[[/iftags]]",
            "[[iftags +missing]]\n[[ul]]\n[[li]]\n[[div]]\n[!-- [[/iftags]] raw-comment --]\n[[/div]]\n[[/li]]\n[[/ul]]\n[[/iftags]]",
        ] {
            let blank_tok = crate::tokenize(blank_src);
            let _ = crate::parse(&blank_tok, &page_info, &settings);
        }

        let cmt_src = "[!-- [[/iftags]] raw-comment --]\n[[/li]]";
        let cmt_tok = crate::tokenize(cmt_src);
        let mut p_cmt = Parser::new(&cmt_tok, &page_info, &settings);
        while p_cmt.current().token != Token::LeftComment {
            p_cmt.step().unwrap();
        }
        p_cmt.set_discarding_hidden_body(true);
        p_cmt.set_wikidot_iftags_body_end(Some(5));
        p_cmt.push_hidden_body_boundary(&["iftags"], false);
        let _ = p_cmt.consume_wikidot_li_body_segments(
            &crate::parsing::rule::impls::block::blocks::BLOCK_LI,
            None,
        );
        p_cmt.pop_hidden_body_boundary();
    }
}

#[cfg(test)]
mod projcov2_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::rule::impls::block::blocks::{
        BLOCK_BOLD, BLOCK_IFTAGS, BLOCK_LI, BLOCK_SPAN,
    };
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::AcceptsPartial;

    fn wikidot_parser<'t>(
        tokenization: &'t crate::Tokenization<'t>,
        page_info: &'t PageInfo<'t>,
        settings: &'t WikitextSettings,
    ) -> Parser<'t, 't> {
        Parser::new(tokenization, page_info, settings)
    }

    #[test]
    fn projcov2_nested_module_trailing_text_and_zero_byte_inner() {
        assert_eq!(
            classify_wikidot_nested_module("[[module ListPages]] tail"),
            WikidotNestedModuleKind::NonEmptyInner,
        );
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[/module]]");
        let parser = wikidot_parser(&tokenization, &page_info, &settings);
        assert!(wikidot_nested_module_disqualifies_body(
            "[[module ListPages]]",
            &parser,
        ));
    }

    #[test]
    fn projcov2_encoded_values_without_provided_tables() {
        let source = "a @@x@@ b";
        let field = CommentElidedText::new(source, 0..source.len(), Vec::new());
        assert!(
            wikidot_encoded_attribute_value(&field, 0..source.len(), &|| None).is_some()
        );
        let source = "@@@@x@@";
        let field = CommentElidedText::new(source, 0..source.len(), Vec::new());
        assert!(
            wikidot_encoded_href_atrun_value(&field, 0..source.len(), &|| None).is_some()
        );
    }

    #[test]
    fn projcov2_iftags_segments_terminate_at_list_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[/li]]");
        let mut parser = wikidot_parser(&tokenization, &page_info, &settings);
        parser.set_accepts_partial(AcceptsPartial::ListItem);
        assert!(
            parser
                .get_body_element_segments_iftags(&BLOCK_IFTAGS)
                .is_ok()
        );
        let mut parser = wikidot_parser(&tokenization, &page_info, &settings);
        parser.set_accepts_partial(AcceptsPartial::ListItem);
        assert!(
            parser
                .get_body_element_segments_iftags_in_quote(&BLOCK_IFTAGS, 1)
                .is_ok()
        );
    }

    #[test]
    fn projcov2_legacy_inline_container_body() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x[[/b]]");
        let mut parser = wikidot_parser(&tokenization, &page_info, &settings);
        let result = parser.get_body_elements_inline_container(
            &BLOCK_BOLD,
            ContainerType::Bold,
            AttributeMap::new(),
        );
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn projcov2_dead_tail_head_control_start_and_single_control() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let tokenization = crate::tokenize("\u{1}abc");
        let mut parser = wikidot_parser(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 1 {
            parser.step().expect("control token");
        }
        let key = parser.wikidot_head_dead_key(BlockKind::Span, true);
        parser.record_wikidot_head_dead_tail(key, 0);
        let error = parser
            .try_wikidot_dead_tail_head(&BLOCK_SPAN, true, parse_wikidot_attribute_field)
            .expect_err("dead tail has no head terminator");
        assert_eq!(error.kind(), ParseErrorKind::BlockMissingCloseBrackets);

        let tokenization = crate::tokenize("\u{1}");
        let mut parser = wikidot_parser(&tokenization, &page_info, &settings);
        let key = parser.wikidot_head_dead_key(BlockKind::Span, true);
        parser.record_wikidot_head_dead_tail(key, 0);
        let error = parser
            .try_wikidot_dead_tail_head(&BLOCK_SPAN, true, parse_wikidot_attribute_field)
            .expect_err("single discarded control is not a head");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn projcov2_same_line_attrs_missing_name() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let mut parser = wikidot_parser(&tokenization, &page_info, &settings);
        let error = parser
            .get_head_name_map_wikidot_same_line_attrs(&BLOCK_SPAN, false)
            .expect_err("not in head");
        assert_eq!(error.kind(), ParseErrorKind::BlockMissingName);
    }

    #[test]
    fn projcov2_quoted_li_body_literal_residual_line_break() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x\n[[/div]]");
        let mut parser = wikidot_parser(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LineBreak {
            parser.step().expect("line break");
        }
        parser.install_quote_body_cursor_with_literal_residuals(1);
        let error = parser
            .consume_wikidot_li_body_segments(&BLOCK_LI, None)
            .expect_err(
                "a foreign close after the residual line break ends the body scan",
            );
        assert_eq!(error.kind(), ParseErrorKind::EndOfInput);
    }
}
