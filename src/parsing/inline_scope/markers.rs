use super::*;

pub(crate) const WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE: &str =
    "data-ftml-score-span-own-line";

pub(super) const WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER: &str =
    "data-ftml-preserve-trailing-space";

pub(crate) const WIKIDOT_SCORE_ANCHOR_ATTRIBUTE: &str = "data-ftml-score-anchor";

pub(crate) const WIKIDOT_SCORE_BARE_AFTER_BLOCK_ATTRIBUTE: &str =
    "data-ftml-score-bare-after-block";

pub(crate) const WIKIDOT_SCORE_ANCHOR_AFTER_LIST_ATTRIBUTE: &str =
    "data-ftml-score-anchor-after-list";

pub(crate) const WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE: &str =
    "data-ftml-score-anchor-after-anchor-break";

pub(crate) const WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE: &str =
    "data-ftml-score-anchor-after-anchor-blank";

pub(crate) const WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE: &str =
    "data-ftml-score-anchor-own-line";

pub(crate) const WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE: &str =
    "data-ftml-literal-nested-anchor";

pub(crate) const WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE: &str =
    "data-ftml-score-keep-prev-break";

pub(crate) const WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE: &str =
    "data-ftml-score-keep-close-break";

pub(crate) const WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE: &str =
    "data-ftml-score-keep-trail-break";

pub(crate) const TREE_FEAT_ANCHOR_OPEN: u32 = 1 << 0;

pub(crate) const TREE_FEAT_SPAN: u32 = 1 << 1;

pub(crate) const TREE_FEAT_EXPLICIT_LIST: u32 = 1 << 2;

pub(crate) const TREE_FEAT_LIST: u32 = 1 << 3;

pub(crate) const TREE_FEAT_FOSTER: u32 = 1 << 4;

pub(crate) const TREE_FEAT_COLLAPSIBLE: u32 = 1 << 5;

pub(crate) const TREE_FEAT_BLOCKQUOTE: u32 = 1 << 6;

pub(crate) const TREE_FEAT_HEADER: u32 = 1 << 7;

pub(crate) const TREE_FEAT_LITERAL_TEXT: u32 = 1 << 8;

pub(crate) const TREE_FEAT_CROSSED_TAIL: u32 = 1 << 9;

/// A span-content format pair that closed beyond an explicit list (spanin
/// family): which tail shape the following span-content paragraph yields.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpanListCloseTail {
    Break,
    Bare,
    /// Span-content text on the line after the close (exactly one
    /// intervening line break, whitespace aside): the after-list paragraph
    /// keeps the scope's inline run, renders bare inside the scope, and
    /// carries an inserted leading break (live `<span><br>\ny<br></span>`).
    Lead,
    /// The stopped pair's post-list segment has content (the fold shape):
    /// the after-list paragraph renders bare and the enclosing inline
    /// scopes (span/size/anchor) are retired there, so the post segment
    /// renders inside the scope and everything after it outside — live
    /// closes the scope at the pair's close marker.
    Fold,
    /// A blank gap then an explicit list follows the close: live drops
    /// the tail entirely (no break, no paragraph). The rewrite pass
    /// removes the trapped break-only run.
    Blank,
}

pub(super) fn span_list_close_tail_of(
    attributes: &AttributeMap<'_>,
) -> Option<SpanListCloseTail> {
    let map = attributes.get();
    if map.contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER) {
        Some(SpanListCloseTail::Break)
    } else if map.contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER) {
        Some(SpanListCloseTail::Lead)
    } else if map.contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER) {
        Some(SpanListCloseTail::Bare)
    } else if map.contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER) {
        Some(SpanListCloseTail::Fold)
    } else if map.contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER) {
        Some(SpanListCloseTail::Blank)
    } else {
        None
    }
}

