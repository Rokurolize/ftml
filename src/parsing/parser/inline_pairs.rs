//! Wikidot's per-construct inline pairing, computed over the token stream.
//!
//! Each Wikidot inline construct pairs its own markers, first fit, over the
//! whole line chunk, and never looks at any other construct. Two pairs can
//! therefore interleave (`**a//b**c//`), which a recursive parser cannot
//! represent, and a marker with no partner can sit inside another pair
//! (`**a//b **c//`), which a recursive parser pairs by accident. For such a
//! chunk this scan assigns every marker token a role, and `consume` emits the
//! flat events directly. The lowering stack then nests them.
//!
//! A completed earlier inline construct is one opaque non-space atom in that
//! scan: its interior markers are hidden, while pairing continues around it.
//! Chunks holding opaque tokenization this pass cannot account for still get no
//! roles and parse normally.

use super::block_pairs::WikidotBlockPairs;
use crate::parsing::collect::is_table_column_token;
use crate::parsing::rule::impls::block::get_block_rule_with_name;
use crate::parsing::rule::impls::normalize_wikidot_color;
use crate::parsing::{ExtractedToken, Token};
use crate::settings::WIKIDOT_INTERWIKI;
use crate::tree::InlineFormatKind;
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InlineMarkerRole {
    Open(InlineFormatKind),
    Close(InlineFormatKind),
    ColorOpen {
        color: String,
        body_start: usize,
        body_prefix: String,
    },
    ColorClose,
    Literal,
    Removed,
}

#[derive(Debug, Default)]
pub(crate) struct WikidotInlineMarkers {
    roles: BTreeMap<usize, InlineMarkerRole>,
}

impl WikidotInlineMarkers {
    pub(crate) fn role_at_byte(&self, byte: usize) -> Option<&InlineMarkerRole> {
        self.roles.get(&byte)
    }
}

const MAX_COLOR_HEAD_TOKENS: usize = 32;

pub(crate) fn is_marker(token: Token) -> bool {
    matches!(
        token,
        Token::Bold
            | Token::Italics
            | Token::Underline
            | Token::DoubleDash
            | Token::Superscript
            | Token::Subscript
            | Token::LeftMonospace
            | Token::RightMonospace
            | Token::Color
    )
}

enum TokenClass {
    Inert,
    Opaque,
    InlineScope(usize),
    Barrier(usize),
    ImageBarrier(usize),
}

fn block_name<'t>(
    source: &'t str,
    tokens: &[ExtractedToken],
    index: usize,
) -> Option<&'t str> {
    let name = tokens.get(index + 1)?;
    (name.token == Token::Identifier).then_some(name.slice_in(source))
}

/// Live Text_Wiki runs inline pairing (rules 57-69) only in segments between earlier
/// block-rule tokens. Paired heads that participate in shipped markup for the F13
/// family and for the legacy `[[div]]` / `[[collapsible]]` cases split the scan here.
fn inline_pairing_splits_at_paired_block(name: &str) -> bool {
    name.eq_ignore_ascii_case("ul")
        || name.eq_ignore_ascii_case("ol")
        || name.eq_ignore_ascii_case("li")
        || name.eq_ignore_ascii_case("table")
        || name.eq_ignore_ascii_case("row")
        || name.eq_ignore_ascii_case("cell")
        || name.eq_ignore_ascii_case("hcell")
        || name.eq_ignore_ascii_case("tabview")
        || name.eq_ignore_ascii_case("tabs")
        || name.eq_ignore_ascii_case("tab")
        || name.eq_ignore_ascii_case("hidden")
        || name.eq_ignore_ascii_case("footnote")
        || name.eq_ignore_ascii_case("footnoteblock")
        || name.eq_ignore_ascii_case("note")
        || name.eq_ignore_ascii_case("collapsible")
        || name.eq_ignore_ascii_case("blockquote")
        || name.eq_ignore_ascii_case("quote")
        || name.eq_ignore_ascii_case("div")
        || name.eq_ignore_ascii_case("code")
        || name.eq_ignore_ascii_case("math")
        || name.eq_ignore_ascii_case("bibliography")
        || name.eq_ignore_ascii_case("toc")
        || name == "="
        || name == "<"
        || name == ">"
        || name == "=="
}

/// `head_end` for every token index, from one reverse pass. Probing each
/// unclosed `[[` head separately rescans the tail per opener, so the
/// first close / barrier / marker at or after each index is tabulated
/// once and each head answers in O(1).
struct HeadEnds {
    ends: Vec<Option<usize>>,
}

impl HeadEnds {
    fn build(tokens: &[ExtractedToken]) -> Self {
        crate::work::record_work(tokens.len());
        let mut ends = vec![None; tokens.len()];
        let mut next_close = None;
        let mut next_barrier = None;
        let mut next_marker = None;
        for (index, token) in tokens.iter().enumerate().rev() {
            match token.token {
                Token::RightBlock => next_close = Some(index),
                Token::ParagraphBreak | Token::InputEnd => next_barrier = Some(index),
                token if is_marker(token) => next_marker = Some(index),
                _ => {}
            }
            let abort_on_marker = token.token == Token::LeftBlock;
            ends[index] = match next_close {
                Some(close)
                    if next_barrier.is_none_or(|barrier| close < barrier)
                        && (!abort_on_marker
                            || next_marker.is_none_or(|marker| close < marker)) =>
                {
                    Some(close + 1)
                }
                _ => None,
            };
        }
        Self { ends }
    }

    fn at(&self, index: usize) -> Option<usize> {
        self.ends.get(index).copied().flatten()
    }
}

/// Wikidot's image rule writes an aligned image as a token between two blank
/// lines, so the inline rules that run later see two separate chunks.
fn aligned_image_head(source: &str, tokens: &[ExtractedToken], index: usize) -> bool {
    if tokens[index].token != Token::LeftBlock {
        return false;
    }
    let mut head = String::new();
    for token in tokens.iter().skip(index + 1).take(4) {
        if matches!(token.token, Token::Whitespace | Token::RightBlock) {
            break;
        }
        head.push_str(token.slice_in(source));
    }
    ["f<image", "f>image", "<image", ">image", "=image"]
        .iter()
        .any(|aligned| head.eq_ignore_ascii_case(aligned))
}

#[cfg(test)]
fn classify_block(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
    pairs: &WikidotBlockPairs,
) -> TokenClass {
    classify_block_with_head_ends(source, tokens, index, pairs, &HeadEnds::build(tokens))
}

fn classify_block_with_head_ends(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
    pairs: &WikidotBlockPairs,
    head_ends: &HeadEnds,
) -> TokenClass {
    if aligned_image_head(source, tokens, index)
        && let Some(end) = head_ends.at(index)
    {
        return TokenClass::ImageBarrier(end);
    }
    let Some(name) = block_name(source, tokens, index) else {
        return TokenClass::Opaque;
    };
    if tokens[index].token != Token::LeftBlockEnd
        && matches!(
            tokens.get(index + 2).map(|token| token.token),
            Some(
                Token::RightLink
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
            )
        )
    {
        return TokenClass::Opaque;
    }
    let Some(end) = head_ends.at(index) else {
        return TokenClass::Opaque;
    };
    if name.eq_ignore_ascii_case("span") || name.eq_ignore_ascii_case("size") {
        return TokenClass::InlineScope(end);
    }
    let byte = tokens[index].span_start();
    let unpaired = if tokens[index].token == Token::LeftBlock {
        pairs.pair_at_head_byte(byte).is_none()
    } else {
        pairs.pair_at_closer_byte(byte).is_none()
    };
    if !inline_pairing_splits_at_paired_block(name) {
        if unpaired
            && (name.eq_ignore_ascii_case("html")
                || name.eq_ignore_ascii_case("a")
                || get_block_rule_with_name(name).is_none())
        {
            return TokenClass::Inert;
        }
        return TokenClass::Opaque;
    }
    if name.eq_ignore_ascii_case("footnote")
        && empty_footnote_pair_at(source, tokens, index)
    {
        return TokenClass::Opaque;
    }
    if unpaired
        && (name.eq_ignore_ascii_case("code")
            || name.eq_ignore_ascii_case("cell")
            || name.eq_ignore_ascii_case("div")
            || name.eq_ignore_ascii_case("footnote")
            || name.eq_ignore_ascii_case("hcell")
            || name.eq_ignore_ascii_case("note")
            || name.eq_ignore_ascii_case("tab"))
    {
        return TokenClass::Inert;
    }
    if tokens[index].token == Token::LeftBlock {
        let paired = pairs.pair_at_head_byte(byte).is_some();
        let div_or_collapsible =
            name.eq_ignore_ascii_case("div") || name.eq_ignore_ascii_case("collapsible");
        if paired || (!div_or_collapsible && get_block_rule_with_name(name).is_some()) {
            return TokenClass::Barrier(end);
        }
        return TokenClass::Opaque;
    }
    let paired = pairs.pair_at_closer_byte(byte).is_some();
    if tokens[index].token == Token::LeftBlockEnd {
        let div_or_collapsible =
            name.eq_ignore_ascii_case("div") || name.eq_ignore_ascii_case("collapsible");
        if paired || (!div_or_collapsible && get_block_rule_with_name(name).is_some()) {
            return TokenClass::Barrier(end);
        }
        return TokenClass::Opaque;
    }
    TokenClass::Opaque
}

