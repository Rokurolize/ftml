/*
 * parsing/rule/impls/block/blocks/toc.rs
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

use super::BLOCK_FOOTNOTE;
use super::prelude::*;
use crate::parsing::rule::impls::block::{
    BlockBodyStart, rule::wikidot_only_comments_precede,
};
use crate::tree::{ClearFloat, FloatAlignment};

pub const BLOCK_TABLE_OF_CONTENTS: BlockRule = BlockRule {
    kind: BlockKind::TableOfContents,
    name: "block-toc",
    accepts_names: &["toc", "f<toc", "f>toc"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn,
};

fn wikidot_toc_opener_line_start(source: &str, opener_start: usize) -> bool {
    let line_start = source[..opener_start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let prefix = &source[line_start..opener_start];
    if wikidot_only_comments_precede(prefix)
        || (prefix.starts_with('>')
            && prefix
                .bytes()
                .all(|byte| matches!(byte, b'>' | b' ' | b'\t')))
    {
        return true;
    }
    let trimmed = prefix.trim_end_matches([' ', '\t']);
    (prefix.len() == trimmed.len() + 1
        && trimmed
            .get(trimmed.len().saturating_sub("[[/math]]".len())..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/math]]")))
        || prefix
            .strip_suffix("]]")
            .and_then(|before_close| before_close.rfind("[["))
            .is_some_and(|open_pos| {
                let head = prefix.get(open_pos + 2..prefix.len() - 2).unwrap_or("");
                !head.contains("]]")
                    && head
                        .get(.."footnoteblock".len())
                        .is_some_and(|name| name.eq_ignore_ascii_case("footnoteblock"))
                    && head
                        .as_bytes()
                        .get("footnoteblock".len())
                        .is_none_or(|byte| matches!(byte, b' ' | b'\t'))
            })
}

fn wikidot_toc_greedy_head_end(parser: &Parser<'_, '_>) -> Option<usize> {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let line = &source[start..];
    let line_end = line.find(['\r', '\n']).unwrap_or(line.len());
    let slice = &line[..line_end];
    let mut search_end = slice.len();
    while let Some(offset) = slice[..search_end].rfind("]]") {
        let abs_close = start + offset;
        if !wikidot_toc_close_belongs_to_earlier_construct(source, start, abs_close) {
            return Some(abs_close + 2);
        }
        search_end = offset;
    }
    None
}

fn wikidot_toc_close_belongs_to_earlier_construct(
    source: &str,
    line_start: usize,
    close_pos: usize,
) -> bool {
    let Some(rel_open) = source[line_start..close_pos].rfind("[[") else {
        return false;
    };
    let open_pos = line_start + rel_open;
    let inner = &source[open_pos + 2..close_pos];
    if inner.contains("]]") {
        return false;
    }
    if let Some(after_eref) = inner.strip_prefix("eref")
        && after_eref.starts_with([' ', '\t'])
        && !after_eref.trim().is_empty()
    {
        return true;
    }
    let user = inner.strip_prefix('*').unwrap_or(inner);
    if user
        .get(..5)
        .is_some_and(|name| name.eq_ignore_ascii_case("user "))
        && !user[5..].is_empty()
        && !user.contains(']')
    {
        return true;
    }
    if inner == "footnote" && source[close_pos + 2..].contains("[[/footnote]]") {
        return true;
    }
    if inner == "/footnote" && source[line_start..open_pos].contains("[[footnote]]") {
        return true;
    }
    false
}

fn wikidot_toc_head_has_space_after_name(
    source: &str,
    opener_start: usize,
    name: &str,
) -> bool {
    source
        .as_bytes()
        .get(opener_start + 2 + name.len())
        .is_some_and(|byte| *byte == b' ')
}

fn wikidot_toc_tail_begins_bare_footnote<'r: 't, 't>(parser: &Parser<'r, 't>) -> bool {
    if parser.current().token != Token::LeftBlock {
        return false;
    }
    let mut probe = parser.clone();
    let Ok(crate::parsing::rule::impls::block::BlockHeadName { name, in_head, .. }) =
        probe.get_block_name(false)
    else {
        return false;
    };
    name == "footnote"
        && probe.get_head_none(&BLOCK_FOOTNOTE, in_head).is_ok()
        && parser.full_text().inner()[probe.current().span_start()..]
            .contains("[[/footnote]]")
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing table-of-contents block (name '{name}', in-head {in_head})");
    parser.check_page_syntax()?;
    if parser.wikidot_footnote_zone_blocks(opener_start) {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    if parser.settings().layout.legacy() {
        let source = parser.full_text().inner();
        if source[opener_start..parser.current().span_start()]
            .bytes()
            .any(|byte| matches!(byte, b'\n' | b'\r'))
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
    }
    assert!(!flag_star, "Table of Contents doesn't allow star flag");
    assert!(!flag_score, "Table of Contents doesn't allow score flag");
    assert_block_name(&BLOCK_TABLE_OF_CONTENTS, name);
    if parser.settings().layout.legacy() && !matches!(name, "toc" | "f<toc" | "f>toc") {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    if parser.settings().layout.legacy()
        && !wikidot_toc_opener_line_start(parser.full_text().inner(), opener_start)
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let (arguments, body_start) =
        parser.get_head_map_with_body_start_wikidot(&BLOCK_TABLE_OF_CONTENTS, in_head)?;
    if parser.settings().layout.legacy()
        && wikidot_toc_head_has_space_after_name(
            parser.full_text().inner(),
            opener_start,
            name,
        )
        && body_start == BlockBodyStart::Inline
        && let Some(end) = wikidot_toc_greedy_head_end(parser)
    {
        while parser.current().span_start() < end
            && !matches!(
                parser.current().token,
                Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
            )
            && !wikidot_toc_tail_begins_bare_footnote(parser)
        {
            parser.step()?;
        }
    }
    let attributes = arguments.to_attribute_map(parser.settings());
    let align = FloatAlignment::parse(name).map(|float| float.align);
    let element = Element::TableOfContents {
        align,
        attributes,
        wikidot_label_spans: Box::new(Vec::new()),
    };
    if parser.settings().layout.legacy()
        && let Some(clear_float) = legacy_toc_suffix_clear_float(parser)
    {
        return ok!(vec![element, clear_float]);
    }
    if parser.settings().layout.legacy()
        && crate::parsing::collect::is_table_column_token(parser.current().token)
        && parser.full_text().inner()[..parser.current().span_start()].ends_with("]]")
    {
        let mut table_probe = parser.clone();
        if let Ok(table) = (crate::parsing::rule::impls::table::RULE_TABLE.try_consume_fn)(
            &mut table_probe,
        ) {
            parser.update(&table_probe);
            let mut items = vec![element];
            items.extend(table.item);
            return Ok(ParseSuccess::new(
                Elements::Multiple(items),
                table.errors,
                false,
            ));
        }
    }
    success_elements_with_paragraph_safety(false, element, Vec::new())
}

fn legacy_toc_suffix_clear_float<'t>(parser: &mut Parser<'_, 't>) -> Option<Element<'t>> {
    let token = parser.current();
    let clear_float = match token.token {
        Token::ClearFloatBoth => ClearFloat::Both,
        Token::ClearFloatLeft => ClearFloat::Left,
        Token::ClearFloatRight => ClearFloat::Right,
        _ => return None,
    };
    let source = parser.full_text().inner();
    if !source[..token.span_start()].ends_with("]]") {
        return None;
    }
    let line_end = source[token.span_end()..]
        .find(['\r', '\n'])
        .map_or(source.len(), |offset| token.span_end() + offset);
    if token.span_end() != line_end {
        return None;
    }
    parser.step().ok()?;
    Some(Element::ClearFloat(clear_float))
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::Alignment;

    fn render(source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{source}: {errors:?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn attributed_toc_keeps_trailing_prose() {
        let html = render(r#"[[toc title="x"]] trailing"#);
        assert!(html.contains("<p>trailing</p>"), "{html}");

        let html = render(r#"[[toc title="x"]] trailing ]] more"#);
        assert!(!html.contains("trailing"), "{html}");
        assert!(html.contains("<p>more</p>"), "{html}");

        let html = render("[[toc x]]y[[/toc]]");
        assert!(!html.contains("<p>y"), "{html}");
    }

    #[test]
    fn toc_labels_resolve_equation_and_bibliography_references() {
        let html = render("+ A [[eref e]] B\n\n[[math e]]\nx\n[[/math]]\n\n[[toc]]");
        assert!(html.contains(">A 1 B</a>"), "{html}");

        let html = render(
            "+ A ((bibcite b)) B\n\n[[bibliography]]\n: b : Bee.\n[[/bibliography]]\n\n[[toc]]",
        );
        assert!(html.contains(">A 1 B</a>"), "{html}");
    }

    #[test]
    fn table_of_contents_block_carries_title_attribute() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected_title) in [
            (r#"[[toc title="Contents"]]"#, Some("Contents")),
            (r#"[[toc title=""]]"#, Some("")),
            ("[[toc]]", None),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{source}: {errors:?}");
            assert_eq!(tree.elements.len(), 1);
            assert!(matches!(
                &tree.elements[0],
                Element::TableOfContents { attributes, .. }
                    if attributes.get().get("title").map(|value| value.as_ref())
                        == expected_title
            ));
        }
    }

    #[test]
    fn table_of_contents_block_parses_float_alignment_and_attributes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(r#"[[f>toc id="contents"]]"#);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(tree.elements.len(), 1);
        assert!(matches!(
            &tree.elements[0],
            Element::TableOfContents { align, attributes, .. }
                if *align == Some(Alignment::Right)
                    && attributes.get().get("id").map(|value| value.as_ref())
                        == Some("u-contents")
        ));
    }

    #[test]
    fn wikidot_toc_suffix_table_and_unclosed_math_guard() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |input: &str| {
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, settings.layout);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::html::HtmlRender
                .render(&tree, &page_info, &settings)
                .body
        };
        let adjacent = render("[[f<toc]]||~ h || c ||");
        assert!(
            adjacent.contains("id=\"toc\"") && adjacent.contains("<th>h</th>"),
            "adjacent simple table after toc should parse: {adjacent}"
        );
        let spaced = render("[[toc]] || a || b ||");
        assert!(
            spaced.contains("id=\"toc\"") && spaced.contains("<p>|| a || b ||</p>"),
            "spaced simple table after toc must remain literal: {spaced}"
        );
        let unclosed_math = render("[[math eq1]]\nx=1\n[[/math]]\\\n[[toc]]");
        assert!(
            !unclosed_math.contains("id=\"toc\"")
                && unclosed_math.contains("[[/math]][[toc]]"),
            "toc fused to unclosed math closer must remain literal: {unclosed_math}"
        );
        let spaced_cf = render("[[toc]]  ~~~~");
        assert!(
            spaced_cf.contains("<p>~~~~</p>") && !spaced_cf.contains("clear:both"),
            "spaced clear-float after toc must stay literal: {spaced_cf}"
        );
        let tight_cf = render("[[toc]]~~~~");
        assert!(
            tight_cf.contains("clear:both"),
            "adjacent clear-float after toc still clears: {tight_cf}"
        );
        let math_two_spaces = render("[[math]]\na + b\n[[/math]]  [[toc]]");
        assert!(
            !math_two_spaces.contains("id=\"toc\"")
                && math_two_spaces.contains("<p>[[toc]]</p>"),
            "two spaces after [[/math]] must keep [[toc]] literal: {math_two_spaces}"
        );
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_toc_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn toc_opener_line_and_greedy_head_edges() {
        assert!(!wikidot_toc_opener_line_start(
            "[[footnoteblock)]] [[toc]]",
            22
        ));
        assert!(wikidot_toc_opener_line_start(
            "[[footnoteblock ]][[toc]]",
            18
        ));
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[toc]]~~~~<",
            "[[toc]]~~~~>",
            "[[toc]]||",
            "[[toc]]||a||b||",
            "[[footnoteblock ]][[toc]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings);
        }
        assert!(wikidot_toc_opener_line_start("> [[toc]]", 2));
        assert!(wikidot_toc_opener_line_start(
            "[[math]]x[[/math]] [[toc]]",
            19
        ));
        assert!(!wikidot_toc_opener_line_start("x [[toc]]", 2));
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
    fn toc_suffix_table_multiple_elements_and_error_path() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[toc]]||[[note]]\nx\n[[/note]]||",
            "[[toc]]|| [[collapsible]]\nx\n[[/collapsible]] ||",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < 7 {
                parser.step().unwrap();
            }
            let result = (crate::parsing::rule::impls::table::RULE_TABLE.try_consume_fn)(
                &mut parser,
            );
            assert!(result.is_ok(), "{source}");
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }

        let source = "[[toc]]||";
        let tokenization = crate::tokenize(source);
        let tokens: Vec<_> = tokenization
            .tokens()
            .iter()
            .filter(|token| token.token != Token::InputEnd)
            .cloned()
            .collect();
        let custom = tokenization.with_tokens(tokens);
        let mut parser = Parser::new(&custom, &page_info, &settings);
        while parser.current().span_start() < 5 {
            parser.step().unwrap();
        }
        let _ = parse_fn(&mut parser, "toc", 0, false, false, false);
    }
}

#[cfg(test)]
mod targeted_batch5_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::AcceptsPartial;

    #[test]
    fn toc_suffix_table_literal_error_falls_back_to_toc() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}li]]||";
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().span_start() < 4 {
            parser.step().unwrap();
        }
        parser.set_accepts_partial(AcceptsPartial::ListItem);
        assert!(parse_fn(&mut parser, "toc", 0, false, false, true).is_ok());
    }
}