pub(super) fn strip_span_list_close_tail_markers(attributes: &mut AttributeMap<'_>) {
    attributes.remove(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER);
    attributes.remove(WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER);
    attributes.remove(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER);
    attributes.remove(WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER);
    attributes.remove(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER);
}

/// Whether the list carries a blank-gap spanin tail: a bold/italics pair
/// crossed the list and the gap after its closer held a blank line, so the
/// post-list tail keeps the blank break inside the scope (sptail). Shares
/// the fr73 drop string; every consumer gates on tail content (break-only
/// tails stay for the rewrite pass to drop).
pub(super) fn span_blank_tail_of(attributes: &AttributeMap<'_>) -> bool {
    attributes
        .get()
        .contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER)
}

/// The stopped underline/strikethrough sibling of the spanin tail: which
/// bare post-list tail shape the following scope-content paragraph yields.
/// `Break` materialises a bare `<br>`; `Bare` renders adjacent content
/// bare with no scope tags; `Lead` renders line-after content bare with an
/// inserted leading break and no scope tags; `Fold` covers a content-bearing
/// post-list segment: the segment renders inside the scope, the following
/// paragraph renders bare with the enclosing scope retired.
pub(super) fn understrike_list_close_tail_of(
    attributes: &AttributeMap<'_>,
) -> Option<SpanListCloseTail> {
    let map = attributes.get();
    if map.contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER) {
        Some(SpanListCloseTail::Break)
    } else if map.contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER) {
        Some(SpanListCloseTail::Bare)
    } else if map.contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER) {
        Some(SpanListCloseTail::Lead)
    } else if map.contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER) {
        Some(SpanListCloseTail::Fold)
    } else {
        None
    }
}

pub(super) fn strip_understrike_list_close_tail_markers(
    attributes: &mut AttributeMap<'_>,
) {
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER);
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER);
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER);
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER);
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER);
}

/// Whether the list carries the blank-gap companion of a stopped fold tail:
/// the gap after the stopped pair's closer held a blank line (sptail).
pub(super) fn understrike_tail_blank_of(attributes: &AttributeMap<'_>) -> bool {
    attributes
        .get()
        .contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER)
}

/// The inverse strong-x sibling of the spanin tail: a span/size scope
/// inside a format pair closed beyond the list the pair crosses. `Break`
/// renders the following paragraph bare with a leading break; `Bare`
/// renders it bare with no inserted leading break.
pub(super) fn format_label_list_close_tail_of(
    attributes: &AttributeMap<'_>,
) -> Option<SpanListCloseTail> {
    let map = attributes.get();
    if map.contains_key(WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK_MARKER) {
        Some(SpanListCloseTail::Break)
    } else if map.contains_key(WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BARE_MARKER) {
        Some(SpanListCloseTail::Bare)
    } else {
        None
    }
}

pub(super) fn strip_format_label_list_close_tail_markers(
    attributes: &mut AttributeMap<'_>,
) {
    attributes.remove(WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK_MARKER);
    attributes.remove(WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BARE_MARKER);
}

/// Whether `element` is a styled pre-list segment of a stopped format pair
/// (underline/strikethrough in a span/size/anchor body, bold/italics in an
/// anchor body). Its lowering must not pop the enclosing scope's istack
/// entry: the scope survives into the list items on live for span/size
/// bodies (unlike an ordinary segment, which ends the scope). The marker is
/// the decision record — the format kinds carrying it are exactly the
/// stopped shapes `mark_format_stop_at_list` stamps, never rendered.
pub(super) fn stopped_pre_segment(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => container
            .attributes()
            .get()
            .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER),
        Element::Color(color) => {
            let ColorElement { attributes, .. } = color.as_ref();
            attributes
                .get()
                .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER)
        }
        _ => false,
    }
}

pub(super) fn clear_stop_marker(element: &mut Element<'_>) {
    match element {
        Element::Container(container) => {
            container
                .attributes_mut()
                .remove(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER);
        }
        Element::Color(color) => {
            let ColorElement { attributes, .. } = color.as_mut();
            attributes.remove(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER);
        }
        _ => {}
    }
}

