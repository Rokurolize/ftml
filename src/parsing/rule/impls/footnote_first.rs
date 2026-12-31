use super::prelude::*;
use crate::tree::{ColorElement, PartialElement};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum WikidotContent {
    Empty,
    FootnoteFirst,
    Other,
}

pub(super) fn starts_footnote(parser: &Parser<'_, '_>) -> bool {
    parser.current().token == Token::LeftBlock
        && parser.look_ahead(0).is_some_and(|token| {
            parser.token_slice(token).eq_ignore_ascii_case("footnote")
        })
}

pub(super) fn closed_inline_wrapper(ctype: ContainerType) -> bool {
    matches!(
        ctype,
        ContainerType::Bold
            | ContainerType::Italics
            | ContainerType::Underline
            | ContainerType::Superscript
            | ContainerType::Subscript
            | ContainerType::Strikethrough
            | ContainerType::Monospace
            | ContainerType::Span
    )
}

pub(super) fn closed_inline_wrapper_open(partial: &PartialElement<'_>) -> bool {
    matches!(
        partial,
        PartialElement::InlineSpanOpen(..) | PartialElement::InlineFormatOpen(_)
    )
}

pub(super) fn closed_inline_wrapper_close(partial: &PartialElement<'_>) -> bool {
    matches!(
        partial,
        PartialElement::InlineSpanClose(_) | PartialElement::InlineFormatClose(_)
    )
}

pub(super) fn unowned_footnote_first(
    parser: &Parser<'_, '_>,
    content_start: usize,
    content_end: usize,
    elements: &[Element<'_>],
) -> bool {
    if wikidot_content(elements) != WikidotContent::FootnoteFirst {
        return false;
    }

    let source = parser.full_text().inner();
    let Some(line) = source.get(content_start..content_end) else {
        return false;
    };
    let Some(footnote_start) = find_uncommented_footnote(line) else {
        return false;
    };

    !prefix_has_authored_syntax(&line[..footnote_start])
}

pub(super) fn remove_first_footnote(elements: &mut Vec<Element<'_>>) -> bool {
    let mut index = 0;
    while index < elements.len() {
        let content = match &elements[index] {
            Element::Text(text) | Element::Raw(text)
                if text.chars().all(|c| c.is_ascii_whitespace()) =>
            {
                WikidotContent::Empty
            }
            Element::Container(container) => wikidot_content(container.elements()),
            Element::Anchor { elements, .. } => wikidot_content(elements),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                wikidot_content(elements)
            }
            Element::Footnote(_) => WikidotContent::FootnoteFirst,
            Element::LineBreak => WikidotContent::Empty,
            Element::Partial(partial) if partial.is_inline_format_control() => {
                WikidotContent::Empty
            }
            _ => WikidotContent::Other,
        };

        match content {
            WikidotContent::Empty => index += 1,
            WikidotContent::FootnoteFirst => {
                if matches!(elements[index], Element::Footnote(_)) {
                    elements.remove(index);
                    return true;
                }
                return remove_first_footnote_from_element(&mut elements[index]);
            }
            WikidotContent::Other => return false,
        }
    }
    false
}

fn remove_first_footnote_from_element(element: &mut Element<'_>) -> bool {
    match element {
        Element::Container(container) => remove_first_footnote(container.elements_mut()),
        Element::Anchor { elements, .. } => remove_first_footnote(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            remove_first_footnote(elements)
        }
        _ => false,
    }
}

fn wikidot_content(elements: &[Element<'_>]) -> WikidotContent {
    for element in elements {
        let content = match element {
            Element::Text(text) | Element::Raw(text)
                if text.chars().all(|c| c.is_ascii_whitespace()) =>
            {
                WikidotContent::Empty
            }
            Element::Container(container) => wikidot_content(container.elements()),
            Element::Anchor { elements, .. } => wikidot_content(elements),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                wikidot_content(elements)
            }
            Element::Footnote(_) => WikidotContent::FootnoteFirst,
            Element::LineBreak => WikidotContent::Empty,
            Element::Partial(partial) if partial.is_inline_format_control() => {
                WikidotContent::Empty
            }
            _ => WikidotContent::Other,
        };
        if content != WikidotContent::Empty {
            return content;
        }
    }
    WikidotContent::Empty
}

fn prefix_has_authored_syntax(prefix: &str) -> bool {
    let mut cursor = 0;
    while cursor < prefix.len() {
        let rest = &prefix[cursor..];
        let character = rest
            .chars()
            .next()
            .expect("cursor remains on a character boundary");
        if character.is_ascii_whitespace() {
            cursor += character.len_utf8();
            continue;
        }
        if let Some(comment) = rest.strip_prefix("[!--")
            && let Some(close) = comment.find("--]")
        {
            cursor += 4 + close + 3;
            continue;
        }
        return true;
    }
    false
}

fn find_uncommented_footnote(line: &str) -> Option<usize> {
    const FOOTNOTE: &[u8] = b"[[footnote";

    let mut cursor = 0;
    while cursor < line.len() {
        let rest = &line[cursor..];
        if let Some(comment) = rest.strip_prefix("[!--") {
            let close = comment.find("--]")?;
            cursor += 4 + close + 3;
            continue;
        }
        if rest
            .as_bytes()
            .get(..FOOTNOTE.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(FOOTNOTE))
            && rest
                .as_bytes()
                .get(FOOTNOTE.len())
                .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b']')
        {
            return Some(cursor);
        }
        cursor += rest
            .chars()
            .next()
            .expect("cursor remains on a character boundary")
            .len_utf8();
    }
    None
}