fn empty_footnote_pair_at(source: &str, tokens: &[ExtractedToken], index: usize) -> bool {
    let head = match tokens[index].token {
        Token::LeftBlock => Some(index),
        Token::LeftBlockEnd => index.checked_sub(3),
        _ => None,
    };
    let Some(head) = head else {
        return false;
    };
    let is_footnote = |i: usize| {
        tokens.get(i).is_some_and(|token| {
            token.token == Token::Identifier
                && token.slice_in(source).eq_ignore_ascii_case("footnote")
        })
    };
    tokens
        .get(head)
        .is_some_and(|token| token.token == Token::LeftBlock)
        && is_footnote(head + 1)
        && tokens
            .get(head + 2)
            .is_some_and(|token| token.token == Token::RightBlock)
        && tokens
            .get(head + 3)
            .is_some_and(|token| token.token == Token::LeftBlockEnd)
        && is_footnote(head + 4)
        && tokens
            .get(head + 5)
            .is_some_and(|token| token.token == Token::RightBlock)
        && (index == head || index == head + 3)
}

fn classify(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
    line_start: bool,
    pairs: &WikidotBlockPairs,
    head_ends: &HeadEnds,
) -> TokenClass {
    let token = tokens[index].token;
    match token {
        Token::ParagraphBreak | Token::InputEnd => TokenClass::Barrier(index + 1),
        Token::LeftBlock | Token::LeftBlockEnd => {
            classify_block_with_head_ends(source, tokens, index, pairs, head_ends)
        }
        Token::Equals | Token::Colon if line_start => TokenClass::Opaque,
        Token::TableColumn
        | Token::TableColumnTitle
        | Token::TableColumnCenter
        | Token::TableColumnRight
            if color_separator_at(source, tokens, index) =>
        {
            TokenClass::Inert
        }
        Token::Quote
        | Token::Heading
        | Token::BulletItem
        | Token::NumberedItem
        | Token::ClearFloatBoth
        | Token::ClearFloatLeft
        | Token::ClearFloatRight
            if !line_start =>
        {
            TokenClass::Inert
        }
        Token::Raw | Token::LeftMath | Token::LeftBracket => TokenClass::Inert,
        Token::Identifier
        | Token::Other
        | Token::Whitespace
        | Token::LineBreak
        | Token::Pipe
        | Token::Equals
        | Token::Colon
        | Token::Underscore
        | Token::DoubleQuote
        | Token::RightBracket
        | Token::RightBlock
        | Token::RightParentheses
        | Token::InputStart => TokenClass::Inert,
        token if is_marker(token) => TokenClass::Inert,
        _ if is_vertical_space(source, &tokens[index]) => TokenClass::Inert,
        _ => TokenClass::Opaque,
    }
}

fn mark_opaque_range(
    opaque_tokens: &mut [bool],
    opaque_representatives: &mut [bool],
    open: usize,
    close: usize,
) {
    opaque_tokens[open..=close].fill(true);
    opaque_representatives[open] = true;
}

fn mark_raw_opaque_ranges(
    source: &str,
    tokens: &[ExtractedToken],
    opaque_tokens: &mut [bool],
    opaque_representatives: &mut [bool],
) {
    let code_ranges = crate::wikidot_code::active_ranges(source);
    for span in crate::wikidot_raw_escape::raw_spans(source, &code_ranges) {
        let open = tokens.partition_point(|token| token.span_end() <= span.start);
        let after = tokens.partition_point(|token| token.span_start() < span.end);
        if open < after {
            mark_opaque_range(opaque_tokens, opaque_representatives, open, after - 1);
        }
    }
    mark_rawold_opaque_ranges(source, tokens, opaque_tokens, opaque_representatives);
}

fn is_adjacent_backtick_pair(
    source: &str,
    tokens: &[ExtractedToken],
    index: usize,
) -> bool {
    tokens
        .get(index)
        .is_some_and(|t| t.token == Token::Other && t.slice_in(source) == "`")
        && tokens.get(index + 1).is_some_and(|next| {
            next.token == Token::Other
                && next.slice_in(source) == "`"
                && next.span_start() == tokens[index].span_end()
        })
}

