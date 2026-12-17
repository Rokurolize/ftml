use super::*;

pub(crate) const WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE: &str =
    "data-ftml-score-span-own-line";

pub(super) const WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER: &str =
    "data-ftml-preserve-trailing-space";

pub(crate) const WIKIDOT_SCORE_ANCHOR_ATTRIBUTE: &str = "data-ftml-score-anchor";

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
        Element::Color { attributes, .. } => attributes
            .get()
            .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER),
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
        Element::Color { attributes, .. } => {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum LegacyEmptyAtomKind {
    Span,
    Size,
    Raw,
}

#[derive(Clone)]
struct LegacyEmptyAtom<'t> {
    kind: LegacyEmptyAtomKind,
    attributes: AttributeMap<'t>,
    children: Vec<LegacyEmptyNode<'t>>,
    whitespace: bool,
}

#[derive(Clone)]
enum LegacyEmptyNode<'t> {
    Space { line_break: bool },
    Atom(LegacyEmptyAtom<'t>),
}

enum LegacyEmptyParagraphKind<'t> {
    Drop,
    PreserveFlat,
    PreserveOuter(LegacyEmptyAtom<'t>),
}

fn legacy_atom_is_protected(atom: &LegacyEmptyAtom<'_>) -> bool {
    let attrs = atom.attributes.get();
    attrs.contains_key("id")
        || attrs.contains_key("name")
        || attrs.contains_key("data-ftml-score-span")
}

fn legacy_nodes_contain_protected_wrapper(nodes: &[LegacyEmptyNode<'_>]) -> bool {
    nodes.iter().any(|node| match node {
        LegacyEmptyNode::Space { .. } => false,
        LegacyEmptyNode::Atom(atom) => {
            legacy_atom_is_protected(atom)
                || legacy_nodes_contain_protected_wrapper(&atom.children)
        }
    })
}

fn legacy_text_is_space(text: &str) -> bool {
    text.chars()
        .all(|character| character.is_ascii_whitespace())
}

fn legacy_head_has_space(head: &str) -> bool {
    let after = head.rsplit_once("]]").map_or(head, |(_, tail)| tail);
    after
        .chars()
        .any(|character| matches!(character, ' ' | '\t'))
}

fn parse_legacy_empty_nodes<'t>(
    elements: &[Element<'t>],
    index: &mut usize,
    closing: Option<LegacyEmptyAtomKind>,
) -> Option<Vec<LegacyEmptyNode<'t>>> {
    let mut nodes = Vec::new();
    while let Some(element) = elements.get(*index) {
        *index += 1;
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(
                attributes,
                head_source,
                body_separator,
            )) => {
                if head_source.is_empty() {
                    return None;
                }
                let children = parse_legacy_empty_nodes(
                    elements,
                    index,
                    Some(LegacyEmptyAtomKind::Span),
                )?;
                let whitespace = *body_separator
                    || legacy_head_has_space(head_source)
                    || legacy_nodes_have_space(&children);
                nodes.push(LegacyEmptyNode::Atom(LegacyEmptyAtom {
                    kind: LegacyEmptyAtomKind::Span,
                    attributes: attributes.clone(),
                    children,
                    whitespace,
                }));
            }
            Element::Partial(PartialElement::InlineSizeOpen(style, head_source, _)) => {
                if head_source.is_empty() {
                    return None;
                }
                let children = parse_legacy_empty_nodes(
                    elements,
                    index,
                    Some(LegacyEmptyAtomKind::Size),
                )?;
                let mut attributes = AttributeMap::new();
                attributes.insert("style", style.clone());
                let whitespace = legacy_head_has_space(head_source)
                    || legacy_nodes_have_space(&children);
                nodes.push(LegacyEmptyNode::Atom(LegacyEmptyAtom {
                    kind: LegacyEmptyAtomKind::Size,
                    attributes,
                    children,
                    whitespace,
                }));
            }
            Element::Partial(PartialElement::InlineSpanClose(_))
                if closing == Some(LegacyEmptyAtomKind::Span) =>
            {
                return Some(nodes);
            }
            Element::Partial(PartialElement::InlineSizeClose(_))
                if closing == Some(LegacyEmptyAtomKind::Size) =>
            {
                return Some(nodes);
            }
            Element::Partial(PartialElement::InlineSpanClose(_))
            | Element::Partial(PartialElement::InlineSizeClose(_)) => return None,
            Element::Partial(PartialElement::WikidotEmptyInlineOwner) => {
                nodes.push(LegacyEmptyNode::Atom(LegacyEmptyAtom {
                    kind: LegacyEmptyAtomKind::Raw,
                    attributes: AttributeMap::new(),
                    children: Vec::new(),
                    whitespace: false,
                }));
            }
            Element::Raw(text) if legacy_text_is_space(text) => {
                nodes.push(LegacyEmptyNode::Atom(LegacyEmptyAtom {
                    kind: LegacyEmptyAtomKind::Raw,
                    attributes: AttributeMap::new(),
                    children: Vec::new(),
                    whitespace: false,
                }));
            }
            Element::Text(text) if legacy_text_is_space(text) => {
                nodes.push(LegacyEmptyNode::Space {
                    line_break: text.contains('\n'),
                });
            }
            Element::LineBreak | Element::LineBreaks(_) => {
                nodes.push(LegacyEmptyNode::Space { line_break: true });
            }
            _ => return None,
        }
    }
    if closing.is_some() {
        return None;
    }
    Some(nodes)
}

