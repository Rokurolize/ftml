/*
 * parsing/rule/impls/block/blocks/module/modules/css.rs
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
use crate::parsing::rule::impls::block::parser::{
    WikidotNestedModuleKind, classify_wikidot_nested_module,
    wikidot_has_later_line_start_module_closer,
};

pub const MODULE_CSS: ModuleRule = ModuleRule {
    name: "module-css",
    accepts_names: &["CSS", "SCSS"],
    parse_fn: parse_with_wikidot_boundary,
    reads_body: true,
    owns_opener_line: true,
};

pub(in super::super) fn wikidot_css_output<'t>(
    css: std::borrow::Cow<'t, str>,
    arguments: Arguments<'t>,
    is_scss: bool,
) -> ModuleParseOutput<'t> {
    css_module_output(css, arguments, is_scss)
}

fn css_module_output<'t>(
    css: std::borrow::Cow<'t, str>,
    arguments: Arguments<'t>,
    is_scss: bool,
) -> ModuleParseOutput<'t> {
    ModuleParseOutput::Module(Module::Css {
        arguments: arguments.into_raw_vec(),
        body: css,
        is_scss,
    })
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &'t str,
    arguments: Arguments<'t>,
) -> ParseResult<'r, 't, ModuleParseOutput<'t>> {
    debug!("Parsing categories module");
    assert_module_name(&MODULE_CSS, name);

    if parser.settings().layout.legacy() && parser.current().token == Token::InputEnd {
        return ok!(false; ModuleParseOutput::None);
    }
    if !parser.settings().layout.legacy() {
        if let Some(element) = take_css_through_quoted_closer(
            parser,
            &arguments,
            name.eq_ignore_ascii_case("SCSS"),
        )? {
            return success_value(element.into(), Vec::new(), false);
        }
        let css = parser.get_body_text(&BLOCK_MODULE)?;
        return success_value(
            css_module_output(css, arguments, name.eq_ignore_ascii_case("SCSS")),
            Vec::new(),
            false,
        );
    }
    let css = get_css_body_text(parser)?;
    success_value(
        css_module_output(css, arguments, name.eq_ignore_ascii_case("SCSS")),
        Vec::new(),
        false,
    )
}

fn parse_with_wikidot_boundary<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &'t str,
    arguments: Arguments<'t>,
    opener_start: usize,
) -> ParseResult<'r, 't, ModuleParseOutput<'t>> {
    assert_module_name(&MODULE_CSS, name);
    let is_scss = name.eq_ignore_ascii_case("SCSS");

    if parser.settings().layout.legacy() {
        if parser.take_wikidot_module_empty_body() {
            if parser.current().token == Token::InputEnd {
                return ok!(false; ModuleParseOutput::None);
            }
            parser.mark_wikidot_module_line_vanished();
            return ok!(false; ModuleParseOutput::Element(text!("")));
        }
        if parser.current().token == Token::InputEnd {
            return parse_fn(parser, name, arguments);
        }
        if !wikidot_css_body_starts_on_new_line(parser) {
            let source = parser.full_text().inner();
            let opener_end = parser.current().span_start();
            return success_value(
                ModuleParseOutput::Element(text!(&source[opener_start..opener_end])),
                Vec::new(),
                true,
            );
        }

        let body_start = parser.current().span_start();
        let source = parser.full_text().inner();
        let mut body_probe = wikidot_css_body_probe(parser);
        match body_probe.get_body_text(&BLOCK_MODULE) {
            Ok(body) => {
                if body.chars().all(char::is_whitespace) {
                    if body.is_empty() {
                        let mut next_probe = parser.clone();
                        if let Ok(css) = get_css_body_text_after_skipping_end_blocks(
                            &mut next_probe,
                            1,
                        ) && wikidot_module_head_offsets(&css).is_empty()
                        {
                            parser.update(&next_probe);
                            return success_value(
                                css_module_output(css, arguments, is_scss),
                                Vec::new(),
                                false,
                            );
                        }
                    }
                    parser.mark_wikidot_module_line_vanished();
                    let _ = get_css_body_text(parser)?;
                    let owner_end = parser.current().span_start();
                    let closer = wikidot_css_closer(source, body_start, owner_end)
                        .expect("empty closed CSS body has a module closer");
                    return success_value(
                        ModuleParseOutput::Element(text!(closer)),
                        Vec::new(),
                        true,
                    );
                }

                if !wikidot_module_head_offsets(&body).is_empty() {
                    match classify_wikidot_nested_module(&body) {
                        WikidotNestedModuleKind::None
                        | WikidotNestedModuleKind::EmptyInnerWhitespace => {}
                        WikidotNestedModuleKind::EmptyInnerZeroBytes
                            if !wikidot_has_later_line_start_module_closer(
                                &body_probe,
                            ) => {}
                        WikidotNestedModuleKind::EmptyInnerZeroBytes => {
                            return ok!(false; ModuleParseOutput::None);
                        }
                        WikidotNestedModuleKind::NonEmptyInner => {
                            match wikidot_css_module_boundary(parser) {
                                Some(CssModuleBoundary::Unclosed) => {
                                    return ok!(false; ModuleParseOutput::None);
                                }
                                Some(CssModuleBoundary::Closed { nested_end_blocks }) => {
                                    let css =
                                        get_css_body_text_after_skipping_end_blocks(
                                            parser,
                                            nested_end_blocks,
                                        )?;
                                    return success_value(
                                        css_module_output(css, arguments, is_scss),
                                        Vec::new(),
                                        false,
                                    );
                                }
                                None => unreachable!("nested CSS module has boundary"),
                            }
                        }
                    }
                }
            }
            Err(error) if error.kind() == ParseErrorKind::EndOfInput => {
                return ok!(false; ModuleParseOutput::Element(text!("")));
            }
            Err(_) => {}
        }
    }

    parse_fn(parser, name, arguments)
}

fn get_css_body_text<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> Result<std::borrow::Cow<'t, str>, ParseError> {
    if !parser.settings().layout.legacy() {
        return parser.get_body_text(&BLOCK_MODULE);
    }
    let mut probe = wikidot_css_body_probe(parser);
    let css = probe.get_body_text(&BLOCK_MODULE);
    parser.update(&probe);
    css
}

fn get_css_body_text_after_skipping_end_blocks<'r, 't>(
    parser: &mut Parser<'r, 't>,
    end_blocks_to_skip: usize,
) -> Result<std::borrow::Cow<'t, str>, ParseError> {
    if !parser.settings().layout.legacy() {
        return parser
            .get_body_text_after_skipping_end_blocks(&BLOCK_MODULE, end_blocks_to_skip);
    }
    let mut probe = wikidot_css_body_probe(parser);
    let css =
        probe.get_body_text_after_skipping_end_blocks(&BLOCK_MODULE, end_blocks_to_skip);
    parser.update(&probe);
    css
}

fn take_css_through_quoted_closer<'r, 't>(
    parser: &mut Parser<'r, 't>,
    arguments: &Arguments<'t>,
    is_scss: bool,
) -> Result<Option<Element<'t>>, ParseError> {
    let body_start = parser.current().span_start();
    let source = parser.full_text().inner();
    let Some(closer) = wikidot_css_closer_after_quoted_module(source, body_start) else {
        return Ok(None);
    };
    let mut css_end = closer.start;
    if css_end > body_start && source.as_bytes()[css_end - 1] == b'\n' {
        css_end -= 1;
        if css_end > body_start && source.as_bytes()[css_end - 1] == b'\r' {
            css_end -= 1;
        }
    }
    while parser.current().span_start() < closer.end {
        parser.step()?;
    }
    Ok(Some(Element::Module(Box::new(Module::Css {
        arguments: arguments.clone().into_raw_vec(),
        body: std::borrow::Cow::Borrowed(&source[body_start..css_end]),
        is_scss,
    }))))
}

struct CssModuleCloser {
    start: usize,
    end: usize,
}

fn wikidot_css_closer_after_quoted_module(
    source: &str,
    body_start: usize,
) -> Option<CssModuleCloser> {
    let bytes = source.as_bytes();
    let mut index = body_start;
    let mut quote = None;
    let mut saw_quoted_closer = false;
    while index < bytes.len() {
        if let Some(open) = quote {
            if bytes[index] == b'\\' && index + 1 < bytes.len() {
                index += 2;
                continue;
            }
            if let Some(closer) = css_module_closer_at(bytes, index) {
                saw_quoted_closer = true;
                index = closer.end;
                continue;
            }
            if bytes[index] == open {
                quote = None;
            }
            index += 1;
            continue;
        }
        if bytes[index] == b'"' || bytes[index] == b'\'' {
            quote = Some(bytes[index]);
            index += 1;
            continue;
        }
        if let Some(closer) = css_module_closer_at(bytes, index) {
            if saw_quoted_closer {
                return Some(closer);
            }
            return None;
        }
        index += 1;
    }
    None
}

fn css_module_closer_at(bytes: &[u8], index: usize) -> Option<CssModuleCloser> {
    let tail = bytes.get(index..)?;
    if !tail.starts_with(b"[[/") {
        return None;
    }
    let mut cursor = 3;
    while matches!(tail.get(cursor), Some(b' ' | b'\t')) {
        cursor += 1;
    }
    let name = tail.get(cursor..cursor + "module".len())?;
    if !name.eq_ignore_ascii_case(b"module") {
        return None;
    }
    cursor += "module".len();
    if tail.get(cursor..cursor + 2) == Some(b"]]".as_slice()) {
        return Some(CssModuleCloser {
            start: index,
            end: index + cursor + 2,
        });
    }
    if matches!(tail.get(cursor), Some(b' ' | b'\t')) {
        let close = tail[cursor..].windows(2).position(|pair| pair == b"]]")?;
        return Some(CssModuleCloser {
            start: index,
            end: index + cursor + close + 2,
        });
    }
    None
}

fn wikidot_css_body_probe<'r, 't>(parser: &Parser<'r, 't>) -> Parser<'r, 't> {
    let mut probe = parser.clone();
    probe.module_line_start_closer = true;
    probe
}

fn wikidot_css_closer(source: &str, body_start: usize, owner_end: usize) -> Option<&str> {
    let body = &source[body_start..owner_end];
    let mut cursor = 0;
    while let Some(relative_start) = body[cursor..].find("[[/") {
        let closer_start = cursor + relative_start;
        let tail = &body[closer_start + 3..];
        let tail = tail.trim_start_matches([' ', '\t']);
        let name = tail.get(.."module".len())?;
        if name.eq_ignore_ascii_case("module") {
            let after_name = &tail["module".len()..];
            if after_name.starts_with("]]") || after_name.starts_with([' ', '\t']) {
                let close = body[closer_start..].find("]]")?;
                return source.get(
                    body_start + closer_start..body_start + closer_start + close + 2,
                );
            }
        }
        cursor = closer_start + 3;
    }
    None
}

fn wikidot_css_body_starts_on_new_line(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let source_before_body = &source[..parser.current().span_start()];
    let Some(opener_close) = source_before_body.rfind("]]") else {
        return false;
    };
    source[opener_close + 2..]
        .trim_start_matches([' ', '\t', '\u{a0}'])
        .starts_with(['\r', '\n'])
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CssModuleBoundary {
    Unclosed,
    Closed { nested_end_blocks: usize },
}

fn wikidot_css_module_boundary<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<CssModuleBoundary> {
    let mut body_probe = wikidot_css_body_probe(parser);
    let mut scan = CssModuleScan::new();

    loop {
        match scan.advance(&mut body_probe) {
            CssModuleStep::Continue => {}
            CssModuleStep::Boundary(boundary) => return boundary,
        }
    }
}

struct CssModuleScan {
    first: bool,
    open_modules: usize,
    nested_end_blocks: usize,
}

impl CssModuleScan {
    fn new() -> Self {
        CssModuleScan {
            first: true,
            open_modules: 0,
            nested_end_blocks: 0,
        }
    }
}

enum CssModuleStep {
    Continue,
    Boundary(Option<CssModuleBoundary>),
}

impl CssModuleScan {
    fn advance<'r, 't>(&mut self, body_probe: &mut Parser<'r, 't>) -> CssModuleStep {
        if self.nested_end_blocks > 0
            && self.open_modules == 0
            && wikidot_parser_starts_module(body_probe, "css")
        {
            return CssModuleStep::Boundary(Some(CssModuleBoundary::Unclosed));
        }

        if wikidot_parser_starts_any_module(body_probe) {
            self.open_modules += 1;
        }

        if body_probe.consume_body_end_block(self.first, &BLOCK_MODULE) {
            if self.open_modules > 0 {
                self.open_modules -= 1;
                self.nested_end_blocks += 1;
                self.first = false;
                return CssModuleStep::Continue;
            }
            return CssModuleStep::Boundary(Some(CssModuleBoundary::Closed {
                nested_end_blocks: self.nested_end_blocks,
            }));
        }

        if body_probe.step().is_err() {
            return CssModuleStep::Boundary(
                (self.nested_end_blocks > 0).then_some(CssModuleBoundary::Unclosed),
            );
        }
        self.first = false;
        CssModuleStep::Continue
    }
}

fn wikidot_parser_starts_module(parser: &Parser<'_, '_>, module_name: &str) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    if start > 0 && !source[..start].ends_with('\n') {
        return false;
    }
    let line = source[start..]
        .split_once('\n')
        .map_or(&source[start..], |(line, _)| line);
    wikidot_line_starts_module(line, module_name)
}

fn wikidot_parser_starts_any_module(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    if start > 0 && !source[..start].ends_with('\n') {
        return false;
    }
    let line = source[start..]
        .split_once('\n')
        .map_or(&source[start..], |(line, _)| line);
    wikidot_line_starts_any_module(line)
}

fn wikidot_module_head_offsets(body: &str) -> Vec<usize> {
    let mut offset = 0;
    let mut offsets = Vec::new();

    for line in body.split_inclusive('\n') {
        if wikidot_line_starts_any_module(line) {
            offsets.push(offset);
        }
        offset += line.len();
    }

    offsets
}

fn wikidot_line_starts_module(line: &str, module_name: &str) -> bool {
    let Some(head) = line.get(.."[[module".len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("[[module") {
        return false;
    }
    let head = &line["[[module".len()..];
    if !head.starts_with([' ', '\t']) {
        return false;
    }
    let head = head.trim_start_matches([' ', '\t']);
    let Some(name) = head.get(..module_name.len()) else {
        return false;
    };
    if !name.eq_ignore_ascii_case(module_name) {
        return false;
    }
    let rest = &head[module_name.len()..];
    rest.starts_with([']', ' ', '\t'])
}

fn wikidot_line_starts_any_module(line: &str) -> bool {
    let Some(head) = line.get(.."[[module".len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("[[module") {
        return false;
    }
    let head = &line["[[module".len()..];
    if !head.starts_with([' ', '\t']) {
        return false;
    }
    let head = head.trim_start_matches([' ', '\t']);
    let name_len = head
        .bytes()
        .take_while(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/')
        })
        .count();
    if name_len == 0 {
        return false;
    }
    head[name_len..].starts_with([']', ' ', '\t'])
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::{html::HtmlRender, text::TextRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn css_module_closer_inside_a_string_stays_in_the_style() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization =
            crate::tokenize("[[module CSS]]\n.a{content:\"[[/module]]\"}\n[[/module]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert!(matches!(
            tree.elements.as_slice(),
            [Element::Module(module)]
                if matches!(module.as_ref(), Module::Css { body, is_scss: false, .. }
                    if body == ".a{content:\"[[/module]]\"}")
        ));
        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert_eq!(output.body, "");
    }

    #[test]
    fn css_module_body_stays_raw_and_disable_argument_is_ignored() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize(
            "[[module CSS show=\"head\" disable=\"true\"]]\n.raw { --literal: \"[[*bold]] [[span]]\"; }\n[[/module]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:?}");
        assert!(matches!(
            tree.elements.as_slice(),
            [Element::Module(module)]
                if matches!(module.as_ref(), Module::Css { body, arguments, .. }
                    if body == ".raw { --literal: \"[[*bold]] [[span]]\"; }"
                        && arguments.len() == 2)
        ));

        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert_eq!(output.body, "");
        assert_eq!(
            output.styles,
            vec![".raw{--literal:\"[[*bold]] [[span]]\"}".to_owned()],
        );
    }

    #[test]
    fn repeated_css_module_body_renders_like_independent_modules() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let module = "[[module CSS]]\n.same { color: red; }\n[[/module]]";
        let repeated_source = format!("{module}\n{module}");

        let tokenization = crate::tokenize(&repeated_source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        let repeated = HtmlRender.render(&tree, &page_info, &settings);

        let tokenization = crate::tokenize(module);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        let independent = HtmlRender.render(&tree, &page_info, &settings);

        assert_eq!(repeated.body, independent.body);
        assert_eq!(
            repeated.styles,
            vec![independent.styles[0].clone(), independent.styles[0].clone()],
        );
    }

    #[test]
    fn wikidot_unclosed_empty_css_module_is_not_displayed() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[module CSS]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(tree.elements.is_empty());
        assert!(output.body.is_empty());
        assert!(output.styles.is_empty());
    }

    #[test]
    fn wikidot_unclosed_css_module_does_not_consume_following_blocks() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(concat!(
            "[[module CSS]]\n\n",
            "[[module ListPages name=\"=\"]]\n",
            "%%title%%\n",
            "[[/module]]",
        ));
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            tree.elements,
            vec![Element::Module(Box::new(crate::tree::Module::ListPages {
                arguments: vec![crate::tree::RawModuleArgument {
                    name: cow!("name"),
                    value: cow!("="),
                }],
                body: cow!("%%title%%"),
                legacy_tail: cow!(""),
            }))],
        );
        assert!(output.styles.is_empty());
    }

    #[test]
    fn wikidot_unclosed_css_yields_to_list_pages_after_a_css_comment_open() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(concat!(
            "[[module CSS]]\n",
            "/*\n",
            "[[module ListPages name=\"=\"]]\n",
            "*/\n",
            "[[/module]]",
        ));
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(tree.elements.iter().any(|element| {
            matches!(
                element,
                Element::Module(module)
                    if matches!(
                        module.as_ref(),
                        crate::tree::Module::ListPages { body, .. } if body == "*/"
                    )
            )
        }));
        assert!(output.styles.is_empty());
    }

    #[test]
    fn wikidot_unclosed_css_yields_to_multiple_complete_list_pages_modules() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(concat!(
            "[[module CSS]]\n",
            "[[module ListPages name=\"missing-one\"]]\n",
            "ONE\n",
            "[[/module]]\n",
            "[[module ListPages name=\"missing-two\"]]\n",
            "TWO\n",
            "[[/module]]",
        ));
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            tree.elements
                .iter()
                .filter(|element| {
                    matches!(
                        element,
                        Element::Module(module) if matches!(module.as_ref(), crate::tree::Module::ListPages { .. })
                    )
                })
                .count(),
            2,
        );
        assert!(output.styles.is_empty());
    }

    #[test]
    fn wikidot_repeated_unclosed_css_modules_preserve_each_list_pages() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let unit = concat!(
            "[[module CSS]]\n",
            "[[module ListPages name=\"missing\"]]\n",
            "BODY\n",
            "[[/module]]\n",
        );
        let source = unit.repeat(128);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            tree.elements
                .iter()
                .filter(|element| {
                    matches!(
                        element,
                        Element::Module(module) if matches!(module.as_ref(), crate::tree::Module::ListPages { .. })
                    )
                })
                .count(),
            128,
        );
        assert!(
            !tree
                .elements
                .iter()
                .any(|element| matches!(element, Element::Module(module) if matches!(module.as_ref(), Module::Css { .. })))
        );
    }

    #[test]
    fn wikidot_unclosed_css_does_not_consume_a_live_malformed_list_pages_head() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(concat!(
            "[[module CSS]]\n",
            "[[module ListPages name=\"=\n",
            "%%title%%\n",
            "[[/module]]",
        ));
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            !tree
                .elements
                .iter()
                .any(|element| matches!(element, Element::Module(module) if matches!(module.as_ref(), Module::Css { .. })))
        );
        assert!(tree.elements.iter().any(|element| matches!(
            element,
            Element::Module(module) if matches!(module.as_ref(), Module::ListPages { .. })
        )));
        assert!(output.styles.is_empty());
    }

    #[test]
    fn wikidot_closed_css_keeps_nested_list_pages_markers_raw() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(concat!(
            "[[module CSS]]\n",
            "[[module ListPages name=\"missing-one\"]]\n",
            "ONE\n",
            "[[/module]]\n",
            "[[module ListPages name=\"missing-two\"]]\n",
            "TWO\n",
            "[[/module]]\n",
            "[[/module]]",
        ));
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            matches!(tree.elements.as_slice(), [Element::Module(module)] if matches!(module.as_ref(), Module::Css { .. }))
        );
        assert!(!format!("{tree:?}").contains("Module(ListPages"));
        assert!(output.body.is_empty());
    }

    #[test]
    fn wikidot_closed_css_module_keeps_following_list_pages_independent() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(concat!(
            "[[module CSS]]\n",
            ".closed { color: red; }\n",
            "[[/module]]\n\n",
            "[[module ListPages name=\"=\"]]\n",
            "%%title%%\n",
            "[[/module]]",
        ));
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(matches!(
            tree.elements.as_slice(),
            [
                Element::Module(css),
                Element::Module(module)
            ] if matches!(css.as_ref(), Module::Css { .. })
                && matches!(module.as_ref(), crate::tree::Module::ListPages { .. }),
        ));
        assert_eq!(output.styles, [".closed{color:red}"]);
    }

    #[test]
    fn wikidot_unclosed_css_recovery_requires_a_root_module_head() {
        for body in [
            "[[module ListPages]]",
            "[[MODULE \t LISTPAGES name=\"=\"]]",
            "[[module Rate]]",
            "[[module CountPages category=\"*\"]]",
        ] {
            assert_eq!(wikidot_module_head_offsets(body), [0], "{body:?}");
        }
        for body in [
            " [[module ListPages]]",
            "\t[[module ListPages]]",
            "> [[module ListPages]]",
            "text [[module ListPages]]",
            "[[moduleListPages]]",
        ] {
            assert!(wikidot_module_head_offsets(body).is_empty(), "{body:?}");
        }
    }

    #[test]
    fn wikidot_unclosed_css_yields_to_any_nested_module() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(concat!(
            "[[module CSS]]\n",
            "[[module Rate]]\n",
            "RATE BODY\n",
            "[[/module]]\n",
            "TAIL",
        ));
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            !tree
                .elements
                .iter()
                .any(|element| matches!(element, Element::Module(module) if matches!(module.as_ref(), Module::Css { .. })))
        );
        assert!(tree.elements.iter().any(|element| matches!(
            element,
            Element::Module(module) if matches!(module.as_ref(), crate::tree::Module::Rate { .. })
        )));
        assert!(output.body.contains("TAIL"));
    }

    #[test]
    fn wikidot_inline_css_remains_literal_without_nested_module_execution() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            "[[module CSS]].inline { color: red; }[[/module]]",
            "[[module CSS]][[module ListPages name=\"=\"]]%%title%%[[/module]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let output = HtmlRender.render(&tree, &page_info, &settings);
            let text = TextRender.render(&tree, &page_info, &settings);

            assert!(
                errors.iter().all(|error| {
                    matches!(
                        error.kind(),
                        ParseErrorKind::NoRulesMatch | ParseErrorKind::RuleFailed
                    )
                }),
                "{source:?}: {errors:#?}",
            );
            assert_eq!(text, source, "{source:?}: {}", output.body);
            assert!(!format!("{tree:?}").contains("Css {"), "{source:?}");
            assert!(!format!("{tree:?}").contains("Module("), "{source:?}");
            assert!(output.styles.is_empty(), "{source:?}");
        }
    }

    #[test]
    fn wikijump_unclosed_empty_css_module_remains_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[module CSS]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(!errors.is_empty());
        assert_eq!(output.body, "<p>[[module CSS]]</p>");
        assert!(output.styles.is_empty());
    }

    #[test]
    fn wikidot_css_module_show_true_renders_highlighted_code_block() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(
            "[[module CSS show=\"true\"]]\n.r5-show { color: green; }\n[[/module]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            output.body,
            "<div class=\"code\">\n<div class=\"hl-main\">\n<pre><span class=\"hl-identifier\">.r5-show</span><span class=\"hl-code\"> </span><span class=\"hl-brackets\">{</span><span class=\"hl-code\"> </span><span class=\"hl-reserved\">color:</span><span class=\"hl-code\"> </span><span class=\"hl-var\">green</span><span class=\"hl-code\">; </span><span class=\"hl-brackets\">}</span></pre></div>\n</div>",
        );
        assert_eq!(output.styles, vec![".r5-show{color:green}".to_owned()]);

        let hidden_tok = crate::tokenize(
            "[[module CSS show=\"false\"]]\n.r5-show { color: green; }\n[[/module]]",
        );
        let (hidden_tree, hidden_errors) =
            crate::parse(&hidden_tok, &page_info, &settings).into();
        let hidden_output = HtmlRender.render(&hidden_tree, &page_info, &settings);

        assert!(hidden_errors.is_empty(), "{hidden_errors:#?}");
        assert_eq!(hidden_output.body, "");
        assert_eq!(
            hidden_output.styles,
            vec![".r5-show{color:green}".to_owned()],
        );
    }

    #[test]
    fn wikidot_whitespace_only_css_body_keeps_closer_literal_without_swallowing_next() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for source in [
            "[[module CSS]]\n\n[[/module]]\nx{}\n[[/module]]",
            "[[module CSS]]\n   \n[[/module]]\nx{}\n[[/module]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let output = HtmlRender.render(&tree, &page_info, &settings);

            assert_eq!(
                output.body, "<p>[[/module]]<br />\nx{}<br />\n[[/module]]</p>",
                "{source:?}",
            );
            assert!(output.styles.is_empty(), "{source:?}");
        }

        let zero_byte_then_css = "[[module CSS]]\n[[/module]]\n[[module CSS]]\n.kept { color: blue; }\n[[/module]]";
        let tokenization = crate::tokenize(zero_byte_then_css);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert!(
            errors
                .iter()
                .all(|error| error.kind() == ParseErrorKind::NoRulesMatch),
            "{errors:#?}",
        );
        assert_eq!(output.body, "<p>[[/module]]</p>");
        assert_eq!(output.styles, vec![".kept{color:#00f}".to_owned()]);

        let zero_byte_then_body =
            "[[module CSS]]\n[[/module]]\n.kept { color: red; }\n[[/module]]";
        let tokenization = crate::tokenize(zero_byte_then_body);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(output.body.is_empty(), "{}", output.body);
        assert_eq!(output.styles.len(), 1);

        let inline_head_then_after = "[[module CSS show=\"head\"]]x{}[[/module]]\nAFTER";
        let tokenization = crate::tokenize(inline_head_then_after);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(output.body, "<p>AFTER</p>");
        assert!(output.styles.is_empty());
    }

    // Live pin: https://sandbox-for-codex.wikidot.com/n10-en-triage-20261208-120156-5cf1a104
    // rev 0 (revision_id=1548880178, cases n10_09_module_css_same_line and
    // n10_10_module_css_unclosed_listpages).
    #[test]
    fn wikidot_same_line_chained_css_modules_both_parse() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[module CSS]]\n",
            ".n10-a { color: red; }\n",
            "[[/module]][[module CSS]]\n",
            ".n10-b { color: blue; }\n",
            "[[/module]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(output.body, "");
        assert_eq!(
            output.styles,
            vec![
                ".n10-a{color:red}".to_owned(),
                ".n10-b{color:#00f}".to_owned()
            ],
        );
    }

    #[test]
    fn wikidot_unclosed_css_before_rate_and_list_pages_stays_standalone() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = concat!(
            "[[module CSS]]\n",
            "[[module Rate]]\n",
            "+ Heading\n",
            "[[module ListPages limit=\"1\"]]\n",
            "%%title%%\n",
            "[[/module]]",
        );
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(output.styles.is_empty(), "{:?}", output.styles);
        assert!(tree.elements.iter().any(|element| matches!(
            element,
            Element::Module(module) if matches!(module.as_ref(), crate::tree::Module::Rate { .. })
        )));
        assert!(tree.elements.iter().any(|element| matches!(
            element,
            Element::Module(module)
                if matches!(
                    module.as_ref(),
                    crate::tree::Module::ListPages { body, .. } if body == "%%title%%"
                )
        )));
        assert!(
            output
                .body
                .contains("<h1 id=\"toc0\"><span>Heading</span></h1>"),
            "{}",
            output.body,
        );
    }
    #[test]
    fn css_closer_helpers_handle_whitespace_and_rejections() {
        assert!(matches!(
            css_module_closer_at(b"[[/ module ]]", 0),
            Some(CssModuleCloser { start: 0, end: 13 })
        ));
        assert!(css_module_closer_at(b"[[/ ]", 0).is_none());
        assert!(css_module_closer_at(b"[[/module", 0).is_none());
        let source = "x[[/div]]y[[/module]]z";
        assert_eq!(
            wikidot_css_closer(source, 0, source.len()),
            Some("[[/module]]"),
        );
        assert_eq!(wikidot_css_closer("[[/div]]", 0, 8), None);
    }

    #[test]
    fn css_module_head_line_checks_cover_invalid_heads() {
        assert!(!wikidot_line_starts_module("[[moduleListPages]]", "css"));
        assert!(!wikidot_line_starts_module("[[module c", "css"));
        assert!(wikidot_line_starts_module("[[module css]]", "css"));
        assert!(wikidot_line_starts_module("[[module CSS x", "css"));
        assert_eq!(wikidot_module_head_offsets("[[module CSS]]\n"), [0]);
    }

    #[test]
    fn css_body_helpers_cover_non_legacy_and_missing_opener_close() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("abc");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!wikidot_css_body_starts_on_new_line(&parser));

        let tokenization = crate::tokenize("body[[/module]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("body token");
        assert_eq!(get_css_body_text(&mut parser).expect("body text"), "body",);

        let tokenization = crate::tokenize("body[[/module]][[/module]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("body token");
        assert_eq!(
            get_css_body_text_after_skipping_end_blocks(&mut parser, 1)
                .expect("skipped body text"),
            "body[[/module]]",
        );
    }

    #[test]
    fn wikijump_css_quoted_closer_strips_crlf_before_closer() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization =
            crate::tokenize("[[module CSS]]\n.a{content:\"[[/module]]\"}\r\n[[/module]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(matches!(
            tree.elements.as_slice(),
            [Element::Module(module)]
                if matches!(module.as_ref(), Module::Css { body, .. }
                    if body == ".a{content:\"[[/module]]\"}")
        ));
    }
    #[test]
    fn wikidot_css_nested_module_body_branches() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[module CSS]]\n[[module Rate]][[/module]]\n[[/module]]",
            "[[module CSS]]\n[[module Rate]][[/module]]",
            "[[module CSS]]\n[[module Rate]]\nbody\n[[/module]]\n[[/module]]",
            "[[module CSS]]\n[[module Rate]]\nbody\n[[/module]]",
            "[[module CSS]]\n[[/div]]",
            "[[module CSS]]\nok\n[[module Rate]]\nbody\n[[/module]]\n[[/module]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = (tree, errors);
        }
    }

    #[test]
    fn css_batch5_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}module Rate]]\n \n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}module Rate]]\nbody",
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}module Rate]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}module Rate]]\n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}module Rate]]\n\n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}module Rate]]\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}module Rate]]\u{5b}\u{5b}/module]]\n\n\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}iftags]]\n\u{5b}\u{5b}module CSS]]\n.a{}\n\u{5b}\u{5b}/iftags]]",
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}iftags]]\u{5b}\u{5b}/iftags]]\n\u{5b}\u{5b}module CSS]]\n.x{}\n\u{5b}\u{5b}/module]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = (tree, errors);
        }
        let modern = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        for source in [
            "\u{5b}\u{5b}module CSS]]\n.x{}\u{5b}\u{5b}/module]]",
            "\u{5b}\u{5b}module CSS]]\n.a{content:\"\u{5b}\u{5b}/module]]\"}\u{5b}\u{5b}/module]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) = crate::parse(&tokenization, &page_info, &modern).into();
            let _ = (tree, errors);
        }
        let tokenization = crate::tokenize(
            "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}/module]]\n.y{}\n\u{5b}\u{5b}/module]]",
        );
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let _ = (tree, errors);
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_batch4_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn css_module_quoted_closer_trims_crlf_and_closer_helper_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[module CSS]]\r\n.a{color:red}\r\n[[/module]]",
            "[[module CSS]]\n[[module ListPages]][[/module]]\n[[/module]]",
            "[[module CSS]]\n[[module ListPages]]\n[[/module]]",
            "[[module CSS]]\n.x{}",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = HtmlRender.render(&tree, &page_info, &settings);
        }
        assert_eq!(
            wikidot_css_closer("x[[/module]]", 0, "x[[/module]]".len()),
            Some("[[/module]]")
        );
        assert_eq!(
            wikidot_css_closer("x[[/other]]", 0, "x[[/other]]".len()),
            None
        );
        assert_eq!(
            wikidot_css_closer("x[[/module", 0, "x[[/module".len()),
            None
        );
    }
}

