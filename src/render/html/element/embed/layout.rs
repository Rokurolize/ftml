use super::super::container::resource::{EmbedErrorBlock, plan_embed_error_container};
use super::super::prelude::*;
use crate::tree::{
    AttributeMap, Container, ContainerType, Embed, EmbedCandidate, EmbedErrorSpacing,
    EmbedFallback,
};
use std::borrow::Cow;

type ErrorBlocks<'a> = Vec<(usize, EmbedErrorBlock<'a>)>;

pub(in crate::render::html::element) fn plan_error_blocks<'a>(
    ctx: &HtmlContext,
    elements: &'a [Element<'a>],
) -> ErrorBlocks<'a> {
    if !ctx.layout().legacy() {
        return Vec::new();
    }
    elements
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            let Element::Container(container) = element else {
                return None;
            };
            plan_embed_error_container(ctx, container).map(|error| (index, error))
        })
        .collect()
}

pub(in crate::render::html::element) fn remove_suppressed_error_blocks<'a>(
    elements: &'a [Element<'a>],
    errors: ErrorBlocks<'a>,
) -> (Vec<Cow<'a, Element<'a>>>, ErrorBlocks<'a>) {
    let mut kept = Vec::new();
    let mut siblings = Vec::new();
    let mut start = 0;
    let mut pending_spaces = 0;
    let mut pending_paragraph_break = false;
    let mut errors = errors.into_iter().peekable();
    while let Some((index, error)) = errors.next() {
        siblings.extend(elements[start..index].iter().map(Cow::Borrowed));
        start = index + 1;
        if !error.suppressed() {
            kept.push((siblings.len(), error));
            siblings.push(Cow::Borrowed(&elements[index]));
            continue;
        }

        let effective_break = pending_paragraph_break
            || error.spacing.paragraph_break_before
            || error.multiline;
        pending_paragraph_break = false;
        let after_error = &elements[start..];
        let tail = after_error
            .strip_prefix(&[text!("\n")])
            .unwrap_or(after_error);
        let tail_end = tail
            .iter()
            .take_while(|element| is_wikidot_inline_tail(element))
            .count();
        let tail_contents = &tail[..tail_end];
        start += after_error.len() - tail.len() + tail_end;
        let tail_contents = if error.multiline {
            tail_contents
                .strip_prefix(&[Element::LineBreak])
                .unwrap_or(tail_contents)
        } else {
            tail_contents
        };
        let spaces_before = pending_spaces + usize::from(error.spacing.space_before);
        pending_spaces = 0;
        let trailing_separator = elements.get(start).is_some_and(is_separator);
        if tail_contents.is_empty() {
            let next_start = start + usize::from(trailing_separator);
            if errors.peek().is_some_and(|(next, block)| {
                block.suppressed()
                    && *next == next_start
                    && !block.spacing.paragraph_break_before
            }) {
                pending_spaces = spaces_before;
                pending_paragraph_break = effective_break;
                start = next_start;
            }
        } else if restore_inline_run(
            &mut siblings,
            tail_contents,
            EmbedErrorSpacing {
                paragraph_break_before: effective_break,
                ..error.spacing
            },
            spaces_before,
        ) && trailing_separator
        {
            start += 1;
        }
    }
    siblings.extend(elements[start..].iter().map(Cow::Borrowed));
    (siblings, kept)
}

fn is_wikidot_inline_tail(element: &Element) -> bool {
    !is_separator(element)
        && (element.paragraph_safe()
            || matches!(element, Element::Iframe { .. })
            || matches!(
                element,
                Element::Embed(embed)
                    if matches!(
                        embed.as_ref(),
                        Embed::Iframe { .. }
                            | Embed::Candidate(EmbedCandidate {
                                fallback: EmbedFallback::Iframe
                                    | EmbedFallback::SuppressedInline,
                                ..
                            })
                    )
            ))
}

fn is_separator(element: &Element) -> bool {
    matches!(element, Element::Text(text) if text == "\n")
}

fn restore_inline_run<'a>(
    siblings: &mut Vec<Cow<'a, Element<'a>>>,
    tail: &'a [Element<'a>],
    spacing: EmbedErrorSpacing,
    spaces_before: usize,
) -> bool {
    if !spacing.paragraph_break_before
        && siblings.last().is_some_and(|element| is_separator(element))
    {
        siblings.pop();
        let spaces = spaces_before + usize::from(spacing.space_after);
        siblings.extend(std::iter::repeat_with(|| Cow::Owned(text!(" "))).take(spaces));
        siblings.extend(tail.iter().map(Cow::Borrowed));
        return false;
    }
    if !spacing.paragraph_break_before
        && let Some(last) = siblings.last_mut()
        && matches!(last.as_ref(), Element::Container(container) if container.ctype() == ContainerType::Paragraph)
        && let Element::Container(paragraph) = last.to_mut()
    {
        let contents = paragraph.elements_mut();
        let spaces = spaces_before + usize::from(spacing.space_after);
        contents.extend(std::iter::repeat_with(|| text!(" ")).take(spaces));
        contents.extend_from_slice(tail);
    } else {
        siblings.push(Cow::Owned(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            tail.to_vec(),
            AttributeMap::new(),
        )))));
    }
    true
}