fn legacy_nodes_have_line_break(nodes: &[LegacyEmptyNode<'_>]) -> bool {
    nodes.iter().any(|node| match node {
        LegacyEmptyNode::Space { line_break } => *line_break,
        LegacyEmptyNode::Atom(atom) => legacy_nodes_have_line_break(&atom.children),
    })
}

fn legacy_nodes_have_space(nodes: &[LegacyEmptyNode<'_>]) -> bool {
    nodes.iter().any(|node| match node {
        LegacyEmptyNode::Space { .. } => true,
        LegacyEmptyNode::Atom(atom) => {
            atom.whitespace || legacy_nodes_have_space(&atom.children)
        }
    })
}

fn legacy_nodes_have_atom(nodes: &[LegacyEmptyNode<'_>]) -> bool {
    nodes
        .iter()
        .any(|node| matches!(node, LegacyEmptyNode::Atom(_)))
}

fn legacy_nodes_have_between_space(nodes: &[LegacyEmptyNode<'_>]) -> bool {
    let mut saw_atom = false;
    let mut space_after = false;
    for node in nodes {
        match node {
            LegacyEmptyNode::Space { .. } => {
                if saw_atom {
                    space_after = true;
                }
            }
            LegacyEmptyNode::Atom(_) => {
                if saw_atom && space_after {
                    return true;
                }
                saw_atom = true;
                space_after = false;
            }
        }
    }
    false
}

fn classify_legacy_empty_nodes<'t>(
    nodes: &[LegacyEmptyNode<'t>],
) -> Option<LegacyEmptyParagraphKind<'t>> {
    let atoms: Vec<&LegacyEmptyAtom<'t>> = nodes
        .iter()
        .filter_map(|node| match node {
            LegacyEmptyNode::Atom(atom) => Some(atom),
            LegacyEmptyNode::Space { .. } => None,
        })
        .collect();
    if atoms.is_empty() {
        return None;
    }
    if atoms.len() == 1 {
        let atom = atoms[0];
        if atom.kind != LegacyEmptyAtomKind::Raw
            && legacy_nodes_have_atom(&atom.children)
            && legacy_nodes_have_between_space(&atom.children)
        {
            return Some(LegacyEmptyParagraphKind::PreserveOuter(atom.clone()));
        }
        return Some(LegacyEmptyParagraphKind::Drop);
    }
    let between_space = legacy_nodes_have_between_space(nodes);
    let later_whitespace = atoms[1..]
        .iter()
        .any(|atom| atom.whitespace || legacy_nodes_have_space(&atom.children));
    if between_space || later_whitespace {
        Some(LegacyEmptyParagraphKind::PreserveFlat)
    } else {
        Some(LegacyEmptyParagraphKind::Drop)
    }
}

fn legacy_preserved_line_breaks(nodes: &[LegacyEmptyNode<'_>]) -> Vec<Element<'static>> {
    let mut output = Vec::new();
    for node in nodes {
        if let LegacyEmptyNode::Space { line_break: true } = node {
            output.push(Element::LineBreak);
        }
    }
    output
}

fn retain_legacy_empty_inline_wrapper<'t>(atom: &LegacyEmptyAtom<'t>) -> Element<'t> {
    let ctype = match atom.kind {
        LegacyEmptyAtomKind::Size => ContainerType::Size,
        LegacyEmptyAtomKind::Span | LegacyEmptyAtomKind::Raw => ContainerType::Span,
    };
    let mut attributes = atom.attributes.clone();
    attributes.insert("data-ftml-retain-control-format", Cow::Borrowed(""));
    Element::Container(Container::new(ctype, Vec::new(), attributes))
}

fn trim_legacy_leading_empty_controls(elements: &mut Vec<Element<'_>>) {
    let mut remove_prefix = 0usize;
    while remove_prefix < elements.len() {
        match &elements[remove_prefix] {
            Element::Partial(PartialElement::WikidotEmptyInlineOwner) => {
                remove_prefix += 1;
            }
            Element::Partial(
                PartialElement::InlineSpanOpen(..) | PartialElement::InlineSizeOpen(..),
            ) => {
                let Some(wrapper) =
                    find_legacy_inline_wrapper_close(elements, remove_prefix)
                else {
                    break;
                };
                let close = wrapper.close;
                if wrapper.attributes.get().contains_key("id")
                    || wrapper.attributes.get().contains_key("name")
                    || wrapper
                        .attributes
                        .get()
                        .contains_key("data-ftml-score-span")
                {
                    break;
                }
                let mut inner_index = 0;
                let inner_ok = parse_legacy_empty_nodes(
                    &elements[remove_prefix + 1..close],
                    &mut inner_index,
                    None,
                )
                .is_some()
                    && inner_index == close - remove_prefix - 1;
                if !inner_ok {
                    break;
                }
                remove_prefix = close + 1;
            }
            _ => break,
        }
    }
    if remove_prefix == 0 {
        return;
    }
    let mut rest = elements.split_off(remove_prefix);
    let mut index = 0;
    while index < rest.len() {
        match &mut rest[index] {
            Element::Text(text) => {
                let new = text.trim_start_matches([' ', '\t']);
                if new.len() == text.len() {
                    break;
                }
                *text = Cow::Owned(new.to_owned());
                index += usize::from(text.is_empty());
            }
            element if legacy_zero_output_partial(element) => index += 1,
            _ => break,
        }
    }
    rest.retain(|element| !matches!(element, Element::Text(text) if text.is_empty()));
    *elements = rest;
}

pub(super) fn prepare_legacy_empty_inline_controls<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        match element {
            Element::Container(container) => {
                match container.ctype() {
                    ContainerType::Paragraph => {
                        let mut index = 0;
                        if let Some(nodes) = parse_legacy_empty_nodes(
                            container.elements(),
                            &mut index,
                            None,
                        ) && index == container.elements().len()
                            && !legacy_nodes_contain_protected_wrapper(&nodes)
                            && let Some(kind) = classify_legacy_empty_nodes(&nodes)
                        {
                            match kind {
                                LegacyEmptyParagraphKind::Drop => {
                                    if container.attributes().get().contains_key(
                                        WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER,
                                    ) {
                                        container.elements_mut().clear();
                                    }
                                }
                                LegacyEmptyParagraphKind::PreserveFlat => {
                                    let breaks = legacy_preserved_line_breaks(&nodes);
                                    *container.elements_mut() = breaks;
                                    container.attributes_mut().insert(
                                        WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER,
                                        Cow::Borrowed(""),
                                    );
                                }
                                LegacyEmptyParagraphKind::PreserveOuter(atom) => {
                                    *container.elements_mut() =
                                        vec![retain_legacy_empty_inline_wrapper(&atom)];
                                    container.attributes_mut().insert(
                                        WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER,
                                        Cow::Borrowed(""),
                                    );
                                }
                            }
                            continue;
                        }
                        simplify_legacy_visible_empty_wrappers(container.elements_mut());
                    }
                    ContainerType::Header(_) => {
                        let mut index = 0;
                        if let Some(nodes) = parse_legacy_empty_nodes(
                            container.elements(),
                            &mut index,
                            None,
                        ) && index == container.elements().len()
                            && let Some(LegacyEmptyParagraphKind::PreserveFlat) =
                                classify_legacy_empty_nodes(&nodes)
                        {
                            let mut label_attributes = AttributeMap::new();
                            label_attributes.insert(
                                "data-ftml-retain-control-format",
                                Cow::Borrowed(""),
                            );
                            *container.elements_mut() =
                                vec![Element::Container(Container::new(
                                    ContainerType::HeadingLabel,
                                    Vec::new(),
                                    label_attributes,
                                ))];
                            continue;
                        }
                    }
                    ContainerType::Bold
                    | ContainerType::Italics
                    | ContainerType::Underline
                    | ContainerType::Strikethrough
                    | ContainerType::Superscript
                    | ContainerType::Subscript
                    | ContainerType::Monospace => {
                        let mut index = 0;
                        if let Some(nodes) = parse_legacy_empty_nodes(
                            container.elements(),
                            &mut index,
                            None,
                        ) && index == container.elements().len()
                            && let Some(LegacyEmptyParagraphKind::PreserveFlat) =
                                classify_legacy_empty_nodes(&nodes)
                        {
                            container.elements_mut().clear();
                            container.attributes_mut().insert(
                                "data-ftml-retain-control-format",
                                Cow::Borrowed(""),
                            );
                            continue;
                        }
                        trim_legacy_leading_empty_controls(container.elements_mut());
                    }
                    _ => {}
                }
                prepare_legacy_empty_inline_controls(container.elements_mut());
            }
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    match item {
                        ListItem::Elements {
                            attributes,
                            elements,
                        } => {
                            let mut index = 0;
                            if let Some(nodes) =
                                parse_legacy_empty_nodes(elements, &mut index, None)
                                && index == elements.len()
                                && let Some(kind) = classify_legacy_empty_nodes(&nodes)
                            {
                                match kind {
                                    LegacyEmptyParagraphKind::Drop => {}
                                    LegacyEmptyParagraphKind::PreserveFlat => {
                                        let breaks = legacy_preserved_line_breaks(&nodes);
                                        *elements = breaks;
                                        attributes.insert(
                                            crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER,
                                            Cow::Borrowed(""),
                                        );
                                    }
                                    LegacyEmptyParagraphKind::PreserveOuter(atom) => {
                                        *elements =
                                            vec![retain_legacy_empty_inline_wrapper(
                                                &atom,
                                            )];
                                        attributes.insert(
                                            crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER,
                                            Cow::Borrowed(""),
                                        );
                                    }
                                }
                            }
                            trim_legacy_leading_empty_controls(elements);
                            prepare_legacy_empty_inline_controls(elements);
                        }
                        ListItem::SubList { element } => {
                            let mut single = vec![std::mem::replace(
                                &mut **element,
                                Element::Text(Cow::Borrowed("")),
                            )];
                            prepare_legacy_empty_inline_controls(&mut single);
                            **element = single
                                .pop()
                                .expect("prepare preserves the single prepared element");
                        }
                    }
                }
            }
            Element::DefinitionList(items) => {
                for item in items.iter_mut() {
                    let mut index = 0;
                    if let Some(nodes) =
                        parse_legacy_empty_nodes(&item.key_elements, &mut index, None)
                        && index == item.key_elements.len()
                        && let Some(LegacyEmptyParagraphKind::PreserveFlat) =
                            classify_legacy_empty_nodes(&nodes)
                    {
                        item.key_string = Cow::Owned(format!(
                            "{}{}",
                            crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER,
                            item.key_string
                        ));
                        item.key_elements.clear();
                    } else {
                        prepare_legacy_empty_inline_controls(&mut item.key_elements);
                    }
                    prepare_legacy_empty_inline_controls(&mut item.value_elements);
                }
            }
            Element::Collapsible(collapsible) => {
                prepare_legacy_empty_inline_controls(&mut collapsible.elements);
            }
            Element::TabView(items) => {
                for item in items.iter_mut() {
                    match item {
                        TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
                            prepare_legacy_empty_inline_controls(&mut tab.elements);
                        }
                        TabViewItem::Content(elements) => {
                            prepare_legacy_empty_inline_controls(elements);
                        }
                    }
                }
            }
            Element::Color { elements, .. } | Element::Anchor { elements, .. } => {
                trim_legacy_leading_empty_controls(elements);
                prepare_legacy_empty_inline_controls(elements);
            }
            Element::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        prepare_legacy_empty_inline_controls(&mut cell.elements);
                    }
                }
            }
            _ => {}
        }
    }
}

