use super::*;

pub(super) fn splice_wikidot_foster<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        visit_children_mut(element, &mut splice_wikidot_foster);
    }
    if !elements.iter().any(|element| {
        matches!(element, Element::Partial(PartialElement::WikidotFoster(_)))
    }) {
        return;
    }
    let mut spliced = Vec::with_capacity(elements.len());
    for element in elements.drain(..) {
        match element {
            Element::Partial(PartialElement::WikidotFoster(mut tail)) => {
                trim_fostered_list_item_spaces(&mut tail);
                spliced.extend(tail);
            }
            element => spliced.push(element),
        }
    }
    *elements = spliced;
}

fn trim_fostered_list_item_spaces(elements: &mut Vec<Element<'_>>) {
    for element in elements.iter_mut() {
        if let Element::List { items, .. } = element {
            for item in items {
                if let ListItem::Elements { elements, .. } = item {
                    while let Some(Element::Text(text)) = elements.last_mut() {
                        let trimmed = text.trim_end_matches([' ', '\t']);
                        if trimmed.len() == text.len() {
                            break;
                        }
                        if trimmed.is_empty() {
                            elements.pop();
                        } else {
                            *text = Cow::Owned(trimmed.to_owned());
                            break;
                        }
                    }
                }
            }
        }
        visit_children_mut(element, &mut trim_fostered_list_item_spaces);
    }
}

pub(super) fn format_fosters_into_explicit_list(ctype: ContainerType) -> bool {
    matches!(
        ctype,
        ContainerType::Italics
            | ContainerType::Underline
            | ContainerType::Strikethrough
            | ContainerType::Superscript
            | ContainerType::Subscript
            | ContainerType::Monospace
    )
}

pub(super) fn subtree_contains_foster_block(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::Table { .. } | Element::BibliographyBlock { .. }
    ) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        found |= children.iter().any(subtree_contains_foster_block);
    });
    found
}

