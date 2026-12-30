/*
 * parsing/rule/impls/strikethrough.rs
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

use super::inline_delimiter::{
    InlineFinishContext, InlineFormatChecks, PostCollectInlineFormat, ReachableCloseMode,
    TripleRunClose, append_wikidot_line_close_space, assert_unpadded_open, block_name_at,
    validate_and_clean_inline_format, validate_reachable_close,
};
use super::prelude::*;
use crate::parsing::ParseSuccess;
use crate::parsing::collect::is_table_column_token;
use crate::tree::Container;

pub const RULE_STRIKETHROUGH_DASH: Rule = Rule {
    name: "strikethrough-dash",
    position: LineRequirement::Any,
    try_consume_fn: dash,
};

pub const RULE_STRIKETHROUGH_QUAD: Rule = Rule {
    name: "strikethrough-quad",
    position: LineRequirement::Any,
    try_consume_fn: quad,
};

pub const RULE_STRIKETHROUGH_TILDE: Rule = Rule {
    name: "strikethrough-tilde",
    position: LineRequirement::Any,
    try_consume_fn: tilde,
};

fn double_dash_crosses_paragraph_break(parser: &Parser<'_, '_>) -> bool {
    let mut pending_break = false;
    let tokens = parser.remaining();
    let legacy = parser.settings().layout.legacy();
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.token {
            Token::DoubleDash | Token::InputEnd => return false,
            Token::ParagraphBreak if parser.in_native_blockquote_line() => return true,
            Token::LeftBlockEnd
                if legacy
                    && block_name_at(parser.full_text().inner(), tokens, index)
                        .eq_ignore_ascii_case("li") =>
            {
                let mut j = index + 1;
                while j < tokens.len()
                    && !matches!(
                        tokens[j].token,
                        Token::RightBlock
                            | Token::LineBreak
                            | Token::ParagraphBreak
                            | Token::InputEnd
                    )
                {
                    j += 1;
                }
                if tokens.get(j).is_some_and(|t| t.token == Token::RightBlock) {
                    let mut k = j + 1;
                    let mut saw_nl = false;
                    while k < tokens.len() {
                        match tokens[k].token {
                            Token::Whitespace => k += 1,
                            Token::ParagraphBreak => return true,
                            Token::LineBreak => {
                                if saw_nl {
                                    return true;
                                }
                                saw_nl = true;
                                k += 1;
                            }
                            _ => break,
                        }
                    }
                }
                pending_break = false;
            }
            Token::LineBreak => {
                if pending_break {
                    return true;
                }
                pending_break = true;
            }
            Token::Quote | Token::Whitespace => {}
            _ => pending_break = false,
        }
        index += 1;
    }
    false
}

fn dash<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    trace!("Trying to create a double dash strikethrough");
    if double_dash_crosses_paragraph_break(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy()
        && super::dash::double_dash_occupies_its_line(parser)
        && parser
            .look_ahead(1)
            .is_none_or(|token| token.token == Token::LineBreak)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    try_consume_strikethrough(parser, RULE_STRIKETHROUGH_DASH, Token::DoubleDash)
}

fn quad<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    let in_anchor_body = parser.in_wikidot_anchor_body();
    validate_reachable_close(
        parser,
        Token::DoubleDash,
        None,
        ReachableCloseMode::Standard,
        None,
    )?;
    assert_step(parser, Token::DoubleDash)?;
    let close = [ParseCondition::current(Token::DoubleDash)];
    let invalid = [
        ParseCondition::token_pair(Token::DoubleDash, Token::Whitespace),
        ParseCondition::token_pair(Token::Whitespace, Token::DoubleDash),
    ];
    let collected = collect_container(
        parser,
        RULE_STRIKETHROUGH_QUAD,
        ContainerType::Strikethrough,
        &close,
        &invalid,
        None,
    )?;
    let (mut elements, errors, paragraph_safe) = collected.into();
    let Elements::Single(Element::Container(container)) = &mut elements else {
        unreachable!("collect_container always returns one container");
    };
    container.elements_mut().insert(0, text!("\u{2014}"));
    let (elements, _) = match validate_and_clean_inline_format(
        parser,
        elements,
        InlineFinishContext {
            in_anchor_body,
            inside_note: false,
            body_has_control: false,
        },
        None,
        InlineFormatChecks {
            flow_block_and_note: false,
            table: true,
            keep_empty_footnote_owner: false,
        },
    )? {
        PostCollectInlineFormat::Vanished(elements) => {
            return ok!(paragraph_safe; elements, errors);
        }
        PostCollectInlineFormat::Continue(elements, leftover) => (elements, leftover),
    };
    let elements =
        super::bold::mark_format_stop_at_list(parser, in_anchor_body, elements);
    let elements =
        append_wikidot_line_close_space(elements, parser.settings().layout.legacy());
    ok!(paragraph_safe; elements, errors)
}

fn tilde<'r, 't>(parser: &mut Parser<'r, 't>) -> ParseResult<'r, 't, Elements<'t>> {
    trace!("Trying to create a double tilde strikethrough");
    if parser.settings().layout.legacy() {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    try_consume_strikethrough(parser, RULE_STRIKETHROUGH_TILDE, Token::DoubleTilde)
}

fn double_dash_crosses_block(parser: &Parser<'_, '_>) -> bool {
    let tokens = parser.remaining();
    let mut seen_content = false;
    for (index, current) in tokens.iter().enumerate() {
        if current.token == Token::DoubleDash {
            return false;
        }
        if matches!(current.token, Token::LeftBlock | Token::LeftBlockEnd) {
            let name = block_name_at(parser.full_text().inner(), tokens, index);
            let is_real_div = name.eq_ignore_ascii_case("div")
                && if current.token == Token::LeftBlock {
                    parser
                        .wikidot_block_pair_at_head_byte(current.span_start())
                        .is_some()
                } else {
                    parser
                        .wikidot_block_pair_at_closer_byte(current.span_start())
                        .is_some()
                };
            if is_real_div || name.eq_ignore_ascii_case("math") {
                return seen_content;
            }
        }
        if current.token == Token::InputEnd {
            return false;
        }
        seen_content = true;
    }
    false
}

struct VtffDashRunClose {
    open_end: usize,
    run_start: usize,
    close_byte: usize,
    dash_count: usize,
}

impl VtffDashRunClose {
    fn triple(&self) -> TripleRunClose {
        TripleRunClose {
            open_end: self.open_end,
            run_start: self.run_start,
            run_end: self.run_start + self.dash_count,
            close_byte: self.close_byte,
        }
    }
}

fn vertical_control_dash_run_close(parser: &Parser<'_, '_>) -> Option<VtffDashRunClose> {
    let scan_start = parser.ahead_token_index();
    if parser
        .delimiter_close_absent_context_free(Token::TripleDash, scan_start)
        .is_some()
    {
        return None;
    }
    let tokens = parser.remaining();
    let mut run_index = None;
    let mut last_paragraph_break = None;
    for (index, token) in tokens.iter().enumerate() {
        if token.token == Token::TripleDash {
            run_index = Some(index);
            break;
        }
        if token.token == Token::ParagraphBreak {
            last_paragraph_break = Some(scan_start + index);
        }
    }
    let Some(run_index) = run_index else {
        parser.record_delimiter_close_absent_context_free(
            Token::TripleDash,
            scan_start,
            last_paragraph_break,
        );
        return None;
    };
    let control = tokens.get(run_index.checked_sub(1)?)?;
    if control.token != Token::DiscardedControl
        || !matches!(parser.token_slice(control), "\u{000b}" | "\u{000c}")
    {
        return None;
    }
    if tokens[..run_index - 1]
        .iter()
        .any(|token| match token.token {
            Token::DiscardedControl => {
                !matches!(parser.token_slice(token), "\u{000b}" | "\u{000c}")
            }
            Token::DoubleDash
            | Token::ParagraphBreak
            | Token::InputEnd
            | Token::LeftBlockEnd
            | Token::LeftComment => true,
            _ => false,
        })
    {
        return None;
    }
    let run = &tokens[run_index];
    if run.len() < 5 || !parser.token_slice(run).bytes().all(|byte| byte == b'-') {
        return None;
    }
    Some(VtffDashRunClose {
        open_end: parser.current().span_end(),
        run_start: run.span_start(),
        close_byte: run.span_end() - 2,
        dash_count: run.len(),
    })
}

fn simple_table_has_following_edge_triple_dash(parser: &Parser<'_, '_>) -> bool {
    let tokens = parser.remaining();
    let mut edge_pending = false;
    let mut edge_space = false;
    for (index, tok) in tokens.iter().enumerate() {
        if matches!(tok.token, Token::ParagraphBreak | Token::InputEnd) {
            return false;
        }
        if tok.token == Token::LineBreak {
            if !tokens
                .get(index + 1)
                .is_some_and(|next| is_table_column_token(next.token))
            {
                return false;
            }
            continue;
        }
        if is_table_column_token(tok.token) {
            edge_pending = true;
            edge_space = false;
            continue;
        }
        if tok.token == Token::TripleDash && tok.len() >= 3 {
            return true;
        }
        if edge_pending {
            if tok.token == Token::Whitespace {
                edge_space = true;
                continue;
            }
            if edge_space && tok.token == Token::DoubleDash {
                return tokens.get(index + 1).is_some_and(|next| {
                    next.span_start() == tok.span_end()
                        && parser.token_slice(next).starts_with('-')
                });
            }
            edge_pending = false;
            edge_space = false;
        }
        if tok.token == Token::DoubleDash {
            return false;
        }
    }
    false
}

fn try_consume_strikethrough<'r, 't>(
    parser: &mut Parser<'r, 't>,
    rule: Rule,
    token: Token,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create a strikethrough (token {})", token.name());
    if token == Token::DoubleDash
        && parser.settings().layout.legacy()
        && parser.in_wikidot_simple_table_cell()
        && parser
            .look_ahead(0)
            .is_some_and(|next| is_table_column_token(next.token))
        && simple_table_has_following_edge_triple_dash(parser)
    {
        assert_step(parser, Token::DoubleDash)?;
        parser.mark_wikidot_simple_table_crossed_closer(Token::DoubleDash);
        return ok!(Elements::None);
    }
    let opener_end = parser.current().span_end();
    if token == Token::DoubleDash
        && parser.settings().layout.legacy()
        && let Some((close_index, literal)) =
            crate::parsing::consume::vertical_control_literal_span(
                parser,
                Token::DoubleDash,
            )
    {
        parser.step_n(close_index + 2)?;
        let mut literal = literal;
        let Some(rest) = literal.strip_prefix("--") else {
            unreachable!("double-dash literal starts with opener");
        };
        literal = format!("\u{2014}{rest}");
        if !literal.ends_with("--") {
            unreachable!("double-dash literal ends with closer");
        }
        literal.replace_range(literal.len() - 2.., "\u{2014}");
        return success_elements(Element::Text(std::borrow::Cow::Owned(literal)));
    }
    if token == Token::DoubleDash
        && parser
            .look_ahead(0)
            .is_some_and(|next| next.token == Token::Whitespace)
        && !(parser.settings().layout.legacy()
            && parser
                .remaining()
                .split_first()
                .is_some_and(|(first, rest)| {
                    super::inline_delimiter::is_wikidot_underscore_break(
                        parser.full_text().inner(),
                        first,
                        rest,
                    )
                }))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if token == Token::DoubleDash
        && parser.in_wikidot_span_body()
        && parser
            .look_ahead(0)
            .is_some_and(|next| next.token == Token::LeftBlockEnd)
        && block_name_at(parser.full_text().inner(), parser.remaining(), 0)
            .eq_ignore_ascii_case("span")
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let in_anchor_body = parser.in_wikidot_anchor_body();
    let vtff_run = if token == Token::DoubleDash && parser.settings().layout.legacy() {
        vertical_control_dash_run_close(parser)
    } else {
        None
    };
    if token == Token::DoubleDash
        && parser.settings().layout.legacy()
        && vtff_run.is_none()
        && double_dash_crosses_block(parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if let Err(err) = validate_reachable_close(
        parser,
        if vtff_run.is_some() {
            Token::TripleDash
        } else {
            token
        },
        None,
        ReachableCloseMode::Standard,
        vtff_run.as_ref().map(VtffDashRunClose::triple),
    ) {
        if token == Token::DoubleDash
            && parser.settings().layout.legacy()
            && vtff_run.is_none()
            && let Some(result) = try_consume_wikidot_strike_across_scored_list(parser)
        {
            return Ok(result);
        }
        return Err(err);
    }
    if token == Token::DoubleDash {
        assert_unpadded_open(parser, token)?;
    } else {
        assert_step(parser, token)?;
    }
    let mut close = vec![ParseCondition::current(token)];
    if vtff_run.is_some() {
        close.push(ParseCondition::current(Token::DiscardedControl));
    }
    let invalid = [
        ParseCondition::token_pair(token, Token::Whitespace),
        ParseCondition::token_pair(Token::Whitespace, token),
    ];
    let ctype = ContainerType::Strikethrough;
    let collected = collect_container(parser, rule, ctype, &close, &invalid, None)?;
    let body_has_control =
        super::inline_delimiter::format_body_is_control_only(parser, opener_end);
    let (mut elements, errors, paragraph_safe) = collected.into();
    if vtff_run.is_some() {
        let Elements::Single(Element::Container(container)) = &mut elements else {
            unreachable!("collect_container always returns one container");
        };
        container
            .elements_mut()
            .push(Element::Text(std::borrow::Cow::Borrowed("-")));
        while parser.current().token == Token::DiscardedControl
            && matches!(parser.current_slice(), "\u{000b}" | "\u{000c}")
        {
            parser.step()?;
        }
        if parser.current().token == Token::TripleDash {
            parser.step()?;
        }
    }
    if token == Token::DoubleDash
        && parser.settings().layout.legacy()
        && parser.current().token == Token::Other
        && parser.current_slice() == "-"
    {
        let source = parser.full_text().inner().as_bytes();
        let close_start = parser.current().span_start().saturating_sub(2);
        if close_start > 0
            && matches!(source[close_start - 1], 0x0b | 0x0c)
            && let Elements::Single(Element::Container(container)) = &mut elements
        {
            container
                .elements_mut()
                .push(Element::Text(std::borrow::Cow::Borrowed("-")));
            parser.step()?;
        }
    }
    let (elements, _) = match validate_and_clean_inline_format(
        parser,
        elements,
        InlineFinishContext {
            in_anchor_body,
            inside_note: false,
            body_has_control,
        },
        None,
        InlineFormatChecks {
            flow_block_and_note: false,
            table: true,
            keep_empty_footnote_owner: false,
        },
    )? {
        PostCollectInlineFormat::Vanished(elements) => {
            return ok!(paragraph_safe; elements, errors);
        }
        PostCollectInlineFormat::Continue(elements, leftover) => (elements, leftover),
    };
    let elements =
        super::bold::mark_format_stop_at_list(parser, in_anchor_body, elements);
    let elements =
        append_wikidot_line_close_space(elements, parser.settings().layout.legacy());
    let elements = match vtff_run {
        Some(run) => append_vtff_trailing_dashes(elements, run.dash_count),
        None => elements,
    };
    ok!(paragraph_safe; elements, errors)
}

fn try_consume_wikidot_strike_across_scored_list<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Option<ParseSuccess<'r, 't, Elements<'t>>> {
    if !parser.start_of_line() {
        return None;
    }
    let mut probe = parser.clone();
    assert_unpadded_open(&mut probe, Token::DoubleDash).ok()?;
    let open_collected = collect_container(
        &mut probe,
        RULE_STRIKETHROUGH_DASH,
        ContainerType::Strikethrough,
        &[ParseCondition::current(Token::ParagraphBreak)],
        &[
            ParseCondition::current(Token::DoubleDash),
            ParseCondition::current(Token::InputEnd),
        ],
        None,
    )
    .ok()?;
    let (open_elements, mut errors, _) = open_collected.into();
    let Elements::Single(open_strike) = open_elements else {
        unreachable!("open strike collect_container returns Single");
    };
    if let Element::Container(ref container) = open_strike
        && container.elements().is_empty()
    {
        return None;
    }

    if probe.current().token != Token::LeftBlock {
        return None;
    }
    let list_start = probe.current().span_start();
    let source_after = probe.full_text().inner().get(list_start..)?;
    let lower = source_after.to_ascii_lowercase();
    let tag = if lower.starts_with("[[ul_") {
        "ul"
    } else if lower.starts_with("[[ol_") {
        "ol"
    } else {
        return None;
    };
    let tail = lower.get(5..)?;
    if !(tail.starts_with("]]")
        || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace))
    {
        return None;
    }
    let close_pat = format!("[[/{tag}]]");
    let close_pos = lower.find(&close_pat)?;
    if source_after[..close_pos].contains("\n\n") {
        return None;
    }

    let list_parsed = super::block::RULE_BLOCK.try_consume(&mut probe).ok()?;
    let (list_elements, list_errors, _) = list_parsed.into();
    errors.extend(list_errors);
    let mut list_el = match list_elements {
        Elements::Single(el @ Element::List { .. }) => el,
        _ => return None,
    };
    if probe.current().token != Token::ParagraphBreak {
        return None;
    }
    probe.step().ok()?;
    if matches!(
        probe.current().token,
        Token::DoubleDash | Token::Whitespace | Token::ParagraphBreak | Token::InputEnd
    ) {
        return None;
    }
    let close_collected = collect_container(
        &mut probe,
        RULE_STRIKETHROUGH_DASH,
        ContainerType::Strikethrough,
        &[ParseCondition::current(Token::DoubleDash)],
        &[
            ParseCondition::token_pair(Token::Whitespace, Token::DoubleDash),
            ParseCondition::current(Token::ParagraphBreak),
            ParseCondition::current(Token::InputEnd),
        ],
        None,
    )
    .ok()?;
    let (close_elements, close_errors, _) = close_collected.into();
    errors.extend(close_errors);
    let Elements::Single(close_strike) = close_elements else {
        unreachable!("close strike collect_container returns Single");
    };

    let Element::List { items, .. } = &mut list_el else {
        unreachable!("list element matched above");
    };
    for item in items.iter_mut() {
        if let crate::tree::ListItem::Elements { elements, .. } = item
            && !elements.is_empty()
        {
            let inner = std::mem::take(elements);
            elements.push(Element::Container(Box::new(Container::new(
                ContainerType::Strikethrough,
                *inner,
                AttributeMap::new(),
            ))));
        }
    }
    let open_para = Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        vec![open_strike],
        AttributeMap::new(),
    )));
    parser.update(&probe);
    Some(ParseSuccess::new(
        Elements::Multiple(vec![open_para, list_el, close_strike]),
        errors,
        false,
    ))
}

fn append_vtff_trailing_dashes<'t>(
    elements: Elements<'t>,
    dash_count: usize,
) -> Elements<'t> {
    match elements {
        Elements::Single(element) => Elements::Multiple(vec![
            element,
            Element::Text(std::borrow::Cow::Owned("-".repeat(dash_count - 3))),
        ]),
        other => other,
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender, text::TextRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_text(input: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        TextRender.render(&tree, &page_info, &settings)
    }

    fn render_html(input: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(input);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn paired_double_dashes_still_render_as_strikethrough() {
        assert_eq!(
            render_text("before --removed-- after"),
            "before removed after"
        );
    }

    #[test]
    fn wikidot_keeps_double_tildes_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("Some ~~struck through~~ text");
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            "<p>Some ~~struck through~~ text</p>",
        );
    }

    #[test]
    fn unmatched_dash_does_not_swallow_the_next_block() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(concat!(
            "[[collapsible show=\"A\" hide=\"A\"]]\n",
            "//見た目以上の重たさからか、生徒間での負傷事故が起きなかったのは幸いです。//--█研究員\n",
            "[[/collapsible]]\n",
            "[[collapsible show=\"B\" hide=\"B\"]]\n",
            "現状: サイト-81██の低脅威度物品保管庫に--30--25個を保管。管理人の許可を得ればサイト内に限り持ち出し可能。\n",
            "[[/collapsible]]\n",
        ));
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(
            html.matches("collapsible-block-folded").count(),
            2,
            "{html}"
        );
        assert_eq!(html.matches("line-through").count(), 1, "{html}");
    }

    #[test]
    fn trailing_double_dashes_do_not_pair_across_quote_blank_lines() {
        assert_eq!(
            render_html("> a--\n> \n> b--"),
            "<blockquote><p>a&#8212;</p><p>b&#8212;</p></blockquote>"
        );
        assert_eq!(
            render_html("> a--\n> b--"),
            "<blockquote><p>a<span style=\"text-decoration: line-through;\"><br />\nb</span></p></blockquote>"
        );
    }

    #[test]
    fn double_dashes_do_not_form_strikethrough_across_paragraphs() {
        assert_eq!(
            render_html("--\n* item\n\n--"),
            "<p>&#8212;</p><ul>\n<li>item</li>\n</ul><p>&#8212;</p>"
        );
    }

    #[test]
    fn dense_table_prose_dashes_remain_literal_without_recursive_backtracking() {
        let row = "[[row]]\n[[cell]]\nterm -- explanatory prose\n[[/cell]]\n[[/row]]\n";
        let input = format!("[[table]]\n{}[[/table]]", row.repeat(200));
        let html = render_html(&input);

        assert_eq!(html.matches("term").count(), 200);
        assert_eq!(html.matches("explanatory prose").count(), 200);
        assert!(!html.contains("<s>"), "{html}");
    }

    #[test]
    fn double_dashes_do_not_pair_across_leading_space_linebreak_or_spaced_quote_blank() {
        assert_eq!(
            render_html("他に無い--そして\n --1950年"),
            "<p>他に無い&#8212;そして<br />\n&#8212;1950年</p>"
        );
        assert_eq!(
            render_html("> 합의했 --\n> \n> **A:** hi\n> \n> **B:** 안 되는--"),
            "<blockquote><p>합의했 &#8212;</p><p><strong>A:</strong> hi</p><p><strong>B:</strong> 안 되는&#8212;</p></blockquote>"
        );
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_strikethrough_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::{ExtractedToken, Parser};
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn tok(token: Token, slice: &str, span: std::ops::Range<usize>) -> ExtractedToken {
        ExtractedToken::new(token, slice, span)
    }

    fn parser_with<'r, 't>(
        tokenization: &'r crate::tokenizer::Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
    ) -> Parser<'r, 't> {
        Parser::new(tokenization, page_info, settings)
    }

    #[test]
    fn strikethrough_helper_token_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let pad = " ".repeat(64);
        let shape = crate::tokenize(&pad);
        let tokenization = shape.with_tokens(vec![tok(Token::DoubleDash, "--", 0..2)]);
        let parser = parser_with(&tokenization, &page_info, &settings);
        assert!(!double_dash_crosses_paragraph_break(&parser));
        assert!(!double_dash_crosses_block(&parser));
        assert!(!simple_table_has_following_edge_triple_dash(&parser));

        let tokenization = shape.with_tokens(vec![
            tok(Token::DoubleDash, "--", 0..2),
            tok(Token::LeftBlockEnd, "[[/", 2..5),
            tok(Token::Identifier, "li", 5..7),
            tok(Token::RightBlock, "]]", 7..9),
            tok(Token::LineBreak, "\n", 9..10),
            tok(Token::LineBreak, "\n", 10..11),
        ]);
        let parser = parser_with(&tokenization, &page_info, &settings);
        assert!(double_dash_crosses_paragraph_break(&parser));

        let tokenization = shape.with_tokens(vec![
            tok(Token::DoubleDash, "--", 0..2),
            tok(Token::TableColumn, "||", 2..4),
            tok(Token::Whitespace, " ", 4..5),
            tok(Token::TripleDash, "---", 5..8),
        ]);
        let parser = parser_with(&tokenization, &page_info, &settings);
        assert!(simple_table_has_following_edge_triple_dash(&parser));
    }

    #[test]
    fn strikethrough_vertical_control_literal_and_run_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            (html, format!("{errors:?}"))
        };
        let (html, _) = render("--a\u{000b}--");
        assert!(!html.contains("--"), "{html}");
        let _ = render("--a\u{000b}------");
        let _ = render("-- a\u{000b}------");
    }

    #[test]
    fn strikethrough_scored_list_fallback_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "--open\n[[ul_x]]\n[[/ul_x]]",
            "--open\n[[ul_]]\n[[/ul]]",
            "--open\n[[ul_]]x[[/ul]]",
            "--open\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings);
        }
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
    fn strikethrough_vtff_multiple_elements_and_interrupted_control() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "--a\u{000b}b\u{000b}------",
            "--a\n\u{000b}------",
            "--a\u{000b}b\u{000c}c\u{000b}------",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!tree.elements.is_empty());
        }
    }

    #[test]
    fn strikethrough_across_scored_list_validation_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "--open\n[[ul_x]]\n[[/ul_x]]",
            "--open\n[[ol_x]]\n[[/ol_x]]",
            "--open\n[[ul_]]\n[[/ul]]",
            "--open\n[[ul_]]\n[[/ul]]\n\n--close",
            "--open\n[[ul_]]\n[[/ul]]\n\nclose",
            "--open\n[[ul_]]\n[[li]][[/li]]\n[[/ul]]\n\nclose--",
            "--open\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n\nclose--",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::DoubleDash
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let _ = try_consume_wikidot_strike_across_scored_list(&mut parser);
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!tree.elements.is_empty());
        }
    }

    #[test]
    fn strikethrough_batch5_scored_list_validation_and_empty_item() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "--open\n\n\u{5b}\u{5b}ul_x]]\n\u{5b}\u{5b}/ul_x]]",
            "--open\n\n\u{5b}\u{5b}ol_x]]\n\u{5b}\u{5b}/ol_x]]",
            "--open\n\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]a\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\n--close",
            "--open\n\n\u{5b}\u{5b}ul_]]\n\u{5b}\u{5b}li]]\u{5b}\u{5b}/li]]\n\u{5b}\u{5b}/ul]]\n\nclose--",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().token != Token::DoubleDash
                && parser.current().token != Token::InputEnd
            {
                parser.step().unwrap();
            }
            let _ = try_consume_wikidot_strike_across_scored_list(&mut parser);
        }
    }

    #[test]
    fn append_vtff_trailing_dashes_preserves_non_single_variants() {
        assert!(matches!(
            append_vtff_trailing_dashes(Elements::None, 5),
            Elements::None
        ));
        assert!(matches!(
            append_vtff_trailing_dashes(Elements::Single(text!("x")), 5),
            Elements::Multiple(items) if items.len() == 2
        ));
        assert!(matches!(
            append_vtff_trailing_dashes(
                Elements::Multiple(vec![text!("a"), text!("b")]),
                5,
            ),
            Elements::Multiple(items) if items.len() == 2
        ));
    }
}
