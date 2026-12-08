/*
 * parsing/rule/impls/center.rs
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

use super::prelude::*;
use crate::parsing::collect::QuoteBodyCursorInstallation;
use crate::parsing::parser::block_pairs::WikidotBlockKind;
use crate::tree::{Alignment, AttributeMap, Container};

pub const RULE_CENTER: Rule = Rule {
    name: "center",
    position: LineRequirement::StartOfLine,
    try_consume_fn,
};

fn step_expected<'r, 't>(
    parser: &mut Parser<'r, 't>,
    token: Token,
) -> Result<(), ParseError> {
    let current = parser.current().token;
    if current != token {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    parser.step()?;
    Ok(())
}

fn wikidot_self_removing_run_body(parser: &Parser<'_, '_>, from: usize) -> bool {
    let Some(body_source) = parser.full_text().inner().get(from..) else {
        return false;
    };
    let end = body_source.find(['\n', '\r']).unwrap_or(body_source.len());
    matches!(&body_source[..end], "****" | "@@@@" | "____")
}

fn wikidot_leading_padding_only_monospace(parser: &Parser<'_, '_>, start: usize) -> bool {
    let Some(rest) = parser.full_text().inner().get(start..) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix("{{") else {
        return false;
    };
    let padding_len = rest
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    padding_len != 0 && rest[padding_len..].starts_with("}}")
}

fn wikidot_footnote_close_on_center_text_line(parser: &Parser<'_, '_>) -> bool {
    const CLOSE: &str = "[[/footnote]]";

    let source = parser.full_text().inner();
    let Some(rest) = source.get(parser.current().span.start..) else {
        return false;
    };
    let end = rest.find(['\n', '\r']).unwrap_or(rest.len());
    let line = &rest[..end];
    let Some(after_marker) = line.strip_prefix('=') else {
        return false;
    };
    let Some(text) = after_marker
        .strip_prefix(' ')
        .or_else(|| after_marker.strip_prefix('\t'))
    else {
        return false;
    };
    let Some(close) = text.find(CLOSE) else {
        return false;
    };
    text[..close].chars().any(|ch| !ch.is_ascii_whitespace())
        && text[close + CLOSE.len()..]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
}

fn wikidot_vertical_whitespace_before_unlabeled_footnote(
    parser: &Parser<'_, '_>,
) -> bool {
    let source = parser.full_text().inner();
    let mut end = parser.current().span.start;
    let mut saw_control = false;
    while matches!(source.as_bytes().get(end), Some(0x0b | 0x0c)) {
        end += 1;
        saw_control = true;
    }
    saw_control
        && source[end..]
            .get(.."[[footnote]]".len())
            .is_some_and(|head| head.eq_ignore_ascii_case("[[footnote]]"))
}

fn wikidot_opener_ends_line(line: &str, name: &str, scored: bool) -> bool {
    let line = line.trim_end_matches([' ', '\t']);
    let Some(head) = line.strip_suffix("]]") else {
        return false;
    };
    let Some(open) = head.rfind("[[") else {
        return false;
    };
    let inner = &head[open + 2..];
    let name_len = name.len() + usize::from(scored);
    if inner.len() < name_len
        || !inner
            .get(..name.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(name))
    {
        return false;
    }
    if scored && inner.as_bytes().get(name.len()) != Some(&b'_') {
        return false;
    }
    let suffix = &inner[name_len..];
    suffix.is_empty()
        || suffix
            .bytes()
            .next()
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
            && suffix.bytes().any(|byte| !matches!(byte, b' ' | b'\t'))
}

fn wikidot_previous_line_bounds(
    source: &str,
    line_start: usize,
) -> Option<(usize, usize)> {
    if line_start == 0 || source.as_bytes().get(line_start - 1) != Some(&b'\n') {
        return None;
    }
    let mut end = line_start - 1;
    if end > 0 && source.as_bytes().get(end - 1) == Some(&b'\r') {
        end -= 1;
    }
    let start = source[..end].rfind('\n').map_or(0, |newline| newline + 1);
    Some((start, end))
}

fn wikidot_previous_line(source: &str, line_start: usize) -> Option<&str> {
    let (start, end) = wikidot_previous_line_bounds(source, line_start)?;
    Some(&source[start..end])
}

fn wikidot_list_item_scaffold_suppresses_center_line(
    source: &str,
    line_start: usize,
) -> bool {
    let mut cursor = line_start;
    while let Some((start, end)) = wikidot_previous_line_bounds(source, cursor) {
        let line = &source[start..end];
        if line.is_empty() {
            cursor = start;
            continue;
        }
        let trailing_space = matches!(line.as_bytes().last(), Some(b' ' | b'\t'));
        return wikidot_opener_ends_line(line, "li", false) && !trailing_space;
    }
    false
}

fn wikidot_advanced_table_cell_has_blank_line_ahead(source: &str, from: usize) -> bool {
    let bytes = source.as_bytes();
    let mut index = from;
    let mut depth = 0usize;
    while index < bytes.len() {
        if depth == 0 && bytes[index] == b'\n' && bytes.get(index + 1) == Some(&b'\n') {
            return true;
        }
        if bytes[index] == b'[' && bytes.get(index + 1) == Some(&b'[') {
            let rest = &source[index + 2..];
            if let Some(end_offset) = rest.find("]]") {
                let inner = &rest[..end_offset];
                if let Some(close_name) = inner.strip_prefix('/') {
                    let close_name = close_name.trim_end_matches([' ', '\t']);
                    if close_name.eq_ignore_ascii_case("cell")
                        || close_name.eq_ignore_ascii_case("hcell")
                    {
                        if depth == 0 {
                            return false;
                        }
                        depth -= 1;
                        index += 2 + end_offset + 2;
                        continue;
                    }
                } else {
                    let open_name = inner
                        .split(|ch: char| ch.is_ascii_whitespace())
                        .next()
                        .unwrap_or("");
                    if open_name.eq_ignore_ascii_case("cell")
                        || open_name.eq_ignore_ascii_case("hcell")
                    {
                        depth += 1;
                        index += 2 + end_offset + 2;
                        continue;
                    }
                }
            }
        }
        index += 1;
    }
    false
}

fn wikidot_advanced_table_cell_suppresses_center_line(
    source: &str,
    line_start: usize,
) -> bool {
    let immediately_after_opener = source.get(..line_start).is_some_and(|prefix| {
        wikidot_opener_ends_line(prefix, "cell", false)
            || wikidot_opener_ends_line(prefix, "hcell", false)
    }) || wikidot_previous_line(source, line_start)
        .is_some_and(|previous| {
            wikidot_opener_ends_line(previous, "cell", false)
                || wikidot_opener_ends_line(previous, "hcell", false)
        });
    immediately_after_opener
        && !wikidot_advanced_table_cell_has_blank_line_ahead(source, line_start)
}

fn wikidot_center_line_suppressed_after_scaffold(parser: &Parser<'_, '_>) -> bool {
    if !parser.settings().layout.legacy() {
        return false;
    }
    let source = parser.full_text().inner();
    let Some(previous) = wikidot_previous_line(source, parser.current().span.start)
    else {
        return false;
    };
    (parser.wikidot_in_scored_div_direct_body()
        && wikidot_opener_ends_line(previous, "div", true))
        || (parser.wikidot_li_inside_item_body()
            && wikidot_list_item_scaffold_suppresses_center_line(
                source,
                parser.current().span.start,
            ))
}

fn wikidot_center_line_followed_by_list_item_close(
    source: &str,
    line_start: usize,
) -> bool {
    let bytes = source.as_bytes();
    let mut line_end = line_start;
    while line_end < bytes.len() && !matches!(bytes[line_end], b'\r' | b'\n') {
        line_end += 1;
    }
    let mut next = line_end;
    if bytes.get(next) == Some(&b'\r') {
        next += 1;
    }
    if bytes.get(next) == Some(&b'\n') {
        next += 1;
    }
    while matches!(bytes.get(next), Some(b' ' | b'\t')) {
        next += 1;
    }
    source.get(next..).is_some_and(|tail| {
        tail.as_bytes()
            .get(..7)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"[[/li]]"))
    })
}

fn wikidot_center_line_enclosing_div_close<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<usize>
where
    'r: 't,
{
    let line_start = parser.current().span.start;
    let source = parser.full_text().inner();
    let line_end = source[line_start..]
        .find(['\n', '\r'])
        .map_or(source.len(), |offset| line_start + offset);
    if !source[line_start..line_end].contains("[[/") {
        return None;
    }
    let mut scan = parser.clone();
    if scan.current().token == Token::Equals
        && scan.step().is_ok()
        && scan.current().token == Token::Whitespace
    {
        let _ = scan.step();
    }
    while scan.current().span.start < line_end {
        match scan.current().token {
            Token::LineBreak | Token::ParagraphBreak | Token::InputEnd => return None,
            Token::LeftBlockEnd => {
                let closer_byte = scan.current().span.start;
                let mut end_probe = scan.clone();
                if let Ok(raw_name) = end_probe.get_end_block() {
                    let bare = raw_name.strip_suffix('_').unwrap_or(raw_name.as_ref());
                    if (bare.eq_ignore_ascii_case("li")
                        && parser.wikidot_li_inside_item_body())
                        || (bare.eq_ignore_ascii_case("div")
                            && parser.wikidot_in_scored_div_direct_body())
                    {
                        return Some(closer_byte);
                    }
                }
                if let Some(pair) = parser.wikidot_block_pair_at_closer_byte(closer_byte)
                    && pair.kind == WikidotBlockKind::Div
                    && pair.head_byte < line_start
                {
                    return Some(closer_byte);
                }
            }
            _ => {}
        }
        if scan.step().is_err() {
            return None;
        }
    }
    None
}

fn collect_legacy_center_paragraph_before<'r, 't>(
    parser: &mut Parser<'r, 't>,
    close_byte: usize,
) -> ParseResult<'r, 't, Elements<'t>>
where
    'r: 't,
{
    let conditions = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
        ParseCondition::AtSourceByte(close_byte),
    ];
    let cursor = QuoteBodyCursorInstallation::install_for_container(
        parser,
        ContainerType::Paragraph,
    );
    let collected = collect_consume_before(parser, RULE_CENTER, &conditions, &[], None);
    cursor.uninstall(parser);
    let ((mut elements, _), errors, paragraph_safe) = collected?.into();
    crate::delayed::trim_trailing_ascii_space(&mut elements);
    let container =
        Container::new(ContainerType::Paragraph, elements, AttributeMap::new());
    let safe = paragraph_safe && ContainerType::Paragraph.paragraph_safe();
    ok!(safe; Elements::Single(Element::Container(container)), errors)
}

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to create centered container");

    if parser.settings().layout.legacy()
        && ((parser.in_wikidot_advanced_table_cell_body()
            && wikidot_advanced_table_cell_suppresses_center_line(
                parser.full_text().inner(),
                parser.current().span.start,
            ))
            || parser.wikidot_line_follows_explicit_list(parser.current().span.start))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && parser.in_footnote()
        && wikidot_footnote_close_on_center_text_line(parser)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if wikidot_center_line_suppressed_after_scaffold(parser) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let center_line_start = parser.current().span.start;
    let legacy_inline_div_close = (parser.settings().layout.legacy()
        && (parser.in_wikidot_div_body()
            || parser.wikidot_in_scored_div_direct_body()
            || parser.wikidot_li_inside_item_body()))
    .then(|| wikidot_center_line_enclosing_div_close(parser))
    .flatten();

    step_expected(parser, Token::Equals)?;
    step_expected(parser, Token::Whitespace)?;

    if parser.settings().layout.legacy()
        && (parser.current().token == Token::InputEnd
            || wikidot_vertical_whitespace_before_unlabeled_footnote(parser))
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let close = [
        ParseCondition::current(Token::LineBreak),
        ParseCondition::current(Token::ParagraphBreak),
        ParseCondition::current(Token::InputEnd),
    ];
    if parser.settings().layout.legacy() {
        let body_start = parser.current().span.start;
        let empty_center_line = matches!(
            parser.current().token,
            Token::LineBreak | Token::ParagraphBreak
        );
        let collected = match legacy_inline_div_close {
            Some(close_byte) => {
                collect_legacy_center_paragraph_before(parser, close_byte)?
            }
            None => collect_container(
                parser,
                RULE_CENTER,
                ContainerType::Paragraph,
                &close,
                &[],
                None,
            )?,
        };
        let (mut elements, errors, _) = collected.into();
        let Elements::Single(Element::Container(paragraph)) = &mut elements else {
            unreachable!("center rule always creates one container");
        };
        if paragraph.elements().len() == 1
            && matches!(
                paragraph.elements().first(),
                Some(Element::Collapsible { elements, .. }) if elements.is_empty()
            )
        {
            let body = paragraph.elements().to_vec();
            let mut shell_attributes = AttributeMap::new();
            assert!(
                shell_attributes.insert("style", cow!(Alignment::Center.wd_html_style()))
            );
            shell_attributes
                .insert(crate::tree::WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER, cow!(""));
            let shell = Element::Container(Container::new(
                ContainerType::Paragraph,
                Vec::new(),
                shell_attributes,
            ));
            return ok!(false; Elements::Multiple(vec![shell].into_iter().chain(body).collect()), errors);
        }
        if !paragraph.elements().is_empty()
            && paragraph
                .elements()
                .iter()
                .all(|element| matches!(element, Element::Collapsible { .. }))
        {
            let body = paragraph.elements().to_vec();
            return ok!(false; Elements::Multiple(body), errors);
        }
        if parser.wikidot_li_inside_item_body()
            && wikidot_center_line_followed_by_list_item_close(
                parser.full_text().inner(),
                center_line_start,
            )
        {
            let children = paragraph.elements_mut();
            while matches!(children.last(), Some(Element::LineBreak)) {
                children.pop();
            }
        }
        if wikidot_leading_padding_only_monospace(parser, body_start) {
            paragraph.attributes_mut().insert(
                crate::tree::WIKIDOT_CENTER_MONO_LEADING_SPACE_MARKER,
                cow!(""),
            );
        }
        assert!(
            paragraph
                .attributes_mut()
                .insert("style", cow!(Alignment::Center.wd_html_style()))
        );
        if empty_center_line || wikidot_self_removing_run_body(parser, body_start) {
            paragraph
                .attributes_mut()
                .insert(crate::tree::WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER, cow!(""));
        }
        if legacy_inline_div_close.is_some() && parser.wikidot_in_scored_div_direct_body()
        {
            let Elements::Single(element) = elements else {
                unreachable!("center rule always creates one container");
            };
            return ok!(false; Elements::Multiple(vec![element, text!("")]), errors);
        }
        ok!(false; elements, errors)
    } else {
        let ctype = ContainerType::Align(Alignment::Center);
        collect_container(parser, RULE_CENTER, ctype, &close, &[], None)
    }
}

#[cfg(test)]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_center_line_is_a_styled_paragraph() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("= centered");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(html, r#"<p style="text-align: center;">centered</p>"#);
    }

    fn render_wikidot(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_center_line_stays_literal_in_advanced_table_cell() {
        let html = render_wikidot(
            "[[table]]\n[[row]]\n[[cell]]\n= c\n[[/cell]]\n[[/row]]\n[[/table]]",
        );
        assert_eq!(html, "<table>\n<tr>\n<td>= c</td>\n</tr>\n</table>");
    }

    #[test]
    fn wikidot_center_line_ownership_after_explicit_list_respects_blank_line() {
        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n= c");
        assert_eq!(html, "<ul>\n<li>a</li>\n</ul>\n= c");

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n= c");
        assert_eq!(
            html,
            "<ul>\n<li>a</li>\n</ul><p style=\"text-align: center;\">c</p>"
        );

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n= h =");
        assert_eq!(
            html,
            "<ul>\n<li>a</li>\n</ul><p style=\"text-align: center;\">h =</p>"
        );

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\n=c");
        assert_eq!(html, "<ul>\n<li>a</li>\n</ul><br />\n=c");

        let html = render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n\nplain");
        assert_eq!(html, "<ul>\n<li>a</li>\n</ul><br />\nplain");
    }

    #[test]
    fn wikidot_scored_div_suppresses_immediate_center_line() {
        assert_eq!(
            render_wikidot("[[div_]] \n= hello\n[[/div]]"),
            "<div>= hello</div>"
        );
        assert_eq!(
            render_wikidot("[[div_]]\t\n= hello\n[[/div]]"),
            "<div>= hello</div>"
        );
    }

    #[test]
    fn wikidot_list_item_center_line_matches_live_blank_line_split() {
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]] \n= hello\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>\n<p style=\"text-align: center;\">hello</p>\n</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]\n\n= hello\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>= hello<br /></li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_list_item_without_trailing_space_suppresses_immediate_center_line() {
        assert_eq!(
            render_wikidot("[[ul]]\n[[li]]\n= hello\n[[/li]]\n[[/ul]]"),
            "<ul>\n<li>= hello<br /></li>\n</ul><br />\n",
        );
    }

    #[test]
    fn wikidot_scored_div_center_line_owns_inline_close() {
        assert_eq!(
            render_wikidot("[[div_]]\nfirst\n= alpha [[/div]]\ntrailing"),
            "<div>first\n<p style=\"text-align: center;\">alpha</p>\n</div>\n<p>trailing</p>",
        );
    }

    #[test]
    fn wikidot_center_line_inline_div_close_across_glued_and_nested_tokens() {
        let glued = render_wikidot(
            "[[div class=\"nav\"]]\n= alpha [[/div]]\n\n\n[[div class=\"next\"]]\nbody\n[[/div]]\n",
        );
        assert_eq!(
            glued,
            "<div class=\"nav\"><p style=\"text-align: center;\">alpha</p></div>\n\n<div class=\"next\"><p>body</p></div>"
        );

        let with_footnote = render_wikidot(
            "[[div class=\"a\"]]\n= alpha[[footnote]]fn[[/footnote]] [[/div]]\n\n[[div class=\"b\"]]\nbody\n[[/div]]\n",
        );
        assert!(!with_footnote.contains("[[/div]]"), "{with_footnote}");
        assert!(
            with_footnote.contains("<div class=\"b\"><p>body</p></div>"),
            "{with_footnote}"
        );

        let nested = render_wikidot(
            "[[div class=\"a\"]]\n[[div class=\"b\"]]\n= alpha [[/div]][[/div]]\nafter\n",
        );
        assert_eq!(
            nested,
            "<div class=\"a\"><div class=\"b\"><p style=\"text-align: center;\">alpha</p></div></div><br />\nafter"
        );

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut unowned_text =
            "= alpha [[/div]]\n\n[[div class=\"b\"]]\nbody\n[[/div]]\n".to_owned();
        crate::preprocess_for_layout(&mut unowned_text, Layout::Wikidot);
        let tokenization = crate::tokenize(&unowned_text);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let unowned = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!errors.is_empty());
        assert!(unowned.contains("[[/div]]"), "{unowned}");
    }
}