pub(super) fn anchor_scope_dead_by_foster(output: &[Element<'_>]) -> bool {
    match (
        output.iter().position(subtree_contains_anchor_open),
        output.iter().position(subtree_contains_foster_block),
    ) {
        (Some(open), Some(foster)) => open < foster,
        _ => false,
    }
}

pub(super) fn foster_sole_explicit_list<'t>(
    element: &mut Element<'t>,
) -> Option<Vec<Element<'t>>> {
    let Element::Container(container) = &element else {
        return None;
    };
    let ctype = container.ctype();
    if !format_fosters_into_explicit_list(ctype) {
        return None;
    }
    let mut saw_list = false;
    for child in container.elements() {
        match child {
            Element::LineBreak | Element::LineBreaks(_) => {}
            Element::Text(text) if text.trim().is_empty() => {}
            Element::List {
                wikidot_explicit_block: true,
                ..
            } if !saw_list => saw_list = true,
            _ => return None,
        }
    }
    if !saw_list {
        return None;
    }
    if crossed_list_is_poisoned(element) {
        let kind = format_kind_of(ctype)?;
        let Element::Container(container) = element else {
            unreachable!("foster candidate checked above");
        };
        let tail_mark = span_list_close_tail_of(container.attributes());
        let children = mem::take(container.elements_mut());
        let mut orphaned = Vec::with_capacity(children.len());
        let mut rest = children.into_iter().peekable();
        while let Some(element) = rest.next() {
            let is_list = matches!(
                &element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            );
            orphaned.push(element);
            if is_list {
                while matches!(
                    rest.peek(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    rest.next();
                }
            }
        }
        if let Some(tail_mark) = tail_mark {
            let marker = match tail_mark {
                SpanListCloseTail::Break => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
                SpanListCloseTail::Bare => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
                SpanListCloseTail::Lead => WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
                SpanListCloseTail::Blank => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
                SpanListCloseTail::Fold => WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER,
            };
            for element in orphaned.iter_mut() {
                if let Element::List { attributes, .. } = element {
                    attributes.insert(marker, Cow::Borrowed(""));
                }
            }
        }
        let (open_marker, close_marker) = match kind {
            InlineFormatKind::Strikethrough => ("—", "—"),
            _ => (kind.open_marker(), kind.close_marker()),
        };
        let mut output = Vec::with_capacity(orphaned.len() + 2);
        output.push(Element::Text(Cow::Borrowed(open_marker)));
        output.extend(orphaned);
        output.push(Element::Text(Cow::Borrowed(close_marker)));
        return Some(output);
    }
    let Element::Container(container) = element else {
        unreachable!("foster candidate checked above");
    };
    // Same spanin tail hand-off as for segmented format pairs.
    let tail_mark = span_list_close_tail_of(container.attributes());
    let understrike_tail_mark = understrike_list_close_tail_of(container.attributes());
    let span_blank = span_blank_tail_of(container.attributes());
    let understrike_blank = understrike_tail_blank_of(container.attributes());
    let stops_at_list = container
        .attributes()
        .get()
        .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER);
    let children = mem::take(container.elements_mut());
    let mut children = children;
    let list_index = children
        .iter()
        .position(|child| {
            matches!(
                child,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        })
        .expect("explicit list");
    // The own-line opener of the pair (the prefix is all breaks and
    // whitespace): live renders that leading chunk as a paragraph chunk.
    // Keep it, marked like the segmented path's first pre-list segment.
    let prefix: Vec<Element<'t>> = children.drain(..list_index).collect();
    let mut output = Vec::with_capacity(prefix.len() + 1);
    if !prefix.is_empty() {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER, Cow::Borrowed(""));
        if stops_at_list {
            // The fostered prefix is this stopped pair's pre-list segment, so
            // lowering must leave the enclosing span/size scope's istack entry
            // in place (see `stopped_pre_segment`): live re-opens that scope
            // inside the list items. Without the marker the prefix lowering
            // pops the entry it shares with the enclosing scope and the scope
            // is dropped at the list.
            attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        }
        output.push(Element::Container(Container::new(
            ctype, prefix, attributes,
        )));
    }
    let mut list = children.remove(0);
    if !stops_at_list {
        wrap_explicit_list_items(&mut list, ctype);
    } else if let Element::List { attributes, .. } = &mut list {
        // The foster applies only when the pair holds nothing but breaks and
        // the list, so a stopped pair here has no post-list segment: live
        // retires the enclosing span/size scope right after the item reopen
        // (the continuation is first-list-only).
        attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
    }
    if let Some(tail_mark) = tail_mark
        && !matches!(tail_mark, SpanListCloseTail::Fold)
        && let Element::List { attributes, .. } = &mut list
    {
        let marker = match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Blank => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
            SpanListCloseTail::Fold => unreachable!("fold skipped above"),
        };
        attributes.insert(marker, Cow::Borrowed(""));
    }
    if let Some(tail_mark) = understrike_tail_mark
        && let Element::List { attributes, .. } = &mut list
    {
        let marker = match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Fold => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
            SpanListCloseTail::Blank => {
                unreachable!("blank tails only stamp the span family")
            }
        };
        attributes.insert(marker, Cow::Borrowed(""));
    }
    if span_blank && let Element::List { attributes, .. } = &mut list {
        attributes.insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER, Cow::Borrowed(""));
    }
    if understrike_blank && let Element::List { attributes, .. } = &mut list {
        attributes.insert(
            WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
            Cow::Borrowed(""),
        );
    }
    let post_blank_gap = take_post_blank_gap_mark(&mut list);
    output.push(list);
    if post_blank_gap {
        output.push(Element::Container(Container::new(
            ctype,
            vec![Element::LineBreak],
            AttributeMap::new(),
        )));
    }
    Some(output)
}

pub(super) fn lower_foster<'t>(
    elements: &mut Vec<Element<'t>>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
) {
    lower_cell_like_inner(elements, valid, ordinal, active, bib, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{AttributeMap, ListItem, ListType};
    use std::borrow::Cow;

    #[test]
    fn trim_fostered_list_item_spaces_trims_text_and_skips_nested_items() {
        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            items: vec![
                ListItem::Elements {
                    elements: vec![Element::Text(Cow::Owned("value  ".to_owned()))],
                    attributes: AttributeMap::new(),
                },
                ListItem::SubList {
                    element: Box::new(Element::LineBreak),
                },
            ],
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        trim_fostered_list_item_spaces(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::List { items, .. }
                if matches!(
                    &items[0],
                    ListItem::Elements { elements, .. }
                        if matches!(
                            elements.as_slice(),
                            [Element::Text(text)] if text.as_ref() == "value"
                        )
                )
        ));
    }
}
