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
            Element::Partial(PartialElement::WikidotFoster(tail)) => {
                spliced.extend(*tail)
            }
            element => spliced.push(element),
        }
    }
    *elements = spliced;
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
    let Element::Container(container) = element else {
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
    let poisoned = container.elements().iter().any(|child| {
        subtree_contains_native_list(child)
            || (matches!(
                child,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            ) && (subtree_contains_flow_block(child)
                || subtree_contains_blank_line_item(child)
                || subtree_contains_early_pairing_block(child)))
    });
    if poisoned {
        let kind = format_kind_of(ctype)?;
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
        output.push(Element::Container(Box::new(Container::new(
            ctype, prefix, attributes,
        ))));
    }
    let mut list = children.remove(0);
    if !stops_at_list {
        wrap_explicit_list_items(&mut list, ctype);
    }
    let post_blank_gap = take_post_blank_gap_mark(&mut list);
    if let Element::List { attributes, .. } = &mut list {
        if stops_at_list {
            // The foster applies only when the pair holds nothing but breaks and
            // the list, so a stopped pair here has no post-list segment: live
            // retires the enclosing span/size scope right after the item reopen
            // (the continuation is first-list-only).
            attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        }
        match tail_mark {
            Some(SpanListCloseTail::Break) => {
                attributes
                    .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER, Cow::Borrowed(""));
            }
            Some(SpanListCloseTail::Bare) => {
                attributes
                    .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER, Cow::Borrowed(""));
            }
            Some(SpanListCloseTail::Lead) => {
                attributes
                    .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER, Cow::Borrowed(""));
            }
            Some(SpanListCloseTail::Blank) => {
                attributes
                    .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER, Cow::Borrowed(""));
            }
            Some(SpanListCloseTail::Fold) | None => {}
        }
        match understrike_tail_mark {
            Some(SpanListCloseTail::Break) => {
                attributes.insert(
                    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER,
                    Cow::Borrowed(""),
                );
            }
            Some(SpanListCloseTail::Bare) => {
                attributes.insert(
                    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER,
                    Cow::Borrowed(""),
                );
            }
            Some(SpanListCloseTail::Lead) => {
                attributes.insert(
                    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER,
                    Cow::Borrowed(""),
                );
            }
            Some(SpanListCloseTail::Fold) => {
                attributes.insert(
                    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
                    Cow::Borrowed(""),
                );
            }
            Some(SpanListCloseTail::Blank) | None => {}
        }
        if span_blank {
            attributes
                .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER, Cow::Borrowed(""));
        }
        if understrike_blank {
            attributes.insert(
                WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
                Cow::Borrowed(""),
            );
        }
    }
    output.push(list);
    if post_blank_gap {
        output.push(Element::Container(Box::new(Container::new(
            ctype,
            vec![Element::LineBreak],
            AttributeMap::new(),
        ))));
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
mod targeted_foster_tests {
    use super::*;

    fn list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(elements),
        }
    }

    fn format_element(
        ctype: ContainerType,
        attributes: AttributeMap<'static>,
        children: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(ctype, children, attributes)))
    }

    #[test]
    fn foster_poisoned_list_stamps_each_span_tail_marker() {
        for marker in [
            WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
            WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
            WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER,
        ] {
            let mut attributes = AttributeMap::new();
            attributes.insert(marker, Cow::Borrowed(""));
            let mut element = format_element(
                ContainerType::Italics,
                attributes,
                vec![list(vec![item(vec![Element::HorizontalRule])])],
            );
            let output = foster_sole_explicit_list(&mut element)
                .expect("poisoned foster candidate was not rewritten");
            assert_eq!(output.len(), 3);
            let attributes = test_list_attributes(&output[1]).unwrap();
            assert!(attributes.get().contains_key(marker));
        }
    }

    #[test]
    fn foster_unpoisoned_list_stamps_lead_and_blank_span_tails() {
        let mut lead_attributes = AttributeMap::new();
        lead_attributes
            .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER, Cow::Borrowed(""));
        let mut lead = format_element(
            ContainerType::Italics,
            lead_attributes,
            vec![list(vec![item(vec![Element::Text(cow!("body"))])])],
        );
        let lead_output = foster_sole_explicit_list(&mut lead)
            .expect("lead-tail foster candidate was not rewritten");
        let attributes = test_list_attributes(&lead_output[0]).unwrap();
        assert!(
            attributes
                .get()
                .contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER)
        );

        let mut blank_attributes = AttributeMap::new();
        blank_attributes
            .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER, Cow::Borrowed(""));
        let mut blank = format_element(
            ContainerType::Italics,
            blank_attributes,
            vec![list(vec![item(vec![Element::Text(cow!("body"))])])],
        );
        let blank_output = foster_sole_explicit_list(&mut blank)
            .expect("blank-tail foster candidate was not rewritten");
        let attributes = test_list_attributes(&blank_output[0]).unwrap();
        assert!(
            attributes
                .get()
                .contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER)
        );
    }

    #[test]
    fn foster_stopped_and_understrike_fold_lists_stamp_markers() {
        let mut stopped_attributes = AttributeMap::new();
        stopped_attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        let mut stopped = format_element(
            ContainerType::Italics,
            stopped_attributes,
            vec![list(vec![item(vec![Element::Text(cow!("body"))])])],
        );
        let stopped_output = foster_sole_explicit_list(&mut stopped)
            .expect("stopped foster candidate was not rewritten");
        let attributes = test_list_attributes(&stopped_output[0]).unwrap();
        assert!(
            attributes
                .get()
                .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER)
        );

        let mut fold_attributes = AttributeMap::new();
        fold_attributes.insert(
            WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
            Cow::Borrowed(""),
        );
        let mut fold = format_element(
            ContainerType::Underline,
            fold_attributes,
            vec![list(vec![item(vec![Element::Text(cow!("body"))])])],
        );
        let fold_output = foster_sole_explicit_list(&mut fold)
            .expect("understrike fold foster candidate was not rewritten");
        let attributes = test_list_attributes(&fold_output[0]).unwrap();
        assert!(
            attributes
                .get()
                .contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER)
        );
    }

    #[test]
    fn foster_unpoisoned_understrike_blank_list_stamps_marker() {
        let mut attributes = AttributeMap::new();
        attributes.insert(
            WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
            Cow::Borrowed(""),
        );
        let mut element = format_element(
            ContainerType::Underline,
            attributes,
            vec![list(vec![item(vec![text!("body")])])],
        );
        let output = foster_sole_explicit_list(&mut element)
            .expect("understrike blank foster candidate was not rewritten");
        let attributes = test_list_attributes(&output[0]).unwrap();
        assert!(
            attributes
                .get()
                .contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER)
        );
    }

    #[test]
    fn foster_unpoisoned_lists_stamp_break_and_understrike_tails() {
        for (ctype, marker) in [
            (
                ContainerType::Italics,
                WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
            ),
            (
                ContainerType::Italics,
                WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
            ),
            (
                ContainerType::Underline,
                WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER,
            ),
            (
                ContainerType::Underline,
                WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER,
            ),
            (
                ContainerType::Underline,
                WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER,
            ),
            (
                ContainerType::Underline,
                WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
            ),
        ] {
            let mut attributes = AttributeMap::new();
            attributes.insert(marker, Cow::Borrowed(""));
            let mut element = format_element(
                ctype,
                attributes,
                vec![list(vec![item(vec![text!("body")])])],
            );

            let output = foster_sole_explicit_list(&mut element)
                .expect("unpoisoned foster candidate was not rewritten");

            assert!(
                test_list_attributes(&output[0])
                    .unwrap()
                    .get()
                    .contains_key(marker)
            );
        }
    }
}