pub(super) fn format_label_inside_segment(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    format_kind_of(container.ctype()).is_some()
        && container
            .attributes()
            .get()
            .contains_key(WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER)
}

pub(super) fn clear_format_label_inside_marker(element: &mut Element<'_>) {
    if let Element::Container(container) = element {
        container
            .attributes_mut()
            .remove(WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER);
    }
}

pub(super) fn take_post_blank_gap_mark(list: &mut Element<'_>) -> bool {
    if let Element::List { attributes, .. } = list
        && attributes
            .get()
            .contains_key(WIKIDOT_LIST_POST_BLANK_GAP_MARKER)
    {
        attributes.remove(WIKIDOT_LIST_POST_BLANK_GAP_MARKER);
        return true;
    }
    false
}

pub(crate) fn format_open_marker(text: &str) -> bool {
    matches!(text, "**" | "//" | "__" | "^^" | ",," | "--" | "{{" | "—")
        || (text.len() >= 4 && text.starts_with("##") && text.ends_with('|'))
}

pub(super) fn pending_starts_with_format_marker(pending: &[Element<'_>]) -> bool {
    matches!(
        pending.first(),
        Some(Element::Text(text)) if format_open_marker(text.as_ref())
    ) && !pending.iter().any(|element| {
        matches!(
            element,
            Element::Container(container) if format_kind_of(container.ctype()).is_some()
        )
    })
}

/// Whether a pending pre-list run is the content-led head of a rejected
/// crossed format pair: it ends with a bare format marker run (the pair's
/// closer) after visible content, and contains no format container of its
/// own. Live p-wraps these before a warranting explicit list
/// (`span-cross-align-notable` family) exactly like marker-first heads.
pub(super) fn pending_ends_with_bare_marker(pending: &[Element<'_>]) -> bool {
    let mut rest = pending.iter().rev().filter(|element| {
        !matches!(element, Element::LineBreak | Element::LineBreaks(_))
    });
    match rest.next() {
        Some(Element::Text(text)) if format_open_marker(text.as_ref()) => {}
        _ => return false,
    }
    pending.iter().any(|element| {
        matches!(element, Element::Text(text)
            if !text.trim().is_empty() && !format_open_marker(text.as_ref()))
    }) && !pending.iter().any(|element| {
        matches!(
            element,
            Element::Container(container) if format_kind_of(container.ctype()).is_some()
        )
    })
}

pub(super) fn sequence_has_chunk_prefix_marker(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::Container(container) => {
            container
                .attributes()
                .get()
                .contains_key(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER)
                || sequence_has_chunk_prefix_marker(container.elements())
        }
        _ => false,
    })
}

pub(super) fn strip_control_only_list_item_markers(items: &mut [ListItem<'_>]) {
    for item in items {
        match item {
            ListItem::Elements { attributes, .. } => {
                attributes.remove(crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER);
            }
            ListItem::SubList { element } => {
                if let Element::List { items, .. } = element.as_mut() {
                    strip_control_only_list_item_markers(items);
                }
            }
        }
    }
}

pub(crate) fn strip_wikidot_list_markers<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        if let Element::List {
            items, attributes, ..
        } = element
        {
            attributes.remove(WIKIDOT_POST_LIST_BLANK_GAP_MARKER);
            for item in items.iter_mut() {
                if let ListItem::Elements { attributes, .. } = item {
                    attributes.remove(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER);
                }
            }
        }
        visit_children_mut(element, &mut strip_wikidot_list_markers);
    }
}