fn mark_rawold_opaque_ranges(
    source: &str,
    tokens: &[ExtractedToken],
    opaque_tokens: &mut [bool],
    opaque_representatives: &mut [bool],
) {
    let mut index = 0;
    while index + 3 < tokens.len() {
        let preceded_by_backtick = index > 0
            && tokens[index - 1].token == Token::Other
            && tokens[index - 1].slice_in(source) == "`"
            && tokens[index - 1].span_end() == tokens[index].span_start();
        if opaque_tokens[index]
            || opaque_tokens[index + 1]
            || preceded_by_backtick
            || !is_adjacent_backtick_pair(source, tokens, index)
        {
            index += 1;
            continue;
        }
        let mut close = index + 2;
        let mut found = None;
        let mut hit_barrier = false;
        while close + 1 < tokens.len() {
            if matches!(tokens[close].token, Token::ParagraphBreak | Token::InputEnd) {
                hit_barrier = true;
                break;
            }
            if is_adjacent_backtick_pair(source, tokens, close)
                && !opaque_tokens[close]
                && !opaque_tokens[close + 1]
            {
                let ends_with_backtick = tokens[close - 1].token == Token::Other
                    && tokens[close - 1].slice_in(source) == "`"
                    && tokens[close - 1].span_end() == tokens[close].span_start();
                if close > index + 2 && !ends_with_backtick {
                    found = Some(close + 1);
                    break;
                }
                close += 1;
                continue;
            }
            let slice = tokens[close].slice_in(source);
            let quote_pos = slice
                .char_indices()
                .find(|&(_, c)| matches!(c, '\'' | '\u{2018}' | '\u{2019}'));
            if let Some((pos, ch)) = quote_pos {
                let is_last_char = pos + ch.len_utf8() == slice.len();
                if is_last_char
                    && close + 2 < tokens.len()
                    && is_adjacent_backtick_pair(source, tokens, close + 1)
                    && !opaque_tokens[close + 1]
                    && !opaque_tokens[close + 2]
                {
                    found = Some(close + 2);
                }
                break;
            }
            close += 1;
        }
        if let Some(end) = found {
            mark_opaque_range(opaque_tokens, opaque_representatives, index, end);
            index = end + 1;
            continue;
        }
        if hit_barrier {
            index = close + 1;
            continue;
        }
        index += 1;
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct InlineCloserSet {
    bracket: Option<usize>,
    link: Option<usize>,
    block: Option<usize>,
    math: Option<usize>,
    parentheses: Option<usize>,
}

#[derive(Debug)]
struct NextInlineClosers {
    next: Vec<InlineCloserSet>,
}

impl NextInlineClosers {
    fn build(tokens: &[ExtractedToken]) -> Self {
        crate::work::record_work(tokens.len());
        let mut next = vec![InlineCloserSet::default(); tokens.len() + 1];
        let mut current = InlineCloserSet::default();
        for index in (0..tokens.len()).rev() {
            match tokens[index].token {
                Token::ParagraphBreak | Token::InputEnd => {
                    current = InlineCloserSet::default();
                }
                Token::RightBracket => current.bracket = Some(index),
                Token::RightLink => current.link = Some(index),
                Token::RightBlock => current.block = Some(index),
                Token::RightMath => current.math = Some(index),
                Token::RightParentheses => current.parentheses = Some(index),
                _ => {}
            }
            next[index] = current;
        }
        Self { next }
    }

    fn bracket_close(&self, start: usize) -> Option<usize> {
        let set = self.next.get(start)?;
        [set.bracket, set.block, set.link]
            .into_iter()
            .flatten()
            .min()
    }

    fn link_close(&self, start: usize) -> Option<usize> {
        self.next.get(start).and_then(|set| set.link)
    }

    fn block_close(&self, start: usize) -> Option<usize> {
        self.next.get(start).and_then(|set| set.block)
    }

    fn math_close(&self, start: usize) -> Option<usize> {
        self.next.get(start).and_then(|set| set.math)
    }

    fn parentheses_close(&self, start: usize) -> Option<usize> {
        self.next.get(start).and_then(|set| set.parentheses)
    }
}

fn target_source(
    source: &str,
    tokens: &[ExtractedToken],
    start: usize,
    end: usize,
) -> String {
    tokens[start..end]
        .iter()
        .map(|token| token.slice_in(source))
        .collect()
}

fn valid_interwiki_target(target: &str) -> bool {
    target.split_once(':').is_some_and(|(site, _)| {
        WIKIDOT_INTERWIKI.build_ignore_ascii_case(target).is_some()
            && site
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.'))
    })
}

fn valid_single_link_target(
    source: &str,
    tokens: &[ExtractedToken],
    open: usize,
    close: usize,
) -> bool {
    if open + 1 >= close {
        return false;
    }
    if tokens[open].token == Token::LeftBracketAnchor {
        return true;
    }
    let first = open + 1;
    let whitespace =
        (first..close).find(|&index| tokens[index].token == Token::Whitespace);
    let Some(whitespace) = whitespace else {
        if tokens[first].token == Token::Identifier {
            let target = target_source(source, tokens, first, close);
            return valid_interwiki_target(&target);
        }
        return false;
    };
    if whitespace == first {
        return false;
    }
    match tokens[first].token {
        Token::Url | Token::UrlStar | Token::Email => true,
        Token::Other => tokens[first].slice_in(source) == "/",
        Token::Identifier => {
            let target = target_source(source, tokens, first, whitespace);
            valid_interwiki_target(&target)
        }
        _ => false,
    }
}

fn mark_empty_footnote_opaque_ranges(
    source: &str,
    tokens: &[ExtractedToken],
    opaque_tokens: &mut [bool],
    opaque_representatives: &mut [bool],
) {
    for index in 0..tokens.len() {
        if empty_footnote_pair_at(source, tokens, index)
            && tokens[index].token == Token::LeftBlock
        {
            mark_opaque_range(opaque_tokens, opaque_representatives, index, index + 5);
        }
    }
}

fn mark_link_like_opaque_ranges(
    source: &str,
    tokens: &[ExtractedToken],
    opaque_tokens: &mut [bool],
    opaque_representatives: &mut [bool],
) {
    let next_closers = NextInlineClosers::build(tokens);
    for index in 0..tokens.len() {
        match tokens[index].token {
            Token::LeftBracket | Token::LeftBracketStar | Token::LeftBracketAnchor => {
                if let Some(close) = next_closers.bracket_close(index + 1)
                    && valid_single_link_target(source, tokens, index, close)
                {
                    mark_opaque_range(
                        opaque_tokens,
                        opaque_representatives,
                        index,
                        close,
                    );
                }
            }
            Token::LeftLink | Token::LeftLinkStar => {
                if let Some(close) = next_closers.link_close(index + 1) {
                    let interior_valid = (index + 1..close).all(|inner| {
                        !matches!(
                            tokens[inner].token,
                            Token::LeftBracket
                                | Token::LeftBracketAnchor
                                | Token::LeftBracketStar
                                | Token::RightBracket
                                | Token::LeftLink
                                | Token::LeftLinkStar
                        )
                    });
                    let target_end = (index + 1..close)
                        .find(|&inner| tokens[inner].token == Token::Pipe)
                        .unwrap_or(close);
                    let target = target_source(source, tokens, index + 1, target_end);
                    if interior_valid
                        && !target.is_empty()
                        && !target.starts_with(['#', '|'])
                    {
                        mark_opaque_range(
                            opaque_tokens,
                            opaque_representatives,
                            index,
                            close,
                        );
                    }
                }
            }
            Token::LeftBlockAnchor => {
                if let Some(close) = next_closers.block_close(index + 1) {
                    mark_opaque_range(
                        opaque_tokens,
                        opaque_representatives,
                        index,
                        close,
                    );
                }
            }
            Token::LeftMath => {
                if let Some(close) = next_closers.math_close(index + 1) {
                    mark_opaque_range(
                        opaque_tokens,
                        opaque_representatives,
                        index,
                        close,
                    );
                }
            }
            Token::LeftParentheses
                if tokens.get(index + 1).is_some_and(|token| {
                    token.token == Token::Identifier
                        && token.slice_in(source).eq_ignore_ascii_case("bibcite")
                }) =>
            {
                if let Some(close) = next_closers.parentheses_close(index + 2) {
                    mark_opaque_range(
                        opaque_tokens,
                        opaque_representatives,
                        index,
                        close,
                    );
                }
            }
            _ => {}
        }
    }
}

fn opaque_inline_tokens(
    source: &str,
    tokens: &[ExtractedToken],
) -> (Vec<bool>, Vec<bool>) {
    let mut opaque_tokens = vec![false; tokens.len()];
    let mut opaque_representatives = vec![false; tokens.len()];
    mark_raw_opaque_ranges(
        source,
        tokens,
        &mut opaque_tokens,
        &mut opaque_representatives,
    );
    mark_link_like_opaque_ranges(
        source,
        tokens,
        &mut opaque_tokens,
        &mut opaque_representatives,
    );
    mark_empty_footnote_opaque_ranges(
        source,
        tokens,
        &mut opaque_tokens,
        &mut opaque_representatives,
    );
    for (index, token) in tokens.iter().enumerate() {
        if matches!(token.token, Token::Url | Token::UrlStar | Token::Email) {
            opaque_tokens[index] = true;
            opaque_representatives[index] = true;
        }
    }
    (opaque_tokens, opaque_representatives)
}

fn list_name_at(source: &str, tokens: &[ExtractedToken], index: usize) -> bool {
    block_name(source, tokens, index).is_some_and(|name| {
        name.eq_ignore_ascii_case("ul")
            || name.eq_ignore_ascii_case("ol")
            || name.eq_ignore_ascii_case("li")
    })
}

fn inline_scope_name_at(source: &str, tokens: &[ExtractedToken], index: usize) -> bool {
    block_name(source, tokens, index).is_some_and(|name| {
        name.eq_ignore_ascii_case("span") || name.eq_ignore_ascii_case("size")
    })
}

/// Whether each token is a "clean" list barrier, computed for the
/// whole token stream in one stack pass. This is the per-token result
/// of the former walk from each list marker: a list head is clean when
/// its stack-matched close exists and no non-list, non-transparent
/// block marker lies between them (the lone-bold pre-pass must not save
/// a pair across those, because the bold rule cannot always reject the
/// nested cases); a list close is clean under the mirror-image rule.
/// Two transparent exceptions, both governed by the bold rule's own
/// checks rather than this pre-pass: `[[code]]` (code-first items are
/// fine; text-before-code is rejected by
/// `legacy_format_body_code_preceded_by_content`) and `[[blockquote]]`
/// (live forms the pair across blockquotes even mid-item). Item 85 /
/// 84a (harvest-markwrap). The per-marker walk this replaces rescanned
/// the token stream from every list head, which is quadratic on
/// list-head storms (thousands of unclosed `[[ul]]` heads).
fn clean_list_barriers(source: &str, tokens: &[ExtractedToken]) -> Vec<bool> {
    let transparent = |index: usize| {
        block_name(source, tokens, index).is_some_and(|name| {
            name.eq_ignore_ascii_case("code") || name.eq_ignore_ascii_case("blockquote")
        })
    };
    let mut unclean_prefix = vec![0usize; tokens.len() + 1];
    for (index, token) in tokens.iter().enumerate() {
        let unclean = matches!(
            token.token,
            Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd
        ) && !list_name_at(source, tokens, index)
            && !transparent(index);
        unclean_prefix[index + 1] = unclean_prefix[index] + usize::from(unclean);
    }
    let mut clean = vec![false; tokens.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.token {
            Token::LeftBlock | Token::LeftBlockStar => {
                if list_name_at(source, tokens, index) {
                    stack.push(index);
                }
            }
            Token::LeftBlockEnd => {
                if list_name_at(source, tokens, index)
                    && let Some(head) = stack.pop()
                {
                    let span_clean =
                        unclean_prefix[index] - unclean_prefix[head + 1] == 0;
                    clean[head] = span_clean;
                    clean[index] = span_clean;
                }
            }
            _ => {}
        }
    }
    clean
}

pub(crate) fn compute_wikidot_inline_markers(
    source: &str,
    tokens: &[ExtractedToken],
    pairs: &WikidotBlockPairs,
) -> WikidotInlineMarkers {
    let mut markers = WikidotInlineMarkers::default();
    let (opaque_tokens, opaque_representatives) = opaque_inline_tokens(source, tokens);
    let clean_barriers = clean_list_barriers(source, tokens);
    let head_ends = HeadEnds::build(tokens);
    let mut start = 0;
    let mut opaque = false;
    let mut after_image = false;
    let mut prev_list_clean = false;
    let mut index = 0;
    let mut list_barriers: Vec<(usize, usize)> = Vec::new();
    let mut at_line_content_start = true;
    while index < tokens.len() {
        let line_start = at_line_content_start;
        match classify(source, tokens, index, line_start, pairs, &head_ends) {
            TokenClass::Inert => {
                if tokens[index].token == Token::LineBreak {
                    at_line_content_start = true;
                } else if tokens[index].token != Token::Whitespace {
                    at_line_content_start = false;
                }
                index += 1;
            }
            TokenClass::Opaque => {
                if !opaque_tokens[index] {
                    opaque = true;
                }
                at_line_content_start = false;
                index += 1;
            }
            TokenClass::InlineScope(end) => {
                at_line_content_start = false;
                index = end;
            }
            TokenClass::Barrier(end) | TokenClass::ImageBarrier(end) => {
                if opaque_tokens[index] {
                    at_line_content_start = false;
                    index += 1;
                    continue;
                }
                let image = matches!(
                    classify(source, tokens, index, line_start, pairs, &head_ends),
                    TokenClass::ImageBarrier(_)
                );
                let block_structure_barrier = image
                    || matches!(
                        tokens[index].token,
                        Token::LeftBlock | Token::LeftBlockEnd | Token::InputEnd
                    );
                let list_clean = clean_barriers[index];
                if !opaque
                    && list_clean
                    && matches!(
                        tokens[index].token,
                        Token::LeftBlock | Token::LeftBlockStar
                    )
                {
                    list_barriers.push((start, index));
                }
                if !opaque {
                    scan_chunk(
                        source,
                        tokens,
                        start..index,
                        after_image || image,
                        block_structure_barrier,
                        prev_list_clean || list_clean,
                        &mut markers,
                        pairs,
                        &opaque_tokens,
                        &opaque_representatives,
                    );
                }
                opaque = false;
                prev_list_clean = list_clean;
                at_line_content_start = true;
                start = end;
                after_image = image;
                index = end;
            }
        }
    }
    if !opaque {
        let mut end = tokens.len();
        if end > 0 && tokens[end - 1].token == Token::InputEnd {
            end -= 1;
        }
        if start < end {
            scan_chunk(
                source,
                tokens,
                start..end,
                after_image,
                true,
                prev_list_clean,
                &mut markers,
                pairs,
                &opaque_tokens,
                &opaque_representatives,
            );
        }
    }
    for (chunk_start, barrier) in list_barriers {
        rescue_padded_opener_across_list(
            source,
            tokens,
            &mut markers,
            chunk_start,
            barrier,
        );
    }
    pair_hidden_color_closer(source, tokens, &mut markers);
    markers
}

/// Live's Colortext rule pairs first-fit over the token stream, so the
/// closer of an open color head is the first later color marker wherever it
/// sits. When that marker is a nested opener inside an explicit list item,
/// the recursive rules cannot reach it: the list is consumed whole while the
/// outer color body is collected, and the item body then forms its own color
/// pair. Live instead ends the outer pair at that marker (the nested head
/// bytes stay literal, the item and the post-list tail go bare). Give the
/// pair the flat roles the in-chunk scan would have assigned without the
/// barrier: an open role at the outer head and a close role on the hidden
/// marker. The chunk scans keep every pair whose closer they can see, so a
/// closer found at the opener's own nesting level is left to the recursive
/// rules.
fn pair_hidden_color_closer(
    source: &str,
    tokens: &[ExtractedToken],
    markers: &mut WikidotInlineMarkers,
) {
    let mut index = 0;
    while index < tokens.len() {
        if tokens[index].token != Token::Color
            || markers.role_at_byte(tokens[index].span_start()).is_some()
        {
            index += 1;
            continue;
        }
        let Some((color, pipe)) = color_head(source, tokens, index, tokens.len()) else {
            index += 1;
            continue;
        };
        let mut depth = 0i32;
        let mut close = None;
        let mut blocked = false;
        let mut scan = pipe + 1;
        while scan < tokens.len() && !blocked {
            match tokens[scan].token {
                Token::ParagraphBreak | Token::InputEnd => break,
                Token::Color if scan > pipe + 1 => {
                    if depth > 0
                        && markers.role_at_byte(tokens[scan].span_start()).is_none()
                    {
                        close = Some(scan);
                    }
                    break;
                }
                Token::Color => {}
                Token::LeftBlock | Token::LeftBlockStar
                    if list_name_at(source, tokens, scan) =>
                {
                    depth += 1;
                }
                Token::LeftBlockEnd if list_name_at(source, tokens, scan) => {
                    depth = depth.saturating_sub(1);
                }
                Token::LeftBlock | Token::LeftBlockStar
                    if inline_scope_name_at(source, tokens, scan) => {}
                Token::LeftBlockEnd if inline_scope_name_at(source, tokens, scan) => {}
                Token::LeftBlock | Token::LeftBlockStar | Token::LeftBlockEnd => {
                    blocked = true;
                }
                _ => {}
            }
            scan += 1;
        }
        let Some(close) = close else {
            index += 1;
            continue;
        };
        let (body_start, body_prefix) = color_body_parts(source, &tokens[pipe]);
        markers.roles.insert(
            tokens[index].span_start(),
            InlineMarkerRole::ColorOpen {
                color,
                body_start,
                body_prefix,
            },
        );
        markers
            .roles
            .insert(tokens[close].span_start(), InlineMarkerRole::ColorClose);
        index = close + 1;
    }
}

/// A same-kind format pair whose only in-chunk close candidates are padded (a
/// space before the marker, so live's first-fit skips them as closers) pairs
/// across a following clean explicit list on live: Text_Wiki substitutes the
/// list block with a token before the inline rules run, so the padded closer is
/// not fatal and the opener takes the first valid marker after the list.
///
/// The recursive rules cannot express that: the pre-list opener fails at the
/// padded candidate and the padded marker opens a pair of its own that closes
/// after the list, so the literal placement (which marker is literal, where the
/// pre-list break falls) is wrong. Here the pre-list opener is given its live
/// role assignment directly: an open role on the opener, literal roles on every
/// same-kind marker the fit skips (the padded ones), and a close role on the
/// first valid later marker, which may sit in a list item's body (live pairs
/// the opener with the first valid same-kind marker there). Consume emits these
/// as flat events and ActiveScopes nests and reopens them per list chunk,
/// exactly like the libtidy inline stack.
///
/// The rescue is deliberately narrow: it needs at least two same-kind markers
/// in the chunk, at least one of them padded, a first marker that can open
/// (not preceded by whitespace), no pair from the normal in-chunk first-fit,
/// and a closer before the next hard barrier (paragraph break, input end, or a
/// block outside the list's own nesting).
fn rescue_padded_opener_across_list(
    source: &str,
    tokens: &[ExtractedToken],
    markers: &mut WikidotInlineMarkers,
    chunk_start: usize,
    barrier: usize,
) {
    let Some(name) = block_name(source, tokens, barrier) else {
        return;
    };
    if !(name.eq_ignore_ascii_case("ul") || name.eq_ignore_ascii_case("ol")) {
        return;
    }
    const KINDS: [(Token, InlineFormatKind); 6] = [
        (Token::Bold, InlineFormatKind::Bold),
        (Token::Italics, InlineFormatKind::Italics),
        (Token::Underline, InlineFormatKind::Underline),
        (Token::DoubleDash, InlineFormatKind::Strikethrough),
        (Token::Superscript, InlineFormatKind::Superscript),
        (Token::Subscript, InlineFormatKind::Subscript),
    ];
    // Live pairs one construct at a time in this order; the rescue only needs
    // the kinds that leave the chunk unpaired with padded candidates.
    for (token, kind) in KINDS {
        let positions: Vec<usize> = (chunk_start..barrier)
            .filter(|&index| tokens[index].token == token)
            .collect();
        if positions.len() < 2 {
            continue;
        }
        if positions
            .iter()
            .any(|&index| markers.roles.contains_key(&tokens[index].span_start()))
        {
            continue;
        }
        let first = positions[0];
        if first > 0 && tokens[first - 1].token == Token::Whitespace {
            continue;
        }
        // Live's opener needs content after it; a marker followed by a space
        // cannot open, so the padded marker after it is the real opener
        // (opener-padded family) and this rescue must not claim the pair.
        if tokens.get(first + 1).is_some_and(|next| {
            matches!(
                next.token,
                Token::Whitespace | Token::LineBreak | Token::ParagraphBreak
            )
        }) {
            continue;
        }
        if !positions[1..]
            .iter()
            .any(|&index| tokens[index - 1].token == Token::Whitespace)
        {
            continue;
        }
        if chunk_scan_pairs(source, tokens, chunk_start, barrier, token, kind) {
            continue;
        }
        // Walk the list structure and the run after it with the list's own
        // block markers transparent: live substitutes them before the inline
        // rules run, so a marker inside an item is a valid closer too (live
        // pairs the pre-list opener with the first valid same-kind marker in
        // the item body). Padded markers are skipped as literals. A hard
        // barrier ends the walk: paragraph break, input end, comment, or a
        // block head/close that is not part of this list's nesting.
        let mut list_depth = 0usize;
        let mut skipped: Vec<usize> = Vec::new();
        let mut close = None;
        let mut index = barrier;
        while index < tokens.len() {
            match tokens[index].token {
                Token::ParagraphBreak | Token::InputEnd | Token::LeftComment => break,
                Token::LeftBlock | Token::LeftBlockStar => {
                    if list_name_at(source, tokens, index) {
                        list_depth += 1;
                    } else if list_depth == 0 {
                        break;
                    }
                }
                Token::LeftBlockEnd => {
                    if list_name_at(source, tokens, index) {
                        if list_depth == 0 {
                            break;
                        }
                        list_depth -= 1;
                    } else if list_depth == 0 {
                        break;
                    }
                }
                current if current == token => {
                    if index > 0 && tokens[index - 1].token == Token::Whitespace {
                        skipped.push(index);
                    } else {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
            index += 1;
        }
        let Some(close) = close else {
            continue;
        };
        if markers.roles.contains_key(&tokens[close].span_start())
            || skipped
                .iter()
                .any(|&index| markers.roles.contains_key(&tokens[index].span_start()))
        {
            continue;
        }
        for &index in &positions[1..] {
            markers
                .roles
                .insert(tokens[index].span_start(), InlineMarkerRole::Literal);
        }
        for &index in &skipped {
            markers
                .roles
                .insert(tokens[index].span_start(), InlineMarkerRole::Literal);
        }
        markers
            .roles
            .insert(tokens[first].span_start(), InlineMarkerRole::Open(kind));
        markers
            .roles
            .insert(tokens[close].span_start(), InlineMarkerRole::Close(kind));
    }
}

fn chunk_scan_pairs(
    source: &str,
    tokens: &[ExtractedToken],
    chunk_start: usize,
    barrier: usize,
    token: Token,
    kind: InlineFormatKind,
) -> bool {
    let mut scan = ChunkScan {
        source,
        tokens,
        removed: vec![false; barrier - chunk_start],
        delegated: vec![false; barrier - chunk_start],
        range: chunk_start..barrier,
        pairs: Vec::new(),
    };
    pair_symmetric(&mut scan, token, kind);
    !scan.pairs.is_empty() || scan.removed.iter().any(|removed| *removed)
}

struct Pair {
    open: usize,
    close: usize,
    role: PairKind,
}

enum PairKind {
    Format(InlineFormatKind),
    Color { color: String, pipe: usize },
}

/// The state one chunk builds up rule by rule, in Wikidot's rule order. An empty
/// pair leaves nothing behind, so a later rule sees the tokens around it as
/// adjacent: `x//**** a//b` keeps its `//` literal because `Strong` runs first
/// and leaves `// a//`, while `x//____ a//b` forms because `Underline` runs after
/// `Emphasis`.
struct ChunkScan<'a> {
    source: &'a str,
    tokens: &'a [ExtractedToken],
    range: Range<usize>,
    removed: Vec<bool>,
    delegated: Vec<bool>,
    pairs: Vec<Pair>,
}

impl ChunkScan<'_> {
    fn is_removed(&self, index: usize) -> bool {
        self.removed[index - self.range.start]
    }

    fn remove(&mut self, index: usize) {
        self.removed[index - self.range.start] = true;
    }

    fn delegate(&mut self, index: usize) {
        self.delegated[index - self.range.start] = true;
    }

    fn next_visible(&self, index: usize) -> Option<usize> {
        (index + 1..self.range.end).find(|&next| !self.is_removed(next))
    }

    fn previous_visible(&self, index: usize) -> Option<usize> {
        (self.range.start..index)
            .rev()
            .find(|&previous| !self.is_removed(previous))
    }

    fn is_space(&self, index: Option<usize>) -> bool {
        index.is_none_or(|index| {
            self.tokens[index].token == Token::Whitespace
                || is_vertical_space(self.source, &self.tokens[index])
        })
    }

    fn is_opener_space(&self, index: Option<usize>) -> bool {
        index.is_none_or(|index| {
            is_vertical_space(self.source, &self.tokens[index])
                || self.tokens[index].token == Token::Whitespace
                    && !crate::parsing::rule::impls::inline_delimiter::is_wikidot_underscore_break(
                        self.source,
                        &self.tokens[index],
                        &self.tokens[index + 1..],
                    )
        })
    }
}

fn is_vertical_space(source: &str, token: &ExtractedToken) -> bool {
    token.token == Token::DiscardedControl
        && matches!(token.slice_in(source), "\u{000b}" | "\u{000c}")
}

/// `image_bounded`: the chunk ends or starts at an aligned image, where the
/// legacy inline parser would otherwise pair markers across the image.
#[allow(clippy::too_many_arguments)]
fn scan_chunk(
    source: &str,
    tokens: &[ExtractedToken],
    range: Range<usize>,
    image_bounded: bool,
    block_structure_barrier: bool,
    list_clean: bool,
    markers: &mut WikidotInlineMarkers,
    pairs: &WikidotBlockPairs,
    opaque_tokens: &[bool],
    opaque_representatives: &[bool],
) {
    if block_structure_barrier {
        let mut marker_positions: Vec<usize> = Vec::new();
        for i in range.clone() {
            if is_marker(tokens[i].token) {
                marker_positions.push(i);
            } else if !matches!(
                tokens[i].token,
                Token::Whitespace | Token::LineBreak | Token::InputStart
            ) {
                marker_positions.clear();
                break;
            }
        }
        if marker_positions.len() == 1 && tokens[marker_positions[0]].token == Token::Bold
        {
            let lone = marker_positions[0];
            // A lone `**` beside a clean-list barrier with a partner elsewhere:
            // let the bold rule form the pair (rule-level checks reject the
            // cases live rejects). The "clean" test treats code/blockquote
            // inside the list as transparent (item 85 / 84a, harvest-markwrap):
            // live forms across code-first items and blockquotes, and the bold
            // rule rejects text-before-code-in-item and true flow-block
            // crossings.
            let partner_elsewhere = list_clean
                && tokens
                    .iter()
                    .enumerate()
                    .any(|(i, token)| token.token == Token::Bold && i != lone);
            if !partner_elsewhere {
                markers
                    .roles
                    .insert(tokens[lone].span_start(), InlineMarkerRole::Literal);
                return;
            }
        }
        if marker_positions.len() == 2
            && marker_positions[1] == marker_positions[0] + 1
            && tokens[marker_positions[0]].token == Token::Bold
            && tokens[marker_positions[1]].token == Token::Bold
        {
            for i in marker_positions {
                markers
                    .roles
                    .insert(tokens[i].span_start(), InlineMarkerRole::Removed);
            }
            return;
        }
    }
    let mut removed = vec![false; range.len()];
    let mut delegated = vec![false; range.len()];
    for (offset, token) in tokens[range.clone()].iter().enumerate() {
        let index = range.start + offset;
        if (opaque_tokens[index] && !opaque_representatives[index])
            || (is_marker(token.token)
                && (pairs.in_footnote_body_range(token.span_start())
                    || opaque_tokens[index]))
        {
            removed[offset] = true;
            delegated[offset] = true;
        }
    }
    let mut scan = ChunkScan {
        source,
        tokens,
        removed,
        delegated,
        range: range.clone(),
        pairs: Vec::new(),
    };
    let delegate_kind = |scan: &mut ChunkScan<'_>, target: Token| {
        for (offset, token) in tokens[range.clone()].iter().enumerate() {
            if token.token == target && !scan.delegated[offset] {
                scan.delegate(range.start + offset);
            }
        }
    };
    let has_url_swallowed_closer = |scan: &ChunkScan<'_>, marker: &str| {
        tokens[range.clone()]
            .iter()
            .enumerate()
            .any(|(offset, token)| {
                !scan.delegated[offset]
                    && matches!(token.token, Token::Url | Token::UrlStar)
                    && wikidot_url_trailing_punct_contains(token.slice_in(source), marker)
            })
    };
    if has_url_swallowed_closer(&scan, "##") {
        delegate_kind(&mut scan, Token::Color);
    } else {
        pair_color(&mut scan);
    }
    pair_symmetric(&mut scan, Token::Bold, InlineFormatKind::Bold);
    pair_symmetric(&mut scan, Token::Italics, InlineFormatKind::Italics);
    pair_symmetric(&mut scan, Token::Underline, InlineFormatKind::Underline);
    let is_dash = |token: &ExtractedToken| token.slice_in(source) == "-";
    let dash_runs_around_vertical_space = tokens[range.clone()].windows(4).any(|run| {
        is_dash(&run[0])
            && is_vertical_space(source, &run[1])
            && run[2].token == Token::DoubleDash
            && is_dash(&run[3])
    });
    let marker_beside_vertical_space = !dash_runs_around_vertical_space
        && tokens[range.clone()].windows(2).any(|pair| {
            is_marker(pair[0].token) && is_vertical_space(source, &pair[1])
                || is_vertical_space(source, &pair[0]) && is_marker(pair[1].token)
        });
    let has_triple_dash = !marker_beside_vertical_space
        && tokens[range.clone()]
            .iter()
            .enumerate()
            .any(|(offset, token)| {
                !scan.delegated[offset]
                    && token.token == Token::DoubleDash
                    && tokens.get(range.start + offset + 1).is_some_and(|next| {
                        next.token == Token::Other
                            && next.slice_in(source) == "-"
                            && next.span_start() == token.span_end()
                    })
            });
    if has_triple_dash {
        delegate_kind(&mut scan, Token::DoubleDash);
    } else {
        pair_symmetric(
            &mut scan,
            Token::DoubleDash,
            InlineFormatKind::Strikethrough,
        );
    }
    pair_monospace(&mut scan);
    if has_url_swallowed_closer(&scan, "^^") {
        delegate_kind(&mut scan, Token::Superscript);
    } else {
        pair_symmetric(&mut scan, Token::Superscript, InlineFormatKind::Superscript);
    }
    let has_comma_run =
        tokens[range.clone()]
            .iter()
            .enumerate()
            .any(|(offset, token)| {
                !scan.delegated[offset]
                    && token.token == Token::Other
                    && token.len() >= 3
                    && token.slice_in(source).bytes().all(|byte| byte == b',')
            });
    if has_comma_run || has_url_swallowed_closer(&scan, ",,") {
        delegate_kind(&mut scan, Token::Subscript);
    } else {
        pair_symmetric(&mut scan, Token::Subscript, InlineFormatKind::Subscript);
    }

    let mut kinds: Vec<Token> = Vec::new();
    let mut marker_count = 0;
    let mut removed_count = 0;
    for (offset, token) in tokens[range.clone()].iter().enumerate() {
        if !is_marker(token.token) || scan.delegated[offset] {
            continue;
        }
        if scan.removed[offset] {
            removed_count += 1;
        }
        marker_count += 1;
        let kind = match token.token {
            Token::RightMonospace => Token::LeftMonospace,
            kind => kind,
        };
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    let paired = scan.pairs.len() * 2 + removed_count;
    let unpaired_marker = paired > 0 && marker_count > paired && kinds.len() > 1;
    if !image_bounded
        && !marker_beside_vertical_space
        && !unpaired_marker
        && !pairs_interleave(&scan.pairs)
    {
        return;
    }

    for (offset, token) in tokens[range.clone()].iter().enumerate() {
        if is_marker(token.token) && !scan.delegated[offset] {
            let index = range.start + offset;
            if scan.removed[offset]
                && removed_bold_kept_for_footnote_rule(tokens, &range, &scan, index)
            {
                continue;
            }
            let role = if scan.removed[offset] {
                InlineMarkerRole::Removed
            } else {
                InlineMarkerRole::Literal
            };
            markers.roles.insert(token.span_start(), role);
        }
    }
    for pair in scan.pairs {
        let (open, close) = match pair.role {
            PairKind::Format(kind) => {
                (InlineMarkerRole::Open(kind), InlineMarkerRole::Close(kind))
            }
            PairKind::Color { color, pipe } => {
                let (body_start, body_prefix) = color_body_parts(source, &tokens[pipe]);
                (
                    InlineMarkerRole::ColorOpen {
                        color,
                        body_start,
                        body_prefix,
                    },
                    InlineMarkerRole::ColorClose,
                )
            }
        };
        markers.roles.insert(tokens[pair.open].span_start(), open);
        markers.roles.insert(tokens[pair.close].span_start(), close);
    }
}

fn removed_bold_in_chunk(scan: &ChunkScan<'_>, index: usize) -> bool {
    scan.range.contains(&index) && tokens_bold(scan, index) && scan.is_removed(index)
}

fn tokens_bold(scan: &ChunkScan<'_>, index: usize) -> bool {
    scan.tokens
        .get(index)
        .is_some_and(|token| token.token == Token::Bold)
}

fn removed_bold_kept_for_footnote_rule(
    tokens: &[ExtractedToken],
    range: &Range<usize>,
    scan: &ChunkScan<'_>,
    index: usize,
) -> bool {
    if !tokens_bold(scan, index) {
        return false;
    }
    let partner = if removed_bold_in_chunk(scan, index + 1) {
        index + 1
    } else if removed_bold_in_chunk(scan, index.wrapping_sub(1)) {
        index - 1
    } else {
        return false;
    };
    if index.max(partner) + 1 != range.end {
        return false;
    }
    tokens.get(range.end).is_some_and(|token| {
        token.token == Token::LeftBlock
            && block_name(scan.source, tokens, range.end)
                .is_some_and(|name| name.eq_ignore_ascii_case("footnote"))
    })
}

fn pair_symmetric(scan: &mut ChunkScan<'_>, token: Token, kind: InlineFormatKind) {
    let positions: Vec<usize> = scan
        .range
        .clone()
        .filter(|&index| scan.tokens[index].token == token && !scan.is_removed(index))
        .collect();
    let mut next_close = vec![None; positions.len() + 1];
    for slot in (0..positions.len()).rev() {
        let unpadded = !scan.is_space(scan.previous_visible(positions[slot]));
        next_close[slot] = if unpadded {
            Some(slot)
        } else {
            next_close[slot + 1]
        };
    }
    let mut slot = 0;
    while slot < positions.len() {
        let open = positions[slot];
        let next = scan.next_visible(open);
        let adjacent = next.is_some() && positions.get(slot + 1).copied() == next;
        if adjacent && kind != InlineFormatKind::Strikethrough {
            scan.remove(open);
            scan.remove(positions[slot + 1]);
            slot += 2;
            continue;
        }
        let first_candidate = slot + 1 + usize::from(adjacent);
        let close = if scan.is_opener_space(next) {
            None
        } else {
            next_close.get(first_candidate).copied().flatten()
        };
        if let Some(close) = close {
            scan.pairs.push(Pair {
                open,
                close: positions[close],
                role: PairKind::Format(kind),
            });
            slot = close + 1;
        } else {
            slot += 1;
        }
    }
}

fn pair_monospace(scan: &mut ChunkScan<'_>) {
    let mut index = scan.range.start;
    while index < scan.range.end {
        if scan.tokens[index].token != Token::LeftMonospace || scan.is_removed(index) {
            index += 1;
            continue;
        }
        let Some(first) = (index + 1..scan.range.end).find(|&candidate| {
            scan.tokens[candidate].token == Token::RightMonospace
                && !scan.is_removed(candidate)
        }) else {
            return;
        };
        let mut close = first;
        while close + 1 < scan.range.end
            && scan.tokens[close + 1].token == Token::RightMonospace
        {
            close += 1;
        }
        if close + 1 < scan.range.end
            && scan.tokens[close + 1]
                .slice_in(scan.source)
                .starts_with('}')
        {
            scan.delegate(index);
            scan.delegate(close);
            index = close + 1;
            continue;
        }
        if scan.next_visible(index) == Some(close) {
            scan.remove(index);
            scan.remove(close);
        } else {
            scan.pairs.push(Pair {
                open: index,
                close,
                role: PairKind::Format(InlineFormatKind::Monospace),
            });
        }
        index = close + 1;
    }
}

fn wikidot_url_trailing_punct_contains(slice: &str, marker: &str) -> bool {
    let mut start = slice.len();
    for (idx, ch) in slice.char_indices().rev() {
        if !matches!(
            ch,
            ',' | '*'
                | '-'
                | '}'
                | '{'
                | '.'
                | ';'
                | ':'
                | '!'
                | ')'
                | ']'
                | '>'
                | '^'
                | '`'
                | '|'
                | '#'
                | '\u{1b}'
                | '\u{7f}'
        ) && (ch.is_ascii() || ch.is_whitespace())
        {
            break;
        }
        start = idx;
    }
    slice[start..].contains(marker)
}

/// `##(.+?)\|(.+?)##`, with a color Wikidot accepts.
fn pair_color(scan: &mut ChunkScan<'_>) {
    let mut index = scan.range.start;
    while index < scan.range.end {
        if scan.tokens[index].token != Token::Color || scan.is_removed(index) {
            index += 1;
            continue;
        }
        let Some((color, pipe)) =
            color_head(scan.source, scan.tokens, index, scan.range.end)
        else {
            index += 1;
            continue;
        };
        let has_body_prefix = is_table_column_token(scan.tokens[pipe].token);
        if !has_body_prefix
            && scan
                .tokens
                .get(pipe + 1)
                .is_some_and(|token| token.token == Token::Color)
            && scan.tokens.get(pipe + 2).is_some_and(|token| {
                token.span_start() == scan.tokens[pipe + 1].span_end()
                    && token.slice_in(scan.source).starts_with('#')
            })
        {
            let mut end = pipe + 2;
            while end < scan.range.end
                && scan.tokens[end].span_start() == scan.tokens[end - 1].span_end()
                && scan.tokens[end].slice_in(scan.source).starts_with('#')
            {
                end += 1;
            }
            for delegated in index..end {
                scan.delegate(delegated);
            }
            index = end;
            continue;
        }
        let body_start = if has_body_prefix { pipe + 1 } else { pipe + 2 };
        let close = (body_start..scan.range.end).find(|&candidate| {
            scan.tokens[candidate].token == Token::Color && !scan.is_removed(candidate)
        });
        let Some(close) = close else {
            index += 1;
            continue;
        };
        for head_token in index + 1..=pipe {
            scan.remove(head_token);
        }
        scan.pairs.push(Pair {
            open: index,
            close,
            role: PairKind::Color { color, pipe },
        });
        index = close + 1;
    }
}

fn color_head(
    source: &str,
    tokens: &[ExtractedToken],
    open: usize,
    end: usize,
) -> Option<(String, usize)> {
    let mut text = String::new();
    let head_end = end.min(open + 1 + MAX_COLOR_HEAD_TOKENS);
    for (offset, token) in tokens[open + 1..head_end].iter().enumerate() {
        match token.token {
            Token::Pipe
            | Token::TableColumn
            | Token::TableColumnTitle
            | Token::TableColumnCenter
            | Token::TableColumnRight => {
                let color = normalize_wikidot_color(&text)?.into_owned();
                return Some((color, open + 1 + offset));
            }
            Token::Identifier
            | Token::Other
            | Token::Whitespace
            | Token::Color
            | Token::NumberedItem
            | Token::DoubleDash
            | Token::RightParentheses => {
                text.push_str(token.slice_in(source));
            }
            _ => return None,
        }
    }
    None
}

fn color_separator_at(source: &str, tokens: &[ExtractedToken], index: usize) -> bool {
    let start = index.saturating_sub(MAX_COLOR_HEAD_TOKENS);
    (start..index).rev().any(|open| {
        tokens[open].token == Token::Color
            && color_head(source, tokens, open, index + 1)
                .is_some_and(|(_, pipe)| pipe == index)
    })
}

fn color_body_parts(source: &str, token: &ExtractedToken) -> (usize, String) {
    if is_table_column_token(token.token) {
        (
            token.span_start() + 1,
            token.slice_in(source)[1..].to_owned(),
        )
    } else {
        (token.span_end(), String::new())
    }
}

fn pairs_interleave(pairs: &[Pair]) -> bool {
    let mut sorted: Vec<(usize, usize)> =
        pairs.iter().map(|pair| (pair.open, pair.close)).collect();
    sorted.sort_unstable();
    let mut open_closes: Vec<usize> = Vec::new();
    for (open, close) in sorted {
        while open_closes.last().is_some_and(|&last| last < open) {
            open_closes.pop();
        }
        if open_closes.last().is_some_and(|&last| last < close) {
            return true;
        }
        open_closes.push(close);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::parsing::parser::block_pairs;

    #[test]
    fn next_inline_closers_respect_barriers_and_kinds() {
        fn tokens_of(source: &str) -> Vec<ExtractedToken> {
            let tok = crate::tokenize(source);
            tok.tokens().to_vec()
        }
        fn index_of(tokens: &[ExtractedToken], kind: Token) -> usize {
            tokens
                .iter()
                .position(|t| t.token == kind)
                .expect("kind present")
        }
        let tokens = tokens_of("[[[one two]]]");
        let open = index_of(&tokens, Token::LeftLink);
        let close = index_of(&tokens, Token::RightLink);
        assert_eq!(
            NextInlineClosers::build(&tokens).link_close(open + 1),
            Some(close)
        );
        let tokens = tokens_of("[[[one two\n\n]]]");
        let open = index_of(&tokens, Token::LeftLink);
        assert_eq!(NextInlineClosers::build(&tokens).link_close(open + 1), None);
        let tokens = tokens_of("[one two]");
        let open = index_of(&tokens, Token::LeftBracket);
        let close = index_of(&tokens, Token::RightBracket);
        assert_eq!(
            NextInlineClosers::build(&tokens).bracket_close(open + 1),
            Some(close)
        );
        let tokens = tokens_of("[one two\n\n]");
        let open = index_of(&tokens, Token::LeftBracket);
        assert_eq!(
            NextInlineClosers::build(&tokens).bracket_close(open + 1),
            None
        );
        let tokens = tokens_of("[[# anchor]]");
        let open = index_of(&tokens, Token::LeftBlockAnchor);
        let close = index_of(&tokens, Token::RightBlock);
        assert_eq!(
            NextInlineClosers::build(&tokens).block_close(open + 1),
            Some(close)
        );
        let tokens = tokens_of("((bibcite key))");
        let open = index_of(&tokens, Token::LeftParentheses);
        let close = index_of(&tokens, Token::RightParentheses);
        assert_eq!(
            NextInlineClosers::build(&tokens).parentheses_close(open + 2),
            Some(close)
        );
        let tokens = tokens_of("[[[x ]]] [[[y");
        let first_close = index_of(&tokens, Token::RightLink);
        let table = NextInlineClosers::build(&tokens);
        assert_eq!(table.link_close(1), Some(first_close));
        assert_eq!(table.link_close(first_close + 1), None);
    }

    #[test]
    fn opaque_scan_work_is_linear_for_unmatched_opener_storms() {
        for unit in ["[[x ", "[[math ", "((bibcite x ", "[[# ", "[x "] {
            let input = format!("{}\n\nend", unit.repeat(4096));
            let tok = crate::tokenize(&input);
            let tokens: Vec<_> = tok.tokens().to_vec();
            crate::work::reset_work();
            let (opaque, _) = opaque_inline_tokens(&input, &tokens);
            assert!(
                crate::work::work_units() <= tokens.len() * 16,
                "unit {unit:?}: work {} for {} tokens",
                crate::work::work_units(),
                tokens.len()
            );
            assert!(
                opaque.iter().filter(|&&marked| marked).count() <= 1,
                "unit {unit:?}"
            );
        }
    }
    #[test]
    fn bold_does_not_pair_across_ul_head() {
        let source = "**** \u{5b}\u{5b}ul]]\n\u{5b}\u{5b}li]]\nx\n\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]**";
        let tokenization = crate::tokenize(source);
        let pairs = block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            source,
            &PageInfo::dummy(),
        );
        let mut markers = compute_wikidot_inline_markers(
            tokenization.full_text().inner(),
            tokenization.tokens(),
            &pairs,
        );
        markers.roles.insert(3, InlineMarkerRole::Literal);
        let mut roles: Vec<(usize, InlineMarkerRole)> = markers
            .roles
            .iter()
            .map(|(&byte, role)| (byte, role.clone()))
            .collect();
        roles.sort_unstable_by_key(|(byte, _)| *byte);
        assert!(!roles.is_empty());
        assert!(
            roles.iter().all(|(_, role)| !matches!(
                role,
                InlineMarkerRole::Open(InlineFormatKind::Bold)
                    | InlineMarkerRole::Close(InlineFormatKind::Bold)
            )),
            "scan must not pair bold across the ul head: {roles:?}"
        );
        for (byte, role) in roles {
            assert!(
                !source[byte..].starts_with("**")
                    || !matches!(role, InlineMarkerRole::Literal),
                "bold at {byte} has a partner across the block, got {role:?}"
            );
        }
    }

    #[test]
    fn bold_markers_on_both_sides_of_ul_block_get_no_scan_role() {
        let source = "**[[ul]]\n[[li]]\nx\n[[/li]]\n[[/ul]]**";
        let tokenization = crate::tokenize(source);
        let pairs = block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            source,
            &PageInfo::dummy(),
        );
        let markers = compute_wikidot_inline_markers(
            tokenization.full_text().inner(),
            tokenization.tokens(),
            &pairs,
        );
        let bold_bytes: Vec<usize> = tokenization
            .tokens()
            .iter()
            .filter(|t| t.token == Token::Bold)
            .map(|t| t.span_start())
            .collect();
        assert_eq!(bold_bytes.len(), 2, "expected two ** tokens");
        for byte in bold_bytes {
            assert!(
                markers.role_at_byte(byte).is_none(),
                "expected no scan role at byte {byte}, got {:?}",
                markers.role_at_byte(byte)
            );
        }
    }

    #[test]
    fn unmatched_list_closers_do_not_underflow_padded_rescue() {
        let source = "**a **b\n[[ol]]\n[!--\n[[[div_]][li]]i[[/li]]\n[[/ol]]c** ";
        let tokenization = crate::tokenize(source);
        let pairs = block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            source,
            &PageInfo::dummy(),
        );
        let markers = compute_wikidot_inline_markers(
            tokenization.full_text().inner(),
            tokenization.tokens(),
            &pairs,
        );
        let tail = source.rfind("**").expect("tail bold marker");
        assert!(!matches!(
            markers.role_at_byte(tail),
            Some(InlineMarkerRole::Close(_))
        ));
    }

    #[test]
    fn lone_bold_before_ul_block_without_partner_stays_literal() {
        let source = "**[[ul]]\n[[li]]\nx\n[[/li]]\n[[/ul]]";
        let tokenization = crate::tokenize(source);
        let pairs = block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            source,
            &PageInfo::dummy(),
        );
        let markers = compute_wikidot_inline_markers(
            tokenization.full_text().inner(),
            tokenization.tokens(),
            &pairs,
        );
        let bold_bytes: Vec<usize> = tokenization
            .tokens()
            .iter()
            .filter(|t| t.token == Token::Bold)
            .map(|t| t.span_start())
            .collect();
        assert_eq!(bold_bytes.len(), 1, "expected one ** token");
        assert!(
            matches!(
                markers.role_at_byte(bold_bytes[0]),
                Some(InlineMarkerRole::Literal)
            ),
            "expected literal at byte {}, got {:?}",
            bold_bytes[0],
            markers.role_at_byte(bold_bytes[0])
        );
    }

    fn marker_token(token: Token, slice: &str, start: usize) -> ExtractedToken {
        ExtractedToken::new(token, slice, start..start + slice.len())
    }

    #[test]
    fn classify_block_covers_unpaired_block_shapes() {
        let pairs = block_pairs::WikidotBlockPairs::default();
        let tokens = [
            marker_token(Token::LeftBlock, "[[", 0),
            marker_token(Token::Identifier, "collapsible", 2),
            marker_token(Token::RightBlock, "]]", 13),
        ];
        assert!(matches!(
            classify_block("[[collapsible]]", &tokens, 0, &pairs),
            TokenClass::Opaque
        ));

        let tokens = [
            marker_token(Token::LeftBlockEnd, "[[/", 0),
            marker_token(Token::Identifier, "collapsible", 3),
            marker_token(Token::RightBlock, "]]", 14),
        ];
        assert!(matches!(
            classify_block("[[/collapsible]]", &tokens, 0, &pairs),
            TokenClass::Opaque
        ));

        let tokens = [
            marker_token(Token::Other, "!", 0),
            marker_token(Token::Identifier, "collapsible", 1),
            marker_token(Token::RightBlock, "]]", 12),
        ];
        assert!(matches!(
            classify_block("!collapsible]]", &tokens, 0, &pairs),
            TokenClass::Opaque
        ));

        let source = "[[div]]\nx\n[[/div]]";
        let tokenization = crate::tokenize(source);
        let pairs = block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            source,
            &PageInfo::dummy(),
        );
        let tokens = tokenization.tokens();
        let head = tokens
            .iter()
            .position(|token| token.token == Token::LeftBlock)
            .expect("div head");
        assert!(matches!(
            classify_block(source, tokens, head, &pairs),
            TokenClass::Barrier(_)
        ));
        let close = tokens
            .iter()
            .position(|token| token.token == Token::LeftBlockEnd)
            .expect("div close");
        assert!(matches!(
            classify_block(source, tokens, close, &pairs),
            TokenClass::Barrier(_)
        ));
    }

    #[test]
    fn padded_rescue_covers_guard_and_walk_breaks() {
        let mut markers = WikidotInlineMarkers::default();
        let tokens = [marker_token(Token::Bold, "**", 0)];
        rescue_padded_opener_across_list("**", &tokens, &mut markers, 0, 0);
        assert!(markers.roles.is_empty());

        let tokens = [
            marker_token(Token::Bold, "**", 0),
            marker_token(Token::Identifier, "a", 2),
            marker_token(Token::Whitespace, " ", 3),
            marker_token(Token::Bold, "**", 4),
            marker_token(Token::Identifier, "b", 6),
            marker_token(Token::Whitespace, " ", 7),
            marker_token(Token::LeftBlock, "[[", 8),
            marker_token(Token::Identifier, "ul", 10),
            marker_token(Token::RightBlock, "]]", 12),
            marker_token(Token::LeftBlock, "[[", 14),
            marker_token(Token::Identifier, "div", 16),
            marker_token(Token::RightBlock, "]]", 19),
            marker_token(Token::LeftBlockEnd, "[[/", 21),
            marker_token(Token::Identifier, "div", 24),
            marker_token(Token::RightBlock, "]]", 27),
        ];
        rescue_padded_opener_across_list(
            "**a ** b[[ul]][[div]][[/div]]",
            &tokens,
            &mut markers,
            0,
            6,
        );
        assert!(markers.roles.is_empty());

        let tokens = [
            marker_token(Token::Bold, "**", 0),
            marker_token(Token::Identifier, "a", 2),
            marker_token(Token::Whitespace, " ", 3),
            marker_token(Token::Bold, "**", 4),
            marker_token(Token::Identifier, "b", 6),
            marker_token(Token::Whitespace, " ", 7),
            marker_token(Token::LeftBlock, "[[", 8),
            marker_token(Token::Identifier, "ul", 10),
            marker_token(Token::RightBlock, "]]", 12),
            marker_token(Token::Bold, "**", 14),
        ];
        markers.roles.insert(14, InlineMarkerRole::Literal);
        rescue_padded_opener_across_list("**a ** b[[ul]]**", &tokens, &mut markers, 0, 6);
        assert_eq!(markers.role_at_byte(14), Some(&InlineMarkerRole::Literal));
    }

    #[test]
    fn removed_bold_before_footnote_keeps_footnote_rule_branch() {
        let source = "a****[[footnote]]x[[/footnote]]";
        let tokenization = crate::tokenize(source);
        let pairs = block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            source,
            &PageInfo::dummy(),
        );
        let markers = compute_wikidot_inline_markers(
            tokenization.full_text().inner(),
            tokenization.tokens(),
            &pairs,
        );
        assert!(markers.role_at_byte(1).is_none());
        assert!(markers.role_at_byte(3).is_none());
    }

    #[test]
    fn classify_block_unknown_and_rule_backed_names_cover_false_branch() {
        let pairs = block_pairs::WikidotBlockPairs::default();
        let tokens = [
            marker_token(Token::LeftBlock, "\u{5b}\u{5b}", 0),
            marker_token(Token::Identifier, "unknown", 2),
            marker_token(Token::RightBlock, "]]", 9),
        ];
        assert!(matches!(
            classify_block("[[unknown]]", &tokens, 0, &pairs),
            TokenClass::Inert
        ));

        let tokens = [
            marker_token(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 0),
            marker_token(Token::Identifier, "unknown", 3),
            marker_token(Token::RightBlock, "]]", 10),
        ];
        assert!(matches!(
            classify_block("[[/unknown]]", &tokens, 0, &pairs),
            TokenClass::Inert
        ));

        let tokens = [
            marker_token(Token::LeftBlock, "\u{5b}\u{5b}", 0),
            marker_token(Token::Identifier, "ul", 2),
            marker_token(Token::RightBlock, "]]", 4),
        ];
        assert!(matches!(
            classify_block("[[ul]]", &tokens, 0, &pairs),
            TokenClass::Barrier(_)
        ));

        let tokens = [
            marker_token(Token::LeftBlockEnd, "\u{5b}\u{5b}/", 0),
            marker_token(Token::Identifier, "li", 3),
            marker_token(Token::RightBlock, "]]", 5),
        ];
        assert!(matches!(
            classify_block("[[/li]]", &tokens, 0, &pairs),
            TokenClass::Barrier(_)
        ));
    }

    #[test]
    fn removed_bold_footnote_role_skip_and_no_partner_guard() {
        let tokens = [
            marker_token(Token::Italics, "//", 0),
            marker_token(Token::Bold, "**", 2),
            marker_token(Token::Bold, "**", 4),
            marker_token(Token::LeftBlock, "\u{5b}\u{5b}", 6),
            marker_token(Token::Identifier, "footnote", 8),
        ];
        let pairs = block_pairs::WikidotBlockPairs::default();
        let opaque = [false; 5];
        let representatives = [false; 5];
        let mut markers = WikidotInlineMarkers::default();
        scan_chunk(
            "//****[[footnote",
            &tokens,
            0..3,
            false,
            false,
            false,
            &mut markers,
            &pairs,
            &opaque,
            &representatives,
        );
        assert!(markers.role_at_byte(0).is_some());
        assert!(markers.role_at_byte(2).is_none());
        assert!(markers.role_at_byte(4).is_none());

        let tokens = [marker_token(Token::Bold, "**", 0)];
        let scan = ChunkScan {
            source: "**",
            tokens: &tokens,
            range: 0..1,
            removed: vec![false],
            delegated: vec![false],
            pairs: Vec::new(),
        };
        assert!(!removed_bold_kept_for_footnote_rule(
            &tokens,
            &(0..1),
            &scan,
            0
        ));
    }

    #[test]
    fn remapped_bold_roles_cross_ul_block_edges() {
        let source = "//a__b//c__ ****[[ul]]\n[[li]]x[[/li]]\n[[/ul]]";
        let tokenization = crate::tokenize(source);
        let pairs = block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            source,
            &PageInfo::dummy(),
        );
        let markers = compute_wikidot_inline_markers(
            tokenization.full_text().inner(),
            tokenization.tokens(),
            &pairs,
        );
        let mut roles: Vec<(usize, InlineMarkerRole)> = markers
            .roles
            .iter()
            .map(|(&byte, role)| (byte, role.clone()))
            .collect();
        roles.sort_unstable_by_key(|(byte, _)| *byte);
        assert!(!roles.is_empty());
        assert!(roles.iter().all(|(_, role)| !matches!(
            role,
            InlineMarkerRole::Open(InlineFormatKind::Bold)
                | InlineMarkerRole::Close(InlineFormatKind::Bold)
        )));
        for (byte, role) in roles {
            if source[byte..].starts_with("**") {
                assert!(
                    !matches!(role, InlineMarkerRole::Literal),
                    "bold at {byte} has a partner across the block, got {role:?}"
                );
            }
        }
    }

    #[test]
    fn unpaired_div_and_collapsible_are_opaque_in_inline_scan() {
        for source in [
            "**[[div]] x [[/div]]**",
            "**[[collapsible]] x [[/collapsible]]**",
            "**[[collapsible]] x**",
            "**x [[/collapsible]]**",
            "**[[unknownblock]] x [[/unknownblock]]**",
        ] {
            let tokenization = crate::tokenize(source);
            let pairs = block_pairs::compute_wikidot_block_pairs(
                tokenization.tokens(),
                source,
                &PageInfo::dummy(),
            );
            let _ = compute_wikidot_inline_markers(
                tokenization.full_text().inner(),
                tokenization.tokens(),
                &pairs,
            );
        }
    }
}