pub(super) fn footnote_closes_on_line(source: &str, start: usize, end: usize) -> bool {
    const CLOSE: &[u8] = b"[[/footnote]]";

    let Some(line) = source.get(start..end) else {
        return false;
    };
    let mut cursor = 0;
    while cursor < line.len() {
        let rest = &line[cursor..];
        if let Some(comment) = rest.strip_prefix("[!--") {
            let Some(close) = comment.find("--]") else {
                return false;
            };
            cursor += 4 + close + 3;
            continue;
        }
        if rest
            .as_bytes()
            .get(..CLOSE.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(CLOSE))
        {
            return true;
        }
        cursor += rest
            .chars()
            .next()
            .expect("cursor remains on a character boundary")
            .len_utf8();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_whitespace_do_not_acquire_footnote_prefix_authority() {
        assert!(!prefix_has_authored_syntax(""));
        assert!(!prefix_has_authored_syntax("  [!--hidden--]\t"));
        assert!(prefix_has_authored_syntax("@@@@"));
        assert!(prefix_has_authored_syntax("****"));
        assert!(prefix_has_authored_syntax("[[span]][[/span]]"));
    }

    #[test]
    fn footnote_heads_inside_comments_do_not_end_prefix_scanning() {
        let line = "[!-- [[footnote]] --]  [[FOOTNOTE]]body[[/footnote]]";
        let start = find_uncommented_footnote(line).unwrap();
        assert_eq!(&line[start..start + "[[FOOTNOTE]]".len()], "[[FOOTNOTE]]");
        assert!(!prefix_has_authored_syntax(&line[..start]));
    }
}

#[cfg(test)]
mod targeted_footnote_first_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{ColorElement, Element, PartialElement};

    #[test]
    fn footnote_first_helper_edges() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let parser = Parser::new(&tokenization, &page_info, &settings);
        assert!(!unowned_footnote_first(&parser, 5, 2, &[]));
        assert!(!unowned_footnote_first(
            &parser,
            0,
            1,
            &[Element::Footnote(1.into())]
        ));
        assert!(!unowned_footnote_first(
            &parser,
            0,
            2,
            &[Element::Footnote(1.into())]
        ));

        let mut elements = vec![
            Element::Text(cow!(" ")),
            Element::LineBreak,
            Element::Partial(PartialElement::InlineFormatOpen(
                crate::tree::InlineFormatKind::Bold,
            )),
            Element::Container(Box::new(crate::tree::Container::new(
                crate::tree::ContainerType::Paragraph,
                vec![Element::Footnote(1.into())],
                crate::tree::AttributeMap::new(),
            ))),
        ];
        assert!(remove_first_footnote(&mut elements));
        let mut elements = vec![Element::Anchor {
            target: None,
            attributes: crate::tree::AttributeMap::new(),
            elements: Box::new(vec![Element::Footnote(1.into())]),
        }];
        assert!(remove_first_footnote(&mut elements));
        let mut elements = vec![Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![Element::Text(cow!("x"))],
            attributes: crate::tree::AttributeMap::new(),
        }))];
        assert!(!remove_first_footnote(&mut elements));
        let mut elements = vec![Element::Text(cow!("x"))];
        assert!(!remove_first_footnote(&mut elements));
        let mut elements = vec![Element::Footnote(1.into())];
        assert!(remove_first_footnote(&mut elements));
        let mut elements = vec![Element::LineBreak, Element::Footnote(1.into())];
        assert!(remove_first_footnote(&mut elements));
        let mut elements = vec![Element::Text(cow!(" "))];
        assert!(!remove_first_footnote(&mut elements));
        let mut element = Element::Container(Box::new(crate::tree::Container::new(
            crate::tree::ContainerType::Paragraph,
            vec![Element::Text(cow!("x"))],
            crate::tree::AttributeMap::new(),
        )));
        assert!(!remove_first_footnote_from_element(&mut element));
        let mut line_break = Element::LineBreak;
        assert!(!remove_first_footnote_from_element(&mut line_break));
        let mut colored = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![Element::Footnote(1.into())],
            attributes: crate::tree::AttributeMap::new(),
        }));
        assert!(remove_first_footnote_from_element(&mut colored));

        assert!(!footnote_closes_on_line("x", 5, 2));
        assert!(!footnote_closes_on_line("[!--x", 0, 5));
        assert!(footnote_closes_on_line("[!--x--][[/footnote]]", 0, 21));
        assert!(!footnote_closes_on_line("plain", 0, 5));
        assert_eq!(find_uncommented_footnote("x[[footnote]]"), Some(1));
        assert_eq!(find_uncommented_footnote("\u{65e5}[[footnote]]"), Some(3));
        assert_eq!(find_uncommented_footnote("plain"), None);
        assert!(!prefix_has_authored_syntax("  "));
        assert!(!prefix_has_authored_syntax("[!--x--] "));
        assert!(prefix_has_authored_syntax("> [[footnote]]"));
        assert!(prefix_has_authored_syntax("**[[footnote]]"));
    }
}