fn paragraph_ends_with_literal_div_close(elements: &[Element<'_>]) -> bool {
    let mut tail = String::new();
    for element in elements.iter().rev() {
        match element {
            Element::Text(text) => {
                if tail.len() + text.len() > 8 {
                    let take = 8 - tail.len();
                    let mut split = text.len().saturating_sub(take);
                    while !text.is_char_boundary(split) {
                        split += 1;
                    }
                    let suffix = &text[split..];
                    tail = format!("{suffix}{tail}");
                    break;
                }
                tail = format!("{text}{tail}");
                if tail.len() >= 8 {
                    break;
                }
            }
            Element::LineBreak | Element::LineBreaks(_) => break,
            _ => break,
        }
    }
    tail.eq_ignore_ascii_case("[[/div]]")
}

fn unwrap_legacy_div_tail_paragraphs<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0usize;
    while index + 1 < elements.len() {
        let matches = matches!(
            (&elements[index], &elements[index + 1]),
            (
                Element::Container(container),
                Element::Container(next)
            ) if container.ctype() == ContainerType::Paragraph
                && container.attributes().get().is_empty()
                && next.ctype() == ContainerType::Div
                && paragraph_ends_with_literal_div_close(container.elements())
        );
        if matches && let Element::Container(container) = elements.remove(index) {
            let mut children: Vec<Element<'t>> = container.into();
            let drop_prev = elements.get(index.wrapping_sub(1)).is_some_and(
                |element| matches!(element, Element::Text(text) if text.as_ref() == "\n"),
            );
            if drop_prev {
                elements.remove(index - 1);
                index -= 1;
            }
            let count = children.len();
            elements.splice(index..index, children.drain(..));
            index += count;
        } else {
            index += 1;
        }
    }
}

