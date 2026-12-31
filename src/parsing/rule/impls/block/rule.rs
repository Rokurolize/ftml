/*
 * parsing/rule/impls/block/rule.rs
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

use super::super::prelude::*;
use super::mapping::{get_block_rule_with_name, get_block_rule_with_name_for_layout};
use super::parser::{
    WikidotHeadSpaceRegion, head_seam_forms_block, head_word_never_resolves,
};
use super::{
    BlockKind, BlockRule,
    blocks::{BLOCK_SPAN, iftags_head_keeps_inline_body},
};
use crate::parsing::inline_scope::WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE;
use crate::parsing::parser::QuoteBodyLineStatus;
use crate::parsing::rule::bibliography_order;
use crate::parsing::rule::impls::url::is_wikidot_only_autolink_url;
use crate::settings::WikitextMode;
use crate::tree::{ContainerType, PartialElement};
use std::borrow::Cow;

pub const RULE_BLOCK: Rule = Rule {
    name: "block",
    position: LineRequirement::Any,
    try_consume_fn: block_regular,
};

pub const RULE_BLOCK_STAR: Rule = Rule {
    name: "block-star",
    position: LineRequirement::Any,
    try_consume_fn: block_star,
};

pub const RULE_BLOCK_SKIP_NEWLINE: Rule = Rule {
    name: "block-skip",
    position: LineRequirement::Any,
    try_consume_fn: block_skip,
};

fn block_regular<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    if wikidot_scored_span_residual_opener(parser) {
        parse_wikidot_scored_span_residual(parser)
    } else if parser.settings().layout.legacy()
        && let Some(elements) = wikidot_double_bracket_interwiki(parser)
    {
        success_elements(elements)
    } else if parser.settings().layout.legacy()
        && let Some(elements) = wikidot_extra_bracket_single_link(parser)
    {
        success_elements(elements)
    } else {
        parse_block(parser, false)
    }
}

fn wikidot_extra_bracket_complete_block_open(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token != Token::LeftBlock {
        return false;
    }
    let source = parser.full_text().inner();
    let rest_start = parser.current().span_end();
    let Some(close) = parser.first_double_close_bracket_after(rest_start) else {
        return false;
    };
    let head = &source[rest_start..close];
    if head.is_empty() || head.bytes().any(|byte| byte.is_ascii_whitespace()) {
        return false;
    }
    let name = head.strip_suffix('_').unwrap_or(head);
    get_block_rule_with_name_for_layout(name, parser.settings().layout).is_some()
}

fn append_fused_residual_bracket(elements: Elements<'_>) -> Elements<'_> {
    let mut elements = match elements {
        Elements::Multiple(elements) => elements,
        Elements::Single(element) => vec![element],
        Elements::None => Vec::new(),
    };
    elements.push(text!("]"));
    Elements::Multiple(elements)
}

#[allow(clippy::disallowed_methods)]
fn wikidot_label_opens_attributed_block(
    parser: &Parser<'_, '_>,
    source: &str,
    start: usize,
) -> bool {
    let Some(rest) = source.get(start..) else {
        return false;
    };
    // In production `source` is a suffix of the full text (the text after
    // the opener's first bracket), so the closer search can use the
    // parser's monotone cache; a detached `source` falls back to a plain
    // search of the slice itself.
    let full = parser.full_text().inner();
    let offset = (source.as_ptr() as usize).wrapping_sub(full.as_ptr() as usize);
    let head = if offset <= full.len() && source.len() <= full.len() - offset {
        let Some(close) = parser.first_double_close_bracket_after(offset + start) else {
            return false;
        };
        &source[start..start + (close - (offset + start))]
    } else {
        let Some(close) = rest.find("]]") else {
            return false;
        };
        &rest[..close]
    };
    if head.contains(['\n', '\r']) {
        return false;
    }
    head.match_indices("[[").any(|(open, _)| {
        let Some(candidate) = head.get(open + 2..) else {
            unreachable!();
        };
        let Some((name, attributes)) = candidate.split_once(char::is_whitespace) else {
            return false;
        };
        attributes.contains('=')
            && get_block_rule_with_name_for_layout(name, parser.settings().layout)
                .is_some()
    })
}

fn wikidot_label_has_complete_footnote<'r, 't>(parser: &Parser<'r, 't>) -> bool
where
    'r: 't,
{
    if parser.in_footnote() {
        return false;
    }
    let scan_start = parser.current().span_start();
    if let Some(cached) = parser.wikidot_footnote_label_scan(scan_start) {
        return cached;
    }
    let mut scan = parser.clone();
    loop {
        match scan.current().token {
            Token::LeftBlock => {
                let mut opener = scan.clone();
                if let Ok(crate::parsing::rule::impls::block::BlockHeadName {
                    name,
                    in_head: false,
                    had_segment: segment,
                }) = opener.get_block_name(false)
                    && name.eq_ignore_ascii_case("footnote")
                    && opener.head_word_is_actionable(
                        &name,
                        matches!(name, Cow::Borrowed(_)),
                        segment,
                    )
                    && opener.has_body_end_block(&super::blocks::BLOCK_FOOTNOTE)
                {
                    let found = scan.current().span_start();
                    parser.record_wikidot_footnote_label_scan(
                        scan_start,
                        Some(found),
                        found,
                    );
                    return true;
                }
            }
            Token::RightBracket
            | Token::RightBlock
            | Token::RightLink
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd => {
                parser.record_wikidot_footnote_label_scan(
                    scan_start,
                    None,
                    scan.current().span_start(),
                );
                return false;
            }
            _ => {}
        }
        if scan.step().is_err() {
            parser.record_wikidot_footnote_label_scan(
                scan_start,
                None,
                scan.current().span_start(),
            );
            return false;
        }
    }
}

pub(crate) fn wikidot_extra_bracket_block_opener(parser: &Parser<'_, '_>) -> bool {
    if parser.current().token != Token::Identifier {
        return false;
    }
    ["span", "div", "collapsible", "footnote"]
        .iter()
        .any(|name| {
            parser
                .token_slice(parser.current())
                .eq_ignore_ascii_case(name)
        })
}

pub(crate) fn wikidot_extra_bracket_single_link<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<Elements<'t>>
where
    'r: 't,
{
    let triple_open = match parser.current().token {
        Token::LeftBlock => false,
        Token::LeftLink => true,
        _ => return None,
    };
    if !triple_open && wikidot_extra_bracket_complete_block_open(parser) {
        return None;
    }
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let inner = source.get(start + 1..)?;
    let bytes = inner.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let open_count = parser.bracket_run_len(start);
    let target_start = open_count - 1;
    let mut index = parser
        .first_extra_bracket_target_stop_after(start + 1 + target_start, triple_open)
        .map_or(bytes.len(), |stop| stop - (start + 1));
    let target = &inner[target_start..index];
    if target.is_empty() {
        return None;
    }
    let whitespace_start = index;
    while index < bytes.len() && matches!(bytes[index], b' ' | b'\t') {
        index += 1;
    }
    if index == whitespace_start {
        return None;
    }
    let separator_len = index - whitespace_start;
    let label_start = index;
    if wikidot_label_opens_attributed_block(parser, inner, label_start) {
        return None;
    }
    let label_abs_start = start + 1 + label_start;
    let mut label_probe = parser.clone();
    while label_probe.current().span_start() < label_abs_start {
        if label_probe.current().token == Token::InputEnd {
            break;
        }
        label_probe.step().ok()?;
    }
    if wikidot_label_has_complete_footnote(&label_probe) {
        return None;
    }
    // The label runs to the first `]` or line break; probing that stop
    // per opener would rescan an unclosed label tail every time.
    index = parser
        .first_label_close_or_break_after(start + 1 + label_start)
        .map_or(bytes.len(), |stop| stop - (start + 1));
    let label = crate::parsing::trim_wikidot_ascii(&inner[label_start..index]);
    let close_start = index;
    while index < bytes.len() && bytes[index] == b']' {
        index += 1;
    }
    let close_len = index - close_start;
    if close_len == 0 {
        return None;
    }
    let end = start + 1 + index;

    if crate::parsing::rule::impls::link_single::wikidot_target_has_discarded_control_inside_scheme_prefix(
        target,
    ) {
        if !triple_open
            && target.split_once(['\u{000b}', '\u{000c}']).is_some_and(|(name, _)| {
                get_block_rule_with_name_for_layout(name, parser.settings().layout)
                    .is_some()
            })
        {
            return None;
        }
        let mut attempt = parser.clone();
        attempt.step().ok()?;
        while attempt.current().span_start() < end {
            if attempt.current().token == Token::InputEnd {
                return None;
            }
            attempt.step().ok()?;
        }
        parser.update(&attempt);
        let literal = crate::parsing::discard_wikidot_controls(Cow::Borrowed(
            &source[start..end],
        ));
        return Some(Elements::Single(Element::Text(literal)));
    }

    let is_scheme = is_wikidot_only_autolink_url(target)
        || ["http://", "https://", "ftp://", "mailto:"]
            .iter()
            .any(|scheme| target.starts_with(scheme));
    let is_email = {
        let mut parts = target.split('@');
        matches!(
            (parts.next(), parts.next(), parts.next()),
            (Some(local), Some(domain), None)
                if !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
        )
    };
    let hash_triple_fallback = triple_open
        && is_scheme
        && target.matches('#').count() >= 2
        && close_len == 3
        && !label.is_empty();
    let empty_double_fallback = !triple_open
        && is_scheme
        && label.is_empty()
        && separator_len >= 2
        && close_len == 2;
    if triple_open && (!is_scheme || close_len > 2) && !hash_triple_fallback {
        return None;
    }
    if label.is_empty() && !empty_double_fallback {
        return None;
    }
    if (is_scheme || target.starts_with('/'))
        && (label.contains("[[$")
            || crate::parsing::rule::impls::link_single::wikidot_described_link_swallows_math_closer(
                parser,
                start,
                target,
                label,
                if close_len >= 2 { "]" } else { "" },
            ))
    {
        return None;
    }

    let element_label = if empty_double_fallback {
        Cow::Borrowed(" ")
    } else {
        Cow::Borrowed(label)
    };

    let element = if is_scheme || target.starts_with('/') {
        Element::Link {
            ltype: crate::tree::LinkType::Direct,
            link: Box::new(crate::tree::LinkLocation::Url(Cow::Borrowed(target))),
            label: Box::new(crate::tree::LinkLabel::Text(element_label)),
            target: None,
        }
    } else if is_email {
        Element::EmailDescribed {
            email: Box::new(Cow::Borrowed(target)),
            label: Box::new(Cow::Borrowed(label)),
            details: crate::tree::EmailDescriptionDetails::empty(),
        }
    } else if target.contains(':') && !target.contains(']') {
        if !crate::parsing::rule::impls::link_single::wikidot_interwiki_source_valid(
            target,
        ) || label.contains('[')
        {
            return None;
        }
        match parser.settings().interwiki.build_ignore_ascii_case(target) {
            Some(expanded) => Element::Link {
                ltype: crate::tree::LinkType::Interwiki,
                link: Box::new(crate::tree::LinkLocation::Url(Cow::Owned(expanded))),
                label: Box::new(crate::tree::LinkLabel::Text(Cow::Borrowed(label))),
                target: None,
            },
            None => Element::Text(Cow::Borrowed(label)),
        }
    } else {
        return None;
    };

    let mut attempt = parser.clone();
    attempt.step().ok()?;
    while attempt.current().span_start() < end {
        if attempt.current().token == Token::InputEnd {
            return None;
        }
        attempt.step().ok()?;
    }
    parser.update(&attempt);
    let mut elements = vec![
        Element::Text(Cow::Owned("[".repeat(open_count - 1))),
        element,
    ];
    if close_len > 1 {
        elements.push(Element::Text(Cow::Owned("]".repeat(close_len - 1))));
    }
    Some(Elements::Multiple(elements))
}

fn wikidot_double_bracket_interwiki<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<Elements<'t>>
where
    'r: 't,
{
    if parser.current().token != Token::LeftBlock {
        return None;
    }
    let source = parser.full_text().inner();
    let rest = source.get(parser.current().span_end()..)?;
    if rest.starts_with('[')
        || rest.starts_with('/')
        || rest.starts_with('*')
        || rest.starts_with('$')
    {
        return None;
    }
    let mut prefix_len = 0;
    for byte in rest.bytes().take(64) {
        if byte == b':' {
            break;
        }
        if !byte.is_ascii_alphabetic() && byte != b'.' {
            return None;
        }
        prefix_len += 1;
    }
    if prefix_len == 0 || rest.as_bytes().get(prefix_len) != Some(&b':') {
        return None;
    }

    let mut attempt = parser.clone();
    attempt.step().ok()?;
    let closes = [ParseCondition::current(Token::RightBlock)];
    let invalids = [
        ParseCondition::current(Token::Whitespace),
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
    ];
    let (field, last) =
        collect_comment_elided_keep(&mut attempt, &closes, &invalids, None, None).ok()?;
    if last.token != Token::RightBlock {
        unreachable!();
    }
    let url = crate::parsing::discard_wikidot_controls(field.into_cow());
    if url.is_empty() {
        return None;
    }
    if !crate::parsing::rule::impls::link_single::wikidot_interwiki_source_valid(&url) {
        return None;
    }
    let expanded = attempt.settings().interwiki.build(&url)?;
    let label = url.split_once(':').map_or("", |(_, path)| path);
    parser.update(&attempt);
    Some(Elements::Multiple(vec![
        text!("["),
        Element::Link {
            ltype: crate::tree::LinkType::Interwiki,
            link: Box::new(crate::tree::LinkLocation::Url(Cow::Owned(expanded))),
            label: Box::new(crate::tree::LinkLabel::Text(Cow::Owned(label.to_owned()))),
            target: None,
        },
        text!("]"),
    ]))
}

fn block_star<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    parse_block(parser, true)
}

fn block_for_head_word<'r, 't>(
    parser: &Parser<'r, 't>,
    name: &str,
    borrowed: bool,
    segment: bool,
) -> Option<&'static BlockRule> {
    let block = if parser.discarding_hidden_body() {
        get_block_rule_with_name(name)
    } else {
        get_block_rule_with_name_for_layout(name, parser.settings().layout)
    }?;
    let actionable = borrowed
        || if segment {
            head_seam_forms_block(block, parser.settings().layout)
        } else {
            !head_word_never_resolves(block, parser.settings().layout)
        };
    actionable.then_some(block)
}

pub(crate) fn head_word_names_known_block<'r, 't>(parser: &mut Parser<'r, 't>) -> bool
where
    'r: 't,
{
    let Ok(crate::parsing::rule::impls::block::BlockHeadName {
        name,
        had_segment: segment,
        ..
    }) = parser.get_block_name(false)
    else {
        return false;
    };
    let lookup_name: Cow<'t, str> = if name.ends_with('_') {
        match name {
            Cow::Borrowed(name) => Cow::Borrowed(name.strip_suffix('_').unwrap_or(name)),
            Cow::Owned(mut name) => {
                name.pop();
                Cow::Owned(name)
            }
        }
    } else {
        name
    };
    if lookup_name.ends_with('_') {
        return false;
    }
    block_for_head_word(
        parser,
        &lookup_name,
        matches!(lookup_name, Cow::Borrowed(_)),
        segment,
    )
    .is_some()
}

fn preserves_preceding_line_break<'r, 't>(
    parser: &Parser<'r, 't>,
    block_rule: &BlockRule,
) -> bool
where
    'r: 't,
{
    block_rule.kind == BlockKind::IfTags && iftags_head_keeps_inline_body(parser)
}

fn block_skip<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    let span_doubles_leading_break = parser.settings().layout.legacy()
        && (parser.in_wikidot_span_body() || parser.in_wikidot_size_body())
        && parser.current().token == Token::LineBreak;
    parser.step()?;
    let quote_body = parser.quote_body_cursor().is_some();

    // G3: the reference deletes a comment before block classification, so
    // a comment glued to the follower block's head must not defeat the
    // skip. Consume the comment run here (each comment must vanish;
    // anything else keeps the ordinary line-break path) and let the head
    // check below classify the block itself.
    if parser.settings().layout.legacy()
        && !quote_body
        && parser.current().token == Token::LeftComment
    {
        loop {
            let comment =
                crate::parsing::rule::impls::RULE_COMMENT.try_consume(parser)?;
            if !matches!(comment.item, Elements::None) {
                return Err(parser.make_err(ParseErrorKind::RuleFailed));
            }
            while parser.current().token == Token::Whitespace {
                parser.step()?;
            }
            if parser.current().token != Token::LeftComment {
                break;
            }
        }
    }

    let result = parser.evaluate_fn(|parser| {
        if quote_body {
            match parser.prepare_quote_body_line()? {
                QuoteBodyLineStatus::Prepared => {}
                QuoteBodyLineStatus::Inactive | QuoteBodyLineStatus::Boundary => {
                    return Ok(false);
                }
            }
        }

        if ![Token::LeftBlock, Token::LeftBlockStar].contains(&parser.current().token) {
            return Ok(false);
        }
        let head_start = parser.current().span_start();

        let crate::parsing::rule::impls::block::BlockHeadName {
            name,
            had_segment: segment,
            ..
        } = parser.get_block_name(false)?;

        let block =
            block_for_head_word(parser, &name, matches!(name, Cow::Borrowed(_)), segment);
        match block {
            Some(block_rule) => Ok(block_rule.accepts_newlines_outside_body
                && block_rule_enabled(parser, block_rule)
                && !(parser.settings().layout.legacy()
                    && matches!(
                        block_rule.kind,
                        BlockKind::Embed | BlockKind::EmbedAudio
                    ))
                // L85: a break before an explicit list survives (live keeps
                // it: R1, l-ul-li-closein); native lists still skip.
                && !(parser.settings().layout.legacy() && block_rule.is_list_container())
                && !(parser.settings().layout.legacy()
                    && (parser.wikidot_format_collection_body()
                        || parser.in_wikidot_anchor_body())
                    && parser
                        .wikidot_block_pair_at_head_byte(head_start)
                        .is_none()
                    && block_rule.kind == BlockKind::Div)
                // L85 scope-5: live keeps the break before an align block in
                // item bodies (li-align-contained; family-uniform per ruling
                // treatment, only [[=]] directly probed).
                && !(parser.settings().layout.legacy()
                    && parser.wikidot_li_inside_item_body()
                    && matches!(
                        block_rule.kind,
                        BlockKind::AlignCenter
                            | BlockKind::AlignJustify
                            | BlockKind::AlignLeft
                            | BlockKind::AlignRight
                    ))
                // Live keeps the single separator newline before a tabview
                // when a bare block precedes it (the break renders as a
                // bare `<br>`; gather publishes the block-adjacency as
                // `wikidot_line_follows_block`). Saved-page probes
                // muse-probe-tvp-o3-ad, muse-probe-tfp-ad7/ad9/w14.
                && !(block_rule.kind == BlockKind::TabView
                    && parser.wikidot_line_follows_block())
                && !preserves_preceding_line_break(parser, block_rule)
                && !(quote_body && block_rule.kind != BlockKind::Note)),
            None => Ok(false),
        }
    });

    if result {
        if quote_body {
            match parser.prepare_quote_body_line()? {
                QuoteBodyLineStatus::Prepared => {}
                QuoteBodyLineStatus::Inactive | QuoteBodyLineStatus::Boundary => {
                    unreachable!();
                }
            }
        }
        let flag_star = parser.current().token == Token::LeftBlockStar;
        let mut success = parse_block(parser, flag_star)?;
        if success.paragraph_safe && wikidot_literal_css_module(&success.item) {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        // An open span in a list item keeps the newline this skip swallowed.
        // A collapsible doubles it. A tabview keeps one. d4-46 (a): a div
        // doubles it too (a10/a20 saved-page probes). d446-neighbors: note
        // and code double it too (r1/r2/q4/p5 saved-page probes). A tabview
        // in an item body keeps one even without an open span (w7).
        if parser.wikidot_li_inside_item_body()
            && (span_doubles_leading_break || elements_open_tabview(&success.item))
        {
            let leading_breaks = if elements_open_collapsible(&success.item)
                || elements_open_div(&success.item)
                || elements_open_note(&success.item)
                || elements_open_code(&success.item)
            {
                2
            } else if elements_open_tabview(&success.item) {
                1
            } else {
                0
            };
            if leading_breaks > 0 {
                let mut elements = match success.item {
                    Elements::Multiple(elements) => elements,
                    Elements::Single(element) => vec![element],
                    Elements::None => unreachable!(),
                };
                for _ in 0..leading_breaks {
                    elements.insert(0, Element::LineBreak);
                }
                success.item = Elements::Multiple(elements);
            }
        }
        Ok(success)
    } else {
        Err(parser.make_err(ParseErrorKind::RuleFailed))
    }
}

fn elements_open_tabview(elements: &Elements<'_>) -> bool {
    let is_tabview = |element: &Element<'_>| matches!(element, Element::TabView(_));
    match elements {
        Elements::Single(element) => is_tabview(element),
        Elements::Multiple(elements) => elements.iter().any(is_tabview),
        Elements::None => false,
    }
}

fn elements_open_collapsible(elements: &Elements<'_>) -> bool {
    let is_collapsible = |element: &Element<'_>| match element {
        Element::Collapsible { .. } => true,
        Element::Partial(PartialElement::WikidotBlockOpen(shell)) => {
            matches!(shell, crate::tree::WikidotBlockShell::Collapsible { .. })
        }
        _ => false,
    };
    match elements {
        Elements::Single(element) => is_collapsible(element),
        Elements::Multiple(elements) => elements.iter().any(is_collapsible),
        Elements::None => false,
    }
}

fn elements_open_div(elements: &Elements<'_>) -> bool {
    let is_div = |element: &Element<'_>| match element {
        Element::Container(container) => matches!(container.ctype(), ContainerType::Div),
        Element::Partial(PartialElement::WikidotBlockOpen(shell)) => {
            matches!(shell, crate::tree::WikidotBlockShell::Div { .. })
        }
        _ => false,
    };
    match elements {
        Elements::Single(element) => is_div(element),
        Elements::Multiple(elements) => elements.iter().any(is_div),
        Elements::None => false,
    }
}

fn elements_open_note(elements: &Elements<'_>) -> bool {
    let is_note = |element: &Element<'_>| match element {
        Element::Container(container) => matches!(container.ctype(), ContainerType::Note),
        Element::Partial(PartialElement::WikidotBlockOpen(shell)) => {
            matches!(shell, crate::tree::WikidotBlockShell::Note { .. })
        }
        _ => false,
    };
    match elements {
        Elements::Single(element) => is_note(element),
        Elements::Multiple(elements) => elements.iter().any(is_note),
        Elements::None => false,
    }
}

fn elements_open_code(elements: &Elements<'_>) -> bool {
    let is_code = |element: &Element<'_>| matches!(element, Element::Code { .. });
    match elements {
        Elements::Single(element) => is_code(element),
        Elements::Multiple(elements) => elements.iter().any(is_code),
        Elements::None => false,
    }
}

fn wikidot_scored_span_residual_opener(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return false;
    }
    let start = parser.current().span_start();
    parser
        .full_text()
        .inner()
        .get(start..)
        .and_then(|source| source.get(.."[[span_]]]".len()))
        .is_some_and(|source| source.eq_ignore_ascii_case("[[span_]]]"))
}

#[inline(never)]
fn parse_wikidot_scored_span_residual<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let opener_start = parser.current().span_start();
    parser.set_rule(RULE_BLOCK);
    parser.get_optional_space()?;
    let (name, in_head) = parser.get_wikidot_block_name_with_residual_opener()?;
    let Some(name) = name.strip_suffix('_') else {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };
    if !name.eq_ignore_ascii_case("span") || in_head {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    parser.set_block(&BLOCK_SPAN);
    let ate_separator = parser.current().token == Token::Whitespace;
    parser.get_optional_space()?;

    (BLOCK_SPAN.parse_fn)(parser, name, opener_start, false, true, false).map(|parsed| {
        parsed.map(|elements| {
            let mut elements = match elements {
                Elements::Multiple(elements) => elements,
                Elements::Single(element) => vec![element],
                Elements::None => Vec::new(),
            };
            if let Some(Element::Partial(PartialElement::InlineSpanOpen(
                attributes,
                ..,
            ))) = elements.first_mut()
            {
                attributes.insert(WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE, cow!(""));
            }
            let bracket = 1.min(elements.len());
            elements.insert(bracket, text!("]"));
            if ate_separator {
                elements.insert(bracket + 1, text!(" "));
            }
            Elements::Multiple(elements)
        })
    })
}

fn wikidot_literal_css_module(elements: &Elements<'_>) -> bool {
    let Elements::Single(Element::Text(text)) = elements else {
        return false;
    };
    let Some(prefix) = text.get(.."[[module CSS".len()) else {
        return false;
    };
    prefix.eq_ignore_ascii_case("[[module CSS")
}

fn block_rule_enabled(parser: &Parser<'_, '_>, block_rule: &BlockRule) -> bool {
    if matches!(
        block_rule.kind,
        BlockKind::EmbedVideo | BlockKind::EmbedAudio
    ) {
        return parser.settings().layout.legacy();
    }
    block_rule.kind != BlockKind::Html
        || parser.settings().enable_html_blocks
        || parser.settings().layout.legacy()
}

fn wikidot_space_only_head_fails<'r, 't>(
    parser: &Parser<'r, 't>,
    block_kind: BlockKind,
    opener_start: usize,
    flag_star: bool,
) -> bool
where
    'r: 't,
{
    let single_separator = matches!(
        block_kind,
        BlockKind::Span
            | BlockKind::Anchor
            | BlockKind::ListUnordered
            | BlockKind::ListOrdered
            | BlockKind::ListItem
            | BlockKind::Bibliography
            | BlockKind::User
            | BlockKind::FootnoteBlock
            | BlockKind::Ruby
    );
    let any_whitespace = matches!(
        block_kind,
        BlockKind::Footnote
            | BlockKind::Note
            | BlockKind::AlignLeft
            | BlockKind::AlignRight
            | BlockKind::AlignCenter
            | BlockKind::AlignJustify
    );
    if !single_separator && !any_whitespace {
        return false;
    }
    let fails = match parser.wikidot_head_space_region(opener_start, flag_star) {
        WikidotHeadSpaceRegion::SingleSeparator => true,
        WikidotHeadSpaceRegion::WhitespaceOnly => any_whitespace,
        WikidotHeadSpaceRegion::Other => false,
    };
    if fails {
        let source = parser.full_text().inner().as_bytes();
        let mut close = opener_start + 2;
        while close < source.len() && source[close] != b']' {
            close += 1;
        }
        if source[close..].starts_with(b"]][!--ftml-residual-bracket--]]")
            || source[close..]
                .iter()
                .take_while(|byte| **byte == b']')
                .count()
                >= 3
        {
            return false;
        }
    }
    fails
}

fn wikidot_note_head_with_arguments_fails<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
) -> bool
where
    'r: 't,
{
    if flag_star || flag_score {
        return false;
    }
    matches!(
        parser.wikidot_head_region_is_empty(opener_start),
        Some(false)
    )
}

fn wikidot_scored_div_body_suppresses_block(
    parser: &Parser<'_, '_>,
    block_kind: BlockKind,
    opener_start: usize,
) -> bool {
    if let Some(close_name) = match block_kind {
        BlockKind::AlignLeft => Some("<"),
        BlockKind::AlignRight => Some(">"),
        BlockKind::AlignCenter => Some("="),
        BlockKind::AlignJustify => Some("=="),
        _ => None,
    } {
        return parser.wikidot_scored_div_suppresses_align_at(opener_start, close_name);
    }
    if matches!(
        block_kind,
        BlockKind::TabView | BlockKind::Tab | BlockKind::Gallery
    ) {
        return parser.wikidot_scored_div_first_line_suppresses_at(opener_start);
    }
    false
}

fn parse_block<'r, 't>(
    parser: &mut Parser<'r, 't>,
    flag_star: bool,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let parent_rule = parser.rule();
    let opener_start = parser.current().span_start();
    let block_opener_start = match parser.current().token {
        Token::LeftBlock | Token::LeftBlockStar => opener_start,
        _ => opener_start.saturating_sub(2),
    };

    parser.set_rule(if flag_star {
        RULE_BLOCK_STAR
    } else {
        RULE_BLOCK
    });

    let spaced_name = parser
        .look_ahead(0)
        .is_some_and(|token| token.token == Token::Whitespace);
    parser.get_optional_space()?;

    let residual_block_opener = parser.settings().layout.legacy()
        && !flag_star
        && parser
            .full_text()
            .inner()
            .get(opener_start..)
            .is_some_and(|source| {
                [
                    "[[code]]]",
                    "[[html]]]",
                    "[[embed]]]",
                    "[[embedaudio]]]",
                    "[[embedvideo]]]",
                    "[[gallery]]]",
                    "[[social]]]",
                ]
                .iter()
                .any(|prefix| {
                    source
                        .get(..prefix.len())
                        .is_some_and(|opener| opener.eq_ignore_ascii_case(prefix))
                })
            });
    let super::BlockHeadName {
        name,
        in_head,
        had_segment: segment,
    } = if residual_block_opener {
        let (name, in_head) = parser.get_wikidot_block_name_with_residual_opener()?;
        parser.note_fused_name_residual(parser.current().span_start());
        super::BlockHeadName {
            name: Cow::Borrowed(name),
            in_head,
            had_segment: false,
        }
    } else {
        parser.get_block_name(flag_star)?
    };

    parser.set_head_had_segment(segment);

    let flag_score = name.ends_with('_');
    let lookup_name: Cow<'t, str> = if flag_score {
        match name {
            Cow::Borrowed(name) => Cow::Borrowed(name.strip_suffix('_').unwrap_or(name)),
            Cow::Owned(mut name) => {
                name.pop();
                Cow::Owned(name)
            }
        }
    } else {
        name
    };
    if flag_score && lookup_name.ends_with('_') {
        return Err(parser.make_err(ParseErrorKind::NoSuchBlock));
    }
    let name: &str = &lookup_name;

    let block = match block_for_head_word(
        parser,
        &lookup_name,
        matches!(lookup_name, Cow::Borrowed(_)),
        segment,
    ) {
        Some(block) => block,
        None => {
            if parser
                .fused_name_residual()
                .is_some_and(|position| position > opener_start)
            {
                parser.clear_fused_name_residual();
            }
            return Err(parser.make_err(ParseErrorKind::NoSuchBlock));
        }
    };
    if !block_rule_enabled(parser, block) {
        if parser
            .fused_name_residual()
            .is_some_and(|position| position > opener_start)
        {
            parser.clear_fused_name_residual();
        }
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && matches!(
            block.kind,
            BlockKind::TabView
                | BlockKind::AlignLeft
                | BlockKind::AlignRight
                | BlockKind::AlignCenter
                | BlockKind::AlignJustify
        )
        && parser.wikidot_scored_join_head(block_opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::NotStartOfLine));
    }
    if parser.settings().layout.legacy()
        && matches!(
            block.kind,
            BlockKind::Div
                | BlockKind::Table
                | BlockKind::TabView
                | BlockKind::Note
                | BlockKind::AlignLeft
                | BlockKind::AlignRight
                | BlockKind::AlignCenter
                | BlockKind::AlignJustify
        )
        && parser.fused_name_residual().is_some_and(|position| {
            position > opener_start && position <= parser.current().span_start()
        })
    {
        parser.clear_fused_name_residual();
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && spaced_name
        && matches!(
            block.kind,
            BlockKind::Bibliography
                | BlockKind::Button
                | BlockKind::Date
                | BlockKind::EquationRef
                | BlockKind::File
                | BlockKind::Footnote
                | BlockKind::Gallery
                | BlockKind::Iframe
                | BlockKind::Image
                | BlockKind::Math
                | BlockKind::Size
                | BlockKind::TableOfContents
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && block.kind == BlockKind::EmbedVideo
        && spaced_name
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && block.kind == BlockKind::Tab
        && !parser.accepts_partial_here(crate::tree::AcceptsPartial::Tab)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && block.kind == BlockKind::TabView
        && parser.accepts_partial_here(crate::tree::AcceptsPartial::Tab)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && matches!(
            block.kind,
            BlockKind::TableCellRegular | BlockKind::TableCellHeader
        )
        && parser.in_wikidot_advanced_table_cell_body()
        && !parser.accepts_partial_here(crate::tree::AcceptsPartial::TableCell)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && !wikidot_block_has_physical_line_ownership(
            parser,
            parent_rule,
            block,
            opener_start,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && parent_rule.name() == "list"
        && matches!(block.kind, BlockKind::Div | BlockKind::Collapsible)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && block.kind == BlockKind::Collapsible
        && (spaced_name
            || parent_rule.name() == "block-collapsible"
            || parser.in_wikidot_collapsible())
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && !parser.discarding_hidden_body()
        && block.kind == BlockKind::User
        && spaced_name
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if wikidot_scored_div_body_suppresses_block(parser, block.kind, block_opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && in_head
        && wikidot_space_only_head_fails(
            parser,
            block.kind,
            block_opener_start,
            flag_star,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if block.kind == BlockKind::Note
        && parser.settings().layout.legacy()
        && in_head
        && !parser.discarding_hidden_body()
        && wikidot_note_head_with_arguments_fails(
            parser,
            block_opener_start,
            flag_star,
            flag_score,
        )
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    parser.set_block(block);

    if !block.accepts_star && flag_star {
        return Err(parser.make_err(ParseErrorKind::BlockDisallowsStar));
    }

    if !block.accepts_score && flag_score {
        return Err(parser.make_err(ParseErrorKind::BlockDisallowsScore));
    }

    // The Wikidot [[html]] body is raw source captured from the byte after the
    // opener, so the space that follows a head-less opener belongs to the body
    // and must not be consumed by the generic block-head spacing rule.
    let keeps_space_after_opener = parser.settings().layout.legacy()
        && match block.kind {
            BlockKind::Html => true,
            BlockKind::Social => !in_head,
            BlockKind::Anchor => {
                !in_head
                    && parser.full_text().inner()[parser.current().span_start()..]
                        .starts_with(" _\n")
            }
            _ => false,
        };
    if !keeps_space_after_opener {
        parser.get_optional_space()?;
    }

    if parser.settings().layout.legacy()
        && parser.in_wikidot_bibliography_body()
        && bibliography_order::block_rule_cannot_form_in_bibliography_body(block.kind())
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let memoization = BlockFailureMemoization::for_block(parser, block);
    if let Some(error) = memoization.cached_failure(parser, block, opener_start) {
        return Err(error);
    }

    let mut result = (block.parse_fn)(
        parser,
        name,
        block_opener_start,
        flag_star,
        flag_score,
        in_head,
    );
    if result.is_ok()
        && matches!(
            block.kind,
            BlockKind::Div
                | BlockKind::Table
                | BlockKind::TabView
                | BlockKind::Note
                | BlockKind::AlignLeft
                | BlockKind::AlignRight
                | BlockKind::AlignCenter
                | BlockKind::AlignJustify
        )
        && let Some(position) = parser.fused_name_residual()
        && position > opener_start
    {
        let source = parser.full_text().inner();
        let line_start = source[..opener_start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        if position >= line_start && !source[line_start..position].contains('\n') {
            parser.clear_fused_name_residual();
            result = Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }
    if result.is_ok()
        && let Some(position) = parser.fused_name_residual()
        && position > opener_start
        && position <= parser.current().span_start()
    {
        parser.clear_fused_name_residual();
        result = result.map(|parsed| parsed.map(append_fused_residual_bracket));
    }
    if result.is_err()
        && parser
            .fused_name_residual()
            .is_some_and(|position| position > opener_start)
    {
        parser.clear_fused_name_residual();
    }
    if let Err(error) = &result {
        memoization.record_failure(parser, block, opener_start, error);
    }
    #[cfg(test)]
    if result.is_ok() {
        crate::parsing::parser::block_pairs::record_formed_block(
            block.kind(),
            block_opener_start,
            parser.current().span_start(),
        );
    }
    result
}

#[derive(Clone, Copy)]
struct BlockFailureMemoization {
    wikijump_deterministic: bool,
    wikidot_tabview: bool,
    wikidot_collapsible: bool,
    depth: usize,
}

impl BlockFailureMemoization {
    fn for_block(parser: &Parser<'_, '_>, block: &BlockRule) -> Self {
        let page_mode = parser.settings().mode == WikitextMode::Page;
        let visible_body = !parser.discarding_hidden_body();
        let wikidot_cache_context = parser.settings().layout.legacy()
            && page_mode
            && visible_body
            && !parser.in_footnote()
            && parser.native_blockquote_depth().is_none();
        BlockFailureMemoization {
            wikijump_deterministic: !parser.settings().layout.legacy() && visible_body,
            wikidot_tabview: wikidot_cache_context && block.kind == BlockKind::TabView,
            wikidot_collapsible: wikidot_cache_context
                && block.kind == BlockKind::Collapsible
                && !parser.in_wikidot_collapsible(),
            depth: parser.depth(),
        }
    }

    fn cached_failure(
        &self,
        parser: &Parser<'_, '_>,
        block: &BlockRule,
        opener_start: usize,
    ) -> Option<ParseError> {
        if self.wikijump_deterministic
            && let Some(error) =
                parser.deterministic_block_failure(block.name, opener_start)
        {
            return Some(error);
        }
        if self.wikijump_deterministic
            && let Some(error) =
                parser.recursion_depth_block_failure(block.name, opener_start)
        {
            return Some(error);
        }
        if self.wikidot_tabview
            && let Some(error) = parser.wikidot_tabview_failure(opener_start)
        {
            return Some(error);
        }
        if self.wikidot_collapsible
            && let Some(error) = parser.wikidot_collapsible_failure(opener_start)
        {
            return Some(error);
        }
        None
    }

    fn record_failure(
        &self,
        parser: &mut Parser<'_, '_>,
        block: &BlockRule,
        opener_start: usize,
        error: &ParseError,
    ) {
        let deterministic_failure = error.kind() == ParseErrorKind::EndOfInput
            || block.kind == BlockKind::TableRow
                && error.kind() == ParseErrorKind::TableRowContainsNonCell
            || block.kind == BlockKind::TabView
                && matches!(
                    error.kind(),
                    ParseErrorKind::TabViewEmpty | ParseErrorKind::TabViewContainsNonTab
                );
        if self.wikijump_deterministic && deterministic_failure {
            parser.cache_deterministic_block_failure(block.name, opener_start, error);
        }
        if self.wikijump_deterministic
            && error.kind() == ParseErrorKind::RecursionDepthExceeded
        {
            parser.cache_recursion_depth_block_failure(
                block.name,
                opener_start,
                self.depth,
                error,
            );
        }
        if self.wikidot_tabview && deterministic_failure {
            parser.cache_wikidot_tabview_failure(opener_start, error);
        }
        if self.wikidot_collapsible && error.kind() == ParseErrorKind::EndOfInput {
            parser.cache_wikidot_collapsible_failure(opener_start, error);
        }
    }
}

fn wikidot_block_has_physical_line_ownership(
    parser: &Parser<'_, '_>,
    parent_rule: Rule,
    block: &BlockRule,
    opener_start: usize,
) -> bool {
    let in_footnote = parser.in_footnote() || parent_rule.name() == "block-footnote";
    if parser.in_native_blockquote_line()
        || (in_footnote && block.kind != BlockKind::TabView)
    {
        return true;
    }

    let needs_line_owner = matches!(
        block.kind,
        BlockKind::Code
            | BlockKind::Math
            | BlockKind::Module
            | BlockKind::Bibliography
            | BlockKind::TabView
            | BlockKind::TableOfContents
    );
    if !needs_line_owner {
        return true;
    }

    let source = parser.full_text().inner().as_bytes();
    if opener_start == 0 || source.get(opener_start - 1) == Some(&b'\n') {
        return true;
    }
    if matches!(
        block.kind,
        BlockKind::TableOfContents | BlockKind::Bibliography
    ) {
        let line_start = source[..opener_start]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1);
        let prefix = parser.full_text().inner()[line_start..opener_start]
            .trim_end_matches([' ', '\t']);
        let after_math_close = prefix
            .get(prefix.len().saturating_sub("[[/math]]".len())..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/math]]"));
        let after_footnoteblock = prefix.starts_with("[[footnoteblock")
            && prefix
                .strip_suffix("]]")
                .is_some_and(|inner| !inner.contains("]]"));
        let after_line_start_comments = block.kind == BlockKind::TableOfContents
            && wikidot_only_comments_precede(prefix);
        if after_math_close || after_footnoteblock || after_line_start_comments {
            return true;
        }
    }

    if block.kind == BlockKind::Module && parser.wikidot_module_end_matches(opener_start)
    {
        return true;
    }

    if block.kind == BlockKind::TabView
        && (parser.in_wikidot_collapsible()
            || parser.body_end_boundary_accepts("tab")
            || matches!(parent_rule.name(), "block-collapsible" | "block-tab"))
        && wikidot_tabview_follows_collapsible_or_tab_head(source, opener_start)
    {
        return true;
    }

    // In a delayed (List) fragment, the input's first line is a partial
    // line by construction, and a head on it keeps its ownership
    // (wikidot_code_list_mode_keeps_its_existing_inline_owner). A head
    // indented on a later, complete line of the fragment is literal text,
    // exactly as on a page: the fragment is rendered per item as a
    // document (live shape muse-probe-lp-unc-e9).
    if parser.settings().mode == WikitextMode::List {
        let line_start = source[..opener_start]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |index| index + 1);
        return line_start == 0;
    }

    false
}

pub(super) fn wikidot_only_comments_precede(prefix: &str) -> bool {
    let mut rest = prefix;
    while !rest.is_empty() {
        let Some((_, after)) = rest
            .strip_prefix("[!--")
            .and_then(|body| body.split_once("--]"))
        else {
            return false;
        };
        rest = after;
    }
    true
}

fn wikidot_tabview_follows_collapsible_or_tab_head(
    source: &[u8],
    opener_start: usize,
) -> bool {
    let line_start = source[..opener_start]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    let mut pos = line_start;
    while pos < opener_start && source[pos] == b'>' {
        pos += 1;
        if pos < opener_start && source[pos] == b' ' {
            pos += 1;
        }
    }
    let mut matched = false;
    while pos < opener_start {
        let rest = &source[pos..opener_start];
        if !rest.starts_with(b"[[") {
            return false;
        }
        let Some(close_rel) = rest.windows(2).position(|pair| pair == b"]]") else {
            return false;
        };
        let inner = &rest[2..close_rel];
        let name_end = inner
            .iter()
            .position(|byte| byte.is_ascii_whitespace())
            .unwrap_or(inner.len());
        let name = &inner[..name_end];
        if !(name.eq_ignore_ascii_case(b"collapsible")
            || name.eq_ignore_ascii_case(b"tab"))
        {
            return false;
        }
        pos += close_rel + 2;
        matched = true;
    }
    matched && pos == opener_start
}

#[cfg(test)]
mod targeted_block_rule_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, CodeBlock, Container, ContainerType, Element};

    #[test]
    fn block_rule_helper_edges() {
        let highlighter = Element::Code(Box::new(CodeBlock::default()));
        assert!(!elements_open_tabview(&Elements::None));
        assert!(elements_open_tabview(&Elements::Multiple(vec![
            Element::TabView(Vec::new())
        ])));
        assert!(!elements_open_collapsible(&Elements::None));
        assert!(elements_open_collapsible(&Elements::Multiple(vec![
            Element::Collapsible(Box::new(crate::tree::CollapsibleElement {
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
        ])));
        assert!(!elements_open_div(&Elements::None));
        assert!(elements_open_div(&Elements::Multiple(vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                Vec::new(),
                AttributeMap::new(),
            )))
        ])));
        assert!(!elements_open_note(&Elements::None));
        assert!(elements_open_note(&Elements::Multiple(vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Note,
                Vec::new(),
                AttributeMap::new(),
            )))
        ])));
        assert!(!elements_open_code(&Elements::None));
        assert!(elements_open_code(&Elements::Multiple(vec![highlighter])));
        assert!(!wikidot_literal_css_module(&Elements::None));
        assert!(!wikidot_literal_css_module(&Elements::Single(
            Element::Text(cow!("plain"))
        )));
        assert!(wikidot_literal_css_module(&Elements::Single(
            Element::Text(cow!("[[module CSS x]]"))
        )));

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_extra_bracket_complete_block_open(&parser));
        assert!(!wikidot_label_opens_attributed_block(&parser, "", 0));
        assert!(!wikidot_label_opens_attributed_block(&parser, "[[div", 0));
        assert!(!wikidot_label_opens_attributed_block(
            &parser,
            "[[div ]]\n",
            0
        ));
        assert!(wikidot_label_opens_attributed_block(
            &parser,
            "[[div a=b]]",
            0
        ));
        assert!(!wikidot_label_opens_attributed_block(
            &parser,
            "[[div a=b]]",
            99
        ));
        assert!(wikidot_tabview_follows_collapsible_or_tab_head(
            b"> [[collapsible]]\n",
            17
        ));
        assert!(wikidot_tabview_follows_collapsible_or_tab_head(
            b">> [[tab]]",
            10
        ));
        assert!(!wikidot_tabview_follows_collapsible_or_tab_head(
            b"x[[tab]]",
            8
        ));
        assert!(!wikidot_tabview_follows_collapsible_or_tab_head(
            b"[[tab", 5
        ));
        assert!(!wikidot_tabview_follows_collapsible_or_tab_head(
            b"[[div]]", 7
        ));
        for source in [
            "[[http://x]]",
            "[[http:x]]",
            "[[foo:bar]]",
            "[[foo:]]",
            "[[foo bar]]",
            "[[[foo]]]",
            "[[[foo|label]]]",
            "[[span a=b]]",
            "[[div a=b]]",
            "[[span_]]x[[/span]]",
            "[[iframe https://x]]",
            "[[html]]x[[/html]]",
            "[[module CSS x]]",
            "[[embedvideo]]",
            "[[tab]]",
            "[[tabview]]",
            "[[collapsible]]",
            "[[footnote]]",
            "[[bibliography]]",
            "[[button x]]",
            "[[date 0]]",
            "[[file x]]",
            "[[image x]]",
            "[[math]]x[[/math]]",
            "[[size 1px]]",
            "[[toc]]",
            "[[gallery]]",
            "[[user x]]",
            "[[eqref x]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::InputEnd {
                let _ = wikidot_extra_bracket_complete_block_open(&parser);
                let _ = wikidot_label_opens_attributed_block(
                    &parser,
                    source,
                    parser.current().span_start(),
                );
                let _ = wikidot_extra_bracket_block_opener(&parser);
                let _ = wikidot_scored_span_residual_opener(&parser);
                let mut probe = parser.clone();
                let _ = wikidot_extra_bracket_single_link(&mut probe);
                let mut probe = parser.clone();
                let _ = wikidot_double_bracket_interwiki(&mut probe);
                let _ = wikidot_extra_bracket_complete_block_open(&parser);
                parser.step().expect("advance");
            }
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
        let _ = parse_wikidot_scored_span_residual;
    }
}

#[cfg(test)]
mod targeted_block_rule_residual_tests {
    use super::*;
    use crate::Tokenization;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::rule::impls::block::blocks::BLOCK_DIV;
    use crate::parsing::rule::impls::list::RULE_LIST;
    use crate::parsing::{ExtractedToken, Token};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn custom_tokens<'t>(
        source: &'t str,
        specs: &[(Token, &'t str, std::ops::Range<usize>)],
    ) -> Tokenization<'t> {
        let base = crate::tokenize(source);
        base.with_tokens(
            specs
                .iter()
                .map(|(token, slice, span)| {
                    let end = if span.end == span.start + slice.len() {
                        span.end
                    } else {
                        span.start + slice.len()
                    };
                    ExtractedToken::new(*token, slice, span.start..end)
                })
                .collect(),
        )
    }

    fn settings(layout: Layout) -> WikitextSettings {
        WikitextSettings::from_mode(WikitextMode::Page, layout)
    }

    #[test]
    fn extra_bracket_helpers_cover_truncated_and_synthetic_tokens() {
        let page_info = PageInfo::dummy();
        let wikidot = settings(Layout::Wikidot);

        let tokenization = custom_tokens(
            "x",
            &[
                (Token::InputStart, "", 0..0),
                (Token::LeftBlock, "[[", 0..2),
                (Token::InputEnd, "", 1..1),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left block token");
        assert!(!wikidot_extra_bracket_complete_block_open(&parser));

        let tokenization = custom_tokens(
            "x",
            &[
                (Token::InputStart, "", 0..0),
                (Token::Identifier, "x", 0..1),
            ],
        );
        let parser = Parser::new(&tokenization, &page_info, &wikidot);
        assert!(!wikidot_label_has_complete_footnote(&parser));

        let tokenization = custom_tokens(
            "xx",
            &[
                (Token::InputStart, "", 0..0),
                (Token::LeftBlock, "[[", 0..2),
                (Token::InputEnd, "", 2..2),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left block token");
        assert!(wikidot_extra_bracket_single_link(&mut parser).is_none());
    }

    #[test]
    fn extra_bracket_single_link_hits_input_end_before_label_and_target() {
        let page_info = PageInfo::dummy();
        let wikidot = settings(Layout::Wikidot);

        let source = "[[[ht\u{000b}tp://x label]]]";
        let tokenization = custom_tokens(
            source,
            &[
                (Token::InputStart, "", 0..0),
                (Token::LeftLink, "[[[", 0..3),
                (Token::InputEnd, "", 0..0),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left link token");
        assert!(wikidot_extra_bracket_single_link(&mut parser).is_none());

        let source = "[[http://x  label]]";
        let tokenization = custom_tokens(
            source,
            &[
                (Token::InputStart, "", 0..0),
                (Token::LeftBlock, "[[", 0..2),
                (Token::InputEnd, "", 0..0),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left block token");
        assert!(wikidot_extra_bracket_single_link(&mut parser).is_none());
    }

    #[test]
    fn double_bracket_interwiki_empty_field_returns_none() {
        let page_info = PageInfo::dummy();
        let wikidot = settings(Layout::Wikidot);
        let source = "ab:]]";
        let tokenization = custom_tokens(
            source,
            &[
                (Token::InputStart, "", 0..0),
                (Token::LeftBlock, "[[", 0..0),
                (Token::RightBlock, "]]", 2..4),
                (Token::InputEnd, "", 5..5),
            ],
        );
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left block token");
        assert!(wikidot_double_bracket_interwiki(&mut parser).is_none());
    }

    #[test]
    fn head_word_names_known_block_strips_score_suffixes() {
        let page_info = PageInfo::dummy();
        let wikidot = settings(Layout::Wikidot);
        for (source, expected) in [
            ("[[span_]]", true),
            ("[[span__]]", false),
            ("[[sp[[iftags -zzz]]an_[[/iftags]]]]", true),
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
            parser.step().expect("left block token");
            assert_eq!(
                head_word_names_known_block(&mut parser),
                expected,
                "{source:?}",
            );
        }
    }

    #[test]
    fn scored_span_residual_handles_names_and_element_shapes() {
        let page_info = PageInfo::dummy();
        let wikidot = settings(Layout::Wikidot);
        for source in ["[[div]]]", "[[div_]]]"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
            parser.step().expect("left block token");
            let error = parse_wikidot_scored_span_residual(&mut parser)
                .expect_err("invalid scored span residual should fail");
            assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
        }
        for source in [
            "[[span_]]]X[[/span]]",
            "* [[span_]]][[/span]]\n> quote",
            "[[span_]]]\n* item\n[[/span]]\n[[size 10px]]x[[/size]]\n",
        ] {
            let tokenization = crate::tokenize(source);
            let (_, errors) = crate::parse(&tokenization, &page_info, &wikidot).into();
            let _ = errors;
        }
    }

    #[test]
    fn parse_block_guards_cover_spaced_disabled_and_fused_states() {
        let page_info = PageInfo::dummy();
        let wikidot = settings(Layout::Wikidot);

        let tokenization = crate::tokenize("embedvideo ");
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("identifier token");
        let error =
            parse_block(&mut parser, false).expect_err("spaced embedvideo should fail");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);

        let tokenization = crate::tokenize("user x");
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("identifier token");
        let error = parse_block(&mut parser, false).expect_err("spaced user should fail");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);

        let tokenization = crate::tokenize("[[div]]x[[/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left block token");
        parser.set_rule(RULE_LIST);
        let error =
            parse_block(&mut parser, false).expect_err("div inside list should fail");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);

        let mut native = settings(Layout::Wikijump);
        native.enable_html_blocks = false;
        let tokenization = crate::tokenize("[[html]]x[[/html]]");
        let mut parser = Parser::new(&tokenization, &page_info, &native);
        parser.step().expect("left block token");
        parser.note_fused_name_residual(1);
        let error = RULE_BLOCK
            .try_consume(&mut parser)
            .expect_err("disabled html should fail");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);

        let tokenization = crate::tokenize("[[gallery]]]");
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left block token");
        assert!(RULE_BLOCK.try_consume(&mut parser).is_ok());
    }

    #[test]
    fn residual_batch5_scored_span_and_skip_shapes() {
        let page_info = PageInfo::dummy();
        let wikidot = settings(Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}span_]]]X\u{5b}\u{5b}/span]]",
            "\u{5b}\u{5b}span_]]]\n* item\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 10px]]x\u{5b}\u{5b}/size]]\n",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
            parser.step().expect("left block token");
            let parsed = parse_wikidot_scored_span_residual(&mut parser);
            assert!(parsed.is_ok(), "{source:?}: {parsed:?}");
        }
        let source = "\u{5b}\u{5b}span_]]]\nintro\n* item\n\u{5b}\u{5b}/span]]\n\u{5b}\u{5b}size 10px]]\nx\n\u{5b}\u{5b}/size]]\n";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left block token");
        let parsed = parse_wikidot_scored_span_residual(&mut parser)
            .expect("scored span list-size shape");
        assert!(
            matches!(parsed.item, Elements::Multiple(ref items) if items.len() > 2),
            "{source:?}: {parsed:?}",
        );
        for source in ["\u{5b}\u{5b}social]]]x", "\u{5b}\u{5b}gallery]]]"] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
            parser.step().expect("left block token");
            let parsed = RULE_BLOCK.try_consume(&mut parser);
            assert!(parsed.is_ok(), "{source:?}: {parsed:?}");
        }
        let tokenization = crate::tokenize("\n\u{5b}\u{5b}div]]x\u{5b}\u{5b}/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("line break token");
        parser.enter_wikidot_span_body(false);
        parser.push_body_end_boundary(&["li"], false);
        parser.enter_exhibited_body();
        let parsed = RULE_BLOCK_SKIP_NEWLINE.try_consume(&mut parser);
        assert!(parsed.is_ok());
        let tokenization =
            crate::tokenize("\u{5b}\u{5b}collapsible]]x\u{5b}\u{5b}/collapsible]]");
        let mut parser = Parser::new(&tokenization, &page_info, &wikidot);
        parser.step().expect("left block token");
        parser.note_fused_name_residual(1);
        let parsed = parse_block(&mut parser, false).expect("collapsible block");
        assert!(matches!(parsed.item, Elements::Multiple(_)));
    }

    #[test]
    fn failure_memoization_returns_cached_recursion_depth_error() {
        let page_info = PageInfo::dummy();
        let native = settings(Layout::Wikijump);
        let tokenization = crate::tokenize("[[div]]x[[/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &native);
        parser.step().expect("left block token");
        let error = parser.make_err(ParseErrorKind::RecursionDepthExceeded);
        parser.cache_recursion_depth_block_failure(
            BLOCK_DIV.name,
            0,
            parser.depth(),
            &error,
        );
        let memoization = BlockFailureMemoization::for_block(&parser, &BLOCK_DIV);
        let cached = memoization
            .cached_failure(&parser, &BLOCK_DIV, 0)
            .expect("cached recursion failure");
        assert_eq!(cached.kind(), ParseErrorKind::RecursionDepthExceeded);
    }

    #[test]
    fn append_fused_residual_bracket_handles_all_variants() {
        assert!(matches!(
            append_fused_residual_bracket(Elements::None),
            Elements::Multiple(items) if items == vec![text!("]")]
        ));
        assert!(matches!(
            append_fused_residual_bracket(Elements::Single(text!("a"))),
            Elements::Multiple(items) if items == vec![text!("a"), text!("]")]
        ));
        assert!(matches!(
            append_fused_residual_bracket(Elements::Multiple(vec![text!("a"), text!("b")])),
            Elements::Multiple(items) if items == vec![text!("a"), text!("b"), text!("]")]
        ));
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Token;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_g3_3458_block_skip_consumes_comment_then_space_then_head() {
        // G3 follow-up (#3458): the block-skip comment run steps over
        // whitespace between a vanishing comment and the block head
        // before the head check classifies the block.
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[[div]]\nx\n[[/div]]\n[!-- c --] [[div]]\ny\n[[/div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while !(parser.current().token == Token::LineBreak
            && parser.look_ahead(0).map(|token| token.token) == Some(Token::LeftComment))
        {
            parser.step().unwrap();
        }
        let result = RULE_BLOCK_SKIP_NEWLINE.try_consume(&mut parser);
        assert!(result.is_ok());
    }

    #[test]
    fn wikidot_g3_3458_block_skip_consumes_two_comments_then_head() {
        // G3 follow-up (#3458): the block-skip comment run iterates
        // over two vanishing comments glued in a row before the head.
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "[[div]]\nx\n[[/div]]\n[!-- c --][!-- d --][[div]]\ny\n[[/div]]",
        );
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while !(parser.current().token == Token::LineBreak
            && parser.look_ahead(0).map(|token| token.token) == Some(Token::LeftComment))
        {
            parser.step().unwrap();
        }
        let result = RULE_BLOCK_SKIP_NEWLINE.try_consume(&mut parser);
        assert!(result.is_ok());
    }
}