pub(crate) fn strip_post_list_blank_gap_markers<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        if let Element::List { attributes, .. } = element {
            attributes.remove(WIKIDOT_POST_LIST_BLANK_GAP_MARKER);
        } else if let Element::Container(container) = element
            && container.ctype() == ContainerType::Div
        {
            container
                .attributes_mut()
                .remove(crate::tree::WIKIDOT_SCORED_DIV_MARKER);
        }
        visit_children_mut(element, &mut |children| {
            strip_post_list_blank_gap_markers(children);
        });
    }
}

pub(crate) fn strip_list_item_blank_line_markers<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        if let Element::List { items, .. } = element {
            for item in items.iter_mut() {
                if let ListItem::Elements { attributes, .. } = item {
                    attributes.remove(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER);
                }
            }
        }
        visit_children_mut(element, &mut |children| {
            strip_list_item_blank_line_markers(children);
        });
    }
}

/// An explicit list carrying a post-list inline-scope tail mark
/// (`data-ftml-{span,understrike,format-label}-list-close-tail-*`): the parse
/// layer's record of where live closes (or keeps) the enclosing inline scope
/// after a format pair crossing the list, and where the tail line's break lands.
pub(super) fn is_tail_marked_list(element: &Element<'_>) -> bool {
    let Element::List { attributes, .. } = element else {
        return false;
    };
    span_list_close_tail_of(attributes).is_some()
        || understrike_list_close_tail_of(attributes).is_some()
        || format_label_list_close_tail_of(attributes).is_some()
        // Sptail blank tails route the same way; the structural predicate
        // below only covers the unmarked (plain span/size) shapes.
        || span_blank_tail_of(attributes)
        || understrike_tail_blank_of(attributes)
}

pub(super) fn mark_retained_empty_list_items<'t>(
    items: &mut [ListItem<'t>],
    flags: &mut impl Iterator<Item = bool>,
) {
    for item in items {
        match item {
            ListItem::Elements {
                attributes,
                elements,
            } => {
                if flags.next().unwrap_or(false) {
                    elements.clear();
                    attributes.insert(
                        crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER,
                        Cow::Borrowed(""),
                    );
                }
            }
            ListItem::SubList { element } => {
                if let Element::List { items, .. } = element.as_mut() {
                    mark_retained_empty_list_items(items, flags);
                }
            }
        }
    }
}

#[cfg(test)]
mod targeted_marker_tests {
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

    #[test]
    fn clear_stop_marker_ignores_non_scope_elements() {
        let mut plain = Element::Text(cow!("plain"));
        clear_stop_marker(&mut plain);
        assert_eq!(plain, Element::Text(cow!("plain")));

        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        let mut container = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            Vec::new(),
            attributes.clone(),
        )));
        clear_stop_marker(&mut container);
        let container = test_container(&container).unwrap();
        assert!(
            !container
                .attributes()
                .get()
                .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER)
        );

        let mut color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: Vec::new(),
            attributes,
        }));
        clear_stop_marker(&mut color);
        let attributes = test_color_attributes(&color).unwrap();
        assert!(
            !attributes
                .get()
                .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER)
        );
    }

    #[test]
    fn strip_control_only_markers_skips_non_list_sublist_elements() {
        let mut items = vec![
            ListItem::SubList {
                element: Box::new(Element::Text(cow!("plain"))),
            },
            ListItem::SubList {
                element: Box::new(list(vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![Element::Text(cow!("item"))]),
                }])),
            },
        ];
        strip_control_only_list_item_markers(&mut items);
    }

    #[test]
    fn mark_retained_empty_items_skips_non_list_sublist_elements() {
        let mut items = vec![
            ListItem::SubList {
                element: Box::new(Element::Text(cow!("plain"))),
            },
            ListItem::SubList {
                element: Box::new(list(vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![Element::Text(cow!("item"))]),
                }])),
            },
            ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![Element::Text(cow!("retained"))]),
            },
        ];
        let mut flags = [false, true].into_iter();
        mark_retained_empty_list_items(&mut items, &mut flags);
        let elements = test_item_elements(&items[2]).unwrap();
        assert!(elements.is_empty());
    }
}