#[cfg(test)]
mod targeted_batch6_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::parsing::Parser;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn parser_at<'r, 't>(
        tokenization: &'r crate::tokenizer::Tokenization<'t>,
        page_info: &'r PageInfo<'t>,
        settings: &'r WikitextSettings,
        position: usize,
    ) -> Parser<'r, 't> {
        let mut parser = Parser::new(tokenization, page_info, settings);
        while parser.current().span_start() < position
            && parser.current().token != Token::InputEnd
        {
            parser.step().unwrap();
        }
        parser
    }

    #[test]
    fn css_batch6_empty_skip_nested_zero_and_body_error_paths() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}/module]]\n.y{}\n\u{5b}\u{5b}/module]]";
        let close_start = source.find("\u{5b}\u{5b}/module]]").unwrap();
        let tokenization = crate::tokenize(source);
        let mut parser = parser_at(&tokenization, &page_info, &settings, close_start);
        let result = parse_with_wikidot_boundary(&mut parser, "CSS", Arguments::new(), 0)
            .expect("empty CSS skip result");
        assert!(matches!(
            result.item,
            ModuleParseOutput::Module(Module::Css { .. })
        ));

        let source = "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}module Rate]]\n\u{5b}\u{5b}/module]]\n\u{5b}\u{5b}/module]]";
        let body_start = source.find("\u{5b}\u{5b}module Rate]]").unwrap();
        let tokenization = crate::tokenize(source);
        let mut parser = parser_at(&tokenization, &page_info, &settings, body_start);
        let result = parse_with_wikidot_boundary(&mut parser, "CSS", Arguments::new(), 0)
            .expect("nested zero-byte CSS");
        assert!(matches!(result.item, ModuleParseOutput::None));

        let source = "\u{5b}\u{5b}module CSS]]\n\u{5b}\u{5b}/div]]";
        let close_start = source.find("\u{5b}\u{5b}/div]]").unwrap();
        let tokenization = crate::tokenize(source);
        let mut parser = parser_at(&tokenization, &page_info, &settings, close_start);
        parser.set_wikidot_iftags_body_end(Some(close_start));
        let error = parse_with_wikidot_boundary(&mut parser, "CSS", Arguments::new(), 0)
            .expect_err("designated-boundary body error");
        assert_eq!(error.kind(), ParseErrorKind::BlockExpectedEnd);
    }
}