pub(super) fn finalize_legacy_empty_definition_terms<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    unwrap_legacy_div_tail_paragraphs(elements);
    for element in elements.iter_mut() {
        if let Element::DefinitionList(items) = element {
            for item in items {
                if let Some(rest) = item
                    .key_string
                    .strip_prefix(crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER)
                    .map(str::to_owned)
                {
                    item.key_string = Cow::Owned(rest);
                    item.key_elements =
                        vec![Element::Partial(PartialElement::WikidotEmptyInlineOwner)];
                }
            }
        }
        visit_children_mut(element, &mut finalize_legacy_empty_definition_terms);
    }
}

struct LegacyInlineWrapperClose<'t> {
    close: usize,
    kind: LegacyEmptyAtomKind,
    attributes: AttributeMap<'t>,
    outer_whitespace: bool,
}

fn find_legacy_inline_wrapper_close<'t>(
    elements: &[Element<'t>],
    start: usize,
) -> Option<LegacyInlineWrapperClose<'t>> {
    let (opening_kind, attributes, outer_whitespace) = match elements.get(start)? {
        Element::Partial(PartialElement::InlineSpanOpen(
            attrs,
            head_source,
            body_separator,
        )) => {
            if head_source.is_empty() {
                return None;
            }
            (
                LegacyEmptyAtomKind::Span,
                attrs.clone(),
                *body_separator || legacy_head_has_space(head_source),
            )
        }
        Element::Partial(PartialElement::InlineSizeOpen(style, head_source, _)) => {
            if head_source.is_empty() {
                return None;
            }
            let mut attrs = AttributeMap::new();
            attrs.insert("style", style.clone());
            (
                LegacyEmptyAtomKind::Size,
                attrs,
                legacy_head_has_space(head_source),
            )
        }
        _ => return None,
    };
    let mut depth = 1usize;
    for (offset, element) in elements.iter().enumerate().skip(start + 1) {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..))
            | Element::Partial(PartialElement::InlineSizeOpen(..)) => depth += 1,
            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (opening_kind == LegacyEmptyAtomKind::Span).then_some(
                        LegacyInlineWrapperClose {
                            close: offset,
                            kind: opening_kind,
                            attributes,
                            outer_whitespace,
                        },
                    );
                }
            }
            Element::Partial(PartialElement::InlineSizeClose(_)) => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (opening_kind == LegacyEmptyAtomKind::Size).then_some(
                        LegacyInlineWrapperClose {
                            close: offset,
                            kind: opening_kind,
                            attributes,
                            outer_whitespace,
                        },
                    );
                }
            }
            _ => {}
        }
    }
    None
}
fn legacy_elements_visible(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => !text.trim().is_empty(),
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Partial(
            PartialElement::InlineSpanOpen(..)
            | PartialElement::InlineSpanClose(_)
            | PartialElement::InlineSizeOpen(..)
            | PartialElement::InlineSizeClose(_)
            | PartialElement::WikidotEmptyInlineOwner,
        ) => false,
        _ => true,
    }
}

