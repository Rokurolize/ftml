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
use crate::parsing::rule::impls::block::BlockBodyStart;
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
    if prefix.is_empty()
        || (prefix.starts_with('>')
            && prefix
                .bytes()
                .all(|byte| matches!(byte, b'>' | b' ' | b'\t')))
    {
        return true;
    }
    let trimmed = prefix.trim_end_matches([' ', '\t']);
    trimmed
        .get(trimmed.len().saturating_sub("[[/math]]".len())..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case("[[/math]]"))
        || (trimmed.starts_with("[[footnoteblock")
            && trimmed
                .strip_suffix("]]")
                .is_some_and(|inner| !inner.contains("]]")))
}

fn wikidot_toc_greedy_head_end(parser: &Parser<'_, '_>) -> Option<usize> {
    let source = parser.full_text().inner();
    let start = parser.current().span.start;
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
        && parser.full_text().inner()[probe.current().span.start..]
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
        if source[opener_start..parser.current().span.start]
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
        while parser.current().span.start < end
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
    let element = Element::TableOfContents { align, attributes };
    if parser.settings().layout.legacy()
        && let Some(clear_float) = legacy_toc_suffix_clear_float(parser)
    {
        return ok!(vec![element, clear_float]);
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
    let line_end = source[token.span.end..]
        .find(['\r', '\n'])
        .map_or(source.len(), |offset| token.span.end + offset);
    if token.span.end != line_end {
        return None;
    }
    parser.step().ok()?;
    Some(Element::ClearFloat(clear_float))
}

#[cfg(test)]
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
            let [Element::TableOfContents { attributes, .. }] = tree.elements.as_slice()
            else {
                panic!("expected one table of contents for {source:?}");
            };

            assert_eq!(
                attributes.get().get("title").map(|value| value.as_ref()),
                expected_title,
                "{source}",
            );
        }
    }

    #[test]
    fn table_of_contents_block_parses_float_alignment_and_attributes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(r#"[[f>toc id="contents"]]"#);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        let [Element::TableOfContents { align, attributes }] = tree.elements.as_slice()
        else {
            panic!("expected one table of contents, got {:?}", tree.elements);
        };

        assert_eq!(*align, Some(Alignment::Right));
        assert_eq!(
            attributes.get().get("id").map(|value| value.as_ref()),
            Some("u-contents")
        );
    }
}
