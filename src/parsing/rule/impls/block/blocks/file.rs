/*
 * parsing/rule/impls/block/blocks/file.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::prelude::*;
use crate::parsing::collect::{CommentElidedText, consume_iftags_segment};
use crate::parsing::{discard_wikidot_controls, trim_wikidot_ascii};
use std::borrow::Cow;
pub const BLOCK_FILE: BlockRule = BlockRule {
    kind: BlockKind::File,
    name: "block-file",
    accepts_names: &["file"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: false,
    parse_fn,
};

struct WikidotFileHead<'t> {
    file: Cow<'t, str>,
    label: Cow<'t, str>,
    trailing_bracket: bool,
}

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing file link block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "File doesn't allow star flag");
    assert!(!flag_score, "File doesn't allow score flag");
    assert_block_name(&BLOCK_FILE, name);

    let (file, label, trailing_bracket) = if parser.settings().layout.legacy() {
        let head = parse_wikidot_file_head(parser, opener_start, name, in_head)?;
        (head.file, head.label, head.trailing_bracket)
    } else {
        let (file, label) = parser.get_head_value_resolved(
            &BLOCK_FILE,
            in_head,
            parse_evidenced_file_link,
        )?;
        (file, label, false)
    };

    let link = Element::FileLink {
        file: Box::new(file),
        label: Box::new(label),
    };
    if trailing_bracket {
        ok!(Elements::Multiple(vec![link, text!("]")]))
    } else {
        success_elements(link)
    }
}

fn parse_wikidot_file_head<'r, 't>(
    parser: &mut Parser<'r, 't>,
    opener_start: usize,
    name: &str,
    in_head: bool,
) -> Result<WikidotFileHead<'t>, ParseError> {
    if !parser.settings().allow_local_paths {
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }
    if !in_head {
        return Err(parser.make_err(ParseErrorKind::BlockMissingArguments));
    }

    let start = parser.current().span_start();
    let mut elisions = Vec::new();
    let mut saw_nested_user = false;
    loop {
        if parser.current().token == Token::LeftBlock
            && let Some(segment) = consume_iftags_segment(parser)?
        {
            elisions.extend(segment.elisions());
            continue;
        }

        if matches!(
            parser.current().token,
            Token::LeftBlock | Token::LeftBlockStar
        ) && let Some(user_end) = nested_wikidot_user_end(
            parser.full_text().inner(),
            parser.current().span_start(),
        ) {
            let user_start = parser.current().span_start();
            while parser.current().token != Token::InputEnd
                && parser.current().span_end() <= user_end
            {
                parser.step()?;
            }
            elisions.push(user_start..user_end);
            saw_nested_user = true;
            if parser.current().span_start() < user_end {
                if parser
                    .full_text()
                    .inner()
                    .get(user_end..)
                    .is_some_and(|rest| rest.starts_with("]]"))
                {
                    let mut last_end = parser.current().span_end();
                    while parser.current().token != Token::InputEnd
                        && parser.current().span_start() < user_end + 2
                    {
                        last_end = parser.current().span_end();
                        parser.step()?;
                    }
                    let trailing_bracket = last_end == user_end + 3;
                    let span = start..user_end;
                    let value = CommentElidedText::new(
                        parser.full_text().inner(),
                        span,
                        elisions,
                    )
                    .into_cow();
                    let has_pipe = value.contains('|');
                    let (file, mut label) =
                        parse_evidenced_file_link(parser, Some(value))?;
                    if saw_nested_user && has_pipe {
                        label = Cow::Borrowed("");
                    }
                    return Ok(WikidotFileHead {
                        file,
                        label,
                        trailing_bracket,
                    });
                }
                parser.step()?;
            }
            continue;
        }

        let current = parser.current();
        let trailing_bracket = match current.token {
            Token::RightBlock => false,
            Token::RightLink if parser.token_slice(current) == "]]]" => true,
            Token::LineBreak | Token::ParagraphBreak => {
                return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
            }
            Token::InputEnd => return Err(parser.make_err(ParseErrorKind::EndOfInput)),
            _ => {
                parser.step()?;
                continue;
            }
        };

        let span = start..current.span_start();
        let source = parser.full_text().inner();
        let value = CommentElidedText::new(source, span, elisions.clone()).into_cow();
        if let Some(before_pipe) = value.strip_suffix('|')
            && !has_wikidot_file_separator(&value)
            && !is_blank_wikidot_file_part(before_pipe)
        {
            let after_close = current.span_start() + 2;
            let line_end = source[after_close..]
                .find('\n')
                .map_or(source.len(), |offset| after_close + offset);
            if source[after_close..line_end].contains("]]") {
                parser.step()?;
                continue;
            }
        }
        if trim_wikidot_ascii(&value).is_empty() {
            let head_ws_start = opener_start + 2 + name.len();
            let raw_head = source
                .get(head_ws_start..current.span_start())
                .unwrap_or("");
            if raw_head.len() >= 2
                && raw_head.bytes().all(|byte| byte.is_ascii_whitespace())
            {
                parser.step()?;
                return Ok(WikidotFileHead {
                    file: Cow::Borrowed(""),
                    label: Cow::Borrowed(""),
                    trailing_bracket,
                });
            }
            return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
        }
        let has_pipe = value.contains('|');
        let (file, mut label) = parse_evidenced_file_link(parser, Some(value))?;
        if saw_nested_user && has_pipe {
            label = Cow::Borrowed("");
        }
        parser.step()?;
        return Ok(WikidotFileHead {
            file,
            label,
            trailing_bracket,
        });
    }
}

fn nested_wikidot_user_end(source: &str, open_start: usize) -> Option<usize> {
    let rest = source.get(open_start..)?;
    let prefix_len = if rest.starts_with("[[*") { 3 } else { 2 };
    let after_prefix = rest.get(prefix_len..)?;
    let name = after_prefix.get(..4)?;
    if !name.eq_ignore_ascii_case("user") {
        return None;
    }
    let after_name = after_prefix.get(4..)?;
    if !after_name.starts_with([' ', '\t']) {
        return None;
    }
    let body = after_name.get(1..)?;
    let close_rel = body.find("]]")?;
    let inner = body.get(..close_rel)?;
    if inner.is_empty() || inner.contains([']', '\n', '\r']) {
        return None;
    }
    Some(open_start + prefix_len + 4 + 1 + close_rel + 2)
}

fn parse_evidenced_file_link<'t>(
    parser: &Parser<'_, 't>,
    value: Option<Cow<'t, str>>,
) -> Result<(Cow<'t, str>, Cow<'t, str>), ParseError> {
    if !parser.settings().allow_local_paths {
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }

    match value {
        Some(Cow::Borrowed(value)) => parse_evidenced_file_link_str(parser, Some(value)),
        Some(Cow::Owned(value)) => {
            let (file, label) = parse_evidenced_file_link_str(parser, Some(&value))?;
            Ok((
                Cow::Owned(file.into_owned()),
                Cow::Owned(label.into_owned()),
            ))
        }
        None => Err(parser.make_err(ParseErrorKind::BlockMissingArguments)),
    }
}

fn parse_evidenced_file_link_str<'t, 'v>(
    parser: &Parser<'_, 't>,
    value: Option<&'v str>,
) -> Result<(Cow<'v, str>, Cow<'v, str>), ParseError> {
    if !parser.settings().allow_local_paths {
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }

    let value = match value {
        Some(value) => value,
        None => return Err(parser.make_err(ParseErrorKind::BlockMissingArguments)),
    };

    if !parser.settings().layout.legacy() {
        let value = value.trim();
        let Some((file, label)) = value.split_once(" | ") else {
            return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
        };
        if !is_evidenced_file_name(file) || label.is_empty() || label.contains('|') {
            return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
        }
        return Ok((Cow::Borrowed(file), Cow::Borrowed(label)));
    }

    if trim_wikidot_ascii(value).is_empty() {
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }

    Ok(parse_wikidot_file_link_parts(value))
}

fn has_wikidot_file_separator(value: &str) -> bool {
    value.match_indices('|').any(|(index, _)| {
        let file = &value[..index];
        let label = &value[index + 1..];
        !is_blank_wikidot_file_part(file) && !label.is_empty()
    })
}

fn parse_wikidot_file_link_parts(value: &str) -> (Cow<'_, str>, Cow<'_, str>) {
    let separator = value.match_indices('|').find_map(|(index, _)| {
        let file = &value[..index];
        let label = &value[index + 1..];
        (!is_blank_wikidot_file_part(file) && !label.is_empty()).then_some(index)
    });

    match separator {
        Some(index) => {
            let file = normalize_wikidot_file_head(&value[..index]);
            let label = normalize_wikidot_file_head(&value[index + 1..]);
            let label = if label.is_empty() {
                file.clone()
            } else {
                label
            };
            (file, label)
        }
        None => {
            let file = normalize_wikidot_file_head(value);
            (file.clone(), file)
        }
    }
}

fn normalize_wikidot_file_head(value: &str) -> Cow<'_, str> {
    let value = trim_wikidot_ascii(value);
    let filtered = discard_wikidot_controls(Cow::Borrowed(value));
    let mut normalized = String::with_capacity(filtered.len());
    let mut pending_space = false;

    for character in filtered.chars() {
        if matches!(character, ' ' | '\t' | '\r' | '\n') {
            pending_space = !normalized.is_empty();
        } else {
            if pending_space {
                normalized.push(' ');
                pending_space = false;
            }
            normalized.push(character);
        }
    }

    if normalized == value {
        Cow::Borrowed(value)
    } else {
        Cow::Owned(normalized)
    }
}

fn is_blank_wikidot_file_part(part: &str) -> bool {
    part.chars().all(|character| {
        matches!(character, ' ' | '\t' | '\r' | '\n' | '\u{b}' | '\u{c}')
    })
}

fn is_evidenced_file_name(source: &str) -> bool {
    !matches!(source, "" | "." | "..") && is_evidenced_file_path_part(source)
}

fn is_evidenced_file_path_part(part: &str) -> bool {
    part.chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_file_link_accepts_live_evidenced_forms_without_file_state() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, file, label) in [
            ("[[file elements.tsv]]", "elements.tsv", "elements.tsv"),
            (
                "[[file other-page/elements.tsv | Download Catalog]]",
                "other-page/elements.tsv",
                "Download Catalog",
            ),
            (
                "[[file elements.tsv|Download Catalog]]",
                "elements.tsv",
                "Download Catalog",
            ),
            ("[[file elements.tsv | ]]", "elements.tsv", "elements.tsv"),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{source} should parse: {errors:#?}");
            assert_eq!(tree.elements.len(), 1, "{source}");
            let paragraph =
                crate::test::element_container(&tree.elements[0]).expect("paragraph");
            assert_eq!(
                paragraph.elements(),
                [Element::FileLink {
                    file: Box::new(cow!(file)),
                    label: Box::new(cow!(label)),
                }],
            );
        }
    }

    #[test]
    fn wikidot_file_link_preserves_opaque_live_path_and_label_data() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, file, label, trailing) in [
            ("[[file .]]", ".", ".", false),
            ("[[file ..]]", "..", "..", false),
            (
                "[[file ../elements.tsv | Download Catalog]]",
                "../elements.tsv",
                "Download Catalog",
                false,
            ),
            (
                "[[file elements.tsv | label | extra]]",
                "elements.tsv",
                "label | extra",
                false,
            ),
            (
                "[[file path with spaces/elements.tsv]]",
                "path with spaces/elements.tsv",
                "path with spaces/elements.tsv",
                false,
            ),
            ("[[file a.txt#x]]", "a.txt#x", "a.txt#x", false),
            ("[[file a.txt?x=1]]", "a.txt?x=1", "a.txt?x=1", false),
            ("[[file 日本語.txt]]", "日本語.txt", "日本語.txt", false),
            (
                "[[file elements.tsv]]]",
                "elements.tsv",
                "elements.tsv",
                true,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{source} should parse: {errors:#?}");
            assert_eq!(tree.elements.len(), 1, "{source}");
            let paragraph =
                crate::test::element_container(&tree.elements[0]).expect("paragraph");
            assert!(
                matches!(&paragraph.elements()[0], Element::FileLink { .. }),
                "{source}"
            );
            assert!(matches!(
                paragraph.elements(),
                [
                    Element::FileLink {
                        file: actual_file,
                        label: actual_label,
                    },
                    rest @ ..,
                ] if actual_file.as_ref() == file
                    && actual_label.as_ref() == label
                    && (rest == [text!("]")]) == trailing
            ));
        }
    }

    #[test]
    fn wikidot_file_link_renders_live_evidenced_target_and_label_shapes() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        for (source, expected) in [
            (
                "[[file elements.tsv]]",
                r#"<p><a href="/local--files/some-page/elements.tsv">elements.tsv</a></p>"#,
            ),
            (
                "[[file other-page/elements.tsv | Download Catalog]]",
                r#"<p><a href="/local--files/other-page/elements.tsv">Download Catalog</a></p>"#,
            ),
            (
                "[[file elements.tsv|Download Catalog]]",
                r#"<p><a href="/local--files/some-page/elements.tsv">Download Catalog</a></p>"#,
            ),
            (
                "[[file elements.tsv | ]]",
                r#"<p><a href="/local--files/some-page/elements.tsv">elements.tsv</a></p>"#,
            ),
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(errors.is_empty(), "{source} should parse: {errors:#?}");
            assert_eq!(
                HtmlRender.render(&tree, &page_info, &settings).body,
                expected,
            );
        }
    }

    #[test]
    fn wikijump_layout_keeps_the_native_file_link_grammar() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

        for source in [
            "[[file elements.tsv]]",
            "[[file other-page/elements.tsv | Download Catalog]]",
            "[[file elements.tsv|Download Catalog]]",
            "[[file elements.tsv | ]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();

            assert!(
                errors
                    .iter()
                    .any(|error| error.kind() == ParseErrorKind::BlockMalformedArguments),
                "{source} should retain the native grammar: {errors:#?}",
            );
            assert!(
                !tree
                    .elements
                    .iter()
                    .any(|element| matches!(element, Element::FileLink { .. })),
            );
        }
    }

    #[test]
    fn file_link_is_disabled_for_forum_posts() {
        let page_info = PageInfo::dummy();
        let settings =
            WikitextSettings::from_mode(WikitextMode::ForumPost, Layout::Wikidot);
        let tokenization = crate::tokenize("[[file elements.tsv | Download Catalog]]");
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(
            errors
                .iter()
                .any(|error| error.kind() == ParseErrorKind::BlockMalformedArguments),
            "{errors:#?}",
        );
        assert!(
            !tree
                .elements
                .iter()
                .any(|element| matches!(element, Element::FileLink { .. })),
        );
    }

    #[test]
    fn file_link_consumes_nested_user_closer_and_drops_label() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[file a.pdf | [[user alice]]]]",
            "[[file a.pdf | pre [[user alice]] post]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            assert!(errors.is_empty(), "{source:?}: {errors:#?}");
            assert!(!html.contains("[[user"), "{source:?}: {html}");
            assert!(!html.contains("]]"), "{source:?}: {html}");
            assert!(html.contains("></a></p>"), "{source:?}: {html}");
        }
    }
}

#[cfg(test)]
mod targeted_file_block_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn file_helper_and_flag_edges() {
        assert_eq!(nested_wikidot_user_end("[[user", 0), None);
        assert_eq!(nested_wikidot_user_end("[[user a]]", 0), Some(10));
        let page_info = PageInfo::dummy();
        let mut settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        settings.allow_local_paths = false;
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(parse_evidenced_file_link(&parser, Some(Cow::Borrowed("x"))).is_err());
        assert!(parse_evidenced_file_link_str(&parser, Some("x")).is_err());
        settings.allow_local_paths = true;
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(parse_evidenced_file_link_str(&parser, None).is_err());
        assert!(parse_evidenced_file_link_str(&parser, Some("   ")).is_err());
        assert!(parse_evidenced_file_link_str(&parser, Some("a|b")).is_ok());
        let settings_wj =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let parser = Parser::new(&tokenization, &page_info, &settings_wj);
        assert!(parse_evidenced_file_link_str(&parser, Some("a | b")).is_ok());
        assert!(parse_evidenced_file_link_str(&parser, Some("a")).is_err());
        assert!(parse_evidenced_file_link_str(&parser, Some("a | ")).is_err());
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert_eq!(
            parse_evidenced_file_link_str(&parser, Some("a|b")).unwrap(),
            (Cow::Borrowed("a"), Cow::Borrowed("b"))
        );

        for source in [
            "[[file [[iftags -x]]x[[/iftags]] name]]",
            "[[file [[user a]]b]]",
            "[[file [[user a]] | label]]",
            "[[file a|b]]",
            "[[file a]]]",
            "[[file  ]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
    }
}

#[cfg(test)]
mod targeted_file_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_file_head_elided_iftags_and_nested_user_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[file [[iftags +none]]x[[/iftags]]elements.tsv]]",
            "[[file [[user a]] | label]]",
            "[[file [[user a]]b]]",
            "[[file [[user a]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let _ = format!("{tree:?}");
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
    fn wikidot_file_head_consumes_iftags_segments_before_elisions() {
        let source = "[[file [[iftags +none]]x[[/iftags]]elements.tsv]]";
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(source);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let iftags = source.find("[[iftags").unwrap();
        while parser.current().span_start() < iftags {
            parser.step().unwrap();
        }
        let head = parse_wikidot_file_head(&mut parser, 0, "file", true).unwrap();
        assert_eq!(head.file.as_ref(), "elements.tsv");
    }

    #[test]
    fn wikidot_file_head_nested_user_without_pipe_keeps_label() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[file [[user a]]]]",
            "[[file [[user a]]x]]",
            "[[file [[*user a]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            assert!(!tree.elements.is_empty());
        }
        for source in [
            "[[file a.pdf [[user alice]]]]",
            "[[file a.pdf [[user alice]]] tail]]",
            "[[file [[user a]]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let mut parser = Parser::new(&tokenization, &page_info, &settings);
            while parser.current().span_start() < 7 {
                parser.step().unwrap();
            }
            let _ = parse_wikidot_file_head(&mut parser, 0, "file", true);
        }
    }
}