fn legacy_span_wrapper<'t>(
    atom: &LegacyEmptyAtom<'t>,
    children: Vec<Element<'t>>,
) -> Element<'t> {
    let ctype = match atom.kind {
        LegacyEmptyAtomKind::Size => ContainerType::Size,
        LegacyEmptyAtomKind::Span | LegacyEmptyAtomKind::Raw => ContainerType::Span,
    };
    let mut attributes = atom.attributes.clone();
    attributes.insert("data-ftml-retain-control-format", Cow::Borrowed(""));
    if !children.is_empty() {
        attributes.insert("data-ftml-retain-empty-space", Cow::Borrowed(""));
    }
    Element::Container(Container::new(ctype, children, attributes))
}

fn legacy_zero_output_partial(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Partial(
            PartialElement::InlineSpanOpen(..)
                | PartialElement::InlineSpanClose(_)
                | PartialElement::InlineSizeOpen(..)
                | PartialElement::InlineSizeClose(_)
                | PartialElement::WikidotEmptyInlineOwner
        )
    )
}

fn trim_legacy_trailing_horizontal_space(elements: &mut Vec<Element<'_>>) {
    for index in (0..elements.len()).rev() {
        match &mut elements[index] {
            Element::Text(text) => {
                let trimmed = text.trim_end_matches([' ', '\t']);
                if trimmed.len() == text.len() {
                    break;
                }
                *text = Cow::Owned(trimmed.to_owned());
            }
            element if legacy_zero_output_partial(element) => {}
            _ => break,
        }
    }
    elements.retain(|element| !matches!(element, Element::Text(text) if text.is_empty()));
}

fn trim_legacy_leading_horizontal_space(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index < elements.len()
        && (matches!(&elements[index], Element::Text(_))
            || legacy_zero_output_partial(&elements[index]))
    {
        match &mut elements[index] {
            Element::Text(text) => {
                let trimmed = text.trim_start_matches([' ', '\t']);
                if trimmed.len() == text.len() {
                    break;
                }
                *text = Cow::Owned(trimmed.to_owned());
                index += usize::from(text.is_empty());
            }
            _ => index += 1,
        }
    }
    elements.retain(|element| !matches!(element, Element::Text(text) if text.is_empty()));
}
fn simplify_legacy_visible_empty_wrappers<'t>(elements: &mut Vec<Element<'t>>) {
    let mut output = Vec::with_capacity(elements.len());
    let mut index = 0usize;
    let mut trim_next_leading = false;
    while index < elements.len() {
        let Some(wrapper) = find_legacy_inline_wrapper_close(elements, index) else {
            output.push(elements[index].clone());
            index += 1;
            continue;
        };
        let close = wrapper.close;
        let mut inner_index = 0usize;
        let inner_valid =
            parse_legacy_empty_nodes(&elements[index + 1..close], &mut inner_index, None)
                .filter(|_| inner_index == close - index - 1);
        let Some(nodes) = inner_valid else {
            output.push(elements[index].clone());
            index += 1;
            continue;
        };
        if legacy_nodes_have_line_break(&nodes)
            || matches!(elements.get(close + 1), Some(Element::Footnote(_)))
        {
            output.extend(elements[index..=close].iter().cloned());
            index = close + 1;
            continue;
        }
        if wrapper.attributes.get().contains_key("id")
            || wrapper.attributes.get().contains_key("name")
            || wrapper
                .attributes
                .get()
                .contains_key("data-ftml-score-span")
            || legacy_nodes_contain_protected_wrapper(&nodes)
        {
            output.extend(elements[index..=close].iter().cloned());
            index = close + 1;
            continue;
        }
        let atom = LegacyEmptyAtom {
            kind: wrapper.kind,
            attributes: wrapper.attributes,
            children: nodes.clone(),
            whitespace: wrapper.outer_whitespace || legacy_nodes_have_space(&nodes),
        };
        let atoms: Vec<&LegacyEmptyAtom<'t>> = nodes
            .iter()
            .filter_map(|node| match node {
                LegacyEmptyNode::Atom(atom) => Some(atom),
                LegacyEmptyNode::Space { .. } => None,
            })
            .collect();
        let has_visible_before = elements[..index].iter().any(legacy_elements_visible);
        let has_visible_after = elements[close + 1..].iter().any(legacy_elements_visible);
        let between_space = legacy_nodes_have_between_space(&nodes);
        let any_whitespace = legacy_nodes_have_space(&nodes) || atom.whitespace;
        let direct_atom_whitespace = atoms
            .iter()
            .any(|nested| nested.whitespace || legacy_nodes_have_space(&nested.children));
        let multi = atoms.len() >= 2 && (between_space || direct_atom_whitespace);
        if multi {
            if direct_atom_whitespace && !between_space && has_visible_after {
                output.push(Element::Text(Cow::Borrowed(" ")));
                if atoms.iter().all(|nested| {
                    nested.whitespace || legacy_nodes_have_space(&nested.children)
                }) {
                    output.push(legacy_span_wrapper(&atom, Vec::new()));
                }
            } else if !has_visible_after && has_visible_before && any_whitespace {
                output.push(legacy_span_wrapper(
                    &atom,
                    vec![Element::Text(Cow::Borrowed(" "))],
                ));
            } else {
                output.push(legacy_span_wrapper(&atom, Vec::new()));
            }
        } else if any_whitespace && has_visible_before && has_visible_after {
            output.push(Element::Text(Cow::Borrowed(" ")));
        }
        if !multi && !has_visible_after {
            trim_legacy_trailing_horizontal_space(&mut output);
        }
        if !multi && !has_visible_before && has_visible_after {
            trim_next_leading = true;
        }
        index = close + 1;
    }
    if trim_next_leading {
        trim_legacy_leading_horizontal_space(&mut output);
    }
    *elements = output;
}
